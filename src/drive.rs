//! Google Drive as the place of a vault.
//!
//! Drive is slow with many small files, so there are none: the engine packs
//! everything into large pieces, and one list of the vault's files, read once
//! per run, replaces a question for each. The folders are restic's own, so a
//! downloaded copy opens with restic.

use crate::error::fail;
use crate::github::{agent, offline};
use crate::google::{Login, SIGN_IN};
use crate::{Error, Result};
use bytes::Bytes;
use rustic_core::{
    BytesList, ErrorKind, FileType, Id, ReadBackend, RusticError, RusticResult, WriteBackend,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use ureq::http::Response;
use ureq::{Agent, Body};

pub const API: &str = "https://www.googleapis.com";
pub const FULL: &str = "This Google Drive is full.";
const FOLDER: &str = "application/vnd.google-apps.folder";
/// Google wants pieces of a multiple of 256 KB.
const PIECE: usize = 16 << 20;

pub struct Drive {
    base: String,
    login: Login,
    agent: Agent,
    /// The vault's own folder in the Drive.
    root: String,
    /// The first wait after a refusal; doubles.
    pub wait: Duration,
    files: Mutex<Option<HashMap<Key, (String, u32)>>>,
    folders: Mutex<HashMap<String, String>>,
}

impl std::fmt::Debug for Drive {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Drive({})", self.root)
    }
}

/// Kind and name of a file.
type Key = (u8, Id);

fn key(t: FileType, id: &Id) -> Key {
    (
        t as u8,
        if t == FileType::Config {
            Id::default()
        } else {
            *id
        },
    )
}

enum Send<'a> {
    Get(Option<(u32, u32)>),
    Json(&'a str, &'a Value),
    /// A piece of a file: where it starts and how long the whole is.
    Piece(&'a [u8], usize, usize),
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Drive {
    pub fn new(base: &str, login: Login, root: &str) -> Self {
        Drive {
            base: base.into(),
            login,
            agent: agent(),
            root: root.into(),
            wait: Duration::from_secs(1),
            files: Mutex::default(),
            folders: Mutex::default(),
        }
    }

    /// The vaults that are already in this Drive: id and name.
    pub fn vaults(base: &str, login: Login) -> Result<Vec<(String, String)>> {
        let d = Self::new(base, login, "");
        let q = "trashed=false and appProperties has { key='twingit' and value='vault' }";
        let mut all = vec![];
        d.list(q, |v| all.push((text(v, "id"), text(v, "name"))))?;
        Ok(all)
    }

    /// Makes the folder of a new vault and gives its id.
    pub fn found(base: &str, login: Login, name: &str) -> Result<String> {
        Self::new(base, login, "").folder(name, "root", Some("vault"))
    }

    /// Who owns the Drive, and how much of it is used: (address, used, all).
    pub fn about(base: &str, login: Login) -> Result<(String, u64, Option<u64>)> {
        let v = Self::new(base, login, "").json(
            "GET",
            "drive/v3/about?fields=user(emailAddress),storageQuota(limit,usage)",
            None,
        )?;
        let n = |k: &str| v["storageQuota"][k].as_str().and_then(|s| s.parse().ok());
        Ok((
            text(&v["user"], "emailAddress"),
            n("usage").unwrap_or(0),
            n("limit"),
        ))
    }

    fn send(&self, url: &str, what: &Send) -> Result<Response<Body>> {
        let mut turn = 0;
        loop {
            let bearer = format!("Bearer {}", self.login.token()?);
            let a = match what {
                Send::Get(None) => self.agent.get(url).header("Authorization", &bearer).call(),
                Send::Get(Some((from, len))) => {
                    let r = format!("bytes={from}-{}", from + len - 1);
                    self.agent
                        .get(url)
                        .header("Authorization", &bearer)
                        .header("Range", r)
                        .call()
                }
                Send::Json(way, v) => {
                    let q = if *way == "PATCH" {
                        self.agent.patch(url)
                    } else {
                        self.agent.post(url)
                    };
                    q.header("Authorization", &bearer).send_json(v)
                }
                Send::Piece(b, from, all) => {
                    let r = match b.len() {
                        0 => format!("bytes */{all}"),
                        n => format!("bytes {from}-{}/{all}", from + n - 1),
                    };
                    // 308 means "go on" here, not "look elsewhere".
                    let q = self.agent.put(url).config().max_redirects(0).build();
                    q.header("Authorization", &bearer)
                        .header("Content-Range", r)
                        .send(*b)
                }
            };
            let last = turn >= 6;
            let error = match a {
                Err(e) => match what {
                    // How much arrived is not known: the caller asks.
                    Send::Piece(b, ..) if !b.is_empty() => return Err(offline(e)),
                    _ if last => return Err(offline(e)),
                    _ => None,
                },
                Ok(a) => match a.status().as_u16() {
                    200..=299 | 308 => return Ok(a),
                    c => {
                        let v: Value = a.into_body().read_json().unwrap_or_default();
                        let why = v["error"]["errors"][0]["reason"]
                            .as_str()
                            .unwrap_or("")
                            .to_string();
                        Some((c, why))
                    }
                },
            };
            match error.as_ref().map(|(c, why)| (*c, why.as_str())) {
                Some((401, _)) if turn == 0 => self.login.forget(),
                Some((401, _)) => return fail(SIGN_IN),
                Some((403, "storageQuotaExceeded")) => return fail(FULL),
                Some((403, "dailyLimitExceeded" | "uploadLimitExceeded")) => {
                    return fail(
                        "Google takes no more today (750 GB a day). The rest follows tomorrow.",
                    )
                }
                Some((403, "userRateLimitExceeded" | "rateLimitExceeded"))
                | Some((429 | 500..=599, _))
                | None
                    if !last => {}
                Some((404, _)) => return fail("Not found in this Google Drive."),
                Some((c, why)) => {
                    return fail(format!("Google Drive has a problem (error {c} {why})."))
                }
                None => return fail("No connection to Google Drive."),
            }
            std::thread::sleep(self.wait * (1 << turn));
            turn += 1;
        }
    }

    fn json(&self, way: &str, path: &str, body: Option<&Value>) -> Result<Value> {
        let what = body.map_or(Send::Get(None), |b| Send::Json(way, b));
        let a = self.send(&format!("{}/{path}", self.base), &what)?;
        a.into_body()
            .into_with_config()
            .limit(50 << 20)
            .read_json()
            .map_err(offline)
    }

    fn list(&self, q: &str, mut each: impl FnMut(&Value)) -> Result<()> {
        let q: String = q
            .bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() {
                    (b as char).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect();
        let mut next = String::new();
        loop {
            let v = self.json("GET", &format!("drive/v3/files?q={q}&pageSize=1000&spaces=drive&fields=nextPageToken,incompleteSearch,files(id,name,size,mimeType,appProperties){next}"), None)?;
            if v["incompleteSearch"] == true {
                return fail("Google Drive gave only a part of the list. Try again later.");
            }
            v["files"]
                .as_array()
                .into_iter()
                .flatten()
                .for_each(&mut each);
            match v["nextPageToken"].as_str() {
                Some(t) => next = format!("&pageToken={t}"),
                None => return Ok(()),
            }
        }
    }

    fn folder(&self, name: &str, parent: &str, kind: Option<&str>) -> Result<String> {
        let tag = kind.map_or(
            json!({ "twingit": "folder", "vault": self.root }),
            |k| json!({ "twingit": k }),
        );
        let body =
            json!({ "name": name, "mimeType": FOLDER, "parents": [parent], "appProperties": tag });
        let v = self.json("POST", "drive/v3/files?fields=id", Some(&body))?;
        v["id"]
            .as_str()
            .map(Into::into)
            .ok_or(Error("Google Drive made no folder.".into()))
    }

    /// Reads the list of all files once.
    fn load(&self) -> Result<()> {
        // Held to the end: a second thread waits instead of reading it again.
        let mut files = lock(&self.files);
        if files.is_some() {
            return Ok(());
        }
        // Without its folder the vault is not empty but away.
        let at = self.json(
            "GET",
            &format!("drive/v3/files/{}?fields=id,trashed", self.root),
            None,
        );
        match at {
            Ok(v) if v["trashed"] == true => {
                return fail("The vault is in the trash of this Google Drive. Put it back there.")
            }
            Err(e) if e.0.starts_with("Not found") => {
                return fail("The vault is no longer in this Google Drive.")
            }
            r => r?,
        };
        let (mut all, mut folders) = (HashMap::new(), HashMap::new());
        let q = format!(
            "trashed=false and appProperties has {{ key='vault' and value='{}' }}",
            self.root
        );
        self.list(&q, |v| {
            let (id, name) = (text(v, "id"), text(v, "name"));
            if v["mimeType"] == FOLDER {
                let path = if name.len() == 2 {
                    format!("data/{name}")
                } else {
                    name
                };
                folders.insert(path, id);
            } else if let Some(k) = known(&text(&v["appProperties"], "twingit"), &name) {
                let size = v["size"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0);
                all.insert(k, (id, size));
            }
        })?;
        *lock(&self.folders) = folders;
        *files = Some(all);
        Ok(())
    }

    fn at(&self, t: FileType, id: &Id) -> Result<String> {
        self.load()?;
        let k = key(t, id);
        let f = lock(&self.files);
        f.as_ref()
            .and_then(|f| f.get(&k))
            .map(|f| f.0.clone())
            .ok_or(Error(
                "A file of the vault is missing in Google Drive.".into(),
            ))
    }

    fn home(&self, t: FileType, name: &str) -> Result<String> {
        if t == FileType::Config {
            return Ok(self.root.clone());
        }
        // Held while making one: two threads would make two of the same name.
        let mut all = lock(&self.folders);
        let mut get = |path: &str, name: &str, parent: &str| -> Result<String> {
            if let Some(f) = all.get(path) {
                return Ok(f.clone());
            }
            let f = self.folder(name, parent, None)?;
            all.insert(path.into(), f.clone());
            Ok(f)
        };
        let top = get(t.dirname(), t.dirname(), &self.root)?;
        if t != FileType::Pack {
            return Ok(top);
        }
        get(&format!("data/{}", &name[..2]), &name[..2], &top)
    }

    fn upload(&self, t: FileType, id: &Id, all: &[u8]) -> Result<()> {
        self.load()?;
        let name = if t == FileType::Config {
            "config".to_string()
        } else {
            id.to_hex().as_str().to_string()
        };
        let body = json!({
            "name": name, "parents": [self.home(t, &name)?],
            "appProperties": { "twingit": t.dirname(), "vault": self.root },
        });
        let done = self.put(&body, all)?;
        // The name of a file is the checksum of its content.
        let sum = done["sha256Checksum"].as_str();
        if t != FileType::Config && sum.is_some_and(|s| s != name) {
            return fail("A file arrived damaged in Google Drive.");
        }
        let k = key(t, id);
        if let Some(f) = lock(&self.files).as_mut() {
            f.insert(k, (text(&done, "id"), all.len() as u32));
        }
        Ok(())
    }

    /// Sends one file, going on where it was cut off, and gives Google's answer.
    fn put(&self, body: &Value, all: &[u8]) -> Result<Value> {
        let url = format!(
            "{}/upload/drive/v3/files?uploadType=resumable&fields=id,sha256Checksum",
            self.base
        );
        let a = self.send(&url, &Send::Json("POST", body))?;
        let to = a
            .headers()
            .get("location")
            .and_then(|l| l.to_str().ok())
            .unwrap_or("")
            .to_string();
        if !to.starts_with(&format!("{}/", self.base)) {
            return fail("Google Drive gave no address for the upload.");
        }
        let (mut from, mut faults) = (0, 0);
        loop {
            let end = (from + PIECE).min(all.len());
            let a = match self.send(&to, &Send::Piece(&all[from..end], from, all.len())) {
                Ok(a) => a,
                // Cut off: ask how much arrived and go on from there.
                Err(e) if faults < 5 => {
                    if e.0 == FULL || e.0 == SIGN_IN {
                        return Err(e);
                    }
                    faults += 1;
                    std::thread::sleep(self.wait * (1 << faults));
                    self.send(&to, &Send::Piece(&[], 0, all.len()))?
                }
                Err(e) => return Err(e),
            };
            if a.status().as_u16() != 308 {
                SENT.fetch_add((all.len() - from) as u64, Ordering::Relaxed);
                return a.into_body().read_json().map_err(offline);
            }
            let got = a
                .headers()
                .get("range")
                .and_then(|r| r.to_str().ok()?.rsplit('-').next()?.parse::<usize>().ok());
            let next = got.map_or(0, |n| n + 1).min(all.len());
            SENT.fetch_add(next.saturating_sub(from) as u64, Ordering::Relaxed);
            from = next;
        }
    }

    fn download(&self, t: FileType, id: &Id, part: Option<(u32, u32)>) -> Result<Bytes> {
        let url = format!("{}/drive/v3/files/{}?alt=media", self.base, self.at(t, id)?);
        for turn in 0.. {
            let a = self.send(&url, &Send::Get(part))?;
            // A server that ignores the range sends everything.
            let whole = part.is_some() && a.status().as_u16() == 200;
            match a
                .into_body()
                .into_with_config()
                .limit(5 << 30)
                .read_to_vec()
            {
                Ok(b) => {
                    let b = Bytes::from(b);
                    let Some((from, len)) = part else {
                        return Ok(b);
                    };
                    let from = if whole { from as usize } else { 0 };
                    if b.len() >= from + len as usize {
                        return Ok(b.slice(from..from + len as usize));
                    }
                    return fail("A file in Google Drive is too short.");
                }
                Err(e) if turn >= 4 => return Err(offline(e)),
                Err(_) => std::thread::sleep(self.wait * (1 << turn)),
            }
        }
        unreachable!()
    }
}

fn text(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").into()
}

fn known(kind: &str, name: &str) -> Option<Key> {
    let t = [
        FileType::Config,
        FileType::Index,
        FileType::Key,
        FileType::Snapshot,
        FileType::Pack,
    ]
    .into_iter()
    .find(|t| t.dirname() == kind)?;
    if t == FileType::Config {
        return Some(key(t, &Id::default()));
    }
    Some(key(t, &name.parse().ok()?))
}

fn up(e: Error) -> Box<RusticError> {
    RusticError::new(ErrorKind::Backend, e.0)
}

impl ReadBackend for Drive {
    fn location(&self) -> String {
        "Google Drive".into()
    }
    fn warmup_path(&self, _: FileType, id: &Id) -> String {
        id.to_hex().as_str().into()
    }
    fn list_with_size(&self, t: FileType) -> RusticResult<Vec<(Id, u32)>> {
        self.load().map_err(up)?;
        let f = lock(&self.files);
        Ok(f.iter()
            .flatten()
            .filter(|((k, _), _)| *k == t as u8)
            .map(|((_, id), (_, n))| (*id, *n))
            .collect())
    }
    fn read_full(&self, t: FileType, id: &Id) -> RusticResult<Bytes> {
        self.download(t, id, None).map_err(up)
    }
    fn read_partial(
        &self,
        t: FileType,
        id: &Id,
        _: bool,
        from: u32,
        len: u32,
    ) -> RusticResult<Bytes> {
        self.download(t, id, Some((from, len))).map_err(up)
    }
}

/// Bytes that went up since the start, for the person who waits.
pub static SENT: AtomicU64 = AtomicU64::new(0);

impl WriteBackend for Drive {
    fn write_bytes(&self, t: FileType, id: &Id, _: bool, content: BytesList) -> RusticResult<()> {
        self.upload(t, id, &content.slice().concat()).map_err(up)
    }
    /// Into Drive's trash, where it stays for 30 days.
    fn remove(&self, t: FileType, id: &Id, _: bool) -> RusticResult<()> {
        let go = || -> Result<()> {
            let path = format!("drive/v3/files/{}?fields=id", self.at(t, id)?);
            self.json("PATCH", &path, Some(&json!({ "trashed": true })))?;
            if let Some(f) = lock(&self.files).as_mut() {
                f.remove(&key(t, id));
            }
            Ok(())
        };
        go().map_err(up)
    }
}
