mod app;
mod app_icon;
mod assets;
mod attention;
mod editor;
mod input;
mod keep_awake;
mod monitor;
mod notify;
mod pasteboard;
mod settings;
mod startup;
mod theme;
mod ui;
mod update;
mod window_material;
mod workspace_state;

use gpui::{
    App, Application, Bounds, KeyBinding, Menu, MenuItem, TitlebarOptions,
    WindowBackgroundAppearance, WindowBounds, WindowOptions, point, prelude::*, px, size,
};

use app::*;

/// Give the development executable its own database, lock, socket, and app data.
/// This lets `cargo run --bin telar-dev` coexist with the installed production app.
fn configure_development_profile() {
    let is_dev = std::env::current_exe()
        .ok()
        .and_then(|path| path.file_name().map(|name| name == "telar-dev"))
        .unwrap_or(false);
    if !is_dev || std::env::var_os("TELAR_DATA_DIR").is_some() {
        return;
    }

    let data_dir = dirs::data_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("Telar Development");
    // SAFETY: this runs at process startup before GPUI or any other threads exist.
    unsafe { std::env::set_var("TELAR_DATA_DIR", data_dir) };
}

/// Notification clicks open `telar://focus` URLs (see `attention`); they reach
/// the window through this channel.
trait ForwardUrls {
    fn forward_urls(self, sender: futures::channel::mpsc::UnboundedSender<String>) -> Self;
}

impl ForwardUrls for Application {
    fn forward_urls(self, sender: futures::channel::mpsc::UnboundedSender<String>) -> Self {
        self.on_open_urls(move |urls| {
            for url in urls {
                let _ = sender.unbounded_send(url);
            }
        });
        self
    }
}

pub fn run() -> anyhow::Result<()> {
    configure_development_profile();
    let config = telarterm_config::Config::load();
    let startup = startup::Startup::prepare(
        &telarterm_workspace::default_db_path(),
        &telarterm_hooks::default_socket_path(),
    )?;
    let (url_sender, urls) = futures::channel::mpsc::unbounded();
    let click_sender = url_sender.clone();
    Application::new()
        .with_assets(assets::Assets)
        .forward_urls(url_sender)
        .run(move |cx: &mut App| {
            // Before launch completes, so a click that launched Telar arrives too.
            notify::install_click_handler(click_sender.clone());
            if let Err(error) = app_icon::install() {
                eprintln!("telar: {error:#}");
            }
            cx.bind_keys([
                KeyBinding::new("cmd-t", NewTerminal, None),
                KeyBinding::new("cmd-w", CloseTerminal, None),
                KeyBinding::new("cmd-d", SplitRight, None),
                KeyBinding::new("cmd-shift-]", NextTab, None),
                KeyBinding::new("cmd-shift-[", PrevTab, None),
                KeyBinding::new("ctrl-tab", NextTab, None),
                KeyBinding::new("ctrl-shift-tab", PrevTab, None),
                KeyBinding::new("cmd-alt-down", NextWorkspace, None),
                KeyBinding::new("cmd-alt-up", PrevWorkspace, None),
                KeyBinding::new("cmd-n", AddWorkspace, None),
                KeyBinding::new("cmd-o", OpenFolder, None),
                KeyBinding::new("cmd-q", Quit, None),
                KeyBinding::new("cmd-,", OpenSettings, None),
                KeyBinding::new("cmd-p", OpenCommands, None),
                KeyBinding::new("cmd-shift-p", OpenCommands, None),
                KeyBinding::new("cmd-alt-b", ToggleSidebar, None),
                KeyBinding::new("cmd-alt-i", ToggleInspector, None),
                KeyBinding::new("cmd-alt-a", ToggleDashboard, None),
                KeyBinding::new("cmd-shift-e", OpenInZed, None),
                KeyBinding::new("cmd-shift-i", ToggleRawInput, None),
                KeyBinding::new("cmd-j", ToggleEditor, None),
                KeyBinding::new("cmd-shift-j", ToggleFullEditor, None),
            ]);
            // Fallback when no Telar window handles Quit (see `Telar::request_quit`).
            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.set_menus(vec![
                Menu {
                    name: "Telar".into(),
                    items: vec![
                        MenuItem::action("Settings…", OpenSettings),
                        MenuItem::separator(),
                        MenuItem::action("Quit Telar", Quit),
                    ],
                },
                Menu {
                    name: "Terminal".into(),
                    items: vec![
                        MenuItem::action("New terminal", NewTerminal),
                        MenuItem::action("Split right", SplitRight),
                        MenuItem::action("Close terminal", CloseTerminal),
                        MenuItem::action("Toggle raw shell input", ToggleRawInput),
                        MenuItem::separator(),
                        MenuItem::action("Next tab", NextTab),
                        MenuItem::action("Previous tab", PrevTab),
                    ],
                },
                Menu {
                    name: "Workspace".into(),
                    items: vec![
                        MenuItem::action("New workspace", AddWorkspace),
                        MenuItem::action("Open folder in a terminal…", OpenFolder),
                        MenuItem::action("Next workspace", NextWorkspace),
                        MenuItem::action("Previous workspace", PrevWorkspace),
                    ],
                },
                Menu {
                    name: "View".into(),
                    items: vec![
                        MenuItem::action("Go to…", OpenCommands),
                        MenuItem::separator(),
                        MenuItem::action("Toggle sidebar", ToggleSidebar),
                        MenuItem::action("Toggle agent panel", ToggleInspector),
                        MenuItem::action("Toggle agent dashboard", ToggleDashboard),
                        MenuItem::action("Toggle file viewer", ToggleEditor),
                        MenuItem::action("Toggle full-size file viewer", ToggleFullEditor),
                        MenuItem::separator(),
                        MenuItem::action("Open in Zed", OpenInZed),
                    ],
                },
            ]);

            let hidden = std::env::var_os("TELAR_TEST_HIDDEN").is_some();
            let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
            let result = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    show: !hidden,
                    focus: !hidden,
                    titlebar: Some(TitlebarOptions {
                        title: Some("Telar".into()),
                        // Let the app content continue beneath the native titlebar;
                        // the window backdrop itself remains opaque unless blur is opted into.
                        appears_transparent: true,
                        traffic_light_position: Some(point(px(14.), px(14.))),
                    }),
                    window_min_size: Some(size(px(960.), px(560.))),
                    window_background: WindowBackgroundAppearance::Opaque,
                    ..Default::default()
                },
                |window, cx| {
                    let view = cx.new(|cx| {
                        let mut telar = Telar::new(config.clone(), startup, window, cx);
                        telar.start_url_listener(urls, window, cx);
                        telar
                    });
                    debug_hooks(&view, cx);
                    debug_workspace_ops(&view, window, cx);
                    view
                },
            );
            if let Err(err) = result {
                eprintln!("telar: could not open window: {err}");
                cx.quit();
            }
            if !hidden {
                cx.activate(true);
            }
        });
    Ok(())
}

fn main() -> anyhow::Result<()> {
    run()
}

/// TELAR_DEBUG_OPS="split,new_ws:Docs,close,reopen" runs workspace operations at startup;
/// `type:<text>` types into the composer, `key:<keystroke>` dispatches a key and
/// `drop:<path>` drops a file on the active pane, `close_term[:cmd]` clicks the
/// active terminal's close button (with ⌘). `home`, `home_agent:<id>`,
/// `move_to:<workspace>` moves the active terminal, `home_chat_only`, `home_send:<text>`, `home_resume` (newest chat) and `home_open[:agent]` (newest history
/// row) drive the Home tab.
fn debug_workspace_ops(view: &gpui::Entity<Telar>, window: &mut gpui::Window, cx: &mut App) {
    let Ok(ops) = std::env::var("TELAR_DEBUG_OPS") else {
        return;
    };
    let view = view.clone();
    window
        .spawn(cx, async move |cx| {
            for op in ops.split(',') {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(500))
                    .await;
                // `key:tab` dispatches a real keystroke (outside the view update).
                if let Some(key) = op
                    .strip_prefix("key:")
                    .or((op == "settings").then_some("cmd-,"))
                {
                    let _ = cx.update(|window, cx| {
                        if let Ok(keystroke) = gpui::Keystroke::parse(key) {
                            window.dispatch_keystroke(keystroke, cx);
                        }
                    });
                    continue;
                }
                let _ = cx.update(|window, cx| {
                    view.update(cx, |t, cx| match op.split_once(':').unwrap_or((op, "")) {
                        ("split", _) => t.split_right(window, cx),
                        ("theme", id) => {
                            println!(
                                "theme_switch id={id} settings_open={}",
                                t.settings_panel.is_some()
                            );
                            let mut prefs = t.appearance.clone();
                            prefs.active = id.into();
                            t.apply_appearance(prefs, window, cx);
                        }
                        ("input", command) => {
                            t.sync_focused_pane(window, cx);
                            t.command_input.update(cx, |input, cx| {
                                input.set_text(command, cx);
                                cx.emit(crate::input::InputEvent::Submit(command.to_string()));
                            });
                        }
                        ("type", text) => {
                            t.focus_active_pane(window, cx);
                            t.command_input
                                .update(cx, |input, cx| input.insert(text, cx));
                        }
                        ("drop", path) => {
                            let term = t.active_ws().and_then(|ws| ws.active_terminal());
                            t.drop_paths(term, &[std::path::PathBuf::from(path)], window, cx);
                            if let Some(a) = &t.attachments {
                                println!(
                                    "attachments open items={:?} target={:?}",
                                    a.items
                                        .iter()
                                        .map(|i| (i.path.display().to_string(), i.size, i.is_image))
                                        .collect::<Vec<_>>(),
                                    a.target
                                );
                            }
                        }
                        ("close_worktree", path) => {
                            t.close_worktree(std::path::PathBuf::from(path), window, cx)
                        }
                        ("open_worktree", path) => {
                            t.reopen_worktree(std::path::PathBuf::from(path), window, cx)
                        }
                        ("new_ws", name) => t.add_workspace(name, window, cx),
                        ("move_to", name) => {
                            let term = t.active_ws().and_then(|ws| ws.active_terminal());
                            let dest = t
                                .workspaces
                                .iter()
                                .find(|w| w.rec.name == name)
                                .map(|w| w.rec.id);
                            if let (Some(term), Some(dest)) = (term, dest) {
                                t.move_terminals(&[term], dest, window, cx);
                            }
                        }
                        ("panel_files", _) => {
                            t.show_panel_tab(crate::app::files::PanelTab::Files, cx)
                        }
                        ("open_file", path) => t.open_file(path.into(), cx),
                        ("toggle_changes", _) => t.toggle_show_changes(cx),
                        ("open_change", name) => {
                            let change = t
                                .files
                                .checkouts
                                .values()
                                .flat_map(|c| &c.files)
                                .find(|f| f.name == name)
                                .map(|f| (f.path.clone(), f.dir));
                            if let Some((path, dir)) = change {
                                t.open_change(path, dir, cx);
                            }
                        }
                        ("find_file", text) => {
                            if t.files.finder.is_none() {
                                t.toggle_finder(window, cx);
                            }
                            if let Some(finder) = &t.files.finder {
                                finder
                                    .input
                                    .clone()
                                    .update(cx, |input, cx| input.set_text(text, cx));
                            }
                        }
                        ("home", _) => t.open_home(window, cx),
                        ("home_agent", id) => t.set_home_agent(id, cx),
                        ("home_chat_only", _) => {
                            t.set_home_target(app::home::HomeTarget::ChatOnly, cx)
                        }
                        ("home_send", text) => t.home_send(text, window, cx),
                        ("home_open", agent) => {
                            let key = t
                                .home_history_entries()
                                .iter()
                                .find(|e| agent.is_empty() || e.agent == agent)
                                .map(|e| e.key.clone());
                            if let Some(key) = key {
                                t.home_open_entry(&key, window, cx);
                            }
                        }
                        ("home_resume", _) => {
                            if let Some(id) = t.home.conversations.first().map(|c| c.id) {
                                t.home_resume(id, window, cx);
                            }
                        }
                        ("open_url", url) => t.open_url(url, window, cx),
                        // A close button click on the active terminal; `cmd` holds ⌘.
                        ("close_term", keys) => {
                            if let Some(id) = t.active_ws().and_then(|ws| ws.active_terminal()) {
                                let modifiers = gpui::Modifiers {
                                    platform: keys == "cmd",
                                    ..Default::default()
                                };
                                t.close_terminal_clicked(id, modifiers, window, cx);
                            }
                            println!("close_term modal={}", t.modal.is_some());
                        }
                        ("close", _) => t.do_close_workspace(t.active, false, window, cx),
                        ("delete", _) => t.do_close_workspace(t.active, true, window, cx),
                        ("reopen", name) => {
                            if let Some(id) = t
                                .closed
                                .iter()
                                .find(|w| name.is_empty() || w.name == name)
                                .map(|w| w.id)
                            {
                                t.reopen_workspace(id, window, cx);
                            }
                        }
                        _ => eprintln!("unknown operation: {op}"),
                    })
                });
            }
        })
        .detach();
}

/// Headless checks (no screen access needed):
/// TELAR_AUTORUN writes a command into the active terminal,
/// TELAR_DUMP_AFTER=<ms> prints app state and quits.
fn debug_hooks(view: &gpui::Entity<Telar>, cx: &mut App) {
    if let Ok(cmd) = std::env::var("TELAR_AUTORUN") {
        let view = view.clone();
        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(800))
                .await;
            let _ = view.update(cx, |t, cx| {
                if let Some(e) = t
                    .active_ws()
                    .and_then(|w| w.active_terminal())
                    .and_then(|id| t.terms.get(&id))
                {
                    e.view.read(cx).write_str(&format!("{cmd}\r"));
                }
            });
        })
        .detach();
    }
    if let Some(ms) = std::env::var("TELAR_DUMP_AFTER")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
    {
        let view = view.clone();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(ms)).await;
            let _ = cx.update(|cx| {
                let t = view.read(cx);
                println!("appearance id={} bg=#{:06x} settings_open={}", t.appearance.active, t.config.background.hex(), t.settings_panel.is_some());
                println!("chrome sidebar={} inspector={} command_buffer_empty={}", t.show_sidebar, t.show_inspector, t.command_input.read(cx).text().is_empty());
                println!("dashboard_open={}", t.dashboard_open());
                println!("onboarding={:?}", t.onboarding.as_ref().map(|o| o.step_names()));
                println!("panel={:?} root={:?} show_changes={}", t.panel_tab, t.files.root, t.appearance.show_changes);
                for row in t.files.rows.iter().take(12) {
                    println!("file_row {row:?}");
                }
                for (path, checkout) in &t.files.checkouts {
                    println!("checkout {} files={} +{} -{} error={:?}", path.display(), checkout.files.len(), checkout.added, checkout.removed, checkout.error);
                }
                if let Some(file) = t.editor.state.active_file() {
                    println!("viewer open={} full={} file={} mode={:?} lines={} diff={:?}", t.editor_open(), t.editor_full(), file.name(), file.mode, file.lines.len(), file.diff.as_ref().map(|d| (d.rows.len(), d.added, d.removed)));
                }
                println!("home_open={} target={:?} agent={:?} agents={:?}", t.home_open(), t.home.target, t.home_agent().map(|a| &a.id), t.home.agents.as_ref().map(|a| a.iter().map(|a| (a.id.as_str(), a.availability)).collect::<Vec<_>>()));
                let started = std::time::Instant::now();
                let rounds = 100;
                let mut rows = 0;
                for _ in 0..rounds {
                    rows = t.home_history_entries().len();
                }
                println!("home_history rows={rows} build_us={}", started.elapsed().as_micros() / rounds);
                for entry in t.home_history_entries().iter().take(std::env::var("TELAR_DUMP_HISTORY").ok().and_then(|v| v.parse().ok()).unwrap_or(8)) {
                    println!("history {:?} {:?} agent={} ws={:?} cwd={} updated={}", entry.key, entry.title, entry.agent, entry.workspace, entry.cwd.display(), entry.updated);
                }
                for conv in &t.home.conversations {
                    println!("conversation {} {:?} agent={} ws={:?} cwd={} session={:?} status={} live={:?}", conv.id, conv.title, conv.agent_id, conv.workspace_id, conv.cwd.display(), conv.session_id, conv.status, t.home.live_terminal(conv.id));
                }
                println!("window_blur={:?} opacity={:.2} radius={:?}", t.appearance.blur, t.config.background_opacity, t.window_material.applied_radius());
                let r = &t.completion.response;
                println!("composer text={:?} menu_open={} selected={} ghost={:?} pending={} items={:?}", t.command_input.read(cx).text(), t.completion.menu.open, t.completion.menu.selected, r.ghost, r.pending, r.items.iter().take(6).map(|s| (s.group(), s.candidate.replacement.as_str(), s.candidate.description.as_deref())).collect::<Vec<_>>());
                println!("composer mode={:?} detail={} actions={:?}", t.completion.mode, t.completion.menu.detail, t.completion.actions(t.command_input.read(cx).text()).iter().map(|a| a.label.clone()).collect::<Vec<_>>());
                if let Some(id) = t.active_ws().and_then(|ws| ws.active_terminal()) {
                    println!("runtimes={:?}", t.runtime_badges(id));
                }
                for (i, ws) in t.workspaces.iter().enumerate() {
                    println!("ws[{i}] {} terms={:?} panes={:?} focused={}{}", ws.rec.name, ws.terminals, ws.panes, ws.focused_pane, if i == t.active { " (active)" } else { "" });
                    for r in t.ws_repos(ws) {
                        println!("   repo {} worktrees={:?}", r.display(), t.repos.get(&r).map(|w| w.iter().map(|w| w.label()).collect::<Vec<_>>()));
                    }
                }
                for (id, e) in &t.terms {
                    let v = e.view.read(cx);
                    let s = v.backend.size();
                    println!("term {id} {} '{}' {}x{} home={} cwd={} fg={:?} agent={:?} state={:?} subagents={} interactive={}", v.debug_geom(), t.display_name(*id, cx), s.cols, s.rows, e.rec.home.display(), e.cwd.display(), e.fg.as_ref().map(|f| &f.name), e.tracker.agent_id, e.tracker.state, e.tracker.subagents.len(), e.interactive);
                    println!("running_command[{id}]={:?}", e.running_command);
                    for b in v.backend.block_headers(200) {
                        println!("block[{id}] command={:?} cwd={:?} result={:?}", b.command, b.cwd, b.result.map(|r| (r.exit, r.ms)));
                    }
                    for l in v.backend.tail_lines(6) {
                        println!("    | {l}");
                    }
                }
                println!("attachments_open={}", t.attachments.is_some());
                println!("update build={:?} available={:?}", update::Build::current().map(|b| b.sha.get(..7).unwrap_or(b.sha)), t.update_available.as_ref().map(|m| m.short_sha()));
                let mut flashed: Vec<_> = t.tree_flash.iter().map(|(id, (at, _))| (*id, at.elapsed().as_millis())).collect();
                flashed.sort();
                println!("tree_flash={flashed:?}");
                for line in t.debug_tree() {
                    println!("{line}");
                }
                for toast in &t.toasts {
                    println!("toast term={} {:?} {:?}", toast.terminal, toast.title, toast.body);
                }
                for w in &t.closed {
                    println!("closed {} panes={:?}", w.name, w.panes);
                }
                for p in &t.ports {
                    println!("port :{} pid={} {} owner={:?}", p.port, p.pid, p.cmd, p.owner);
                }
                cx.quit();
            });
        })
        .detach();
    }
}
