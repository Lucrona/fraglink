//! Embed the git commit and build time in the server binary for Admin › Site settings.

use std::env;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn main() {
    println!("cargo:rerun-if-env-changed=FRAGLINK_GIT_SHA");
    println!("cargo:rerun-if-env-changed=FRAGLINK_BUILT_AT");
    println!("cargo:rerun-if-changed=build.rs");

    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".into()));
    let repo = manifest.join("../..");
    watch_git_head(&repo);

    let sha = env::var("FRAGLINK_GIT_SHA")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| git_stdout(&repo, &["rev-parse", "HEAD"]))
        .unwrap_or_else(|| "unknown".into());
    let short: String = if sha == "unknown" {
        "unknown".into()
    } else {
        sha.chars().take(7).collect()
    };
    let built_at = env::var("FRAGLINK_BUILT_AT")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(rfc3339_utc);

    println!("cargo:rustc-env=FRAGLINK_GIT_SHA={sha}");
    println!("cargo:rustc-env=FRAGLINK_GIT_SHA_SHORT={short}");
    println!("cargo:rustc-env=FRAGLINK_BUILT_AT={built_at}");
}

/// Rebuild when the checked-out commit moves, including on a non-main branch.
fn watch_git_head(repo: &PathBuf) {
    let git_dir = git_path(repo, &["rev-parse", "--git-dir"]);
    let common_dir = git_path(repo, &["rev-parse", "--git-common-dir"]);
    if let Some(dir) = git_dir.as_ref() {
        println!("cargo:rerun-if-changed={}", dir.join("HEAD").display());
    }
    if let Some(dir) = common_dir.as_ref() {
        println!(
            "cargo:rerun-if-changed={}",
            dir.join("packed-refs").display()
        );
    }
    if let Some(head_ref) = git_stdout(repo, &["symbolic-ref", "-q", "HEAD"]) {
        if let Some(dir) = common_dir.as_ref().or(git_dir.as_ref()) {
            println!("cargo:rerun-if-changed={}", dir.join(&head_ref).display());
        }
        if let Some(dir) = git_dir.as_ref() {
            println!("cargo:rerun-if-changed={}", dir.join(&head_ref).display());
        }
    }
}

fn git_path(repo: &PathBuf, args: &[&str]) -> Option<PathBuf> {
    let raw = git_stdout(repo, args)?;
    let path = PathBuf::from(&raw);
    Some(if path.is_absolute() {
        path
    } else {
        repo.join(path)
    })
}

fn git_stdout(repo: &PathBuf, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(repo)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8(out.stdout).ok()?;
    let s = s.trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn rfc3339_utc() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = secs / 86_400;
    let tod = secs % 86_400;
    let (y, m, d) = civil_from_days(days as i64);
    let hh = tod / 3600;
    let mm = (tod % 3600) / 60;
    let ss = tod % 60;
    format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
}

/// Howard Hinnant's civil-from-days: days since 1970-01-01 → (year, month, day).
fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y as i32, m as u32, d as u32)
}
