//! Talks to GitHub the way GitHub asks for: official interface, reading only,
//! one request after another, and a pause when it says so.

use crate::error::fail;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use ureq::http::Response;
use ureq::{Agent, Body};

pub const API: &str = "https://api.github.com";
/// GitHub has closed the account. The app then shows the way out.
pub const SUSPENDED: &str = "GitHub has suspended this account.";
pub const SIGN_IN: &str = "GitHub no longer accepts this sign-in. Sign in again.";

pub struct GitHub<'a> {
    pub base: String,
    pub token: Option<String>,
    pub stop: &'a AtomicBool,
    agent: Agent,
    /// The longest pause we take when GitHub asks for one.
    pub patience: Duration,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Repo {
    pub id: u64,
    pub owner: String,
    pub name: String,
    pub private: bool,
    pub fork: bool,
    pub archived: bool,
    pub wiki: bool,
    /// KB, as GitHub counts.
    pub size: u64,
    pub url: String,
    pub about: String,
    /// The main language, as GitHub sees it.
    #[serde(default)]
    pub lang: String,
    /// When something was last pushed or set, as GitHub says it in the list.
    #[serde(default)]
    pub moved: String,
}

/// An answer: `None` means unchanged since the given mark.
pub struct Page {
    pub json: Option<Value>,
    pub mark: Option<String>,
    next: Option<String>,
}

pub fn agent() -> Agent {
    Agent::config_builder()
        .user_agent(concat!("TwinGit/", env!("CARGO_PKG_VERSION")))
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        // The token is for GitHub. Files are handed out by another host.
        .redirect_auth_headers(ureq::config::RedirectAuthHeaders::Never)
        .build()
        .into()
}

/// The picture of an account, from GitHub's own hosts only, if it is small.
pub fn face(url: &str) -> Option<Vec<u8>> {
    let ours = [
        "https://avatars.githubusercontent.com/",
        "https://github.com/",
    ];
    if !ours.iter().any(|o| url.starts_with(o)) {
        return None;
    }
    let mut r = agent().get(format!("{url}&s=96")).call().ok()?;
    let mut b = vec![];
    let read = r.body_mut().as_reader().take(1 << 20).read_to_end(&mut b);
    (read.is_ok() && r.status() == 200).then_some(b)
}

pub fn offline(e: ureq::Error) -> Error {
    match e {
        ureq::Error::HostNotFound | ureq::Error::ConnectionFailed | ureq::Error::Timeout(_) => {
            Error("No connection.".into())
        }
        e => Error(format!("The connection failed: {e}")),
    }
}

impl<'a> GitHub<'a> {
    pub fn new(token: Option<String>, stop: &'a AtomicBool) -> Self {
        let patience = Duration::from_secs(3700);
        GitHub {
            base: API.into(),
            token,
            stop,
            agent: agent(),
            patience,
        }
    }

    fn ask(&self, url: &str, accept: &str, mark: Option<&str>) -> Result<Response<Body>> {
        self.send(url, accept, mark, None)
    }

    /// Changes something. Only src/twin.rs does this.
    pub fn tell(&self, way: &str, path: &str, body: &Value) -> Result<Value> {
        let url = format!("{}/{path}", self.base);
        let a = self.send(&url, "application/vnd.github+json", None, Some((way, body)))?;
        if a.status() == 204 {
            return Ok(Value::Null);
        }
        a.into_body().read_json().map_err(offline)
    }

    /// What this sign-in may do. Empty when GitHub does not say.
    pub fn rights(&self) -> Result<Vec<String>> {
        let a = self.ask(
            &format!("{}/user", self.base),
            "application/vnd.github+json",
            None,
        )?;
        let all = a.headers().get("x-oauth-scopes");
        let all = all.and_then(|h| h.to_str().ok()).unwrap_or("");
        Ok(all
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect())
    }

    fn send(
        &self,
        url: &str,
        accept: &str,
        mark: Option<&str>,
        change: Option<(&str, &Value)>,
    ) -> Result<Response<Body>> {
        // Next pages are named by the answer. The token goes only to GitHub.
        if !url.starts_with(&format!("{}/", self.base)) {
            return fail("GitHub sent an address that is not its own.");
        }
        for turn in 0.. {
            if self.stop.load(Ordering::Relaxed) {
                return fail("Stopped.");
            }
            let mut heads = vec![
                ("Accept", accept.to_string()),
                ("X-GitHub-Api-Version", "2022-11-28".into()),
            ];
            if let Some(t) = &self.token {
                heads.push(("Authorization", format!("Bearer {t}")));
            }
            if let Some(m) = mark {
                heads.push(("If-None-Match", m.into()));
            }
            let got = match change {
                None => {
                    let q = self.agent.get(url);
                    heads.iter().fold(q, |q, (k, v)| q.header(*k, v)).call()
                }
                Some((way, body)) => {
                    let q = match way {
                        "PUT" => self.agent.put(url),
                        "PATCH" => self.agent.patch(url),
                        _ => self.agent.post(url),
                    };
                    let q = heads.iter().fold(q, |q, (k, v)| q.header(*k, v));
                    q.send_json(body)
                }
            };
            let answer = match got {
                Ok(a) => a,
                // A change may have arrived although the answer did not.
                Err(_) if turn < 2 && change.is_none() => {
                    self.wait(Duration::from_secs(2 << turn))?;
                    continue;
                }
                Err(e) => return Err(offline(e)),
            };
            let code = answer.status().as_u16();
            let number = |n: &str| answer.headers().get(n)?.to_str().ok()?.parse::<u64>().ok();
            let spent = number("x-ratelimit-remaining") == Some(0);
            let pause = match (code, number("retry-after")) {
                (403 | 429, Some(s)) => Some(s),
                (403 | 429, _) if spent => {
                    let now = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map_or(0, |d| d.as_secs());
                    Some(
                        number("x-ratelimit-reset")
                            .unwrap_or(now + 60)
                            .saturating_sub(now)
                            + 1,
                    )
                }
                (429, _) => Some(60),
                (500..=599, _) if turn < 3 && change.is_none() => Some(3 << turn),
                _ => None,
            };
            if let Some(s) = pause {
                let s = Duration::from_secs(s);
                if s > self.patience || turn > 5 {
                    return fail("GitHub asks for a pause. The rest follows with the next run.");
                }
                self.wait(s)?;
                continue;
            }
            return match code {
                200..=299 | 304 => Ok(answer),
                401 => fail(SIGN_IN),
                403 | 404 | 410 | 451 => {
                    let v: Value = answer.into_body().read_json().unwrap_or_default();
                    let text = v["message"].as_str().unwrap_or("");
                    if text.to_lowercase().contains("account was suspended") {
                        return fail(SUSPENDED);
                    }
                    fail(match code {
                        403 => format!("GitHub does not allow this: {text}"),
                        451 => "GitHub has blocked this repository for legal reasons.".into(),
                        _ => "Not found on GitHub.".to_string(),
                    })
                }
                _ => fail(format!("GitHub has a problem (error {code}).")),
            };
        }
        unreachable!()
    }

    fn wait(&self, d: Duration) -> Result<()> {
        let end = std::time::Instant::now() + d;
        while std::time::Instant::now() < end {
            if self.stop.load(Ordering::Relaxed) {
                return fail("Stopped.");
            }
            std::thread::sleep(Duration::from_millis(100).min(d));
        }
        Ok(())
    }

    pub fn page(&self, path: &str, mark: Option<&str>) -> Result<Page> {
        let url = if path.starts_with("http") {
            path.into()
        } else {
            format!("{}/{path}", self.base)
        };
        let answer = self.ask(&url, "application/vnd.github+json", mark)?;
        let head = |n: &str| Some(answer.headers().get(n)?.to_str().ok()?.to_string());
        let next = head("link").and_then(|l| next(&l));
        let mark = head("etag");
        if answer.status().as_u16() == 304 {
            return Ok(Page {
                json: None,
                mark,
                next: None,
            });
        }
        let json = answer
            .into_body()
            .into_with_config()
            .limit(100 << 20)
            .read_json()
            .map_err(offline)?;
        Ok(Page {
            json: Some(json),
            mark,
            next,
        })
    }

    pub fn one(&self, path: &str) -> Result<Value> {
        self.page(path, None)?
            .json
            .ok_or(Error("GitHub sent nothing.".into()))
    }

    /// All pages of a list. `each` may say that it has seen enough.
    pub fn all(&self, path: &str, mut each: impl FnMut(Value) -> Result<bool>) -> Result<()> {
        let join = if path.contains('?') { '&' } else { '?' };
        let mut at = Some(format!("{path}{join}per_page=100"));
        while let Some(p) = at {
            let page = self.page(&p, None)?;
            let Some(Value::Array(list)) = page.json else {
                return fail("GitHub sent something else than a list.");
            };
            for v in list {
                if !each(v)? {
                    return Ok(());
                }
            }
            at = page.next;
        }
        Ok(())
    }

    /// Who this token belongs to.
    pub fn me(&self) -> Result<Value> {
        self.one("user")
    }

    /// Every repository the account may see.
    pub fn repos(&self) -> Result<Vec<Repo>> {
        let mut list = vec![];
        let kinds = "user/repos?affiliation=owner,collaborator,organization_member&sort=full_name";
        self.all(kinds, |v| {
            list.push(repo(&v)?);
            Ok(true)
        })?;
        Ok(list)
    }

    /// The repositories where somebody wrote or changed an issue or a pull
    /// request since then. All of them with one question.
    pub fn talked(&self, since: &str) -> Result<BTreeSet<u64>> {
        let mut ids = BTreeSet::new();
        self.all(&format!("issues?filter=all&state=all&since={since}"), |v| {
            ids.extend(v["repository"]["id"].as_u64());
            Ok(true)
        })?;
        Ok(ids)
    }

    /// Saves a file of a release. It appears under its name only when whole.
    pub fn file(&self, path: &str, size: u64, to: &Path) -> Result<()> {
        let answer = self.ask(
            &format!("{}/{path}", self.base),
            "application/octet-stream",
            None,
        )?;
        let half = to.with_extension("half");
        let mut out = std::fs::File::create(&half)?;
        let mut from = answer.into_body().into_reader();
        let (mut part, mut n) = (vec![0; 1 << 16], 0);
        loop {
            if self.stop.load(Ordering::Relaxed) {
                let _ = std::fs::remove_file(&half);
                return fail("Stopped.");
            }
            let k = from.read(&mut part)?;
            if k == 0 {
                break;
            }
            std::io::Write::write_all(&mut out, &part[..k])?;
            n += k as u64;
        }
        if n != size {
            let _ = std::fs::remove_file(&half);
            return fail("A file of a release arrived incomplete.");
        }
        out.sync_all()?;
        Ok(std::fs::rename(half, to)?)
    }
}

/// Names become folders here, so nothing odd may be in them.
pub fn plain(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 100
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        || name == ".github"
}

fn repo(v: &Value) -> Result<Repo> {
    let text = |v: &Value| v.as_str().unwrap_or("").to_string();
    let yes = |k: &str| v[k] == true;
    let r = Repo {
        id: v["id"].as_u64().unwrap_or(0),
        owner: text(&v["owner"]["login"]),
        name: text(&v["name"]),
        private: yes("private"),
        fork: yes("fork"),
        archived: yes("archived"),
        wiki: yes("has_wiki"),
        size: v["size"].as_u64().unwrap_or(0),
        url: text(&v["clone_url"]),
        about: text(&v["description"]),
        lang: text(&v["language"]),
        moved: match (v["pushed_at"].as_str(), v["updated_at"].as_str()) {
            (Some(p), Some(u)) => format!("{p} {u}"),
            // Not told: then it is always looked at.
            _ => String::new(),
        },
    };
    if r.id == 0
        || !plain(&r.owner)
        || !(plain(&r.name) || r.name.starts_with('.') && plain(&r.name[1..]))
    {
        return fail("GitHub sent a repository without a usable name.");
    }
    Ok(r)
}

fn next(link: &str) -> Option<String> {
    let part = link.split(',').find(|p| p.contains("rel=\"next\""))?;
    Some(part.split_once('<')?.1.split_once('>')?.0.into())
}
