//! Embeds the git commit Telar is built from, for the nightly update check.
//! `TELAR_BUILD_SHA` / `TELAR_BUILD_TIME` (unix seconds) override git.
use std::path::Path;
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let text = text.trim();
    (out.status.success() && !text.is_empty()).then(|| text.to_string())
}

fn var(name: &str) -> Option<String> {
    println!("cargo:rerun-if-env-changed={name}");
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn main() {
    let sha = var("TELAR_BUILD_SHA").or_else(|| git(&["rev-parse", "HEAD"]));
    let time = var("TELAR_BUILD_TIME").or_else(|| git(&["show", "-s", "--format=%ct", "HEAD"]));
    match (sha, time) {
        (Some(sha), Some(time))
            if sha.len() == 40
                && sha.bytes().all(|b| b.is_ascii_hexdigit())
                && time.parse::<u64>().is_ok() =>
        {
            println!("cargo:rustc-env=TELAR_BUILD_SHA={sha}");
            println!("cargo:rustc-env=TELAR_BUILD_TIME={time}");
        }
        (Some(sha), Some(time)) => println!(
            "cargo:warning=ignoring build metadata {sha:?} / {time:?}: expected a 40-character hex sha and unix seconds; the update check is off"
        ),
        _ => {}
    }
    // Rebuild when HEAD moves (checkout, commit, pull). In a linked worktree HEAD
    // is per-worktree while refs live in the common dir. Watching `refs/heads` as
    // a directory also catches the loose ref git writes for a branch that was only
    // in packed-refs. Only existing paths: a missing one reruns this every build.
    let git_dir = git(&["rev-parse", "--absolute-git-dir"]);
    let common = git(&["rev-parse", "--path-format=absolute", "--git-common-dir"]);
    let watched = [
        git_dir.as_deref().map(|d| Path::new(d).join("HEAD")),
        common.as_deref().map(|d| Path::new(d).join("refs/heads")),
        common.as_deref().map(|d| Path::new(d).join("packed-refs")),
    ];
    for path in watched.into_iter().flatten().filter(|p| p.exists()) {
        println!("cargo:rerun-if-changed={}", path.display());
    }
}
