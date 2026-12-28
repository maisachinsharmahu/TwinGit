//! The second copy on GitHub: every repository of the person's own, private,
//! in another account of theirs. The accounts that are backed up are still
//! only read; this is the one place where TwinGit writes to GitHub.
//!
//! It writes only into repositories that it made itself, and it switches
//! Actions off in each of them before any code arrives. Otherwise a copy
//! would deploy, mail and bill a second time.

use crate::error::fail;
use crate::github::{GitHub, Repo};
use crate::mirror::Mirror;
use crate::settings::{private, Settings, Twin};
use crate::shelf::{Entry, Index, Shelf};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::Ordering;

/// Begins the description of every copy, so that a new Mac knows them again.
const MADE: &str = "TwinGit copy of ";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Copy {
    /// GitHub's number and the name of the copy.
    id: u64,
    name: String,
    /// Actions are off.
    quiet: bool,
    /// The state that arrived last.
    sent: String,
}

/// The copies in one account, by the number of the original.
type Copies = BTreeMap<u64, Copy>;

fn file(home: &Path, t: &Twin) -> std::path::PathBuf {
    home.join("twins").join(format!("{}.json", t.login))
}

fn read(home: &Path, t: &Twin) -> Copies {
    // Only a memory: what is missing in it is found again by the description.
    std::fs::read(file(home, t))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn keep(home: &Path, t: &Twin, c: &Copies) -> Result<()> {
    private(&home.join("twins"))?;
    crate::shelf::write(&file(home, t), &serde_json::to_vec_pretty(c)?)
}

fn original(about: &str) -> Option<u64> {
    let id = about.strip_prefix(MADE)?.rsplit_once("(#")?.1;
    id.strip_suffix(')')?.parse().ok()
}

/// Whether this repository is one of our copies. They are never backed up
/// themselves, or every round would make copies of copies.
pub fn is_copy(home: &Path, set: &Settings, r: &Repo) -> bool {
    original(&r.about).is_some()
        || set.twin.as_ref().is_some_and(|t| {
            r.owner.eq_ignore_ascii_case(&t.login) && read(home, t).values().any(|c| c.id == r.id)
        })
}

/// What goes there: the person's own repositories. What others shared with
/// them is not theirs to put into another account; that stays in the vault.
fn wanted<'a>(set: &'a Settings, t: &'a Twin, i: &'a Index) -> impl Iterator<Item = &'a Entry> {
    i.0.values().filter(move |e| {
        e.good > 0
            && !e.repo.owner.eq_ignore_ascii_case(&t.login)
            && set.accounts.iter().any(|a| {
                a.login.eq_ignore_ascii_case(&e.repo.owner) && !a.skip.contains(&e.repo.id)
            })
    })
}

/// Puts a whole repository into a folder.
pub type Full<'a> = dyn Fn(&Entry, &Path) -> Result<()> + 'a;

/// Brings all copies up to date. A fault in one stops no other.
#[allow(clippy::too_many_arguments)]
pub fn round(
    home: &Path,
    set: &Settings,
    t: &Twin,
    hub: &GitHub,
    shelf: &Shelf,
    index: &Index,
    full: &Full,
    say: &dyn Fn(&str, usize, usize),
) -> Result<()> {
    let mut copies = read(home, t);
    let there: Vec<Repo> = hub
        .repos()?
        .into_iter()
        .filter(|r| r.owner.eq_ignore_ascii_case(&t.login))
        .collect();
    // Deleted there by hand: made again.
    copies.retain(|_, c| there.iter().any(|r| r.id == c.id));
    for r in &there {
        if let Some(from) = original(&r.about) {
            copies.entry(from).or_insert_with(|| Copy {
                id: r.id,
                ..Default::default()
            });
        }
        if let Some(c) = copies.values_mut().find(|c| c.id == r.id) {
            c.name = r.name.clone();
        }
    }
    keep(home, t, &copies)?;

    let mut taken: Vec<String> = there.iter().map(|r| r.name.to_lowercase()).collect();
    let todo: Vec<&Entry> = wanted(set, t, index).collect();
    let (of, mut faults) = (todo.len(), vec![]);
    for (at, e) in todo.into_iter().enumerate() {
        if hub.stop.load(Ordering::Relaxed) {
            return fail("Stopped.");
        }
        say(&e.repo.name, at + 1, of);
        let done = one(
            home,
            t,
            hub,
            shelf,
            e,
            full,
            &there,
            &mut copies,
            &mut taken,
        );
        keep(home, t, &copies)?;
        if let Err(x) = done {
            // These say no to every repository that follows as well.
            let all = [crate::github::SIGN_IN, crate::github::SUSPENDED, "Stopped."];
            if all.contains(&x.0.as_str()) || x.0.starts_with("No connection") {
                return Err(x);
            }
            faults.push((e.repo.name.clone(), x.0));
        }
    }
    match faults.as_slice() {
        [] => Ok(()),
        [(name, why)] => fail(format!("{name}: {why}")),
        [(name, why), rest @ ..] => {
            fail(format!("{name}: {why} And {} more like this.", rest.len()))
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn one(
    home: &Path,
    t: &Twin,
    hub: &GitHub,
    shelf: &Shelf,
    e: &Entry,
    full: &Full,
    there: &[Repo],
    copies: &mut Copies,
    taken: &mut Vec<String>,
) -> Result<()> {
    let git = Mirror {
        dir: shelf.0.join(&e.path).join("code.git"),
        url: String::new(),
        token: hub.token.clone(),
    };
    let names = git.names()?;
    if names.is_empty() {
        return Ok(());
    }
    let state: String = Sha256::digest(names.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let old = copies.get(&e.repo.id).cloned();
    if let Some(r) = old
        .as_ref()
        .and_then(|c| there.iter().find(|r| r.id == c.id))
    {
        // Somebody opened the copy to everyone: nothing private may follow.
        if !r.private && e.repo.private {
            return fail("The copy was made public, so nothing more is sent to it.");
        }
    }
    let mut c = match old {
        Some(c) if c.quiet && c.sent == state => return Ok(()),
        Some(c) => c,
        None => {
            let name = free(&e.repo, taken);
            let made = hub.tell(
                "POST",
                "user/repos",
                &json!({
                    "name": name, "private": true, "has_issues": false, "has_wiki": false, "has_projects": false,
                    "description": format!("{MADE}{}/{} (#{})", e.repo.owner, e.repo.name, e.repo.id),
                }),
            )?;
            if made["private"] != true {
                return fail("GitHub did not make the copy private, so nothing was sent.");
            }
            taken.push(name.to_lowercase());
            let c = Copy {
                id: made["id"]
                    .as_u64()
                    .ok_or(Error("GitHub made no copy.".into()))?,
                name,
                ..Default::default()
            };
            copies.insert(e.repo.id, c.clone());
            keep(home, t, copies)?;
            c
        }
    };
    let at = format!("repos/{}/{}", t.login, c.name);
    if !c.quiet {
        hub.tell(
            "PUT",
            &format!("{at}/actions/permissions"),
            &json!({ "enabled": false }),
        )?;
        c.quiet = true;
        copies.insert(e.repo.id, c.clone());
    }
    let git = Mirror {
        dir: home.join("twin-news"),
        url: format!("{}/{}/{}.git", t.site, t.login, c.name),
        ..git
    };
    crate::shelf::clear(&[&git.dir])?;
    let head = full(e, &git.dir).and_then(|_| git.send());
    crate::shelf::clear(&[&git.dir])?;
    let head = head?;
    if let Some(h) = head {
        // The page of the copy opens on the same branch.
        if hub.one(&at)?["default_branch"] != h.as_str() {
            hub.tell("PATCH", &at, &json!({ "default_branch": h }))?;
        }
    }
    c.sent = state;
    copies.insert(e.repo.id, c);
    Ok(())
}

/// The same name when it is free. A repository of the person's own that has
/// it already is never touched.
fn free(r: &Repo, taken: &[String]) -> String {
    let long = format!("{}-{}", r.owner, r.name);
    let short = if long.len() > 90 { &r.name } else { &long };
    [r.name.clone(), long.clone()]
        .into_iter()
        .filter(|n| n.len() <= 100)
        .find(|n| !taken.contains(&n.to_lowercase()))
        .unwrap_or(format!("{}-{}", &short[..short.len().min(80)], r.id))
}
