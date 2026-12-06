//! Shell integration: start zsh, bash or fish with a small prompt hook that keeps a
//! per-session state file (cwd, PATH, aliases, exported variable *names*, last exit
//! status) for completions. The user's own startup files still run unchanged.
//!
//! The hook writes with shell builtins only (no process per prompt). The state file
//! is created `0600` inside a `0700` directory before the shell starts, and never
//! contains environment values or Telar's hook capability.
use std::collections::HashMap;
use std::fs;
use std::io;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// Bump when a script changes so running Telars never share incompatible copies.
const VERSION: &str = "4";
const ZSHENV: &str = include_str!("../assets/shell/zshenv.zsh");
const ZSH: &str = include_str!("../assets/shell/telar.zsh");
const BASH: &str = include_str!("../assets/shell/telar.bash");
const FISH: &str = include_str!("../assets/shell/telar.fish");

pub const ENV_STATE_FILE: &str = "TELAR_STATE_FILE";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shell {
    Zsh,
    Bash,
    Fish,
}

impl Shell {
    pub fn detect(program: &str) -> Option<Self> {
        match program.rsplit('/').next()?.trim_start_matches('-') {
            "zsh" => Some(Self::Zsh),
            "bash" => Some(Self::Bash),
            "fish" => Some(Self::Fish),
            _ => None,
        }
    }
}

/// How to start an integrated shell: extra env and, for bash/fish, the program.
#[derive(Debug, Default)]
pub struct Launch {
    pub env: HashMap<String, String>,
    /// `None` keeps the default login-shell spawn (zsh only needs `ZDOTDIR`).
    pub program: Option<(String, Vec<String>)>,
}

/// Script directory: `<data>/shell/<VERSION>`; state files: `<data>/sessions`.
pub struct Integration {
    scripts: PathBuf,
    sessions: PathBuf,
}

impl Integration {
    /// Writes the scripts (if changed) and prepares the private sessions directory.
    pub fn install(data_dir: &Path) -> io::Result<Self> {
        let scripts = data_dir.join("shell").join(VERSION);
        let sessions = data_dir.join("sessions");
        private_dir(&scripts)?;
        private_dir(&scripts.join("zsh"))?;
        private_dir(&sessions)?;
        write_if_changed(&scripts.join("zsh").join(".zshenv"), ZSHENV)?;
        write_if_changed(&scripts.join("zsh").join("telar.zsh"), ZSH)?;
        write_if_changed(&scripts.join("telar.bash"), BASH)?;
        write_if_changed(&scripts.join("telar.fish"), FISH)?;
        Ok(Self { scripts, sessions })
    }

    pub fn state_file(&self, term_id: i64) -> PathBuf {
        self.sessions.join(format!("{term_id}.state"))
    }

    /// Removes state files of sessions that no longer exist (crash leftovers).
    pub fn prune(&self, live: &[i64]) {
        let Ok(entries) = fs::read_dir(&self.sessions) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let id = path
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.parse::<i64>().ok());
            if path.extension().is_some_and(|e| e == "state")
                && id.is_some_and(|id| !live.contains(&id))
            {
                let _ = fs::remove_file(path);
            }
        }
    }

    /// Prepares terminal `term_id`. `command` is a configured shell command (program,
    /// args), else `shell` is the user's login shell (`$SHELL`). Returns `None` for
    /// programs without integration; they still run, just without the state file.
    pub fn launch(
        &self,
        shell: &str,
        command: Option<&(String, Vec<String>)>,
        term_id: i64,
    ) -> io::Result<Option<Launch>> {
        let program = command.map_or(shell, |(p, _)| p.as_str());
        let Some(kind) = Shell::detect(program) else {
            return Ok(None);
        };
        // A configured command runs as given (plus integration flags); the login shell
        // goes through `login` like alacritty's default spawn.
        let wrap = |args: Vec<String>| match command {
            Some((program, _)) => (program.clone(), args),
            None => login_wrapped(shell, &args),
        };
        let configured: Vec<String> = command.map(|(_, a)| a.clone()).unwrap_or_default();
        let state = self.state_file(term_id);
        // Created up front so the hook's truncating writes keep mode 0600.
        let _ = fs::remove_file(&state);
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&state)?;
        let mut launch = Launch::default();
        launch
            .env
            .insert(ENV_STATE_FILE.into(), state.to_string_lossy().into_owned());
        match kind {
            Shell::Zsh => {
                // ZDOTDIR is enough; a configured command keeps its own program/args.
                launch.program = command.cloned();
                if let Some(orig) = std::env::var_os("ZDOTDIR") {
                    launch.env.insert(
                        "TELAR_ZDOTDIR_ORIG".into(),
                        orig.to_string_lossy().into_owned(),
                    );
                }
                launch.env.insert(
                    "ZDOTDIR".into(),
                    self.scripts.join("zsh").to_string_lossy().into_owned(),
                );
            }
            Shell::Bash => {
                // `--init-file` is ignored by login shells; the script loads the
                // corresponding startup files before installing the hook instead.
                let login_flag = |a: &str| matches!(a, "-l" | "--login" | "-il" | "-li");
                if command.is_none() || configured.iter().any(|a| login_flag(a)) {
                    launch.env.insert("TELAR_BASH_LOGIN".into(), "1".into());
                }
                let init = self.scripts.join("telar.bash");
                let mut args = vec!["--init-file".into(), init.to_string_lossy().into_owned()];
                args.extend(configured.into_iter().filter_map(|a| match a.as_str() {
                    "-il" | "-li" => Some("-i".into()),
                    _ if login_flag(&a) => None,
                    _ => Some(a),
                }));
                launch.program = Some(wrap(args));
            }
            Shell::Fish => {
                let init = self.scripts.join("telar.fish");
                let mut args = vec![
                    "--init-command".into(),
                    format!("source {}", sh_quote(&init.to_string_lossy())),
                ];
                if command.is_none() {
                    args.push("--login".into());
                }
                args.extend(configured);
                launch.program = Some(wrap(args));
            }
        }
        Ok(Some(launch))
    }

    pub fn remove(&self, term_id: i64) {
        let _ = fs::remove_file(self.state_file(term_id));
    }
}

/// On macOS, run through `login` like alacritty's default so the shell is a tty
/// session with the user's environment (`-p`) and `.hushlogin` respected.
#[cfg(target_os = "macos")]
fn login_wrapped(shell: &str, args: &[String]) -> (String, Vec<String>) {
    let user = std::env::var("USER").unwrap_or_default();
    let hush = std::env::var_os("HOME")
        .map(PathBuf::from)
        .is_some_and(|h| h.join(".hushlogin").exists());
    let mut argv = vec![
        if hush { "-qflp" } else { "-flp" }.to_string(),
        user,
        shell.to_string(),
    ];
    argv.extend(args.iter().cloned());
    ("/usr/bin/login".into(), argv)
}

#[cfg(not(target_os = "macos"))]
fn login_wrapped(shell: &str, args: &[String]) -> (String, Vec<String>) {
    (shell.to_string(), args.to_vec())
}

/// Single-quotes for fish/POSIX source (`'it'\''s'`).
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn private_dir(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}

fn write_if_changed(path: &Path, content: &str) -> io::Result<()> {
    if fs::read_to_string(path).is_ok_and(|c| c == content) {
        return Ok(());
    }
    // Write-then-rename so a shell starting concurrently never sources half a file.
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    fs::write(&tmp, content)?;
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use std::time::Duration;

    #[test]
    fn install_is_private_and_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let integration = Integration::install(dir.path()).unwrap();
        Integration::install(dir.path()).unwrap();
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir.path().join("sessions")), 0o700);
        let launch = integration.launch("/bin/zsh", None, 7).unwrap().unwrap();
        let state = integration.state_file(7);
        assert_eq!(mode(&state), 0o600);
        assert_eq!(launch.env[ENV_STATE_FILE], state.to_string_lossy());
        assert!(launch.env["ZDOTDIR"].ends_with("zsh"));
        assert!(integration.launch("/bin/tcsh", None, 8).unwrap().is_none());
        // A configured fish command keeps its program and args, plus the init hook.
        let fish = (
            "/opt/homebrew/bin/fish".to_string(),
            vec!["--login".to_string()],
        );
        let launch = integration
            .launch("/bin/zsh", Some(&fish), 9)
            .unwrap()
            .unwrap();
        let (program, args) = launch.program.unwrap();
        assert_eq!(program, "/opt/homebrew/bin/fish");
        assert_eq!(args[0], "--init-command");
        assert_eq!(args.last().unwrap(), "--login");
        // A configured zsh command is kept verbatim (ZDOTDIR does the rest).
        let zsh = ("/bin/zsh".to_string(), vec!["-l".to_string()]);
        let launch = integration
            .launch("/bin/bash", Some(&zsh), 10)
            .unwrap()
            .unwrap();
        assert_eq!(launch.program, Some(zsh));
        integration.prune(&[]);
        assert!(!state.exists());
    }

    /// Runs the real hook in a non-login interactive shell and checks the record.
    fn run_hook(shell: &str, launch: &Launch, integration_dir: &Path, script: &str) {
        let mut cmd = Command::new(shell);
        cmd.envs(&launch.env)
            .env("HOME", integration_dir)
            .env("XDG_CONFIG_HOME", integration_dir)
            .env("XDG_DATA_HOME", integration_dir)
            .env("XDG_STATE_HOME", integration_dir)
            .env("TELAR_SECRET_VALUE", "s3cr3t");
        match Shell::detect(shell).unwrap() {
            Shell::Zsh => cmd.args(["-i", "-c", script]),
            Shell::Bash => {
                let (_, args) = launch.program.clone().unwrap();
                let init = args.iter().position(|a| a == "--init-file").unwrap();
                cmd.args(["--init-file", &args[init + 1], "-i", "-c", script])
            }
            Shell::Fish => {
                let (_, args) = launch.program.clone().unwrap();
                let init = args.iter().position(|a| a == "--init-command").unwrap();
                cmd.args(["--init-command", &args[init + 1], "-c", script])
            }
        };
        let out = wait_success(&mut cmd);
        assert!(out, "{shell} failed");
    }

    fn wait_success(cmd: &mut Command) -> bool {
        let mut child = cmd
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let start = std::time::Instant::now();
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                return status.success();
            }
            if start.elapsed() > Duration::from_secs(10) {
                let _ = child.kill();
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn real_shells_write_names_never_values() {
        for (id, shell, script) in [
            (
                1,
                "/bin/zsh",
                "cd /tmp; alias zz='ls -l'; export TELAR_SECRET_VALUE; _telar_precmd",
            ),
            (
                2,
                "/bin/bash",
                "cd /tmp; alias zz='ls -l'; export TELAR_SECRET_VALUE; _telar_precmd",
            ),
            (
                3,
                "/opt/homebrew/bin/fish",
                "cd /tmp; alias zz 'ls -l'; set -x TELAR_SECRET_VALUE s3cr3t; __telar_prompt",
            ),
            (
                4,
                "/usr/bin/fish",
                "cd /tmp; alias zz 'ls -l'; set -x TELAR_SECRET_VALUE s3cr3t; __telar_prompt",
            ),
        ] {
            if !Path::new(shell).exists() {
                continue;
            }
            let dir = tempfile::tempdir().unwrap();
            let (startup, plugin, definition) = match Shell::detect(shell).unwrap() {
                Shell::Zsh => (
                    ".zshrc",
                    "plugin.zsh",
                    "alias zz_plugin='git status'\nzz_function() { :; }",
                ),
                Shell::Bash => (
                    ".bash_profile",
                    "plugin.bash",
                    "alias zz_plugin='git status'\nzz_function() { :; }",
                ),
                Shell::Fish => (
                    "fish/config.fish",
                    "plugin.fish",
                    "alias zz_plugin 'git status'\nfunction zz_function; true; end\nabbr -a zz_abbr 'git checkout'\nabbr -a --regex 'zz.*' --function zz_function zz_dynamic",
                ),
            };
            fs::create_dir_all(dir.path().join(startup).parent().unwrap()).unwrap();
            fs::write(dir.path().join(plugin), definition).unwrap();
            fs::write(dir.path().join(startup), format!(". \"$HOME/{plugin}\"\n")).unwrap();
            let integration = Integration::install(dir.path()).unwrap();
            let launch = integration.launch(shell, None, id).unwrap().unwrap();
            // `-c` runs no prompt; call the hook explicitly after changing state.
            run_hook(shell, &launch, dir.path(), script);
            let state = fs::read_to_string(integration.state_file(id)).unwrap();
            assert!(state.ends_with("end\n"), "{shell}: {state}");
            assert!(
                state.contains("cwd\t/tmp") || state.contains("cwd\t/private/tmp"),
                "{shell}"
            );
            assert!(state.contains("TELAR_SECRET_VALUE"), "{shell}");
            assert!(!state.contains("s3cr3t"), "{shell} leaked a value");
            assert!(state.contains("zz"), "{shell}");
            assert!(state.contains("zz_plugin"), "{shell}: {state}");
            assert!(
                state
                    .lines()
                    .any(|line| matches!(line, "zz_function" | "function\tzz_function")),
                "{shell}: {state}"
            );
            if Shell::detect(shell) == Some(Shell::Fish) {
                assert!(state.contains("abbr\tzz_abbr\tgit checkout\n"), "{state}");
                assert!(!state.contains("abbr\tzz_dynamic"), "{state}");
            }
            let mode = fs::metadata(integration.state_file(id))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    /// Runs `script` in an interactive shell with the integration loaded and
    /// returns its stdout.
    fn hook_output(shell: &str, id: i64, script: &str) -> Option<String> {
        if !Path::new(shell).exists() {
            return None;
        }
        let dir = tempfile::tempdir().unwrap();
        let integration = Integration::install(dir.path()).unwrap();
        let launch = integration.launch(shell, None, id).unwrap().unwrap();
        let mut cmd = Command::new(shell);
        cmd.envs(&launch.env)
            .env("HOME", dir.path())
            .env("XDG_CONFIG_HOME", dir.path())
            .env("XDG_DATA_HOME", dir.path())
            .env("XDG_STATE_HOME", dir.path());
        match Shell::detect(shell).unwrap() {
            Shell::Zsh => cmd.args(["-i", "-c", script]),
            Shell::Bash => {
                let (_, args) = launch.program.clone().unwrap();
                let init = args.iter().position(|a| a == "--init-file").unwrap();
                cmd.args(["--init-file", &args[init + 1], "-i", "-c", script])
            }
            Shell::Fish => {
                let (_, args) = launch.program.clone().unwrap();
                let init = args.iter().position(|a| a == "--init-command").unwrap();
                cmd.args(["--init-command", &args[init + 1], "-c", script])
            }
        };
        let out = cmd.stdin(std::process::Stdio::null()).output().unwrap();
        assert!(
            out.status.success(),
            "{shell}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        Some(String::from_utf8(out.stdout).unwrap())
    }

    #[test]
    fn fish_prompts_still_see_the_failed_status() {
        // Fish's default prompt prints `[1]` after a failure; the link wrapper
        // must not reset $status before the user's prompt runs.
        let Some(out) = hook_output("/opt/homebrew/bin/fish", 9, "false; fish_prompt") else {
            return;
        };
        // Drop SGR color sequences (`ESC [ … m`).
        let mut plain = String::new();
        let mut chars = out.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\x1b' && chars.peek() == Some(&'[') {
                chars.by_ref().find(|c| *c == 'm');
            } else {
                plain.push(c);
            }
        }
        assert!(plain.contains("[1]"), "{out:?}");
    }

    #[test]
    fn real_shells_wrap_the_prompt_in_a_block_link() {
        // `-c` draws no prompt: run a failing command in an awkward directory,
        // call the prompt hooks, then print the prompt the shell would draw.
        let dir = "/tmp/telar blocks;a&b%c";
        fs::create_dir_all(dir).unwrap();
        for (id, shell, script) in [
            (
                1,
                "/bin/zsh",
                format!(
                    "function prompt_starship_precmd {{ :; }}; PROMPT='%~ %# '; cd '{dir}'; false; _telar_precmd; _telar_prompt; print -rn -- \"${{(%)PROMPT}}\""
                ),
            ),
            (
                2,
                "/bin/bash",
                format!(
                    "STARSHIP_SHELL=bash; PS1='\\w \\$ '; cd '{dir}'; false; _telar_precmd; _telar_prompt; printf %s \"$PS1\""
                ),
            ),
            (
                3,
                "/opt/homebrew/bin/fish",
                format!(
                    "set -g STARSHIP_SHELL fish; cd '{dir}'; false; emit fish_postexec; emit fish_prompt; fish_prompt"
                ),
            ),
        ] {
            let Some(out) = hook_output(shell, id, &script) else {
                continue;
            };
            // Raw bash PS1 spells the escapes; bash decodes them when drawing.
            let out = out.replace("\\[\\e", "\x1b").replace("\\a\\]", "\x07");
            let open = out
                .find("\x1b]8;;telar://prompt?")
                .unwrap_or_else(|| panic!("{shell}: {out:?}"));
            let rest = &out[open..];
            let uri_end = rest.find('\x07').unwrap();
            let uri = &rest[5..uri_end];
            assert!(uri.contains("exit=1"), "{shell}: {uri}");
            assert!(uri.contains("seq=1"), "{shell}: {uri}");
            assert!(uri.contains("style=starship"), "{shell}: {uri}");
            assert!(
                uri.contains("cwd=/tmp/telar%20blocks%3Ba%26b%25c")
                    || uri.contains("cwd=/private/tmp/telar%20blocks%3Ba%26b%25c"),
                "{shell}: {uri}"
            );
            assert!(!uri.contains(';'), "{shell}: {uri}");
            assert!(
                rest.contains("\x1b]8;;\x07"),
                "{shell}: link not closed: {out:?}"
            );
        }
    }

    #[test]
    fn installed_starship_prompt_keeps_command_blocks_enabled() {
        if !Path::new("/bin/zsh").exists()
            || Command::new("starship").arg("--version").output().is_err()
        {
            return;
        }
        let script = concat!(
            "eval \"$(starship init zsh)\"; ",
            "_telar_precmd; _telar_prompt; print -Pn -- \"${(%)PROMPT}\"; ",
            "printf 'git status\\r\\n'; ",
            "_telar_precmd; _telar_prompt; print -Pn -- \"${(%)PROMPT}\""
        );
        let Some(output) = hook_output("/bin/zsh", 11, script) else {
            return;
        };
        let mut term = alacritty_terminal::term::Term::new(
            alacritty_terminal::term::Config::default(),
            &alacritty_terminal::term::test::TermSize::new(180, 12),
            alacritty_terminal::event::VoidListener,
        );
        let mut parser: alacritty_terminal::vte::ansi::Processor =
            alacritty_terminal::vte::ansi::Processor::new();
        parser.advance(&mut term, output.as_bytes());
        let rows = crate::blocks::layout(
            &term,
            alacritty_terminal::index::Line(0),
            alacritty_terminal::index::Line(11),
        );
        assert!(
            rows.iter()
                .any(|row| matches!(row, crate::blocks::Row::Header(header)
                if header.command == "git status"
                    && header.detected_style == Some(crate::blocks::Style::Starship))),
            "Starship output did not yield a Starship command block: {output:?}"
        );
    }

    #[test]
    fn zsh_reports_how_long_the_command_took() {
        let script =
            "_telar_preexec; sleep 0.3; _telar_precmd; _telar_prompt; print -rn -- $PROMPT";
        let Some(out) = hook_output("/bin/zsh", 4, script) else {
            return;
        };
        let ms: u64 = out
            .split("&ms=")
            .nth(1)
            .and_then(|rest| rest.split('&').next())
            .and_then(|ms| ms.parse().ok())
            .unwrap_or_else(|| panic!("{out:?}"));
        assert!((250..5000).contains(&ms), "{ms}");
        // A prompt with no command in between reports no duration.
        let out = hook_output(
            "/bin/zsh",
            5,
            "_telar_precmd; _telar_prompt; print -rn -- $PROMPT",
        )
        .unwrap();
        assert!(out.contains("&ms=&"), "{out:?}");
    }

    #[test]
    fn configured_non_login_bash_reads_bashrc_not_profile() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(".bash_profile"), "alias zz_login='git log'").unwrap();
        fs::write(dir.path().join(".bashrc"), "alias zz_rc='git status'").unwrap();
        let integration = Integration::install(dir.path()).unwrap();
        let bash = ("/bin/bash".to_string(), vec![]);
        let launch = integration
            .launch("/bin/bash", Some(&bash), 1)
            .unwrap()
            .unwrap();
        run_hook(&bash.0, &launch, dir.path(), "_telar_precmd");
        let state = fs::read_to_string(integration.state_file(1)).unwrap();
        assert!(state.contains("zz_rc"));
        assert!(!state.contains("zz_login"));
    }
}
