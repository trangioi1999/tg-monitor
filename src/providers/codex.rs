//! Codex CLI provider: session detection only. No official usage source is known yet.

use super::{Descriptor, InstallHints, Provider, UsageContext};
use crate::core::state::{ProviderId, UsageState};
use crate::monitor::process::MatchRules;

pub static DESCRIPTOR: Descriptor = Descriptor {
    id: ProviderId::Codex,
    display_name: "Codex",
    rules: MatchRules {
        names: &["codex"],
        // npm package ships a native binary under @openai/codex/vendor/...
        exe_contains: &["/@openai/codex/"],
        script_contains: &["@openai/codex"],
        exclude_exe_contains: &["codex.app/"],
    },
    install: InstallHints {
        commands: &["codex"],
        apps: &[],
        home_markers: &[".codex"],
    },
};

#[derive(Default)]
pub struct CodexProvider {
    reported: bool,
}

impl Provider for CodexProvider {
    fn descriptor(&self) -> &'static Descriptor {
        &DESCRIPTOR
    }

    fn poll_usage(&mut self, _ctx: &UsageContext<'_>) -> Option<UsageState> {
        if self.reported {
            return None;
        }
        self.reported = true;
        Some(UsageState::Unavailable(
            "No supported usage source for Codex CLI".into(),
        ))
    }
}
