//! A full copy of one repository that never forgets.
//!
//! A plain `git clone --mirror` follows the server blindly: a force-push or a
//! deleted branch there throws the old commits away here too. This mirror
//! puts every old state that would vanish under `refs/vault/<time>/` first.

use crate::error::fail;
use crate::{Error, Result};
use base64::Engine;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The state before a fetch. If the fetch is cut off, the next run reads it.
const BEFORE: &str = "twingit-before";

pub struct Mirror {
    pub dir: PathBuf,
    pub url: String,
    pub token: Option<String>,
}

#[derive(Debug, Default, PartialEq, Clone, serde::Serialize)]
pub struct Change {
    /// Something new arrived.
    pub changed: bool,
    /// Old states that GitHub no longer has and we kept: the branch names.
    pub rescued: Vec<String>,
}

type Refs = BTreeMap<String, String>;

impl Mirror {
    pub(crate) fn git(&self) -> Command {
        let mut c = Command::new("/usr/bin/git");
        c.env("GIT_DIR", &self.dir)
            .env("LC_ALL", "C")
            // Nothing from the person's own git setup: no hooks, helpers or rewrites.
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env(
                "GIT_ALLOW_PROTOCOL",
                if cfg!(test) { "file:https" } else { "https" },
            )
            .stdin(Stdio::null());
        let mut set = vec![
            ("core.hooksPath".to_string(), "/dev/null".to_string()),
            ("gc.auto".into(), "0".into()),
            ("maintenance.auto".into(), "false".into()),
            // Packs only: thousands of loose files would be slow to back up.
            ("fetch.unpackLimit".into(), "1".into()),
            ("http.followRedirects".into(), "false".into()),
            ("http.lowSpeedLimit".into(), "500".into()),
            ("http.lowSpeedTime".into(), "90".into()),
        ];
        if let (Some(t), Some(host)) = (&self.token, host(&self.url)) {
            // By the environment, so that it is not in the command line, and
            // only for this host.
            let basic =
                base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{t}"));
            set.push((
                format!("http.{host}.extraHeader"),
                format!("Authorization: Basic {basic}"),
            ));
        }
        c.env("GIT_CONFIG_COUNT", set.len().to_string());
        for (i, (k, v)) in set.iter().enumerate() {
            c.env(format!("GIT_CONFIG_KEY_{i}"), k)
                .env(format!("GIT_CONFIG_VALUE_{i}"), v);
        }
        c
    }

    fn run(&self, args: &[&str]) -> Result<String> {
        let o = self.git().args(args).output()?;
        if o.status.success() {
            return Ok(String::from_utf8_lossy(&o.stdout).into_owned());
        }
        Err(said(&String::from_utf8_lossy(&o.stderr)))
    }

    /// Brings the copy up to date.
    pub fn update(&self, now: &str) -> Result<Change> {
        if !self.dir.join("HEAD").exists() {
            fs::create_dir_all(&self.dir)?;
            self.run(&["init", "--bare", "--quiet"])?;
        }
        // A run was cut off after GitHub's state came in: finish it first.
        let mut rescued = self.settle(now)?;

        let far = self.run(&["ls-remote", "--symref", "--", &self.url])?;
        let (mut head, mut there) = (None, Refs::new());
        for line in far.lines() {
            let Some((a, name)) = line.split_once('\t') else {
                continue;
            };
            if let Some(to) = a.strip_prefix("ref: ") {
                if name == "HEAD" {
                    head = Some(to.to_string());
                }
            } else if ours(name) && !name.ends_with("^{}") {
                there.insert(name.into(), a.into());
            }
        }
        let here = self.refs()?;
        let changed = there != here;
        if changed {
            // Everything gone at once is more likely a fault than a wish. The
            // old states are kept either way.
            let list: String = here.iter().map(|(n, h)| format!("{h} {n}\n")).collect();
            write(&self.dir.join(BEFORE), &list)?;
            self.run(&[
                "fetch",
                "--quiet",
                "--force",
                "--prune",
                "--no-tags",
                "--no-write-fetch-head",
                "--no-auto-maintenance",
                "--",
                &self.url,
                "+refs/heads/*:refs/heads/*",
                "+refs/tags/*:refs/tags/*",
                "+refs/notes/*:refs/notes/*",
                "+refs/pull/*/head:refs/pull/*/head",
            ])?;
            rescued.extend(self.settle(now)?);
        }
        if let Some(h) = head {
            self.run(&["symbolic-ref", "HEAD", &h])?;
        }
        Ok(Change { changed, rescued })
    }

    /// Sends everything to `url`, a copy of our own making, and asks what
    /// arrived. Lost states go first, so a branch that GitHub no longer has
    /// may go there too. Gives the main branch.
    pub fn send(&self) -> Result<Option<String>> {
        let lost: Vec<_> = self
            .rescued()?
            .into_iter()
            .map(|(_, n, h)| (n, h))
            .collect();
        if !lost.is_empty() {
            self.run(&[
                "push",
                "--quiet",
                "--",
                &self.url,
                "+refs/vault/*:refs/vault/*",
            ])?;
        }
        let mine = |n: &str| n.starts_with("refs/heads/") || n.starts_with("refs/tags/");
        let far = || -> Result<Refs> {
            let text = self.run(&["ls-remote", "--", &self.url])?;
            Ok(text
                .lines()
                .filter_map(|l| l.split_once('\t'))
                .filter(|(_, n)| mine(n) && !n.ends_with("^{}"))
                .map(|(h, n)| (n.into(), h.into()))
                .collect())
        };
        let mut here = self.refs()?;
        here.retain(|n, _| mine(n));
        let there = far()?;
        // Only what lies safely under the lost ones; anything else stays.
        let gone = |n: &str, h: &str| {
            !here.contains_key(n)
                && lost
                    .iter()
                    .any(|(l, x)| x == h && Some(l.as_str()) == n.strip_prefix("refs/"))
        };
        let drop: Vec<String> = there
            .iter()
            .filter(|(n, h)| gone(n, h))
            .map(|(n, _)| format!(":{n}"))
            .collect();
        for some in drop.chunks(200) {
            let mut args = vec!["push", "--quiet", "--", self.url.as_str()];
            args.extend(some.iter().map(String::as_str));
            // The main branch cannot go before another takes its place. It
            // goes with the next change.
            let _ = self.run(&args);
        }
        if !here.is_empty() {
            self.run(&[
                "push",
                "--quiet",
                "--",
                &self.url,
                "+refs/heads/*:refs/heads/*",
                "+refs/tags/*:refs/tags/*",
            ])?;
        }
        let there = far()?;
        if here.iter().any(|(n, h)| there.get(n) != Some(h)) {
            return fail("Not every branch arrived in the copy.");
        }
        let head = self.run(&["symbolic-ref", "HEAD"])?;
        let head = head.trim();
        Ok(here
            .contains_key(head)
            .then(|| head.trim_start_matches("refs/heads/").into()))
    }

    /// Compares the state before the fetch with the one now, and keeps what
    /// would be lost.
    fn settle(&self, now: &str) -> Result<Vec<String>> {
        let file = self.dir.join(BEFORE);
        let Ok(before) = fs::read_to_string(&file) else {
            return Ok(vec![]);
        };
        let here = self.refs()?;
        let mut kept = vec![];
        for line in before.lines() {
            let Some((hash, name)) = line.split_once(' ') else {
                continue;
            };
            let gone = match here.get(name) {
                Some(h) if h == hash => false,
                Some(h) => !self.contains(h, hash)?,
                None => true,
            };
            if gone {
                let short = name.trim_start_matches("refs/");
                self.run(&["update-ref", &format!("refs/vault/{now}/{short}"), hash])?;
                kept.push(short.to_string());
            }
        }
        fs::remove_file(file)?;
        Ok(kept)
    }

    /// Whether `old` is part of the history of `new`.
    fn contains(&self, new: &str, old: &str) -> Result<bool> {
        let s = self
            .git()
            .args(["merge-base", "--is-ancestor", old, new])
            .stderr(Stdio::null())
            .status()?;
        // Not commits, such as a tag on a file: when in doubt, keep.
        Ok(s.success())
    }

    fn refs(&self) -> Result<Refs> {
        let text = self.run(&["for-each-ref", "--format=%(objectname) %(refname)"])?;
        let all = text.lines().filter_map(|l| l.split_once(' '));
        Ok(all
            .filter(|(_, n)| ours(n))
            .map(|(h, n)| (n.into(), h.into()))
            .collect())
    }

    /// All rescued states: when, name, commit.
    pub fn rescued(&self) -> Result<Vec<(String, String, String)>> {
        let text = self.run(&[
            "for-each-ref",
            "--format=%(objectname) %(refname)",
            "refs/vault/",
        ])?;
        Ok(text
            .lines()
            .filter_map(|l| {
                let (hash, name) = l.split_once(' ')?;
                let (time, short) = name.strip_prefix("refs/vault/")?.split_once('/')?;
                Some((time.into(), short.into(), hash.into()))
            })
            .collect())
    }

    /// Every name and the commit it stands for, rescued ones too.
    pub fn names(&self) -> Result<String> {
        self.run(&["for-each-ref", "--format=%(objectname) %(refname)"])
    }

    /// Git's own check: every commit has everything it needs.
    pub fn check(&self) -> Result<()> {
        self.run(&["fsck", "--full", "--no-dangling", "--no-progress"])
            .map(|_| ())
    }
}

/// What is mirrored. `refs/pull/N/merge` is made up by GitHub and changes by itself.
fn ours(name: &str) -> bool {
    ["refs/heads/", "refs/tags/", "refs/notes/"]
        .iter()
        .any(|p| name.starts_with(p))
        || (name.starts_with("refs/pull/") && name.ends_with("/head"))
}

fn host(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let h = rest.split('/').next()?;
    (!h.is_empty() && !h.contains('@')).then(|| format!("https://{h}/"))
}

fn write(path: &Path, text: &str) -> Result<()> {
    let half = path.with_extension("half");
    let mut f = fs::File::create(&half)?;
    std::io::Write::write_all(&mut f, text.as_bytes())?;
    f.sync_all()?;
    Ok(fs::rename(half, path)?)
}

/// Git's words as something a person can act on.
fn said(text: &str) -> Error {
    let has = |s: &str| text.contains(s);
    if has("xcode-select") || has("command line tools") {
        return Error("git is missing on this Mac. Install Apple's Command Line Tools.".into());
    }
    if has("Repository not found")
        || has("does not appear to be a git repository")
        || has("error: 404")
    {
        return Error("The repository is no longer there, or this account may not see it.".into());
    }
    if has("without `workflow` scope") || has("refusing to allow") {
        return Error(
            "This sign-in may not save GitHub Actions files. Sign in to the second account again."
                .into(),
        );
    }
    if has("GH001") || has("exceeds GitHub's file size limit") {
        return Error("GitHub takes no file over 100 MB. The vault has it.".into());
    }
    if has("Authentication failed")
        || has("could not read Username")
        || has("error: 401")
        || has("error: 403")
    {
        return Error("GitHub refused the sign-in. Sign in to this account again.".into());
    }
    if has("Could not resolve host") || has("Failed to connect") || has("Operation too slow") {
        return Error("No connection to GitHub.".into());
    }
    if has("No space left") {
        return Error("The disk is full.".into());
    }
    let line = text
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("git failed");
    fail::<()>(line.trim_start_matches("fatal: ").trim()).unwrap_err()
}
