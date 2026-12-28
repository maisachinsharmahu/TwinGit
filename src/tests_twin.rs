//! The second copy, against a stand-in GitHub that keeps real repositories.

use crate::run::{round, State, Step, KEY};
use crate::settings::{Account, Place, Settings, Twin};
use crate::stand_in::{serve, Say, StandIn};
use crate::tests::{git, Temp};
use crate::vault::Vault;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

static NO: AtomicBool = AtomicBool::new(false);
type List = Arc<Mutex<Vec<Value>>>;

struct Two {
    t: Temp,
    mine: List,
    theirs: List,
    second: StandIn,
    key: String,
}

fn commit(w: &Path, text: &str) {
    fs::write(w.join("f"), text).unwrap();
    git(w, &["add", "."]);
    git(w, &["commit", "-qm", text]);
}

impl Two {
    fn new(name: &str) -> Self {
        let t = Temp::new(name);
        let (mine, theirs) = (List::default(), List::default());
        let (m, th, site) = (mine.clone(), theirs.clone(), t.0.join("site/spare"));
        fs::create_dir_all(&site).unwrap();
        let hub = serve(move |a, _| match a.path.split('?').next().unwrap() {
            "/user/repos" => {
                assert_eq!(a.method, "GET", "the first account is only read");
                Say::json(json!(*m.lock().unwrap()))
            }
            _ if a.method != "GET" => panic!("the first account is only read"),
            p if p.matches('/').count() == 3 => Say::json(json!({ "description": "x" })),
            p if p.ends_with("/secrets") => Say::json(json!({ "secrets": [] })),
            _ => Say::json(json!([])),
        });
        let second = serve(move |a, _| {
            let mut all = th.lock().unwrap();
            let p = a.path.split('?').next().unwrap().to_string();
            let body: Value = serde_json::from_slice(&a.body).unwrap_or_default();
            let name = p.split('/').nth(3).unwrap_or("").to_string();
            let i = all.iter().position(|r| r["name"] == name.as_str());
            match (a.method.as_str(), p.as_str()) {
                ("GET", "/user/repos") => Say::json(json!(*all)),
                ("POST", "/user/repos") => {
                    let n = body["name"].as_str().unwrap();
                    assert!(all.iter().all(|r| r["name"] != n), "a name taken");
                    assert_eq!(body["private"], true);
                    let dir = site.join(format!("{n}.git"));
                    fs::create_dir_all(&dir).unwrap();
                    git(&dir, &["init", "-q", "--bare"]);
                    let mut r = body.clone();
                    r["id"] = json!(9000 + all.len());
                    r["owner"] = json!({ "login": "spare" });
                    r["default_branch"] = json!("none");
                    all.push(r.clone());
                    Say::json(r)
                }
                ("PUT", _) if p.ends_with("/actions/permissions") => {
                    assert_eq!(body["enabled"], false);
                    all[i.unwrap()]["quiet"] = json!(true);
                    Say {
                        code: 204,
                        head: vec![],
                        body: vec![],
                    }
                }
                ("GET", _) => Say::json(all[i.unwrap()].clone()),
                ("PATCH", _) => {
                    let i = i.unwrap();
                    all[i]["default_branch"] = body["default_branch"].clone();
                    Say::json(all[i].clone())
                }
                (m, p) => panic!("{m} {p}"),
            }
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
            twin: Some(Twin {
                login: "spare".into(),
                api: second.base.clone(),
                site: format!("file://{}", t.0.join("site").display()),
            }),
            ..Default::default()
        };
        s.keep(&t.0.join("home")).unwrap();
        Vault::folder(t.0.join("vault"), &key).create().unwrap();
        Two {
            t,
            mine,
            theirs,
            second,
            key,
        }
    }
    fn make(&self, id: u64, owner: &str, name: &str) -> PathBuf {
        let w = self.t.0.join("far").join(owner).join(name);
        fs::create_dir_all(&w).unwrap();
        git(&w, &["init", "-q"]);
        commit(&w, "one");
        self.mine.lock().unwrap().push(
            json!({ "id": id, "name": name, "owner": { "login": owner }, "private": true,
            "size": 1, "clone_url": format!("file://{}/.git", w.display()) }),
        );
        w
    }
    /// A round; gives the names that were sent and the fault of the second copy.
    fn go(&self) -> (State, Vec<String>, Option<String>) {
        let secrets = |n: &str| {
            Ok(Some(match n {
                KEY => self.key.clone(),
                "twin:spare" => "second".into(),
                "github:asha" => "first".into(),
                n => panic!("{n}"),
            }))
        };
        let names = Mutex::new(vec![]);
        let say = |s: Step| {
            if let Step::Twin { name, .. } = s {
                names.lock().unwrap().push(name);
            }
        };
        let s = round(&self.t.0.join("home"), &secrets, &NO, &say).unwrap();
        let e = s.places["github:spare"].error.clone();
        (s, names.into_inner().unwrap(), e)
    }
    fn refs(&self, name: &str) -> String {
        let dir = self.t.0.join("site/spare").join(format!("{name}.git"));
        git(
            &dir,
            &["for-each-ref", "--format=%(refname) %(objectname:short)"],
        )
    }
    fn changes(&self) -> usize {
        let all = self.second.asked.lock().unwrap();
        all.iter().filter(|a| a.method != "GET").count()
    }
}

#[test]
fn a_second_account_gets_every_branch() {
    let l = Two::new("twin");
    let app = l.make(1, "asha", "app");
    git(&app, &["branch", "side"]);
    git(&app, &["tag", "v1"]);
    l.make(2, "boss", "secret-of-boss");
    // The person has an app of their own there already.
    l.theirs
        .lock()
        .unwrap()
        .push(json!({ "id": 50, "name": "App",
        "owner": { "login": "spare" }, "private": true }));
    let (_, names, e) = l.go();
    assert_eq!((names, e), (vec!["app".to_string()], None));
    let far = l.refs("asha-app");
    for n in ["refs/heads/main", "refs/heads/side", "refs/tags/v1"] {
        assert!(far.contains(n), "{far}");
    }
    let all = l.theirs.lock().unwrap().clone();
    assert_eq!(all.len(), 2, "nothing of others goes there");
    assert_eq!(
        (&all[1]["quiet"], &all[1]["private"]),
        (&json!(true), &json!(true))
    );
    assert_eq!(all[1]["default_branch"], "main");
    // Actions are off before any code arrives.
    let ways: Vec<_> = l
        .second
        .asked
        .lock()
        .unwrap()
        .iter()
        .map(|a| a.method.clone())
        .collect();
    assert_eq!(ways, ["GET", "POST", "PUT", "GET", "PATCH"]);

    // Nothing new: nothing is changed there.
    let n = l.changes();
    assert_eq!(l.go().2, None);
    assert_eq!(l.changes(), n);

    // A force-push and a deleted branch: the copy follows and keeps the old.
    let old = git(&app, &["rev-parse", "HEAD"]).trim().to_string();
    git(&app, &["commit", "-q", "--amend", "-m", "other"]);
    git(&app, &["branch", "-D", "side"]);
    git(&app, &["branch", "side/way"]);
    assert_eq!(l.go().2, None);
    let far = l.refs("asha-app");
    assert!(
        far.contains("refs/heads/side/way") && !far.contains("refs/heads/side "),
        "{far}"
    );
    let kept: Vec<_> = far.lines().filter(|r| r.contains("refs/vault/")).collect();
    assert_eq!(kept.len(), 2, "{far}");
    assert!(kept
        .iter()
        .all(|r| old.starts_with(r.split(' ').nth(1).unwrap())));

    // Another Mac without our memory finds the copy again.
    fs::remove_dir_all(l.t.0.join("home/twins")).unwrap();
    commit(&app, "two");
    assert_eq!(l.go().2, None);
    assert_eq!(l.theirs.lock().unwrap().len(), 2);
}

#[test]
fn a_copy_is_never_backed_up_or_shown_to_everyone() {
    let l = Two::new("twin-public");
    let app = l.make(1, "asha", "app");
    assert_eq!(l.go().2, None);
    // The first account may see the second one's repositories.
    let copy = l.theirs.lock().unwrap()[0].clone();
    l.mine.lock().unwrap().push(copy);
    l.go();
    let shelf = crate::shelf::Shelf(l.t.0.join("home/copies"));
    assert_eq!(shelf.index().unwrap().0.len(), 1);
    // Its description was changed: known by its number.
    l.theirs.lock().unwrap()[0]["description"] = json!("mine");
    l.mine.lock().unwrap()[1]["description"] = json!("mine");
    l.go();
    assert_eq!(shelf.index().unwrap().0.len(), 1);
    // Made public by hand: the next private work does not go there.
    let before = l.refs("app");
    l.theirs.lock().unwrap()[0]["private"] = json!(false);
    commit(&app, "private news");
    let e = l.go().2.unwrap();
    assert!(e.contains("made public"), "{e}");
    assert_eq!(l.refs("app"), before);
    // The vault is not held up by that.
    let (s, ..) = l.go();
    assert!(
        s.last > 0
            && s.places
                .iter()
                .any(|(k, h)| k.starts_with("folder:") && h.error.is_none())
    );
    // Deleted there by hand: made again.
    l.theirs.lock().unwrap().clear();
    fs::remove_dir_all(l.t.0.join("site/spare/app.git")).unwrap();
    assert_eq!(l.go().2, None);
    assert!(l.refs("app").contains("refs/heads/main"));
}
