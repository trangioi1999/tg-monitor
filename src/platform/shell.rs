//! The desktop shell shared by Windows and macOS: the winit event loop, the widget
//! window (expanded panel or pill with its hover card), the gear menu and Settings
//! windows, tray/menu bar, hotkeys, persistence, and `--bench`.
//!
//! Nothing here animates. The UI thread sleeps in the OS event loop until input,
//! a snapshot from the monitor worker, or a timer it set itself (settings save,
//! hover card delay, refresh feedback) wakes it.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use tray_icon::menu::{CheckMenuItem, Menu, MenuId};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::monitor::MonitorHandle;
use winit::window::{Theme, Window, WindowAttributes, WindowId, WindowLevel};

use super::tray::{AppMenu, Hotkey, MenuCommand};
use super::{system, window};
use crate::app::{Action, Controller, WidgetCommand, widget_click};
use crate::core::config::{CollapseTo, SIZES, SavedPosition, Settings, WindowMode, size_index};
use crate::core::scheduler::{SnapshotSink, Worker, WorkerCommand, initial_statuses};
use crate::core::state::{ProviderId, SetupAction, SharedSnapshot, Snapshot, UsageState};
use crate::platform::install::{self, Placement};
use crate::storage::settings::SettingsStore;
use crate::ui::menu::{self, MenuView};
use crate::ui::renderer::{Renderer, pixel_size};
use crate::ui::scene::{Hit, Scene, SettingsTab, shadow_margin};
use crate::ui::settings::{self as settings_ui, AgentInfo, SettingsView};
use crate::ui::text::TextEngine;
use crate::ui::theme::Palette;
use crate::ui::view::ViewModel;
use crate::ui::widget::{self, CardSide, WidgetState};

pub enum UserEvent {
    Snapshot(SharedSnapshot),
    Menu(MenuId),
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
/// Kiro CLI installation guide, opened by the Get CLI buttons.
const KIRO_CLI_DOCS: &str = "https://kiro.dev/docs/cli/";
/// How often an always-on-top widget is put back on top.
const TOP_CHECK: Duration = Duration::from_secs(2);
const BENCH_WARMUP: Duration = Duration::from_secs(6);
const SCREEN_MARGIN: f64 = 24.0;
/// Hovering the pill this long opens its card.
const CARD_DELAY: Duration = Duration::from_millis(350);
/// The refresh button stays dimmed at least this long, so the click is visibly taken.
const REFRESH_MIN: Duration = Duration::from_millis(600);
/// ... and at most this long, if no provider reports back.
const REFRESH_MAX: Duration = Duration::from_secs(10);
/// A gear click this soon after the menu closed (by losing focus to that click)
/// only closes it.
const MENU_REOPEN_GUARD: Duration = Duration::from_millis(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Widget,
    Menu,
    Settings,
}

/// One of the app's windows with its presenter and pointer state.
struct Surface {
    window: Window,
    presenter: window::Presenter,
    controller: Controller,
    scene: Option<Scene>,
    /// Last time a Resized that did not match the frame was corrected, so a
    /// size the system refuses cannot start a present loop.
    size_fixed_at: Option<Instant>,
}

/// An entry of a native dropdown (Settings selects).
#[derive(Debug, Clone, Copy)]
enum Choice {
    Pill(ProviderId),
    Scan(u64),
    Usage(u64),
}

struct Refreshing {
    started: Instant,
    wall: SystemTime,
    answered: bool,
}

struct Bench {
    started: Instant,
    until: Instant,
    cpu_samples: Vec<f32>,
    presents_at_warmup: Option<u64>,
    walk: Option<Walk>,
}

/// `--bench` with `TG_MONITOR_BENCH_WALK=1`: steps through the window states a
/// user reaches by clicking, and records whether every window has the size of
/// its frame. On Windows each step is also captured from the real screen.
struct Walk {
    step: usize,
    next_at: Instant,
    results: Vec<serde_json::Value>,
}

const WALK_STEPS: &[&str] = &[
    "start",
    "compact",
    "expanded",
    "large",
    "small",
    "settings",
    "settings-agents",
    "menu",
    "done",
];
const WALK_GAP: Duration = Duration::from_millis(1500);

struct Shell {
    data_dir: PathBuf,
    store: SettingsStore,
    settings: Settings,
    worker: Option<Worker>,
    widget: Option<Surface>,
    menu_win: Option<Surface>,
    /// The gear menu has been the key window. Only then does losing focus close
    /// it: winit on macOS sends a synthetic `Focused(false)` right after creating
    /// any window, which would otherwise close the menu as it opens.
    menu_focused: bool,
    settings_win: Option<Surface>,
    tab: SettingsTab,
    agents: Vec<AgentInfo>,
    wstate: WidgetState,
    card_due: Option<Instant>,
    /// How far the window was moved (physical px) so the pill stays put while its
    /// card is open. Undone when the card closes.
    card_offset: (i32, i32),
    menu_closed_at: Option<Instant>,
    choice_menu: Option<Menu>,
    choices: Vec<(MenuId, Choice)>,
    refreshing: Option<Refreshing>,
    system_dark: Option<bool>,
    modifiers: ModifiersState,
    text: TextEngine,
    renderer: Renderer,
    snapshot: SharedSnapshot,
    vm: Option<ViewModel>,
    tray_menu: Option<AppMenu>,
    tray: Option<tray_icon::TrayIcon>,
    /// The text next to the menu bar icon while the widget is collapsed into it.
    tray_title: Option<String>,
    hotkey: Option<Hotkey>,
    visible: bool,
    save_at: Option<Instant>,
    utc_offset: i32,
    presents: u64,
    tooltip: String,
    bench: Option<Bench>,
    /// Set before a change of mode or size: the widget's rectangle before it.
    /// The next redraw keeps the corner of that rectangle nearest the screen
    /// edges in place, so a pill at the bottom right grows up and left.
    resize_anchor: Option<(PhysicalPosition<i32>, PhysicalSize<u32>)>,
    /// Where the pill was before it expanded, and where the panel went. Collapsing
    /// a panel that has not been moved puts the pill back exactly there.
    pill_home: Option<(PhysicalPosition<i32>, PhysicalPosition<i32>)>,
    /// Set with `pill_home`: the next redraw puts the widget exactly here.
    place_at: Option<PhysicalPosition<i32>>,
    /// Next time the widget is put back on top (see `window::keep_on_top`).
    top_check_at: Instant,
    /// Where this copy runs from: offers to install it when it is not installed.
    placement: Placement,
    /// When to offer installing, once, a moment after the first start.
    install_offer_at: Option<Instant>,
    /// Started after this process has exited: the newly installed copy.
    relaunch: Option<std::process::Command>,
}

/// How long after start the install offer waits, so the widget is on screen first.
const INSTALL_OFFER_DELAY: Duration = Duration::from_millis(1500);

/// The top-left of a window of `new` size that keeps the corner of `old_pos`/`old`
/// nearest the monitor's edges where it was.
fn anchored(
    monitor: Option<(PhysicalPosition<i32>, PhysicalSize<u32>)>,
    old_pos: PhysicalPosition<i32>,
    old: PhysicalSize<u32>,
    new: (u32, u32),
) -> PhysicalPosition<i32> {
    let (cx, cy) = (old_pos.x + old.width as i32 / 2, old_pos.y + old.height as i32 / 2);
    let (right, bottom) = match monitor {
        Some((mp, ms)) => (cx > mp.x + ms.width as i32 / 2, cy > mp.y + ms.height as i32 / 2),
        None => (false, false),
    };
    PhysicalPosition::new(
        if right {
            old_pos.x + old.width as i32 - new.0 as i32
        } else {
            old_pos.x
        },
        if bottom {
            old_pos.y + old.height as i32 - new.1 as i32
        } else {
            old_pos.y
        },
    )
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
    if bench_secs.is_some() {
        // The UI walk measures the pill; collapsed into the menu bar there is no
        // window to measure. Benches do not save settings.
        settings.collapse_to = CollapseTo::Pill;
    }
    // The older AI Monitor build registered itself under another name.
    system::migrate_legacy_autostart();
    settings.launch_at_login = system::is_launch_at_login();
    // The copy that was just installed: start with the computer from now on.
    let just_installed = std::env::args().any(|a| a == install::INSTALLED_ARG);
    if just_installed && bench_secs.is_none() {
        settings.install_offered = true;
        match system::set_launch_at_login(true) {
            Ok(()) => settings.launch_at_login = true,
            Err(e) => tracing::warn!("cannot turn on launch at login: {e}"),
        }
    }
    let placement = install::current();
    tracing::info!("placement: {placement:?}");
    // A new version unpacked to another folder: keep Claude usage connected to it.
    if bench_secs.is_none() {
        use crate::providers::claude::connect;
        if let (Some(file), Ok(exe)) = (connect::settings_path(), std::env::current_exe()) {
            match connect::repoint(&file, &exe, &data_dir) {
                Ok(true) => tracing::info!("Claude status line now runs this copy of TG Monitor"),
                Ok(false) => {}
                Err(e) => tracing::warn!("cannot point Claude's status line at this copy: {e}"),
            }
        }
    }

    let mut builder = EventLoop::<UserEvent>::with_user_event();
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        // Menu bar agent: no Dock icon, no app menu.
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
    let settings_offered = settings.install_offered;
    let starts_at_login = settings.launch_at_login;
    let now = Instant::now();
    let mut shell = Shell {
        store,
        wstate: WidgetState::new(settings.mode),
        snapshot: Arc::new(Snapshot::empty(initial_statuses(&settings))),
        visible: settings.visible || bench_secs.is_some(),
        settings,
        data_dir,
        worker: Some(worker),
        widget: None,
        menu_win: None,
        menu_focused: false,
        settings_win: None,
        tab: SettingsTab::General,
        agents: Vec::new(),
        card_due: None,
        card_offset: (0, 0),
        menu_closed_at: None,
        choice_menu: None,
        choices: Vec::new(),
        refreshing: None,
        system_dark: None,
        modifiers: ModifiersState::default(),
        text: TextEngine::load(&system::font_specs()),
        renderer: Renderer::new(),
        vm: None,
        tray_menu: None,
        tray: None,
        tray_title: None,
        hotkey: None,
        save_at: None,
        utc_offset: system::utc_offset_secs(),
        presents: 0,
        tooltip: String::new(),
        resize_anchor: None,
        pill_home: None,
        place_at: None,
        top_check_at: now,
        install_offer_at: (!settings_offered
            && bench_secs.is_none()
            && (placement.can_install() || (placement == Placement::Installed && !starts_at_login)))
            .then(|| now + INSTALL_OFFER_DELAY),
        placement,
        relaunch: None,
        bench: bench_secs.map(|s| Bench {
            started: now,
            until: now + Duration::from_secs(s.max(1)),
            cpu_samples: Vec::new(),
            presents_at_warmup: None,
            walk: std::env::var_os("TG_MONITOR_BENCH_WALK").map(|_| Walk {
                step: 0,
                next_at: now + Duration::from_secs(3),
                results: Vec::new(),
            }),
        }),
    };
    tracing::info!("starting; data dir {}", shell.data_dir.display());
    let result = event_loop.run_app(&mut shell);
    if let Some(mut w) = shell.worker.take() {
        w.shutdown();
    }
    shell.save_now();
    drop(lock);
    if let Some(mut cmd) = shell.relaunch.take() {
        // The single-instance lock is released, so the installed copy can start.
        if let Err(e) = cmd.spawn() {
            tracing::error!("cannot start the installed copy: {e}");
            system::alert(
                "TG Monitor",
                &format!(
                    "TG Monitor was installed but could not be started: {e}\n\nStart it from the Start menu or Applications."
                ),
            );
        }
    }
    match result {
        Ok(()) => 0,
        Err(e) => {
            tracing::error!("event loop error: {e}");
            1
        }
    }
}

fn init_logging(data_dir: &Path) {
    let Ok(file) = File::create(data_dir.join("tg-monitor.log")) else {
        return;
    };
    let _ = tracing_subscriber::fmt()
        .with_writer(Mutex::new(file))
        .with_ansi(false)
        .with_target(false)
        .with_max_level(tracing::Level::INFO)
        .try_init();
}

fn level(on_top: bool) -> WindowLevel {
    if on_top {
        WindowLevel::AlwaysOnTop
    } else {
        WindowLevel::Normal
    }
}

/// Moves `pos` so a window of `size` lies on the monitor, if it can.
/// `scale`, or less so `height` logical px fit in `screen` physical px with room
/// for a taskbar or Dock. Never below 60 % of `scale`.
fn fit_scale(scale: f32, height: f32, screen: f32, device: f32) -> f32 {
    let room = screen - 56.0 * device;
    if height * scale <= room {
        scale
    } else {
        (room / height).max(scale * 0.6)
    }
}

fn clamp_to(monitor: Option<&MonitorHandle>, pos: PhysicalPosition<i32>, size: (u32, u32)) -> PhysicalPosition<i32> {
    let Some(m) = monitor else { return pos };
    let (mp, ms) = (m.position(), m.size());
    let max_x = mp.x + ms.width as i32 - size.0 as i32;
    let max_y = mp.y + ms.height as i32 - size.1 as i32;
    PhysicalPosition::new(pos.x.clamp(mp.x, max_x.max(mp.x)), pos.y.clamp(mp.y, max_y.max(mp.y)))
}

/// Renders `scene` into the surface's window, sized to the scene, with its
/// top-left at `pos`.
/// "68% · 65%": the pinned agents' percentages, for the menu bar.
fn menu_bar_title(vm: &ViewModel) -> String {
    vm.compact
        .pins
        .iter()
        .filter_map(|p| p.percentage.clone())
        .collect::<Vec<_>>()
        .join(" · ")
}

fn paint(
    s: &mut Surface,
    scene: Scene,
    scale: f32,
    pos: PhysicalPosition<i32>,
    renderer: &mut Renderer,
    text: &mut TextEngine,
) {
    let (w, h) = pixel_size(&scene, scale);
    if !window::RESIZE_BY_PRESENT && s.window.inner_size() != PhysicalSize::new(w, h) {
        let _ = s.window.request_inner_size(PhysicalSize::new(w, h));
    }
    let pm = renderer.render(&scene, scale, text);
    s.presenter.present(&s.window, pm, Some(pos));
    s.scene = Some(scene);
}

impl Shell {
    fn pal(&self) -> &'static Palette {
        Palette::for_pref(self.settings.theme, self.system_dark)
    }

    fn surface(&self, kind: Kind) -> Option<&Surface> {
        match kind {
            Kind::Widget => self.widget.as_ref(),
            Kind::Menu => self.menu_win.as_ref(),
            Kind::Settings => self.settings_win.as_ref(),
        }
    }

    fn surface_mut(&mut self, kind: Kind) -> Option<&mut Surface> {
        match kind {
            Kind::Widget => self.widget.as_mut(),
            Kind::Menu => self.menu_win.as_mut(),
            Kind::Settings => self.settings_win.as_mut(),
        }
    }

    fn kind_of(&self, id: WindowId) -> Option<Kind> {
        [Kind::Widget, Kind::Menu, Kind::Settings]
            .into_iter()
            .find(|&k| self.surface(k).is_some_and(|s| s.window.id() == id))
    }

    /// Device scale of the window (or of the widget, before the window exists).
    /// The widget and its menu also follow the Size setting.
    fn scale(&self, kind: Kind) -> f32 {
        let device = self
            .surface(kind)
            .or(self.widget.as_ref())
            .map(|s| s.window.scale_factor() as f32)
            .unwrap_or(1.0);
        match kind {
            Kind::Settings => device,
            Kind::Widget => {
                let h = self.widget.as_ref().and_then(|s| s.scene.as_ref()).map(|s| s.height);
                self.fit_widget(device * self.settings.ui_scale, h)
            }
            Kind::Menu => device * self.settings.ui_scale,
        }
    }

    /// The widget's scale, made smaller when a panel that tall would not fit on its
    /// screen (a Large size on a short display, with a session list open).
    fn fit_widget(&self, scale: f32, scene_height: Option<f32>) -> f32 {
        let monitor = self.widget.as_ref().and_then(|s| s.window.current_monitor());
        match (monitor, scene_height) {
            (Some(m), Some(h)) if h > 0.0 => fit_scale(scale, h, m.size().height as f32, m.scale_factor() as f32),
            _ => scale,
        }
    }

    fn menu_view(&self) -> MenuView {
        MenuView {
            size_index: size_index(self.settings.ui_scale),
            topmost: self.settings.always_on_top,
        }
    }

    fn build_scene(&self, kind: Kind, hover: Option<Hit>) -> Option<Scene> {
        let pal = self.pal();
        Some(match kind {
            Kind::Widget => {
                let st = WidgetState { hover, ..self.wstate };
                widget::build(self.vm.as_ref()?, &st, pal, &self.text)
            }
            Kind::Menu => menu::build(&self.menu_view(), pal, &self.text, hover),
            Kind::Settings => {
                let v = SettingsView::new(self.tab, &self.settings, &self.snapshot, self.agents.clone());
                settings_ui::build(&v, pal, &self.text, hover)
            }
        })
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

    fn claude_connected(&self) -> bool {
        use crate::providers::claude::connect;
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("tg-monitor"));
        connect::settings_path().is_some_and(|p| connect::is_connected_to(&p, &exe))
    }

    fn sync_menu(&self) {
        if let Some(m) = &self.tray_menu {
            m.sync(&self.settings, self.visible, self.claude_connected());
        }
    }

    /// Rebuilds the Agents tab rows (only needed while Settings is open).
    fn refresh_agents(&mut self) {
        if self.settings_win.is_none() {
            return;
        }
        let kiro = crate::providers::cli::locate("kiro-cli", self.settings.kiro.cli_path.as_deref())
            .map(|p| settings_ui::short_path(&p, super::home_dir().as_deref()));
        let agents = settings_ui::agent_infos(&self.snapshot, &self.settings, self.claude_connected(), kiro);
        if agents != self.agents {
            self.agents = agents;
            self.redraw(Kind::Settings);
        }
    }

    /// Rebuilds the view model and redraws the widget only if something visible changed.
    fn refresh_view(&mut self, force: bool) {
        let vm = ViewModel::build(&self.snapshot, &self.settings, SystemTime::now(), self.utc_offset);
        if !force && self.vm.as_ref() == Some(&vm) {
            return;
        }
        if vm.tooltip != self.tooltip {
            self.tooltip = vm.tooltip.clone();
            if let Some(t) = &self.tray {
                let _ = t.set_tooltip(Some(&self.tooltip));
            }
        }
        self.vm = Some(vm);
        self.redraw_widget(false);
        self.sync_collapsed();
    }

    /// macOS, collapsed into the menu bar: the widget window is hidden and the
    /// menu bar icon carries the pinned agents' percentages.
    fn in_menu_bar(&self) -> bool {
        cfg!(target_os = "macos")
            && self.settings.collapse_to == CollapseTo::MenuBar
            && self.tray.is_some()
            && self.wstate.mode == WindowMode::Compact
    }

    /// The menu bar icon's text, and what a left click on it does.
    fn sync_collapsed(&mut self) {
        let Some(tray) = &self.tray else { return };
        if cfg!(target_os = "macos") {
            // In menu bar mode a left click opens the panel; the menu stays on right click.
            tray.set_show_menu_on_left_click(self.settings.collapse_to != CollapseTo::MenuBar);
        }
        let title = match (self.in_menu_bar() && self.visible, self.vm.as_ref()) {
            (true, Some(vm)) => Some(menu_bar_title(vm)).filter(|t| !t.is_empty()),
            _ => None,
        };
        if title != self.tray_title {
            tray.set_title(title.as_deref());
            self.tray_title = title;
        }
    }

    /// A left click on the menu bar icon in menu bar mode: opens the panel just
    /// under the icon, or collapses it back into the menu bar.
    fn toggle_from_menu_bar(&mut self, icon: tray_icon::Rect) {
        if !self.visible {
            self.set_visible(true);
        }
        if self.wstate.mode == WindowMode::Expanded {
            self.set_mode(WindowMode::Compact);
            return;
        }
        self.set_mode(WindowMode::Expanded);
        let Some(s) = self.widget.as_ref() else { return };
        let size = s.window.outer_size();
        let mg = (shadow_margin() as f64 * s.window.scale_factor() * self.settings.ui_scale as f64) as i32;
        // Centred under the icon, the panel's top edge just below the menu bar.
        let pos = PhysicalPosition::new(
            (icon.position.x + icon.size.width as f64 / 2.0) as i32 - size.width as i32 / 2,
            (icon.position.y + icon.size.height as f64) as i32 + 4 - mg,
        );
        let pos = clamp_to(s.window.current_monitor().as_ref(), pos, (size.width, size.height));
        s.window.set_outer_position(pos);
        s.window.focus_window();
    }

    fn redraw(&mut self, kind: Kind) {
        match kind {
            Kind::Widget => self.redraw_widget(false),
            Kind::Menu | Kind::Settings => {
                let Some(s) = self.surface(kind) else { return };
                let pos = s.window.outer_position().unwrap_or_default();
                let hover = s.controller.hover;
                let Some(scene) = self.build_scene(kind, hover) else {
                    return;
                };
                let scale = self.scale(kind);
                let s = match kind {
                    Kind::Menu => self.menu_win.as_mut(),
                    _ => self.settings_win.as_mut(),
                };
                if let Some(s) = s {
                    paint(s, scene, scale, pos, &mut self.renderer, &mut self.text);
                }
            }
        }
    }

    fn redraw_all(&mut self) {
        self.redraw_widget(false);
        self.redraw(Kind::Menu);
        self.redraw(Kind::Settings);
    }

    /// Redraws the widget. The window keeps its place: it moves only to keep the
    /// pill still while the hover card opens above or around it, or (with `clamp`)
    /// to stay on screen after a mode or size change.
    fn redraw_widget(&mut self, clamp: bool) {
        let Some(s) = self.widget.as_ref() else { return };
        let hover = s.controller.hover;
        let Some(scene) = self.build_scene(Kind::Widget, hover) else {
            return;
        };
        if !self.visible || self.in_menu_bar() {
            // Keep hit regions current, but skip rasterizing for a hidden window.
            if let Some(s) = self.widget.as_mut() {
                s.scene = Some(scene);
            }
            return;
        }
        let base = s.window.scale_factor() as f32 * self.settings.ui_scale;
        let scale = self.fit_widget(base, Some(scene.height));
        let window = &s.window;
        let mut pos = window.outer_position().unwrap_or_default();
        let monitor = window.current_monitor();
        let size = pixel_size(&scene, scale);

        // Where the pill sits inside the window, relative to its place without a card.
        let mut offset = match (self.wstate.mode, self.wstate.card, self.vm.as_ref()) {
            (WindowMode::Compact, Some(side), Some(vm)) => {
                let (dx, dy) = widget::card_geometry(vm, side, &self.text);
                ((dx * scale).round() as i32, (dy * scale).round() as i32)
            }
            _ => (0, 0),
        };
        pos.x -= offset.0 - self.card_offset.0;
        pos.y -= offset.1 - self.card_offset.1;
        if let Some(p) = self.place_at.take() {
            pos = p;
        } else if let Some((old_pos, old_size)) = self.resize_anchor.take() {
            pos = anchored(
                monitor.as_ref().map(|m| (m.position(), m.size())),
                old_pos,
                old_size,
                size,
            );
        }
        if self.wstate.card.is_some() {
            // An open card must not run off the screen sideways: shift the whole
            // window, and remember it so closing the card puts the pill back.
            let clamped = clamp_to(monitor.as_ref(), pos, size);
            offset.0 += pos.x - clamped.x;
            pos.x = clamped.x;
        } else if clamp {
            pos = clamp_to(monitor.as_ref(), pos, size);
        }
        self.card_offset = offset;

        if let Some(s) = self.widget.as_mut() {
            paint(s, scene, scale, pos, &mut self.renderer, &mut self.text);
            self.presents += 1;
        }
    }

    fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
        self.settings.visible = visible;
        if !visible {
            self.close_menu();
            self.close_card();
        }
        let shown = visible && !self.in_menu_bar();
        if let Some(s) = &self.widget {
            s.window.set_visible(shown);
        }
        if visible {
            self.refresh_view(true);
        }
        self.sync_collapsed();
        self.sync_menu();
        self.schedule_save();
    }

    fn set_mode(&mut self, mode: WindowMode) {
        if mode == self.wstate.mode {
            return;
        }
        // Close the card first so the pill returns to its own place.
        self.close_card();
        let before = self
            .widget
            .as_ref()
            .and_then(|s| Some((s.window.outer_position().ok()?, s.window.outer_size())));
        self.wstate.mode = mode;
        self.wstate.confirm = None;
        self.wstate.context = None;
        self.settings.mode = mode;
        if let Some(s) = self.widget.as_mut() {
            s.controller.reset();
        }
        self.resize_anchor = before;
        // A panel that was not moved collapses to the exact place of its pill.
        let home = self.pill_home.take();
        if mode == WindowMode::Compact
            && let (Some((pill, panel)), Some((now, _))) = (home, before)
            && panel == now
        {
            self.resize_anchor = None;
            self.place_at = Some(pill);
        }
        self.redraw_widget(true);
        if mode == WindowMode::Expanded
            && let (Some((pill, _)), Some(s)) = (before, self.widget.as_ref())
            && let Ok(panel) = s.window.outer_position()
        {
            self.pill_home = Some((pill, panel));
        }
        if let Some(s) = &self.widget {
            s.window.set_visible(self.visible && !self.in_menu_bar());
        }
        self.sync_collapsed();
        self.sync_menu();
        self.schedule_save();
    }

    fn set_size(&mut self, scale: f32) {
        self.settings.ui_scale = scale;
        self.resize_anchor = self
            .widget
            .as_ref()
            .and_then(|s| Some((s.window.outer_position().ok()?, s.window.outer_size())));
        self.pill_home = None;
        self.redraw_widget(true);
        self.redraw(Kind::Menu);
        self.settings_changed(false);
    }

    fn set_topmost(&mut self, on: bool) {
        self.settings.always_on_top = on;
        for k in [Kind::Widget, Kind::Menu, Kind::Settings] {
            if let Some(s) = self.surface(k) {
                s.window.set_window_level(level(on || k == Kind::Menu));
            }
        }
        self.settings_changed(false);
    }

    fn set_click_through(&mut self, on: bool) {
        self.settings.click_through = on;
        self.close_card();
        if let Some(s) = self.widget.as_mut() {
            let _ = s.window.set_cursor_hittest(!on);
            s.controller.pointer_left();
        }
        self.settings_changed(false);
    }

    fn toggle_launch_at_login(&mut self) {
        let want = !system::is_launch_at_login();
        match system::set_launch_at_login(want) {
            Ok(()) => self.settings.launch_at_login = want,
            Err(e) => tracing::warn!("cannot change launch at login: {e}"),
        }
        self.settings_changed(false);
    }

    /// After any settings change: save, tell the worker if it cares, and redraw.
    fn settings_changed(&mut self, worker: bool) {
        if worker && let Some(w) = &self.worker {
            w.send(WorkerCommand::UpdateSettings(Box::new(self.settings.clone())));
        }
        self.refresh_view(true);
        self.redraw(Kind::Menu);
        self.redraw(Kind::Settings);
        self.sync_menu();
        self.schedule_save();
    }

    // ----- Hover card -----

    fn show_card(&mut self) {
        if self.wstate.mode != WindowMode::Compact || self.wstate.card.is_some() || !self.visible {
            return;
        }
        let (Some(s), Some(vm)) = (self.widget.as_ref(), self.vm.as_ref()) else {
            return;
        };
        // Below the pill, unless that would leave the screen.
        let scale = self.scale(Kind::Widget);
        let (_, card_h) = widget::card_geometry(vm, CardSide::Above, &self.text);
        let pos = s.window.outer_position().unwrap_or_default();
        let bottom = pos.y + s.window.outer_size().height as i32 + (card_h * scale) as i32;
        let side = match s.window.current_monitor() {
            Some(m) if bottom > m.position().y + m.size().height as i32 => CardSide::Above,
            _ => CardSide::Below,
        };
        self.wstate.card = Some(side);
        self.redraw_widget(false);
    }

    fn close_card(&mut self) {
        self.card_due = None;
        if self.wstate.card.take().is_some() {
            self.redraw_widget(false);
        }
    }

    // ----- Refresh -----

    fn refresh_usage(&mut self) {
        if let Some(w) = &self.worker {
            w.send(WorkerCommand::RefreshNow);
        }
        self.refreshing = Some(Refreshing {
            started: Instant::now(),
            wall: SystemTime::now(),
            answered: false,
        });
        self.wstate.refreshing = true;
        self.redraw_widget(false);
    }

    fn refresh_tick(&mut self, now: Instant) -> Option<Instant> {
        let r = self.refreshing.as_ref()?;
        let end = if r.answered {
            r.started + REFRESH_MIN
        } else {
            r.started + REFRESH_MAX
        };
        if now < end {
            return Some(end);
        }
        self.refreshing = None;
        self.wstate.refreshing = false;
        self.redraw_widget(false);
        None
    }

    // ----- Gear menu -----

    /// Opens the gear menu under the gear button, or at the pointer.
    fn open_menu(&mut self, el: &ActiveEventLoop, at_pointer: bool) {
        if self.menu_win.is_some() {
            self.close_menu();
            return;
        }
        let Some(w) = self.widget.as_ref() else { return };
        let scale = self.scale(Kind::Menu);
        let scene = menu::build(&self.menu_view(), self.pal(), &self.text, None);
        let size = pixel_size(&scene, scale);
        let wpos = w.window.outer_position().unwrap_or_default();
        let wscene = w.scene.as_ref();
        let gear = wscene.and_then(|sc| sc.hit_rect(Hit::Settings));
        let mg = shadow_margin();
        let mut pos = match (at_pointer, gear, wscene) {
            (false, Some(gear), Some(sc)) => PhysicalPosition::new(
                // Right edges of the two panels line up; the menu opens just under the gear.
                wpos.x + ((sc.width - scene.width) * scale).round() as i32,
                wpos.y + ((gear.bottom() + 6.0 - mg) * scale).round() as i32,
            ),
            _ => {
                let (cx, cy) = w.controller.cursor();
                PhysicalPosition::new(wpos.x + ((cx - mg) * scale) as i32, wpos.y + ((cy - mg) * scale) as i32)
            }
        };
        let monitor = w.window.current_monitor();
        if let Some(m) = &monitor {
            // Not enough room below: open upwards from the anchor.
            let bottom = m.position().y + m.size().height as i32;
            if pos.y + size.1 as i32 > bottom {
                pos.y = (pos.y - size.1 as i32).max(m.position().y);
            }
        }
        let pos = clamp_to(monitor.as_ref(), pos, size);
        let Some(mut s) = self.create_surface(el, "TG Monitor menu", size, pos, true, false) else {
            return;
        };
        paint(&mut s, scene, scale, pos, &mut self.renderer, &mut self.text);
        s.window.set_visible(true);
        self.menu_focused = false;
        s.window.focus_window();
        self.menu_win = Some(s);
    }

    fn close_menu(&mut self) {
        if self.menu_win.take().is_some() {
            self.menu_closed_at = Some(Instant::now());
        }
    }

    // ----- Settings window -----

    fn open_settings(&mut self, el: &ActiveEventLoop) {
        self.close_menu();
        if let Some(s) = &self.settings_win {
            s.window.focus_window();
            return;
        }
        let Some(w) = self.widget.as_ref() else { return };
        let scale = w.window.scale_factor() as f32;
        let monitor = w.window.current_monitor();
        // Agents need the window to exist for refresh_agents; build them directly.
        let kiro = crate::providers::cli::locate("kiro-cli", self.settings.kiro.cli_path.as_deref())
            .map(|p| settings_ui::short_path(&p, super::home_dir().as_deref()));
        self.agents = settings_ui::agent_infos(&self.snapshot, &self.settings, self.claude_connected(), kiro);
        let Some(scene) = self.build_scene(Kind::Settings, None) else {
            return;
        };
        let size = pixel_size(&scene, scale);
        let pos = match &monitor {
            Some(m) => PhysicalPosition::new(
                m.position().x + (m.size().width as i32 - size.0 as i32) / 2,
                m.position().y + (m.size().height as i32 - size.1 as i32) / 3,
            ),
            None => PhysicalPosition::new(120, 120),
        };
        let pos = clamp_to(monitor.as_ref(), pos, size);
        let Some(mut s) = self.create_surface(el, "TG Monitor settings", size, pos, true, true) else {
            return;
        };
        paint(&mut s, scene, scale, pos, &mut self.renderer, &mut self.text);
        s.window.set_visible(true);
        s.window.focus_window();
        self.settings_win = Some(s);
    }

    fn close_settings(&mut self) {
        self.settings_win = None;
        self.choice_menu = None;
        self.choices.clear();
    }

    /// A native dropdown at the pointer for one of the Settings selects.
    fn show_choices(&mut self, items: Vec<(String, bool, Choice)>) {
        let Some(s) = &self.settings_win else { return };
        let menu = Menu::new();
        let mut ids = Vec::new();
        for (label, checked, choice) in items {
            let item = CheckMenuItem::new(label, true, checked, None);
            ids.push((item.id().clone(), choice));
            let _ = menu.append(&item);
        }
        self.choices = ids;
        window::show_context_menu(&s.window, &menu);
        // Kept alive until the next dropdown: the selection arrives as an event.
        self.choice_menu = Some(menu);
    }

    fn apply_choice(&mut self, choice: Choice) {
        match choice {
            Choice::Pill(id) => {
                self.settings.toggle_pill(id);
                self.settings_changed(false);
            }
            Choice::Scan(secs) => {
                self.settings.process_scan_secs = secs;
                self.settings_changed(true);
            }
            Choice::Usage(secs) => {
                self.settings.usage_refresh_secs = secs;
                self.settings_changed(true);
            }
        }
    }

    fn create_surface(
        &mut self,
        el: &ActiveEventLoop,
        title: &str,
        size: (u32, u32),
        pos: PhysicalPosition<i32>,
        on_top: bool,
        draggable: bool,
    ) -> Option<Surface> {
        let attrs = WindowAttributes::default()
            .with_title(title)
            .with_decorations(false)
            .with_resizable(false)
            .with_visible(false)
            .with_window_level(level(on_top))
            .with_inner_size(PhysicalSize::new(size.0, size.1))
            .with_position(pos);
        let window = match el.create_window(window::platform_attributes(attrs)) {
            Ok(w) => w,
            Err(e) => {
                tracing::error!("cannot create window: {e}");
                return None;
            }
        };
        window::configure(&window);
        Some(Surface {
            window,
            presenter: window::Presenter::new(),
            controller: Controller::new(draggable),
            scene: None,
            size_fixed_at: None,
        })
    }

    // ----- Clicks -----

    fn widget_command(&mut self, el: &ActiveEventLoop, cmd: WidgetCommand) {
        match cmd {
            WidgetCommand::SetMode(m) => self.set_mode(m),
            WidgetCommand::ShowMenu => {
                let just_closed = self.menu_closed_at.is_some_and(|t| t.elapsed() < MENU_REOPEN_GUARD);
                if !just_closed {
                    self.open_menu(el, false);
                }
            }
            WidgetCommand::Refresh => self.refresh_usage(),
            WidgetCommand::Setup(id) => self.run_setup(id),
            WidgetCommand::ToggleSessions(id) => {
                self.wstate.toggle_sessions(id);
                self.redraw_widget(true);
            }
            WidgetCommand::AskStop(pid) => {
                self.wstate.confirm = Some(pid);
                self.redraw_widget(true);
            }
            WidgetCommand::CancelStop => {
                self.wstate.confirm = None;
                self.redraw_widget(true);
            }
            WidgetCommand::Stop(pid) => {
                self.wstate.confirm = None;
                if let Some(w) = &self.worker {
                    w.send(WorkerCommand::StopSession(pid));
                }
                self.redraw_widget(true);
            }
            WidgetCommand::ToggleContext(pid) => {
                self.wstate.context = if self.wstate.context == Some(pid) {
                    None
                } else {
                    Some(pid)
                };
                self.redraw_widget(true);
            }
            WidgetCommand::Dismiss => {}
            WidgetCommand::OpenFolder(pid) => {
                if let Some(cwd) = self.snapshot.session(pid).and_then(|(_, s)| s.cwd.clone()) {
                    system::open_path(&cwd);
                }
            }
        }
    }

    /// A click on a control of the gear menu or the Settings window.
    fn on_hit(&mut self, el: &ActiveEventLoop, hit: Hit) {
        match hit {
            Hit::Size(i) => {
                if let Some((_, s)) = SIZES.get(i as usize) {
                    self.set_size(*s);
                }
            }
            Hit::Collapse => self.set_mode(WindowMode::Compact),
            Hit::ToggleTopmost => self.set_topmost(!self.settings.always_on_top),
            Hit::Refresh => self.refresh_usage(),
            Hit::OpenSettings => self.open_settings(el),
            Hit::OpenDataFolder => system::open_path(&self.data_dir),
            Hit::HideWidget => self.set_visible(false),
            Hit::Quit => {
                self.save_now();
                el.exit();
            }
            Hit::Close => self.close_settings(),
            Hit::Tab(t) => {
                self.tab = t;
                if t == SettingsTab::Agents {
                    self.refresh_agents();
                }
                if let Some(s) = self.settings_win.as_mut() {
                    s.controller.reset();
                }
                self.redraw(Kind::Settings);
            }
            Hit::Theme(t) => {
                self.settings.theme = t;
                self.settings_changed(false);
            }
            Hit::Footer(f) => {
                self.settings.footer = f;
                self.settings_changed(false);
            }
            Hit::CollapseTo(c) => {
                self.settings.collapse_to = c;
                self.sync_collapsed();
                self.settings_changed(false);
            }
            Hit::PillProvider => {
                let pinned = self.settings.pill_ids();
                let items = self
                    .snapshot
                    .providers
                    .iter()
                    .filter(|p| p.installed && !self.settings.provider(p.id).disabled)
                    .map(|p| (p.display_name.to_owned(), pinned.contains(&p.id), Choice::Pill(p.id)))
                    .collect();
                self.show_choices(items);
            }
            Hit::ToggleClickThrough => self.set_click_through(!self.settings.click_through),
            Hit::ToggleLaunchAtLogin => self.toggle_launch_at_login(),
            Hit::ScanInterval => {
                let cur = self.settings.process_scan_secs;
                let items = settings_ui::SCAN_CHOICES
                    .iter()
                    .map(|&s| (settings_ui::scan_label(s), s == cur, Choice::Scan(s)))
                    .collect();
                self.show_choices(items);
            }
            Hit::UsageInterval => {
                let cur = self.settings.usage_refresh_secs;
                let items = settings_ui::USAGE_CHOICES
                    .iter()
                    .map(|&s| (settings_ui::usage_label(s), s == cur, Choice::Usage(s)))
                    .collect();
                self.show_choices(items);
            }
            Hit::AgentAction(id) => self.agent_action(id),
            Hit::AgentShow(id) => {
                let p = self.settings.provider_mut(id);
                p.disabled = !p.disabled;
                self.refresh_agents();
                self.settings_changed(true);
            }
            Hit::Settings
            | Hit::Minimize
            | Hit::Expand
            | Hit::Setup(_)
            | Hit::Sessions(_)
            | Hit::SessionRow(_)
            | Hit::SessionFolder(_)
            | Hit::SessionStop(_)
            | Hit::SessionConfirm(_)
            | Hit::SessionCancel
            | Hit::SessionContext(_) => {}
        }
    }

    fn agent_action(&mut self, id: ProviderId) {
        let label = self.agents.iter().find(|a| a.id == id).and_then(|a| a.action);
        match (id, label) {
            (ProviderId::Claude, _) => self.toggle_claude_connection(),
            (ProviderId::Kiro, Some("Get CLI")) => system::open_path(Path::new(KIRO_CLI_DOCS)),
            (ProviderId::Kiro, Some(_)) => self.kiro_login(),
            _ => {}
        }
        self.refresh_agents();
    }

    fn command(&mut self, cmd: MenuCommand, el: &ActiveEventLoop) {
        match cmd {
            MenuCommand::ToggleVisible => self.set_visible(!self.visible),
            MenuCommand::ToggleCompact => self.set_mode(self.wstate.mode.toggled()),
            MenuCommand::ToggleTopmost => self.set_topmost(!self.settings.always_on_top),
            MenuCommand::ToggleClickThrough => self.set_click_through(!self.settings.click_through),
            MenuCommand::ToggleLaunchAtLogin => self.toggle_launch_at_login(),
            MenuCommand::Size(s) => self.set_size(s),
            MenuCommand::Refresh => self.refresh_usage(),
            MenuCommand::OpenSettings => {
                if !self.visible {
                    self.set_visible(true);
                }
                self.open_settings(el);
            }
            MenuCommand::ClaudeSetup => self.toggle_claude_connection(),
            MenuCommand::OpenDataFolder => system::open_path(&self.data_dir),
            MenuCommand::Install => self.offer_install(el),
            MenuCommand::Quit => {
                self.save_now();
                el.exit();
            }
        }
    }

    /// Asks to install this copy; on yes, installs it, quits, and starts the copy.
    fn offer_install(&mut self, el: &ActiveEventLoop) {
        self.install_offer_at = None;
        if !self.settings.install_offered {
            self.settings.install_offered = true;
            self.schedule_save();
        }
        let (source, target) = match self.placement.clone() {
            Placement::Portable { source, target } => (source, target),
            Placement::Installed => {
                // Installed by hand (dragged to Applications): only launch at login is missing.
                if !self.settings.launch_at_login
                    && system::confirm(
                        "Start with your computer",
                        "Start TG Monitor automatically when you sign in? You can change this later in Settings.",
                        "Turn on",
                    )
                {
                    self.toggle_launch_at_login();
                }
                return;
            }
            Placement::Unsupported => return,
        };
        let place = if cfg!(windows) {
            "It is added to the Start menu and to Settings > Apps."
        } else {
            "It is added to Applications."
        };
        let question = format!(
            "TG Monitor is running from a downloaded file, so it does not start again after a restart.\n\n\
             Install it to {}? {place} It then starts when you sign in. Your settings are kept, and you can \
             delete the downloaded file afterwards.",
            install::target_folder(&target),
        );
        if !system::confirm("Install TG Monitor", &question, "Install") {
            return;
        }
        match install::install(&source, &target) {
            Ok(cmd) => {
                tracing::info!("installed to {}", target.display());
                self.relaunch = Some(cmd);
                self.save_now();
                el.exit();
            }
            Err(e) => {
                tracing::warn!("install failed: {e}");
                system::alert("Install TG Monitor", &format!("TG Monitor could not be installed: {e}"));
            }
        }
    }

    /// The button on a provider's row: Connect (Claude), Get CLI / Sign in (Kiro).
    fn run_setup(&mut self, id: ProviderId) {
        let Some(action) = self.snapshot.provider(id).and_then(|p| p.setup) else {
            return;
        };
        match action {
            SetupAction::ConnectClaude => self.connect_claude(),
            SetupAction::InstallKiroCli => system::open_path(Path::new(KIRO_CLI_DOCS)),
            SetupAction::SignInKiro => self.kiro_login(),
        }
    }

    fn kiro_login(&self) {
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

    fn toggle_claude_connection(&mut self) {
        use crate::providers::claude::connect;
        let Some(file) = connect::settings_path() else { return };
        if !self.claude_connected() {
            self.connect_claude();
            return;
        }
        let question = format!(
            "Remove TG Monitor from Claude Code's status line?\n\n{}\n\nYour previous status line, if you had one, is restored.",
            file.display()
        );
        if system::confirm("Disconnect Claude usage", &question, "Disconnect") {
            if let Err(e) = connect::disconnect(&file, &self.data_dir) {
                system::alert("Disconnect Claude usage", &e);
            }
            self.refresh_usage();
        }
        self.sync_menu();
        self.refresh_agents();
    }

    /// Adds the status line bridge to Claude Code's settings, after the user confirms.
    fn connect_claude(&mut self) {
        use crate::providers::claude::connect;
        let Some(file) = connect::settings_path() else { return };
        let question = format!(
            "Claude Code shares your 5-hour and weekly limits only with its status line command.\n\n\
             TG Monitor will set that command in:\n{}\n\n\
             • A backup of the file is saved first.\n\
             • Nothing else in the file changes.\n\
             • A status line you already use keeps working.\n\n\
             Connect now?",
            file.display()
        );
        if !system::confirm("Connect Claude usage", &question, "Connect") {
            return;
        }
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("tg-monitor"));
        match connect::connect(&file, &exe, &self.data_dir) {
            Ok(()) => system::alert(
                "Claude usage connected",
                "Your limits appear after your next reply in Claude Code.\n\n\
                 If you move TG Monitor to another folder, click Connect again.",
            ),
            Err(e) => {
                system::alert(
                    "Connect Claude usage",
                    &format!("{e}\n\nTG Monitor will open the manual steps instead."),
                );
                self.open_claude_setup();
            }
        }
        self.refresh_usage();
        self.sync_menu();
        self.refresh_agents();
    }

    fn open_claude_setup(&self) {
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("tg-monitor"));
        let snippet = crate::providers::claude::statusline::settings_snippet(&exe);
        let text = format!(
            "TG Monitor: Claude usage setup\n\
             ==============================\n\n\
             Claude Code reports your 5-hour and weekly limits to its status line command\n\
             (https://code.claude.com/docs/en/statusline). To let TG Monitor show them, add\n\
             this to ~/.claude/settings.json (merge it with your existing settings):\n\n\
             {snippet}\n\n\
             Already using a status line? Keep it by chaining it:\n\
             \"command\": \"<the command above> --chain <your previous command>\"\n\n\
             TG Monitor never reads credentials. It stores only the rate-limit\n\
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

    fn create_widget(&mut self, el: &ActiveEventLoop) {
        self.vm = Some(ViewModel::build(
            &self.snapshot,
            &self.settings,
            SystemTime::now(),
            self.utc_offset,
        ));
        let monitor = el.primary_monitor().or_else(|| el.available_monitors().next());
        let scale = monitor.as_ref().map(|m| m.scale_factor()).unwrap_or(1.0) as f32 * self.settings.ui_scale;
        let Some(scene) = self.build_scene(Kind::Widget, None) else {
            return;
        };
        let size = pixel_size(&scene, scale);
        let position = self.initial_position(el, size.0, size.1);
        let Some(s) = self.create_surface(el, "TG Monitor", size, position, self.settings.always_on_top, true) else {
            el.exit();
            return;
        };
        if self.settings.click_through {
            let _ = s.window.set_cursor_hittest(false);
        }
        self.system_dark = s.window.theme().map(|t| t == Theme::Dark);
        self.widget = Some(s);
        self.redraw_widget(false);
        if self.visible
            && !self.in_menu_bar()
            && let Some(s) = &self.widget
        {
            s.window.set_visible(true);
        }
        self.sync_collapsed();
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

    // ----- Input -----

    fn pointer_event(&mut self, el: &ActiveEventLoop, kind: Kind, event: &WindowEvent) {
        let scale = self.scale(kind) as f64;
        let action = {
            let Some(s) = self.surface_mut(kind) else { return };
            let Some(scene) = s.scene.as_ref() else { return };
            match event {
                WindowEvent::CursorMoved { position, .. } => {
                    s.controller
                        .pointer_moved((position.x / scale) as f32, (position.y / scale) as f32, scene)
                }
                WindowEvent::CursorLeft { .. } => s.controller.pointer_left(),
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                } => {
                    s.controller.pointer_down(scene);
                    None
                }
                WindowEvent::MouseInput {
                    state: ElementState::Released,
                    button: MouseButton::Left,
                    ..
                } => s.controller.pointer_up(scene),
                _ => None,
            }
        };

        if kind == Kind::Widget {
            match event {
                WindowEvent::CursorMoved { .. } => {
                    if self.wstate.mode == WindowMode::Compact && self.wstate.card.is_none() && self.card_due.is_none()
                    {
                        self.card_due = Some(Instant::now() + CARD_DELAY);
                    }
                }
                WindowEvent::CursorLeft { .. } => self.close_card(),
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    ..
                } => self.card_due = None,
                WindowEvent::MouseInput {
                    state: ElementState::Released,
                    button: MouseButton::Right,
                    ..
                } => self.open_menu(el, true),
                _ => {}
            }
        }

        let Some(action) = action else { return };
        match action {
            Action::Redraw => self.redraw(kind),
            Action::StartDrag => {
                if kind == Kind::Widget {
                    self.close_card();
                    self.close_menu();
                }
                if let Some(s) = self.surface_mut(kind) {
                    let _ = s.window.drag_window();
                    s.controller.drag_finished();
                }
            }
            Action::Click(hit) => match kind {
                Kind::Widget => {
                    let cmd = widget_click(self.wstate.mode, hit);
                    // Any click but on a ring closes a pinned context card.
                    if self.wstate.context.is_some() && !matches!(cmd, Some(WidgetCommand::ToggleContext(_))) {
                        self.wstate.context = None;
                        self.redraw_widget(true);
                    }
                    if let Some(cmd) = cmd {
                        self.widget_command(el, cmd);
                    }
                }
                Kind::Menu => {
                    let Some(hit) = hit else { return };
                    // The size control and the switch stay in the menu; everything else closes it.
                    let keep_open = matches!(hit, Hit::Size(_) | Hit::ToggleTopmost);
                    if !keep_open {
                        self.close_menu();
                    }
                    self.on_hit(el, hit);
                }
                Kind::Settings => {
                    if let Some(hit) = hit {
                        self.on_hit(el, hit);
                    }
                }
            },
        }
    }

    fn key_event(&mut self, kind: Kind, key: &Key) {
        match (kind, key) {
            (Kind::Menu, Key::Named(NamedKey::Escape)) => self.close_menu(),
            (Kind::Settings, Key::Named(NamedKey::Escape)) => self.close_settings(),
            (Kind::Widget, Key::Named(NamedKey::Escape))
                if self.wstate.confirm.is_some() || self.wstate.context.is_some() =>
            {
                self.wstate.confirm = None;
                self.wstate.context = None;
                self.redraw_widget(true);
            }
            (Kind::Widget, Key::Character(c)) if c.eq_ignore_ascii_case("m") => {
                let primary = if cfg!(target_os = "macos") {
                    self.modifiers.super_key() || self.modifiers.control_key()
                } else {
                    self.modifiers.control_key()
                };
                if primary && !self.modifiers.alt_key() {
                    self.set_mode(self.wstate.mode.toggled());
                }
            }
            _ => {}
        }
    }

    /// One step of the bench UI walk: records the windows as the previous step
    /// left them, then takes the next step.
    fn walk_tick(&mut self, el: &ActiveEventLoop, now: Instant) {
        let Some(walk) = self.bench.as_ref().and_then(|b| b.walk.as_ref()) else {
            return;
        };
        if now < walk.next_at || walk.step >= WALK_STEPS.len() {
            return;
        }
        let step = walk.step;
        let label = WALK_STEPS[step];
        let mut windows = Vec::new();
        let mut area: Option<(i32, i32, i32, i32)> = None;
        for kind in [Kind::Widget, Kind::Menu, Kind::Settings] {
            let scale = self.scale(kind);
            let Some(s) = self.surface(kind) else { continue };
            let Some(scene) = &s.scene else { continue };
            let frame = pixel_size(scene, scale);
            let outer = s.window.outer_size();
            let pos = s.window.outer_position().unwrap_or_default();
            let ok = outer == PhysicalSize::new(frame.0, frame.1);
            if !ok {
                tracing::warn!(
                    "walk {label}: {kind:?} window {}x{} but frame {}x{}",
                    outer.width,
                    outer.height,
                    frame.0,
                    frame.1
                );
            }
            let (x0, y0, x1, y1) = (
                pos.x,
                pos.y,
                pos.x + outer.width.max(frame.0) as i32,
                pos.y + outer.height.max(frame.1) as i32,
            );
            area = Some(match area {
                None => (x0, y0, x1, y1),
                Some(a) => (a.0.min(x0), a.1.min(y0), a.2.max(x1), a.3.max(y1)),
            });
            let inner = s.window.inner_size();
            windows.push(serde_json::json!({
                "kind": format!("{kind:?}"),
                "frame": [frame.0, frame.1],
                "outer": [outer.width, outer.height],
                "inner": [inner.width, inner.height],
                "pos": [pos.x, pos.y],
                "ok": ok,
            }));
        }
        #[cfg(target_os = "windows")]
        if let Some((x0, y0, x1, y1)) = area {
            let m = 16;
            let path = std::path::PathBuf::from(format!("walk-{step:02}-{label}.bmp"));
            if let Err(e) = window::capture_screen(x0 - m, y0 - m, x1 - x0 + 2 * m, y1 - y0 + 2 * m, &path) {
                tracing::warn!("walk capture: {e}");
            }
        }
        #[cfg(not(target_os = "windows"))]
        let _ = area;
        let record =
            serde_json::json!({ "step": label, "mode": format!("{:?}", self.wstate.mode), "windows": windows });
        println!("WALK {record}");
        // The next step.
        match WALK_STEPS.get(step + 1).copied() {
            Some("compact") => self.set_mode(WindowMode::Compact),
            Some("expanded") => self.set_mode(WindowMode::Expanded),
            Some("large") => self.set_size(1.25),
            Some("small") => self.set_size(1.0),
            Some("settings") => self.open_settings(el),
            Some("settings-agents") => {
                self.tab = SettingsTab::Agents;
                self.redraw(Kind::Settings);
            }
            Some("menu") => {
                self.close_settings();
                self.open_menu(el, false);
            }
            Some("done") => self.close_menu(),
            _ => {}
        }
        if let Some(w) = self.bench.as_mut().and_then(|b| b.walk.as_mut()) {
            w.results.push(record);
            w.step += 1;
            w.next_at = now + WALK_GAP;
        }
    }

    fn bench_tick(&mut self, el: &ActiveEventLoop) {
        let now = Instant::now();
        self.walk_tick(el, now);
        let Some(b) = self.bench.as_mut() else { return };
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
        let window = self.widget.as_ref().map(|s| &s.window);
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
            "window_px": window.map(|w| { let s = w.inner_size(); [s.width, s.height] }),
            "scale_factor": window.map(|w| w.scale_factor()),
            "font_loaded": self.text.has_font(),
            "machine_cpu_percent": self.snapshot.machine.cpu_percent,
            "machine_memory_used": self.snapshot.machine.memory_used,
            "sessions": sessions,
            "usage": usage,
            "walk": b.walk.as_ref().map(|w| serde_json::Value::Array(w.results.clone())),
        });
        println!("BENCH_RESULT {report}");
        let _ = std::fs::write("bench.json", serde_json::to_string_pretty(&report).unwrap_or_default());
        el.exit();
    }
}

impl ApplicationHandler<UserEvent> for Shell {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.widget.is_some() {
            return;
        }
        // On macOS, tray and hotkey must be created once the event loop runs.
        let menu = AppMenu::new(&self.settings, self.placement.can_install());
        self.tray = super::tray::build_tray(&menu.menu);
        self.tray_menu = Some(menu);
        self.hotkey = Hotkey::register();
        self.create_widget(el);
        self.sync_menu();
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(kind) = self.kind_of(id) else { return };
        match &event {
            WindowEvent::CursorMoved { .. } | WindowEvent::CursorLeft { .. } | WindowEvent::MouseInput { .. } => {
                self.pointer_event(el, kind, &event)
            }
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::KeyboardInput { event: key, .. } if key.state == ElementState::Pressed => {
                self.key_event(kind, &key.logical_key)
            }
            WindowEvent::Focused(true) if kind == Kind::Menu => self.menu_focused = true,
            WindowEvent::Focused(false) if kind == Kind::Menu && self.menu_focused => self.close_menu(),
            WindowEvent::Moved(pos) if kind == Kind::Widget => {
                if self.visible && self.bench.is_none() {
                    // Save the pill's own place, not the one shifted for its card.
                    self.settings.position = Some(SavedPosition {
                        x: pos.x + self.card_offset.0,
                        y: pos.y + self.card_offset.1,
                    });
                    self.schedule_save();
                }
            }
            WindowEvent::ThemeChanged(t) => {
                let dark = Some(*t == Theme::Dark);
                if dark != self.system_dark {
                    self.system_dark = dark;
                    self.redraw_all();
                }
            }
            WindowEvent::ScaleFactorChanged { .. } => self.redraw(kind),
            // Something else (a late async resize from winit, a DPI change) gave the
            // window a size other than the frame's: present again so they match.
            WindowEvent::Resized(_) if window::RESIZE_BY_PRESENT => {
                let scale = self.scale(kind);
                if let Some(s) = self.surface_mut(kind)
                    && let Some(scene) = &s.scene
                    && s.size_fixed_at.is_none_or(|t| t.elapsed() > Duration::from_millis(250))
                {
                    let (w, h) = pixel_size(scene, scale);
                    let now = s.window.outer_size();
                    if now != PhysicalSize::new(w, h) {
                        s.size_fixed_at = Some(Instant::now());
                        tracing::info!(
                            "{kind:?} window is {}x{}, frame is {w}x{h}: presenting again",
                            now.width,
                            now.height
                        );
                        self.redraw(kind);
                    }
                }
            }
            WindowEvent::CloseRequested => match kind {
                Kind::Widget => self.set_visible(false),
                Kind::Menu => self.close_menu(),
                Kind::Settings => self.close_settings(),
            },
            WindowEvent::Destroyed if kind == Kind::Widget => el.exit(),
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
                if let Some(r) = self.refreshing.as_mut()
                    && s.providers.iter().any(|p| p.last_updated.is_some_and(|t| t >= r.wall))
                {
                    r.answered = true;
                }
                self.snapshot = s;
                self.refresh_view(false);
                if self.tab == SettingsTab::Agents {
                    self.refresh_agents();
                }
            }
            UserEvent::Menu(id) => {
                if let Some((_, choice)) = self.choices.iter().find(|(cid, _)| *cid == id) {
                    let choice = *choice;
                    self.apply_choice(choice);
                } else if let Some(cmd) = self.tray_menu.as_ref().and_then(|m| m.command(&id)) {
                    self.command(cmd, el);
                }
            }
            UserEvent::Tray(e) => {
                if !super::tray::is_primary_click(&e) {
                } else if !cfg!(target_os = "macos") {
                    self.set_visible(!self.visible);
                } else if self.settings.collapse_to == CollapseTo::MenuBar
                    && let tray_icon::TrayIconEvent::Click { rect, .. } = e
                {
                    self.toggle_from_menu_bar(rect);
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
        let now = Instant::now();
        if self.save_at.is_some_and(|t| now >= t) {
            self.save_now();
        }
        if self.card_due.is_some_and(|t| now >= t) {
            self.card_due = None;
            self.show_card();
        }
        if self.install_offer_at.is_some_and(|t| now >= t) {
            if self.menu_win.is_some() || self.settings_win.is_some() {
                // Not over an open menu or Settings: ask a little later.
                self.install_offer_at = Some(now + INSTALL_OFFER_DELAY);
            } else {
                self.offer_install(el);
            }
        }
        let refresh_wake = self.refresh_tick(now);
        self.bench_tick(el);
        // Not while the menu or Settings is open: they overlap the widget and
        // raising it would cover them.
        let others_open = self.menu_win.is_some() || self.settings_win.is_some();
        if self.visible && self.settings.always_on_top && !others_open && now >= self.top_check_at {
            self.top_check_at = now + TOP_CHECK;
            if let Some(s) = &self.widget {
                window::keep_on_top(&s.window);
            }
        }
        let mut wake: Option<Instant> = None;
        let mut at = |t: Option<Instant>| {
            if let Some(t) = t {
                wake = Some(wake.map_or(t, |w| w.min(t)));
            }
        };
        if self.visible && self.settings.always_on_top {
            at(Some(self.top_check_at));
        }
        at(self.save_at);
        at(self.card_due);
        at(self.install_offer_at);
        at(refresh_wake);
        if let Some(w) = self.bench.as_ref().and_then(|b| b.walk.as_ref())
            && w.step < WALK_STEPS.len()
        {
            at(Some(w.next_at));
        }
        if let Some(b) = &self.bench {
            at(Some(if b.presents_at_warmup.is_none() {
                b.started + BENCH_WARMUP
            } else {
                b.until
            }));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tall_panel_shrinks_to_fit_the_screen() {
        // 1366×768 at 125 %, size Large: a 700 px panel does not fit at 1.5.
        let s = fit_scale(1.5, 700.0, 768.0, 1.25);
        assert!(s < 1.5 && 700.0 * s <= 768.0 - 70.0 + 0.01, "{s}");
        // It fits: unchanged.
        assert_eq!(fit_scale(1.0, 600.0, 1080.0, 1.0), 1.0);
        // Never below 60 %.
        assert_eq!(fit_scale(2.0, 5000.0, 1080.0, 1.0), 1.2);
    }

    #[test]
    fn resizing_keeps_the_corner_nearest_the_screen_edges() {
        let screen = Some((PhysicalPosition::new(0, 0), PhysicalSize::new(1920, 1080)));
        let pill = PhysicalSize::new(156, 54);
        // Pill at the bottom right grows up and left; collapsing returns it.
        let p = PhysicalPosition::new(1700, 1000);
        let panel = anchored(screen, p, pill, (340, 300));
        assert_eq!(panel, PhysicalPosition::new(1700 + 156 - 340, 1000 + 54 - 300));
        assert_eq!(anchored(screen, panel, PhysicalSize::new(340, 300), (156, 54)), p);
        // Pill at the top left keeps its top-left corner.
        let q = PhysicalPosition::new(40, 40);
        assert_eq!(anchored(screen, q, pill, (340, 300)), q);
    }
}
