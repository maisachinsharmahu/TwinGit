//! Signing in to Google: the browser asks, the answer comes back to this Mac
//! on 127.0.0.1, protected by PKCE. Only the narrow right is asked for: the
//! app sees the files it made and nothing else in the Drive.

use crate::error::fail;
use crate::github::{agent, offline};
use crate::{Error, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const RIGHTS: &str = "https://www.googleapis.com/auth/drive.file";
pub const SIGN_IN: &str = "Google no longer accepts this sign-in. Sign in again.";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Client {
    pub id: String,
    /// Google gives one to desktop apps too and says itself that it is no secret.
    pub secret: String,
    pub token_url: String,
}

/// Ours, put in while building. Empty in a build from the source.
pub fn client() -> Option<Client> {
    let id = option_env!("TWINGIT_GOOGLE_CLIENT_ID").filter(|s| !s.is_empty())?;
    Some(Client {
        id: id.into(),
        secret: option_env!("TWINGIT_GOOGLE_CLIENT_SECRET")
            .unwrap_or("")
            .into(),
        token_url: "https://oauth2.googleapis.com/token".into(),
    })
}

/// A sign-in that waits for the browser.
pub struct Door {
    listener: TcpListener,
    /// To be opened in the browser.
    pub page: String,
    back: String,
    state: String,
    proof: String,
}

fn random() -> Result<String> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|e| Error(format!("No random numbers: {e}")))?;
    Ok(URL_SAFE_NO_PAD.encode(b))
}

fn coded(s: &str) -> String {
    let safe = |b: u8| b.is_ascii_alphanumeric() || b"-._~".contains(&b);
    s.bytes()
        .map(|b| {
            if safe(b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn plain(s: &str) -> String {
    let (b, mut out, mut i) = (s.as_bytes(), vec![], 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| s.get(i + 1..i + 3)).flatten();
        match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(c) => {
                out.push(c);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl Door {
    pub fn open(c: &Client) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let back = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
        let (state, proof) = (random()?, random()?);
        let seal = URL_SAFE_NO_PAD.encode(Sha256::digest(proof.as_bytes()));
        let page = format!(
            "https://accounts.google.com/o/oauth2/v2/auth?response_type=code&access_type=offline&prompt=consent%20select_account&client_id={}&redirect_uri={}&scope={}&state={state}&code_challenge={seal}&code_challenge_method=S256",
            coded(&c.id), coded(&back), coded(RIGHTS),
        );
        Ok(Door {
            listener,
            page,
            back,
            state,
            proof,
        })
    }

    /// Waits for the person, at most `long`. Gives the token that lasts.
    pub fn wait(self, c: &Client, long: Duration, stop: &AtomicBool) -> Result<String> {
        let end = Instant::now() + long;
        let code = loop {
            if stop.load(Ordering::Relaxed) || Instant::now() > end {
                return fail("The sign-in was not finished.");
            }
            match self.listener.accept() {
                Ok((s, _)) => {
                    if let Some(answer) = self.hear(s) {
                        break answer?;
                    }
                }
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        };
        let v = token(
            c,
            &[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("redirect_uri", &self.back),
                ("code_verifier", &self.proof),
            ],
        )?;
        if !v["scope"].as_str().unwrap_or("").contains("drive.file") {
            return fail("The tick for Google Drive was not set. Sign in again and set it.");
        }
        v["refresh_token"]
            .as_str()
            .map(Into::into)
            .ok_or(Error("Google gave no lasting sign-in. Try again.".into()))
    }

    /// One visitor. Others than Google's answer, such as a browser asking for
    /// an icon, or another program on this Mac, change nothing.
    fn hear(&self, s: std::net::TcpStream) -> Option<Result<String>> {
        s.set_nonblocking(false).ok()?;
        s.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
        let mut line = String::new();
        BufReader::new(std::io::Read::take(&s, 8000))
            .read_line(&mut line)
            .ok()?;
        let ask = line
            .split(' ')
            .nth(1)?
            .split_once('?')
            .map(|(_, q)| q)
            .unwrap_or("");
        let get = |k: &str| {
            ask.split('&')
                .filter_map(|p| p.split_once('='))
                .find(|(n, _)| *n == k)
                .map(|(_, v)| plain(v))
        };
        let mine = get("state").as_deref() == Some(&self.state);
        let (say, answer) = match (mine, get("code")) {
            (true, Some(c)) => ("You are signed in. This page can be closed.", Some(Ok(c))),
            (true, None) => (
                "Nothing was connected. This page can be closed.",
                Some(fail("You said no on Google's page.")),
            ),
            _ => ("", None),
        };
        let page = format!("<!doctype html><meta charset=utf-8><title>TwinGit</title><body style='font:18px -apple-system;display:grid;place-items:center;height:90vh;color-scheme:light dark'>{say}");
        let code = if mine { "200 OK" } else { "404 Not Found" };
        let _ = write!(&s, "HTTP/1.1 {code}\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len());
        answer
    }
}

fn token(c: &Client, more: &[(&str, &str)]) -> Result<Value> {
    let mut form = vec![
        ("client_id", c.id.as_str()),
        ("client_secret", c.secret.as_str()),
    ];
    form.extend(more);
    let a = agent()
        .post(&c.token_url)
        .send_form(form)
        .map_err(offline)?;
    let code = a.status().as_u16();
    let v: Value = a.into_body().read_json().map_err(offline)?;
    match (code, v["error"].as_str()) {
        (200, _) => Ok(v),
        (_, Some("invalid_grant")) => fail(SIGN_IN),
        (_, e) => fail(format!(
            "Google did not accept the sign-in ({}).",
            e.unwrap_or("no reason given")
        )),
    }
}

/// The lasting token, and the one for this hour made from it.
pub struct Login {
    client: Client,
    lasting: String,
    hour: Mutex<Option<(String, Instant)>>,
}

impl Login {
    pub fn new(client: Client, lasting: &str) -> Self {
        Login {
            client,
            lasting: lasting.into(),
            hour: Mutex::new(None),
        }
    }

    pub fn token(&self) -> Result<String> {
        let mut h = self.hour.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((t, end)) = h.as_ref() {
            if Instant::now() < *end {
                return Ok(t.clone());
            }
        }
        let v = token(
            &self.client,
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", &self.lasting),
            ],
        )?;
        let Some(t) = v["access_token"].as_str() else {
            return fail(SIGN_IN);
        };
        let long = v["expires_in"].as_u64().unwrap_or(3600).saturating_sub(120);
        *h = Some((t.into(), Instant::now() + Duration::from_secs(long)));
        Ok(t.into())
    }

    /// Google said the token is no good, though its hour is not over.
    pub fn forget(&self) {
        *self.hour.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}
