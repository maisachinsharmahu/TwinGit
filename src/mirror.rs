//! One repository, without its files: every commit and every name, so that we
//! know what is safe in the vault and can ask GitHub for the rest.
//!
//! It never forgets. A force-push or a deleted branch throws old commits away
//! on the server. Every state that would vanish goes under
//! `refs/vault/<time>/` first.

use crate::error::fail;
use crate::{Error, Result};
use base64::Engine;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;

/// Left by versions that kept whole copies: the state before a fetch.
const BEFORE: &str = "twingit-before";
/// The proof found a fault: everything is fetched again.
pub(crate) const AGAIN: &str = "again";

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

    fn begin(&self) -> Result<()> {
        if !self.dir.join("HEAD").exists() {
            fs::create_dir_all(&self.dir)?;
            self.run(&["init", "--bare", "--quiet", "--template="])?;
        }
        Ok(())
    }

    /// The main branch and all names on the server.
    fn far(&self) -> Result<(Option<String>, Refs)> {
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
        Ok((head, there))
    }

    /// Brings the news into `full`, the part that goes into the vault, and
    /// notes the new commits here.
    pub fn bring(&self, full: &Path, now: &str, stop: &AtomicBool) -> Result<Change> {
        self.begin()?;
        let (head, there) = self.far()?;
        let here = self.refs()?;
        let main = self.run(&["symbolic-ref", "HEAD"])?;
        let head = head.unwrap_or(main.trim().into());
        let again = self.dir.join(AGAIN).exists();
        if there == here && head == main.trim() && !again {
            return Ok(Change::default());
        }
        let full = Mirror {
            dir: full.into(),
            url: String::new(),
            token: None,
        };
        full.begin()?;
        let all: BTreeSet<String> = there.values().cloned().collect();
        let (wants, haves) = if again {
            (all.into_iter().collect(), vec![])
        } else {
            let names = self.names()?;
            let known: BTreeSet<String> = names
                .lines()
                .filter_map(|l| Some(l.split_once(' ')?.0.into()))
                .collect();
            (self.missing(all)?, known.into_iter().collect())
        };
        if !wants.is_empty() {
            crate::pack::bring(
                &self.url,
                self.token.as_deref(),
                &wants,
                &haves,
                &full.dir,
                stop,
            )?;
            if !full.missing(wants.iter().cloned().collect())?.is_empty() {
                return fail("GitHub did not send everything. The next backup asks again.");
            }
            self.note(&full, &wants)?;
        }
        // Names that are gone first: one may stand in the way of a new one.
        let gone: String = here
            .keys()
            .filter(|n| !there.contains_key(*n))
            .map(|n| format!("delete {n}\n"))
            .collect();
        let new: String = there
            .iter()
            .filter(|(n, h)| here.get(*n) != Some(h))
            .map(|(n, h)| format!("update {n} {h}\n"))
            .collect();
        for list in [gone, new] {
            self.feed(&["update-ref", "--stdin"], list)?;
        }
        let rescued = self.settle(&here, now)?;
        self.run(&["symbolic-ref", "HEAD", &head])?;
        let _ = fs::remove_file(self.dir.join(AGAIN));
        self.tidy()?;
        self.show(&full.dir)?;
        Ok(Change {
            changed: true,
            rescued,
        })
    }

    /// The next time everything is fetched again.
    pub fn again(&self) -> Result<()> {
        Ok(fs::write(self.dir.join(AGAIN), "")?)
    }

    /// Learns the commits of a whole copy, as older versions kept them.
    pub fn learn(&self, full: &Mirror) -> Result<()> {
        // What a cut off fetch left behind.
        for f in fs::read_dir(full.dir.join("objects/pack"))
            .into_iter()
            .flatten()
            .flatten()
        {
            if f.file_name().to_string_lossy().starts_with("tmp_") {
                let _ = fs::remove_file(f.path());
            }
        }
        if let Ok(s) = fs::read_to_string(full.dir.join(BEFORE)) {
            let before = s
                .lines()
                .filter_map(|l| l.split_once(' '))
                .map(|(h, n)| (n.into(), h.into()))
                .collect();
            full.settle(&before, "older")?;
            fs::remove_file(full.dir.join(BEFORE))?;
        }
        full.tidy()?;
        self.begin()?;
        let names = full.names()?;
        let all: Vec<String> = names
            .lines()
            .filter_map(|l| Some(l.split_once(' ')?.0.into()))
            .collect();
        if !all.is_empty() {
            self.note(full, &all)?;
        }
        full.show(&self.dir)
    }

    /// Takes the commits and tags out of `full`, and whatever has a name.
    fn note(&self, full: &Mirror, named: &[String]) -> Result<()> {
        let all = full.run(&[
            "cat-file",
            "--batch-all-objects",
            "--unordered",
            "--batch-check=%(objecttype) %(objectname)",
        ])?;
        let mut list: BTreeSet<&str> = named.iter().map(String::as_str).collect();
        list.extend(
            all.lines()
                .filter_map(|l| l.split_once(' '))
                .filter(|(t, _)| ["commit", "tag"].contains(t))
                .map(|(_, h)| h),
        );
        // Through a pipe: the two may lie on different disks, and git moves
        // its files only within one.
        let mut from = full
            .git()
            .args(["pack-objects", "--quiet", "--stdout"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut to = from.stdin.take().unwrap();
        let list = list.into_iter().fold(String::new(), |s, h| s + h + "\n");
        let w = std::thread::spawn(move || to.write_all(list.as_bytes()));
        let here = self
            .git()
            .args(["index-pack", "--stdin"])
            .stdin(from.stdout.take().unwrap())
            .output()?;
        let _ = w.join();
        for o in [from.wait_with_output()?, here] {
            if !o.status.success() {
                return Err(said(&String::from_utf8_lossy(&o.stderr)));
            }
        }
        Ok(())
    }

    /// Which of these are not here.
    fn missing(&self, all: BTreeSet<String>) -> Result<Vec<String>> {
        let list = all.iter().fold(String::new(), |s, h| s + h + "\n");
        let told = self.feed(&["cat-file", "--batch-check"], list)?;
        Ok(told
            .lines()
            .filter_map(|l| l.strip_suffix(" missing").map(Into::into))
            .collect())
    }

    /// All names in one file. The vault joins files, so a name that is gone
    /// must not live on in a file of its own.
    fn tidy(&self) -> Result<()> {
        self.run(&["pack-refs", "--all", "--prune"]).map(|_| ())
    }

    fn show(&self, to: &Path) -> Result<()> {
        for f in ["packed-refs", "HEAD"] {
            if let Ok(b) = fs::read(self.dir.join(f)) {
                fs::write(to.join(f), b)?;
            }
        }
        Ok(())
    }

    fn feed(&self, args: &[&str], list: String) -> Result<String> {
        let mut c = self
            .git()
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut to = c.stdin.take().unwrap();
        let w = std::thread::spawn(move || to.write_all(list.as_bytes()));
        let o = c.wait_with_output()?;
        let _ = w.join();
        if !o.status.success() {
            return Err(said(&String::from_utf8_lossy(&o.stderr)));
        }
        Ok(String::from_utf8_lossy(&o.stdout).into_owned())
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

    /// Compares the names before with those now, and keeps what would be lost.
    fn settle(&self, before: &Refs, now: &str) -> Result<Vec<String>> {
        let here = self.refs()?;
        let mut kept = vec![];
        for (name, hash) in before {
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

/// Git in this folder, with nothing from the person's own setup.
pub(crate) fn quiet(dir: &Path) -> Command {
    Mirror {
        dir: dir.into(),
        url: String::new(),
        token: None,
    }
    .git()
}

/// What is mirrored. `refs/pull/N/merge` is made up by GitHub and changes by itself.
fn ours(name: &str) -> bool {
    ["refs/heads/", "refs/tags/", "refs/notes/"]
        .iter()
        .any(|p| name.starts_with(p))
        || (name.starts_with("refs/pull/") && name.ends_with("/head"))
}

pub(crate) fn host(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let h = rest.split('/').next()?;
    (!h.is_empty() && !h.contains('@')).then(|| format!("https://{h}/"))
}

/// Git's words as something a person can act on.
pub(crate) fn said(text: &str) -> Error {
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
