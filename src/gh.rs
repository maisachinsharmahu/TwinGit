//! GitHub's own command line tool, `gh`. Where it is signed in already, one
//! click is enough. Where it is missing we fetch GitHub's official build into
//! our own folder; nothing is installed in the system.

use crate::error::fail;
use crate::{github, Error, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const HOST: &str = "github.com";
/// Whose signature the official build has: GitHub, Inc.
const SIGNED: &str = "=anchor apple generic and certificate leaf[subject.OU] = \"VEKTX9H2N7\"";

pub struct Gh(pub PathBuf);

/// The one on this Mac, or the one we fetched before.
pub fn find(home: &Path) -> Option<Gh> {
    let own = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/bin/gh"));
    [
        "/opt/homebrew/bin/gh",
        "/usr/local/bin/gh",
        "/opt/local/bin/gh",
    ]
    .map(PathBuf::from)
    .into_iter()
    .chain(own)
    .chain([home.join("tools/gh")])
    .find(|p| p.is_file())
    .map(Gh)
}

impl Gh {
    fn run(&self) -> Command {
        let mut c = Command::new(&self.0);
        // A token in the environment would hide the accounts that are signed in.
        for k in ["GH_TOKEN", "GITHUB_TOKEN", "GH_HOST", "GH_DEBUG", "DEBUG"] {
            c.env_remove(k);
        }
        c.env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .env("NO_COLOR", "1")
            .stdin(Stdio::null());
        c
    }

    /// Who is signed in, without looking at any token.
    pub fn accounts(&self) -> Vec<String> {
        let o = self
            .run()
            .args(["auth", "status", "--json", "hosts"])
            .output();
        // With one broken sign-in among good ones it ends with an error, and
        // the answer is there all the same.
        o.ok().map(|o| names(&o.stdout)).unwrap_or_default()
    }

    pub fn token(&self, login: &str) -> Result<String> {
        if !github::plain(login) {
            return fail("This is not a GitHub name.");
        }
        let o = self
            .run()
            .args(["auth", "token", "--hostname", HOST, "--user", login])
            .output()?;
        let t = String::from_utf8_lossy(&o.stdout).trim().to_string();
        if !o.status.success() || t.is_empty() {
            return fail(format!("gh is no longer signed in to {login}."));
        }
        Ok(t)
    }

    /// Signs in through GitHub's page and gives the token back. This happens in
    /// a folder of its own, so the person's own `gh` stays exactly as it is.
    /// `rights`: what it asks for besides gh's usual ones.
    pub fn sign_in(
        &self,
        home: &Path,
        rights: &[&str],
        leave: &AtomicBool,
        say: &dyn Fn(&str),
    ) -> Result<String> {
        let dir = Aside::new(home)?;
        let own = |c: &mut Command| {
            c.env("GH_CONFIG_DIR", &dir.0)
                .env("GIT_CONFIG_GLOBAL", "/dev/null");
        };
        let mut c = self.run();
        own(&mut c);
        let mut p = c
            .args(["auth", "login", "--hostname", HOST, "--web"])
            .args([
                "--git-protocol",
                "https",
                "--skip-ssh-key",
                "--insecure-storage",
            ])
            .args(rights.iter().flat_map(|r| ["--scopes", r]))
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;
        let lines = BufReader::new(p.stderr.take().unwrap()).lines();
        let (tell, told) = std::sync::mpsc::channel();
        std::thread::spawn(move || lines.map_while(|l| l.ok()).all(|l| tell.send(l).is_ok()));
        let start = Instant::now();
        let mut last = String::new();
        let good = loop {
            while let Ok(l) = told.try_recv() {
                match code(&l) {
                    Some(c) => say(c),
                    None if !l.trim().is_empty() => last = l,
                    None => {}
                }
            }
            if let Some(s) = p.try_wait()? {
                break s.success();
            }
            if leave.load(Ordering::SeqCst)
                || start.elapsed() > Duration::from_secs(if cfg!(test) { 20 } else { 900 })
            {
                let _ = p.kill();
                let _ = p.wait();
                return fail("Stopped.");
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        if !good {
            last.extend(told.try_iter());
            return fail(format!("GitHub did not finish the sign-in. {last}"));
        }
        let mut c = self.run();
        own(&mut c);
        let o = c.args(["auth", "token", "--hostname", HOST]).output()?;
        let t = String::from_utf8_lossy(&o.stdout).trim().to_string();
        if t.is_empty() {
            return fail("GitHub did not finish the sign-in.");
        }
        Ok(t)
    }
}

/// A folder only we can read, gone when it is no longer needed.
struct Aside(PathBuf);
impl Aside {
    fn new(home: &Path) -> Result<Self> {
        use std::os::unix::fs::DirBuilderExt;
        let p = home.join("signing-in");
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(home)?;
        std::fs::DirBuilder::new().mode(0o700).create(&p)?;
        Ok(Aside(p))
    }
}
impl Drop for Aside {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn names(json: &[u8]) -> Vec<String> {
    let v: Value = serde_json::from_slice(json).unwrap_or_default();
    let all = v["hosts"][HOST].as_array().cloned().unwrap_or_default();
    all.iter()
        .filter(|a| a["state"] == "success")
        .filter_map(|a| a["login"].as_str())
        .filter(|l| github::plain(l))
        .map(String::from)
        .collect()
}

/// "First copy your one-time code: ABCD-1234", or since 2026 "One-time code
/// (ABCD-1234) copied to clipboard".
fn code(line: &str) -> Option<&str> {
    if !line.to_lowercase().contains("one-time code") {
        return None;
    }
    line.split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .find(|w| w.len() == 9 && w.as_bytes()[4] == b'-')
}

/// Fetches GitHub's official build, checks its sum and GitHub's signature.
pub fn fetch(home: &Path) -> Result<Gh> {
    let a = github::agent();
    let get = |url: &str| a.get(url).call().map_err(github::offline);
    let v: Value = serde_json::from_reader(
        get("https://api.github.com/repos/cli/cli/releases/latest")?
            .body_mut()
            .as_reader(),
    )?;
    let end = match std::env::consts::ARCH {
        "aarch64" => "_macOS_arm64.zip",
        _ => "_macOS_amd64.zip",
    };
    let files = v["assets"].as_array().cloned().unwrap_or_default();
    let file = files
        .iter()
        .find(|f| f["name"].as_str().is_some_and(|n| n.ends_with(end)));
    let (Some(url), Some(sum)) = (
        file.and_then(|f| f["browser_download_url"].as_str())
            .filter(|u| u.starts_with("https://github.com/cli/cli/releases/")),
        file.and_then(|f| f["digest"].as_str()?.strip_prefix("sha256:")),
    ) else {
        return fail("GitHub's tool could not be found. Use a token instead.");
    };
    let mut zip = vec![];
    get(url)?
        .body_mut()
        .as_reader()
        .take(100 << 20)
        .read_to_end(&mut zip)?;
    if format!("{:x}", Sha256::digest(&zip)) != sum {
        return fail("The download was damaged. Try again.");
    }
    let dir = Aside::new(home)?;
    std::fs::write(dir.0.join("gh.zip"), &zip)?;
    let o = Command::new("/usr/bin/ditto")
        .args(["-xk"])
        .args([dir.0.join("gh.zip"), dir.0.join("out")])
        .output()?;
    let inside = std::fs::read_dir(dir.0.join("out"))?
        .flatten()
        .map(|d| d.path().join("bin/gh"))
        .find(|p| p.is_file());
    let Some(gh) = inside.filter(|_| o.status.success()) else {
        return fail("The download could not be opened.");
    };
    let o = Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict", "-R", SIGNED])
        .arg(&gh)
        .output()?;
    if !o.status.success() {
        return fail("The download is not signed by GitHub, so it was thrown away.");
    }
    let to = home.join("tools/gh");
    std::fs::create_dir_all(home.join("tools"))?;
    std::fs::rename(&gh, &to).map_err(Error::from)?;
    Ok(Gh(to))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_gh_says() {
        let j = br#"{"hosts":{"github.com":[{"state":"success","active":true,"login":"asha-dev"},
            {"state":"error","login":"old"},{"state":"success","login":"../x"}],
            "work.example":[{"state":"success","login":"other"}]}}"#;
        assert_eq!(names(j), ["asha-dev"]);
        assert!(names(b"unknown flag: --json").is_empty());
        assert_eq!(
            code("! First copy your one-time code: AB12-CD34"),
            Some("AB12-CD34")
        );
        assert_eq!(
            code("! One-time code (19AA-1E03) copied to clipboard"),
            Some("19AA-1E03")
        );
        assert_eq!(code("Open this URL: https://github.com/login/device"), None);
    }

    /// By hand: `cargo test real_gh -- --ignored`. Fetches the official tool,
    /// asks for a code and leaves without signing in.
    #[test]
    #[ignore = "needs the network"]
    fn real_gh() {
        let home = std::env::temp_dir().join(format!("twingit-gh-{}", std::process::id()));
        let gh = fetch(&home).unwrap();
        let leave = AtomicBool::new(false);
        let seen = std::sync::Mutex::new(String::new());
        let r = gh.sign_in(&home, &["workflow"], &leave, &|c| {
            *seen.lock().unwrap() = c.into();
            leave.store(true, Ordering::SeqCst);
        });
        assert_eq!(r.unwrap_err().0, "Stopped.");
        assert_eq!(seen.lock().unwrap().len(), 9);
        assert!(!home.join("signing-in").exists());
        std::fs::remove_dir_all(&home).unwrap();
    }
}
