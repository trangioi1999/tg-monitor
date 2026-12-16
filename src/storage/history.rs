//! Usage history in SQLite. A sample is recorded only when a provider's usage changes.
//! With the `history` feature disabled this is a no-op.

use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::core::state::{ProviderId, UsageWindow};

/// Samples older than this are pruned at startup.
pub const RETENTION: Duration = Duration::from_secs(60 * 60 * 24 * 90);

pub struct History {
    #[cfg(feature = "history")]
    conn: Option<rusqlite::Connection>,
}

#[cfg(feature = "history")]
fn secs(t: SystemTime) -> i64 {
    t.duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl History {
    pub fn disabled() -> History {
        History {
            #[cfg(feature = "history")]
            conn: None,
        }
    }

    #[cfg(feature = "history")]
    pub fn open(path: &Path) -> History {
        match Self::try_open(path) {
            Ok(conn) => History { conn: Some(conn) },
            Err(e) => {
                tracing::warn!("usage history disabled: {e}");
                History::disabled()
            }
        }
    }

    #[cfg(not(feature = "history"))]
    pub fn open(_path: &Path) -> History {
        History::disabled()
    }

    #[cfg(feature = "history")]
    fn try_open(path: &Path) -> rusqlite::Result<rusqlite::Connection> {
        let conn = rusqlite::Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             CREATE TABLE IF NOT EXISTS usage_samples (
                 ts INTEGER NOT NULL,
                 provider TEXT NOT NULL,
                 window TEXT NOT NULL,
                 percentage REAL NOT NULL,
                 used REAL,
                 usage_limit REAL,
                 resets_at INTEGER
             );
             CREATE INDEX IF NOT EXISTS usage_samples_ts ON usage_samples(provider, ts);",
        )?;
        let cutoff = secs(SystemTime::now()) - RETENTION.as_secs() as i64;
        conn.execute("DELETE FROM usage_samples WHERE ts < ?1", [cutoff])?;
        Ok(conn)
    }

    pub fn is_enabled(&self) -> bool {
        #[cfg(feature = "history")]
        return self.conn.is_some();
        #[cfg(not(feature = "history"))]
        false
    }

    #[cfg_attr(not(feature = "history"), allow(unused_variables))]
    pub fn record(&mut self, provider: ProviderId, at: SystemTime, windows: &[UsageWindow]) {
        #[cfg(feature = "history")]
        if let Some(conn) = &mut self.conn {
            let res = (|| -> rusqlite::Result<()> {
                let tx = conn.transaction()?;
                for w in windows {
                    tx.execute(
                        "INSERT INTO usage_samples (ts, provider, window, percentage, used, usage_limit, resets_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                        rusqlite::params![
                            secs(at),
                            provider.key(),
                            w.label,
                            w.percentage,
                            w.used,
                            w.limit,
                            w.resets_at.map(secs)
                        ],
                    )?;
                }
                tx.commit()
            })();
            if let Err(e) = res {
                tracing::warn!("failed to record usage history: {e}");
            }
        }
    }

    /// Number of samples stored for a provider (tests and diagnostics).
    pub fn count(&self, provider: ProviderId) -> u64 {
        #[cfg(feature = "history")]
        if let Some(conn) = &self.conn {
            return conn
                .query_row(
                    "SELECT COUNT(*) FROM usage_samples WHERE provider = ?1",
                    [provider.key()],
                    |r| r.get::<_, i64>(0),
                )
                .map(|n| n as u64)
                .unwrap_or(0);
        }
        let _ = provider;
        0
    }
}

#[cfg(all(test, feature = "history"))]
mod tests {
    use super::*;
    use crate::core::state::{UsagePeriod, UsageSource};

    #[test]
    fn records_and_counts() {
        let path = std::env::temp_dir().join(format!("tg-monitor-history-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut h = History::open(&path);
        assert!(h.is_enabled());
        let w = UsageWindow {
            label: "5-hour",
            period: UsagePeriod::FiveHours,
            used: None,
            limit: None,
            percentage: 42.0,
            resets_at: Some(SystemTime::now()),
            reset_label: None,
            source: UsageSource::ClaudeStatusLine,
        };
        h.record(ProviderId::Claude, SystemTime::now(), &[w.clone(), w]);
        assert_eq!(h.count(ProviderId::Claude), 2);
        assert_eq!(h.count(ProviderId::Kiro), 0);
        drop(h);
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
        }
    }
}
