//! `cd <tab>`: directories from history, most recent first.
use crate::history::HistoryIndex;
use crate::parse::TokenKind;
use crate::provider::*;
use std::sync::{Arc, RwLock};

const LIMIT: usize = 30;

pub struct RecentDirs {
    history: Arc<RwLock<HistoryIndex>>,
}

impl RecentDirs {
    pub fn new(history: Arc<RwLock<HistoryIndex>>) -> Self {
        Self { history }
    }
}

impl CompletionProvider for RecentDirs {
    fn id(&self) -> &'static str {
        "recent"
    }
    fn latency(&self, _: &Request) -> Latency {
        Latency::Instant
    }
    fn applies(&self, req: &Request) -> bool {
        req.info.kind == TokenKind::Argument
            && matches!(req.command(), Some("cd" | "pushd" | "z"))
            && req.args().is_empty()
    }
    fn complete(&self, req: &Request, _: &Cancellation) -> anyhow::Result<Option<Batch>> {
        let history = self.history.read().unwrap_or_else(|e| e.into_inner());
        let now = crate::engine::now();
        let home = req.ctx.home.as_deref();
        let items = history
            .recent_dirs(LIMIT * 2)
            .into_iter()
            .filter(|(dir, _)| *dir != req.ctx.cwd.as_path())
            .take(LIMIT)
            .enumerate()
            .map(|(i, (dir, last))| {
                let shown = match home.and_then(|h| dir.strip_prefix(h).ok()) {
                    Some(rest) if rest.as_os_str().is_empty() => "~".to_string(),
                    Some(rest) => format!("~/{}", rest.display()),
                    None => dir.display().to_string(),
                };
                let mut c = Candidate::new(crate::quote::escape(&shown), Kind::Directory)
                    .group("Recent")
                    .describe(crate::time::ago(last, now));
                c.display = shown.clone();
                c.boost = -(i as i32) * 2 - 40;
                c.run = true;
                c.alt = Some(AltAction::new("Open in Zed", Action::OpenInZed(dir.into())));
                c.detail = Some(Arc::new(Detail {
                    title: shown,
                    badges: vec![("recent".into(), Tone::Neutral)],
                    fields: vec![
                        (Some("Path".into()), dir.display().to_string()),
                        (Some("Last used".into()), crate::time::ago(last, now)),
                    ],
                    lazy: None,
                    primary: "Enter".into(),
                }));
                c
            })
            .collect();
        Ok(Some(Batch {
            source: self.id(),
            needle: req.info.current.value.clone(),
            replace: req.token_range(),
            items,
            weight: super::weight::FILES,
        }))
    }
}
