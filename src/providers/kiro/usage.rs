//! Parser for `kiro-cli chat --no-interactive "/usage"` output.
//!
//! Expected shape (ANSI and box-drawing characters stripped):
//! ```text
//! KIRO PRO
//! Monthly credits:
//! ████████░░░░ 65% (resets on 01/01)
//! (650.00 of 1000 covered in plan)
//! Bonus credits:
//! 0.00/100 credits used, expires in 88 days
//! ```
//! The parser is tolerant of layout changes. It returns an error, never a guess,
//! when the monthly figure is missing.

use crate::core::state::{UsagePeriod, UsageSource, UsageWindow};

#[derive(Debug, Clone, PartialEq)]
pub struct KiroUsage {
    pub plan: Option<String>,
    pub monthly: UsageWindow,
    pub bonus: Option<UsageWindow>,
    pub notes: Vec<String>,
}

/// A decimal number ending right before byte `end` of `s`.
fn number_before(s: &str, end: usize) -> Option<f64> {
    let head = s[..end].trim_end();
    let start = head
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_ascii_digit() || *c == '.' || *c == ',')
        .last()
        .map(|(i, _)| i)?;
    head[start..].replace(',', "").parse().ok()
}

/// A decimal number starting at the beginning of `s` (after whitespace).
fn number_after(s: &str) -> Option<f64> {
    let t = s.trim_start();
    let end = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ','))
        .unwrap_or(t.len());
    t[..end].replace(',', "").parse().ok()
}

/// First `N%` in the line.
fn percent_in(line: &str) -> Option<f64> {
    line.match_indices('%').find_map(|(i, _)| number_before(line, i))
}

/// `"(a of b covered in plan)"` → (a, b)
fn of_pair(line: &str) -> Option<(f64, f64)> {
    let i = line.find(" of ")?;
    Some((number_before(line, i)?, number_after(&line[i + 4..])?))
}

/// `"a/b credits used"` → (a, b)
fn slash_pair(line: &str) -> Option<(f64, f64)> {
    let i = line.find('/')?;
    Some((number_before(line, i)?, number_after(&line[i + 1..])?))
}

fn after<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    let lower = line.to_ascii_lowercase();
    let i = lower.find(marker)?;
    Some(line[i + marker.len()..].trim())
}

fn reset_label(line: &str) -> Option<String> {
    let rest = after(line, "resets on")?;
    let date: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '/' || *c == '-')
        .collect();
    (!date.is_empty()).then_some(date)
}

fn plan_of(lines: &[&str]) -> Option<String> {
    lines.iter().find_map(|l| {
        if let Some(rest) = after(l, "plan:") {
            let name = rest.split('|').next()?.trim();
            return (!name.is_empty()).then(|| name.to_owned());
        }
        let t = l.trim();
        let is_header = t.starts_with("KIRO ")
            && t.chars()
                .all(|c| c.is_ascii_uppercase() || c == ' ' || c == '+' || c.is_ascii_digit());
        is_header.then(|| t.to_owned())
    })
}

fn clean(text: &str) -> String {
    let stripped = super::super::cli::strip_ansi(text);
    // Drop box-drawing borders, keep block characters (they precede the percentage).
    stripped
        .chars()
        .map(|c| {
            if matches!(c, '│' | '┃' | '║' | '╭' | '╮' | '╰' | '╯' | '─' | '━') {
                ' '
            } else {
                c
            }
        })
        .collect()
}

pub fn parse(text: &str) -> Result<KiroUsage, String> {
    let cleaned = clean(text);
    let lines: Vec<&str> = cleaned.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let lower: Vec<String> = lines.iter().map(|l| l.to_ascii_lowercase()).collect();

    let monthly_idx = lower
        .iter()
        .position(|l| l.contains("monthly credits") || l.contains("credits used this month"));
    let Some(mi) = monthly_idx else {
        return Err("Unrecognized kiro-cli /usage output".into());
    };
    let bonus_idx = lower.iter().position(|l| l.contains("bonus credits"));
    let block_end = bonus_idx.filter(|&b| b > mi).unwrap_or(lines.len()).min(mi + 5);
    let block = &lines[mi..block_end];

    let pair = block.iter().find_map(|l| of_pair(l));
    let shown_pct = block.iter().find_map(|l| percent_in(l));
    // Prefer the exact `used of limit` figure. Fall back to the percentage the CLI prints.
    let percentage = pair.and_then(|(u, l)| UsageWindow::percentage_of(u, l)).or(shown_pct);
    let Some(percentage) = percentage else {
        return Err("kiro-cli /usage did not report monthly credits".into());
    };
    let monthly = UsageWindow {
        label: "Credits",
        period: UsagePeriod::Monthly,
        used: pair.map(|p| p.0),
        limit: pair.map(|p| p.1),
        percentage,
        resets_at: None,
        reset_label: block.iter().find_map(|l| reset_label(l)),
        source: UsageSource::KiroCli,
    };

    let mut notes = Vec::new();
    let bonus = bonus_idx.and_then(|bi| {
        let block = &lines[bi..(bi + 3).min(lines.len())];
        let (used, limit) = block.iter().find_map(|l| slash_pair(l))?;
        if let Some(exp) = block.iter().find_map(|l| after(l, "expires in")) {
            notes.push(format!("Bonus credits expire in {exp}"));
        }
        Some(UsageWindow {
            label: "Bonus",
            period: UsagePeriod::Other,
            used: Some(used),
            limit: Some(limit),
            percentage: UsageWindow::percentage_of(used, limit)?,
            resets_at: None,
            reset_label: None,
            source: UsageSource::KiroCli,
        })
    });

    Ok(KiroUsage {
        plan: plan_of(&lines),
        monthly,
        bonus,
        notes,
    })
}

/// Turns a failed run into a short, user-facing reason.
pub const NOT_SIGNED_IN: &str = "Not signed in to Kiro CLI.";
/// Kiro CLI is signed out and this app sees no `KIRO_API_KEY`.
pub const NOT_SIGNED_IN_KEY: &str =
    "Kiro CLI is signed out and TG Monitor sees no KIRO_API_KEY. Save the key with setx, then restart TG Monitor.";

/// Whether `kiro-cli whoami` reports a sign-in.
pub fn signed_in(result: &crate::providers::cli::JobResult) -> bool {
    match result {
        crate::providers::cli::JobResult::Finished {
            success,
            stdout,
            stderr,
        } => {
            let all = format!("{stdout}\n{stderr}").to_ascii_lowercase();
            *success && !all.contains("not logged in") && !all.contains("not signed in")
        }
        _ => false,
    }
}

/// kiro-cli exited normally but printed no credits: say so, with its first
/// error line if it printed one (e.g. a broken agent config of another tool).
pub fn no_output_reason(stderr: &str) -> String {
    let err = clean(stderr)
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("Error"))
        .map(|l| l.chars().take(70).collect::<String>());
    match err {
        Some(e) => format!("kiro-cli printed no credits. It said: {e}"),
        None => "kiro-cli /usage printed no credits in non-interactive mode".into(),
    }
}

pub fn failure_reason(stdout: &str, stderr: &str) -> String {
    let all = format!("{stdout}\n{stderr}").to_ascii_lowercase();
    if all.contains("not logged in") || all.contains("login") || all.contains("sign in") {
        return NOT_SIGNED_IN.into();
    }
    let first = clean(stderr)
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(str::to_owned);
    match first {
        Some(l) => l.chars().take(90).collect(),
        None => "kiro-cli /usage failed".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRO: &str = "\u{1b}[1mKIRO PRO\u{1b}[0m\n\
        ╭──────────────────────────────╮\n\
        │ Monthly credits:             │\n\
        │ ████████████░░░░░░ 65% (resets on 01/01) │\n\
        │ (650.00 of 1,000 covered in plan) │\n\
        │ Bonus credits:               │\n\
        │ 20.50/100 credits used, expires in 88 days │\n\
        ╰──────────────────────────────╯\n";

    #[test]
    fn parses_full_output() {
        let u = parse(PRO).unwrap();
        assert_eq!(u.plan.as_deref(), Some("KIRO PRO"));
        assert_eq!(u.monthly.used, Some(650.0));
        assert_eq!(u.monthly.limit, Some(1000.0));
        assert!((u.monthly.percentage - 65.0).abs() < 1e-9);
        assert_eq!(u.monthly.reset_label.as_deref(), Some("01/01"));
        let b = u.bonus.unwrap();
        assert_eq!((b.used, b.limit), (Some(20.5), Some(100.0)));
        assert!((b.percentage - 20.5).abs() < 1e-9);
        assert_eq!(u.notes, vec!["Bonus credits expire in 88 days".to_string()]);
    }

    #[test]
    fn exact_pair_wins_over_printed_percentage() {
        let u = parse("KIRO FREE\nMonthly credits:\n██ 100% (resets on 02/01)\n(5.00 of 50 covered in plan)").unwrap();
        assert!((u.monthly.percentage - 10.0).abs() < 1e-9);
        assert!(u.bonus.is_none());
    }

    #[test]
    fn percentage_only_and_plan_line() {
        let u = parse("Plan: KIRO PRO+ | 1 usage breakdowns\nMonthly credits: 42.5% (resets on 03/01)").unwrap();
        assert_eq!(u.plan.as_deref(), Some("KIRO PRO+"));
        assert_eq!(u.monthly.percentage, 42.5);
        assert_eq!(u.monthly.used, None);
    }

    #[test]
    fn unknown_output_is_an_error_not_a_guess() {
        assert!(parse("Welcome to Kiro!\nType /help").is_err());
        assert!(parse("Monthly credits:\nunavailable").is_err());
    }

    #[test]
    fn whoami_results() {
        use crate::providers::cli::JobResult;
        let done = |success, out: &str| JobResult::Finished {
            success,
            stdout: out.into(),
            stderr: String::new(),
        };
        assert!(signed_in(&done(true, "Logged in with Builder ID")));
        assert!(!signed_in(&done(true, "Not logged in")));
        assert!(!signed_in(&done(false, "")));
        assert!(!signed_in(&JobResult::TimedOut));
    }

    #[test]
    fn failure_reasons() {
        assert_eq!(failure_reason("", "error: You are not logged in"), NOT_SIGNED_IN);
        assert_eq!(failure_reason("", "\u{1b}[31mboom\u{1b}[0m\nmore"), "boom");
        assert_eq!(failure_reason("", ""), "kiro-cli /usage failed");
    }
}
