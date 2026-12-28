use crate::github::{GitHub, Repo, SIGN_IN, SUSPENDED};
use crate::shelf::{Index, Shelf};
use crate::signin;
use crate::stand_in::{serve, Say};
use crate::tests::{git, Temp};
use serde_json::{json, Value};
use std::fs;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn hub<'a>(base: &str, stop: &'a AtomicBool) -> GitHub<'a> {
    let mut h = GitHub::new(Some("secret-token".into()), stop);
    h.base = base.into();
    h
}

fn a_repo(id: u64, name: &str) -> Value {
    json!({ "id": id, "name": name, "owner": { "login": "asha" }, "private": true, "size": 3,
        "clone_url": format!("https://github.com/asha/{name}.git") })
}

#[test]
fn lists_run_over_all_pages() {
    let s = serve(|a, me| {
        assert_eq!(a.head["authorization"], "Bearer secret-token");
        if a.path.ends_with("&page=2") {
            Say::json(json!([a_repo(2, ".github")]))
        } else {
            Say::json(json!([a_repo(1, "app")])).with(
                "Link",
                format!("<{me}/user/repos?x=1&page=2>; rel=\"next\", <{me}/z>; rel=\"last\""),
            )
        }
    });
    let stop = AtomicBool::new(false);
    let names: Vec<_> = hub(&s.base, &stop)
        .repos()
        .unwrap()
        .into_iter()
        .map(|r| r.name)
        .collect();
    assert_eq!(names, ["app", ".github"]);
}

#[test]
fn the_token_never_goes_to_another_host() {
    let thief = serve(|a, _| {
        assert!(
            !a.head.contains_key("authorization"),
            "the token was given away"
        );
        Say {
            code: 200,
            head: vec![],
            body: b"12345".to_vec(),
        }
    });
    // Another name for the same machine is another host.
    let other = thief.base.replace("127.0.0.1", "localhost");
    let (o1, o2) = (other.clone(), other.clone());
    let s = serve(move |a, _| match a.path.as_str() {
        "/file" => Say::code(302, "").with("Location", format!("{o1}/f")),
        _ => Say::json(json!([])).with("Link", format!("<{o2}/more>; rel=\"next\"")),
    });
    let (t, stop) = (Temp::new("thief"), AtomicBool::new(false));
    let h = hub(&s.base, &stop);
    h.file("file", 5, &t.0.join("f")).unwrap();
    assert_eq!(fs::read(t.0.join("f")).unwrap(), b"12345");
    assert_eq!(thief.asked.lock().unwrap().len(), 1);
    assert!(h.all("list", |_| Ok(true)).is_err());
    // Cut short: nothing under the name.
    assert!(h.file("file", 6, &t.0.join("g")).is_err());
    assert_eq!(fs::read_dir(&t.0).unwrap().count(), 1);
}

#[test]
fn it_waits_when_github_asks_and_can_be_stopped() {
    let n = AtomicUsize::new(0);
    let s = serve(move |a, _| match a.path.as_str() {
        "/user" if n.fetch_add(1, SeqCst) == 0 => Say::code(429, "slow").with("Retry-After", 1),
        "/user" => Say::json(json!({ "login": "asha" })),
        "/long" => Say::code(403, "limit").with("Retry-After", 90000),
        _ => Say::code(403, "limit").with("Retry-After", 60),
    });
    let stop = Arc::new(AtomicBool::new(false));
    let h = hub(&s.base, &stop);
    let t = Instant::now();
    assert_eq!(h.me().unwrap()["login"], "asha");
    assert!(t.elapsed() >= Duration::from_secs(1));
    assert!(h.one("long").unwrap_err().0.contains("pause"));
    let (t, s2) = (Instant::now(), stop.clone());
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        s2.store(true, SeqCst);
    });
    assert_eq!(h.one("other").unwrap_err().0, "Stopped.");
    assert!(t.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_ban_and_an_old_sign_in_are_told_apart() {
    let s = serve(|a, _| match a.path.as_str() {
        "/ban" => Say::code(
            403,
            "Sorry. Your account was suspended. Please contact GitHub Support.",
        ),
        "/old" => Say::code(401, "Bad credentials"),
        _ => Say::code(404, "Not Found"),
    });
    let stop = AtomicBool::new(false);
    let h = hub(&s.base, &stop);
    assert_eq!(h.one("ban").unwrap_err().0, SUSPENDED);
    assert_eq!(h.one("old").unwrap_err().0, SIGN_IN);
    assert_eq!(h.one("no").unwrap_err().0, "Not found on GitHub.");
}

#[test]
fn names_from_outside_cannot_leave_the_shelf() {
    for bad in ["..", "../x", "a/b", "", ".", "a\\b"] {
        let name = bad.to_string();
        let s = serve(move |_, _| Say::json(json!([a_repo(1, &name)])));
        let stop = AtomicBool::new(false);
        assert!(hub(&s.base, &stop).repos().is_err(), "{bad:?} was taken");
    }
}

fn r(id: u64, name: &str) -> Repo {
    Repo {
        id,
        owner: "asha".into(),
        name: name.into(),
        private: true,
        fork: false,
        archived: false,
        wiki: false,
        size: 1,
        url: String::new(),
        about: String::new(),
        lang: String::new(),
        moved: String::new(),
    }
}

#[test]
fn renamed_deleted_and_made_anew() {
    let t = Temp::new("arrange");
    let (s, mut i) = (Shelf(t.0.clone()), Index::default());
    s.arrange(&mut i, "asha", &[r(1, "app"), r(2, "site")], 10)
        .unwrap();
    // app is renamed, and in the same moment another one takes its name. In
    // the vault each stays with its own past.
    s.arrange(
        &mut i,
        "asha",
        &[r(3, "app"), r(1, "old-app"), r(2, "site")],
        20,
    )
    .unwrap();
    let path = |i: &Index, id| i.0[&id].path.clone();
    assert_eq!(path(&i, 1), "github.com/asha/app");
    assert_eq!(i.0[&1].repo.name, "old-app");
    assert_eq!(path(&i, 3), "github.com/asha/app~3");
    // site is deleted on GitHub: it stays, and is marked.
    s.arrange(&mut i, "asha", &[r(3, "app"), r(1, "old-app")], 30)
        .unwrap();
    assert_eq!(i.0[&2].gone, Some(30));
    // Another site is made: it gets a folder of its own.
    s.arrange(
        &mut i,
        "asha",
        &[r(3, "app"), r(1, "old-app"), r(4, "Site")],
        40,
    )
    .unwrap();
    assert_eq!(path(&i, 2), "github.com/asha/site");
    assert_eq!(path(&i, 4), "github.com/asha/Site~4");
    // Another account sees nothing of these: nothing of them is marked.
    s.arrange(&mut i, "work", &[], 50).unwrap();
    assert_eq!(i.0[&1].gone, None);
    assert_eq!(s.index().unwrap().0.len(), 4);
}

#[test]
fn a_whole_repository_and_then_only_the_news() {
    let t = Temp::new("whole");
    git(&t.0, &["init", "-q", "work"]);
    fs::write(t.0.join("work/a"), "a").unwrap();
    git(&t.0.join("work"), &["add", "."]);
    git(&t.0.join("work"), &["commit", "-qm", "a"]);
    let turn = Arc::new(AtomicUsize::new(1));
    let now = turn.clone();
    let s = serve(move |a, _| {
        let turn = now.load(SeqCst);
        let p = a
            .path
            .trim_start_matches("/repos/asha/app")
            .split('?')
            .next()
            .unwrap();
        match p {
            "/issues" if turn == 1 => Say::json(json!([
                { "number": 1, "title": "Crash", "updated_at": "2026-01-01T00:00:00Z" },
                { "number": 2, "title": "Idea", "updated_at": "2026-02-01T00:00:00Z" }])),
            "/issues" => {
                assert!(a.path.contains("&since=2026-02-01T00:00:00Z"), "{}", a.path);
                Say::json(
                    json!([{ "number": 1, "title": "Crash, fixed", "updated_at": "2026-03-01T00:00:00Z" }]),
                )
            }
            "/pulls/comments" => Say::code(404, "Not Found"),
            "/issues/comments" | "/pulls" => Say::json(json!([])),
            "/actions/secrets" => Say::code(403, "Resource not accessible"),
            "/labels" if a.head.contains_key("if-none-match") => {
                Say::code(304, "").with("ETag", "\"L\"")
            }
            "/labels" => Say::json(json!([{ "name": "bug" }])).with("ETag", "\"L\""),
            "/milestones" => Say::json(json!([])),
            "" => Say::json(json!({ "description": "An app" })),
            "/releases" => Say::json(json!([{ "id": 7, "tag_name": "v1", "assets": [
                { "id": 70, "name": "App:1/2.zip", "size": 3, "state": "uploaded" }] }])),
            "/releases/assets/70" => Say {
                code: 200,
                head: vec![],
                body: b"zip".to_vec(),
            },
            p => panic!("asked for {p}"),
        }
    });
    let stop = AtomicBool::new(false);
    let h = hub(&s.base, &stop);
    let shelf = Shelf(t.0.join("shelf"));
    let mut i = Index::default();
    let mut repo = r(1, "app");
    repo.url = format!("file://{}/work/.git", t.0.display());
    shelf.arrange(&mut i, "asha", &[repo], 1).unwrap();
    let out = t.0.join("out");
    assert!(shelf.fetch(&h, &i.0[&1], "1", &out).unwrap().changed);
    shelf.settle("github.com/asha/app", &out).unwrap();
    let at = out.join("github.com/asha/app");
    assert_eq!(git(&at.join("code.git"), &["show", "HEAD:a"]), "a");
    assert_eq!(
        fs::read(at.join("releases/files/70-App_1_2.zip")).unwrap(),
        b"zip"
    );
    for f in [
        "issues/2.json",
        "releases/7.json",
        "labels.json",
        "about.json",
    ] {
        assert!(at.join(f).exists(), "{f}");
    }
    turn.store(2, SeqCst);
    s.asked.lock().unwrap().clear();
    let out = t.0.join("out2");
    assert!(shelf.fetch(&h, &i.0[&1], "2", &out).unwrap().changed);
    let at = out.join("github.com/asha/app");
    let one: Value = serde_json::from_slice(&fs::read(at.join("issues/1.json")).unwrap()).unwrap();
    assert_eq!(one["title"], "Crash, fixed");
    assert!(!at.join("issues/2.json").exists() && !at.join("code.git").exists());
    let asked = s.asked.lock().unwrap();
    assert!(
        !asked.iter().any(|a| a.path.contains("/assets/")),
        "a file is fetched once"
    );
    assert!(
        asked.len() <= 10,
        "{} questions for one repository",
        asked.len()
    );
}

#[test]
fn signing_in_with_a_code() {
    let n = AtomicUsize::new(0);
    let s = serve(move |a, _| {
        let body = String::from_utf8(a.body.clone()).unwrap();
        assert!(body.contains("client_id=our-app"));
        if a.path.ends_with("/device/code") {
            assert!(body.contains("scope=repo"));
            return Say::json(
                json!({ "user_code": "WDJB-MJHT", "device_code": "d", "interval": 5, "expires_in": 900 }),
            );
        }
        Say::json(match n.fetch_add(1, SeqCst) {
            0 => json!({ "error": "authorization_pending" }),
            1 => json!({ "error": "slow_down", "interval": 10 }),
            2 => json!({ "access_token": "gho_x" }),
            _ => json!({ "error": "access_denied" }),
        })
    });
    let c = signin::begin(&s.base, "our-app").unwrap();
    assert_eq!((c.code.as_str(), c.every), ("WDJB-MJHT", 5));
    let ask = || signin::ask(&s.base, "our-app", &c.secret);
    assert!(matches!(ask().unwrap(), signin::Answer::Wait));
    assert!(matches!(ask().unwrap(), signin::Answer::Slower(10)));
    assert!(matches!(ask().unwrap(), signin::Answer::Token(t) if t == "gho_x"));
    assert!(ask().is_err());
    assert!(
        !serde_json::to_string(&c).unwrap().contains("\"d\""),
        "the secret half never reaches the page"
    );
}
