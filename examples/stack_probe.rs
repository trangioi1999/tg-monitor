//! Stack probe: checks a windowing and rendering stack on a real OS before the app commits to it.
//!
//! It opens an opaque magenta "backdrop" window and puts a translucent, rounded
//! widget window (drawn with tiny-skia) over it. Then it captures the screen
//! and checks three pixels:
//!
//! * `control`: backdrop only. Shows that the capture worked.
//! * `corner`:  inside the widget's window rect but outside its rounded shape.
//!   It must show the backdrop (per-pixel transparency, rounded corners).
//! * `center`:  inside the card. It must be a *blend* of card and backdrop
//!   (translucency), not the opaque card colour.
//!
//! Presenters compared (both use winit for window management):
//! * `softbuffer`: winit + softbuffer, as the cross-platform spec prefers.
//! * `native`:     winit window + a minimal native presenter
//!   (Win32 `UpdateLayeredWindow`, or a layer-backed `NSView` on macOS).
//!
//! It also reports the process RSS and idle CPU after the window settles.
//!
//! Usage: `stack_probe <softbuffer|native> [--idle-secs N] [--out DIR]`

#[cfg(any(windows, target_os = "macos"))]
fn main() {
    probe::run();
}

#[cfg(not(any(windows, target_os = "macos")))]
fn main() {
    eprintln!("stack_probe only runs on Windows and macOS");
}

#[cfg(any(windows, target_os = "macos"))]
mod probe {
    use std::num::NonZeroU32;
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Transform};
    use winit::application::ApplicationHandler;
    use winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize};
    use winit::event::WindowEvent;
    use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use winit::window::{Window, WindowAttributes, WindowId, WindowLevel};

    pub const BACKDROP: [u8; 3] = [255, 0, 255];
    pub const CARD: [u8; 3] = [20, 26, 46];
    pub const CARD_ALPHA: f32 = 0.85;
    const WIDGET_W: f64 = 360.0;
    const WIDGET_H: f64 = 220.0;
    const RADIUS: f32 = 28.0;
    const MARGIN: f64 = 24.0;
    const SETTLE: Duration = Duration::from_millis(2500);

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Presenter {
        Softbuffer,
        Native,
    }

    impl Presenter {
        fn name(self) -> &'static str {
            match self {
                Presenter::Softbuffer => "softbuffer",
                Presenter::Native => "native",
            }
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Phase {
        Settling,
        Idle,
        Done,
    }

    type Surface = softbuffer::Surface<Rc<Window>, Rc<Window>>;

    struct Probe {
        presenter: Presenter,
        idle: Duration,
        out_dir: PathBuf,
        backdrop: Option<(Rc<Window>, Surface)>,
        widget: Option<Rc<Window>>,
        widget_surface: Option<Surface>,
        phase: Phase,
        deadline: Instant,
        redraws: u32,
        sys: sysinfo::System,
        pid: sysinfo::Pid,
        report: serde_json::Map<String, serde_json::Value>,
    }

    pub fn run() {
        let mut args = std::env::args().skip(1);
        let presenter = match args.next().as_deref() {
            Some("softbuffer") => Presenter::Softbuffer,
            Some("native") => Presenter::Native,
            _ => {
                eprintln!("usage: stack_probe <softbuffer|native> [--idle-secs N] [--out DIR]");
                std::process::exit(2);
            }
        };
        let mut idle = Duration::from_secs(10);
        let mut out_dir = PathBuf::from(".");
        while let Some(a) = args.next() {
            match a.as_str() {
                "--idle-secs" => {
                    idle =
                        Duration::from_secs(args.next().and_then(|v| v.parse().ok()).unwrap_or(10))
                }
                "--out" => out_dir = PathBuf::from(args.next().unwrap_or_else(|| ".".into())),
                _ => {}
            }
        }
        std::fs::create_dir_all(&out_dir).ok();

        let event_loop = EventLoop::new().expect("event loop");
        let mut probe = Probe {
            presenter,
            idle,
            out_dir,
            backdrop: None,
            widget: None,
            widget_surface: None,
            phase: Phase::Settling,
            deadline: Instant::now() + SETTLE,
            redraws: 0,
            sys: sysinfo::System::new().expect("sysinfo"),
            pid: sysinfo::get_current_pid().expect("pid"),
            report: serde_json::Map::new(),
        };
        event_loop.run_app(&mut probe).expect("run app");

        let mut report = std::mem::take(&mut probe.report);
        report.insert("presenter".into(), presenter.name().into());
        report.insert("os".into(), std::env::consts::OS.into());
        report.insert("arch".into(), std::env::consts::ARCH.into());
        report.insert("redraws".into(), probe.redraws.into());
        let json = serde_json::Value::Object(report);
        println!("PROBE_RESULT {json}");
        let path = probe
            .out_dir
            .join(format!("probe-{}.json", presenter.name()));
        std::fs::write(path, serde_json::to_string_pretty(&json).unwrap()).ok();
    }

    impl Probe {
        fn sample_process(&mut self) -> (u64, f32, u64) {
            self.sys.refresh_processes_specifics(
                sysinfo::ProcessesToUpdate::Some(&[self.pid]),
                true,
                sysinfo::ProcessRefreshKind::nothing()
                    .with_memory()
                    .with_cpu(),
            );
            let p = self.sys.process(self.pid).expect("own process");
            (p.memory(), p.cpu_usage(), p.accumulated_cpu_time())
        }

        fn present_widget(&mut self) {
            let Some(window) = self.widget.clone() else {
                return;
            };
            let size = window.inner_size();
            if size.width == 0 || size.height == 0 {
                return;
            }
            let pixmap = render_widget(size.width, size.height, window.scale_factor() as f32);
            match self.presenter {
                Presenter::Softbuffer => {
                    let surface = self.widget_surface.as_mut().expect("surface");
                    present_softbuffer(surface, size, &pixmap, true);
                }
                Presenter::Native => native::present(&window, &pixmap),
            }
            self.redraws += 1;
        }

        fn capture_and_check(&mut self) {
            let widget = self.widget.clone().expect("widget");
            let scale = widget.scale_factor();
            let pos: PhysicalPosition<i32> = widget.outer_position().unwrap_or_default();
            let size = widget.outer_size();
            let margin = (MARGIN * scale).round() as i32;
            let (x, y) = (pos.x - margin, pos.y - margin);
            let (w, h) = (
                size.width as i32 + 2 * margin,
                size.height as i32 + 2 * margin,
            );

            self.report.insert("scale_factor".into(), scale.into());
            self.report.insert(
                "widget_rect_px".into(),
                serde_json::json!([pos.x, pos.y, size.width, size.height]),
            );

            let shot = match native::capture(x, y, w, h, scale) {
                Ok(s) => s,
                Err(e) => {
                    self.report.insert("capture_error".into(), e.into());
                    return;
                }
            };
            // The capture can come back at a different pixel density (e.g. macOS
            // screencapture uses backing pixels), so map widget-relative px through k.
            let k = shot.width() as f64 / w as f64;
            let px = |dx: f64, dy: f64| -> [u8; 3] {
                let sx = ((dx * k).round() as u32).min(shot.width() - 1);
                let sy = ((dy * k).round() as u32).min(shot.height() - 1);
                let c = shot.pixel(sx, sy).expect("pixel").demultiply();
                [c.red(), c.green(), c.blue()]
            };
            let m = margin as f64;
            let control = px(m / 3.0, m / 3.0);
            let corner = px(m + 3.0 * scale, m + 3.0 * scale);
            let center = px(m + size.width as f64 / 2.0, m + 70.0 * scale);
            let expected_blend: [u8; 3] = std::array::from_fn(|i| {
                (CARD[i] as f32 * CARD_ALPHA + control[i] as f32 * (1.0 - CARD_ALPHA)).round() as u8
            });

            let capture_valid = dist(control, BACKDROP) < 90.0;
            let corner_transparent = dist(corner, control) < 30.0;
            let center_translucent = dist(center, expected_blend) + 10.0 < dist(center, CARD);
            self.report
                .insert("control_rgb".into(), serde_json::json!(control));
            self.report
                .insert("corner_rgb".into(), serde_json::json!(corner));
            self.report
                .insert("center_rgb".into(), serde_json::json!(center));
            self.report.insert(
                "expected_blend_rgb".into(),
                serde_json::json!(expected_blend),
            );
            self.report
                .insert("capture_valid".into(), capture_valid.into());
            self.report.insert(
                "rounded_corners_transparent".into(),
                corner_transparent.into(),
            );
            self.report
                .insert("body_translucent".into(), center_translucent.into());

            let path = self
                .out_dir
                .join(format!("probe-{}.png", self.presenter.name()));
            if let Err(e) = shot.save_png(&path) {
                self.report
                    .insert("save_error".into(), e.to_string().into());
            }
        }
    }

    fn dist(a: [u8; 3], b: [u8; 3]) -> f32 {
        let d: Vec<f32> = (0..3).map(|i| a[i] as f32 - b[i] as f32).collect();
        (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
    }

    impl ApplicationHandler for Probe {
        fn resumed(&mut self, el: &ActiveEventLoop) {
            if self.widget.is_some() {
                return;
            }
            let backdrop = Rc::new(
                el.create_window(
                    WindowAttributes::default()
                        .with_title("probe backdrop")
                        .with_decorations(false)
                        .with_resizable(false)
                        .with_inner_size(LogicalSize::new(WIDGET_W + 300.0, WIDGET_H + 240.0))
                        .with_position(LogicalPosition::new(140.0, 140.0)),
                )
                .expect("backdrop window"),
            );
            let ctx = softbuffer::Context::new(backdrop.clone()).expect("softbuffer context");
            let mut bsurf = Surface::new(&ctx, backdrop.clone()).expect("softbuffer surface");
            let solid = solid_pixmap(backdrop.inner_size());
            present_softbuffer(&mut bsurf, backdrop.inner_size(), &solid, false);
            self.backdrop = Some((backdrop, bsurf));

            let mut attrs = WindowAttributes::default()
                .with_title("probe widget")
                .with_decorations(false)
                .with_resizable(false)
                .with_transparent(true)
                .with_window_level(WindowLevel::AlwaysOnTop)
                .with_inner_size(LogicalSize::new(WIDGET_W, WIDGET_H))
                .with_position(LogicalPosition::new(260.0, 240.0));
            #[cfg(target_os = "macos")]
            {
                use winit::platform::macos::WindowAttributesExtMacOS;
                attrs = attrs.with_has_shadow(false);
            }
            #[cfg(windows)]
            {
                use winit::platform::windows::WindowAttributesExtWindows;
                attrs = attrs.with_skip_taskbar(true);
            }
            let widget = Rc::new(el.create_window(attrs).expect("widget window"));
            if self.presenter == Presenter::Softbuffer {
                let ctx = softbuffer::Context::new(widget.clone()).expect("softbuffer context");
                self.widget_surface = Some(Surface::new(&ctx, widget.clone()).expect("surface"));
            }
            self.widget = Some(widget);
            self.present_widget();
            self.deadline = Instant::now() + SETTLE;
            el.set_control_flow(ControlFlow::WaitUntil(self.deadline));
        }

        fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
            match event {
                WindowEvent::CloseRequested => el.exit(),
                WindowEvent::RedrawRequested
                | WindowEvent::Resized(_)
                | WindowEvent::ScaleFactorChanged { .. } => {
                    if self.widget.as_ref().is_some_and(|w| w.id() == id) {
                        self.present_widget();
                    } else if let Some((bw, bs)) = self.backdrop.as_mut() {
                        let solid = solid_pixmap(bw.inner_size());
                        present_softbuffer(bs, bw.inner_size(), &solid, false);
                    }
                }
                _ => {}
            }
        }

        fn about_to_wait(&mut self, el: &ActiveEventLoop) {
            if Instant::now() < self.deadline {
                el.set_control_flow(ControlFlow::WaitUntil(self.deadline));
                return;
            }
            match self.phase {
                Phase::Settling => {
                    self.capture_and_check();
                    let (rss, _, cpu_ms) = self.sample_process();
                    self.report
                        .insert("rss_after_settle_bytes".into(), rss.into());
                    self.report
                        .insert("cpu_ms_at_idle_start".into(), cpu_ms.into());
                    self.report
                        .insert("redraws_before_idle".into(), self.redraws.into());
                    self.phase = Phase::Idle;
                    self.deadline = Instant::now() + self.idle;
                    el.set_control_flow(ControlFlow::WaitUntil(self.deadline));
                }
                Phase::Idle => {
                    let (rss, cpu_pct, cpu_ms) = self.sample_process();
                    let start_ms = self.report["cpu_ms_at_idle_start"].as_u64().unwrap_or(0);
                    let idle_ms = self.idle.as_millis() as f64;
                    let cores = std::thread::available_parallelism()
                        .map(|n| n.get())
                        .unwrap_or(1) as f64;
                    let used = cpu_ms.saturating_sub(start_ms) as f64;
                    self.report
                        .insert("rss_after_idle_bytes".into(), rss.into());
                    self.report
                        .insert("idle_secs".into(), self.idle.as_secs().into());
                    self.report
                        .insert("idle_cpu_ms".into(), (used as u64).into());
                    self.report.insert(
                        "idle_cpu_pct_one_core".into(),
                        (100.0 * used / idle_ms).into(),
                    );
                    self.report.insert(
                        "idle_cpu_pct_total".into(),
                        (100.0 * used / idle_ms / cores).into(),
                    );
                    self.report
                        .insert("sysinfo_cpu_pct".into(), (cpu_pct as f64).into());
                    self.phase = Phase::Done;
                    el.exit();
                }
                Phase::Done => el.exit(),
            }
        }
    }

    /// Draws a widget-like card: translucent navy rounded rect, an orange bar and a green dot.
    pub fn render_widget(w: u32, h: u32, scale: f32) -> Pixmap {
        let mut pm = Pixmap::new(w, h).expect("pixmap");
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        let card = rounded_rect(0.0, 0.0, w as f32, h as f32, RADIUS * scale);
        paint.set_color(Color::from_rgba8(
            CARD[0],
            CARD[1],
            CARD[2],
            (CARD_ALPHA * 255.0) as u8,
        ));
        pm.fill_path(
            &card,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
        let bar = rounded_rect(
            24.0 * scale,
            150.0 * scale,
            220.0 * scale,
            10.0 * scale,
            5.0 * scale,
        );
        paint.set_color(Color::from_rgba8(255, 132, 74, 255));
        pm.fill_path(&bar, &paint, FillRule::Winding, Transform::identity(), None);
        if let Some(dot) = PathBuilder::from_circle(34.0 * scale, 40.0 * scale, 6.0 * scale) {
            paint.set_color(Color::from_rgba8(52, 211, 105, 255));
            pm.fill_path(&dot, &paint, FillRule::Winding, Transform::identity(), None);
        }
        pm
    }

    fn solid_pixmap(size: PhysicalSize<u32>) -> Pixmap {
        let mut pm = Pixmap::new(size.width.max(1), size.height.max(1)).expect("pixmap");
        pm.fill(Color::from_rgba8(
            BACKDROP[0],
            BACKDROP[1],
            BACKDROP[2],
            255,
        ));
        pm
    }

    pub fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> tiny_skia::Path {
        let r = r.min(w / 2.0).min(h / 2.0);
        let k = 0.552_284_8 * r; // cubic approximation of a quarter circle
        let mut pb = PathBuilder::new();
        pb.move_to(x + r, y);
        pb.line_to(x + w - r, y);
        pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
        pb.line_to(x + w, y + h - r);
        pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
        pb.line_to(x + r, y + h);
        pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
        pb.line_to(x, y + r);
        pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
        pb.close();
        pb.finish().expect("path")
    }

    /// Writes the pixmap into a softbuffer surface. With `with_alpha` it puts the
    /// premultiplied alpha in the top byte, against softbuffer's documented
    /// `0x00RRGGBB` format, to check whether any backend honours it.
    fn present_softbuffer(
        surface: &mut Surface,
        size: PhysicalSize<u32>,
        pm: &Pixmap,
        with_alpha: bool,
    ) {
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return;
        };
        surface.resize(w, h).expect("resize");
        let mut buf = surface.buffer_mut().expect("buffer");
        for (dst, src) in buf.iter_mut().zip(pm.pixels()) {
            let a = if with_alpha {
                (src.alpha() as u32) << 24
            } else {
                0
            };
            *dst = a | (src.red() as u32) << 16 | (src.green() as u32) << 8 | src.blue() as u32;
        }
        buf.present().expect("present");
    }

    fn raw_handle(window: &Window) -> RawWindowHandle {
        window.window_handle().expect("window handle").as_raw()
    }

    #[cfg(windows)]
    mod native {
        use super::*;
        use std::ffi::c_void;
        use windows::Win32::Foundation::{COLORREF, HWND, POINT, SIZE};
        use windows::Win32::Graphics::Gdi::*;
        use windows::Win32::UI::WindowsAndMessaging::*;

        fn hwnd(window: &Window) -> HWND {
            match raw_handle(window) {
                RawWindowHandle::Win32(h) => HWND(h.hwnd.get() as *mut c_void),
                _ => unreachable!("not a Win32 window"),
            }
        }

        struct Dib {
            dc: HDC,
            bmp: HBITMAP,
            old: HGDIOBJ,
            bits: *mut u8,
        }

        impl Dib {
            unsafe fn new(screen: HDC, w: i32, h: i32) -> Dib {
                unsafe {
                    let dc = CreateCompatibleDC(Some(screen));
                    let bmi = BITMAPINFO {
                        bmiHeader: BITMAPINFOHEADER {
                            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                            biWidth: w,
                            biHeight: -h,
                            biPlanes: 1,
                            biBitCount: 32,
                            biCompression: BI_RGB.0,
                            ..Default::default()
                        },
                        ..Default::default()
                    };
                    let mut bits: *mut c_void = std::ptr::null_mut();
                    let bmp = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                        .expect("CreateDIBSection");
                    let old = SelectObject(dc, bmp.into());
                    Dib {
                        dc,
                        bmp,
                        old,
                        bits: bits as *mut u8,
                    }
                }
            }
        }

        impl Drop for Dib {
            fn drop(&mut self) {
                unsafe {
                    SelectObject(self.dc, self.old);
                    let _ = DeleteObject(self.bmp.into());
                    let _ = DeleteDC(self.dc);
                }
            }
        }

        pub fn present(window: &Window, pm: &Pixmap) {
            let hwnd = hwnd(window);
            let (w, h) = (pm.width() as i32, pm.height() as i32);
            unsafe {
                let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                if ex & WS_EX_LAYERED.0 as isize == 0 {
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED.0 as isize);
                }
                let screen = GetDC(None);
                let dib = Dib::new(screen, w, h);
                let dst = std::slice::from_raw_parts_mut(dib.bits, (w * h * 4) as usize);
                for (d, s) in dst.chunks_exact_mut(4).zip(pm.pixels()) {
                    // tiny-skia is premultiplied RGBA; ULW wants premultiplied BGRA.
                    d.copy_from_slice(&[s.blue(), s.green(), s.red(), s.alpha()]);
                }
                let size = SIZE { cx: w, cy: h };
                let src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                UpdateLayeredWindow(
                    hwnd,
                    Some(screen),
                    None,
                    Some(&size),
                    Some(dib.dc),
                    Some(&src),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                )
                .expect("UpdateLayeredWindow");
                drop(dib);
                ReleaseDC(None, screen);
            }
        }

        pub fn capture(x: i32, y: i32, w: i32, h: i32, _scale: f64) -> Result<Pixmap, String> {
            unsafe {
                let screen = GetDC(None);
                let dib = Dib::new(screen, w, h);
                // CAPTUREBLT is required for layered windows to appear in the capture.
                let r = BitBlt(dib.dc, 0, 0, w, h, Some(screen), x, y, SRCCOPY | CAPTUREBLT);
                let mut pm = Pixmap::new(w as u32, h as u32).ok_or("pixmap")?;
                if let Err(e) = r {
                    drop(dib);
                    ReleaseDC(None, screen);
                    return Err(format!("BitBlt failed: {e}"));
                }
                let src = std::slice::from_raw_parts(dib.bits, (w * h * 4) as usize);
                for (d, s) in pm.data_mut().chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                    d.copy_from_slice(&[s[2], s[1], s[0], 255]);
                }
                drop(dib);
                ReleaseDC(None, screen);
                Ok(pm)
            }
        }
    }

    #[cfg(target_os = "macos")]
    mod native {
        use super::*;
        use objc2::AllocAnyThread;
        use objc2::runtime::AnyObject;
        use objc2_app_kit::{
            NSBitmapFormat, NSBitmapImageRep, NSDeviceRGBColorSpace, NSImage, NSView,
        };
        use objc2_foundation::NSSize;

        pub fn present(window: &Window, pm: &Pixmap) {
            let RawWindowHandle::AppKit(h) = raw_handle(window) else {
                unreachable!("not AppKit")
            };
            // SAFETY: winit guarantees ns_view is a valid NSView for the window's lifetime,
            // and we are on the main thread (event loop callback).
            let view: &NSView = unsafe { h.ns_view.cast::<NSView>().as_ref() };
            let scale = window.scale_factor();
            let (w, h) = (pm.width() as isize, pm.height() as isize);
            unsafe {
                let rep = NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
                    NSBitmapImageRep::alloc(),
                    std::ptr::null_mut(),
                    w,
                    h,
                    8,
                    4,
                    true,
                    false,
                    NSDeviceRGBColorSpace,
                    NSBitmapFormat(0), // alpha last, premultiplied — same layout as tiny-skia
                    w * 4,
                    32,
                )
                .expect("NSBitmapImageRep");
                let dst = std::slice::from_raw_parts_mut(rep.bitmapData(), (w * h * 4) as usize);
                dst.copy_from_slice(pm.data());
                let pt = NSSize::new(w as f64 / scale, h as f64 / scale);
                rep.setSize(pt);
                let image = NSImage::initWithSize(NSImage::alloc(), pt);
                image.addRepresentation(&rep);
                view.setWantsLayer(true);
                let layer = view.layer().expect("layer-backed view");
                let obj: &AnyObject = &image;
                layer.setContents(Some(obj));
                layer.setContentsScale(scale);
            }
        }

        pub fn capture(x: i32, y: i32, w: i32, h: i32, scale: f64) -> Result<Pixmap, String> {
            // screencapture takes points (top-left origin); winit gave physical pixels.
            let (px, py) = ((x as f64 / scale).round(), (y as f64 / scale).round());
            let (pw, ph) = ((w as f64 / scale).round(), (h as f64 / scale).round());
            let tmp = std::env::temp_dir().join("stack_probe_capture.png");
            let status = std::process::Command::new("screencapture")
                .arg("-x")
                .arg(format!("-R{px},{py},{pw},{ph}"))
                .arg(&tmp)
                .status()
                .map_err(|e| format!("screencapture: {e}"))?;
            if !status.success() {
                return Err(format!("screencapture exited with {status}"));
            }
            Pixmap::load_png(&tmp).map_err(|e| format!("decode capture: {e}"))
        }
    }
}
