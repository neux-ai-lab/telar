//! Bounded, metadata-only projection of assistant usage from a hook's session log.
//! This runs in telar-hook, not on the UI thread. Raw log lines are never forwarded.
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

const LOG_LIMIT: u64 = 512 * 1024;
const SAMPLE_LIMIT: usize = 32;
const TOKEN_LIMIT: u64 = 1_000_000_000_000;

fn home(var: &str, fallback: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .map(PathBuf::from)
        .or_else(|| Some(dirs::home_dir()?.join(fallback)))
}

fn tail(path: &Path, root: &Path) -> Option<Vec<u8>> {
    if !path.is_absolute() || path.extension()? != "jsonl" {
        return None;
    }
    let path = path.canonicalize().ok()?;
    if !path.starts_with(root.canonicalize().ok()?) {
        return None;
    }
    let mut file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let skip = meta.len().saturating_sub(LOG_LIMIT);
    file.seek(SeekFrom::Start(skip)).ok()?;
    let mut data = Vec::new();
    file.take(LOG_LIMIT).read_to_end(&mut data).ok()?;
    if skip != 0 {
        let newline = data.iter().position(|b| *b == b'\n')?;
        return Some(data.split_off(newline + 1));
    }
    Some(data)
}

fn n(v: &Value, key: &str) -> Option<u64> {
    v[key].as_u64().filter(|v| *v <= TOKEN_LIMIT)
}

fn claude_tail(bytes: &[u8]) -> Value {
    let mut samples = Vec::new();
    let mut model_seen: Option<String> = None;
    for row in bytes
        .rsplit(|b| *b == b'\n')
        .filter_map(|row| serde_json::from_slice::<Value>(row).ok())
    {
        let msg = &row["message"];
        if row["type"] != "assistant" || row["isSidechain"] == true {
            continue;
        }
        let (Some(id), Some(at), Some(input), Some(output)) = (
            msg["id"].as_str(),
            row["timestamp"].as_str(),
            n(&msg["usage"], "input_tokens"),
            n(&msg["usage"], "output_tokens"),
        ) else {
            continue;
        };
        if samples.is_empty()
            && let Some(model) = msg["model"].as_str().filter(|m| m.len() <= 128)
        {
            model_seen = Some(model.to_owned());
        }
        let usage = &msg["usage"];
        let total = input
            + output
            + n(usage, "cache_creation_input_tokens").unwrap_or(0)
            + n(usage, "cache_read_input_tokens").unwrap_or(0);
        if total > 0 && !samples.iter().any(|sample: &Value| sample["id"] == id) {
            samples.push(json!({ "id":id, "tokens":total, "at":at }));
        }
        if samples.len() == SAMPLE_LIMIT {
            break;
        }
    }
    match model_seen {
        Some(model) => json!({"token_samples": samples, "model": model}),
        None => json!({"token_samples": samples}),
    }
}

/// Maps a rate-limit window to the slot the UI shows. Providers adjust window
/// lengths, so anything up to six hours is the session window and a week or
/// more is the weekly one.
fn window_key(minutes: u64) -> Option<&'static str> {
    match minutes {
        1..=360 => Some("five_hour"),
        361..=2880 => Some("one_day"),
        2881.. => Some("seven_day"),
        0 => None,
    }
}

/// Absolute reset time in unix seconds, from `resets_at` or the relative
/// `resets_in_seconds` some Codex versions write instead.
fn resets_at(quota: &Value, now: u64) -> Option<u64> {
    quota["resets_at"].as_u64().or_else(|| {
        quota["resets_in_seconds"]
            .as_u64()
            .filter(|s| *s <= 60 * 60 * 24 * 31)
            .map(|s| now + s)
    })
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn codex_tail(bytes: &[u8], now: u64) -> Value {
    let mut metadata = json!({});
    for row in bytes
        .rsplit(|b| *b == b'\n')
        .filter_map(|row| serde_json::from_slice::<Value>(row).ok())
    {
        let payload = &row["payload"];
        if row["type"] != "event_msg" || payload["type"] != "token_count" {
            continue;
        }
        let info = &payload["info"];
        for name in ["primary", "secondary"] {
            let quota = &payload["rate_limits"][name];
            let Some(key) = quota["window_minutes"].as_u64().and_then(window_key) else {
                continue;
            };
            if metadata.get(key).is_none() {
                metadata[key] = json!({
                    "used_percentage": quota["used_percent"],
                    "resets_at": resets_at(quota, now),
                });
            }
        }
        if let Some(total) = n(&info["total_token_usage"], "total_tokens") {
            let input = n(&info["last_token_usage"], "input_tokens");
            let capacity = n(info, "model_context_window").filter(|v| *v != 0);
            metadata["session_tokens"] = json!(total);
            metadata["context_tokens"] = json!(input);
            metadata["context_capacity"] = json!(capacity);
            metadata["output_tokens"] = json!(n(&info["last_token_usage"], "output_tokens"));
            metadata["cached_input_tokens"] =
                json!(n(&info["last_token_usage"], "cached_input_tokens"));
            metadata["context_remaining"] = json!(
                input
                    .zip(capacity)
                    .map(|(used, limit)| 100.0 * (1.0 - (used as f64 / limit as f64).min(1.0)))
            );
            metadata["token_samples"] = json!([{"id": total.to_string(), "tokens": total,
                "cumulative": true, "at": row["timestamp"]}]);
            break;
        }
    }
    metadata
}

/// Day folders (`sessions/YYYY/MM/DD`) searched for a running Codex session.
const CODEX_DAYS: usize = 2;
/// The first line (`session_meta`) carries long instructions; read at most this.
const META_LIMIT: u64 = 256 * 1024;

fn sorted_dirs(dir: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort_unstable_by(|a, b| b.cmp(a));
    dirs
}

/// Newest day folders first.
fn recent_day_dirs(root: &Path) -> Vec<PathBuf> {
    let mut days = Vec::new();
    for year in sorted_dirs(root) {
        for month in sorted_dirs(&year) {
            for day in sorted_dirs(&month) {
                days.push(day);
                if days.len() == CODEX_DAYS {
                    return days;
                }
            }
        }
    }
    days
}

fn session_cwd(path: &Path) -> Option<PathBuf> {
    use std::io::BufRead;
    let file = fs::File::open(path).ok()?;
    let mut line = Vec::new();
    std::io::BufReader::new(file.take(META_LIMIT))
        .read_until(b'\n', &mut line)
        .ok()?;
    let row: Value = serde_json::from_slice(&line).ok()?;
    (row["type"] == "session_meta")
        .then(|| row["payload"]["cwd"].as_str().map(PathBuf::from))
        .flatten()
}

/// The rollout log of a running Codex session, found from the session id a
/// hook reported or, without hooks, the newest session started in `cwd`.
pub fn find_codex_rollout(cwd: &Path, session: Option<&str>) -> Option<PathBuf> {
    find_rollout_in(
        &home("CODEX_HOME", ".codex")?.join("sessions"),
        cwd,
        session,
    )
}

fn find_rollout_in(root: &Path, cwd: &Path, session: Option<&str>) -> Option<PathBuf> {
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for day in recent_day_dirs(root) {
        for entry in fs::read_dir(&day).into_iter().flatten().flatten() {
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !name.starts_with("rollout-") || !name.ends_with(".jsonl") {
                continue;
            }
            let Ok(modified) = entry.metadata().and_then(|m| m.modified()) else {
                continue;
            };
            if best.as_ref().is_some_and(|(t, _)| *t >= modified) {
                continue;
            }
            let matches = match session {
                Some(id) => name.ends_with(&format!("{id}.jsonl")),
                None => session_cwd(&path).is_some_and(|c| c == cwd),
            };
            if matches {
                best = Some((modified, path));
            }
        }
    }
    best.map(|(_, path)| path)
}

/// Context, session tokens and rate limits from a Codex rollout log.
pub fn codex_usage(path: &Path) -> Option<Value> {
    let root = home("CODEX_HOME", ".codex")?;
    let bytes = tail(path, &root.join("sessions"))?;
    Some(codex_tail(&bytes, now_secs())).filter(|v| v.as_object().is_some_and(|o| !o.is_empty()))
}

pub fn enrich(source: &str, event: &mut Value) {
    let event_name = event["hook_event_name"].as_str();
    let Some(path) = event["transcript_path"].as_str().filter(|p| p.len() < 4096) else {
        return;
    };
    let path = Path::new(path);
    let data = match (source, event_name) {
        ("claude", Some("Stop" | "SessionEnd")) => home("CLAUDE_CONFIG_DIR", ".claude")
            .and_then(|root| tail(path, &root.join("projects")))
            .map(|bytes| claude_tail(&bytes)),
        // PostToolUse keeps context and limits current during a long turn.
        ("codex", Some("SessionStart" | "PostToolUse" | "Stop" | "SessionEnd")) => {
            home("CODEX_HOME", ".codex")
                .and_then(|root| {
                    tail(path, &root.join("sessions"))
                        .or_else(|| tail(path, &root.join("archived_sessions")))
                })
                .map(|bytes| codex_tail(&bytes, now_secs()))
        }
        _ => return,
    };
    if let Some(Value::Object(data)) = data
        && let Some(event) = event.as_object_mut()
    {
        event.extend(data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn projects_only_whitelisted_metadata_and_does_not_double_count_partials() {
        let part = |output| {
            json!({"type":"assistant","timestamp":"2026-06-01T07:20:00Z",
            "message":{"id":"m1","content":"private response","usage":{"input_tokens":8,"output_tokens":output,"cache_read_input_tokens":5}}})
        };
        let telemetry = claude_tail(format!("{}\n{}\n", part(1), part(2)).as_bytes());
        let samples = telemetry["token_samples"].as_array().unwrap();
        assert_eq!(samples.len(), 1);
        assert_eq!(samples[0]["tokens"], 15);
        assert!(!telemetry.to_string().contains("private"));
    }
    #[test]
    fn reads_codex_cumulative_usage_and_quota_separately() {
        let row = json!({"type":"event_msg","payload":{"type":"token_count",
            "info":{"total_token_usage":{"total_tokens":150},"last_token_usage":{"input_tokens":20},"model_context_window":100},
            "rate_limits":{"primary":{"window_minutes":300,"used_percent":10}}}});
        let sample = codex_tail(row.to_string().as_bytes(), 0);
        assert_eq!(sample["session_tokens"], 150);
        assert_eq!(sample["context_remaining"], 80.0);
        assert_eq!(sample["five_hour"]["used_percentage"], 10);
    }

    #[test]
    fn codex_windows_and_relative_resets() {
        let row = json!({"type":"event_msg","payload":{"type":"token_count","info":null,
            "rate_limits":{
                "primary":{"window_minutes":299,"used_percent":40,"resets_in_seconds":600},
                "secondary":{"window_minutes":10079,"used_percent":5,"resets_at":99}}}});
        let sample = codex_tail(row.to_string().as_bytes(), 1000);
        assert_eq!(sample["five_hour"]["resets_at"], 1600);
        assert_eq!(sample["seven_day"]["used_percentage"], 5);
        assert_eq!(sample["seven_day"]["resets_at"], 99);
        assert_eq!(window_key(0), None);
    }

    #[test]
    fn finds_codex_rollouts_by_session_or_cwd() {
        let home = tempfile::tempdir().unwrap();
        let day = home.path().join("sessions/2026/12/03");
        fs::create_dir_all(&day).unwrap();
        let meta = |cwd: &str| {
            format!(
                "{}\n",
                json!({"type":"session_meta","payload":{"id":"x","cwd":cwd}})
            )
        };
        fs::write(
            day.join("rollout-2026-12-03T10-00-00-aaaa.jsonl"),
            meta("/repo/a"),
        )
        .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(
            day.join("rollout-2026-12-03T11-00-00-bbbb.jsonl"),
            meta("/repo/b"),
        )
        .unwrap();
        let sessions = home.path().join("sessions");
        let found = |cwd: &str, s| {
            find_rollout_in(&sessions, Path::new(cwd), s)
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        };
        assert_eq!(
            found("/repo/a", None).as_deref(),
            Some("rollout-2026-12-03T10-00-00-aaaa.jsonl")
        );
        assert_eq!(
            found("/repo/b", None).as_deref(),
            Some("rollout-2026-12-03T11-00-00-bbbb.jsonl")
        );
        assert_eq!(
            found("/other", Some("aaaa")).as_deref(),
            Some("rollout-2026-12-03T10-00-00-aaaa.jsonl")
        );
        assert_eq!(found("/other", None), None);
    }
}
