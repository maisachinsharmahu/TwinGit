//! Where the copies lie on this Mac, one folder for each repository:
//!
//! ```text
//! github.com/<owner>/<name>/
//!     code.git  wiki.git  about.json
//!     issues/12.json  comments/…  reviews/…  pulls/…  releases/…
//! ```
//!
//! Nothing here is ever deleted because GitHub no longer has it.

use crate::github::{GitHub, Repo};
use crate::mirror::{Change, Mirror};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub repo: Repo,
    /// Below the shelf.
    pub path: String,
    /// The account that brings it.
    pub account: String,
    /// The last run that found everything, seconds since 1970.
    #[serde(default)]
    pub good: i64,
    /// Since when GitHub no longer shows it.
    #[serde(default)]
    pub gone: Option<i64>,
    #[serde(default)]
    pub error: Option<String>,
}

/// All repositories ever seen, by GitHub's own number, which survives renaming.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Index(pub BTreeMap<u64, Entry>);

pub struct Shelf(pub PathBuf);

impl Shelf {
    fn file(&self) -> PathBuf {
        self.0.join("index.json")
    }

    pub fn index(&self) -> Result<Index> {
        match fs::read(self.file()) {
            Ok(b) => Ok(serde_json::from_slice(&b)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Index::default()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn keep(&self, i: &Index) -> Result<()> {
        write(&self.file(), &serde_json::to_vec_pretty(i)?)
    }

    /// Brings the list of an account in. A renamed repository moves its folder;
    /// a new one under an old name never mixes with the old one.
    pub fn arrange(&self, i: &mut Index, account: &str, list: &[Repo], now: i64) -> Result<()> {
        for r in list {
            let want = format!("github.com/{}/{}", r.owner, r.name);
            if i.0.get(&r.id).is_none_or(|e| e.path != want) {
                let same = |e: &Entry| e.path.eq_ignore_ascii_case(&want) && e.repo.id != r.id;
                if let Some(old) = i.0.values_mut().find(|e| same(e)) {
                    let aside = format!(
                        "github.com/{}/{}~{}",
                        old.repo.owner, old.repo.name, old.repo.id
                    );
                    self.shift(&old.path, &aside)?;
                    old.path = aside;
                }
                if let Some(e) = i.0.get(&r.id) {
                    self.shift(&e.path, &want)?;
                }
            }
            let e = i.0.entry(r.id).or_insert_with(|| Entry {
                repo: r.clone(),
                path: want.clone(),
                account: account.into(),
                good: 0,
                gone: None,
                error: None,
            });
            e.repo = r.clone();
            e.path = want;
            // Two accounts may see the same one. The first keeps it while it can.
            if e.gone.take().is_some() {
                e.account = account.into();
            }
        }
        for e in
            i.0.values_mut()
                .filter(|e| e.account == account && e.gone.is_none())
        {
            if !list.iter().any(|r| r.id == e.repo.id) {
                e.gone = Some(now);
            }
        }
        self.keep(i)
    }

    fn shift(&self, from: &str, to: &str) -> Result<()> {
        let (from, to) = (self.0.join(from), self.0.join(to));
        if from.exists() {
            fs::create_dir_all(to.parent().unwrap())?;
            fs::rename(from, to)?;
        }
        Ok(())
    }

    /// Everything of one repository.
    pub fn fetch(&self, hub: &GitHub, e: &Entry, now: &str) -> Result<Change> {
        let dir = self.0.join(&e.path);
        fs::create_dir_all(&dir)?;
        let git = |name: &str, url: String| Mirror {
            dir: dir.join(name),
            url,
            token: hub.token.clone(),
        };
        let mut change = git("code.git", e.repo.url.clone()).update(now)?;
        if e.repo.wiki {
            let wiki = git(
                "wiki.git",
                format!("{}.wiki.git", e.repo.url.trim_end_matches(".git")),
            );
            match wiki.update(now) {
                Ok(c) => {
                    change.changed |= c.changed;
                    change
                        .rescued
                        .extend(c.rescued.into_iter().map(|r| format!("wiki {r}")));
                }
                // The wiki is switched on but nobody wrote a page. GitHub says
                // "not found" or "refused"; the code just came with this sign-in.
                Err(e) if e.0.contains("no longer there") || e.0.contains("refused") => {}
                Err(e) => return Err(e),
            }
        }
        change.changed |= talk(hub, &e.repo, &dir)?;
        Ok(change)
    }
}

/// How far the last run got, so that only news is asked for.
#[derive(Default, Serialize, Deserialize)]
struct Marks {
    /// By list: the latest `updated_at` seen, or GitHub's mark for unchanged.
    #[serde(default)]
    seen: BTreeMap<String, String>,
}

/// Issues, pull requests, comments, releases and the settings.
fn talk(hub: &GitHub, r: &Repo, dir: &Path) -> Result<bool> {
    let file = dir.join("marks.json");
    let mut marks: Marks = fs::read(&file)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let at = format!("repos/{}/{}", r.owner, r.name);
    let mut news = false;

    // Lists that GitHub can cut to "since": one file for each entry.
    for (name, path, id) in [
        (
            "issues",
            "issues?state=all&sort=updated&direction=asc",
            "number",
        ),
        (
            "comments",
            "issues/comments?sort=updated&direction=asc",
            "id",
        ),
        ("reviews", "pulls/comments?sort=updated&direction=asc", "id"),
    ] {
        let from = marks.seen.get(name).cloned();
        let path = format!(
            "{at}/{path}{}",
            from.as_ref()
                .map(|s| format!("&since={s}"))
                .unwrap_or_default()
        );
        let mut last = from.clone();
        let done = hub.all(&path, |v| {
            last = v["updated_at"].as_str().map(Into::into).max(last.take());
            news |= entry(&dir.join(name), &v, id)?;
            Ok(true)
        });
        allowed(done)?;
        if let Some(l) = last {
            marks.seen.insert(name.into(), l);
        }
        write(&file, &serde_json::to_vec(&marks)?)?;
    }

    // Pull requests come newest first; stop at the first one already known.
    let from = marks.seen.get("pulls").cloned();
    let mut last = from.clone();
    allowed(hub.all(
        &format!("{at}/pulls?state=all&sort=updated&direction=desc"),
        |v| {
            let when = v["updated_at"].as_str().map(str::to_string);
            if when < from {
                return Ok(false);
            }
            last = when.max(last.take());
            news |= entry(&dir.join("pulls"), &v, "number")?;
            Ok(true)
        },
    ))?;
    if let Some(l) = last {
        marks.seen.insert("pulls".into(), l);
    }

    // Short lists, kept whole.
    for (name, path) in [
        ("labels", format!("{at}/labels")),
        ("milestones", format!("{at}/milestones?state=all")),
        ("secret-names", format!("{at}/actions/secrets")),
        ("about", at.clone()),
    ] {
        let page = match hub.page(&path, marks.seen.get(name).map(String::as_str)) {
            Err(e) if missing(&e) => continue,
            p => p?,
        };
        if let Some(v) = page.json {
            news |= put(&dir.join(format!("{name}.json")), &v)?;
        }
        if let Some(m) = page.mark {
            marks.seen.insert(name.into(), m);
        }
    }

    let mut files = vec![];
    allowed(hub.all(&format!("{at}/releases"), |v| {
        news |= entry(&dir.join("releases"), &v, "id")?;
        for a in v["assets"].as_array().into_iter().flatten() {
            files.push(a.clone());
        }
        Ok(true)
    }))?;
    for a in files {
        let (Some(id), Some(size)) = (a["id"].as_u64(), a["size"].as_u64()) else {
            continue;
        };
        let name = a["name"]
            .as_str()
            .unwrap_or("")
            .replace(['/', '\\', ':'], "_");
        // The number first: a file put up again under its name is another file.
        let to = dir.join("releases/files").join(format!("{id}-{name}"));
        if a["state"] == "uploaded" && !to.exists() {
            fs::create_dir_all(to.parent().unwrap())?;
            hub.file(&format!("{at}/releases/assets/{id}"), size, &to)?;
            news = true;
        }
    }
    write(&file, &serde_json::to_vec(&marks)?)?;
    Ok(news)
}

/// Switched off for this repository, or not in the rights of this token.
fn missing(e: &Error) -> bool {
    e.0 == "Not found on GitHub." || e.0.starts_with("GitHub does not allow this")
}

fn allowed(r: Result<()>) -> Result<()> {
    match r {
        Err(e) if missing(&e) => Ok(()),
        r => r,
    }
}

fn entry(dir: &Path, v: &Value, id: &str) -> Result<bool> {
    let Some(n) = v[id].as_u64() else {
        return Err(Error("GitHub sent an entry without a number.".into()));
    };
    fs::create_dir_all(dir)?;
    put(&dir.join(format!("{n}.json")), v)
}

/// Writes only what is new, so that an unchanged file stays unchanged.
fn put(to: &Path, v: &Value) -> Result<bool> {
    let text = serde_json::to_vec_pretty(v)?;
    if fs::read(to).is_ok_and(|old| old == text) {
        return Ok(false);
    }
    place(to, &text, false)?;
    Ok(true)
}

/// Writes a file that is either the old one or the whole new one, also when
/// the power goes.
pub fn write(to: &Path, bytes: &[u8]) -> Result<()> {
    place(to, bytes, true)
}

/// Making the disk empty its own memory takes long. For thousands of entries
/// it is done once, with the marks that say they are there.
fn place(to: &Path, bytes: &[u8], sure: bool) -> Result<()> {
    if let Some(d) = to.parent() {
        fs::create_dir_all(d)?;
    }
    let half = to.with_extension("half");
    let mut f = fs::File::create(&half)?;
    std::io::Write::write_all(&mut f, bytes)?;
    if sure {
        f.sync_all()?;
    } else if unsafe { libc::fsync(std::os::fd::AsRawFd::as_raw_fd(&f)) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(fs::rename(half, to)?)
}

/// What a person sees of an entry.
pub fn show(e: &Entry) -> Value {
    json!({
        "id": e.repo.id, "owner": e.repo.owner, "name": e.repo.name, "private": e.repo.private,
        "fork": e.repo.fork, "about": e.repo.about, "lang": e.repo.lang,
        "archived": e.repo.archived, "size": e.repo.size, "account": e.account,
        "good": e.good, "gone": e.gone, "error": e.error,
    })
}
