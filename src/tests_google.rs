//! A stand-in Google Drive that behaves badly on purpose.

use crate::drive::{Drive, FULL};
use crate::google::{Client, Door, Login, SIGN_IN};
use crate::stand_in::{serve, Ask, Say, StandIn};
use crate::tests::Temp;
use crate::vault::Vault;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
struct World {
    files: BTreeMap<String, (Value, Vec<u8>)>,
    /// Uploads under way.
    open: BTreeMap<String, (Value, Vec<u8>)>,
    n: usize,
    /// Every how many requests something goes wrong. 0: never.
    bad: usize,
    full: bool,
    signed_out: bool,
}
type Shared = Arc<Mutex<World>>;

fn refuse(code: u16, reason: &str) -> Say {
    Say {
        code,
        head: vec![],
        body: json!({ "error": { "errors": [{ "reason": reason }] } })
            .to_string()
            .into_bytes(),
    }
}

fn answer(w: &Shared, a: &Ask, me: &str) -> Say {
    let mut w = w.lock().unwrap();
    w.n += 1;
    let n = w.n;
    let form = String::from_utf8_lossy(&a.body).into_owned();
    if a.path == "/token" {
        if w.signed_out {
            return Say {
                code: 400,
                head: vec![],
                body: br#"{"error":"invalid_grant"}"#.to_vec(),
            };
        }
        assert!(form.contains("client_secret=s"));
        return Say::json(
            json!({ "access_token": "hour", "refresh_token": "lasting", "expires_in": 3600,
            "scope": "https://www.googleapis.com/auth/drive.file" }),
        );
    }
    assert_eq!(a.head["authorization"], "Bearer hour");
    if w.bad > 0 && n.is_multiple_of(w.bad) {
        return [
            refuse(503, "backendError"),
            refuse(403, "userRateLimitExceeded"),
            refuse(429, ""),
        ][n / w.bad % 3]
            .clone_say();
    }
    let path = a.path.split('?').next().unwrap();
    let id = path.rsplit('/').next().unwrap().to_string();
    let body = || serde_json::from_slice::<Value>(&a.body).unwrap();
    match (a.method.as_str(), path) {
        ("POST", "/drive/v3/files") => {
            let id = format!("folder{n}");
            w.files.insert(id.clone(), (body(), vec![]));
            Say::json(json!({ "id": id }))
        }
        ("GET", "/drive/v3/files") => {
            // The query names the folder of the vault by its id.
            let vault = a
                .path
                .split("value%3D%27")
                .nth(1)
                .map(|v| v.split('%').next().unwrap().to_string())
                .unwrap();
            let all: Vec<_> = w
                .files
                .iter()
                .filter(|(_, (v, _))| {
                    let p = &v["appProperties"];
                    let kind = a.path.contains("key%3D%27twingit");
                    v["trashed"] != true
                        && p[if kind { "twingit" } else { "vault" }] == vault.as_str()
                })
                .map(|(id, (v, b))| {
                    let mut v = v.clone();
                    v["id"] = json!(id);
                    v["size"] = json!(b.len().to_string());
                    v
                })
                .collect();
            // Two on a page.
            let at: usize = a
                .path
                .split("pageToken=")
                .nth(1)
                .map_or(0, |p| p.parse().unwrap());
            let mut r = json!({ "files": all.iter().skip(at).take(2).collect::<Vec<_>>() });
            if at + 2 < all.len() {
                r["nextPageToken"] = json!((at + 2).to_string());
            }
            Say::json(r)
        }
        ("GET", _) if a.path.ends_with("alt=media") => {
            let Some((_, b)) = w.files.get(&id) else {
                return refuse(404, "notFound");
            };
            match a.head.get("range") {
                None => Say {
                    code: 200,
                    head: vec![],
                    body: b.clone(),
                },
                Some(r) => {
                    let (x, y) = r.trim_start_matches("bytes=").split_once('-').unwrap();
                    Say {
                        code: 206,
                        head: vec![],
                        body: b[x.parse().unwrap()..=y.parse::<usize>().unwrap()].to_vec(),
                    }
                }
            }
        }
        ("GET", _) => match w.files.get(&id) {
            Some((v, _)) => Say::json(json!({ "id": id, "trashed": v["trashed"] == true })),
            None => refuse(404, "notFound"),
        },
        ("POST", "/upload/drive/v3/files") if w.full => refuse(403, "storageQuotaExceeded"),
        ("POST", "/upload/drive/v3/files") => {
            let id = format!("up{n}");
            w.open.insert(id.clone(), (body(), vec![]));
            Say::json(json!({})).with("Location", format!("{me}/up/{id}"))
        }
        ("PUT", _) => {
            let (span, all) = a.head["content-range"]
                .trim_start_matches("bytes ")
                .split_once('/')
                .unwrap();
            let all: usize = all.parse().unwrap();
            let half = w.bad > 0 && a.body.len() > 1000 && n.is_multiple_of(2);
            let (_, have) = w.open.get_mut(&id).unwrap();
            if span != "*" {
                assert_eq!(
                    span.split('-').next().unwrap().parse::<usize>().unwrap(),
                    have.len(),
                    "a gap in the upload"
                );
                // Sometimes only half of it arrives.
                have.extend(if half {
                    &a.body[..a.body.len() / 2]
                } else {
                    &a.body[..]
                });
            }
            if have.len() < all {
                let s = Say {
                    code: 308,
                    head: vec![],
                    body: vec![],
                };
                return if have.is_empty() {
                    s
                } else {
                    let r = format!("bytes=0-{}", have.len() - 1);
                    s.with("Range", r)
                };
            }
            let (v, b) = w.open.remove(&id).unwrap();
            let sum: String = Sha256::digest(&b)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            w.files.insert(id.clone(), (v, b));
            Say::json(json!({ "id": id, "sha256Checksum": sum }))
        }
        (m, p) => panic!("{m} {p}"),
    }
}
trait CloneSay {
    fn clone_say(&self) -> Say;
}
impl CloneSay for Say {
    fn clone_say(&self) -> Say {
        Say {
            code: self.code,
            head: self.head.clone(),
            body: self.body.clone(),
        }
    }
}

fn google() -> (Shared, StandIn) {
    let w = Shared::default();
    let w2 = w.clone();
    (w, serve(move |a, me| answer(&w2, a, me)))
}
fn client(s: &StandIn) -> Client {
    Client {
        id: "c".into(),
        secret: "s".into(),
        token_url: format!("{}/token", s.base),
    }
}
fn login(s: &StandIn) -> Login {
    Login::new(client(s), "lasting")
}
fn vault(s: &StandIn, root: &str, key: &str) -> Vault {
    let mut d = Drive::new(&s.base, login(s), root);
    d.wait = Duration::from_millis(1);
    Vault::at(Arc::new(d), key, None)
}
/// The folders as a person would download them.
fn download(w: &World, id: &str, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for (k, (v, b)) in w.files.iter().filter(|(_, (v, _))| v["parents"][0] == id) {
        let p = to.join(v["name"].as_str().unwrap());
        if v["mimeType"].is_string() {
            download(w, k, &p)
        } else {
            fs::write(p, b).unwrap()
        }
    }
}

#[test]
fn a_vault_in_a_drive_that_misbehaves() {
    let (w, s) = google();
    let t = Temp::new("drive");
    let from = t.0.join("from");
    fs::create_dir_all(from.join("a")).unwrap();
    // Content that cannot be packed smaller, larger than one piece.
    let mut big = vec![0u8; 40 << 20];
    getrandom::fill(&mut big).unwrap();
    fs::write(from.join("a/big"), &big).unwrap();
    fs::write(from.join("a/small"), "small").unwrap();
    let root = Drive::found(&s.base, login(&s), "TwinGit").unwrap();
    let key = crate::key::new().unwrap();
    let v = vault(&s, &root, &key);
    assert!(!v.exists().unwrap());
    v.create().unwrap();
    w.lock().unwrap().bad = 7;
    v.save(&from).unwrap();
    // A new day, a new start of the app, one small change.
    let before: usize = w.lock().unwrap().files.values().map(|f| f.1.len()).sum();
    fs::write(from.join("a/small"), "changed").unwrap();
    let v = vault(&s, &root, &key);
    let day = v.save(&from).unwrap();
    let after: usize = w.lock().unwrap().files.values().map(|f| f.1.len()).sum();
    assert!(
        after - before < 20_000,
        "{} bytes sent for one small change",
        after - before
    );
    v.check(100).unwrap();
    v.restore(&day.id, "a", &t.0.join("out")).unwrap();
    assert!(fs::read(t.0.join("out/big")).unwrap() == big);
    assert_eq!(fs::read(t.0.join("out/small")).unwrap(), b"changed");
    // Few files, though there is a folder for each of many beginnings.
    let w = w.lock().unwrap();
    assert!(
        w.files
            .values()
            .filter(|f| !f.0["mimeType"].is_string())
            .count()
            < 16
    );
    // Downloaded by hand it is an ordinary vault, for us and for restic.
    let copy = t.0.join("downloaded");
    download(&w, &root, &copy);
    Vault::folder(&copy, &key).check(100).unwrap();
    if let Some(restic) = std::env::var_os("RESTIC") {
        let o = std::process::Command::new(restic)
            .env("RESTIC_PASSWORD", &key)
            .args([
                "--no-cache",
                "-r",
                copy.to_str().unwrap(),
                "check",
                "--read-data",
            ])
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
}

#[test]
fn full_gone_and_signed_out_are_said_in_words() {
    let (w, s) = google();
    let t = Temp::new("words");
    fs::write(t.0.join("f"), "x").unwrap();
    let root = Drive::found(&s.base, login(&s), "TwinGit").unwrap();
    let key = crate::key::new().unwrap();
    vault(&s, &root, &key).create().unwrap();
    let say = |v: &Vault| v.save(&t.0).unwrap_err().0;
    w.lock().unwrap().full = true;
    let e = say(&vault(&s, &root, &key));
    assert!(e.contains(FULL), "{e}");
    w.lock().unwrap().full = false;
    w.lock().unwrap().files.get_mut(&root).unwrap().0["trashed"] = json!(true);
    let e = say(&vault(&s, &root, &key));
    assert!(e.contains("trash"), "{e}");
    assert!(
        vault(&s, &root, &key).exists().is_err(),
        "a vault in the trash is not a free place"
    );
    w.lock().unwrap().signed_out = true;
    let e = say(&vault(&s, &root, &key));
    assert!(e.contains(SIGN_IN), "{e}");
}

#[test]
fn google_answers_on_this_mac_only_with_the_right_word() {
    let (_, s) = google();
    let c = client(&s);
    let door = Door::open(&c).unwrap();
    let part = |k: &str| {
        door.page
            .split(&format!("{k}="))
            .nth(1)
            .unwrap()
            .split('&')
            .next()
            .unwrap()
            .to_string()
    };
    let (state, back) = (part("state"), part("redirect_uri"));
    let port = back.rsplit("%3A").next().unwrap().to_string();
    assert!(door.page.contains("drive.file") && door.page.contains("code_challenge_method=S256"));
    let visits = Arc::new(AtomicUsize::new(0));
    let seen = visits.clone();
    std::thread::spawn(move || {
        for q in [
            "/favicon.ico",
            "/?state=wrong&code=stolen",
            &format!("/?state={state}&code=4%2Fgood"),
        ] {
            let mut c = std::net::TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
            write!(c, "GET {q} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
            let mut a = String::new();
            let _ = c.read_to_string(&mut a);
            seen.fetch_add(1, SeqCst);
        }
    });
    let stop = AtomicBool::new(false);
    assert_eq!(
        door.wait(&c, Duration::from_secs(10), &stop).unwrap(),
        "lasting"
    );
    let asked = s.asked.lock().unwrap();
    let form = String::from_utf8(asked[0].body.clone()).unwrap();
    assert_eq!(asked.len(), 1);
    assert!(
        form.contains("code=4%2Fgood") && form.contains("code_verifier="),
        "{form}"
    );
}
