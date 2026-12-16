//! Settings persistence: a JSON file in the app's data directory, written atomically.

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::core::config::Settings;

pub const FILE_NAME: &str = "settings.json";

pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    pub fn new(data_dir: &Path) -> SettingsStore {
        SettingsStore {
            path: data_dir.join(FILE_NAME),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Missing or corrupt files give defaults. A corrupt file is kept as `.bak` for inspection.
    pub fn load(&self) -> Settings {
        match std::fs::read(&self.path) {
            Ok(bytes) => match serde_json::from_slice::<Settings>(&bytes) {
                Ok(s) => s.sanitized(),
                Err(e) => {
                    tracing::warn!("settings file is invalid ({e}); using defaults");
                    let _ = std::fs::rename(&self.path, self.path.with_extension("json.bak"));
                    Settings::default()
                }
            },
            Err(_) => Settings::default(),
        }
    }

    pub fn save(&self, settings: &Settings) -> std::io::Result<()> {
        let json = serde_json::to_vec_pretty(settings).map_err(std::io::Error::other)?;
        write_atomic(&self.path, &json)
    }
}

/// Writes to a temporary sibling and renames it over the target, so readers never see a partial file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::{SavedPosition, WindowMode};

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tg-monitor-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn round_trip() {
        let dir = temp_dir("settings-rt");
        let store = SettingsStore::new(&dir);
        assert_eq!(store.load(), Settings::default());
        let s = Settings {
            mode: WindowMode::Compact,
            position: Some(SavedPosition { x: 2560, y: -300 }),
            click_through: true,
            ..Settings::default()
        };
        store.save(&s).unwrap();
        assert_eq!(store.load(), s);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn corrupt_file_falls_back_and_is_preserved() {
        let dir = temp_dir("settings-corrupt");
        std::fs::create_dir_all(&dir).unwrap();
        let store = SettingsStore::new(&dir);
        std::fs::write(store.path(), b"{not json").unwrap();
        assert_eq!(store.load(), Settings::default());
        assert!(dir.join("settings.json.bak").exists());
        std::fs::remove_dir_all(dir).ok();
    }
}
