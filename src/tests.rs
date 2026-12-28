//! Tests that try to lose data.

use crate::mirror::Mirror;
use crate::vault::Vault;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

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

/// A pretend GitHub repository, a working copy, and our mirror of it.
fn world(t: &Temp) -> (PathBuf, PathBuf, Mirror) {
    let (far, work) = (t.0.join("far.git"), t.0.join("work"));
    git(&t.0, &["init", "-q", "--bare", "far.git"]);
    git(&t.0, &["init", "-q", "work"]);
    commit(&work, "one");
    git(&work, &["remote", "add", "origin", far.to_str().unwrap()]);
    git(&work, &["push", "-q", "origin", "main"]);
    let m = Mirror {
        dir: t.0.join("mirror.git"),
        url: format!("file://{}", far.display()),
        token: None,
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
    m.check().unwrap();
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
        m.rescued().unwrap(),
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
fn a_run_cut_off_after_the_fetch_still_rescues() {
    let t = Temp::new("cut");
    let (_, work, m) = world(&t);
    let lost = commit(&work, "precious");
    git(&work, &["push", "-q", "origin", "main"]);
    m.update("1").unwrap();
    // What the app does up to the moment the Mac is switched off.
    fs::write(
        m.dir.join("twingit-before"),
        format!("{lost} refs/heads/main\n"),
    )
    .unwrap();
    git(&work, &["reset", "-q", "--hard", "HEAD~1"]);
    git(&work, &["push", "-qf", "origin", "main"]);
    let url = m.url.clone();
    git(
        &m.dir,
        &[
            "fetch",
            "-q",
            "--force",
            "--prune",
            &url,
            "+refs/heads/*:refs/heads/*",
        ],
    );
    assert_eq!(m.update("2").unwrap().rescued, ["heads/main"]);
    assert!(has(&m.dir, &lost));
}

#[test]
fn a_repository_comes_back_from_the_vault() {
    let t = Temp::new("back");
    let (far, work, m) = world(&t);
    let key = crate::key::new().unwrap();
    let v = Vault::folder(t.0.join("vault"), &key);
    let from = t.0.join("mirrors");
    let m = Mirror {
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
