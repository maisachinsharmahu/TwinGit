//! What the known commits can tell: every commit of every year, for the map, and the
//! commits and branches of one repository. All of it comes from this Mac, so it
//! also works without a connection and after an account is gone.

use crate::mirror::Mirror;
use crate::settings::Settings;
use crate::shelf::{write, Entry, Shelf};
use crate::{Error, Result};
use rustic_core::jiff::{tz::TimeZone, Timestamp};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;

/// Commits on one day: the person's own, and everybody's.
type Days = BTreeMap<String, (u32, u32)>;

#[derive(Default, Serialize, Deserialize)]
struct Known {
    /// Where the branches stood, and who "I" was, when it was counted.
    mark: String,
    days: Days,
}

fn mirror(shelf: &Shelf, e: &Entry) -> Mirror {
    Mirror {
        dir: shelf.0.join(&e.path).join("code.git"),
        url: String::new(),
        token: None,
    }
}

fn ask(m: &Mirror, args: &[&str]) -> Result<String> {
    let o = m.git().args(args).output()?;
    if !o.status.success() {
        return Err(Error("This copy could not be read.".into()));
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

/// How the person signs commits: GitHub's own addresses, their names, and what
/// git on this Mac uses.
pub fn mine(set: &Settings) -> Vec<String> {
    let mut all: Vec<String> = vec![];
    for a in &set.accounts {
        all.extend([a.login.clone(), a.name.clone()]);
    }
    for k in ["user.email", "user.name"] {
        let o = std::process::Command::new("/usr/bin/git")
            .args(["config", "--global", k])
            .output();
        if let Ok(o) = o {
            all.push(String::from_utf8_lossy(&o.stdout).trim().to_string());
        }
    }
    all.retain(|s| !s.is_empty());
    all.iter_mut().for_each(|s| *s = s.to_lowercase());
    all.sort();
    all.dedup();
    all
}

fn is_mine(who: &[String], name: &str, mail: &str) -> bool {
    let (name, mail) = (name.to_lowercase(), mail.to_lowercase());
    // 12345+login@users.noreply.github.com
    let login = mail
        .strip_suffix("@users.noreply.github.com")
        .map(|m| m.rsplit('+').next().unwrap_or(m));
    who.iter()
        .any(|w| *w == name || *w == mail || Some(w.as_str()) == login)
}

fn count(m: &Mirror, who: &[String], zone: &TimeZone) -> Result<Days> {
    let mut days = Days::new();
    let text = ask(
        m,
        &["log", "--branches", "--tags", "--format=%at%x1f%an%x1f%ae"],
    )?;
    for l in text.lines() {
        let mut p = l.split('\u{1f}');
        let (Some(t), Some(name), Some(mail)) = (p.next(), p.next(), p.next()) else {
            continue;
        };
        let Some(t) = t.parse().ok().and_then(|t| Timestamp::from_second(t).ok()) else {
            continue;
        };
        let day = zone.to_datetime(t).strftime("%Y-%m-%d").to_string();
        let d = days.entry(day).or_default();
        d.0 += u32::from(is_mine(who, name, mail));
        d.1 += 1;
    }
    Ok(days)
}

/// The commits of all repositories, `{id: {day: [mine, all]}}`. Only what moved
/// since the last time is counted again.
pub fn map(home: &Path, set: &Settings) -> Result<Value> {
    let shelf = Shelf(crate::run::known(home));
    let file = home.join("commits.json");
    let mut known: BTreeMap<u64, Known> = std::fs::read(&file)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let (who, zone) = (mine(set), TimeZone::system());
    let index = shelf.index()?;
    for (id, e) in &index.0 {
        let m = mirror(&shelf, e);
        // An empty repository, or one that never came over.
        let Ok(at) = ask(&m, &["for-each-ref", "refs/heads", "refs/tags"]) else {
            continue;
        };
        let mark = format!("{:x}", Sha256::digest(format!("{who:?}\n{at}")));
        if known.get(id).is_some_and(|k| k.mark == mark) {
            continue;
        }
        if let Ok(days) = count(&m, &who, &zone) {
            known.insert(*id, Known { mark, days });
        }
    }
    known.retain(|id, _| index.0.contains_key(id));
    write(&file, &serde_json::to_vec(&known)?)?;
    let all: BTreeMap<_, _> = known.into_iter().map(|(id, k)| (id, k.days)).collect();
    Ok(json!(all))
}

/// The newest commits of one repository, and its branches.
pub fn commits(home: &Path, id: u64) -> Result<Value> {
    let shelf = Shelf(crate::run::known(home));
    let index = shelf.index()?;
    let e = index
        .0
        .get(&id)
        .ok_or(Error("There is no such repository.".into()))?;
    let m = mirror(&shelf, e);
    let log = ask(
        &m,
        &[
            "log",
            "--branches",
            "--date-order",
            "-n",
            "120",
            "--decorate=short",
            "--format=%h%x1f%p%x1f%at%x1f%an%x1f%D%x1f%s",
        ],
    )?;
    let commits: Vec<Value> = log
        .lines()
        .map(|l| l.splitn(6, '\u{1f}').collect::<Vec<_>>())
        .filter(|p| p.len() == 6)
        .map(|p| {
            json!({ "id": p[0], "from": p[1].split(' ').filter(|s| !s.is_empty()).collect::<Vec<_>>(),
                "time": p[2].parse::<i64>().unwrap_or(0), "who": p[3],
                "at": p[4].split(", ").filter(|s| !s.is_empty() && !s.contains("vault/"))
                    .map(|s| s.trim_start_matches("HEAD -> ")).collect::<Vec<_>>(),
                "text": p[5] })
        })
        .collect();
    let branches = ask(
        &m,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--count=50",
            "--format=%(refname:short)",
            "refs/heads",
        ],
    )?;
    Ok(json!({ "commits": commits, "branches": branches.lines().collect::<Vec<_>>() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_whose_commit_it_is() {
        let who = ["asha-dev", "asha", "asha@example.com"].map(String::from);
        assert!(is_mine(&who, "Asha", "x@y.z"));
        assert!(is_mine(&who, "?", "Asha@example.com"));
        assert!(is_mine(&who, "?", "123+asha-dev@users.noreply.github.com"));
        assert!(!is_mine(&who, "Bo", "123+bo@users.noreply.github.com"));
    }
}
