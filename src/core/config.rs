//! User settings. Serialized as JSON by `storage::settings`.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WindowMode {
    #[default]
    Expanded,
    Compact,
}

impl WindowMode {
    pub fn toggled(self) -> WindowMode {
        match self {
            WindowMode::Expanded => WindowMode::Compact,
            WindowMode::Compact => WindowMode::Expanded,
        }
    }
}

/// Widget size choices: label and multiplier on top of the display scale.
pub const SIZES: [(&str, f32); 3] = [("Small", 0.85), ("Normal", 1.0), ("Large", 1.2)];

/// Index into `SIZES` of the closest choice to `scale`.
pub fn size_index(scale: f32) -> usize {
    SIZES
        .iter()
        .enumerate()
        .min_by(|a, b| (a.1.1 - scale).abs().total_cmp(&(b.1.1 - scale).abs()))
        .map(|(i, _)| i)
        .unwrap_or(1)
}

/// Light or dark look. `Auto` follows the operating system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemePref {
    #[default]
    Auto,
    Dark,
    Light,
}

/// What the widget's bottom bar shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FooterMode {
    /// The whole machine's CPU and RAM.
    #[default]
    Machine,
    /// TG Monitor's own memory and CPU.
    App,
}

/// Where the widget goes when it is collapsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollapseTo {
    /// macOS: into the menu bar, as the pinned agents' percentages next to the
    /// icon. A click on it opens the panel under it.
    MenuBar,
    /// A small pill that floats on the desktop and can be dragged.
    Pill,
}

impl Default for CollapseTo {
    fn default() -> Self {
        if cfg!(target_os = "macos") {
            CollapseTo::MenuBar
        } else {
            CollapseTo::Pill
        }
    }
}

/// Saved top-left window position in physical pixels of the virtual desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedPosition {
    pub x: i32,
    pub y: i32,
}

/// Per-provider user settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProviderSettings {
    /// Hide the provider entirely.
    pub disabled: bool,
    /// Extra executable names (without `.exe`) to treat as this provider's sessions.
    pub extra_process_names: Vec<String>,
    /// Explicit CLI path used for usage queries (e.g. `kiro-cli`), when it is not on PATH.
    pub cli_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub mode: WindowMode,
    pub position: Option<SavedPosition>,
    pub always_on_top: bool,
    pub click_through: bool,
    pub visible: bool,
    pub launch_at_login: bool,
    pub theme: ThemePref,
    pub footer: FooterMode,
    /// Where the widget goes when collapsed (the menu bar is macOS only).
    pub collapse_to: CollapseTo,
    /// Widget size multiplier on top of the display scale (the "resize" control).
    pub ui_scale: f32,
    /// Seconds between process scans (clamped to 1–60).
    pub process_scan_secs: u64,
    /// Seconds between usage refreshes for providers that run a CLI (clamped to 60–3600).
    pub usage_refresh_secs: u64,
    /// Provider whose icon and headline percentage the compact pill shows.
    pub primary_provider: String,
    /// Providers pinned in the compact pill, in order, each with its percentage.
    /// The first one is `primary_provider`. Empty in older settings files.
    pub pill_providers: Vec<String>,
    /// Keep usage history in SQLite (when built with the `history` feature).
    pub record_history: bool,
    /// The offer to install this app on the computer was shown once (it stays in the tray menu).
    pub install_offered: bool,
    pub claude: ProviderSettings,
    pub kiro: ProviderSettings,
    pub codex: ProviderSettings,
    pub gemini: ProviderSettings,
    pub antigravity: ProviderSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            mode: WindowMode::Expanded,
            position: None,
            always_on_top: true,
            click_through: false,
            visible: true,
            launch_at_login: false,
            theme: ThemePref::Auto,
            footer: FooterMode::Machine,
            collapse_to: CollapseTo::default(),
            ui_scale: 1.0,
            process_scan_secs: 3,
            usage_refresh_secs: 300,
            primary_provider: "claude".into(),
            pill_providers: Vec::new(),
            record_history: true,
            install_offered: false,
            claude: ProviderSettings::default(),
            kiro: ProviderSettings::default(),
            codex: ProviderSettings::default(),
            gemini: ProviderSettings::default(),
            antigravity: ProviderSettings::default(),
        }
    }
}

impl Settings {
    /// Clamps values that would make the app misbehave (e.g. a 0 s scan loop).
    pub fn sanitized(mut self) -> Settings {
        self.process_scan_secs = self.process_scan_secs.clamp(1, 60);
        self.usage_refresh_secs = self.usage_refresh_secs.clamp(60, 3600);
        self.ui_scale = if self.ui_scale.is_finite() {
            self.ui_scale.clamp(0.75, 1.5)
        } else {
            1.0
        };
        if crate::core::state::ProviderId::from_key(&self.primary_provider).is_none() {
            self.primary_provider = "claude".into();
        }
        let mut pins: Vec<String> = Vec::new();
        for k in std::mem::take(&mut self.pill_providers) {
            if crate::core::state::ProviderId::from_key(&k).is_some() && !pins.contains(&k) {
                pins.push(k);
            }
        }
        // Empty (an older settings file): `pill_ids` falls back to `primary_provider`.
        if let Some(first) = pins.first() {
            self.primary_provider = first.clone();
        }
        self.pill_providers = pins;
        self
    }

    /// Pins or unpins a provider in the pill. The last pin cannot be removed.
    pub fn toggle_pill(&mut self, id: crate::core::state::ProviderId) {
        if self.pill_providers.is_empty() {
            self.pill_providers.push(self.primary_provider.clone());
        }
        let key = id.key().to_owned();
        if let Some(i) = self.pill_providers.iter().position(|k| *k == key) {
            if self.pill_providers.len() > 1 {
                self.pill_providers.remove(i);
            }
        } else {
            self.pill_providers.push(key);
        }
        self.primary_provider = self.pill_providers[0].clone();
    }

    pub fn pill_ids(&self) -> Vec<crate::core::state::ProviderId> {
        let ids: Vec<_> = self
            .pill_providers
            .iter()
            .filter_map(|k| crate::core::state::ProviderId::from_key(k))
            .collect();
        if ids.is_empty() {
            crate::core::state::ProviderId::from_key(&self.primary_provider)
                .into_iter()
                .collect()
        } else {
            ids
        }
    }

    pub fn provider_mut(&mut self, id: crate::core::state::ProviderId) -> &mut ProviderSettings {
        use crate::core::state::ProviderId::*;
        match id {
            Claude => &mut self.claude,
            Kiro => &mut self.kiro,
            Codex => &mut self.codex,
            Gemini => &mut self.gemini,
            Antigravity => &mut self.antigravity,
        }
    }

    pub fn provider(&self, id: crate::core::state::ProviderId) -> &ProviderSettings {
        use crate::core::state::ProviderId::*;
        match id {
            Claude => &self.claude,
            Kiro => &self.kiro,
            Codex => &self.codex,
            Gemini => &self.gemini,
            Antigravity => &self.antigravity,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_follow_spec() {
        let s = Settings::default();
        assert_eq!(s.process_scan_secs, 3);
        assert!((120..=300).contains(&s.usage_refresh_secs));
        assert!(s.always_on_top);
        assert!(!s.click_through);
    }

    #[test]
    fn sanitize_clamps_intervals_and_provider() {
        let s = Settings {
            process_scan_secs: 0,
            usage_refresh_secs: 5,
            primary_provider: "bogus".into(),
            ui_scale: 9.0,
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(s.ui_scale, 1.5);
        assert_eq!(s.process_scan_secs, 1);
        assert_eq!(s.usage_refresh_secs, 60);
        assert_eq!(s.primary_provider, "claude");
    }

    #[test]
    fn partial_json_uses_defaults() {
        let s: Settings = serde_json::from_str(r#"{"mode":"compact","position":{"x":-1200,"y":40}}"#).unwrap();
        assert_eq!(s.mode, WindowMode::Compact);
        assert_eq!(s.position, Some(SavedPosition { x: -1200, y: 40 }));
        assert_eq!(s.process_scan_secs, 3);
    }

    #[test]
    fn mode_toggle() {
        assert_eq!(WindowMode::Expanded.toggled(), WindowMode::Compact);
        assert_eq!(WindowMode::Compact.toggled(), WindowMode::Expanded);
    }
}
