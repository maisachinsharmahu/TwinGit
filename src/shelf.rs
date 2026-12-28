//! What this Mac knows about each repository, and the news on their way into
//! the vault. The vault has it all in one folder for each repository:
//!
//! ```text
//! github.com/<owner>/<name>/
//!     code.git  wiki.git  about.json
//!     issues/12.json  comments/…  reviews/…  pulls/…  releases/…
//! known/   commits without files, to go on from on another Mac
//! ```
//!
//! Only `known` stays here. Nothing is ever deleted because GitHub no longer
//! has it.

use crate::github::{GitHub, Repo};
use crate::mirror::{Change, Mirror};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub repo: Repo,
    /// The folder in the vault. It stays when the repository is renamed: the
    /// vault grows by the news, so everything has to go where the rest is.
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
    /// What `repo.moved` said when it was last looked at in full, and when.
    #[serde(default)]
    pub seen: String,
    #[serde(default)]
    pub full: i64,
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

    /// Brings the list of an account in. A new repository under an old name
    /// never mixes with the old one.
    pub fn arrange(&self, i: &mut Index, account: &str, list: &[Repo], now: i64) -> Result<()> {
        for r in list {
            if !i.0.contains_key(&r.id) {
                let mut path = format!("github.com/{}/{}", r.owner, r.name);
                if i.0.values().any(|e| e.path.eq_ignore_ascii_case(&path)) {
                    path = format!("{path}~{}", r.id);
                }
                i.0.insert(
                    r.id,
                    Entry {
                        repo: r.clone(),
                        path,
                        account: account.into(),
                        good: 0,
                        gone: None,
                        error: None,
                        seen: String::new(),
                        full: 0,
                    },
                );
            }
            let e = i.0.get_mut(&r.id).unwrap();
            e.repo = r.clone();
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

    /// Whether this Mac knows it, and the last proof had nothing to say.
    pub fn whole(&self, e: &Entry) -> bool {
        let dir = self.0.join(&e.path);
        dir.join(MARKS).exists() && !dir.join("code.git").join(crate::mirror::AGAIN).exists()
    }

    /// The news of one repository, below `out`: what goes into the vault, and
    /// under `known` what this Mac will know once it is there.
    pub fn fetch(&self, hub: &GitHub, e: &Entry, now: &str, out: &Path) -> Result<Change> {
        let (dir, next) = (out.join(&e.path), out.join("known").join(&e.path));
        let known = self.0.join(&e.path);
        if known.is_dir() {
            double(&known, &next)?;
        }
        fs::create_dir_all(&next)?;
        let done = self.news(hub, e, now, &dir, &next);
        match &done {
            Ok(c) if c.changed || !known.is_dir() => {}
            // Nothing for the vault, but GitHub's marks may have moved on.
            Ok(_) => {
                fs::copy(next.join(MARKS), known.join(MARKS))?;
                clear(&[&dir, &next])?;
            }
            // Half of a repository is worth nothing. The rest stays as it was.
            Err(_) => clear(&[&dir, &next])?,
        }
        done
    }

    fn news(&self, hub: &GitHub, e: &Entry, now: &str, dir: &Path, next: &Path) -> Result<Change> {
        let git = |name: &str, url: String| {
            let m = Mirror {
                dir: next.join(name),
                url,
                token: hub.token.clone(),
            };
            m.bring(&dir.join(name), now, hub.stop)
        };
        let mut change = git("code.git", e.repo.url.clone())?;
        if e.repo.wiki {
            let url = format!("{}.wiki.git", e.repo.url.trim_end_matches(".git"));
            match git("wiki.git", url) {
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
        change.changed |= talk(hub, &e.repo, dir, &next.join(MARKS))?;
        Ok(change)
    }

    /// Learns from the whole copies that older versions kept.
    pub fn learn(old: &Path, e: &Entry, out: &Path) -> Result<()> {
        let (dir, next) = (old.join(&e.path), out.join("known").join(&e.path));
        let git = |dir: PathBuf| Mirror {
            dir,
            url: String::new(),
            token: None,
        };
        for name in ["code.git", "wiki.git"] {
            if dir.join(name).join("HEAD").exists() {
                git(next.join(name)).learn(&git(dir.join(name)))?;
            }
        }
        let mut m = Marks::read(&dir.join(MARKS));
        for f in fs::read_dir(dir.join("releases/files"))
            .into_iter()
            .flatten()
            .flatten()
        {
            m.files.insert(f.file_name().to_string_lossy().into());
        }
        fs::create_dir_all(&next)?;
        write(&next.join(MARKS), &serde_json::to_vec(&m)?)
    }

    /// The news are in the vault: from now on this Mac knows them.
    pub fn settle(&self, path: &str, out: &Path) -> Result<()> {
        let (next, known) = (out.join("known").join(path), self.0.join(path));
        clear(&[&known])?;
        fs::create_dir_all(known.parent().unwrap())?;
        Ok(fs::rename(next, known)?)
    }
}

fn double(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for f in fs::read_dir(from)? {
        let f = f?;
        let to = to.join(f.file_name());
        if f.file_type()?.is_dir() {
            double(&f.path(), &to)?;
        } else {
            fs::copy(f.path(), to)?;
        }
    }
    Ok(())
}

/// Removes folders of our own making.
pub fn clear(all: &[&Path]) -> Result<()> {
    for d in all {
        if d.exists() {
            fs::remove_dir_all(d)?;
        }
    }
    Ok(())
}

const MARKS: &str = "marks.json";

/// How far the last run got, so that only news is asked for.
#[derive(Default, Serialize, Deserialize)]
struct Marks {
    /// By list: the latest `updated_at` seen, or GitHub's mark for unchanged.
    #[serde(default)]
    seen: BTreeMap<String, String>,
    /// By entry: what it said, in short, to know a change without the old one.
    #[serde(default)]
    said: BTreeMap<String, String>,
    /// Files of releases that are in the vault.
    #[serde(default)]
    files: BTreeSet<String>,
}
impl Marks {
    fn read(file: &Path) -> Self {
        fs::read(file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    /// Writes only what is new.
    fn put(&mut self, dir: &Path, name: &str, v: &Value) -> Result<bool> {
        let text = serde_json::to_vec_pretty(v)?;
        let short: String = Sha256::digest(&text)[..12]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if self.said.get(name) == Some(&short) {
            return Ok(false);
        }
        place(&dir.join(format!("{name}.json")), &text, false)?;
        self.said.insert(name.into(), short);
        Ok(true)
    }
    fn entry(&mut self, dir: &Path, list: &str, v: &Value, id: &str) -> Result<bool> {
        let Some(n) = v[id].as_u64() else {
            return Err(Error("GitHub sent an entry without a number.".into()));
        };
        self.put(dir, &format!("{list}/{n}"), v)
    }
}

/// Issues, pull requests, comments, releases and the settings.
fn talk(hub: &GitHub, r: &Repo, dir: &Path, file: &Path) -> Result<bool> {
    let mut marks = Marks::read(file);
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
            news |= marks.entry(dir, name, &v, id)?;
            Ok(true)
        });
        allowed(done)?;
        if let Some(l) = last {
            marks.seen.insert(name.into(), l);
        }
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
            news |= marks.entry(dir, "pulls", &v, "number")?;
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
            news |= marks.put(dir, name, &v)?;
        }
        if let Some(m) = page.mark {
            marks.seen.insert(name.into(), m);
        }
    }

    let mut files = vec![];
    allowed(hub.all(&format!("{at}/releases"), |v| {
        news |= marks.entry(dir, "releases", &v, "id")?;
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
        let name = format!("{id}-{name}");
        if a["state"] == "uploaded" && !marks.files.contains(&name) {
            let to = dir.join("releases/files").join(&name);
            fs::create_dir_all(to.parent().unwrap())?;
            hub.file(&format!("{at}/releases/assets/{id}"), size, &to)?;
            marks.files.insert(name);
            news = true;
        }
    }
    write(file, &serde_json::to_vec(&marks)?)?;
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
