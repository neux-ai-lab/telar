//! Sessions agent CLIs saved on disk, so the Home tab can list and resume
//! chats started anywhere (not only from Telar). Read-only and blocking: run
//! it off the UI thread. Each reader is best effort: a format it does not
//! understand yields fewer sessions, never an error.
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

/// A session an agent CLI saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PastSession {
    pub id: String,
    pub cwd: PathBuf,
    pub title: String,
    /// Unix seconds of the last activity.
    pub updated: i64,
}

/// Bytes read from the start of a Claude transcript (cwd, first prompt).
const HEAD: u64 = 128 * 1024;
/// Bytes read from its end (the latest title).
const TAIL: u64 = 128 * 1024;

/// The newest `limit` sessions saved by the agent `kind` ("claude", "codex"
/// or "opencode"), newest first.
pub fn past_sessions(kind: &str, limit: usize) -> Vec<PastSession> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let env_dir =
        |name: &str, default: PathBuf| std::env::var_os(name).map(PathBuf::from).unwrap_or(default);
    let mut found = match kind {
        "claude" => claude_sessions(
            &env_dir("CLAUDE_CONFIG_DIR", home.join(".claude")).join("projects"),
            limit,
        ),
        "codex" => codex_sessions(&env_dir("CODEX_HOME", home.join(".codex")), limit),
        "opencode" => opencode_sessions(&opencode_db(&home), limit),
        _ => Vec::new(),
    };
    found.sort_by_key(|s| std::cmp::Reverse(s.updated));
    found.truncate(limit);
    found
}

pub(crate) fn opencode_db(home: &Path) -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local").join("share"))
        .join("opencode")
        .join("opencode.db")
}

fn unix(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Files matching `keep` in `dir`, newest first, at most `limit`.
fn newest_files(
    dirs: impl IntoIterator<Item = PathBuf>,
    keep: impl Fn(&str) -> bool,
    limit: usize,
) -> Vec<(SystemTime, PathBuf)> {
    let mut files: Vec<(SystemTime, PathBuf)> = dirs
        .into_iter()
        .flat_map(|dir| fs::read_dir(dir).into_iter().flatten().flatten())
        .filter(|e| keep(&e.file_name().to_string_lossy()))
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            meta.is_file()
                .then(|| Some((meta.modified().ok()?, e.path())))?
        })
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    files.truncate(limit);
    files
}

fn read_range(path: &Path, from_end: bool, len: u64) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    if from_end {
        let size = file.metadata().ok()?.len();
        file.seek(SeekFrom::Start(size.saturating_sub(len))).ok()?;
    }
    let mut bytes = Vec::new();
    file.take(len).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Complete JSON lines of a possibly cut text.
fn json_lines(text: &str) -> impl Iterator<Item = Value> + '_ {
    text.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
}

/// One line of at most 100 characters.
fn clean_title(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= 100 {
        return line;
    }
    let cut: String = line.chars().take(99).collect();
    format!("{}…", cut.trim_end())
}

// ---------- Claude Code: projects/<folder>/<session>.jsonl ----------

fn claude_sessions(projects: &Path, limit: usize) -> Vec<PastSession> {
    let dirs = fs::read_dir(projects)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir());
    newest_files(dirs, |name| name.ends_with(".jsonl"), limit)
        .into_iter()
        .filter_map(|(modified, path)| {
            let id = path.file_stem()?.to_string_lossy().into_owned();
            let head = read_range(&path, false, HEAD)?;
            let tail = read_range(&path, true, TAIL).unwrap_or_default();
            let (cwd, prompt) = claude_head(&head);
            let title = claude_title(&tail)
                .or_else(|| claude_title(&head))
                .or(prompt)?;
            Some(PastSession {
                id,
                cwd: cwd?,
                title: clean_title(&title),
                updated: unix(modified),
            })
        })
        .collect()
}

/// The session's folder and first typed prompt.
fn claude_head(text: &str) -> (Option<PathBuf>, Option<String>) {
    let mut cwd = None;
    let mut prompt = None;
    for line in json_lines(text) {
        if cwd.is_none() {
            cwd = line["cwd"].as_str().map(PathBuf::from);
        }
        if prompt.is_none()
            && line["type"] == "user"
            && line["isMeta"] != true
            && let Some(content) = line["message"]["content"].as_str()
            // Command echoes and caveats are wrapped in tags.
            && !content.trim_start().starts_with('<')
            && !content.trim().is_empty()
        {
            prompt = Some(content.to_owned());
        }
        if cwd.is_some() && prompt.is_some() {
            break;
        }
    }
    (cwd, prompt)
}

/// The latest title: one the user set, else the generated one.
fn claude_title(text: &str) -> Option<String> {
    let mut custom = None;
    let mut generated = None;
    for line in json_lines(text) {
        match line["type"].as_str() {
            Some("custom-title") => custom = line["customTitle"].as_str().map(str::to_owned),
            Some("ai-title") => generated = line["aiTitle"].as_str().map(str::to_owned),
            Some("summary") => generated = line["summary"].as_str().map(str::to_owned),
            _ => {}
        }
    }
    custom.or(generated).filter(|t| !t.trim().is_empty())
}

// ---------- Codex: sessions/YYYY/MM/DD/rollout-*.jsonl ----------

fn codex_sessions(root: &Path, limit: usize) -> Vec<PastSession> {
    let days = crate::launch::newest_day_dirs(&root.join("sessions"), 90);
    let files = newest_files(
        days,
        |name| name.starts_with("rollout-") && name.ends_with(".jsonl"),
        limit,
    );
    if files.is_empty() {
        return Vec::new();
    }
    let names =
        codex_names(&fs::read_to_string(root.join("session_index.jsonl")).unwrap_or_default());
    let prompts =
        codex_first_prompts(&fs::read_to_string(root.join("history.jsonl")).unwrap_or_default());
    files
        .into_iter()
        .filter_map(|(modified, path)| {
            let head = read_range(&path, false, 64 * 1024)?;
            let (id, cwd) = codex_meta(&head)?;
            let title = names
                .iter()
                .rev()
                .find(|(i, _)| *i == id)
                .or_else(|| prompts.iter().find(|(i, _)| *i == id))
                .map(|(_, t)| t.clone())
                .unwrap_or_else(|| "Codex session".into());
            Some(PastSession {
                id,
                cwd,
                title: clean_title(&title),
                updated: unix(modified),
            })
        })
        .collect()
}

/// Id and folder from the `session_meta` first line.
fn codex_meta(head: &str) -> Option<(String, PathBuf)> {
    let meta: Value = serde_json::from_str(head.lines().next()?).ok()?;
    if meta["type"] != "session_meta" {
        return None;
    }
    let payload = &meta["payload"];
    let id = payload["id"].as_str().or(payload["session_id"].as_str())?;
    let cwd = payload["cwd"].as_str()?;
    Some((id.to_owned(), PathBuf::from(cwd)))
}

/// `session_index.jsonl`: thread names, oldest first (renames come later).
fn codex_names(text: &str) -> Vec<(String, String)> {
    json_lines(text)
        .filter_map(|l| {
            Some((
                l["id"].as_str()?.to_owned(),
                l["thread_name"].as_str()?.to_owned(),
            ))
        })
        .filter(|(_, name)| !name.trim().is_empty())
        .collect()
}

/// `history.jsonl`: each session's first prompt.
fn codex_first_prompts(text: &str) -> Vec<(String, String)> {
    let mut seen = std::collections::HashSet::new();
    json_lines(text)
        .filter_map(|l| {
            Some((
                l["session_id"].as_str()?.to_owned(),
                l["text"].as_str()?.to_owned(),
            ))
        })
        .filter(|(id, _)| seen.insert(id.clone()))
        .collect()
}

// ---------- OpenCode: opencode.db ----------

/// Top-level, unarchived sessions with `created`, newest update first.
pub(crate) fn opencode_rows(db: &Path, limit: usize) -> Vec<(PastSession, i64)> {
    use rusqlite::{Connection, OpenFlags};
    if !db.is_file() {
        return Vec::new();
    }
    let Ok(conn) = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) else {
        return Vec::new();
    };
    let _ = conn.busy_timeout(std::time::Duration::from_millis(200));
    let query = |conn: &Connection| -> rusqlite::Result<Vec<(PastSession, i64)>> {
        let mut stmt = conn.prepare(
            "SELECT id, directory, title, time_updated, time_created FROM session
             WHERE parent_id IS NULL AND time_archived IS NULL
             ORDER BY time_updated DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit as i64], |r| {
            Ok((
                PastSession {
                    id: r.get(0)?,
                    cwd: PathBuf::from(r.get::<_, String>(1)?),
                    title: clean_title(&r.get::<_, String>(2)?),
                    updated: r.get::<_, i64>(3)? / 1000,
                },
                r.get::<_, i64>(4)?,
            ))
        })?;
        rows.collect()
    };
    query(&conn).unwrap_or_else(|err| {
        eprintln!("telar: could not read OpenCode sessions: {err}");
        Vec::new()
    })
}

fn opencode_sessions(db: &Path, limit: usize) -> Vec<PastSession> {
    opencode_rows(db, limit)
        .into_iter()
        .map(|(s, _)| s)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_titles_prefer_custom_then_generated_then_prompt() {
        let head = r#"{"type":"mode","mode":"normal"}
{"type":"user","cwd":"/repo","isMeta":true,"message":{"content":"meta"}}
{"type":"user","cwd":"/repo","message":{"content":"<command-name>/clear</command-name>"}}
{"type":"user","cwd":"/repo","message":{"content":"Fix the build"}}
{"type":"ai-title","aiTitle":"Build fix"}
{"type":"user","cwd":"/repo","message":{"content":[{"type":"tool_result"}]}}
{"type":"cut-of"#;
        assert_eq!(
            claude_head(head),
            (Some(PathBuf::from("/repo")), Some("Fix the build".into()))
        );
        assert_eq!(claude_title(head).as_deref(), Some("Build fix"));
        let renamed = format!("{head}\n{{\"type\":\"custom-title\",\"customTitle\":\"Mine\"}}");
        assert_eq!(claude_title(&renamed).as_deref(), Some("Mine"));
        assert_eq!(claude_title("{\"type\":\"user\"}"), None);
    }

    #[test]
    fn reads_claude_project_folders() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("-repo");
        fs::create_dir_all(project.join("abc")).unwrap();
        fs::write(
            project.join("abc.jsonl"),
            "{\"type\":\"user\",\"cwd\":\"/repo\",\"message\":{\"content\":\"hello\"}}\n",
        )
        .unwrap();
        fs::write(project.join("empty.jsonl"), "{\"type\":\"mode\"}\n").unwrap();
        let found = claude_sessions(temp.path(), 10);
        assert_eq!(found.len(), 1);
        assert_eq!(
            (found[0].id.as_str(), found[0].title.as_str()),
            ("abc", "hello")
        );
        assert_eq!(found[0].cwd, PathBuf::from("/repo"));
    }

    #[test]
    fn codex_titles_come_from_the_index_then_history() {
        let temp = tempfile::tempdir().unwrap();
        let day = temp.path().join("sessions/2026/12/14");
        fs::create_dir_all(&day).unwrap();
        for id in ["s1", "s2", "s3"] {
            fs::write(
                day.join(format!("rollout-x-{id}.jsonl")),
                format!(
                    "{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\",\"cwd\":\"/r\"}}}}\n"
                ),
            )
            .unwrap();
        }
        fs::write(
            temp.path().join("session_index.jsonl"),
            "{\"id\":\"s1\",\"thread_name\":\"Old\"}\n{\"id\":\"s1\",\"thread_name\":\"Renamed\"}\n",
        )
        .unwrap();
        fs::write(
            temp.path().join("history.jsonl"),
            "{\"session_id\":\"s2\",\"ts\":1,\"text\":\"first\"}\n{\"session_id\":\"s2\",\"ts\":2,\"text\":\"second\"}\n",
        )
        .unwrap();
        let mut found = codex_sessions(temp.path(), 10);
        found.sort_by(|a, b| a.id.cmp(&b.id));
        let titles: Vec<&str> = found.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["Renamed", "first", "Codex session"]);
    }

    #[test]
    fn reads_top_level_opencode_sessions() {
        let temp = tempfile::tempdir().unwrap();
        let db = temp.path().join("opencode.db");
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE session(id TEXT PRIMARY KEY, parent_id TEXT, directory TEXT NOT NULL,
                title TEXT NOT NULL, time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL,
                time_archived INTEGER);
             INSERT INTO session VALUES('ses_a',NULL,'/r','Alpha',1000,5000,NULL);
             INSERT INTO session VALUES('ses_b',NULL,'/r','Beta',1000,9000,NULL);
             INSERT INTO session VALUES('ses_c','ses_a','/r','Child',1000,9500,NULL);
             INSERT INTO session VALUES('ses_d',NULL,'/r','Gone',1000,9900,1);",
        )
        .unwrap();
        drop(conn);
        let found = opencode_sessions(&db, 10);
        let ids: Vec<&str> = found.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["ses_b", "ses_a"]);
        assert_eq!(found[0].updated, 9);
        assert!(opencode_sessions(&temp.path().join("missing.db"), 10).is_empty());
    }
}
