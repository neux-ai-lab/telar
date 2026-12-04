//! Token usage ingestion stays off the UI thread. Only the sidebar summaries
//! and per-session numbers are kept in the view state.
use super::*;
use futures::{SinkExt, channel::mpsc};
use telarterm_workspace::usage::{TokenSample, TokenTotals, UsageLedger};

pub(crate) struct AgentUsageWorker {
    tx: mpsc::Sender<Request>,
    last_refresh: std::time::Instant,
}

enum Request {
    Read,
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
                let session = match request {
                    Request::Read => None,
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
                let totals: HashMap<_, _> = ["claude", "codex", "opencode"]
                    .into_iter()
                    .filter_map(|agent| ledger.totals(agent, now).ok().map(|t| (agent, t)))
                    .collect();
                if sender.send((totals, session)).await.is_err() {
                    return;
                }
                next = requests.next().await;
            }
        }));
        self._tasks.push(cx.spawn(async move |this, cx| {
            while let Some((totals, session)) = results.next().await {
                if this
                    .update(cx, |this, cx| {
                        this.agent_usage_totals = totals;
                        if let Some((id, session, tokens)) = session
                            && let Some(term) = this.terms.get_mut(&id)
                            && term.tracker.session_id() == Some(session.as_str())
                        {
                            term.observed_session_tokens = tokens.map(|tokens| (session, tokens));
                        }
                        cx.notify();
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
