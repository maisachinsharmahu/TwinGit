//! One round: ask every account, bring the news, save them to every place,
//! and prove on one repository that it can be brought back.

use crate::error::fail;
use crate::github::{GitHub, Repo, SUSPENDED};
use crate::mirror::Mirror;
use crate::settings::{private, Account, Secrets, Settings};
use crate::shelf::{self, Entry, Shelf};
use crate::vault::{Vault, MAC};
use crate::{desk, Error, Result};
use rustic_core::jiff::{tz::TimeZone, Timestamp};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

pub const KEY: &str = "recovery-key";
const DAY: i64 = 86_400;
/// Proving means reading back; more than this is too much for one day.
const PROOF: u64 = 300 << 10;

/// What happened with a repository on a day, for the picture of the year.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, PartialOrd, Eq, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Mark {
    Missed,
    Same,
    News,
    Rescued,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// The last finished round, seconds since 1970.
    pub last: i64,
    pub accounts: BTreeMap<String, Health>,
    pub places: BTreeMap<String, Health>,
    /// By GitHub's number: day by day.
    pub days: BTreeMap<u64, BTreeMap<String, Mark>>,
    /// By GitHub's number: when it was last brought back and found whole.
    pub proved: BTreeMap<u64, i64>,
    pub rescues: Vec<Rescue>,
    pub found: BTreeMap<String, usize>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Health {
    pub good: i64,
    pub error: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rescue {
    pub time: i64,
    pub repo: u64,
    pub name: String,
    pub what: String,
}

/// Said while it goes on.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "step", rename_all = "lowercase")]
pub enum Step {
    Asking {
        account: String,
    },
    Repo {
        name: String,
        at: usize,
        of: usize,
    },
    Twin {
        account: String,
        name: String,
        at: usize,
        of: usize,
    },
    Mac,
    Saving {
        place: String,
    },
    Proving {
        name: String,
    },
}

impl State {
    pub fn read(home: &Path) -> Self {
        // Only a record of the past; the copies do not depend on it.
        fs::read(home.join("state.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    fn keep(&self, home: &Path) -> Result<()> {
        shelf::write(&home.join("state.json"), &serde_json::to_vec(self)?)
    }
}

/// Only one round at a time, whoever starts it.
struct Turn(fs::File);
impl Turn {
    fn take(home: &Path) -> Result<Self> {
        let f = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(home.join("running"))?;
        let fd = std::os::fd::AsRawFd::as_raw_fd(&f);
        if unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return fail("A backup is already running.");
        }
        Ok(Turn(f))
    }
}
impl Drop for Turn {
    fn drop(&mut self) {
        unsafe { libc::flock(std::os::fd::AsRawFd::as_raw_fd(&self.0), libc::LOCK_UN) };
    }
}

/// Whether a round goes on, here or in the program that macOS starts.
pub fn busy(home: &Path) -> bool {
    home.join("running").exists() && Turn::take(home).is_err()
}

/// A round nobody sees: it writes down where it is, for a window that opens
/// in the meantime, and ends when that window asks for it.
pub fn alone(home: &Path, secrets: &Secrets) -> Result<State> {
    let (stop, over) = (AtomicBool::new(false), AtomicBool::new(false));
    let _ = fs::remove_file(home.join("halt"));
    std::thread::scope(|s| {
        s.spawn(|| {
            while !over.load(Ordering::Relaxed) {
                if home.join("halt").exists() {
                    stop.store(true, Ordering::Relaxed);
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        });
        let r = round(home, secrets, &stop, &|step| {
            let _ = shelf::write(
                &home.join("step"),
                serde_json::json!(step).to_string().as_bytes(),
            );
        });
        over.store(true, Ordering::Relaxed);
        let _ = fs::remove_file(home.join("step"));
        let _ = fs::remove_file(home.join("halt"));
        r
    })
}

/// Follows a round of another program until it ends.
pub fn follow(home: &Path, stop: &AtomicBool, say: &dyn Fn(serde_json::Value)) {
    let mut last = vec![];
    while busy(home) {
        if stop.load(Ordering::Relaxed) {
            let _ = fs::write(home.join("halt"), "");
        }
        if let Ok(b) = fs::read(home.join("step")) {
            if b != last {
                if let Ok(v) = serde_json::from_slice(&b) {
                    say(v);
                }
                last = b;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
}

pub fn today(now: i64) -> String {
    let t = Timestamp::from_second(now).unwrap_or_default();
    TimeZone::system()
        .to_datetime(t)
        .strftime("%Y-%m-%d")
        .to_string()
}

/// Whether the time that was set has come since the last good round.
pub fn due(home: &Path, now: i64) -> bool {
    let when = Settings::read(home).unwrap_or_default().when;
    when.due(State::read(home).last, now, &TimeZone::system())
}

fn hub<'a>(a: &Account, secrets: &Secrets, stop: &'a AtomicBool) -> Result<GitHub<'a>> {
    let t = secrets(&format!("github:{}", a.login))?.ok_or(Error(crate::github::SIGN_IN.into()))?;
    let mut hub = GitHub::new(Some(t), stop);
    hub.base = a.api.clone();
    Ok(hub)
}

/// Whether the person wants repositories of this kind.
fn counts(a: &Account, r: &Repo) -> bool {
    (a.forks || !r.fork) && (a.invited || r.owner.eq_ignore_ascii_case(&a.login))
}

/// How much space the copies that are still missing need, and how much there
/// is for them, in bytes. GitHub's sizes are not exact.
pub fn need(home: &Path, secrets: &Secrets, stop: &AtomicBool) -> Result<(u64, u64)> {
    let set = Settings::read(home)?;
    set.shelf_there()?;
    let shelf = Shelf(set.shelf(home));
    private(&shelf.0)?;
    let index = shelf.index()?;
    let mut sizes = BTreeMap::new();
    for a in set.accounts.iter().filter(|a| !a.lost) {
        for r in hub(a, secrets, stop)?.repos()? {
            let here = index.0.get(&r.id).is_some_and(|e| e.good > 0);
            if counts(a, &r)
                && !crate::twin::is_copy(home, &set, &r)
                && !here
                && !a.skip.contains(&r.id)
            {
                sizes.insert(r.id, r.size * 1024);
            }
        }
    }
    Ok((sizes.values().sum(), free(&shelf.0)?.saturating_sub(REST)))
}

/// Moves the working copies into another folder, for a Mac without much room.
pub fn move_shelf(home: &Path, to: &Path) -> Result<()> {
    let _turn = Turn::take(home)?;
    let mut set = Settings::read(home)?;
    let from = set.shelf(home);
    if from == to {
        return Ok(());
    }
    for p in &set.places {
        if matches!(p, crate::settings::Place::Folder { path } if to.starts_with(path)) {
            return fail("This is inside the backup. Choose another folder.");
        }
    }
    if to.starts_with(&from) {
        return fail("This is inside the working copies. Choose another folder.");
    }
    if fs::read_dir(to).is_ok_and(|mut d| d.next().is_some()) {
        return fail("There are already files in this folder.");
    }
    private(to)?;
    set.shelf_there()?;
    let full = from.is_dir() && fs::read_dir(&from)?.next().is_some();
    if full {
        // Copied and only then deleted: a cable may be pulled at any moment.
        let o = std::process::Command::new("/usr/bin/ditto")
            .args([&from, to])
            .output()?;
        if !o.status.success() {
            let _ = fs::remove_dir_all(to);
            return fail("The copies could not be moved. They are still where they were.");
        }
    }
    set.shelf = Some(to.into());
    set.keep(home)?;
    if full {
        let _ = fs::remove_dir_all(&from);
    }
    Ok(())
}

pub fn round(
    home: &Path,
    secrets: &Secrets,
    stop: &AtomicBool,
    say: &dyn Fn(Step),
) -> Result<State> {
    private(home)?;
    let _turn = Turn::take(home)?;
    let set = Settings::read(home)?;
    let key = secrets(KEY)?.ok_or(Error("There is no recovery key yet.".into()))?;
    if set.places.is_empty() {
        return fail("Choose a place for the backup first.");
    }
    set.shelf_there()?;
    let now = Timestamp::now();
    let (sec, day) = (now.as_second(), today(now.as_second()));
    let stamp = now.strftime("%Y%m%dT%H%M%SZ").to_string();
    let mut state = State::read(home);
    let shelf = Shelf(set.shelf(home));
    private(&shelf.0)?;
    let mut index = shelf.index()?;

    // 1. The lists. A list that did not come changes nothing.
    let mut hubs = BTreeMap::new();
    for a in set.accounts.iter().filter(|a| !a.lost) {
        say(Step::Asking {
            account: a.login.clone(),
        });
        let mut ask = || -> Result<GitHub> {
            let hub = hub(a, secrets, stop)?;
            let mut list = hub.repos()?;
            list.retain(|r| {
                if crate::twin::is_copy(home, &set, r) {
                    return false;
                }
                // Known ones stay in the list, so that nobody thinks they are gone.
                index.0.contains_key(&r.id) || counts(a, r)
            });
            shelf.arrange(&mut index, &a.login, &list, sec)?;
            Ok(hub)
        };
        let h = state.accounts.entry(a.login.clone()).or_default();
        match ask() {
            Ok(hub) => {
                *h = Health {
                    good: sec,
                    error: None,
                };
                hubs.insert(a.login.clone(), hub);
            }
            Err(e) => h.error = Some(e.0),
        }
    }

    // 2. The repositories, one after the other. A fault in one stops no other.
    let wanted = |e: &Entry| {
        e.gone.is_none()
            && set
                .accounts
                .iter()
                .any(|a| a.login == e.account && !a.skip.contains(&e.repo.id))
    };
    let todo: Vec<u64> = index
        .0
        .values()
        .filter(|e| wanted(e) && hubs.contains_key(&e.account))
        .map(|e| e.repo.id)
        .collect();
    let of = todo.len();
    for (at, id) in todo.into_iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let e = index.0.get_mut(&id).unwrap();
        let hub = &hubs[&e.account];
        let name = format!("{}/{}", e.repo.owner, e.repo.name);
        say(Step::Repo {
            name: name.clone(),
            at: at + 1,
            of,
        });
        let done = match room(&shelf.0, e.repo.size * 1024) {
            Err(x) if e.good == 0 => Err(x),
            _ => shelf.fetch(hub, e, &stamp),
        };
        let mark = match done {
            Ok(c) => {
                (e.good, e.error) = (sec, None);
                for what in &c.rescued {
                    state.rescues.push(Rescue {
                        time: sec,
                        repo: id,
                        name: name.clone(),
                        what: what.clone(),
                    });
                }
                match (c.rescued.is_empty(), c.changed) {
                    (false, _) => Mark::Rescued,
                    (_, true) => Mark::News,
                    _ => Mark::Same,
                }
            }
            Err(x) if x.0 == "Stopped." => break,
            Err(x) => {
                if x.0 == SUSPENDED {
                    state.accounts.entry(e.account.clone()).or_default().error = Some(x.0.clone());
                }
                e.error = Some(x.0);
                Mark::Missed
            }
        };
        // Two rounds on one day: the more important one is shown.
        let m = state
            .days
            .entry(id)
            .or_default()
            .entry(day.clone())
            .or_insert(mark);
        *m = mark.max(*m);
        shelf.keep(&index)?;
    }

    // 3. This Mac. The collected files are open to read, so they go at once.
    let mac = home.join("this-mac");
    let _ = fs::remove_dir_all(&mac);
    let mut has_mac = false;
    if !set.folders.is_empty() && !stop.load(Ordering::Relaxed) {
        say(Step::Mac);
        let f = desk::collect(&set.folders, &mac)?;
        has_mac = !f.secrets.is_empty() || !f.unpushed.is_empty();
        state.found = [
            ("secrets".to_string(), f.secrets.len()),
            ("unpushed".into(), f.unpushed.len()),
        ]
        .into();
    }

    // 4. Into every place. A stopped round saves too: what is here is whole.
    let mut good = None;
    for p in &set.places {
        let id = p.id();
        say(Step::Saving { place: id.clone() });
        let save = || -> Result<(Vault, String)> {
            let v = p.vault(&key, secrets, home)?;
            let d = v.save(&shelf.0)?;
            if has_mac {
                v.save_as(&mac, MAC)?;
            }
            Ok((v, d.id))
        };
        let h = state.places.entry(id).or_default();
        match save() {
            Ok(v) => {
                *h = Health {
                    good: sec,
                    error: None,
                };
                good.get_or_insert(v);
            }
            Err(e) => h.error = Some(e.0),
        }
    }
    let _ = fs::remove_dir_all(&mac);

    // 5. The second copy on GitHub. The vault has everything by now.
    if let Some(t) = set.twin.as_ref().filter(|_| !stop.load(Ordering::Relaxed)) {
        let save = || {
            let token = secrets(&format!("twin:{}", t.login))?
                .ok_or(Error(crate::github::SIGN_IN.into()))?;
            let mut hub = GitHub::new(Some(token), stop);
            hub.base = t.api.clone();
            crate::twin::round(home, &set, t, &hub, &shelf, &index, &|name, at, of| {
                say(Step::Twin {
                    account: t.login.clone(),
                    name: name.into(),
                    at,
                    of,
                })
            })
        };
        let h = state.places.entry(t.id()).or_default();
        match save() {
            Ok(()) => {
                *h = Health {
                    good: sec,
                    error: None,
                }
            }
            Err(e) if e.0 == "Stopped." => {}
            Err(e) => h.error = Some(e.0),
        }
    }

    // 6. The proof: the one that waited longest.
    if let (Some((v, d)), false) = (&good, stop.load(Ordering::Relaxed)) {
        let old = |e: &&Entry| state.proved.get(&e.repo.id).copied().unwrap_or(0);
        let next = index
            .0
            .values()
            .filter(|e| e.good > 0 && e.repo.size < PROOF)
            .min_by_key(old);
        if let Some(e) = next.filter(|e| sec - old(e) >= DAY / 2) {
            say(Step::Proving {
                name: format!("{}/{}", e.repo.owner, e.repo.name),
            });
            match prove(v, d, &shelf.0, e, home) {
                Ok(()) => {
                    state.proved.insert(e.repo.id, sec);
                }
                Err(x) => {
                    let id = set
                        .places
                        .iter()
                        .map(|p| p.id())
                        .find(|p| state.places[p].error.is_none());
                    let text = format!("Bringing back {} failed: {}", e.repo.name, x.0);
                    state
                        .places
                        .entry(id.unwrap_or_default())
                        .or_default()
                        .error = Some(text);
                }
            }
        }
    }
    // A day counts when something reached a place and somebody answered.
    // Otherwise the next hour tries again.
    let answered = !hubs.is_empty() || set.accounts.iter().all(|a| a.lost);
    if !stop.load(Ordering::Relaxed) && good.is_some() && answered {
        state.last = sec;
    }
    state.keep(home)?;
    if stop.load(Ordering::Relaxed) {
        return fail("Stopped.");
    }
    Ok(state)
}

/// Brings a repository back out of the vault and compares it with the copy.
fn prove(v: &Vault, day: &str, shelf: &Path, e: &Entry, home: &Path) -> Result<()> {
    let to = home.join("proof");
    let _ = fs::remove_dir_all(&to);
    let code = format!("{}/code.git", e.path);
    let done = v.restore(day, &code, &to).and_then(|_| {
        let git = |dir| Mirror {
            dir,
            url: String::new(),
            token: None,
        };
        let back = git(to.clone());
        back.check()?;
        if back.names()? != git(shelf.join(&code)).names()? {
            return fail("The branches are not the same.");
        }
        Ok(())
    });
    let _ = fs::remove_dir_all(&to);
    done
}

/// Stays free on the disk.
const REST: u64 = 2 << 30;

fn free(at: &Path) -> Result<u64> {
    let path = std::ffi::CString::new(at.to_string_lossy().as_bytes())
        .map_err(|_| Error("Odd path.".into()))?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(path.as_ptr(), &mut s) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(u64::from(s.f_bavail) * s.f_frsize)
}

fn room(at: &Path, need: u64) -> Result<()> {
    let free = free(at)?;
    // The tests must not depend on how full the disk of the day is.
    let rest = if cfg!(test) { 0 } else { REST };
    if free < need + rest {
        let gb = |n: u64| format!("{:.1} GB", n as f64 / 1e9);
        return fail(format!(
            "Too little space on this disk: {} free, {} needed.",
            gb(free),
            gb(need + rest)
        ));
    }
    Ok(())
}
