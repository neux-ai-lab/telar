//! Home tab: history of agent chats on the left, a composer that starts a
//! chat in a workspace, quick actions and the most recent chats to resume.
//! Drawn over the terminal area like the agent dashboard.
use std::path::Path;

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{App, Focusable, anchored, deferred, uniform_list};
use telarterm_agents::Availability;

use super::*;
use crate::app::home::{
    self, Blocked, CHATS_WORKSPACE, HistoryEntry, HistoryKey, HomeMenu, HomeTarget, ago, bucket,
    greeting, local_datetime, short_session, status_label, status_state,
};

const SIDEBAR_W: f32 = 280.;
const CONTENT_W: f32 = 760.;
const RECENT: usize = 3;

/// Quick actions: label and the text they put in the composer.
const QUICK: [(&str, &str); 5] = [
    ("Plan a feature", "Plan a feature: "),
    (
        "Review changes on main",
        "Review the changes on this branch compared to main",
    ),
    ("Debug an error", "Debug this error: "),
    ("Write a spec", "Write a spec for "),
    (
        "Explain this repo",
        "Explain how this repository is organized",
    ),
];

fn home_relative(path: &Path) -> String {
    let home = dirs::home_dir().unwrap_or_default();
    match path.strip_prefix(&home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// The user's first name for the greeting: the login name, capitalized.
fn user_name() -> String {
    let user = std::env::var("USER").unwrap_or_default();
    let mut chars = user.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Small rounded badge with the agent's monogram, in its color.
fn agent_badge(monogram: String, color: u32) -> Div {
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .h(px(18.))
        .min_w(px(24.))
        .px(px(4.))
        .rounded(px(5.))
        .bg(c(color).opacity(0.16))
        .border_1()
        .border_color(c(color).opacity(0.35))
        .text_size(px(10.))
        .font_weight(FontWeight::BOLD)
        .text_color(c(color))
        .child(monogram)
}

fn pill(text: &str, tone: u32) -> Div {
    div()
        .flex_shrink_0()
        .px(px(7.))
        .py(px(1.))
        .rounded_full()
        .bg(c(tone).opacity(0.14))
        .text_size(px(11.))
        .text_color(c(tone))
        .child(text.to_owned())
}

/// Logo of a known agent CLI and its tint (None: the text color).
fn agent_logo(id: &str) -> Option<(&'static str, Option<u32>)> {
    match id {
        "claude" => Some((icons::CLAUDE, Some(0xd9_77_57))),
        "codex" => Some((icons::CODEX, None)),
        "opencode" => Some((icons::OPENCODE, None)),
        _ => None,
    }
}

/// How an agent is shown: its logo, else a monogram badge.
#[derive(Clone)]
enum AgentMark {
    Logo(&'static str, u32),
    Badge(String, u32),
}

impl AgentMark {
    fn element(&self) -> AnyElement {
        match self {
            Self::Logo(path, tint) => div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .w(px(24.))
                .h(px(18.))
                .child(icon(path, 15., c(*tint)))
                .into_any_element(),
            Self::Badge(monogram, color) => {
                agent_badge(monogram.clone(), *color).into_any_element()
            }
        }
    }
}

/// Details of a history row, shown while the pointer rests on it.
#[derive(Clone)]
struct HistoryTip {
    title: SharedString,
    agent: SharedString,
    mark: AgentMark,
    status: (SharedString, u32),
    rows: Vec<(&'static str, SharedString)>,
    /// What a click does, or why it cannot (`true`: blocked).
    hint: (SharedString, bool),
}

impl HistoryTip {
    fn element(&self) -> Div {
        div()
            .w(px(340.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(12.))
            .rounded(px(10.))
            .bg(theme::overlay_surface())
            .border_1()
            .border_color(theme::glass(0.12))
            .shadow_lg()
            .text_size(px(12.))
            .text_color(c(ui::text2()))
            .child(
                div()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(ui::text()))
                    .child(self.title.clone()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(self.mark.element())
                    .child(div().text_color(c(ui::text())).child(self.agent.clone()))
                    .child(dot(c(self.status.1), 6.))
                    .child(
                        div()
                            .text_color(c(ui::muted()))
                            .child(self.status.0.clone()),
                    ),
            )
            .child(div().h(px(1.)).bg(ui::divider()))
            .children(self.rows.iter().map(|(label, value)| {
                div()
                    .flex()
                    .gap(px(10.))
                    .child(
                        div()
                            .w(px(76.))
                            .flex_shrink_0()
                            .text_color(c(ui::muted()))
                            .child(*label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .when(matches!(*label, "Folder" | "Session"), |d| {
                                d.font_family(theme::mono()).text_size(px(11.5))
                            })
                            .child(value.clone()),
                    )
            }))
            .child(
                div()
                    .pt(px(2.))
                    .text_size(px(11.5))
                    .text_color(c(if self.hint.1 {
                        ui::orange()
                    } else {
                        ui::muted()
                    }))
                    .child(self.hint.0.clone()),
            )
    }
}

/// Height of every history row (headers included): the list is virtual.
const ROW_H: f32 = 30.;

/// A row of the history list, owned so the virtual list can build only the
/// rows on screen.
enum ListRow {
    Header(&'static str),
    Item {
        key: HistoryKey,
        title: SharedString,
        agent: String,
        workspace: Option<i64>,
        /// State of its running terminal, if it runs in this session.
        live: Option<Option<AgentState>>,
        /// Home conversation id (deletable).
        saved: Option<i64>,
    },
}

/// The hover card, built only when the pointer rests on a row.
struct TipView(Option<HistoryTip>);

impl Render for TipView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        match &self.0 {
            Some(tip) => tip.element().into_any_element(),
            None => div().into_any_element(),
        }
    }
}

/// Floating menu under its button, painted above the rest of Home.
fn floating(panel: Div) -> Div {
    div().absolute().top(px(36.)).left_0().child(
        deferred(
            anchored()
                .snap_to_window_with_margin(px(8.))
                .child(panel.occlude()),
        )
        .with_priority(2),
    )
}

fn menu_panel() -> Div {
    div()
        .min_w(px(300.))
        .max_w(px(460.))
        .flex()
        .flex_col()
        .p(px(6.))
        .gap(px(2.))
        .rounded(px(10.))
        .bg(theme::overlay_surface())
        .border_1()
        .border_color(theme::glass(0.12))
        .shadow_lg()
}

fn menu_row(id: impl Into<ElementId>, enabled: bool) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(8.))
        .py(px(6.))
        .rounded(px(7.))
        .text_size(px(13.))
        .when(enabled, |d| {
            d.cursor_pointer().hover(|s| s.bg(theme::glass(0.07)))
        })
        .when(!enabled, |d| d.opacity(0.5))
}

/// The composer's dropdown buttons.
fn selector(id: &'static str, open: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(7.))
        .h(px(30.))
        .px(px(10.))
        .rounded(px(8.))
        .border_1()
        .border_color(theme::glass(if open { 0.22 } else { 0.10 }))
        .bg(theme::glass(if open { 0.08 } else { 0.04 }))
        .text_size(px(12.5))
        .text_color(c(ui::text2()))
        .cursor_pointer()
        .hover(|s| s.bg(theme::glass(0.08)))
        // Keep Home's click-outside handler from closing the menu this opens.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

impl Telar {
    /// The fixed first tab of the top bar.
    pub(super) fn render_home_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.home_open();
        div()
            .id("home-tab")
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .h(px(30.))
            .px_3()
            .rounded(px(8.))
            .border_1()
            .cursor_pointer()
            .when(on, |d| {
                d.border_color(c(ui::orange()).opacity(0.45))
                    .bg(c(ui::orange()).opacity(0.16))
                    .text_color(c(ui::text()))
            })
            .when(!on, |d| {
                d.border_color(gpui::transparent_black())
                    .text_color(c(ui::muted()))
                    .hover(|s| s.bg(theme::glass(0.06)))
            })
            .child(icon(
                icons::HOUSE,
                14.,
                c(if on { ui::orange() } else { ui::text2() }),
            ))
            .child(div().whitespace_nowrap().child("Home"))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                if !this.home_open() {
                    this.open_home(window, cx);
                }
            }))
    }

    /// Home in place of the workspace body (sidebar, panes, panel). Like
    /// them it paints translucent tints, so the window's native blur shows
    /// through; the terminals are not drawn underneath.
    pub(super) fn render_home(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.home_open() {
            return None;
        }
        // Built once per frame for the list and the Resume cards.
        let entries = self.home_history_entries();
        Some(
            div()
                .id("home")
                .key_context("Home")
                .track_focus(&self.home.focus)
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .overflow_hidden()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.close_home_menu(cx)),
                )
                .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                    if ev.keystroke.key == "escape" && this.home.menu.is_some() {
                        cx.stop_propagation();
                        this.close_home_menu(cx);
                    }
                }))
                // ⌘W leaves Home for the workspace under it.
                .on_action(
                    cx.listener(|this, _: &CloseTerminal, window, cx| this.close_home(window, cx)),
                )
                .child(self.home_sidebar(&entries, cx))
                .child(self.home_main(&entries, cx))
                .into_any_element(),
        )
    }

    // ---------- sidebar ----------

    fn home_sidebar(&self, entries: &[HistoryEntry<'_>], cx: &mut Context<Self>) -> Div {
        div()
            .w(px(SIDEBAR_W))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(ui::divider())
            .bg(theme::panel_surface())
            .child(
                div().flex().flex_col().gap(px(10.)).p(px(12.)).child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .h(px(30.))
                        .px(px(9.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(theme::glass(0.10))
                        .bg(theme::glass(0.04))
                        .text_size(px(12.5))
                        .child(icon(icons::SEARCH, 13., c(ui::muted())))
                        .child(div().flex_1().min_w_0().child(self.home.search.clone())),
                ),
            )
            .child(self.home_history(entries, cx))
            .child(self.home_user_footer())
    }

    /// Rows for the history list: search matches grouped by day.
    fn home_list_rows(&self, entries: &[HistoryEntry<'_>], cx: &App) -> Vec<ListRow> {
        let query = self.home.search.read(cx).text().trim().to_lowercase();
        let now = home::unix_now();
        let offset = telarterm_sys::local_utc_offset(now);
        let agent_names: HashMap<&str, String> = self
            .registry
            .agents
            .iter()
            .map(|a| (a.id.as_str(), a.name.to_lowercase()))
            .collect();
        let matches = |entry: &HistoryEntry<'_>| {
            query.is_empty()
                || entry.title.to_lowercase().contains(&query)
                || entry.cwd.to_string_lossy().to_lowercase().contains(&query)
                || agent_names
                    .get(entry.agent)
                    .is_some_and(|name| name.contains(&query))
        };
        let mut rows = Vec::new();
        let mut last = None;
        for entry in entries.iter().filter(|e| matches(e)) {
            let b = bucket(entry.updated, now, offset);
            if last != Some(b) {
                rows.push(ListRow::Header(b.label()));
                last = Some(b);
            }
            let (live, saved) = match &entry.key {
                HistoryKey::Saved(id) => (
                    self.home
                        .live_terminal(*id)
                        .map(|_| status_state(entry.status)),
                    Some(*id),
                ),
                HistoryKey::Past { .. } => (None, None),
            };
            rows.push(ListRow::Item {
                key: entry.key.clone(),
                title: entry.title.to_owned().into(),
                agent: entry.agent.to_owned(),
                workspace: entry.workspace,
                live,
                saved,
            });
        }
        rows
    }

    fn home_history(&self, entries: &[HistoryEntry<'_>], cx: &mut Context<Self>) -> AnyElement {
        let rows = self.home_list_rows(entries, cx);
        if rows.is_empty() {
            let searching = !self.home.search.read(cx).text().trim().is_empty();
            let text = if searching {
                "No conversations match your search."
            } else if self.home.agents.is_none() {
                "Looking for saved sessions…"
            } else {
                "No conversations yet. Start one from the composer."
            };
            return div()
                .flex_1()
                .px(px(16.))
                .pt(px(6.))
                .text_size(px(12.))
                .text_color(c(ui::muted()))
                .child(text)
                .into_any_element();
        }
        let rows = Rc::new(rows);
        uniform_list(
            "home-history",
            rows.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|i| Some(this.home_list_row(rows.get(i)?, i, cx)))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(self.home.history_scroll.clone())
        .flex_1()
        .min_h_0()
        .px(px(8.))
        .pb(px(10.))
        .into_any_element()
    }

    fn home_list_row(&self, row: &ListRow, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let ListRow::Item {
            key,
            title,
            agent,
            workspace,
            live,
            saved,
        } = row
        else {
            let ListRow::Header(label) = row else {
                unreachable!()
            };
            return div()
                .h(px(ROW_H))
                .flex()
                .items_end()
                .px(px(8.))
                .pb(px(5.))
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c(ui::muted()))
                .child(*label)
                .into_any_element();
        };
        let group: SharedString = format!("home-row-{index}").into();
        let telar = cx.entity().downgrade();
        let tip_key = key.clone();
        let open_key = key.clone();
        div()
            .id(("home-row", index))
            .group(group.clone())
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(ROW_H))
            .px(px(8.))
            .rounded(px(7.))
            .text_size(px(13.))
            .cursor_pointer()
            .hover(|s| s.bg(theme::glass(0.06)))
            .tooltip(move |_, cx| {
                let tip = telar
                    .upgrade()
                    .and_then(|t| t.read(cx).history_tip_for(&tip_key));
                cx.new(|_| TipView(tip)).into()
            })
            .child(self.home_workspace_dot(*workspace))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(c(if live.is_some() {
                        ui::text()
                    } else {
                        ui::text2()
                    }))
                    .child(title.clone()),
            )
            .when_some(live.flatten(), |d, state| {
                d.child(dot(c(state_color(state)), 6.))
            })
            .when_some(*saved, |d, id| {
                d.child(
                    icon_button(("home-row-delete", index), icons::TRASH, 20.)
                        .opacity(0.)
                        .group_hover(group, |s| s.opacity(1.))
                        .tooltip(|_, cx| workspace_menu::menu_tooltip("Delete from history", cx))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.home_delete(id, cx);
                        })),
                )
            })
            .child(self.agent_mark(agent))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.home_open_entry(&open_key, window, cx)
            }))
            .into_any_element()
    }

    fn home_user_footer(&self) -> Div {
        let name = user_name();
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(14.))
            .py(px(10.))
            .border_t_1()
            .border_color(ui::divider())
            .child(
                div()
                    .size(px(28.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(c(ui::orange()).opacity(0.2))
                    .text_color(c(ui::orange()))
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name.chars().next().map(String::from).unwrap_or_default()),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .text_color(c(ui::text()))
                    .child(name),
            )
    }

    // ---------- main column ----------

    fn home_main(&self, entries: &[HistoryEntry<'_>], cx: &mut Context<Self>) -> Stateful<Div> {
        let now = home::unix_now();
        let offset = telarterm_sys::local_utc_offset(now);
        let name = user_name();
        let hello = if name.is_empty() {
            greeting(now, offset).to_owned()
        } else {
            format!("{}, {name}", greeting(now, offset))
        };
        div()
            .id("home-main")
            .bg(theme::surface(ui::glass()))
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.home.scroll)
            .flex()
            .flex_col()
            .items_center()
            .px(px(24.))
            .child(
                div()
                    .w_full()
                    .max_w(px(CONTENT_W))
                    .pt(px(72.))
                    .pb(px(32.))
                    .flex()
                    .flex_col()
                    .gap(px(18.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(28.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(c(ui::text()))
                                    .child(hello),
                            )
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .text_color(c(ui::muted()))
                                    .child(
                                        "Start a chat with an agent in any workspace, or pick up where you left off.",
                                    ),
                            ),
                    )
                    .child(self.home_composer(cx))
                    .child(self.home_quick_actions(cx))
                    .child(self.home_recent(entries, cx)),
            )
    }

    fn home_composer(&self, cx: &mut Context<Self>) -> Div {
        let agent = self.home_agent();
        let ready =
            agent.is_some_and(|a| self.home.agent_status(&a.id) == Some(Availability::Ready));
        let has_text = !self.home.draft.read(cx).text().trim().is_empty();
        let can_send = ready && has_text;
        let hint = match (&self.home.agents, agent) {
            (None, _) => Some("Checking which agents are installed…"),
            (Some(_), None) => Some(
                "No agent is ready. Install Claude Code, Codex, OpenCode or Gemini CLI, or sign in to one.",
            ),
            _ => None,
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .p(px(14.))
                    .rounded(px(14.))
                    .border_1()
                    .border_color(theme::glass(0.12))
                    .bg(theme::glass(0.04))
                    .child(
                        div()
                            .min_h(px(44.))
                            .px(px(4.))
                            .pt(px(4.))
                            .text_size(px(15.))
                            .text_color(c(ui::text()))
                            .child(self.home.draft.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(self.home_workspace_selector(cx))
                            .child(self.home_agent_selector(cx))
                            .child(div().flex_1())
                            .child(
                                div()
                                    .id("home-send")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(32.))
                                    .rounded_full()
                                    .bg(if can_send {
                                        c(ui::orange())
                                    } else {
                                        theme::glass(0.10)
                                    })
                                    .when(can_send, |d| {
                                        d.cursor_pointer().hover(|s| s.opacity(0.9))
                                    })
                                    .child(icon(
                                        icons::ARROW_UP,
                                        16.,
                                        if can_send {
                                            gpui::black()
                                        } else {
                                            c(ui::muted())
                                        },
                                    ))
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        let text = this.home.draft.read(cx).text().to_owned();
                                        this.home_send(&text, window, cx)
                                    })),
                            ),
                    ),
            )
            .when_some(hint, |d, hint| {
                d.child(
                    div()
                        .px(px(4.))
                        .text_size(px(12.))
                        .text_color(c(ui::muted()))
                        .child(hint),
                )
            })
    }

    /// Name and folder label shown for the chat target.
    fn home_target_label(&self) -> (AnyElement, String) {
        match &self.home.target {
            HomeTarget::Workspace(id) => match self.workspaces.iter().find(|w| w.rec.id == *id) {
                Some(ws) => (self.workspace_marker(&ws.rec, 10.), ws.rec.name.clone()),
                None => (
                    icon(icons::MESSAGE_SQUARE, 13., c(ui::muted())).into_any_element(),
                    "Chat only".into(),
                ),
            },
            HomeTarget::Folder(path) => (
                icon(icons::FOLDER, 13., c(ui::muted())).into_any_element(),
                path.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| home_relative(path)),
            ),
            HomeTarget::ChatOnly => (
                icon(icons::MESSAGE_SQUARE, 13., c(ui::muted())).into_any_element(),
                "Chat only".into(),
            ),
        }
    }

    fn home_workspace_selector(&self, cx: &mut Context<Self>) -> Div {
        let open = self.home.menu == Some(HomeMenu::Workspace);
        let (marker, label) = self.home_target_label();
        div()
            .relative()
            .child(
                selector("home-workspace", open)
                    .child(marker)
                    .child(div().max_w(px(180.)).truncate().child(label))
                    .child(icon(icons::CHEVRON_DOWN, 12., c(ui::muted())))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.toggle_home_menu(HomeMenu::Workspace, cx)
                    })),
            )
            .when(open, |d| d.child(floating(self.home_workspace_menu(cx))))
    }

    /// Branch of the Git checkout that holds `dir`, if any.
    fn home_branch(&self, dir: &Path) -> Option<String> {
        let repo = self.repo_of.get(dir)?.as_ref()?;
        self.repos
            .get(repo)?
            .iter()
            .filter(|w| dir.starts_with(&w.path))
            .max_by_key(|w| w.path.as_os_str().len())
            .map(|w| w.label())
    }

    fn home_workspace_menu(&self, cx: &mut Context<Self>) -> Div {
        let check = |on: bool| {
            div()
                .w(px(14.))
                .flex_shrink_0()
                .when(on, |d| d.child(icon(icons::CHECK, 13., c(ui::orange()))))
        };
        let rows = self.workspaces.iter().enumerate().map(|(idx, ws)| {
            let id = ws.rec.id;
            let dir = self.workspace_dir(idx);
            let branch = dir.as_deref().and_then(|d| self.home_branch(d));
            let agents = self.ws_agents(ws).len();
            let mut detail: Vec<String> = Vec::new();
            if let Some(dir) = &dir {
                detail.push(home_relative(dir));
            }
            if let Some(branch) = branch {
                detail.push(branch);
            }
            match agents {
                0 => {}
                1 => detail.push("1 active agent".into()),
                n => detail.push(format!("{n} active agents")),
            }
            menu_row(("home-target-ws", id as u64), true)
                .child(self.workspace_marker(&ws.rec, 10.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .truncate()
                                .text_color(c(ui::text()))
                                .child(ws.rec.name.clone()),
                        )
                        .when(!detail.is_empty(), |d| {
                            d.child(
                                div()
                                    .truncate()
                                    .font_family(theme::mono())
                                    .text_size(px(11.))
                                    .text_color(c(ui::muted()))
                                    .child(detail.join(" · ")),
                            )
                        }),
                )
                .child(check(self.home.target == HomeTarget::Workspace(id)))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.set_home_target(HomeTarget::Workspace(id), cx)
                }))
        });
        let folder = match &self.home.target {
            HomeTarget::Folder(path) => Some(path.clone()),
            _ => None,
        };
        menu_panel()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(folder.map(|path| {
                menu_row("home-target-folder", true)
                    .child(icon(icons::FOLDER, 13., c(ui::muted())))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(theme::mono())
                            .text_size(px(12.))
                            .child(home_relative(&path)),
                    )
                    .child(check(true))
            }))
            .children(rows)
            .child(div().my(px(4.)).h(px(1.)).bg(ui::divider()))
            .child(
                menu_row("home-target-chat", true)
                    .child(icon(icons::MESSAGE_SQUARE, 13., c(ui::muted())))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child("Chat only, no workspace")
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(c(ui::muted()))
                                    .child(format!(
                                        "Runs in ~, in the {CHATS_WORKSPACE} workspace"
                                    )),
                            ),
                    )
                    .child(check(self.home.target == HomeTarget::ChatOnly))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.set_home_target(HomeTarget::ChatOnly, cx)
                    })),
            )
            .child(
                menu_row("home-target-open", true)
                    .child(icon(icons::FOLDER, 13., c(ui::muted())))
                    .child(div().flex_1().child("Open folder…"))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.home_pick_folder(window, cx)
                    })),
            )
    }

    /// The agent's logo, or a badge with its monogram in its color.
    fn agent_mark(&self, id: &str) -> AnyElement {
        self.agent_mark_of(id).element()
    }

    fn agent_mark_of(&self, id: &str) -> AgentMark {
        match agent_logo(id) {
            Some((path, tint)) => AgentMark::Logo(path, tint.unwrap_or(ui::text())),
            None => AgentMark::Badge(self.home_agent_label(id).0, self.color_for_agent(id)),
        }
    }

    /// The hover card of the history row `key`, looked up when hovered.
    fn history_tip_for(&self, key: &HistoryKey) -> Option<HistoryTip> {
        let entries = self.home_history_entries();
        let entry = entries.iter().find(|e| &e.key == key)?;
        let live = match key {
            HistoryKey::Saved(id) => self.home.live_terminal(*id).is_some(),
            HistoryKey::Past { .. } => false,
        };
        Some(self.history_tip(entry, live))
    }

    /// The hover card of a history row.
    fn history_tip(&self, entry: &HistoryEntry<'_>, live: bool) -> HistoryTip {
        let now = home::unix_now();
        let offset = telarterm_sys::local_utc_offset(now);
        let (_, name) = self.home_agent_label(entry.agent);
        let status = match &entry.key {
            HistoryKey::Past { .. } => "Not opened in Telar yet",
            HistoryKey::Saved(_) if live => status_label(entry.status),
            HistoryKey::Saved(_) => match entry.status {
                "starting" | "running" => "Ended",
                other => status_label(other),
            },
        };
        let tone = status_state(entry.status)
            .filter(|_| live)
            .map(state_color)
            .unwrap_or(ui::faint());
        let mut rows: Vec<(&'static str, SharedString)> = vec![(
            "Workspace",
            match entry.workspace {
                Some(_) => self.home_workspace_name(entry.workspace, entry.cwd),
                None => "None open for this folder".into(),
            }
            .into(),
        )];
        rows.push(("Folder", home_relative(entry.cwd).into()));
        if let Some(branch) = self.home_branch(entry.cwd) {
            rows.push(("Branch", branch.into()));
        }
        rows.push((
            "Last active",
            format!(
                "{} · {}",
                local_datetime(entry.updated, now, offset),
                ago(entry.updated, now)
            )
            .into(),
        ));
        if let Some(session) = entry.session {
            rows.push(("Session", session.to_owned().into()));
        }
        let hint = if live {
            ("Click to open its terminal".to_owned(), false)
        } else if let Some(blocked) = self.home_resume_blocked(entry.agent, entry.session) {
            (blocked.reason(&name), true)
        } else {
            (format!("Click to resume it with {name}"), false)
        };
        HistoryTip {
            title: entry.title.to_owned().into(),
            agent: name.into(),
            mark: self.agent_mark_of(entry.agent),
            status: (status.into(), tone),
            rows,
            hint: (hint.0.into(), hint.1),
        }
    }

    /// Monogram and full name of an agent id (also for agents no longer configured).
    fn home_agent_label(&self, id: &str) -> (String, String) {
        match self.registry.get(id) {
            Some(agent) => (agent.monogram(), agent.name.clone()),
            None => (
                id.chars().take(2).collect::<String>().to_uppercase(),
                id.to_owned(),
            ),
        }
    }

    fn home_agent_selector(&self, cx: &mut Context<Self>) -> Div {
        let open = self.home.menu == Some(HomeMenu::Agent);
        let agent = self.home_agent();
        div()
            .relative()
            .child(
                selector("home-agent", open)
                    .when_some(agent, |d, agent| {
                        d.child(self.agent_mark(&agent.id))
                            .child(agent.name.clone())
                    })
                    .when(agent.is_none(), |d| d.child("Choose an agent"))
                    .child(icon(icons::CHEVRON_DOWN, 12., c(ui::muted())))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.toggle_home_menu(HomeMenu::Agent, cx)
                    })),
            )
            .when(open, |d| d.child(floating(self.home_agent_menu(cx))))
    }

    fn home_agent_menu(&self, cx: &mut Context<Self>) -> Div {
        let selected = self.home_agent().map(|a| a.id.clone());
        let rows: Vec<Stateful<Div>> = self
            .home_launchable()
            .enumerate()
            .map(|(i, agent)| {
                let status = self.home.agent_status(&agent.id);
                let ready = status == Some(Availability::Ready);
                let id = agent.id.clone();
                let on = selected.as_deref() == Some(agent.id.as_str());
                menu_row(("home-agent-row", i), ready)
                    .child(self.agent_mark(&agent.id))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(c(ui::text()))
                            .child(agent.name.clone()),
                    )
                    .child(match status {
                        None => pill("Checking…", ui::muted()).into_any_element(),
                        Some(Availability::SignIn) => {
                            pill(Availability::SignIn.label(), ui::orange()).into_any_element()
                        }
                        Some(Availability::Install) => {
                            pill(Availability::Install.label(), ui::muted()).into_any_element()
                        }
                        Some(Availability::Ready) => div()
                            .w(px(14.))
                            .when(on, |d| d.child(icon(icons::CHECK, 13., c(ui::orange()))))
                            .into_any_element(),
                    })
                    .when(ready, |d| {
                        d.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.set_home_agent(&id, cx);
                            this.focus_home_draft(window, cx);
                        }))
                    })
            })
            .collect();
        menu_panel()
            .min_w(px(260.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(rows)
    }

    fn home_quick_actions(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .children(QUICK.iter().enumerate().map(|(i, (label, text))| {
                div()
                    .id(("home-quick", i))
                    .px(px(12.))
                    .h(px(30.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .border_1()
                    .border_color(theme::glass(0.10))
                    .bg(theme::glass(0.03))
                    .text_size(px(12.5))
                    .text_color(c(ui::text2()))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::glass(0.08)).text_color(c(ui::text())))
                    .child(*label)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.home.draft.update(cx, |input, cx| {
                            input.clear(cx);
                            input.insert(text, cx);
                        });
                        this.focus_home_draft(window, cx);
                    }))
            }))
    }

    fn home_recent(&self, entries: &[HistoryEntry<'_>], cx: &mut Context<Self>) -> Div {
        let recent: Vec<&HistoryEntry<'_>> = entries.iter().take(RECENT).collect();
        div()
            .pt(px(10.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(ui::text2()))
                            .child("Resume"),
                    )
                    .when(!recent.is_empty(), |d| {
                        d.child(
                            div()
                                .id("home-see-history")
                                .text_size(px(12.))
                                .text_color(c(ui::muted()))
                                .cursor_pointer()
                                .hover(|s| s.text_color(c(ui::text())))
                                .child("See full history")
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    let search = this.home.search.read(cx).focus_handle(cx);
                                    window.focus(&search);
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .when(recent.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(12.5))
                        .text_color(c(ui::muted()))
                        .child("Chats you start here show up for you to resume later."),
                )
            })
            .child(
                div().flex().gap(px(10.)).children(
                    recent
                        .into_iter()
                        .enumerate()
                        .map(|(i, entry)| self.home_card(i, entry, cx)),
                ),
            )
    }

    /// Name of the workspace a chat ran in, else its folder.
    fn home_workspace_name(&self, workspace: Option<i64>, cwd: &Path) -> String {
        workspace
            .and_then(|id| {
                self.workspaces
                    .iter()
                    .map(|w| &w.rec)
                    .chain(self.closed.iter())
                    .find(|w| w.id == id)
                    .map(|w| w.name.clone())
            })
            .unwrap_or_else(|| home_relative(cwd))
    }

    fn home_workspace_dot(&self, workspace: Option<i64>) -> Div {
        match workspace {
            Some(id) => swatch(self.ws_color(id), 8.),
            None => swatch(ui::faint(), 8.),
        }
    }

    fn home_card(
        &self,
        index: usize,
        entry: &HistoryEntry<'_>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now = home::unix_now();
        let live = match &entry.key {
            HistoryKey::Saved(id) => self.home.live_terminal(*id).is_some(),
            HistoryKey::Past { .. } => false,
        };
        let (_, name) = self.home_agent_label(entry.agent);
        let status = status_label(entry.status);
        let tone = status_state(entry.status)
            .map(state_color)
            .unwrap_or(ui::faint());
        let blocked = (!live)
            .then(|| self.home_resume_blocked(entry.agent, entry.session))
            .flatten();
        let reason = blocked.as_ref().map(|b: &Blocked| b.reason(&name));
        let action = if live { "Open" } else { "Resume" };
        let enabled = blocked.is_none();
        let key = entry.key.clone();
        div()
            .id(("home-card", index))
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(12.))
            .rounded(px(11.))
            .border_1()
            .border_color(theme::glass(0.10))
            .bg(theme::glass(0.04))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(11.5))
                    .text_color(c(ui::muted()))
                    .child(self.home_workspace_dot(entry.workspace))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(self.home_workspace_name(entry.workspace, entry.cwd)),
                    )
                    .child(div().flex_shrink_0().child(ago(entry.updated, now))),
            )
            .child(
                div()
                    .h(px(36.))
                    .overflow_hidden()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(c(ui::text()))
                    .child(entry.title.to_owned()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .min_w_0()
                    .text_size(px(12.))
                    .child(self.agent_mark(entry.agent))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(c(ui::text2()))
                            .child(name.clone()),
                    )
                    .child(dot(c(tone), 6.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(c(ui::muted()))
                            .child(status),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(theme::mono())
                            .text_size(px(11.))
                            .text_color(c(ui::muted()))
                            .child(match entry.session {
                                Some(session) => short_session(session),
                                None => "no session yet".into(),
                            }),
                    )
                    .child(if enabled {
                        button(("home-resume", index), action)
                            .h(px(26.))
                            .text_size(px(12.))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.home_open_entry(&key, window, cx)
                            }))
                            .into_any_element()
                    } else {
                        div()
                            .id(("home-resume", index))
                            .flex()
                            .items_center()
                            .px(px(10.))
                            .h(px(26.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(theme::glass(0.06))
                            .text_size(px(12.))
                            .text_color(c(ui::faint()))
                            .child(action)
                            .into_any_element()
                    }),
            )
            .when_some(reason, |d, reason| {
                d.child(
                    div()
                        .text_size(px(11.))
                        .text_color(c(ui::orange()))
                        .child(reason),
                )
            })
            .into_any_element()
    }
}
