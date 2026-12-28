//! Whole days, as they happen to people.

use crate::run::{due, round, Mark, State, Step, KEY};
use crate::settings::{Account, Place, Settings};
use crate::shelf::Shelf;
use crate::stand_in::{serve, Say, StandIn};
use crate::tests::{git, Temp};
use crate::vault::{Vault, MAC};
use crate::{desk, Result};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

static NO: AtomicBool = AtomicBool::new(false);

struct Life {
    t: Temp,
    repos: Arc<Mutex<Vec<Value>>>,
    banned: Arc<Mutex<bool>>,
    hub: StandIn,
    key: String,
}

impl Life {
    fn new(name: &str) -> Self {
        let t = Temp::new(name);
        let (repos, banned) = (Arc::new(Mutex::new(vec![])), Arc::new(Mutex::new(false)));
        let (r, b) = (repos.clone(), banned.clone());
        let hub = serve(move |a, _| match a.path.split('?').next().unwrap() {
            _ if *b.lock().unwrap() => Say::code(403, "Sorry. Your account was suspended."),
            "/user/repos" => Say::json(json!(*r.lock().unwrap())),
            p if p.matches('/').count() == 3 => Say::json(json!({ "description": "x" })),
            p if p.ends_with("/secrets") => Say::json(json!({ "secrets": [] })),
            _ => Say::json(json!([])),
        });
        let key = crate::key::new().unwrap();
        let s = Settings {
            accounts: vec![Account {
                login: "asha".into(),
                api: hub.base.clone(),
                ..Default::default()
            }],
            places: vec![Place::Folder {
                path: t.0.join("vault"),
            }],
            ..Default::default()
        };
        s.keep(&t.0.join("home")).unwrap();
        Vault::folder(t.0.join("vault"), &key).create().unwrap();
        Life {
            t,
            repos,
            banned,
            hub,
            key,
        }
    }
    fn home(&self) -> PathBuf {
        self.t.0.join("home")
    }
    fn set(&self, f: impl Fn(&mut Settings)) {
        let mut s = Settings::read(&self.home()).unwrap();
        f(&mut s);
        s.keep(&self.home()).unwrap();
    }
    fn make(&self, id: u64, name: &str) -> PathBuf {
        let w = self.t.0.join("far").join(name);
        fs::create_dir_all(&w).unwrap();
        git(&w, &["init", "-q"]);
        commit(&w, "one");
        self.repos.lock().unwrap().push(
            json!({ "id": id, "name": name, "owner": { "login": "asha" },
            "size": 1, "clone_url": format!("file://{}/.git", w.display()) }),
        );
        w
    }
    fn go(&self) -> Result<State> {
        let secrets = |n: &str| {
            Ok(Some(if n == KEY {
                self.key.clone()
            } else {
                "token".into()
            }))
        };
        round(&self.home(), &secrets, &NO, &|_| {})
    }
    fn vault(&self) -> Vault {
        Vault::folder(self.t.0.join("vault"), &self.key)
    }
}

fn commit(w: &Path, text: &str) {
    fs::write(w.join("f"), text).unwrap();
    git(w, &["add", "."]);
    git(w, &["commit", "-qm", text]);
}

#[test]
fn from_the_first_day_to_the_ban() {
    let l = Life::new("life");
    let app = l.make(1, "app");
    l.make(2, "site");
    assert!(due(&l.home(), crate::now()));
    let s = l.go().unwrap();
    // The map and the commit list come out of the copies.
    let set = Settings::read(&l.home()).unwrap();
    let map = crate::story::map(&l.home(), &set).unwrap();
    let all: u64 = map["1"]
        .as_object()
        .unwrap()
        .values()
        .map(|d| d[1].as_u64().unwrap())
        .sum();
    let log = crate::story::commits(&l.home(), 1).unwrap();
    assert!(all > 0 && log["commits"].as_array().unwrap().len() as u64 == all);
    assert!(!log["commits"][0]["at"].as_array().unwrap().is_empty());
    assert_eq!(
        map,
        crate::story::map(&l.home(), &set).unwrap(),
        "from memory"
    );
    assert!(
        !due(&l.home(), crate::now()),
        "once is enough until the next time"
    );
    let today = crate::run::today(s.last);
    assert_eq!(s.days[&1][&today], Mark::News);
    assert_eq!(
        s.proved.len(),
        1,
        "one repository is proved with every round"
    );
    // A force-push on the same day: the rescue is what the day is known for.
    commit(&app, "precious");
    l.go().unwrap();
    git(&app, &["reset", "-q", "--hard", "HEAD~1"]);
    let s = l.go().unwrap();
    assert_eq!(
        (s.days[&1][&today], s.rescues[0].what.as_str()),
        (Mark::Rescued, "heads/main")
    );
    assert_eq!(s.proved.len(), 2);
    // One repository is broken: the other goes on, and the fault is shown.
    fs::rename(&app, l.t.0.join("away")).unwrap();
    let s = l.go().unwrap();
    let index = Shelf(l.home().join("known")).index().unwrap();
    assert!(
        index.0[&1]
            .error
            .as_ref()
            .unwrap()
            .contains("no longer there")
            && index.0[&2].error.is_none()
    );
    assert!(s.places.values().all(|p| p.error.is_none()));
    // Then GitHub closes the account. Nothing is marked as gone, everything stays.
    *l.banned.lock().unwrap() = true;
    let s = l.go().unwrap();
    assert_eq!(
        s.accounts["asha"].error.as_deref(),
        Some(crate::github::SUSPENDED)
    );
    assert!(s.accounts["asha"].good > 0);
    let index = Shelf(l.home().join("known")).index().unwrap();
    assert!(index.0.values().all(|e| e.gone.is_none()));
    // Everything out of the vault, on another Mac.
    let day = l.vault().days().unwrap().pop().unwrap();
    let out = l.t.0.join("out");
    l.vault().restore(&day.id, "", &out).unwrap();
    git(
        &l.t.0,
        &["clone", "-q", "out/github.com/asha/site/code.git", "site"],
    );
    assert_eq!(fs::read_to_string(l.t.0.join("site/f")).unwrap(), "one");
    // "I lost my account": never asked again.
    l.set(|s| s.accounts[0].lost = true);
    l.hub.asked.lock().unwrap().clear();
    l.go().unwrap();
    assert!(l.hub.asked.lock().unwrap().is_empty());
}

#[test]
fn a_disk_that_is_not_plugged_in_stops_nothing() {
    let l = Life::new("unplugged");
    l.make(1, "app");
    l.set(|s| {
        s.places.insert(
            0,
            Place::Folder {
                path: "/Volumes/Not There/vault".into(),
            },
        )
    });
    let s = l.go().unwrap();
    let e = s.places["folder:/Volumes/Not There/vault"]
        .error
        .clone()
        .unwrap();
    assert!(e.contains("Not There"), "{e}");
    assert_eq!(
        s.places
            .values()
            .filter(|p| p.error.is_none() && p.good > 0)
            .count(),
        1
    );
    assert_eq!(l.vault().days().unwrap().len(), 1);
}

#[test]
fn stopping_and_two_at_once() {
    let l = Life::new("stop");
    l.make(1, "app");
    l.make(2, "site");
    let secrets = |n: &str| {
        Ok(Some(if n == KEY {
            l.key.clone()
        } else {
            "token".into()
        }))
    };
    let stop = AtomicBool::new(false);
    let second = Mutex::new(None);
    let r = round(&l.home(), &secrets, &stop, &|s| {
        if let Step::Repo { at: 1, .. } = s {
            *second.lock().unwrap() = Some(l.go().unwrap_err().0);
            stop.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    });
    assert_eq!(r.unwrap_err().0, "Stopped.");
    assert_eq!(
        second.lock().unwrap().as_deref(),
        Some("A backup is already running.")
    );
    assert!(
        due(&l.home(), crate::now()),
        "a stopped round does not count for the day"
    );
    l.go().unwrap();
}

#[test]
fn what_is_only_on_this_mac() {
    let l = Life::new("mac");
    let code = l.t.0.join("code");
    let app = code.join("app");
    fs::create_dir_all(app.join("node_modules/x")).unwrap();
    git(&app, &["init", "-q"]);
    commit(&app, "one");
    for (f, text) in [
        (".env", "KEY=rose"),
        (".env.example", "KEY="),
        ("node_modules/x/.env", "no"),
        (".gitignore", ".env\nnode_modules\n"),
    ] {
        fs::write(app.join(f), text).unwrap();
    }
    // Everything pushed: nothing to keep but the secret.
    git(&app, &["add", "."]);
    git(&app, &["commit", "-qm", "ignore"]);
    git(&app, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    let f = desk::collect(std::slice::from_ref(&code), &l.t.0.join("a")).unwrap();
    assert_eq!((f.secrets, f.unpushed), (vec![app.join(".env")], vec![]));
    // A trap: a project that wants to start a program when git looks at it.
    let trap = l.t.0.join("sprung");
    git(
        &app,
        &[
            "config",
            "core.fsmonitor",
            &format!("touch '{}'", trap.display()),
        ],
    );
    git(
        &app,
        &[
            "config",
            "diff.external",
            &format!("touch '{}'", trap.display()),
        ],
    );
    fs::write(app.join("f"), "shelved").unwrap();
    git(
        &app,
        &[
            "-c",
            "core.fsmonitor=false",
            "-c",
            "diff.external=",
            "stash",
            "-q",
        ],
    );
    let _ = fs::remove_file(&trap);
    fs::write(app.join("f"), "changed").unwrap();
    fs::write(app.join("idea.txt"), "idea").unwrap();
    git(
        &app,
        &[
            "-c",
            "core.fsmonitor=false",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "not pushed",
        ],
    );
    let _ = fs::remove_file(&trap);
    l.set(|s| s.folders = vec![code.clone()]);
    let s = l.go().unwrap();
    assert!(!trap.exists(), "a project started a program");
    assert_eq!((s.found["secrets"], s.found["unpushed"]), (1, 1));
    assert!(
        !l.home().join("this-mac").exists(),
        "no open copy of secrets stays behind"
    );
    let day = l
        .vault()
        .days()
        .unwrap()
        .into_iter()
        .rfind(|d| d.label == MAC)
        .unwrap();
    let out = l.t.0.join("out");
    let part = app
        .strip_prefix("/")
        .unwrap()
        .to_string_lossy()
        .into_owned();
    l.vault().restore(&day.id, &part, &out).unwrap();
    assert_eq!(fs::read_to_string(out.join(".env")).unwrap(), "KEY=rose");
    assert_eq!(
        fs::read_to_string(out.join("not-pushed/new-files/idea.txt")).unwrap(),
        "idea"
    );
    assert!(fs::read_to_string(out.join("not-pushed/changes.patch"))
        .unwrap()
        .contains("+changed"));
    // The commit and the stash are in the bundle.
    let heads = git(
        &app,
        &[
            "-c",
            "core.fsmonitor=false",
            "bundle",
            "list-heads",
            out.join("not-pushed/commits.bundle").to_str().unwrap(),
        ],
    );
    assert!(
        heads.contains("refs/heads/main") && heads.contains("refs/stash"),
        "{heads}"
    );
}

/// The real GitHub, with its own public example. By hand:
/// `cargo test real_github -- --ignored`
#[test]
#[ignore = "needs the network"]
fn real_github() {
    let t = Temp::new("real");
    let hub = crate::github::GitHub::new(None, &NO);
    let v = hub.one("repos/octocat/Hello-World").unwrap();
    let r = crate::github::Repo {
        id: v["id"].as_u64().unwrap(),
        owner: "octocat".into(),
        name: "Hello-World".into(),
        private: false,
        fork: false,
        archived: false,
        wiki: true,
        size: 1,
        url: v["clone_url"].as_str().unwrap().into(),
        about: String::new(),
        lang: String::new(),
        moved: String::new(),
    };
    let shelf = Shelf(t.0.join("shelf"));
    let mut i = Default::default();
    shelf
        .arrange(&mut i, "octocat", std::slice::from_ref(&r), 1)
        .unwrap();
    let dir = t.0.join("shelf/github.com/octocat/Hello-World");
    let m = |url: String| crate::mirror::Mirror {
        dir: dir.join("code.git"),
        url,
        token: None,
    };
    let full = t.0.join("full.git");
    let c = m(r.url.clone()).bring(&full, "1", &NO).unwrap();
    assert!(c.changed && c.rescued.is_empty());
    assert!(!m(r.url.clone()).bring(&full, "2", &NO).unwrap().changed);
    let whole = crate::mirror::Mirror {
        dir: full.clone(),
        ..m(String::new())
    };
    whole.check().unwrap();
    assert!(m(String::new()).names().unwrap().contains("refs/pull/"));
    let gone = m("https://github.com/octocat/there-is-no-such-repository.git".into());
    println!("missing: {}", gone.bring(&full, "3", &NO).unwrap_err());
    let wrong = crate::mirror::Mirror {
        token: Some("wrong".into()),
        ..m(r.url.clone())
    };
    println!("wrong token: {}", wrong.bring(&full, "4", &NO).unwrap_err());
    let bad = crate::github::GitHub::new(Some("wrong".into()), &NO);
    assert_eq!(bad.me().unwrap_err().0, crate::github::SIGN_IN);
}

/// A whole round with a real account, twice, into a real folder. By hand:
/// `TWINGIT_REAL=/empty/folder TWINGIT_LOGIN=you TWINGIT_MAX_KB=150000 cargo test --release real_account -- --ignored --nocapture`
/// The token comes from `gh` and is only held in memory. Prints numbers, never names.
#[test]
#[ignore = "needs a real account and room on the disk"]
fn real_account() {
    let var = |n: &str| std::env::var(n).unwrap_or_else(|_| panic!("{n} is missing"));
    let (home, login) = (
        std::path::PathBuf::from(var("TWINGIT_REAL")),
        var("TWINGIT_LOGIN"),
    );
    let max: u64 = var("TWINGIT_MAX_KB").parse().unwrap();
    let gh = crate::gh::find(&home).expect("gh");
    let token = gh.token(&login).unwrap();
    let mut account = crate::settings::Account {
        login: login.clone(),
        ..Default::default()
    };
    let hub = crate::github::GitHub::new(Some(token.clone()), &NO);
    let list = hub.repos().unwrap();
    account.skip = list.iter().filter(|r| r.size > max).map(|r| r.id).collect();
    println!(
        "{} repositories in the list, {} too big for this test",
        list.len(),
        account.skip.len()
    );
    let set = crate::settings::Settings {
        accounts: vec![account],
        places: vec![crate::settings::Place::Folder {
            path: home.join("vault"),
        }],
        ..Default::default()
    };
    set.keep(&home).unwrap();
    let key = "TEST-ONLY-KEY-OF-THE-REAL-ACCOUNT-TEST";
    let secrets = |n: &str| {
        Ok(Some(if n == crate::run::KEY {
            key.to_string()
        } else {
            token.clone()
        }))
    };
    let v = crate::vault::Vault::folder(home.join("vault"), key);
    if !v.exists().unwrap() {
        v.create().unwrap();
    }
    for turn in 1..=2 {
        let t = std::time::Instant::now();
        let say = |s: crate::run::Step| {
            if let crate::run::Step::Repo { at, of, .. } = s {
                if at % 10 == 0 || at == of {
                    println!("  {at}/{of} after {} s", t.elapsed().as_secs());
                }
            }
        };
        let s = crate::run::round(&home, &secrets, &NO, &say).unwrap();
        let i = Shelf(home.join("known")).index().unwrap();
        let good = i.0.values().filter(|e| e.good > 0).count();
        println!(
            "round {turn}: {good} good, {} proved, {} s",
            s.proved.len(),
            t.elapsed().as_secs()
        );
        for (_, h) in s.accounts.iter().chain(&s.places) {
            println!("  {}", h.error.as_deref().unwrap_or("good"));
        }
        for e in i.0.values() {
            if let Some(x) = &e.error {
                println!(
                    "  fault in number {}: {}",
                    e.repo.id,
                    x.replace(&e.repo.name, "NAME")
                );
            }
        }
    }
    v.check(100).unwrap();
    println!("the vault is whole");
    // Every branch and tag, asked from GitHub by another way than ours.
    let i = Shelf(home.join("known")).index().unwrap();
    let (mut same, mut refs, mut other) = (0, 0, vec![]);
    for e in i.0.values().filter(|e| e.good > 0) {
        let lines = |args: &[&str]| {
            let o = std::process::Command::new("git")
                .args(args)
                .output()
                .unwrap();
            assert!(o.status.success(), "number {}", e.repo.id);
            let text = String::from_utf8(o.stdout).unwrap();
            let mut l: Vec<String> = text
                .lines()
                .map(|l| l.replace('\t', " "))
                .filter(|l| !l.ends_with("^{}"))
                .collect();
            l.sort();
            l
        };
        let url = format!("https://github.com/{}/{}.git", e.repo.owner, e.repo.name);
        let there = lines(&["ls-remote", "--heads", "--tags", &url]);
        let dir = home.join("known").join(&e.path).join("code.git");
        let here = lines(&[
            "--git-dir",
            dir.to_str().unwrap(),
            "for-each-ref",
            "--format=%(objectname) %(refname)",
            "refs/heads",
            "refs/tags",
        ]);
        refs += there.len();
        if there == here {
            same += 1;
        } else {
            other.push(e.repo.id);
        }
    }
    println!("{same} repositories with all their {refs} branches and tags as on GitHub, other: {other:?}");
}

/// The public profile picture of GitHub's own example account, over the network.
#[test]
#[ignore]
fn a_face_from_github() {
    let f = crate::github::face("https://github.com/octocat.png?size=96").unwrap();
    assert!(f.starts_with(b"\x89PNG") || f.starts_with(&[0xff, 0xd8]));
    assert!(crate::github::face("https://example.com/octocat.png").is_none());
}

/// Nothing of the code stays here, whatever happens on the way.
#[test]
fn the_files_are_only_in_the_vault() {
    let l = Life::new("only-vault");
    let app = l.make(1, "app");
    l.make(2, "site");
    l.go().unwrap();
    let left = || {
        let mut n = vec![];
        for id in ["app", "site"] {
            let d = l
                .home()
                .join("known/github.com/asha")
                .join(id)
                .join("code.git");
            let all = git(
                &d,
                &[
                    "cat-file",
                    "--batch-all-objects",
                    "--batch-check=%(objecttype)",
                ],
            );
            n.extend(all.lines().map(str::to_string));
        }
        assert!(!l.home().join("news").exists() && !l.home().join("copies").exists());
        n
    };
    assert!(left().iter().all(|t| t == "commit"));
    let days = |v: Vault| v.days().unwrap();
    assert_eq!(days(l.vault()).len(), 1, "the steps on the way are gone");
    // Nothing new is no new day. News are one, and it has everything.
    l.go().unwrap();
    assert_eq!(days(l.vault()).len(), 1);
    commit(&app, "two");
    l.go().unwrap();
    assert!(left().iter().all(|t| t == "commit"));
    let d = days(l.vault());
    assert_eq!(d.len(), 2);
    let out = |n: &str| l.t.0.join(n);
    l.vault().restore(&d[1].id, "", &out("a")).unwrap();
    let (a, s) = (
        "a/github.com/asha/app/code.git",
        "a/github.com/asha/site/code.git",
    );
    assert_eq!(git(&out(a), &["log", "--format=%s"]), "two\none");
    assert_eq!(git(&out(s), &["show", "main:f"]), "one");
    git(&out(a), &["fsck", "--full"]);

    // A second place, chosen later, gets all days without asking GitHub twice.
    let two = l.t.0.join("vault2");
    Vault::folder(&two, &l.key).create().unwrap();
    l.set(|s| s.places.push(Place::Folder { path: two.clone() }));
    assert!(l.go().unwrap().places.values().all(|h| h.error.is_none()));
    let other = || Vault::folder(&two, &l.key);
    assert_eq!(days(other()).len(), 2);
    other().check(100).unwrap();
    // The first place is away: the second goes on, and later both are equal.
    fs::rename(l.t.0.join("vault"), out("away")).unwrap();
    commit(&app, "three");
    l.go().unwrap();
    fs::rename(out("away"), l.t.0.join("vault")).unwrap();
    commit(&app, "four");
    l.go().unwrap();
    for v in [l.vault(), other()] {
        assert_eq!(days(v).len(), 4);
    }
    l.vault().check(100).unwrap();

    // Another Mac: what is known comes out of the vault, rescues too.
    git(&app, &["reset", "-q", "--hard", "HEAD~1"]);
    l.go().unwrap();
    fs::remove_dir_all(l.home().join("known")).unwrap();
    commit(&app, "five");
    l.go().unwrap();
    let d = days(l.vault());
    l.vault()
        .restore(&d.last().unwrap().id, "", &out("b"))
        .unwrap();
    let b = out("b/github.com/asha/app/code.git");
    git(&b, &["fsck", "--full"]);
    assert_eq!(git(&b, &["show", "main:f"]), "five");
    let refs = git(&b, &["for-each-ref", "--format=%(refname) %(subject)"]);
    assert!(
        refs.contains("refs/vault/") && refs.contains("four"),
        "{refs}"
    );
    let packs = fs::read_dir(b.join("objects/pack")).unwrap().flatten();
    let packs = packs.filter(|f| f.file_name().to_string_lossy().ends_with(".pack"));
    assert_eq!(packs.count(), 5, "nothing came twice");
}

/// Versions before 0.2 kept whole copies. They move into the vault.
#[test]
fn whole_copies_of_older_versions_go() {
    let l = Life::new("older");
    let app = l.make(1, "app");
    // TWINGIT_OTHER_DISK=/Volumes/X has them on another disk, as with a real person.
    let far = std::env::var_os("TWINGIT_OTHER_DISK").map(PathBuf::from);
    let far = far.unwrap_or(l.t.0.clone()).join("twingit-other-disk");
    let _ = fs::remove_dir_all(&far);
    let old = far.join("TwinGit working copies");
    let dir = old.join("github.com/asha/app");
    fs::create_dir_all(&dir).unwrap();
    git(
        &dir,
        &["clone", "-q", "--mirror", app.to_str().unwrap(), "code.git"],
    );
    fs::write(old.join("mine.txt"), "not TwinGit's").unwrap();
    let half = json!({ "1": { "repo": { "id": 1, "owner": "asha", "name": "app", "private": true,
        "fork": false, "archived": false, "wiki": false, "size": 1, "url": "x", "about": "", "lang": "" },
        "path": "github.com/asha/app", "account": "asha", "good": 5 } });
    fs::write(old.join("index.json"), half.to_string()).unwrap();
    // An old day in the vault has the names in files of their own.
    l.vault().save(&old).unwrap();
    commit(&app, "two");
    l.set(|s| s.shelf = Some(old.clone()));
    let s = l.go().unwrap();
    assert!(
        s.places.values().all(|h| h.error.is_none()),
        "{:?}",
        s.places
    );
    assert!(!old.join("github.com").exists() && old.join("mine.txt").exists());
    fs::remove_dir_all(&far).unwrap();
    assert_eq!(Settings::read(&l.home()).unwrap().shelf, None);
    let d = l.vault().days().unwrap();
    assert_eq!(d.len(), 2);
    let out = l.t.0.join("out");
    l.vault()
        .restore(&d[1].id, "github.com/asha/app/code.git", &out)
        .unwrap();
    git(&out, &["fsck", "--full"]);
    assert_eq!(git(&out, &["show", "main:f"]), "two");
    assert_eq!(
        fs::read_dir(out.join("objects/pack"))
            .unwrap()
            .flatten()
            .filter(|f| f.path().extension().is_some_and(|e| e == "pack"))
            .count(),
        1
    );
}

#[test]
fn a_window_follows_and_stops_a_round_of_macos() {
    let l = Life::new("follow");
    l.make(1, "app");
    l.make(2, "site");
    let (home, key) = (l.home(), l.key.clone());
    // Slow at the start of every account, so that there is something to follow.
    let secrets = move |n: &str| {
        if n != KEY {
            std::thread::sleep(std::time::Duration::from_millis(1500));
        }
        Ok(Some(if n == KEY {
            key.clone()
        } else {
            "token".into()
        }))
    };
    let seen = Mutex::new(vec![]);
    std::thread::scope(|s| {
        let work = s.spawn(|| crate::run::alone(&home, &secrets));
        while !crate::run::busy(&home) {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let stop = AtomicBool::new(false);
        crate::run::follow(&home, &stop, &|v| {
            seen.lock().unwrap().push(v["step"].clone());
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        assert_eq!(work.join().unwrap().unwrap_err().0, "Stopped.");
    });
    assert!(!seen.lock().unwrap().is_empty());
    assert!(!home.join("halt").exists() && !home.join("step").exists());
    assert!(!crate::run::busy(&home) && State::read(&home).last == 0);
    // Afterwards everything works as always.
    assert!(l.go().unwrap().last > 0);
}

/// Learns from real whole copies, without a vault. By hand:
/// `TWINGIT_OLD=/folder/of/copies cargo test --release real_older -- --ignored --nocapture`
#[test]
#[ignore = "needs whole copies of an older version"]
fn real_older() {
    let old = PathBuf::from(std::env::var("TWINGIT_OLD").unwrap());
    let t = Temp::new("real-older");
    let (mut n, mut names) = (0, 0);
    for e in Shelf(old.clone()).index().unwrap().0.values() {
        if e.good == 0 {
            continue;
        }
        Shelf::learn(&old, e, &t.0).unwrap_or_else(|x| panic!("number {}: {x}", e.repo.id));
        let look = |d: PathBuf| crate::mirror::Mirror {
            dir: d.join(&e.path).join("code.git"),
            url: String::new(),
            token: None,
        };
        let known = look(t.0.join("known")).names().unwrap();
        assert_eq!(known, look(old.clone()).names().unwrap());
        n += 1;
        names += known.lines().count();
    }
    println!("{n} learned with {names} names");
}

#[test]
fn what_did_not_move_is_not_asked() {
    let l = Life::new("still");
    let app = l.make(1, "app");
    l.make(2, "site");
    let push = |i: usize, when: &str| {
        let mut all = l.repos.lock().unwrap();
        all[i]["pushed_at"] = json!(when);
        all[i]["updated_at"] = json!("2026-01-01T00:00:00Z");
    };
    push(0, "a");
    push(1, "a");
    let asked = || {
        let mut a = l.hub.asked.lock().unwrap();
        let n = |p: &str| a.iter().filter(|x| x.path.contains(p)).count();
        let r = (n("asha/app"), n("asha/site"));
        a.clear();
        r
    };
    l.go().unwrap();
    let (a, b) = asked();
    assert!(a > 0 && b > 0);
    let s = l.go().unwrap();
    assert_eq!(asked(), (0, 0));
    assert_eq!(s.accounts["asha"].error, None);
    // A push is seen, and only there.
    commit(&app, "two");
    push(0, "b");
    l.go().unwrap();
    let (a, b) = asked();
    assert!(a > 0 && b == 0);
    let d = l.vault().days().unwrap();
    let out = l.t.0.join("out");
    l.vault()
        .restore(&d.last().unwrap().id, "github.com/asha/app/code.git", &out)
        .unwrap();
    assert_eq!(git(&out, &["show", "main:f"]), "two");
    // After a week and a half it is looked at anyway, and after a fault too.
    let shelf = Shelf(l.home().join("known"));
    let mut i = shelf.index().unwrap();
    i.0.get_mut(&1).unwrap().full -= 11 * 86_400;
    i.0.get_mut(&2).unwrap().error = Some("x".into());
    shelf.keep(&i).unwrap();
    l.go().unwrap();
    let (a, b) = asked();
    assert!(a > 0 && b > 0);
    // The proof found a fault: it comes again without a push.
    let k = l.home().join("known/github.com/asha/site/code.git/again");
    fs::write(&k, "").unwrap();
    l.go().unwrap();
    assert!(asked().1 > 0 && !k.exists());
}
