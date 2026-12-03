//! Per-session shell context: which shell, where it is, what it can run.
//!
//! With shell integration the context comes from the session state file written
//! by the shell's prompt hook (see `telarterm_term::shell_integration`). Without
//! it, the app builds a fallback from the polled cwd and Telar's own `PATH`.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ShellKind {
    Zsh,
    Bash,
    Fish,
    #[default]
    Other,
}

impl ShellKind {
    /// From a program path or argv[0] (`/bin/zsh`, `-zsh`, `fish`).
    pub fn from_program(program: &str) -> Self {
        let name = program.rsplit('/').next().unwrap_or(program);
        match name.trim_start_matches('-') {
            "zsh" => Self::Zsh,
            "bash" => Self::Bash,
            "fish" => Self::Fish,
            _ => Self::Other,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Zsh => "zsh",
            Self::Bash => "bash",
            Self::Fish => "fish",
            Self::Other => "sh",
        }
    }

    /// Builtins and keywords worth offering in command position.
    pub fn builtins(self) -> &'static [&'static str] {
        const POSIX: &[&str] = &[
            "alias", "bg", "cd", "command", "echo", "eval", "exec", "exit", "export", "false",
            "fg", "jobs", "kill", "printf", "pwd", "read", "set", "source", "test", "true", "type",
            "ulimit", "umask", "unalias", "unset", "wait",
        ];
        const ZSH: &[&str] = &[
            "alias",
            "autoload",
            "bg",
            "bindkey",
            "builtin",
            "cd",
            "command",
            "dirs",
            "disown",
            "echo",
            "emulate",
            "eval",
            "exec",
            "exit",
            "export",
            "false",
            "fc",
            "fg",
            "functions",
            "hash",
            "history",
            "jobs",
            "kill",
            "let",
            "local",
            "popd",
            "print",
            "printf",
            "pushd",
            "pwd",
            "read",
            "rehash",
            "set",
            "setopt",
            "source",
            "test",
            "true",
            "type",
            "typeset",
            "ulimit",
            "umask",
            "unalias",
            "unfunction",
            "unset",
            "unsetopt",
            "wait",
            "whence",
            "where",
            "which",
            "zle",
            "zmodload",
            "zstyle",
        ];
        const BASH: &[&str] = &[
            "alias", "bg", "bind", "builtin", "cd", "command", "compgen", "complete", "declare",
            "dirs", "disown", "echo", "enable", "eval", "exec", "exit", "export", "false", "fc",
            "fg", "hash", "help", "history", "jobs", "kill", "let", "local", "mapfile", "popd",
            "printf", "pushd", "pwd", "read", "readonly", "set", "shopt", "source", "test", "true",
            "type", "typeset", "ulimit", "umask", "unalias", "unset", "wait",
        ];
        const FISH: &[&str] = &[
            "abbr",
            "alias",
            "bg",
            "bind",
            "builtin",
            "cd",
            "command",
            "commandline",
            "complete",
            "contains",
            "count",
            "echo",
            "emit",
            "eval",
            "exec",
            "exit",
            "false",
            "fg",
            "functions",
            "history",
            "jobs",
            "math",
            "printf",
            "pwd",
            "random",
            "read",
            "set",
            "set_color",
            "source",
            "status",
            "string",
            "test",
            "true",
            "type",
            "ulimit",
            "wait",
        ];
        match self {
            Self::Zsh => ZSH,
            Self::Bash => BASH,
            Self::Fish => FISH,
            Self::Other => POSIX,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ShellContext {
    pub shell: ShellKind,
    pub cwd: PathBuf,
    pub home: Option<PathBuf>,
    pub path: Arc<[PathBuf]>,
    pub aliases: Arc<BTreeMap<String, String>>,
    pub functions: Arc<BTreeSet<String>>,
    /// Literal command-position abbreviations from Fish.
    pub abbreviations: Arc<BTreeMap<String, String>>,
    /// Exported variable names. Values are never collected.
    pub env_names: Arc<[String]>,
    pub last_status: Option<i32>,
    /// True when this context came from the shell's own prompt hook.
    pub integrated: bool,
}

/// Marks a complete state file; the hook truncates and rewrites in place, so a
/// reader may observe a partial write and must retry later.
pub const STATE_END: &str = "end";

impl ShellContext {
    /// Context without shell integration: polled cwd plus the app's own `PATH`.
    pub fn fallback(
        shell: ShellKind,
        cwd: PathBuf,
        path_var: Option<&str>,
        env_names: Vec<String>,
    ) -> Self {
        Self {
            shell,
            cwd,
            home: std::env::var_os("HOME").map(PathBuf::from),
            path: split_path(path_var.unwrap_or_default()).into(),
            aliases: Default::default(),
            functions: Default::default(),
            abbreviations: Default::default(),
            env_names: env_names.into(),
            last_status: None,
            integrated: false,
        }
    }

    /// Parses a session state file. `None` if incomplete (no trailing `end`) or empty.
    ///
    /// Format, one record per line, tab-separated:
    /// `shell <name>` · `cwd <path>` · `path <PATH>` · `status <n>` · `env <NAME>` ·
    /// `alias <name> <value>` · `aliasdef <shell alias syntax>` · `function <name>` ·
    /// `abbr <name> <value>` · `end`, plus raw builtin output in
    /// `env-begin` / `aliasdef-begin` / `function-begin` … `-end` sections.
    pub fn from_state(text: &str, home: Option<PathBuf>) -> Option<Self> {
        if text.lines().last() != Some(STATE_END) {
            return None;
        }
        let mut ctx = Self {
            home,
            integrated: true,
            ..Self::default()
        };
        let mut aliases = BTreeMap::new();
        let mut functions = BTreeSet::new();
        let mut abbreviations = BTreeMap::new();
        let mut env = Vec::new();
        let mut has_cwd = false;
        let mut section = None;
        for line in text.lines() {
            if line == STATE_END && section.is_none() {
                continue;
            }
            match (section, line) {
                (None, "env-begin") => section = Some("env"),
                (None, "aliasdef-begin") => section = Some("aliasdef"),
                (None, "function-begin") => section = Some("function"),
                (Some("env"), "env-end")
                | (Some("aliasdef"), "aliasdef-end")
                | (Some("function"), "function-end") => section = None,
                (Some("env"), name) => {
                    if valid_name(name) {
                        env.push(name.to_string());
                    }
                }
                (Some("function"), name) => {
                    if valid_shortcut_name(name) {
                        functions.insert(name.to_string());
                    }
                }
                (Some(_), def) => {
                    if let Some((name, value)) = parse_alias_def(def) {
                        aliases.insert(name, value);
                    }
                }
                _ => {}
            }
            if section.is_some() || line.ends_with("-end") {
                continue;
            }
            let (key, rest) = line.split_once('\t').unwrap_or((line, ""));
            match key {
                "shell" => ctx.shell = ShellKind::from_program(rest),
                "cwd" if !rest.is_empty() => {
                    ctx.cwd = PathBuf::from(rest);
                    has_cwd = true;
                }
                "path" => ctx.path = split_path(rest).into(),
                "status" => ctx.last_status = rest.trim().parse().ok(),
                "env" if valid_name(rest) => env.push(rest.to_string()),
                "alias" => {
                    if let Some((name, value)) = rest.split_once('\t')
                        && !name.is_empty()
                    {
                        aliases.insert(name.to_string(), value.to_string());
                    }
                }
                "aliasdef" => {
                    if let Some((name, value)) = parse_alias_def(rest) {
                        aliases.insert(name, value);
                    }
                }
                "function" if valid_shortcut_name(rest) => {
                    functions.insert(rest.to_string());
                }
                "abbr" if ctx.shell == ShellKind::Fish => {
                    if let Some((name, value)) = rest.split_once('\t')
                        && valid_shortcut_name(name)
                        && !value.is_empty()
                    {
                        abbreviations.insert(name.to_string(), value.to_string());
                    }
                }
                _ => {}
            }
        }
        if section.is_some() || !has_cwd {
            return None;
        }
        env.sort();
        env.dedup();
        ctx.aliases = Arc::new(aliases);
        ctx.functions = Arc::new(functions);
        ctx.abbreviations = Arc::new(abbreviations);
        ctx.env_names = env.into();
        Some(ctx)
    }

    pub fn path_var(&self) -> String {
        std::env::join_paths(self.path.iter())
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// Expands a leading `~`/`~/` and resolves relative paths against the cwd.
    pub fn resolve(&self, value: &str) -> PathBuf {
        if value == "~" {
            return self.home.clone().unwrap_or_else(|| self.cwd.clone());
        }
        if let Some(rest) = value.strip_prefix("~/")
            && let Some(home) = &self.home
        {
            return home.join(rest);
        }
        let path = Path::new(value);
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.cwd.join(path)
        }
    }
}

pub fn split_path(var: &str) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    std::env::split_paths(var)
        .filter(|p| !p.as_os_str().is_empty() && seen.insert(p.clone()))
        .collect()
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn valid_shortcut_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || "_-.:+@".contains(c))
}

/// `alias ll='ls -l'` (bash), `ll='ls -l'` (zsh) or `alias ll 'ls -l'` (fish).
fn parse_alias_def(line: &str) -> Option<(String, String)> {
    let words = shell_words::split(line).ok()?;
    let mut words = words.into_iter().skip_while(|w| w == "alias");
    let first = words.next()?;
    if let Some((name, value)) = first.split_once('=') {
        return (!name.is_empty()).then(|| (name.to_string(), value.to_string()));
    }
    let value = words.collect::<Vec<_>>().join(" ");
    (!value.is_empty()).then_some((first, value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_complete_state_and_rejects_partial_writes() {
        let text = "shell\tzsh\ncwd\t/tmp/a b\npath\t/usr/bin:/bin:/usr/bin\nstatus\t1\nenv\tHOME\nenv\tbad-name\nalias\tll\tls -l\naliasdef\talias gs='git status'\naliasdef\talias g 'git'\nend\n";
        let ctx = ShellContext::from_state(text, None).unwrap();
        assert_eq!(ctx.shell, ShellKind::Zsh);
        assert_eq!(ctx.cwd, PathBuf::from("/tmp/a b"));
        assert_eq!(ctx.path.len(), 2);
        assert_eq!(ctx.last_status, Some(1));
        assert_eq!(&*ctx.env_names, &["HOME".to_string()]);
        assert_eq!(ctx.aliases.get("ll").unwrap(), "ls -l");
        assert_eq!(ctx.aliases.get("gs").unwrap(), "git status");
        assert_eq!(ctx.aliases.get("g").unwrap(), "git");
        assert!(ShellContext::from_state("shell\tzsh\ncwd\t/tmp\n", None).is_none());
        let bash = "shell\tbash\ncwd\t/w\nenv-begin\nHOME\nPATH\nenv-end\naliasdef-begin\nalias ll='ls -la'\naliasdef-end\nend\n";
        let ctx = ShellContext::from_state(bash, None).unwrap();
        assert_eq!(ctx.env_names.len(), 2);
        assert_eq!(ctx.aliases.get("ll").unwrap(), "ls -la");
    }

    #[test]
    fn shell_kind_and_paths() {
        assert_eq!(ShellKind::from_program("-zsh"), ShellKind::Zsh);
        assert_eq!(
            ShellKind::from_program("/opt/homebrew/bin/fish"),
            ShellKind::Fish
        );
        let ctx = ShellContext {
            cwd: "/work".into(),
            home: Some("/home/u".into()),
            ..Default::default()
        };
        assert_eq!(ctx.resolve("~/x"), PathBuf::from("/home/u/x"));
        assert_eq!(ctx.resolve("src"), PathBuf::from("/work/src"));
        assert_eq!(ctx.resolve("/etc"), PathBuf::from("/etc"));
    }
}
