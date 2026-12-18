//! Tray (Windows notification area) / menu bar extra (macOS), the shared settings
//! menu, and the global hotkey. Built on `tray-icon`/`muda`/`global-hotkey`, which
//! use the native APIs of each OS.

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::core::config::{SIZES, Settings, WindowMode};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MenuCommand {
    ToggleVisible,
    ToggleCompact,
    ToggleTopmost,
    ToggleClickThrough,
    ToggleLaunchAtLogin,
    Size(f32),
    Refresh,
    OpenSettings,
    ClaudeSetup,
    OpenDataFolder,
    Install,
    Quit,
}

pub struct AppMenu {
    pub menu: Menu,
    show: MenuItem,
    compact: CheckMenuItem,
    topmost: CheckMenuItem,
    click_through: CheckMenuItem,
    login: CheckMenuItem,
    sizes: Vec<(CheckMenuItem, f32)>,
    refresh: MenuItem,
    settings: MenuItem,
    claude_setup: MenuItem,
    open_data: MenuItem,
    /// "Install on this computer…", only while this copy is not installed.
    install: Option<MenuItem>,
    quit: MenuItem,
}

impl AppMenu {
    pub fn new(settings: &Settings, installable: bool) -> AppMenu {
        let m = AppMenu {
            menu: Menu::new(),
            show: MenuItem::new("Hide widget", true, None),
            compact: CheckMenuItem::new("Compact mode", true, false, None),
            topmost: CheckMenuItem::new("Always on top", true, false, None),
            click_through: CheckMenuItem::new("Click-through", true, false, None),
            login: CheckMenuItem::new(
                if cfg!(target_os = "macos") {
                    "Launch at login"
                } else {
                    "Start with Windows"
                },
                true,
                false,
                None,
            ),
            sizes: SIZES
                .iter()
                .map(|(name, s)| (CheckMenuItem::new(*name, true, false, None), *s))
                .collect(),
            refresh: MenuItem::new("Refresh now", true, None),
            settings: MenuItem::new("Settings…", true, None),
            claude_setup: MenuItem::new("Connect Claude usage…", true, None),
            open_data: MenuItem::new("Open data folder", true, None),
            install: installable.then(|| MenuItem::new("Install on this computer…", true, None)),
            quit: MenuItem::new("Quit TG Monitor", true, None),
        };
        let size_menu = Submenu::new("Widget size", true);
        for (item, _) in &m.sizes {
            let _ = size_menu.append(item);
        }
        let sep = || PredefinedMenuItem::separator();
        let _ = m.menu.append_items(&[
            &m.show,
            &m.compact,
            &size_menu,
            &sep(),
            &m.topmost,
            &m.click_through,
            &m.login,
            &sep(),
            &m.refresh,
            &m.settings,
            &m.claude_setup,
            &m.open_data,
        ]);
        if let Some(install) = &m.install {
            let _ = m.menu.append_items(&[&sep(), install]);
        }
        let _ = m.menu.append_items(&[&sep(), &m.quit]);
        m.sync(settings, true, false);
        m
    }

    /// Updates check marks and labels from the current state.
    pub fn sync(&self, settings: &Settings, visible: bool, claude_connected: bool) {
        self.show.set_text(if visible { "Hide widget" } else { "Show widget" });
        self.claude_setup.set_text(if claude_connected {
            "Disconnect Claude usage…"
        } else {
            "Connect Claude usage…"
        });
        self.compact.set_checked(settings.mode == WindowMode::Compact);
        self.topmost.set_checked(settings.always_on_top);
        self.click_through.set_checked(settings.click_through);
        self.login.set_checked(settings.launch_at_login);
        for (item, s) in &self.sizes {
            item.set_checked((settings.ui_scale - s).abs() < 0.01);
        }
    }

    pub fn command(&self, id: &MenuId) -> Option<MenuCommand> {
        let is = |item_id: &MenuId| item_id == id;
        Some(if is(self.show.id()) {
            MenuCommand::ToggleVisible
        } else if is(self.compact.id()) {
            MenuCommand::ToggleCompact
        } else if is(self.topmost.id()) {
            MenuCommand::ToggleTopmost
        } else if is(self.click_through.id()) {
            MenuCommand::ToggleClickThrough
        } else if is(self.login.id()) {
            MenuCommand::ToggleLaunchAtLogin
        } else if is(self.refresh.id()) {
            MenuCommand::Refresh
        } else if is(self.settings.id()) {
            MenuCommand::OpenSettings
        } else if is(self.claude_setup.id()) {
            MenuCommand::ClaudeSetup
        } else if is(self.open_data.id()) {
            MenuCommand::OpenDataFolder
        } else if self.install.as_ref().is_some_and(|i| is(i.id())) {
            MenuCommand::Install
        } else if is(self.quit.id()) {
            MenuCommand::Quit
        } else if let Some((_, s)) = self.sizes.iter().find(|(item, _)| is(item.id())) {
            MenuCommand::Size(*s)
        } else {
            return None;
        })
    }
}

pub fn build_tray(menu: &Menu) -> Option<TrayIcon> {
    let (rgba, size, template) = super::window::tray_icon_image();
    let icon = tray_icon::Icon::from_rgba(rgba, size, size).ok()?;
    let builder = TrayIconBuilder::new()
        .with_menu(Box::new(menu.clone()))
        .with_tooltip("TG Monitor");
    #[cfg(target_os = "macos")]
    let builder = if template {
        builder.with_icon_templated(icon)
    } else {
        builder.with_icon(icon)
    };
    #[cfg(not(target_os = "macos"))]
    let builder = {
        let _ = template;
        builder.with_icon(icon)
    };
    let builder = builder
        // Windows: left click toggles the widget, right click opens the menu.
        // macOS: menu bar extras open their menu on click.
        .with_menu_on_left_click(cfg!(target_os = "macos"));
    match builder.build() {
        Ok(t) => Some(t),
        Err(e) => {
            tracing::warn!("tray icon unavailable: {e}");
            None
        }
    }
}

/// True for a completed primary-button click on the tray icon.
pub fn is_primary_click(e: &TrayIconEvent) -> bool {
    matches!(
        e,
        TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        }
    )
}

/// Ctrl+Alt+M (⌃⌥M on macOS) toggles the widget, even while it is click-through.
pub struct Hotkey {
    _manager: GlobalHotKeyManager,
    pub id: u32,
}

impl Hotkey {
    pub fn register() -> Option<Hotkey> {
        let manager = GlobalHotKeyManager::new().ok()?;
        let hk = HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyM);
        if let Err(e) = manager.register(hk) {
            tracing::warn!("global hotkey Ctrl+Alt+M unavailable: {e}");
            return None;
        }
        Some(Hotkey {
            _manager: manager,
            id: hk.id(),
        })
    }

    pub fn is_trigger(&self, e: &GlobalHotKeyEvent) -> bool {
        e.id == self.id && e.state == HotKeyState::Pressed
    }
}

/// Routes tray, menu, and hotkey events into the winit event loop.
pub fn install_event_handlers<F>(forward: F)
where
    F: Fn(super::shell::UserEvent) + Send + Sync + Clone + 'static,
{
    let f = forward.clone();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
        f(super::shell::UserEvent::Menu(e.id))
    })));
    let f = forward.clone();
    TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| f(super::shell::UserEvent::Tray(e))));
    GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
        forward(super::shell::UserEvent::Hotkey(e))
    }));
}
