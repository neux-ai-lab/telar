//! Local observed usage, separate from workspace state and from account quotas.
use rusqlite::{Connection, params};
use std::{fs::OpenOptions, os::unix::fs::OpenOptionsExt, path::Path};

#[derive(Clone, Debug)]
pub struct TokenSample {
    pub id: String,
    pub tokens: u64,
    pub cumulative: bool,
    pub timestamp: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TokenTotals {
    pub day: Option<u64>,
    pub week: Option<u64>,
}

/// An account rate-limit window as the agent last reported it.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredQuota {
    /// `five_hour`, `one_day` or `seven_day`.
    pub window: String,
    /// Percent left, 0–100.
    pub remaining: f64,
    pub resets_at: Option<u64>,
}

pub struct UsageLedger(Connection);

impl UsageLedger {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(path)?;
        let conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_millis(100))?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
            CREATE TABLE IF NOT EXISTS samples(
                agent TEXT NOT NULL, session TEXT NOT NULL, sample TEXT NOT NULL,
                at INTEGER NOT NULL, tokens INTEGER NOT NULL, counter INTEGER,
                PRIMARY KEY(agent, session, sample));
            CREATE INDEX IF NOT EXISTS usage_windows ON samples(agent, at);
            CREATE TABLE IF NOT EXISTS quotas(
                agent TEXT NOT NULL, window TEXT NOT NULL, remaining REAL NOT NULL,
                resets_at INTEGER, updated_at INTEGER NOT NULL,
                PRIMARY KEY(agent, window));",
        )?;
        let now = Self::now();
        conn.execute("DELETE FROM samples WHERE at < ?1", [now - 30 * 86400])?;
        Ok(Self(conn))
    }

    pub fn now() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64
    }

    pub fn record(
        &mut self,
        agent: &str,
        session: &str,
        samples: &[TokenSample],
        now: i64,
    ) -> anyhow::Result<()> {
        let tx = self.0.transaction()?;
        for sample in samples {
            if sample.tokens > 1_000_000_000_000 {
                continue;
            }
            let at: i64 = tx.query_row(
                "SELECT min(?2, coalesce(unixepoch(?1), ?2))",
                params![sample.timestamp, now],
                |row| row.get(0),
            )?;
            if at < now - 30 * 86400 {
                continue;
            }
            let (delta, counter) = if sample.cumulative {
                let last: Option<i64> = tx.query_row(
                    "SELECT max(counter) FROM samples WHERE agent=?1 AND session=?2",
                    params![agent, session],
                    |row| row.get(0),
                )?;
                if last.is_some_and(|last| last >= sample.tokens as i64) {
                    continue;
                }
                // First observation is a baseline; resumed sessions can predate Telar.
                (
                    last.map_or(0, |last| sample.tokens as i64 - last),
                    Some(sample.tokens as i64),
                )
            } else {
                (sample.tokens as i64, None)
            };
            tx.execute(
                "INSERT OR IGNORE INTO samples VALUES(?1,?2,?3,?4,?5,?6)",
                params![agent, session, sample.id, at, delta, counter],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn totals(&self, agent: &str, now: i64) -> anyhow::Result<TokenTotals> {
        Ok(self.0.query_row(
            "SELECT sum(CASE WHEN at > ?2 THEN tokens END), sum(tokens)
                FROM samples WHERE agent=?1 AND at > ?3 AND at <= ?4",
            params![agent, now - 86400, now - 7 * 86400, now],
            |row| {
                Ok(TokenTotals {
                    day: row
                        .get::<_, Option<i64>>(0)?
                        .and_then(|n| u64::try_from(n).ok()),
                    week: row
                        .get::<_, Option<i64>>(1)?
                        .and_then(|n| u64::try_from(n).ok()),
                })
            },
        )?)
    }

    /// Quotas are account-wide: the newest report from any session wins.
    pub fn record_quotas(
        &mut self,
        agent: &str,
        quotas: &[StoredQuota],
        now: i64,
    ) -> anyhow::Result<()> {
        let tx = self.0.transaction()?;
        for quota in quotas {
            if !(0.0..=100.0).contains(&quota.remaining) || quota.window.len() > 32 {
                continue;
            }
            tx.execute(
                "INSERT INTO quotas VALUES(?1,?2,?3,?4,?5)
                 ON CONFLICT(agent, window) DO UPDATE SET
                   remaining=excluded.remaining, resets_at=excluded.resets_at,
                   updated_at=excluded.updated_at",
                params![
                    agent,
                    quota.window,
                    quota.remaining,
                    quota.resets_at.and_then(|t| i64::try_from(t).ok()),
                    now
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Windows that have not reset yet. A window without a reset time is kept
    /// for a day after its last report.
    pub fn quotas(&self, agent: &str, now: i64) -> anyhow::Result<Vec<StoredQuota>> {
        let mut stmt = self.0.prepare_cached(
            "SELECT window, remaining, resets_at FROM quotas WHERE agent=?1
               AND (resets_at > ?2 OR (resets_at IS NULL AND updated_at > ?2 - 86400))
             ORDER BY window",
        )?;
        let rows = stmt.query_map(params![agent, now], |row| {
            Ok(StoredQuota {
                window: row.get(0)?,
                remaining: row.get(1)?,
                resets_at: row
                    .get::<_, Option<i64>>(2)?
                    .and_then(|t| u64::try_from(t).ok()),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn session(&self, agent: &str, session: &str) -> anyhow::Result<Option<u64>> {
        Ok(self.0.query_row(
            "SELECT coalesce(max(counter), sum(tokens)) FROM samples WHERE agent=?1 AND session=?2",
            params![agent, session],
            |row| {
                Ok(row
                    .get::<_, Option<i64>>(0)?
                    .and_then(|n| u64::try_from(n).ok()))
            },
        )?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotas_are_upserted_and_expire_at_reset() {
        let dir = tempfile::tempdir().unwrap();
        let mut ledger = UsageLedger::open(&dir.path().join("usage.db")).unwrap();
        let q = |window: &str, remaining, resets_at| StoredQuota {
            window: window.into(),
            remaining,
            resets_at,
        };
        ledger
            .record_quotas(
                "claude",
                &[
                    q("five_hour", 80.0, Some(200)),
                    q("seven_day", 90.0, Some(5000)),
                ],
                100,
            )
            .unwrap();
        ledger
            .record_quotas("claude", &[q("five_hour", 60.0, Some(300))], 150)
            .unwrap();
        ledger
            .record_quotas("claude", &[q("bad", 120.0, None)], 150)
            .unwrap();
        assert_eq!(
            ledger.quotas("claude", 160).unwrap(),
            vec![
                q("five_hour", 60.0, Some(300)),
                q("seven_day", 90.0, Some(5000))
            ]
        );
        assert_eq!(
            ledger.quotas("claude", 400).unwrap(),
            vec![q("seven_day", 90.0, Some(5000))]
        );
        assert!(ledger.quotas("codex", 160).unwrap().is_empty());
    }
    #[test]
    fn deduplicates_and_separates_rolling_windows() {
        let dir = tempfile::tempdir().unwrap();
        let mut ledger = UsageLedger::open(&dir.path().join("usage.db")).unwrap();
        let now = UsageLedger::now();
        let sample = |id: &str, tokens, cumulative| TokenSample {
            id: id.into(),
            tokens,
            cumulative,
            timestamp: None,
        };
        let old = [sample("old", 15, false)];
        ledger.record("claude", "s", &old, now - 2 * 86400).unwrap();
        let fresh = [sample("fresh", 12, false)];
        for _ in 0..2 {
            ledger.record("claude", "s", &fresh, now).unwrap();
        }
        assert_eq!(
            ledger.totals("claude", now).unwrap(),
            TokenTotals {
                day: Some(12),
                week: Some(27)
            }
        );
        for (key, tokens) in [("first", 50), ("second", 68), ("old-replay", 56)] {
            ledger
                .record("codex", "s", &[sample(key, tokens, true)], now)
                .unwrap();
        }
        assert_eq!(ledger.totals("codex", now).unwrap().week, Some(18));
        assert_eq!(ledger.session("codex", "s").unwrap(), Some(68));
        assert_eq!(
            ledger.totals("opencode", now).unwrap(),
            TokenTotals::default()
        );
    }
}
