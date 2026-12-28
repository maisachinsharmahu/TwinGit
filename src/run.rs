//! One round: ask every account, bring the news, save them to every place,
//! and prove on one repository that it can be brought back.

use crate::error::fail;
use crate::github::{GitHub, Repo, SUSPENDED};
use crate::mirror::Mirror;
use crate::settings::{private, Account, Secrets, Settings};
use crate::shelf::{self, Entry, Index, Shelf};
use crate::vault::{Day, Vault, GITHUB, MAC};
use crate::{desk, Error, Result};
use rustic_core::jiff::{tz::TimeZone, Timestamp};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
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
    /// Whole copies of an older version move into the vault.
    Older,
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
    /// Two rounds on one day: the more important one is shown.
    fn mark(&mut self, id: u64, day: &str, mark: Mark) {
        let days = self.days.entry(id).or_default();
        let m = days.entry(day.into()).or_insert(mark);
        *m = mark.max(*m);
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
    let now = Timestamp::now();
    let (sec, day) = (now.as_second(), today(now.as_second()));
    let stamp = now.strftime("%Y%m%dT%H%M%SZ").to_string();
    let mut state = State::read(home);
    let shelf = Shelf(known(home));
    let out = home.join("news");
    shelf::clear(&[&out])?;
    private(&out)?;

    // 0. The place that has everything up to the last round. Without it there
    // is nothing the news could be added to.
    let mut open = vec![];
    for p in &set.places {
        let look = || -> Result<(Vault, Vec<Day>)> {
            let v = p.vault(&key, secrets, home)?;
            let days = v.days()?;
            Ok((v, days))
        };
        let h = state.places.entry(p.id()).or_default();
        match look() {
            Ok(v) => open.push((p.id(), v)),
            Err(e) => h.error = Some(e.0),
        }
    }
    let base = match find(home, &shelf, &open, open.len() == set.places.len()) {
        Ok(b) => b,
        Err(e) => {
            for (id, _) in &open {
                state.places.get_mut(id).unwrap().error = Some(e.0.clone());
            }
            state.keep(home)?;
            return Ok(state);
        }
    };
    let (main, (holder, _)) = &open[base.0];
    let mut store = Store {
        home,
        out: &out,
        shelf: &shelf,
        vault: holder,
        base: base.1,
        parts: vec![],
        waiting: vec![],
    };
    if store.base.is_none() {
        say(Step::Older);
        if let Err(e) = store.older(&set.shelf(home)) {
            state.places.get_mut(main).unwrap().error = Some(e.0.clone());
            state.keep(home)?;
            return Err(e);
        }
    }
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
    let all: Vec<u64> = index
        .0
        .values()
        .filter(|e| wanted(e) && hubs.contains_key(&e.account))
        .map(|e| e.repo.id)
        .collect();
    // GitHub's list says where something was pushed or set, and one more
    // question where somebody wrote. The others need no look today. An hour
    // more than needed: two clocks never agree.
    let since = Timestamp::from_second(state.last - 3600).unwrap_or_default();
    let since = since.strftime("%Y-%m-%dT%H:%M:%SZ").to_string();
    let mut talked = BTreeMap::new();
    if state.last > 0 {
        for (login, hub) in &hubs {
            if let Ok(ids) = hub.talked(&since) {
                talked.insert(login.clone(), ids);
            }
        }
    }
    let still = |e: &Entry| {
        e.good > 0
            && e.error.is_none()
            && !e.repo.moved.is_empty()
            && e.seen == e.repo.moved
            && talked.get(&e.account).is_some_and(|t| !t.contains(&e.repo.id))
            // Wikis and releases can change without a word in the list. So each
            // is looked at every four to ten days, not all on the same one.
            && sec - e.full < (4 + (e.repo.id % 7) as i64) * DAY
            && shelf.whole(e)
    };
    let (same, todo): (Vec<u64>, Vec<u64>) = all.into_iter().partition(|id| still(&index.0[id]));
    for id in same {
        index.0.get_mut(&id).unwrap().good = sec;
        state.mark(id, &day, Mark::Same);
    }
    shelf.keep(&index)?;
    let of = todo.len();
    let heavy: Vec<u64> = todo.iter().map(|id| weight(&index.0[id])).collect();
    let mut came = std::collections::VecDeque::new();
    for (at, id) in todo.iter().copied().enumerate() {
        let title = |e: &Entry| format!("{}/{}", e.repo.owner, e.repo.name);
        if came.is_empty() {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            say(Step::Repo {
                name: title(&index.0[&id]),
                at: at + 1,
                of,
            });
            // A few at a time: most of the wait is for GitHub's answers.
            let some = &todo[at..at + together(&heavy[at..])];
            let need = heavy[at..at + some.len()].iter().sum();
            came = std::thread::scope(|s| {
                let all: Vec<_> = some
                    .iter()
                    .map(|id| {
                        let (e, shelf, out, stamp) = (&index.0[id], &shelf, &out, &stamp);
                        let hub = &hubs[&e.account];
                        s.spawn(move || {
                            // Only the first time all of it comes, and only for a moment.
                            if need > 0 {
                                room(out, need)?;
                            }
                            shelf.fetch(hub, e, stamp, out)
                        })
                    })
                    .collect();
                all.into_iter()
                    .map(|t| t.join().unwrap_or_else(|_| fail("This one went wrong.")))
                    .collect()
            });
        }
        let e = index.0.get_mut(&id).unwrap();
        let name = title(e);
        let mark = match came.pop_front().unwrap() {
            Ok(c) if out.join("known").join(&e.path).exists() => {
                e.error = None;
                store.waiting.push(News {
                    id,
                    path: e.path.clone(),
                    name,
                    rescued: c.rescued,
                });
                // The others of these few must be in the list as well.
                if came.is_empty() && size(&out) >= ENOUGH {
                    say(Step::Saving {
                        place: main.clone(),
                    });
                    if let Err(x) = store.send(&mut index, &mut state, sec, &day) {
                        state.places.get_mut(main).unwrap().error = Some(x.0);
                        state.keep(home)?;
                        return Ok(state);
                    }
                }
                continue;
            }
            Ok(_) => {
                (e.good, e.error) = (sec, None);
                (e.seen, e.full) = (e.repo.moved.clone(), sec);
                Mark::Same
            }
            Err(x) if x.0 == "Stopped." => continue,
            Err(x) => {
                if x.0 == SUSPENDED {
                    state.accounts.entry(e.account.clone()).or_default().error = Some(x.0.clone());
                }
                e.error = Some(x.0);
                Mark::Missed
            }
        };
        state.mark(id, &day, mark);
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
    say(Step::Saving {
        place: main.clone(),
    });
    let mut whole = store.send(&mut index, &mut state, sec, &day);
    if whole.is_ok() && store.base.is_none() {
        // Accounts without a single repository: an empty day.
        whole = store.save();
    }
    for (id, (v, _)) in &open {
        let save = || -> Result<()> {
            if id != main {
                say(Step::Saving { place: id.clone() });
                holder.copy(v)?;
            }
            if has_mac {
                v.save_as(&mac, MAC)?;
            }
            Ok(())
        };
        let h = state.places.entry(id.clone()).or_default();
        let done = match &whole {
            Err(e) => Err(Error(e.0.clone())),
            Ok(()) => save(),
        };
        match done {
            Ok(()) => {
                *h = Health {
                    good: sec,
                    error: None,
                };
                good = Some(());
            }
            Err(e) => h.error = Some(e.0),
        }
    }
    let _ = fs::remove_dir_all(&mac);
    let _ = fs::remove_dir_all(&out);
    let last = store.base.as_ref().map(|d| d.id.clone());

    // 5. The second copy on GitHub. The vault has everything by now.
    if let Some(t) = set.twin.as_ref().filter(|_| !stop.load(Ordering::Relaxed)) {
        let save = || {
            let token = secrets(&format!("twin:{}", t.login))?
                .ok_or(Error(crate::github::SIGN_IN.into()))?;
            let mut hub = GitHub::new(Some(token), stop);
            hub.base = t.api.clone();
            // The whole repository for a moment, out of the vault.
            let full = |e: &Entry, to: &Path| {
                room(home, e.repo.size * 1024)?;
                let d = last.as_ref().ok_or(Error("The vault is empty.".into()))?;
                holder.restore(d, &format!("{}/code.git", e.path), to)
            };
            crate::twin::round(
                home,
                &set,
                t,
                &hub,
                &shelf,
                &index,
                &full,
                &|name, at, of| {
                    say(Step::Twin {
                        account: t.login.clone(),
                        name: name.into(),
                        at,
                        of,
                    })
                },
            )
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
    if let (Some(()), Some(d), false) = (good, &last, stop.load(Ordering::Relaxed)) {
        let old = |e: &&Entry| state.proved.get(&e.repo.id).copied().unwrap_or(0);
        let next = index
            .0
            .values()
            .filter(|e| e.good > 0 && e.repo.size < PROOF)
            .filter(|e| {
                git(shelf.0.join(&e.path).join("code.git"))
                    .names()
                    .is_ok_and(|n| !n.is_empty())
            })
            .min_by_key(old);
        if let Some(e) = next.filter(|e| sec - old(e) >= DAY / 2) {
            say(Step::Proving {
                name: format!("{}/{}", e.repo.owner, e.repo.name),
            });
            match prove(holder, d, &shelf.0, e, home) {
                Ok(()) => {
                    state.proved.insert(e.repo.id, sec);
                }
                Err(x) => {
                    let text = format!("Bringing back {} failed: {}", e.repo.name, x.0);
                    state.places.entry(main.clone()).or_default().error = Some(text);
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

/// What this Mac knows, beside the settings.
pub fn known(home: &Path) -> PathBuf {
    home.join("known")
}

/// The day in the vault that `known` stands for.
#[derive(Serialize, Deserialize)]
struct At {
    tree: String,
}

type Open = (String, (Vault, Vec<Day>));

/// Which place goes on, and from which day. On a new Mac what is known comes
/// out of the vault.
fn find(home: &Path, shelf: &Shelf, open: &[Open], all: bool) -> Result<(usize, Option<Day>)> {
    if open.is_empty() {
        return fail("No place for the backup can be reached.");
    }
    let days = |i: usize| open[i].1 .1.iter().filter(|d| d.label == GITHUB).rev();
    let at: Option<At> = fs::read(shelf.0.join("at.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    if let Some(at) = at {
        for i in 0..open.len() {
            if let Some(d) = days(i).find(|d| d.tree == at.tree) {
                return Ok((i, Some(d.clone())));
            }
        }
        if !all {
            return fail("The place with the last backup cannot be reached.");
        }
    }
    // Nothing is known here, or the vault is another one.
    shelf::clear(&[&shelf.0])?;
    let back = home.join("known-back");
    for (i, (_, (vault, _))) in open.iter().enumerate() {
        let Some(d) = days(i).next() else { continue };
        shelf::clear(&[&back])?;
        // Days of older versions have no such part: all is fetched once more.
        match vault.restore(&d.id, "known", &back) {
            Ok(()) if back.join("index.json").exists() => {
                shelf::write(
                    &back.join("at.json"),
                    &serde_json::to_vec(&At {
                        tree: d.tree.clone(),
                    })?,
                )?;
                fs::rename(&back, &shelf.0)?;
                return Ok((i, Some(d.clone())));
            }
            Err(e) if !e.0.to_lowercase().contains("not found") => return Err(e),
            _ => {}
        }
    }
    shelf::clear(&[&back])?;
    private(&shelf.0)?;
    Ok((0, None))
}

/// The news of one repository, not yet in the vault.
struct News {
    id: u64,
    path: String,
    name: String,
    rescued: Vec<String>,
}

struct Store<'a> {
    home: &'a Path,
    out: &'a Path,
    shelf: &'a Shelf,
    vault: &'a Vault,
    base: Option<Day>,
    /// Days made in this round, which the next one replaces.
    parts: Vec<String>,
    waiting: Vec<News>,
}

impl Store<'_> {
    /// Into the vault first. Only then this Mac knows it, and the files go.
    fn send(&mut self, index: &mut Index, state: &mut State, sec: i64, day: &str) -> Result<()> {
        if self.waiting.is_empty() {
            return Ok(());
        }
        for n in &self.waiting {
            let e = index.0.get_mut(&n.id).unwrap();
            (e.good, e.seen, e.full) = (sec, e.repo.moved.clone(), sec);
        }
        shelf::write(
            &self.out.join("known/index.json"),
            &serde_json::to_vec_pretty(index)?,
        )?;
        self.save()?;
        for n in std::mem::take(&mut self.waiting) {
            self.shelf.settle(&n.path, self.out)?;
            state.mark(
                n.id,
                day,
                if n.rescued.is_empty() {
                    Mark::News
                } else {
                    Mark::Rescued
                },
            );
            for what in n.rescued {
                state.rescues.push(Rescue {
                    time: sec,
                    repo: n.id,
                    name: n.name.clone(),
                    what,
                });
            }
        }
        self.shelf.keep(index)?;
        self.mark()?;
        shelf::clear(&[self.out])?;
        private(self.out)
    }

    fn save(&mut self) -> Result<()> {
        let base = self.base.as_ref().map(|d| d.id.as_str());
        let d = self.vault.add(self.out, base, &self.parts)?;
        self.parts = vec![d.id.clone()];
        self.base = Some(d);
        if self.waiting.is_empty() {
            self.mark()?;
        }
        Ok(())
    }

    fn mark(&self) -> Result<()> {
        let tree = self.base.as_ref().unwrap().tree.clone();
        shelf::write(
            &self.shelf.0.join("at.json"),
            &serde_json::to_vec(&At { tree })?,
        )
    }

    /// Older versions kept whole copies on this Mac. They go into the vault
    /// as they are, and then they are deleted here.
    fn older(&mut self, old: &Path) -> Result<()> {
        let index = Shelf(old.into()).index()?;
        if index.0.is_empty() {
            return Ok(());
        }
        for e in index.0.values() {
            if e.good == 0 {
                // It never came over whole. It is fetched like a new one.
                shelf::clear(&[&old.join(&e.path)])?;
                continue;
            }
            Shelf::learn(old, e, self.out)?;
        }
        shelf::write(
            &self.out.join("known/index.json"),
            &serde_json::to_vec_pretty(&index)?,
        )?;
        let first = self.vault.save(old)?;
        let first = first.id;
        let d = self
            .vault
            .add(self.out, Some(&first), std::slice::from_ref(&first))?;
        self.parts = vec![d.id.clone()];
        self.base = Some(d);
        shelf::clear(&[&self.shelf.0])?;
        fs::rename(self.out.join("known"), &self.shelf.0)?;
        self.mark()?;
        private(self.out)?;
        let mut set = Settings::read(self.home)?;
        set.shelf = None;
        set.keep(self.home)?;
        // Only what we made; the folder itself only when it is empty then.
        shelf::clear(&[&old.join("github.com")])?;
        let _ = fs::remove_file(old.join("index.json"));
        let _ = fs::remove_file(old.join(".DS_Store"));
        let _ = fs::remove_dir(old);
        Ok(())
    }
}

/// What may come of a repository, at most.
fn weight(e: &Entry) -> u64 {
    if e.good == 0 {
        e.repo.size * 1024
    } else {
        0
    }
}

/// How many are asked for at once. Large ones go alone, so that little of the
/// disk is needed.
fn together(heavy: &[u64]) -> usize {
    let mut sum = 0;
    let few = heavy.iter().take(4).take_while(|w| {
        sum += **w;
        sum < 200 << 20
    });
    few.count().max(1)
}

/// So much is collected before it goes into the vault, to save trips.
const ENOUGH: u64 = if cfg!(test) { 1 } else { 512 << 20 };

fn size(dir: &Path) -> u64 {
    let all = fs::read_dir(dir).into_iter().flatten().flatten();
    all.map(|f| match f.metadata() {
        Ok(m) if m.is_dir() => size(&f.path()),
        Ok(m) => m.len(),
        Err(_) => 0,
    })
    .sum()
}

fn git(dir: PathBuf) -> Mirror {
    Mirror {
        dir,
        url: String::new(),
        token: None,
    }
}

/// Brings a repository back out of the vault and compares it with what is known.
fn prove(v: &Vault, day: &str, shelf: &Path, e: &Entry, home: &Path) -> Result<()> {
    let to = home.join("proof");
    let _ = fs::remove_dir_all(&to);
    let code = format!("{}/code.git", e.path);
    let here = git(shelf.join(&code));
    let done = v.restore(day, &code, &to).and_then(|_| {
        let back = git(to.clone());
        let right = back.check().and_then(|_| {
            if back.names()? != here.names()? {
                return fail("The branches are not the same.");
            }
            Ok(())
        });
        // The next round fetches all of it once more.
        right.inspect_err(|_| {
            let _ = here.again();
        })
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
