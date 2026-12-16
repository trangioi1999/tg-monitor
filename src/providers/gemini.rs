//! Gemini CLI provider: session detection only. No official usage source is known yet.

use super::{Descriptor, InstallHints, Provider, UsageContext};
use crate::core::state::{ProviderId, UsageState};
use crate::monitor::process::MatchRules;

pub static DESCRIPTOR: Descriptor = Descriptor {
    id: ProviderId::Gemini,
    display_name: "Gemini CLI",
    rules: MatchRules {
        names: &["gemini"],
        exe_contains: &["/@google/gemini-cli/"],
        script_contains: &["@google/gemini-cli"],
        exclude_exe_contains: &[],
    },
    install: InstallHints {
        commands: &["gemini"],
        apps: &[],
        home_markers: &[".gemini"],
    },
};

#[derive(Default)]
pub struct GeminiProvider {
    reported: bool,
}

impl Provider for GeminiProvider {
    fn descriptor(&self) -> &'static Descriptor {
        &DESCRIPTOR
    }

    fn poll_usage(&mut self, _ctx: &UsageContext<'_>) -> Option<UsageState> {
        if self.reported {
            return None;
        }
        self.reported = true;
        Some(UsageState::Unavailable(
            "No supported usage source for Gemini CLI".into(),
        ))
    }
}
