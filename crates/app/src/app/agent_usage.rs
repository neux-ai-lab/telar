//! Token usage ingestion stays off the UI thread. Only the sidebar summaries
//! and per-session numbers are kept in the view state.
use super::*;
use futures::{SinkExt, channel::mpsc};
use telarterm_agents::state::{AgentUsage, Quota};
use telarterm_workspace::usage::{StoredQuota, TokenSample, TokenTotals, UsageLedger};

/// Terminal, session cwd, session id, and the log read last time.
type CodexTarget = (
    i64,
    PathBuf,
    Option<String>,
    Option<(PathBuf, std::time::SystemTime)>,
);

/// How often running Codex logs are checked for new usage.
const CODEX_POLL: Duration = Duration::from_secs(5);

const SOURCES: [&str; 3] = ["claude", "codex", "opencode"];

/// Account-wide rate limits for one agent CLI.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct AccountQuotas {
    pub five_hour: Option<Quota>,
    pub one_day: Option<Quota>,
    pub seven_day: Option<Quota>,
}

impl AccountQuotas {
    fn from_usage(usage: &AgentUsage) -> Self {
        Self {
            five_hour: usage.five_hour,
            one_day: usage.one_day,
            seven_day: usage.seven_day,
        }
    }

    fn from_stored(stored: &[StoredQuota]) -> Self {
        let mut quotas = Self::default();
        for q in stored {
            let quota = Some(Quota {
                remaining: q.remaining,
                resets_at: q.resets_at,
            });
            match q.window.as_str() {
                "five_hour" => quotas.five_hour = quota,
                "one_day" => quotas.one_day = quota,
                "seven_day" => quotas.seven_day = quota,
                _ => {}
            }
        }
        quotas
    }

    fn stored(&self) -> Vec<StoredQuota> {
        [
            ("five_hour", self.five_hour),
            ("one_day", self.one_day),
            ("seven_day", self.seven_day),
        ]
        .into_iter()
        .filter_map(|(window, q)| {
            let q = q?;
            Some(StoredQuota {
                window: window.into(),
                remaining: q.remaining,
                resets_at: q.resets_at,
            })
        })
        .collect()
    }

    fn is_empty(&self) -> bool {
        self.five_hour.is_none() && self.one_day.is_none() && self.seven_day.is_none()
    }

    /// Drops windows whose reset time has passed: their numbers no longer apply.
    pub fn current(self, now: u64) -> Self {
        let live = |q: Option<Quota>| q.filter(|q| q.resets_at.is_none_or(|t| t > now));
        Self {
            five_hour: live(self.five_hour),
            one_day: live(self.one_day),
            seven_day: live(self.seven_day),
        }
    }
}

struct Update {
    totals: HashMap<&'static str, TokenTotals>,
    session: Option<(i64, String, Option<u64>)>,
    quotas: Option<HashMap<String, AccountQuotas>>,
}

pub(crate) struct AgentUsageWorker {
    tx: mpsc::Sender<Request>,
    last_refresh: std::time::Instant,
}

enum Request {
    Read,
    Quotas {
        agent: String,
        quotas: Vec<StoredQuota>,
    },
    Observe {
        id: i64,
        agent: String,
        session: String,
        samples: Vec<TokenSample>,
    },
}

impl Telar {
    pub(super) fn start_agent_usage(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let (tx, mut requests) = mpsc::channel(64);
        let (mut sender, mut results) = mpsc::channel(8);
        self.agent_usage_worker = Some(AgentUsageWorker {
            tx,
            last_refresh: std::time::Instant::now(),
        });
        self._tasks.push(cx.background_spawn(async move {
            let mut ledger = match UsageLedger::open(&path) {
                Ok(ledger) => ledger,
                Err(err) => {
                    eprintln!("telar: could not open agent usage ledger: {err}");
                    return;
                }
            };
            let mut next = Some(Request::Read);
            while let Some(request) = next.take() {
                let now = UsageLedger::now();
                let mut read_quotas = false;
                let session = match request {
                    Request::Read => {
                        read_quotas = true;
                        None
                    }
                    Request::Quotas { agent, quotas } => {
                        if let Err(err) = ledger.record_quotas(&agent, &quotas, now) {
                            eprintln!("telar: could not record agent limits: {err}");
                        }
                        None
                    }
                    Request::Observe {
                        id,
                        agent,
                        session,
                        samples,
                    } => {
                        if let Err(err) = ledger.record(&agent, &session, &samples, now) {
                            eprintln!("telar: could not record observed agent tokens: {err}");
                        }
                        let tokens = ledger.session(&agent, &session).ok().flatten();
                        Some((id, session, tokens))
                    }
                };
                let totals: HashMap<_, _> = SOURCES
                    .into_iter()
                    .filter_map(|agent| ledger.totals(agent, now).ok().map(|t| (agent, t)))
                    .collect();
                let quotas = read_quotas.then(|| {
                    SOURCES
                        .into_iter()
                        .filter_map(|agent| {
                            let stored = ledger.quotas(agent, now).ok()?;
                            Some((agent.to_owned(), AccountQuotas::from_stored(&stored)))
                                .filter(|(_, q)| !q.is_empty())
                        })
                        .collect()
                });
                let update = Update {
                    totals,
                    session,
                    quotas,
                };
                if sender.send(update).await.is_err() {
                    return;
                }
                next = requests.next().await;
            }
        }));
        self._tasks.push(cx.spawn(async move |this, cx| {
            while let Some(Update {
                totals,
                session,
                quotas,
            }) = results.next().await
            {
                if this
                    .update(cx, |this, cx| {
                        let mut changed = this.agent_usage_totals != totals;
                        this.agent_usage_totals = totals;
                        if let Some(stored) = quotas {
                            // Live reports from a running agent beat the ledger copy.
                            for (agent, quotas) in stored {
                                this.agent_quotas.entry(agent).or_insert_with(|| {
                                    changed = true;
                                    quotas
                                });
                            }
                        }
                        if let Some((id, session, tokens)) = session
                            && let Some(term) = this.terms.get_mut(&id)
                            && term.tracker.session_id() == Some(session.as_str())
                        {
                            let observed = tokens.map(|tokens| (session, tokens));
                            changed |= term.observed_session_tokens != observed;
                            term.observed_session_tokens = observed;
                        }
                        if changed {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    pub(super) fn refresh_agent_usage(&mut self) {
        if let Some(worker) = &mut self.agent_usage_worker
            && worker.last_refresh.elapsed() >= Duration::from_secs(60)
        {
            worker.last_refresh = std::time::Instant::now();
            let _ = worker.tx.try_send(Request::Read);
        }
    }

    pub(super) fn observe_agent_usage(&mut self, id: i64, source: &str, event: &serde_json::Value) {
        let allowed = match source {
            "claude" => matches!(
                event["hook_event_name"].as_str(),
                Some("Stop" | "SessionEnd")
            ),
            "codex" => matches!(
                event["hook_event_name"].as_str(),
                Some("SessionStart" | "Stop" | "SessionEnd")
            ),
            "opencode" => event["type"] == "usage.step",
            _ => false,
        };
        if !allowed {
            return;
        }
        let Some(session) = event["session_id"].as_str().filter(|value| {
            self.terms
                .get(&id)
                .and_then(|term| term.tracker.session_id())
                == Some(*value)
        }) else {
            return;
        };
        let samples = event["token_samples"]
            .as_array()
            .into_iter()
            .flatten()
            .take(32)
            .filter_map(|sample| {
                let key = sample["id"].as_str().filter(|s| {
                    !s.is_empty() && s.len() <= 192 && !s.chars().any(char::is_control)
                })?;
                Some(TokenSample {
                    id: key.to_owned(),
                    tokens: sample["tokens"].as_u64()?,
                    cumulative: source == "codex" && sample["cumulative"] == true,
                    timestamp: sample["at"]
                        .as_str()
                        .filter(|s| s.len() <= 64)
                        .map(str::to_owned),
                })
            })
            .collect::<Vec<_>>();
        if !samples.is_empty()
            && let Some(worker) = &mut self.agent_usage_worker
            && worker
                .tx
                .try_send(Request::Observe {
                    id,
                    agent: source.to_owned(),
                    session: session.to_owned(),
                    samples,
                })
                .is_err()
        {
            eprintln!("telar: agent usage queue unavailable");
        }
    }

    /// Reads context and limits straight from each running Codex session's log,
    /// so they show even without hooks or between hook events.
    pub(super) fn refresh_codex_usage(&mut self, cx: &mut Context<Self>) {
        if self.codex_poll.elapsed() < CODEX_POLL || self.codex_polling {
            return;
        }
        let targets: Vec<CodexTarget> = self
            .terms
            .iter()
            .filter(|(_, term)| {
                term.tracker
                    .agent_id
                    .as_deref()
                    .and_then(|id| self.registry.get(id))
                    .is_some_and(|def| def.hook.as_deref() == Some("codex"))
            })
            .map(|(id, term)| {
                let cwd = term
                    .tracker
                    .reported_cwd
                    .clone()
                    .or_else(|| term.agent_cwd.clone())
                    .unwrap_or_else(|| term.cwd.clone());
                (
                    *id,
                    cwd,
                    term.tracker.session_id().map(str::to_owned),
                    self.codex_rollouts.get(id).cloned(),
                )
            })
            .collect();
        self.codex_poll = std::time::Instant::now();
        if targets.is_empty() {
            self.codex_rollouts.clear();
            return;
        }
        self.codex_polling = true;
        cx.spawn(async move |this, cx| {
            let results = cx
                .background_spawn(async move {
                    targets
                        .into_iter()
                        .filter_map(|(id, cwd, session, last)| {
                            let path = telarterm_hooks::telemetry::find_codex_rollout(
                                &cwd,
                                session.as_deref(),
                            )?;
                            let modified =
                                std::fs::metadata(&path).and_then(|m| m.modified()).ok()?;
                            // Unchanged log: nothing new to read.
                            if last.as_ref() == Some(&(path.clone(), modified)) {
                                return Some((id, path, modified, None));
                            }
                            let usage = telarterm_hooks::telemetry::codex_usage(&path);
                            Some((id, path, modified, usage))
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.codex_polling = false;
                let mut changed = false;
                for (id, path, modified, usage) in results {
                    this.codex_rollouts.insert(id, (path, modified));
                    let Some(usage) = usage else { continue };
                    if let Some(term) = this.terms.get_mut(&id) {
                        changed |= term.tracker.apply_usage(&usage);
                    }
                    this.observe_agent_quotas(id, "codex");
                }
                if changed {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Shares the limits an agent just reported with every terminal running
    /// the same CLI, and persists them so they survive a restart.
    pub(super) fn observe_agent_quotas(&mut self, id: i64, source: &str) {
        let Some(term) = self.terms.get(&id) else {
            return;
        };
        let reported = AccountQuotas::from_usage(&term.tracker.usage);
        if reported.is_empty() || !SOURCES.contains(&source) {
            return;
        }
        if self.agent_quotas.get(source) == Some(&reported) {
            return;
        }
        self.agent_quotas.insert(source.to_owned(), reported);
        if let Some(worker) = &mut self.agent_usage_worker {
            let _ = worker.tx.try_send(Request::Quotas {
                agent: source.to_owned(),
                quotas: reported.stored(),
            });
        }
    }

    /// The account limits to show for a terminal's agent, without windows that
    /// already reset.
    pub(crate) fn agent_quotas(&self, term: &TermEntry) -> AccountQuotas {
        let source = term
            .tracker
            .agent_id
            .as_deref()
            .and_then(|id| self.registry.get(id))
            .and_then(|definition| definition.hook.as_deref());
        let now = UsageLedger::now() as u64;
        source
            .and_then(|source| self.agent_quotas.get(source))
            .copied()
            .unwrap_or_else(|| AccountQuotas::from_usage(&term.tracker.usage))
            .current(now)
    }

    pub(crate) fn agent_token_totals(&self, term: &TermEntry) -> TokenTotals {
        term.tracker
            .agent_id
            .as_deref()
            .and_then(|id| self.registry.get(id))
            .and_then(|definition| definition.hook.as_deref())
            .and_then(|source| self.agent_usage_totals.get(source))
            .copied()
            .unwrap_or_default()
    }
}
