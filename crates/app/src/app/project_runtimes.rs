//! Workspace references persist project identities; version observations belong to live shells.
use std::sync::Arc;
use std::time::Instant;
use telarterm_complete::{
    Cancellation, ShellContext,
    runtimes::{Runtime, RuntimeBadge, probe},
};

use super::*;

const INTEGRATION_GRACE: Duration = Duration::from_secs(4);

struct RuntimeProbe {
    context: Arc<ShellContext>,
    badges: Option<Vec<RuntimeBadge>>,
    cancel: Cancellation,
}

impl RuntimeProbe {
    fn matches(&self, ctx: &ShellContext) -> bool {
        self.context.cwd == ctx.cwd
            && self.context.path == ctx.path
            && self.context.home == ctx.home
            && self.context.integrated == ctx.integrated
    }
}

impl Drop for RuntimeProbe {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

pub(super) struct ProjectRuntimes {
    opened: Instant,
    expect_integration: bool,
    reference_dir: PathBuf,
    reference: Vec<RuntimeBadge>,
    probe: Option<RuntimeProbe>,
}

impl ProjectRuntimes {
    pub(super) fn load(
        store: &Store,
        workspace: i64,
        cwd: &Path,
        expect_integration: bool,
    ) -> Self {
        Self {
            opened: Instant::now(),
            expect_integration,
            reference_dir: cwd.to_path_buf(),
            reference: Self::read_reference(store, workspace, cwd),
            probe: None,
        }
    }

    fn read_reference(store: &Store, workspace: i64, cwd: &Path) -> Vec<RuntimeBadge> {
        match store.project_runtime_reference(workspace, cwd) {
            Ok(Some(reference)) => reference
                .split(',')
                .filter_map(Runtime::from_key)
                .map(|runtime| RuntimeBadge {
                    runtime,
                    version: None,
                })
                .collect(),
            Ok(None) => Vec::new(),
            Err(err) => {
                eprintln!("telar: could not read workspace project reference: {err}");
                Vec::new()
            }
        }
    }

    pub(super) fn cancel(&mut self) {
        self.probe = None;
    }
}

impl Telar {
    pub(crate) fn runtime_badges(&self, id: i64) -> &[RuntimeBadge] {
        let Some(term) = self.terms.get(&id) else {
            return &[];
        };
        let state = &term.project_runtimes;
        if let Some(ctx) = term.shell.as_deref()
            && let Some(probe) = &state.probe
            && probe.matches(ctx)
            && let Some(badges) = &probe.badges
        {
            return badges;
        }
        let cwd = term.shell.as_ref().map_or(&term.cwd, |ctx| &ctx.cwd);
        if state.reference_dir == *cwd {
            &state.reference
        } else {
            &[]
        }
    }

    pub(super) fn refresh_project_runtimes(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active_ws().and_then(|ws| ws.active_terminal()) else {
            return;
        };
        let Some(term) = self.terms.get_mut(&id) else {
            return;
        };
        let Some(context) = term.shell.clone() else {
            return;
        };
        if term.interactive || term.raw_input {
            return;
        }
        let workspace = term.rec.workspace_id;
        let state = &mut term.project_runtimes;
        if state.reference_dir != context.cwd {
            state.reference = ProjectRuntimes::read_reference(&self.store, workspace, &context.cwd);
            state.reference_dir.clone_from(&context.cwd);
        }
        if (state.expect_integration
            && !context.integrated
            && state.opened.elapsed() < INTEGRATION_GRACE)
            || state
                .probe
                .as_ref()
                .is_some_and(|probe| probe.matches(&context))
        {
            return;
        }

        let cancel = Cancellation::default();
        state.probe = Some(RuntimeProbe {
            context: context.clone(),
            badges: None,
            cancel: cancel.clone(),
        });
        cx.spawn(async move |this, cx| {
            let badges = cx
                .background_executor()
                .spawn({
                    let cancel = cancel.clone();
                    async move { probe(&context, &cancel) }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if cancel.is_cancelled() {
                    return;
                }
                let Some(term) = this.terms.get_mut(&id) else {
                    return;
                };
                let state = &mut term.project_runtimes;
                let (Some(probe), Some(ctx)) = (&mut state.probe, &term.shell) else {
                    return;
                };
                if !probe.matches(ctx) {
                    return;
                }
                let keys = badges
                    .iter()
                    .map(|badge| badge.runtime.key())
                    .collect::<Vec<_>>()
                    .join(",");
                if let Err(err) = this
                    .store
                    .save_project_runtime_reference(workspace, &ctx.cwd, &keys)
                {
                    eprintln!("telar: could not save workspace project reference: {err}");
                }
                state.reference = badges
                    .iter()
                    .map(|badge| RuntimeBadge {
                        runtime: badge.runtime,
                        version: None,
                    })
                    .collect();
                probe.badges = Some(badges);
                cx.notify();
            });
        })
        .detach();
    }
}
