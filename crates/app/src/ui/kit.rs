//! What floats over the window is made of these: cards, menus, dialogs and
//! their buttons. A new popover takes its look from here instead of its own.
use super::*;

/// Corner radius of rows and blocks inside a card or panel.
pub(super) const ITEM_RADIUS: f32 = 9.;
/// From the window edges to notices in its corners, clear of the status bar.
pub(super) const NOTICE_INSET: f32 = 16.;
pub(super) const NOTICE_BOTTOM: f32 = 40.;

/// Surface of anything that floats: dialogs, menus, popovers and notices.
/// Without shadows, its tone and a hairline set it apart from what it covers.
pub(super) fn floating<E: Styled>(element: E) -> E {
    element
        .rounded(px(theme::PIECE_RADIUS))
        .border_1()
        .border_color(theme::hairline())
        .bg(theme::overlay_surface())
        .text_color(c(ui::text()))
}

/// `floating`, for a line or two of text beside the pointer.
pub(super) fn tooltip_surface() -> Div {
    floating(div())
        .rounded(px(ITEM_RADIUS))
        .px(px(9.))
        .py(px(5.))
        .text_size(px(12.))
}

/// A tinted block inside a card or panel; it groups without lines.
pub(super) fn block() -> Div {
    div()
        .flex()
        .flex_col()
        .p_3()
        .rounded(px(ITEM_RADIUS))
        .bg(theme::glass(0.05))
}

/// Transparent until focused, so focusing a control never moves the layout.
pub(super) fn focus_ring<E: InteractiveElement + Styled>(element: E) -> E {
    element
        .border_1()
        .border_color(c(ui::blue()).opacity(0.0))
        .focus(|s| s.border_color(c(ui::blue())))
}

/// The action a surface is there for. At most one per surface.
pub(super) fn button_primary(id: impl Into<ElementId>, text: &str) -> Stateful<Div> {
    button_filled(id, text, ui::blue())
}

/// Like `button_primary`, when it stops processes or deletes something.
pub(super) fn button_danger(id: impl Into<ElementId>, text: &str) -> Stateful<Div> {
    button_filled(id, text, ui::red())
}

fn button_filled(id: impl Into<ElementId>, text: &str, color: u32) -> Stateful<Div> {
    button_shape(id, text)
        .border_1()
        .border_color(c(color))
        .bg(c(color))
        .text_color(c(overlays::accent_foreground(color)))
        .font_weight(FontWeight::MEDIUM)
        .hover(|s| s.opacity(0.88))
        .focus(|s| s.border_color(c(ui::text())))
}

/// Deletes something, next to a primary action that does not.
pub(super) fn button_quiet_danger(id: impl Into<ElementId>, text: &str) -> Stateful<Div> {
    let red = c(ui::red());
    focus_ring(button_shape(id, text))
        .text_color(red)
        .hover(move |s| s.bg(red.opacity(0.14)))
}

/// The key that does what its button does, in the button's own ink.
pub(super) fn button_key(key: &'static str) -> Div {
    div()
        .font_family(theme::mono())
        .text_size(px(11.))
        .opacity(0.7)
        .child(key)
}

/// A row of a menu. `selected` is where the keyboard is, or what is chosen.
pub(super) fn menu_item(id: impl Into<ElementId>, enabled: bool, selected: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(8.))
        .min_h(px(30.))
        .px(px(9.))
        .py(px(4.))
        .rounded(px(ITEM_RADIUS))
        .text_size(px(12.5))
        .when(selected, |d| d.bg(theme::selected()))
        .when(enabled, |d| {
            d.cursor_pointer().hover(|s| s.bg(theme::glass(0.08)))
        })
        .when(!enabled, |d| d.text_color(c(ui::faint())))
}

/// Between groups of menu rows.
pub(super) fn menu_divider() -> Div {
    div()
        .h(px(1.))
        .flex_shrink_0()
        .mx(px(9.))
        .my(px(4.))
        .bg(ui::divider())
}

/// Marks the chosen row of a menu. It keeps its width when it is not chosen.
pub(super) fn check(on: bool) -> Div {
    div()
        .size(px(14.))
        .flex_shrink_0()
        .when(on, |d| d.child(icon(icons::CHECK, 14., c(ui::blue()))))
}

pub(super) fn card_title(title: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .text_size(px(15.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c(ui::text()))
        .child(title.into())
}

pub(super) fn card_text(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.5))
        .text_color(c(ui::text2()))
        .child(text.into())
}

/// Bottom row of a card: its buttons, the primary one last.
pub(super) fn card_actions() -> Div {
    div().flex().items_center().justify_end().gap_2()
}

/// A single-line field; the ring shows it has the keyboard.
pub(super) fn field() -> Div {
    div()
        .px_3()
        .py(px(9.))
        .rounded(px(ITEM_RADIUS))
        .border_1()
        .border_color(c(ui::blue()).opacity(0.60))
        .bg(theme::well())
        .text_size(px(13.))
}

/// Draws every floating surface for real: GPUI only finds a doubled hover or
/// click handler, or content wider than its card, once it lays them out.
#[cfg(test)]
mod tests {
    use gpui::{Entity, TestAppContext, VisualTestContext};
    use telarterm_hooks::install::Agent;

    use super::*;
    use crate::app::attachments::{AttachmentItem, Attachments, PasteTarget};
    use crate::app::background::Toast;
    use crate::app::port_actions::PortAction;
    use crate::app::worktrees::{TreeAction, TreeMenu};

    fn draw(
        telar: &Entity<Telar>,
        cx: &mut VisualTestContext,
        change: impl FnOnce(&mut Telar, &mut Window, &mut Context<Telar>),
    ) {
        cx.update(|window, cx| {
            telar.update(cx, |t, cx| {
                change(t, window, cx);
                cx.notify();
            })
        });
        cx.run_until_parked();
    }

    fn port() -> PortInfo {
        let pid = std::process::id();
        PortInfo {
            port: 3000,
            pid,
            identity: telarterm_sys::identity(pid).unwrap(),
            name: "node".into(),
            cmd: "node server.js".into(),
            owner: None,
            cwd: Some("/tmp".into()),
            job: None,
        }
    }

    #[gpui::test]
    fn dialogs_keep_their_buttons_inside(cx: &mut TestAppContext) {
        let (_dir, telar, cx) = test_window::toured(cx);
        draw(&telar, cx, |t, window, cx| {
            t.add_workspace("one", window, cx)
        });
        let ws = telar.read_with(cx, |t, _| t.active_ws().unwrap().rec.id);
        let asks = [
            (ModalKind::CloseWorkspace(ws), "modal-primary"),
            (ModalKind::CloseWorkspace(ws), "modal-tertiary"),
            (ModalKind::CloseTerminal(1), "modal-primary"),
            (ModalKind::DeleteClosedWorkspace(1), "modal-primary"),
            (ModalKind::QuitApp, "modal-primary"),
            (
                ModalKind::DuplicateWorkspaceName {
                    id: 1,
                    name: "one".into(),
                },
                "modal-primary",
            ),
            (
                ModalKind::AgentClash {
                    repo: "/tmp".into(),
                    mover: 1,
                    names: vec!["Claude Code".into(), "Codex".into()],
                },
                "modal-primary",
            ),
            (
                ModalKind::InstallAgentHook {
                    agent: Agent::Claude,
                    usage: true,
                },
                "modal-primary",
            ),
            (ModalKind::UninstallAgentHook(Agent::Codex), "modal-primary"),
            (ModalKind::RenameWorkspace(ws), "modal-submit"),
            (ModalKind::NewWorkspace, "modal-submit"),
        ];
        for (kind, control) in asks {
            draw(&telar, cx, |t, window, cx| {
                t.open_modal(kind, "Title", "", "", window, cx)
            });
            let card = cx.debug_bounds("modal").unwrap();
            let button = cx.debug_bounds(control).unwrap();
            assert!(
                card.contains(&button.origin) && card.contains(&button.bottom_right()),
                "{control}: {button:?} in {card:?}"
            );
        }
        for action in [None, Some(PortAction::Stop), Some(PortAction::Restart)] {
            draw(&telar, cx, |t, window, cx| {
                t.open_port_modal(port(), action, window, cx)
            });
            assert!(cx.debug_bounds("modal").is_some());
        }
    }

    #[gpui::test]
    fn the_rename_button_does_what_enter_does(cx: &mut TestAppContext) {
        let (_dir, telar, cx) = test_window::toured(cx);
        draw(&telar, cx, |t, window, cx| {
            t.add_workspace("one", window, cx);
            let id = t.active_ws().unwrap().rec.id;
            t.open_modal(ModalKind::RenameWorkspace(id), "", "", "two", window, cx);
        });
        let button = cx.debug_bounds("modal-submit").unwrap();
        cx.simulate_click(button.center(), gpui::Modifiers::default());
        telar.read_with(cx, |t, _| {
            assert!(t.modal.is_none());
            assert_eq!(t.active_ws().unwrap().rec.name, "two");
        });
    }

    #[gpui::test]
    fn menus_and_notices_draw(cx: &mut TestAppContext) {
        let (_dir, telar, cx) = test_window::toured(cx);
        draw(&telar, cx, |t, window, cx| {
            t.add_workspace("one", window, cx)
        });
        let ws = telar.read_with(cx, |t, _| t.active_ws().unwrap().rec.id);

        draw(&telar, cx, |t, _, _| {
            t.banner = Some((true, "Could not save".into()));
            t.toasts = vec![Toast {
                id: 1,
                terminal: 1,
                state: AgentState::Waiting,
                title: "Claude Code".into(),
                body: "Allow this command?".into(),
            }];
            t.pending_hook_nudge = Some((1, Agent::Claude));
        });
        draw(&telar, cx, |t, _, _| {
            t.pending_hook_nudge = None;
            t.update_available = Some(crate::update::Manifest {
                version: "1.0.0".into(),
                sha: "0123456789abcdef".into(),
                commit_time: 0,
                url: String::new(),
            });
        });
        draw(&telar, cx, |t, _, _| {
            t.tree_menu = Some(TreeMenu {
                position: gpui::Point::default(),
                items: vec![("New worktree".into(), TreeAction::New("/tmp".into()))],
            });
        });
        draw(&telar, cx, |t, window, cx| {
            t.tree_menu = None;
            t.attachments = Some(Attachments {
                target: PasteTarget::Composer,
                items: vec![AttachmentItem {
                    path: "/tmp/a.txt".into(),
                    size: Some(10),
                    is_image: false,
                }],
                image: None,
            });
            t.open_workspace_context_menu(ws, gpui::Point::default(), window, cx);
        });
        draw(&telar, cx, |t, window, cx| {
            t.workspace_menu = None;
            t.attachments = None;
            t.awake.menu_open = true;
            t.inbox.menu_open = true;
            t.toggle_workspace_menu(window, cx);
        });
        draw(&telar, cx, |t, window, cx| {
            t.awake.menu_open = false;
            t.inbox.menu_open = false;
            t.open_commands(window, cx);
        });
        draw(&telar, cx, |t, window, cx| {
            t.close_commands(window, cx);
            t.show_hook_picker = true;
        });
        draw(&telar, cx, |t, window, cx| {
            t.show_hook_picker = false;
            t.open_home(window, cx);
            t.toggle_home_menu(crate::app::home::HomeMenu::Workspace, cx);
        });
        draw(&telar, cx, |t, _, cx| {
            t.toggle_home_menu(crate::app::home::HomeMenu::Agent, cx);
        });
    }

    #[gpui::test]
    fn agents_draw_in_every_state(cx: &mut TestAppContext) {
        let (_dir, telar, cx) = test_window::toured(cx);
        // A real terminal, because an agent only exists inside one.
        cx.executor().allow_parking();
        draw(&telar, cx, |t, window, cx| {
            t.add_workspace("one", window, cx);
            if t.active_ws().unwrap().terminals.is_empty() {
                t.new_terminal(Some("/tmp".into()), window, cx);
            }
            t.set_inspector(true, cx);
        });
        for state in [
            AgentState::Idle,
            AgentState::Running,
            AgentState::Waiting,
            AgentState::Done,
            AgentState::Error,
        ] {
            draw(&telar, cx, |t, window, cx| {
                let entry = t.terms.values_mut().next().expect("a terminal");
                let tracker = &mut entry.tracker;
                tracker.agent_id = Some("claude".into());
                tracker.state = state;
                tracker.detail = Some("Editing files".into());
                tracker.usage.context = Some(62.);
                tracker.usage.cost_usd = Some(0.5);
                tracker.touched_files = vec!["/tmp/a.rs".into()];
                t.toggle_dashboard(window, cx);
            });
        }
    }

    #[gpui::test]
    fn going_to_a_workspace_clears_its_tab_message(cx: &mut TestAppContext) {
        let (_dir, telar, cx) = test_window::toured(cx);
        cx.executor().allow_parking();
        draw(&telar, cx, |t, window, cx| {
            t.add_workspace("one", window, cx);
            let id = t.active_ws().unwrap().terminals[0];
            t.add_workspace("two", window, cx);
            let ask = serde_json::json!({"hook_event_name":"PermissionRequest"});
            t.terms
                .get_mut(&id)
                .unwrap()
                .tracker
                .on_hook("claude", &ask);
        });
        let one = |t: &Telar| {
            t.workspaces
                .iter()
                .position(|w| w.rec.name == "one")
                .unwrap()
        };
        let state = |t: &Telar| t.ws_attention_state(&t.workspaces[one(t)]);
        telar.read_with(cx, |t, _| assert_eq!(state(t), Some(AgentState::Waiting)));
        draw(&telar, cx, |t, window, cx| {
            t.activate_workspace(one(t), window, cx)
        });
        telar.read_with(cx, |t, _| assert_eq!(state(t), None));
    }
}
