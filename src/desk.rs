//! What is only on this Mac: `.env` files, changes not committed, branches
//! and stashes never pushed. Read only; nothing in a project is touched.

use crate::settings::private;
use crate::Result;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Made by tools, and large.
const SKIP: [&str; 16] = [
    "node_modules",
    "target",
    "dist",
    "build",
    ".next",
    ".venv",
    "venv",
    "Pods",
    "DerivedData",
    "vendor",
    "__pycache__",
    ".git",
    ".cache",
    "Library",
    ".Trash",
    ".gradle",
];
const LARGEST: u64 = 20 << 20;

#[derive(Debug, Default, Clone, Serialize, PartialEq)]
pub struct Found {
    /// Files with secrets.
    pub secrets: Vec<PathBuf>,
    /// Projects with something GitHub does not have.
    pub unpushed: Vec<PathBuf>,
}

fn secret(name: &str) -> bool {
    let n = name.to_lowercase();
    let sample = ["example", "sample", "template", "dist"]
        .iter()
        .any(|s| n.ends_with(s));
    !sample
        && (n == ".env"
            || n.starts_with(".env.")
            || n.ends_with(".env")
            || n == ".dev.vars"
            || n == "secrets.toml")
}

/// Looks through a folder. Links are not followed.
fn walk(dir: &Path, deep: u8, file: &mut dyn FnMut(&Path), project: &mut dyn FnMut(&Path)) {
    if dir.join(".git").exists() {
        project(dir);
    }
    for f in fs::read_dir(dir).into_iter().flatten().flatten() {
        let (Ok(kind), name) = (f.file_type(), f.file_name()) else {
            continue;
        };
        let name = name.to_string_lossy();
        if kind.is_file() && secret(&name) {
            file(&f.path());
        } else if kind.is_dir() && deep > 0 && !SKIP.contains(&&*name) {
            walk(&f.path(), deep - 1, file, project);
        }
    }
}

fn git(dir: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let o = Command::new("/usr/bin/git")
        .current_dir(dir)
        // Nothing is written, and nothing a project has set up is started.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "pack.threads=1",
        ])
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    o.status.success().then_some(o.stdout)
}

/// Copies everything found into `to`, a folder of its own.
pub fn collect(folders: &[PathBuf], to: &Path) -> Result<Found> {
    private(to)?;
    let mut found = Found::default();
    for root in folders {
        let (mut files, mut projects) = (vec![], vec![]);
        walk(root, 8, &mut |f| files.push(f.to_path_buf()), &mut |p| {
            projects.push(p.to_path_buf())
        });
        // The whole path, so that two folders of one name stay apart.
        let place = |p: &Path| to.join(p.strip_prefix("/").unwrap_or(p));
        for f in files {
            if fs::metadata(&f).is_ok_and(|m| m.len() <= LARGEST) && copy(&f, &place(&f))? {
                found.secrets.push(f);
            }
        }
        for p in projects {
            if work(&p, &place(&p).join("not-pushed"))? {
                found.unpushed.push(p);
            }
        }
    }
    found.secrets.sort();
    found.unpushed.sort();
    Ok(found)
}

fn copy(from: &Path, to: &Path) -> Result<bool> {
    if let Some(d) = to.parent() {
        fs::create_dir_all(d)?;
    }
    // Gone or closed to us in the meantime: the others still count.
    Ok(fs::copy(from, to).is_ok())
}

fn work(dir: &Path, to: &Path) -> Result<bool> {
    let mut any = false;
    // Local branches and stashes. "Refusing to create empty bundle" is the
    // good case: GitHub has everything.
    let name = to.join("commits.bundle");
    fs::create_dir_all(to)?;
    let path = name.to_string_lossy();
    let has_stash = git(dir, &["rev-parse", "--verify", "-q", "refs/stash"]).is_some();
    let mut args = vec!["bundle", "create", "-q", &path, "--branches"];
    if has_stash {
        args.push("refs/stash");
    }
    args.extend(["--not", "--remotes"]);
    any |= git(dir, &args).is_some() && name.exists();
    if let Some(d) = git(
        dir,
        &[
            "diff",
            "HEAD",
            "--binary",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
        ],
    ) {
        if !d.is_empty() {
            fs::write(to.join("changes.patch"), d)?;
            any = true;
        }
    }
    let new = git(dir, &["ls-files", "-z", "--others", "--exclude-standard"]).unwrap_or_default();
    for f in new.split(|b| *b == 0).filter(|f| !f.is_empty()).take(5000) {
        let f = PathBuf::from(String::from_utf8_lossy(f).into_owned());
        let from = dir.join(&f);
        if fs::symlink_metadata(&from).is_ok_and(|m| m.is_file() && m.len() <= LARGEST) {
            any |= copy(&from, &to.join("new-files").join(&f))?;
        }
    }
    if !any {
        fs::remove_dir_all(to)?;
    }
    Ok(any)
}
