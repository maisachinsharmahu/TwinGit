//! The window: a web view with the page inside the program, and the commands
//! the page may ask for. Closing it ends the program.

use crate::error::fail;
use crate::google::{self, Door, Login};
use crate::run::{round, State, KEY};
use crate::schedule::Schedule;
use crate::settings::{home, Account, Place, Settings, Twin};
use crate::shelf::{self, Shelf};
use crate::signin::{self, Answer};
use crate::vault::{Vault, GITHUB};
use crate::{camera, phone};
use crate::{daily, drive, gh, github, key, keychain, now, Error, Result};
use base64::Engine;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use objc2_web_kit::*;
use rustic_core::jiff::tz::TimeZone;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::Mutex;
use std::time::Duration;

static STOP: AtomicBool = AtomicBool::new(false);
static RUNNING: AtomicBool = AtomicBool::new(false);
/// Raised to end a sign-in that waits.
static LEAVE: AtomicBool = AtomicBool::new(false);
/// A place whose vault needs a key that is typed in.
static WAITING: Mutex<Option<Place>> = Mutex::new(None);

thread_local! {
    static WEB: RefCell<Option<Retained<WKWebView>>> = const { RefCell::new(None) };
}

/// The pieces that art/pieces.py makes.
const ART: [(&str, &[u8]); 11] = [
    ("logo", include_bytes!("../ui/art/logo.webp")),
    ("vault", include_bytes!("../ui/art/vault.webp")),
    ("disk", include_bytes!("../ui/art/disk.webp")),
    ("key", include_bytes!("../ui/art/key.webp")),
    ("repo", include_bytes!("../ui/art/repo.webp")),
    ("clock", include_bytes!("../ui/art/clock.webp")),
    ("laptop", include_bytes!("../ui/art/laptop.webp")),
    ("buoy", include_bytes!("../ui/art/buoy.webp")),
    ("vaultGrey", include_bytes!("../ui/art/vault-grey.webp")),
    ("laptopGrey", include_bytes!("../ui/art/laptop-grey.webp")),
    ("repoGrey", include_bytes!("../ui/art/repo-grey.webp")),
];

fn page() -> String {
    let font = |b: &[u8]| {
        NSData::with_bytes(b)
            .base64EncodedStringWithOptions(NSDataBase64EncodingOptions(0))
            .to_string()
    };
    let mut art = String::from("const ART={");
    for (name, b) in ART {
        art += &format!("{name}:\"data:image/webp;base64,{}\",", font(b));
    }
    art += "};";
    let demo = if cfg!(debug_assertions) && std::env::var_os("TWINGIT_DEMO").is_some() {
        include_str!("../ui/demo.js")
    } else {
        ""
    };
    include_str!("../ui/index.html")
        .replace("/*STYLE*/", include_str!("../ui/style.css"))
        .replace("/*SCRIPT*/", include_str!("../ui/app.js"))
        .replace("/*DEMO*/", demo)
        .replace(
            "/*MONO*/",
            &font(include_bytes!("../ui/fonts/GeistMono.ttf")),
        )
        .replace("/*SANS*/", &font(include_bytes!("../ui/fonts/Geist.ttf")))
        .replace("/*ART*/", &art)
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TwinGitBridge"]
    struct Bridge;

    unsafe impl NSObjectProtocol for Bridge {}

    unsafe impl WKScriptMessageHandler for Bridge {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn message(&self, _c: &WKUserContentController, m: &WKScriptMessage) {
            let Ok(text) = (unsafe { m.body() }).downcast::<NSString>() else {
                return;
            };
            let Ok(v) = serde_json::from_str::<Value>(&text.to_string()) else {
                return;
            };
            // Moving the window needs the very click, so it happens at once.
            match v["cmd"].as_str() {
                Some("drag") => {
                    let app = NSApplication::sharedApplication(self.mtm());
                    if let (Some(e), Some(w)) =
                        (app.currentEvent(), app.keyWindow().or(app.mainWindow()))
                    {
                        w.performWindowDragWithEvent(&e);
                    }
                    return;
                }
                Some("zoom") => {
                    let app = NSApplication::sharedApplication(self.mtm());
                    if let Some(w) = app.keyWindow() {
                        w.performZoom(None);
                    }
                    return;
                }
                _ => {}
            }
            // At once and in order: a sign-in started right after it must not be left.
            match v["cmd"].as_str() {
                Some("leave") => LEAVE.store(true, SeqCst),
                Some("signin" | "drive" | "join-phone" | "twin-signin") => {
                    LEAVE.store(false, SeqCst)
                }
                _ => {}
            }
            std::thread::spawn(move || {
                let r = match command(&v) {
                    Ok(r) => json!({ "id": v["id"], "ok": r }),
                    Err(e) => json!({ "id": v["id"], "error": e.0 }),
                };
                send("reply", &r);
            });
        }
    }

    unsafe impl NSApplicationDelegate for Bridge {
        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn last_window(&self, _app: &NSApplication) -> bool {
            true
        }
    }
);

/// Calls `app.<function>(value)` in the page, from any thread.
fn send(function: &str, value: &Value) {
    // JSON is valid JavaScript, so names from outside cannot become code.
    let js = format!("app.{function}({value})");
    dispatch2::DispatchQueue::main().exec_async(move || {
        WEB.with_borrow(|w| {
            if let Some(w) = w {
                unsafe { w.evaluateJavaScript_completionHandler(&NSString::from_str(&js), None) };
            }
        });
    });
}

/// Asks the person for a folder.
fn choose(button: &'static str, text: &'static str) -> Option<PathBuf> {
    let (tx, rx) = std::sync::mpsc::channel();
    dispatch2::DispatchQueue::main().exec_async(move || {
        let p = NSOpenPanel::openPanel(MainThreadMarker::new().unwrap());
        p.setCanChooseFiles(false);
        p.setCanChooseDirectories(true);
        p.setCanCreateDirectories(true);
        p.setPrompt(Some(&NSString::from_str(button)));
        p.setMessage(Some(&NSString::from_str(text)));
        let url = (p.runModal() == NSModalResponseOK)
            .then(|| p.URL())
            .flatten();
        let _ = tx.send(
            url.and_then(|u| u.path())
                .map(|p| PathBuf::from(p.to_string())),
        );
    });
    rx.recv().ok().flatten()
}

/// A photo of the phone's screen.
fn choose_photo() -> Option<PathBuf> {
    let (tx, rx) = std::sync::mpsc::channel();
    dispatch2::DispatchQueue::main().exec_async(move || {
        let p = NSOpenPanel::openPanel(MainThreadMarker::new().unwrap());
        p.setPrompt(Some(&NSString::from_str("Read it")));
        p.setMessage(Some(&NSString::from_str(
            "Choose the photo with the square code.",
        )));
        let url = (p.runModal() == NSModalResponseOK)
            .then(|| p.URL())
            .flatten();
        let _ = tx.send(
            url.and_then(|u| u.path())
                .map(|p| PathBuf::from(p.to_string())),
        );
    });
    rx.recv().ok().flatten()
}

/// Where a file should be saved, asked with the Mac's own window.
fn save_as(name: &'static str, text: &'static str) -> Option<PathBuf> {
    let (tx, rx) = std::sync::mpsc::channel();
    dispatch2::DispatchQueue::main().exec_async(move || {
        let p = NSSavePanel::savePanel(MainThreadMarker::new().unwrap());
        p.setNameFieldStringValue(&NSString::from_str(name));
        p.setMessage(Some(&NSString::from_str(text)));
        let url = (p.runModal() == NSModalResponseOK)
            .then(|| p.URL())
            .flatten();
        let _ = tx.send(
            url.and_then(|u| u.path())
                .map(|p| PathBuf::from(p.to_string())),
        );
    });
    rx.recv().ok().flatten()
}

fn visit(url: &str) {
    let _ = std::process::Command::new("/usr/bin/open")
        .arg(url)
        .status();
}

fn text(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").trim().to_string()
}

fn everything(home: &Path) -> Result<Value> {
    let (set, state) = (Settings::read(home)?, State::read(home));
    let index = Shelf(set.shelf(home)).index()?;
    let repos: Vec<_> = index
        .0
        .values()
        .map(|e| {
            let mut v = shelf::show(e);
            v["days"] = json!(state.days.get(&e.repo.id));
            v["proved"] = json!(state.proved.get(&e.repo.id));
            v["path"] = json!(e.path);
            v
        })
        .collect();
    let places: Vec<_> = set
        .places
        .iter()
        .map(|p| {
            let mut v = json!(p);
            v["id"] = json!(p.id());
            v["health"] = json!(state.places.get(&p.id()));
            v
        })
        .collect();
    let twin = set.twin.as_ref().map(
        |t| json!({ "kind": "github", "login": t.login, "id": t.id(), "health": state.places.get(&t.id()) }),
    );
    let accounts: Vec<_> = set
        .accounts
        .iter()
        .map(|a| {
            let mut v = json!(a);
            v["health"] = json!(state.accounts.get(&a.login));
            v["face"] = json!(std::fs::read(home.join("faces").join(&a.login))
                .ok()
                .map(|b| base64::engine::general_purpose::STANDARD.encode(b)));
            v
        })
        .collect();
    Ok(json!({
        "now": now(), "today": crate::run::today(now()), "last": state.last, "repos": repos,
        "places": places, "twin": twin, "accounts": accounts, "folders": set.folders, "found": state.found,
        "rescues": state.rescues, "daily": set.daily, "when": set.when,
        "next": set.when.moments(now(), &TimeZone::system()).1, "keyNoted": set.key_noted,
        "running": RUNNING.load(SeqCst) || crate::run::busy(home), "shelf": set.shelf(home),
        "github": signin::client().is_some(), "google": google::client().is_some(),
        "git": Path::new("/Library/Developer/CommandLineTools/usr/bin/git").exists()
            || Path::new("/Applications/Xcode.app").exists(),
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

/// Signs an account in with a token that GitHub has just given or that was pasted.
fn welcome(home: &Path, token: &str) -> Result<Value> {
    let hub = github::GitHub::new(Some(token.into()), &STOP);
    let me = hub.me()?;
    let login = text(&me, "login");
    if !github::plain(&login) {
        return fail("GitHub did not say whose sign-in this is.");
    }
    keychain::put(&format!("github:{login}"), token)?;
    if let Some(b) = github::face(&text(&me, "avatar_url")) {
        let _ = std::fs::create_dir_all(home.join("faces"));
        let _ = std::fs::write(home.join("faces").join(&login), b);
    }
    let mut set = Settings::read(home)?;
    match set.accounts.iter_mut().find(|a| a.login == login) {
        Some(a) => a.lost = false,
        None => set.accounts.push(Account {
            login: login.clone(),
            name: text(&me, "name"),
            ..Default::default()
        }),
    }
    set.keep(home)?;
    Ok(json!({ "login": login }))
}

/// Takes a place in: a new vault there, or the one that is already there.
fn settle(home: &Path, p: Place, typed: Option<&str>) -> Result<Value> {
    let mut set = Settings::read(home)?;
    if set.places.iter().any(|o| o.id() == p.id()) {
        return fail("This place is already in use.");
    }
    let mine = keychain::get(KEY)?;
    let open = |k: &str| p.vault(k, &keychain::get, home);
    let there = open("")?.exists()?;
    let key = match (typed, &mine) {
        (Some(t), _) => key::read(t)?,
        (None, Some(k)) => k.clone(),
        (None, None) if there => {
            *WAITING.lock().unwrap() = Some(p);
            return Ok(json!({ "needsKey": true }));
        }
        (None, None) => {
            let k = key::new()?;
            keychain::put(KEY, &k)?;
            k
        }
    };
    if there {
        // The key must fit, or the daily run would fail every day.
        if open(&key)?.days().is_err() {
            if typed.is_some() {
                return fail("This recovery key does not open the vault.");
            }
            *WAITING.lock().unwrap() = Some(p);
            return Ok(json!({ "needsKey": true }));
        }
        if mine.is_some_and(|m| m != key) {
            return fail(
                "This vault has another key than your other places. Choose an empty folder.",
            );
        }
        keychain::put(KEY, &key)?;
        // Only a key that came from the person proves that it is kept somewhere.
        set.key_noted |= typed.is_some();
    } else {
        open(&key)?.create()?;
    }
    set.places.push(p);
    set.keep(home)?;
    Ok(json!({ "there": there }))
}

/// Signs in through GitHub's own tool; it is fetched when it is missing.
fn github_asks(home: &Path, rights: &[&str]) -> Result<String> {
    let gh = match gh::find(home) {
        Some(g) => g,
        None => gh::fetch(home)?,
    };
    let say = |c: &str| {
        send(
            "code",
            &json!({ "code": c, "page": "https://github.com/login/device" }),
        )
    };
    gh.sign_in(home, rights, &LEAVE, &say)
}

/// Takes another GitHub account in as the second copy.
fn second(home: &Path, token: &str) -> Result<Value> {
    let hub = github::GitHub::new(Some(token.into()), &STOP);
    let login = text(&hub.me()?, "login");
    if !github::plain(&login) {
        return fail("GitHub did not say whose sign-in this is.");
    }
    let mut set = Settings::read(home)?;
    if set
        .accounts
        .iter()
        .all(|a| a.login.eq_ignore_ascii_case(&login))
    {
        return fail(format!(
            "{login} is the account that is backed up. In your browser, sign in to your other GitHub account first, then try again."
        ));
    }
    let rights = hub.rights()?;
    let has = |r: &str| rights.iter().any(|x| x == r);
    if !rights.is_empty() && !(has("repo") && has("workflow")) {
        return Ok(json!({ "needsRights": login }));
    }
    let twin = Twin {
        login,
        ..Default::default()
    };
    keychain::put(&format!("twin:{}", twin.login), token)?;
    set.twin = Some(twin);
    set.keep(home)?;
    everything(home)
}

/// Asks in the browser and gives the lasting token.
fn google_asks(c: &google::Client) -> Result<String> {
    let door = Door::open(c)?;
    visit(&door.page);
    door.wait(c, Duration::from_secs(600), &LEAVE)
}

/// Opens the vault that waits for its key with the first of these that fits.
fn open_with(home: &Path, keys: &[String]) -> Result<Value> {
    let Some(p) = WAITING.lock().unwrap().clone() else {
        return fail("Choose the place again.");
    };
    let mut why =
        Error("There is no TwinGit key in this picture. In the export, choose TwinGit.".into());
    for k in keys {
        match settle(home, p.clone(), Some(k)) {
            Err(e) => why = e,
            r => return r,
        }
    }
    Err(why)
}

fn command(v: &Value) -> Result<Value> {
    let home = home();
    let change = |f: &dyn Fn(&mut Settings)| -> Result<Value> {
        let mut s = Settings::read(&home)?;
        f(&mut s);
        s.keep(&home)?;
        everything(&home)
    };
    match v["cmd"].as_str().unwrap_or("") {
        "state" => everything(&home),

        // Accounts
        "map" => crate::story::map(&home, &Settings::read(&home)?),
        "commits" => crate::story::commits(
            &home,
            &Settings::read(&home)?,
            v["repo"].as_u64().unwrap_or(0),
        ),
        "gh" => {
            let gh = gh::find(&home);
            Ok(json!({ "found": gh.is_some(),
                "accounts": gh.map(|g| g.accounts()).unwrap_or_default() }))
        }
        // Their public profile pictures, for the choice at the start.
        "gh-faces" => Ok(gh::find(&home)
            .map(|g| g.accounts())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|l| {
                let f = crate::github::face(&format!("https://github.com/{l}.png?size=96"))?;
                let f = base64::engine::general_purpose::STANDARD.encode(f);
                Some((l, json!(f)))
            })
            .collect::<serde_json::Map<_, _>>()
            .into()),
        "gh-use" => {
            let gh = gh::find(&home).ok_or(Error("gh is not on this Mac.".into()))?;
            for login in v["logins"].as_array().into_iter().flatten() {
                welcome(&home, &gh.token(login.as_str().unwrap_or(""))?)?;
            }
            everything(&home)
        }
        "signin" => {
            let Some(c) = signin::client() else {
                return welcome(&home, &github_asks(&home, &[])?);
            };
            let code = signin::begin(signin::SITE, c)?;
            send("code", &json!(code));
            let (mut every, end) = (code.every, now() + code.ends as i64);
            while now() < end {
                for _ in 0..every * 10 {
                    if LEAVE.load(SeqCst) {
                        return fail("Stopped.");
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                match signin::ask(signin::SITE, c, &code.secret)? {
                    Answer::Token(t) => return welcome(&home, &t),
                    Answer::Slower(s) => every = s,
                    Answer::Wait => {}
                }
            }
            fail("The code is too old. Start again.")
        }
        "token" => welcome(&home, &text(v, "token")),
        "leave" => Ok(Value::Null),
        "account" => change(&|s| {
            for a in s.accounts.iter_mut().filter(|a| a.login == v["login"]) {
                match v["what"].as_str() {
                    Some("forks") => a.forks = v["on"] == true,
                    Some("invited") => a.invited = v["on"] == true,
                    Some("lost") => a.lost = v["on"] == true,
                    _ => {}
                }
            }
        }),
        "skip" => change(&|s| {
            let id = v["repo"].as_u64().unwrap_or(0);
            for a in s.accounts.iter_mut().filter(|a| a.login == v["login"]) {
                a.skip.retain(|r| *r != id);
                if v["on"] == false {
                    a.skip.push(id);
                }
            }
        }),
        "forget-account" => {
            keychain::remove(&format!("github:{}", text(v, "login")))?;
            change(&|s| s.accounts.retain(|a| a.login != v["login"]))
        }

        // Places
        "folder" => {
            let Some(p) = choose(
                "Keep it here",
                "Choose a disk or a folder. TwinGit makes a folder of its own in it.",
            ) else {
                return Ok(Value::Null);
            };
            // A vault chosen itself, or the folder it lies in.
            let own = p.join("config").exists() && p.join("keys").exists();
            settle(
                &home,
                Place::Folder {
                    path: if own { p } else { p.join("TwinGit vault") },
                },
                None,
            )
        }
        "drive" => {
            let Some(c) = google::client() else {
                return fail("This build has no Google sign-in.");
            };
            let lasting = google_asks(&c)?;
            let login = || Login::new(c.clone(), &lasting);
            let (email, _, _) = drive::Drive::about(drive::API, login())?;
            keychain::put(&format!("google:{email}"), &lasting)?;
            let known = Settings::read(&home)?
                .places
                .iter()
                .any(|p| matches!(p, Place::Drive { email: e, .. } if *e == email));
            if known {
                // Signed in again: the place is there already.
                return Ok(json!({ "again": true }));
            }
            let root = match drive::Drive::vaults(drive::API, login())?
                .into_iter()
                .next()
            {
                Some((id, _)) => id,
                None => drive::Drive::found(drive::API, login(), "TwinGit vault")?,
            };
            settle(&home, Place::Drive { email, root }, None)
        }
        "join" => {
            let Some(p) = WAITING.lock().unwrap().clone() else {
                return fail("Choose the place again.");
            };
            settle(&home, p, Some(&text(v, "key")))
        }
        "join-phone" => {
            let spot = ["x", "y", "w", "h"].map(|k| v[k].as_f64().unwrap_or(0.0));
            let page = |_| WEB.with_borrow(|w| w.clone().map(|w| w.into_super()));
            let keys = camera::scan(page, spot, &LEAVE, |s| {
                Some(phone::keys(s)).filter(|k| !k.is_empty())
            })?;
            open_with(&home, &keys)
        }
        "join-photo" => {
            let Some(p) = choose_photo() else {
                return Ok(Value::Null);
            };
            let keys: Vec<_> = camera::read(&p)?
                .iter()
                .flat_map(|s| phone::keys(s))
                .collect();
            open_with(&home, &keys)
        }
        "twin" => {
            let gh = gh::find(&home).ok_or(Error("gh is not on this Mac.".into()))?;
            second(&home, &gh.token(&text(v, "login"))?)
        }
        "twin-signin" => second(&home, &github_asks(&home, &["workflow"])?),
        "forget-twin" => {
            if let Some(t) = Settings::read(&home)?.twin {
                keychain::remove(&format!("twin:{}", t.login))?;
            }
            change(&|s| s.twin = None)
        }
        "forget-place" => change(&|s| s.places.retain(|p| v["place"] != p.id())),

        // The key
        "key" => Ok(json!(keychain::get(KEY)?)),
        "key-picture" => {
            let k = keychain::get(KEY)?.ok_or(Error("There is no recovery key yet.".into()))?;
            let (size, path) = phone::picture(&k)?;
            Ok(json!({ "size": size, "path": path }))
        }
        "key-digits" => {
            let k = keychain::get(KEY)?.ok_or(Error("There is no recovery key yet.".into()))?;
            if !phone::fits(&k, &text(v, "digits"), now().max(0) as u64)? {
                return fail("Not these digits. Type the newest ones from the phone.");
            }
            change(&|s| s.key_noted = true)
        }
        "key-file" => {
            let k = keychain::get(KEY)?.ok_or(Error("There is no recovery key yet.".into()))?;
            match save_as(
                "TwinGit recovery key.txt",
                "Keep it away from the disk with the backup.",
            ) {
                None => everything(&home),
                Some(p) => {
                    let set = Settings::read(&home)?;
                    key::write(&p, &k, &set.places)?;
                    change(&|s| s.key_noted = true)
                }
            }
        }
        "key-noted" => {
            let k = keychain::get(KEY)?.ok_or(Error("There is no recovery key yet.".into()))?;
            let last = key::read(&format!("{}{}", &k[..k.len() - 4], text(v, "last")));
            if last.as_deref() != Ok(k.as_str()) {
                return fail("These are not the last four letters.");
            }
            change(&|s| s.key_noted = true)
        }

        // This Mac
        "project-folder" => match choose("Look here", "Choose the folder with your projects.") {
            None => everything(&home),
            Some(p) => change(&|s| {
                if !s.folders.contains(&p) {
                    s.folders.push(p.clone());
                }
            }),
        },
        "need" => {
            let (need, free) = crate::run::need(&home, &keychain::get, &AtomicBool::new(false))?;
            Ok(json!({ "need": need, "free": free }))
        }
        "shelf" => match choose(
            "Keep them here",
            "Choose a disk for the working copies. They are not encrypted, so choose one that is yours.",
        ) {
            None => everything(&home),
            Some(p) => {
                crate::run::move_shelf(&home, &p.join("TwinGit working copies"))?;
                everything(&home)
            }
        },
        "forget-folder" => change(&|s| {
            s.folders
                .retain(|p| v["path"] != p.to_string_lossy().as_ref())
        }),

        // Runs
        "run" => {
            if RUNNING.swap(true, SeqCst) {
                return fail("A backup is already running.");
            }
            STOP.store(false, SeqCst);
            let r = if crate::run::busy(&home) {
                // macOS has started one: show that one.
                crate::run::follow(&home, &STOP, &|s| send("step", &s));
                Ok(())
            } else {
                round(&home, &keychain::get, &STOP, &|s| send("step", &json!(s))).map(|_| ())
            };
            RUNNING.store(false, SeqCst);
            r?;
            everything(&home)
        }
        "stop" => {
            STOP.store(true, SeqCst);
            Ok(Value::Null)
        }
        "daily" => {
            daily::set(v["on"] == true)?;
            change(&|s| s.daily = v["on"] == true)
        }

        "when" => {
            let when: Schedule = serde_json::from_value(v["when"].clone())?;
            change(&|s| s.when = when.clone().tidy())
        }

        // Bringing back
        "days" => {
            let set = Settings::read(&home)?;
            Ok(json!(vault(&home, &set, &text(v, "place"))?.days()?))
        }
        "restore" => {
            let set = Settings::read(&home)?;
            let vault = vault(&home, &set, &text(v, "place"))?;
            let day = match text(v, "day") {
                d if d.is_empty() => {
                    let last = vault.days()?.into_iter().rfind(|d| d.label == GITHUB);
                    last.ok_or(Error("There is nothing in this vault yet.".into()))?
                        .id
                }
                d => d,
            };
            let Some(to) = choose(
                "Bring it back here",
                "Choose where the restored files go. Nothing there is changed.",
            ) else {
                return Ok(Value::Null);
            };
            let part = text(v, "part");
            let name = part
                .rsplit('/')
                .next()
                .filter(|n| !n.is_empty())
                .unwrap_or("Everything")
                .to_string();
            let to = free(&to, &format!("{name} from TwinGit"));
            vault.restore(&day, &part, &to)?;
            if v["work"] == true && to.join("code.git").exists() {
                // A folder to work in, not only the bare copy.
                let o = std::process::Command::new("/usr/bin/git")
                    .args(["clone", "-q", "--"])
                    .args([to.join("code.git"), to.join(&name)])
                    .output()?;
                if !o.status.success() {
                    return fail("The files are back, but git could not open them.");
                }
            }
            let _ = std::process::Command::new("/usr/bin/open")
                .arg("-R")
                .arg(&to)
                .status();
            Ok(json!({ "to": to }))
        }
        "open" => {
            let url = text(v, "url");
            const PAGES: [&str; 5] = [
                "https://github.com/",
                "https://support.github.com/",
                "https://docs.github.com/",
                "https://sachinsharma.dev",
                "https://restic.net",
            ];
            if PAGES.iter().any(|p| url.starts_with(p)) {
                visit(&url);
            }
            Ok(Value::Null)
        }
        "tools" => {
            std::process::Command::new("/usr/bin/xcode-select")
                .arg("--install")
                .status()?;
            Ok(Value::Null)
        }
        _ => fail("Unknown command."),
    }
}

fn vault(home: &Path, set: &Settings, id: &str) -> Result<Vault> {
    let key = keychain::get(KEY)?.ok_or(Error("There is no recovery key yet.".into()))?;
    let p = set.places.iter().find(|p| id.is_empty() || p.id() == id);
    p.ok_or(Error("There is no such place.".into()))?
        .vault(&key, &keychain::get, home)
}

/// A name that is not taken.
fn free(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|n| dir.join(format!("{name} {n}")))
        .find(|p| !p.exists())
        .unwrap()
}

pub fn run() {
    let mtm = MainThreadMarker::new().expect("starts on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    let shots = cfg!(debug_assertions) && std::env::var_os("TWINGIT_SHOTS").is_some();
    // A test window never comes to the front and never takes typing.
    app.setActivationPolicy(if shots {
        NSApplicationActivationPolicy::Prohibited
    } else {
        NSApplicationActivationPolicy::Regular
    });
    let bridge: Retained<Bridge> = unsafe { msg_send![Bridge::alloc(mtm), init] };
    app.setDelegate(Some(ProtocolObject::from_ref(&*bridge)));
    menus(&app, mtm);
    let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(1180., 780.));
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            frame,
            NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::Miniaturizable
                | NSWindowStyleMask::Resizable
                | NSWindowStyleMask::FullSizeContentView,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitle(&NSString::from_str("TwinGit"));
    window.setTitlebarAppearsTransparent(true);
    window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
    // An empty toolbar makes the title bar as high as our own top line, so
    // that the three buttons stand in one line with the name.
    window.setToolbar(Some(&NSToolbar::new(mtm)));
    window.setToolbarStyle(NSWindowToolbarStyle::Unified);
    window.setMinSize(NSSize::new(960., 660.));
    let config = unsafe { WKWebViewConfiguration::new(mtm) };
    unsafe {
        config.userContentController().addScriptMessageHandler_name(
            ProtocolObject::from_ref(&*bridge),
            &NSString::from_str("twingit"),
        );
        config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
    }
    let web =
        unsafe { WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &config) };
    unsafe { web.loadHTMLString_baseURL(&NSString::from_str(&page()), None) };
    window.setContentView(Some(&web));
    // An empty native strip where the title bar is, so it always moves the window.
    let strip = NSView::initWithFrame(
        NSView::alloc(mtm),
        NSRect::new(NSPoint::new(0., 0.), NSSize::new(frame.size.width, 28.)),
    );
    strip.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewMaxYMargin,
    );
    web.addSubview(&strip);
    WEB.with_borrow_mut(|w| *w = Some(web));
    #[cfg(debug_assertions)]
    if shots {
        pictures(&window);
        return app.run();
    }
    window.center();
    window.setFrameAutosaveName(&NSString::from_str("main"));
    window.makeKeyAndOrderFront(None);
    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);
    app.run();
}

fn menus(app: &NSApplication, mtm: MainThreadMarker) {
    let bar = NSMenu::new(mtm);
    for (title, items) in [
        (
            "TwinGit",
            vec![
                ("Hide TwinGit", sel!(hide:), "h"),
                ("Quit TwinGit", sel!(terminate:), "q"),
            ],
        ),
        (
            "Edit",
            vec![
                ("Cut", sel!(cut:), "x"),
                ("Copy", sel!(copy:), "c"),
                ("Paste", sel!(paste:), "v"),
                ("Select All", sel!(selectAll:), "a"),
            ],
        ),
        (
            "Window",
            vec![
                ("Minimize", sel!(performMiniaturize:), "m"),
                ("Close", sel!(performClose:), "w"),
            ],
        ),
    ] {
        let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(title));
        for (name, action, key) in items {
            unsafe {
                menu.addItemWithTitle_action_keyEquivalent(
                    &NSString::from_str(name),
                    Some(action),
                    &NSString::from_str(key),
                )
            };
        }
        let holder = NSMenuItem::new(mtm);
        holder.setSubmenu(Some(&menu));
        bar.addItem(&holder);
    }
    app.setMainMenu(Some(&bar));
}

/// Development only: `TWINGIT_SHOTS="name=javascript;;…"` runs each step in
/// an unseen window and saves a picture into `TWINGIT_SHOT_DIR`.
#[cfg(debug_assertions)]
fn pictures(window: &NSWindow) {
    let (steps, dir) = (
        std::env::var("TWINGIT_SHOTS").unwrap(),
        std::env::var("TWINGIT_SHOT_DIR").unwrap(),
    );
    window.setIgnoresMouseEvents(true);
    window.setAlphaValue(0.);
    window.setFrameOrigin(NSPoint::new(-20000., -20000.));
    let look = if std::env::var_os("TWINGIT_LIGHT").is_some() {
        unsafe { NSAppearanceNameAqua }
    } else {
        unsafe { NSAppearanceNameDarkAqua }
    };
    window.setAppearance(NSAppearance::appearanceNamed(look).as_deref());
    // Where the close button stands: the page's top line is 52 high.
    if let Some(b) = window.standardWindowButton(NSWindowButton::CloseButton) {
        let f = b.convertRect_toView(b.bounds(), None);
        let y = window.frame().size.height - f.origin.y - f.size.height / 2.0;
        eprintln!(
            "close button: middle at {y} from the top, starts at {}",
            f.origin.x
        );
    }
    window.orderBack(None);
    WEB.with_borrow(|w| unsafe {
        let _: () = msg_send![w.as_ref().unwrap(), _setWindowOcclusionDetectionEnabled: false];
    });
    let window = window as *const NSWindow as usize;
    let _ = window;
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1500));
        for step in steps.split(";;") {
            let (name, js) = step.split_once('=').unwrap_or((step, ""));
            let (js, file) = (js.to_string(), format!("{dir}/{name}.png"));
            dispatch2::DispatchQueue::main().exec_async(move || {
                WEB.with_borrow(|w| unsafe {
                    w.as_ref()
                        .unwrap()
                        .evaluateJavaScript_completionHandler(&NSString::from_str(&js), None)
                });
            });
            std::thread::sleep(Duration::from_millis(900));
            let (tx, rx) = std::sync::mpsc::channel();
            dispatch2::DispatchQueue::main().exec_async(move || {
                let save = block2::RcBlock::new(move |image: *mut NSImage, _: *mut NSError| {
                    let tiff = unsafe { image.as_ref() }.and_then(|i| i.TIFFRepresentation());
                    let rep = tiff.and_then(|t| NSBitmapImageRep::imageRepWithData(&t));
                    let png = rep.and_then(|r| unsafe {
                        r.representationUsingType_properties(
                            NSBitmapImageFileType::PNG,
                            &NSDictionary::new(),
                        )
                    });
                    if let Some(p) = png {
                        let _ = std::fs::write(&file, p.to_vec());
                    }
                    let _ = tx.send(());
                });
                WEB.with_borrow(|w| unsafe {
                    w.as_ref()
                        .unwrap()
                        .takeSnapshotWithConfiguration_completionHandler(None, &save)
                });
            });
            let _ = rx.recv_timeout(Duration::from_secs(5));
        }
        std::process::exit(0);
    });
}
