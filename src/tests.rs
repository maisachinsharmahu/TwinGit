//! Tests that try to lose data.

use crate::mirror::Mirror;
use crate::vault::Vault;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;

/// A folder that is gone after the test.
pub struct Temp(pub PathBuf);
impl Temp {
    pub fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("twingit-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Temp(p)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Runs git as an invented person.
pub fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("/usr/bin/git")
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "-c",
            "user.name=Asha",
            "-c",
            "user.email=asha@example.com",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

fn commit(work: &Path, text: &str) -> String {
    fs::write(work.join("file.txt"), text).unwrap();
    git(work, &["add", "."]);
    git(work, &["commit", "-qm", text]);
    git(work, &["rev-parse", "HEAD"])
}

/// A repository as we follow it: what we know, and all packs that came, as the
/// vault would have them.
struct Both {
    dir: PathBuf,
    url: String,
    known: PathBuf,
}
impl Both {
    fn update(&self, now: &str) -> crate::Result<crate::mirror::Change> {
        let m = Mirror {
            dir: self.known.clone(),
            url: self.url.clone(),
            token: None,
        };
        let r = m.bring(&self.dir, now, &AtomicBool::new(false))?;
        // What is known is small, and what we have is whole.
        if self.dir.exists() {
            assert_eq!(m.names()?, self.git().names()?);
            self.git().check()?;
        }
        Ok(r)
    }
    fn git(&self) -> Mirror {
        Mirror {
            dir: self.dir.clone(),
            url: String::new(),
            token: None,
        }
    }
}

/// A pretend GitHub repository, a working copy, and what we have of it.
fn world(t: &Temp) -> (PathBuf, PathBuf, Both) {
    let (far, work) = (t.0.join("far.git"), t.0.join("work"));
    git(&t.0, &["init", "-q", "--bare", "far.git"]);
    git(&t.0, &["init", "-q", "work"]);
    commit(&work, "one");
    git(&work, &["remote", "add", "origin", far.to_str().unwrap()]);
    git(&work, &["push", "-q", "origin", "main"]);
    let m = Both {
        dir: t.0.join("mirror.git"),
        url: format!("file://{}", far.display()),
        known: t.0.join("known.git"),
    };
    (far, work, m)
}

fn has(dir: &Path, hash: &str) -> bool {
    git(
        dir,
        &["for-each-ref", "--contains", hash, "--format=%(refname)"],
    )
    .lines()
    .count()
        > 0
}

#[test]
fn ordinary_work_is_followed() {
    let t = Temp::new("ordinary");
    let (_, work, m) = world(&t);
    let c = m.update("1").unwrap();
    assert!(c.changed && c.rescued.is_empty());
    assert!(!m.update("2").unwrap().changed, "nothing new, nothing done");
    let two = commit(&work, "two");
    git(&work, &["tag", "v1"]);
    git(&work, &["tag", "-am", "note", "v2"]);
    git(&work, &["push", "-q", "origin", "main", "v1", "v2"]);
    let c = m.update("3").unwrap();
    assert!(c.changed && c.rescued.is_empty(), "{c:?}");
    assert!(
        !m.update("4").unwrap().changed,
        "a tag with a note is not always new"
    );
    assert_eq!(git(&m.dir, &["rev-parse", "main"]), two);
}

#[test]
fn a_force_push_loses_nothing() {
    let t = Temp::new("force");
    let (_, work, m) = world(&t);
    let lost = commit(&work, "precious");
    git(&work, &["push", "-q", "origin", "main"]);
    m.update("1").unwrap();
    git(&work, &["reset", "-q", "--hard", "HEAD~1"]);
    let new = commit(&work, "other");
    git(&work, &["push", "-qf", "origin", "main"]);
    assert_eq!(m.update("2").unwrap().rescued, ["heads/main"]);
    assert_eq!(git(&m.dir, &["rev-parse", "main"]), new);
    assert_eq!(
        m.git().rescued().unwrap(),
        [("2".into(), "heads/main".into(), lost.clone())]
    );
    // Also after git has tidied up as hard as it can.
    git(&m.dir, &["gc", "-q", "--prune=now"]);
    assert_eq!(
        git(&m.dir, &["show", &format!("{lost}:file.txt")]),
        "precious"
    );
}

#[test]
fn deleted_branches_and_moved_tags_stay() {
    let t = Temp::new("deleted");
    let (_, work, m) = world(&t);
    git(&work, &["checkout", "-qb", "idea"]);
    let idea = commit(&work, "idea");
    git(&work, &["tag", "v1"]);
    git(&work, &["push", "-q", "origin", "idea", "v1"]);
    m.update("1").unwrap();
    git(&work, &["push", "-q", "origin", ":idea", ":v1"]);
    // A new branch whose name needs the old one to be gone.
    git(&work, &["checkout", "-qb", "x", "main"]);
    git(&work, &["branch", "-D", "idea"]);
    git(&work, &["checkout", "-qb", "idea/two"]);
    git(&work, &["push", "-q", "origin", "idea/two"]);
    let mut r = m.update("2").unwrap().rescued;
    r.sort();
    assert_eq!(r, ["heads/idea", "tags/v1"]);
    assert!(has(&m.dir, &idea));
}

#[test]
fn an_emptied_repository_keeps_its_past() {
    let t = Temp::new("emptied");
    let (far, work, m) = world(&t);
    m.update("1").unwrap();
    let one = git(&work, &["rev-parse", "HEAD"]);
    fs::remove_dir_all(&far).unwrap();
    git(&t.0, &["init", "-q", "--bare", "far.git"]);
    assert_eq!(m.update("2").unwrap().rescued, ["heads/main"]);
    assert!(has(&m.dir, &one));
    // And gone completely: an error in words, and nothing touched.
    fs::remove_dir_all(&far).unwrap();
    let e = m.update("3").unwrap_err().to_string();
    assert!(e.contains("no longer there"), "{e}");
    assert!(has(&m.dir, &one));
}

#[test]
fn only_the_news_come_over() {
    let t = Temp::new("news");
    let (_, work, m) = world(&t);
    // Half a megabyte that no packing makes smaller.
    let mut noise = vec![0u8; 500_000];
    let mut x = 88172645463325252u64;
    for b in &mut noise {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *b = x as u8;
    }
    fs::write(work.join("noise"), noise).unwrap();
    commit(&work, "big");
    git(&work, &["push", "-q", "origin", "main"]);
    m.update("1").unwrap();
    let size = |d: &Path| -> u64 {
        files(d)
            .iter()
            .map(|f| fs::metadata(f).unwrap().len())
            .sum()
    };
    let (first, known) = (size(&m.dir), size(&m.known));
    assert!(first > 500_000 && known < 10_000, "{first} {known}");
    // The files are not here any more: what comes now is only the news.
    let day = Both {
        dir: t.0.join("day.git"),
        url: m.url.clone(),
        known: m.known.clone(),
    };
    commit(&work, "small");
    git(&work, &["push", "-q", "origin", "main"]);
    let k = Mirror {
        dir: day.known.clone(),
        url: day.url.clone(),
        token: None,
    };
    let no = AtomicBool::new(false);
    assert!(k.bring(&day.dir, "2", &no).unwrap().changed);
    assert!(size(&day.dir) < 5_000, "{}", size(&day.dir));
    // Stopped or broken off, nothing of it counts.
    commit(&work, "next");
    git(&work, &["push", "-q", "origin", "main"]);
    let e = k.bring(&day.dir, "3", &AtomicBool::new(true)).unwrap_err();
    assert_eq!(e.0, "Stopped.");
    assert!(k.bring(&day.dir, "4", &no).unwrap().changed);
    // Put together it is whole.
    for f in fs::read_dir(day.dir.join("objects/pack"))
        .unwrap()
        .flatten()
    {
        fs::copy(f.path(), m.dir.join("objects/pack").join(f.file_name())).unwrap();
    }
    fs::copy(day.dir.join("packed-refs"), m.dir.join("packed-refs")).unwrap();
    m.git().check().unwrap();
    assert_eq!(git(&m.dir, &["show", "main:file.txt"]), "next");
    // A fault in the vault: everything comes again.
    k.again().unwrap();
    let all = t.0.join("all.git");
    assert!(k.bring(&all, "5", &no).unwrap().changed && size(&all) > 500_000);
    assert!(!k.bring(&all, "6", &no).unwrap().changed);
}

#[test]
fn a_repository_comes_back_from_the_vault() {
    let t = Temp::new("back");
    let (far, work, m) = world(&t);
    let key = crate::key::new().unwrap();
    let v = Vault::folder(t.0.join("vault"), &key);
    let from = t.0.join("mirrors");
    let m = Both {
        dir: from.join("asha/app.git"),
        ..m
    };
    m.update("1").unwrap();
    assert!(!v.exists().unwrap());
    v.create().unwrap();
    assert!(
        v.exists().unwrap() && v.create().is_err(),
        "a vault is never made anew"
    );
    let one = v.save(&from).unwrap();
    let two = commit(&work, "two");
    git(&work, &["push", "-q", "origin", "main"]);
    m.update("2").unwrap();
    v.save(&from).unwrap();
    v.check(100).unwrap();
    // GitHub and this Mac are gone. Only the vault and the key are left.
    fs::remove_dir_all(&far).unwrap();
    fs::remove_dir_all(&from).unwrap();
    let days = Vault::folder(t.0.join("vault"), &key).days().unwrap();
    assert_eq!((days.len(), &days[0].id), (2, &one.id));
    let out = t.0.join("out.git");
    v.restore(&days[1].id, "asha/app.git", &out).unwrap();
    let back = Mirror {
        dir: out.clone(),
        url: String::new(),
        token: None,
    };
    back.check().unwrap();
    git(&t.0, &["clone", "-q", "out.git", "again"]);
    assert_eq!(git(&t.0.join("again"), &["rev-parse", "HEAD"]), two);
    assert_eq!(
        fs::read_to_string(t.0.join("again/file.txt")).unwrap(),
        "two"
    );
    // The older day is the older state.
    let old = t.0.join("old");
    v.restore(&days[0].id, "", &old).unwrap();
    assert!(!has_commit(&old.join("asha/app.git"), &two));
    assert!(
        v.restore(&days[0].id, "", &old).is_err(),
        "never over existing files"
    );
    assert!(v.restore(&days[0].id, "../..", &t.0.join("no")).is_err());
}

fn has_commit(dir: &Path, hash: &str) -> bool {
    Command::new("/usr/bin/git")
        .env("GIT_DIR", dir)
        .args(["cat-file", "-e", hash])
        .output()
        .unwrap()
        .status
        .success()
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let mut all = vec![];
    for f in fs::read_dir(dir).unwrap().flatten() {
        if f.path().is_dir() {
            all.extend(files(&f.path()))
        } else {
            all.push(f.path())
        }
    }
    all
}

#[test]
fn the_vault_is_closed_and_notices_damage() {
    let t = Temp::new("closed");
    let from = t.0.join("from");
    fs::create_dir_all(&from).unwrap();
    fs::write(
        from.join("secret-plan.env"),
        "PASSWORD=rose-garden\n".repeat(400),
    )
    .unwrap();
    let key = crate::key::new().unwrap();
    let at = t.0.join("vault");
    let v = Vault::folder(&at, &key);
    v.create().unwrap();
    v.save(&from).unwrap();
    for f in files(&at) {
        let raw = fs::read(&f).unwrap();
        for word in ["rose-garden", "secret-plan"] {
            assert!(
                !raw.windows(word.len()).any(|w| w == word.as_bytes()),
                "readable in {f:?}"
            );
        }
    }
    let e = Vault::folder(&at, &crate::key::new().unwrap())
        .days()
        .unwrap_err();
    assert_eq!(e.0, "This recovery key does not open the vault.");
    // One wrong bit in the content.
    v.check(100).unwrap();
    let pack = files(&at.join("data"))
        .into_iter()
        .max_by_key(|f| fs::metadata(f).unwrap().len())
        .unwrap();
    let mut raw = fs::read(&pack).unwrap();
    raw[20] ^= 1;
    fs::write(&pack, raw).unwrap();
    assert!(v.check(100).is_err(), "damage goes unnoticed");
    // A disk that is not there is an error, not an empty vault.
    let away = Vault::folder(t.0.join("not-plugged-in"), &key);
    assert!(away.days().is_err() && away.save(&from).is_err());
}

/// The promise that nobody is locked in: the real restic opens our vault.
/// Runs when RESTIC names the program.
#[test]
fn restic_itself_can_restore() {
    let Some(restic) = std::env::var_os("RESTIC") else {
        return;
    };
    let t = Temp::new("restic");
    let from = t.0.join("from");
    fs::create_dir_all(from.join("deep/er")).unwrap();
    fs::write(from.join("deep/er/hindi.txt"), "नमस्ते").unwrap();
    let key = crate::key::new().unwrap();
    let v = Vault::folder(t.0.join("vault"), &key);
    v.create().unwrap();
    v.save(&from).unwrap();
    let run = |args: &[&str]| {
        let o = Command::new(&restic)
            .env("RESTIC_PASSWORD", &key)
            .env("RESTIC_REPOSITORY", t.0.join("vault"))
            .arg("--no-cache")
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    };
    run(&["check", "--read-data"]);
    run(&[
        "restore",
        "latest",
        "--target",
        t.0.join("out").to_str().unwrap(),
    ]);
    assert_eq!(
        fs::read_to_string(t.0.join("out/vault/deep/er/hindi.txt")).unwrap(),
        "नमस्ते"
    );
    // And the other way: we read what restic wrote.
    run(&["backup", from.to_str().unwrap()]);
    assert_eq!(v.days().unwrap().len(), 2);
}
