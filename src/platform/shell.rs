//! The desktop shell shared by Windows and macOS: the winit event loop, the single
//! widget window (both modes), tray/menu bar, hotkey, persistence, and `--bench`.
//!
//! Nothing here animates. The UI thread sleeps in the OS event loop until input,
//! a snapshot from the monitor worker, or a pending settings save wakes it.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowAttributes, WindowId, WindowLevel};

use super::tray::{AppMenu, Hotkey, MenuCommand};
use super::{system, window};
use crate::app::{Action, Controller};
use crate::core::config::{SavedPosition, Settings, WindowMode};
use crate::core::scheduler::{SnapshotSink, Worker, WorkerCommand, initial_statuses};
use crate::core::state::{SharedSnapshot, Snapshot, UsageState};
use crate::storage::settings::SettingsStore;
use crate::ui::renderer::{Renderer, pixel_size};
use crate::ui::scene::{self, Scene};
use crate::ui::text::TextEngine;
use crate::ui::view::ViewModel;

pub enum UserEvent {
    Snapshot(SharedSnapshot),
    Menu(tray_icon::menu::MenuId),
    Tray(tray_icon::TrayIconEvent),
    Hotkey(global_hotkey::GlobalHotKeyEvent),
}

struct ProxySink(EventLoopProxy<UserEvent>);

impl SnapshotSink for ProxySink {
    fn publish(&self, snapshot: SharedSnapshot) -> bool {
        self.0.send_event(UserEvent::Snapshot(snapshot)).is_ok()
    }
}

const SAVE_DEBOUNCE: Duration = Duration::from_millis(800);
/// Kiro CLI installation guide, opened by the row's Get CLI button.
const KIRO_CLI_DOCS: &str = "https://kiro.dev/docs/cli/";
const BENCH_WARMUP: Duration = Duration::from_secs(6);
const SCREEN_MARGIN: f64 = 24.0;

struct Bench {
    started: Instant,
    until: Instant,
    cpu_samples: Vec<f32>,
    presents_at_warmup: Option<u64>,
}

struct Shell {
    data_dir: PathBuf,
    store: SettingsStore,
    settings: Settings,
    worker: Option<Worker>,
    window: Option<Window>,
    presenter: window::Presenter,
    controller: Controller,
    text: TextEngine,
    renderer: Renderer,
    snapshot: SharedSnapshot,
    vm: Option<ViewModel>,
    scene: Option<Scene>,
    menu: Option<AppMenu>,
    tray: Option<tray_icon::TrayIcon>,
    hotkey: Option<Hotkey>,
    visible: bool,
    save_at: Option<Instant>,
    utc_offset: i32,
    presents: u64,
    tooltip: String,
    bench: Option<Bench>,
}

pub fn run(data_dir: PathBuf, bench_secs: Option<u64>) -> i32 {
    if let Err(e) = std::fs::create_dir_all(&data_dir) {
        eprintln!("cannot create data directory {}: {e}", data_dir.display());
        return 1;
    }
    init_logging(&data_dir);

    // Single instance: a second launch exits quietly.
    let lock = File::create(data_dir.join("instance.lock")).ok();
    if let Some(l) = &lock
        && l.try_lock().is_err()
    {
        tracing::info!("another instance is running; exiting");
        return 0;
    }

    let store = SettingsStore::new(&data_dir);
    let mut settings = store.load();
    settings.launch_at_login = system::is_launch_at_login();

    let mut builder = EventLoop::<UserEvent>::with_user_event();
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        // Menu bar agent: no Dock icon, no app menu, never steals activation.
        builder
            .with_activation_policy(ActivationPolicy::Accessory)
            .with_default_menu(false);
    }
    let event_loop = match builder.build() {
        Ok(el) => el,
        Err(e) => {
            tracing::error!("cannot create event loop: {e}");
            return 1;
        }
    };
    let proxy = event_loop.create_proxy();
    let shared = Arc::new(Mutex::new(proxy.clone()));
    super::tray::install_event_handlers(move |e| {
        if let Ok(p) = shared.lock() {
            let _ = p.send_event(e);
        }
    });

    let worker = Worker::spawn(settings.clone(), data_dir.clone(), ProxySink(proxy));
    let (reg, semi) = system::font_specs();
    let now = Instant::now();
    let mut shell = Shell {
        store,
        controller: Controller::new(settings.mode),
        snapshot: Arc::new(Snapshot::empty(initial_statuses(&settings))),
        visible: settings.visible || bench_secs.is_some(),
        settings,
        data_dir,
        worker: Some(worker),
        window: None,
        presenter: window::Presenter::new(),
        text: TextEngine::load(&reg, &semi),
        renderer: Renderer::new(),
        vm: None,
        scene: None,
        menu: None,
        tray: None,
        hotkey: None,
        save_at: None,
        utc_offset: system::utc_offset_secs(),
        presents: 0,
        tooltip: String::new(),
        bench: bench_secs.map(|s| Bench {
            started: now,
            until: now + Duration::from_secs(s.max(1)),
            cpu_samples: Vec::new(),
            presents_at_warmup: None,
        }),
    };
    tracing::info!("starting; data dir {}", shell.data_dir.display());
    let result = event_loop.run_app(&mut shell);
    if let Some(mut w) = shell.worker.take() {
        w.shutdown();
    }
    shell.save_now();
    drop(lock);
    match result {
        Ok(()) => 0,
        Err(e) => {
            tracing::error!("event loop error: {e}");
            1
        }
    }
}

fn init_logging(data_dir: &Path) {
    let Ok(file) = File::create(data_dir.join("ai-monitor.log")) else {
        return;
    };
    let _ = tracing_subscriber::fmt()
        .with_writer(Mutex::new(file))
        .with_ansi(false)
        .with_target(false)
        .with_max_level(tracing::Level::INFO)
        .try_init();
}

impl Shell {
    fn scale(&self) -> f32 {
        self.window.as_ref().map(|w| w.scale_factor() as f32).unwrap_or(1.0) * self.settings.ui_scale
    }

    fn schedule_save(&mut self) {
        self.save_at = Some(Instant::now() + SAVE_DEBOUNCE);
    }

    fn save_now(&mut self) {
        self.save_at = None;
        if self.bench.is_some() {
            return;
        }
        if let Err(e) = self.store.save(&self.settings) {
            tracing::warn!("cannot save settings: {e}");
        }
    }

    fn sync_menu(&self) {
        if let Some(m) = &self.menu {
            let connected = crate::providers::claude::connect::settings_path()
                .is_some_and(|p| crate::providers::claude::connect::is_connected(&p));
            m.sync(&self.settings, self.visible, connected);
        }
    }

    /// Rebuilds the view model and redraws only if something visible changed.
    fn refresh_view(&mut self, force: bool) {
        let vm = ViewModel::build(&self.snapshot, &self.settings, SystemTime::now(), self.utc_offset);
        if !force && self.vm.as_ref() == Some(&vm) {
            return;
        }
        self.vm = Some(vm);
        self.redraw();
    }

    fn redraw(&mut self) {
        let (Some(window), Some(vm)) = (self.window.as_ref(), self.vm.as_ref()) else {
            return;
        };
        let scene = scene::build(self.controller.mode, vm, self.controller.hover, &self.text);
        if !self.visible {
            // Keep hit regions current, but skip rasterizing for a hidden window.
            self.scene = Some(scene);
            return;
        }
        let scale = self.scale();
        let (w, h) = pixel_size(&scene, scale);
        if window.inner_size() != PhysicalSize::new(w, h) {
            let _ = window.request_inner_size(PhysicalSize::new(w, h));
        }
        let pixmap = self.renderer.render(&scene, scale, &mut self.text);
        self.presenter.present(window, pixmap);
        self.presents += 1;
        if vm.tooltip != self.tooltip {
            self.tooltip = vm.tooltip.clone();
            self.presenter.set_tooltip(window, &self.tooltip);
            if let Some(t) = &self.tray {
                let _ = t.set_tooltip(Some(&self.tooltip));
            }
        }
        self.scene = Some(scene);
    }

    fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
        self.settings.visible = visible;
        if let Some(w) = &self.window {
            w.set_visible(visible);
        }
        if visible {
            self.refresh_view(true);
        }
        self.sync_menu();
        self.schedule_save();
    }

    fn set_mode(&mut self, mode: WindowMode) {
        self.settings.mode = mode;
        self.refresh_view(true);
        self.keep_on_screen();
        self.sync_menu();
        self.schedule_save();
    }

    /// Moves the window back onto its monitor if a mode or size change pushed it off.
    fn keep_on_screen(&self) {
        let Some(window) = &self.window else { return };
        let (Some(mon), Ok(pos)) = (window.current_monitor(), window.outer_position()) else {
            return;
        };
        let size = window.outer_size();
        let (mp, ms) = (mon.position(), mon.size());
        let max_x = mp.x + ms.width as i32 - size.width as i32;
        let max_y = mp.y + ms.height as i32 - size.height as i32;
        let x = pos.x.clamp(mp.x, max_x.max(mp.x));
        let y = pos.y.clamp(mp.y, max_y.max(mp.y));
        if (x, y) != (pos.x, pos.y) {
            window.set_outer_position(PhysicalPosition::new(x, y));
        }
    }

    fn handle(&mut self, action: Action) {
        match action {
            Action::Redraw => self.redraw(),
            Action::StartDrag => {
                if let Some(w) = &self.window {
                    let _ = w.drag_window();
                }
                self.controller.drag_finished();
            }
            Action::SetMode(m) => self.set_mode(m),
            Action::Setup(id) => self.run_setup(id),
            Action::ShowSettingsMenu => {
                if let (Some(w), Some(m)) = (&self.window, &self.menu) {
                    window::show_context_menu(w, &m.menu);
                }
            }
        }
    }

    fn command(&mut self, cmd: MenuCommand, el: &ActiveEventLoop) {
        match cmd {
            MenuCommand::ToggleVisible => self.set_visible(!self.visible),
            MenuCommand::ToggleCompact => {
                if let Some(a) = self.controller.set_mode(self.controller.mode.toggled()) {
                    self.handle(a);
                }
            }
            MenuCommand::ToggleTopmost => {
                self.settings.always_on_top = !self.settings.always_on_top;
                if let Some(w) = &self.window {
                    w.set_window_level(level(self.settings.always_on_top));
                }
                self.redraw();
            }
            MenuCommand::ToggleClickThrough => {
                self.settings.click_through = !self.settings.click_through;
                if let Some(w) = &self.window {
                    let _ = w.set_cursor_hittest(!self.settings.click_through);
                }
                self.controller.pointer_left();
                self.redraw();
            }
            MenuCommand::ToggleLaunchAtLogin => {
                let want = !system::is_launch_at_login();
                match system::set_launch_at_login(want) {
                    Ok(()) => self.settings.launch_at_login = want,
                    Err(e) => tracing::warn!("cannot change launch at login: {e}"),
                }
            }
            MenuCommand::Size(s) => {
                self.settings.ui_scale = s;
                self.refresh_view(true);
                self.keep_on_screen();
            }
            MenuCommand::Refresh => {
                if let Some(w) = &self.worker {
                    w.send(WorkerCommand::RefreshNow);
                }
            }
            MenuCommand::ClaudeSetup => self.toggle_claude_connection(),
            MenuCommand::OpenDataFolder => system::open_path(&self.data_dir),
            MenuCommand::Quit => {
                self.save_now();
                el.exit();
                return;
            }
        }
        self.sync_menu();
        self.schedule_save();
    }

    fn refresh_usage(&self) {
        if let Some(w) = &self.worker {
            w.send(WorkerCommand::RefreshNow);
        }
    }

    /// The button on a provider's row: Connect (Claude), Get CLI / Sign in (Kiro).
    fn run_setup(&mut self, id: crate::core::state::ProviderId) {
        use crate::core::state::SetupAction;
        let Some(action) = self.snapshot.provider(id).and_then(|p| p.setup) else {
            return;
        };
        match action {
            SetupAction::ConnectClaude => self.connect_claude(),
            SetupAction::InstallKiroCli => system::open_path(Path::new(KIRO_CLI_DOCS)),
            SetupAction::SignInKiro => {
                let cli_path = self.settings.kiro.cli_path.as_deref();
                match crate::providers::cli::locate("kiro-cli", cli_path) {
                    Some(cli) => {
                        if let Err(e) = system::run_in_terminal(&cli, &["login"], &self.data_dir) {
                            system::alert("Kiro sign-in", &format!("Could not start `kiro-cli login`: {e}"));
                        }
                    }
                    None => system::open_path(Path::new(KIRO_CLI_DOCS)),
                }
            }
        }
    }

    fn toggle_claude_connection(&mut self) {
        use crate::providers::claude::connect;
        let Some(file) = connect::settings_path() else { return };
        if !connect::is_connected(&file) {
            self.connect_claude();
            return;
        }
        let question = format!(
            "Remove AI Monitor from Claude Code's status line?\n\n{}\n\nYour previous status line, if you had one, is restored.",
            file.display()
        );
        if system::confirm("Disconnect Claude usage", &question, "Disconnect") {
            if let Err(e) = connect::disconnect(&file, &self.data_dir) {
                system::alert("Disconnect Claude usage", &e);
            }
            self.refresh_usage();
        }
        self.sync_menu();
    }

    /// Adds the status line bridge to Claude Code's settings, after the user confirms.
    fn connect_claude(&mut self) {
        use crate::providers::claude::connect;
        let Some(file) = connect::settings_path() else { return };
        let question = format!(
            "Claude Code shares your 5-hour and weekly limits only with its status line command.\n\n\
             AI Monitor will set that command in:\n{}\n\n\
             • A backup of the file is saved first.\n\
             • Nothing else in the file changes.\n\
             • A status line you already use keeps working.\n\n\
             Connect now?",
            file.display()
        );
        if !system::confirm("Connect Claude usage", &question, "Connect") {
            return;
        }
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("ai-monitor"));
        match connect::connect(&file, &exe, &self.data_dir) {
            Ok(()) => system::alert(
                "Claude usage connected",
                "Your limits appear after your next reply in Claude Code.\n\n\
                 If you move AI Monitor to another folder, click Connect again.",
            ),
            Err(e) => {
                system::alert(
                    "Connect Claude usage",
                    &format!("{e}\n\nAI Monitor will open the manual steps instead."),
                );
                self.open_claude_setup();
            }
        }
        self.refresh_usage();
        self.sync_menu();
    }

    fn open_claude_setup(&self) {
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("ai-monitor"));
        let snippet = crate::providers::claude::statusline::settings_snippet(&exe);
        let text = format!(
            "Rust AI Monitor: Claude usage setup\n\
             ====================================\n\n\
             Claude Code reports your 5-hour and weekly limits to its status line command\n\
             (https://code.claude.com/docs/en/statusline). To let AI Monitor show them, add\n\
             this to ~/.claude/settings.json (merge it with your existing settings):\n\n\
             {snippet}\n\n\
             Already using a status line? Keep it by chaining it:\n\
             \"command\": \"<the command above> --chain <your previous command>\"\n\n\
             AI Monitor never reads credentials. It stores only the rate-limit\n\
             percentages and reset times, in:\n\
             {}\n",
            crate::providers::claude_usage_file(&self.data_dir).display()
        );
        let path = self.data_dir.join("claude-setup.txt");
        match std::fs::write(&path, text) {
            Ok(()) => system::open_path(&path),
            Err(e) => tracing::warn!("cannot write {}: {e}", path.display()),
        }
    }

    fn create_window(&mut self, el: &ActiveEventLoop) {
        self.refresh_view(true);
        let scene = self.scene.take().unwrap_or_else(|| {
            scene::build(
                self.controller.mode,
                self.vm.as_ref().expect("view model"),
                None,
                &self.text,
            )
        });
        let monitor = el.primary_monitor().or_else(|| el.available_monitors().next());
        let scale = monitor.as_ref().map(|m| m.scale_factor()).unwrap_or(1.0) as f32 * self.settings.ui_scale;
        let (w, h) = pixel_size(&scene, scale);
        let position = self.initial_position(el, w, h);

        let attrs = WindowAttributes::default()
            .with_title("AI Monitor")
            .with_decorations(false)
            .with_resizable(false)
            .with_visible(false)
            .with_window_level(level(self.settings.always_on_top))
            .with_inner_size(PhysicalSize::new(w, h))
            .with_position(position);
        let window = match el.create_window(window::platform_attributes(attrs)) {
            Ok(w) => w,
            Err(e) => {
                tracing::error!("cannot create window: {e}");
                el.exit();
                return;
            }
        };
        window::configure(&window);
        if self.settings.click_through {
            let _ = window.set_cursor_hittest(false);
        }
        self.window = Some(window);
        self.redraw();
        if self.visible
            && let Some(w) = &self.window
        {
            w.set_visible(true);
        }
    }

    fn initial_position(&self, el: &ActiveEventLoop, w: u32, h: u32) -> PhysicalPosition<i32> {
        if let Some(SavedPosition { x, y }) = self.settings.position {
            // Accept the saved spot only if a decent part of the widget is on some monitor.
            let on_screen = el.available_monitors().any(|m| {
                let (p, s) = (m.position(), m.size());
                x + 40 > p.x && y + 20 > p.y && x + 40 < p.x + s.width as i32 && y + 20 < p.y + s.height as i32
            });
            if on_screen {
                return PhysicalPosition::new(x, y);
            }
        }
        match el.primary_monitor().or_else(|| el.available_monitors().next()) {
            Some(m) => {
                let margin = (SCREEN_MARGIN * m.scale_factor()) as i32;
                let top = (if cfg!(target_os = "macos") { 40.0 } else { SCREEN_MARGIN } * m.scale_factor()) as i32;
                PhysicalPosition::new(
                    m.position().x + m.size().width as i32 - w as i32 - margin,
                    m.position().y + top,
                )
            }
            None => PhysicalPosition::new(100, 100 + h as i32 / 100),
        }
    }

    fn bench_tick(&mut self, el: &ActiveEventLoop) {
        let Some(b) = self.bench.as_mut() else { return };
        let now = Instant::now();
        if b.presents_at_warmup.is_none() && now >= b.started + BENCH_WARMUP {
            b.presents_at_warmup = Some(self.presents);
        }
        if now < b.until {
            return;
        }
        let samples = &b.cpu_samples;
        let avg = if samples.is_empty() {
            0.0
        } else {
            samples.iter().sum::<f32>() / samples.len() as f32
        };
        let max = samples.iter().cloned().fold(0.0f32, f32::max);
        let sessions: serde_json::Map<String, serde_json::Value> = self
            .snapshot
            .providers
            .iter()
            .map(|p| (p.id.key().to_owned(), p.activity.active_sessions.into()))
            .collect();
        // What each provider's usage source returned: a percentage when real data
        // exists, otherwise the reason it is unavailable.
        let usage: serde_json::Map<String, serde_json::Value> = self
            .snapshot
            .providers
            .iter()
            .map(|p| {
                let v = match &p.usage {
                    UsageState::NotChecked => serde_json::json!("not checked"),
                    UsageState::Unavailable(why) => serde_json::json!({ "unavailable": why }),
                    UsageState::Available { windows, .. } => serde_json::Value::Array(
                        windows
                            .iter()
                            .map(|w| serde_json::json!({ "label": w.label, "percentage": w.percentage }))
                            .collect(),
                    ),
                };
                (p.id.key().to_owned(), v)
            })
            .collect();
        let report = serde_json::json!({
            "mode": format!("{:?}", self.settings.mode),
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "duration_secs": now.duration_since(b.started).as_secs(),
            "memory_bytes": self.snapshot.metrics.memory_bytes,
            "memory_mb": (self.snapshot.metrics.memory_bytes as f64 / 1048576.0 * 10.0).round() / 10.0,
            "memory_metric": if cfg!(target_os = "macos") { "phys_footprint" } else { "working_set" },
            "cpu_avg_percent_after_warmup": avg,
            "cpu_max_percent_after_warmup": max,
            "cpu_samples": samples.len(),
            "presents_total": self.presents,
            "presents_after_warmup": self.presents - b.presents_at_warmup.unwrap_or(self.presents),
            "scan_ms": self.snapshot.scan_duration.as_secs_f64() * 1000.0,
            "window_px": self.window.as_ref().map(|w| { let s = w.inner_size(); [s.width, s.height] }),
            "scale_factor": self.window.as_ref().map(|w| w.scale_factor()),
            "font_loaded": self.text.has_font(),
            "sessions": sessions,
            "usage": usage,
        });
        println!("BENCH_RESULT {report}");
        let _ = std::fs::write("bench.json", serde_json::to_string_pretty(&report).unwrap_or_default());
        el.exit();
    }
}

fn level(on_top: bool) -> WindowLevel {
    if on_top {
        WindowLevel::AlwaysOnTop
    } else {
        WindowLevel::Normal
    }
}

impl ApplicationHandler<UserEvent> for Shell {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        // On macOS, tray and hotkey must be created once the event loop runs.
        let menu = AppMenu::new(&self.settings);
        self.tray = super::tray::build_tray(&menu.menu);
        self.menu = Some(menu);
        self.hotkey = Hotkey::register();
        self.create_window(el);
        self.sync_menu();
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let scale = self.scale() as f64;
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let Some(scene) = &self.scene else { return };
                if let Some(a) =
                    self.controller
                        .pointer_moved((position.x / scale) as f32, (position.y / scale) as f32, scene)
                {
                    self.handle(a);
                }
            }
            WindowEvent::CursorLeft { .. } => {
                if let Some(a) = self.controller.pointer_left() {
                    self.handle(a);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let Some(scene) = &self.scene else { return };
                match (button, state) {
                    (MouseButton::Left, ElementState::Pressed) => self.controller.pointer_down(scene),
                    (MouseButton::Left, ElementState::Released) => {
                        if let Some(a) = self.controller.pointer_up(scene) {
                            self.handle(a);
                        }
                    }
                    (MouseButton::Right, ElementState::Released) => self.handle(Action::ShowSettingsMenu),
                    _ => {}
                }
            }
            WindowEvent::Moved(pos) => {
                if self.visible && self.bench.is_none() {
                    self.settings.position = Some(SavedPosition { x: pos.x, y: pos.y });
                    self.schedule_save();
                }
            }
            WindowEvent::ScaleFactorChanged { .. } => self.refresh_view(true),
            WindowEvent::CloseRequested => self.set_visible(false),
            WindowEvent::Destroyed => el.exit(),
            _ => {}
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Snapshot(s) => {
                if let Some(b) = self.bench.as_mut()
                    && Instant::now() >= b.started + BENCH_WARMUP
                {
                    b.cpu_samples.push(s.metrics.cpu_percent);
                }
                self.snapshot = s;
                self.refresh_view(false);
            }
            UserEvent::Menu(id) => {
                if let Some(cmd) = self.menu.as_ref().and_then(|m| m.command(&id)) {
                    self.command(cmd, el);
                }
            }
            UserEvent::Tray(e) => {
                if !cfg!(target_os = "macos") && super::tray::is_primary_click(&e) {
                    self.set_visible(!self.visible);
                }
            }
            UserEvent::Hotkey(e) => {
                if self.hotkey.as_ref().is_some_and(|h| h.is_trigger(&e)) {
                    self.set_visible(!self.visible);
                }
            }
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.save_at.is_some_and(|t| Instant::now() >= t) {
            self.save_now();
        }
        self.bench_tick(el);
        let mut wake: Option<Instant> = self.save_at;
        if let Some(b) = &self.bench {
            let next = if b.presents_at_warmup.is_none() {
                b.started + BENCH_WARMUP
            } else {
                b.until
            };
            wake = Some(wake.map_or(next, |w| w.min(next)));
        }
        el.set_control_flow(match wake {
            Some(t) => ControlFlow::WaitUntil(t),
            None => ControlFlow::Wait,
        });
    }

    fn exiting(&mut self, _el: &ActiveEventLoop) {
        if let Some(mut w) = self.worker.take() {
            w.shutdown();
        }
        self.save_now();
    }
}
