pub mod history;
pub mod settings;

use std::path::Path;

/// Files the older AI Monitor build kept that are still useful: settings, the Claude
/// usage file and the user's own status line command (chained by the bridge).
const CARRIED_OVER: [&str; 4] = [
    "settings.json",
    "claude-usage.json",
    "claude-statusline-chain.txt",
    "history.db",
];

/// Moves the older build's data folder (`legacy_name`, a sibling of `dir`) to `dir`,
/// once, when `dir` does not exist yet. If the folder cannot be renamed (the old app
/// is still running, for example), the useful files are copied instead.
pub fn migrate_data_dir(dir: &Path, legacy_name: &str) {
    let Some(old) = dir.parent().map(|p| p.join(legacy_name)) else {
        return;
    };
    if dir.exists() || !old.is_dir() || old == dir {
        return;
    }
    if std::fs::rename(&old, dir).is_ok() {
        return;
    }
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    for name in CARRIED_OVER {
        let _ = std::fs::copy(old.join(name), dir.join(name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_folder_is_moved_once() {
        let root = std::env::temp_dir().join(format!("tg-monitor-migrate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let old = root.join("RustAIMonitor");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("settings.json"), "{}").unwrap();
        let new = root.join("TGMonitor");
        migrate_data_dir(&new, "RustAIMonitor");
        assert_eq!(std::fs::read_to_string(new.join("settings.json")).unwrap(), "{}");
        assert!(!old.exists());

        // A later run leaves an existing folder alone.
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("settings.json"), "{\"x\":1}").unwrap();
        migrate_data_dir(&new, "RustAIMonitor");
        assert_eq!(std::fs::read_to_string(new.join("settings.json")).unwrap(), "{}");
        std::fs::remove_dir_all(root).ok();
    }
}
