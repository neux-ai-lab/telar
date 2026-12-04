//! ⌘V and drag & drop of files and images: a confirmation popover that
//! inserts the shell-quoted paths, so agents can be handed screenshots.
use super::*;
use crate::pasteboard::{self, Paste};
use std::sync::Arc;

/// Pasted images are kept this long, then removed at launch.
const KEEP_PASTED: Duration = Duration::from_secs(7 * 24 * 3600);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteTarget {
    /// The command field (the shell is idle).
    Composer,
    /// A program reading the terminal's keyboard (agent, TUI).
    Terminal(i64),
}

pub struct AttachmentItem {
    pub path: PathBuf,
    pub size: Option<u64>,
    pub is_image: bool,
}

pub struct Attachments {
    pub target: PasteTarget,
    pub items: Vec<AttachmentItem>,
    /// Clipboard image, shown from memory rather than reloaded from disk.
    pub image: Option<Arc<gpui::Image>>,
}

fn pasted_dir() -> PathBuf {
    telarterm_workspace::default_data_dir().join("pasted")
}

/// Paths as one shell word each, space separated, with a trailing space so
/// typing can continue.
pub fn quoted_paths(paths: &[&Path]) -> String {
    let mut out = paths
        .iter()
        .map(|p| telarterm_complete::quote::escape(&p.to_string_lossy()))
        .collect::<Vec<_>>()
        .join(" ");
    out.push(' ');
    out
}

impl Telar {
    pub(crate) fn prune_pasted_images(&self, cx: &mut Context<Self>) {
        cx.background_spawn(async move { pasteboard::prune(&pasted_dir(), KEEP_PASTED) })
            .detach();
    }

    /// ⌘V: files and images open the popover, text pastes right away.
    pub(crate) fn paste_into(
        &mut self,
        target: PasteTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match pasteboard::read(cx) {
            None => {}
            Some(Paste::Text(text)) => self.paste_text(target, &text, window, cx),
            Some(Paste::Files(paths)) => self.open_attachments(target, paths, None, window, cx),
            Some(Paste::Image(image)) => match pasteboard::save_image(&pasted_dir(), &image) {
                Ok(path) => {
                    self.open_attachments(target, vec![path], Some(Arc::new(image)), window, cx)
                }
                Err(err) => {
                    self.banner = Some((true, format!("Could not save the pasted image: {err}")));
                    cx.notify();
                }
            },
        }
    }

    fn paste_text(
        &mut self,
        target: PasteTarget,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            PasteTarget::Terminal(id) => {
                if let Some(entry) = self.terms.get(&id) {
                    entry.view.read(cx).paste_text(text);
                }
            }
            PasteTarget::Composer => {
                let mut lines = text.lines().filter(|l| !l.trim().is_empty());
                let first = lines.next().unwrap_or_default();
                if lines.next().is_some() {
                    self.banner = Some((
                        false,
                        "Pasted the first line: the command field holds one line. \
                         Use ⌘⇧R (raw input) to paste several."
                            .into(),
                    ));
                }
                self.command_input
                    .update(cx, |input, cx| input.insert(first, cx));
                self.focus_composer(window, cx);
            }
        }
        cx.notify();
    }

    /// Opens the popover for `paths`. Drops of folders are allowed.
    pub(crate) fn open_attachments(
        &mut self,
        target: PasteTarget,
        paths: Vec<PathBuf>,
        image: Option<Arc<gpui::Image>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        let items = paths
            .into_iter()
            .map(|path| AttachmentItem {
                size: std::fs::metadata(&path)
                    .ok()
                    .filter(|m| m.is_file())
                    .map(|m| m.len()),
                is_image: pasteboard::is_image(&path),
                path,
            })
            .collect();
        self.attachments = Some(Attachments {
            target,
            items,
            image,
        });
        window.focus(&self.attachment_focus);
        cx.notify();
    }

    /// Drop target: a pane's own terminal when a program reads it, else the composer.
    pub(crate) fn drop_paths(
        &mut self,
        terminal: Option<i64>,
        paths: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = match terminal {
            Some(id) if self.takes_raw_keys(id) => PasteTarget::Terminal(id),
            Some(id) => {
                if self.active_ws().and_then(|ws| ws.active_terminal()) != Some(id) {
                    self.show_terminal(id, window, cx);
                }
                PasteTarget::Composer
            }
            None => PasteTarget::Composer,
        };
        self.open_attachments(target, paths.to_vec(), None, window, cx);
    }

    pub(crate) fn confirm_attachments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(attachments) = self.attachments.take() else {
            return;
        };
        let paths: Vec<&Path> = attachments.items.iter().map(|i| i.path.as_path()).collect();
        let text = quoted_paths(&paths);
        match attachments.target {
            PasteTarget::Terminal(id) => {
                if let Some(entry) = self.terms.get(&id) {
                    entry.view.read(cx).paste_text(&text);
                }
                self.focus_active_pane(window, cx);
            }
            PasteTarget::Composer => {
                self.command_input
                    .update(cx, |input, cx| input.insert(&text, cx));
                self.focus_composer(window, cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn cancel_attachments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(attachments) = self.attachments.take() else {
            return;
        };
        match attachments.target {
            PasteTarget::Composer => self.focus_composer(window, cx),
            PasteTarget::Terminal(_) => self.focus_active_pane(window, cx),
        }
        cx.notify();
    }

    fn focus_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = gpui::Focusable::focus_handle(self.command_input.read(cx), cx);
        window.focus(&focus);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_quoted_one_word_each() {
        let a = Path::new("/tmp/My Shot (1).png");
        let b = Path::new("/tmp/plain.txt");
        let text = quoted_paths(&[a, b]);
        assert_eq!(text, "/tmp/My\\ Shot\\ \\(1\\).png /tmp/plain.txt ");
        let out = std::process::Command::new("/bin/sh")
            .args(["-c", &format!("printf '%s|' {text}")])
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            "/tmp/My Shot (1).png|/tmp/plain.txt|"
        );
    }
}
