//! Asks GitHub for the news only, without having the old files here.
//!
//! `git fetch` wants the whole past on the disk. Git's own protocol does not:
//! we name the commits that are safe in the vault, and the server sends what
//! came after them (gitprotocol-v2, "fetch").

use crate::error::fail;
use crate::mirror::{host, quiet, said};
use crate::{Error, Result};
use base64::Engine;
use std::fs;
use std::io::{BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

fn line(to: &mut Vec<u8>, s: &str) {
    to.extend(format!("{:04x}{s}\n", s.len() + 5).bytes());
}

/// Ends the program with the function, however that ends.
struct End(Child);
impl Drop for End {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Puts everything that belongs to `wants` and not to `haves` into the git
/// folder `into`, as one pack that needs no other.
pub fn bring(
    url: &str,
    token: Option<&str>,
    wants: &[String],
    haves: &[String],
    into: &Path,
    stop: &AtomicBool,
) -> Result<()> {
    let mut ask = vec![];
    line(&mut ask, "command=fetch");
    ask.extend(b"0001");
    for s in ["no-progress", "ofs-delta"] {
        line(&mut ask, s);
    }
    for w in wants {
        line(&mut ask, &format!("want {w}"));
    }
    for h in haves {
        line(&mut ask, &format!("have {h}"));
    }
    line(&mut ask, "done");
    ask.extend(b"0000");
    let file = into.join("ask");
    fs::write(&file, ask)?;
    let done = talk(url, token, &file, into, stop);
    let _ = fs::remove_file(file);
    done
}

fn talk(url: &str, token: Option<&str>, ask: &Path, into: &Path, stop: &AtomicBool) -> Result<()> {
    let mut c;
    let mut config = String::new();
    if let Some(dir) = url.strip_prefix("file://").filter(|_| cfg!(test)) {
        c = Command::new("/usr/bin/git");
        c.env("GIT_PROTOCOL", "version=2")
            .args(["upload-pack", "--stateless-rpc", dir])
            .stdin(fs::File::open(ask)?);
    } else {
        let Some(h) = host(url) else {
            return fail("This is not an address of GitHub.");
        };
        debug_assert!(url.starts_with(&h));
        c = Command::new("/usr/bin/curl");
        c.args(["-q", "-sSf", "--proto", "=https", "--connect-timeout", "30"])
            .args(["--speed-limit", "500", "--speed-time", "300"])
            .args(["-H", "Git-Protocol: version=2", "-A", "git/2.0"])
            .args(["-H", "Content-Type: application/x-git-upload-pack-request"])
            .args(["-H", "Expect:", "--data-binary"])
            .arg(format!("@{}", ask.display()))
            // The sign-in comes by the pipe: the command line is open to all.
            .args(["-K", "-", "--url"])
            .arg(format!("{url}/git-upload-pack"))
            .stdin(Stdio::piped());
        if let Some(t) = token {
            let b = base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{t}"));
            config = format!("header = \"Authorization: Basic {b}\"\n");
        }
    }
    let mut far = End(c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?);
    if let Some(mut i) = far.0.stdin.take() {
        i.write_all(config.as_bytes())?;
    }
    let mut near = End(quiet(into)
        .args(["index-pack", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?);
    let mut to = near.0.stdin.take().unwrap();
    let mut from = BufReader::with_capacity(1 << 17, far.0.stdout.take().unwrap());
    let read = copy(&mut from, &mut to, stop);
    drop(to);
    let words = |p: &mut End| {
        let mut s = String::new();
        if let Some(e) = p.0.stderr.as_mut() {
            let _ = e.read_to_string(&mut s);
        }
        s
    };
    match read {
        Ok(true) => {}
        // It broke off: the reason is what the other program says.
        r => {
            if stop.load(Ordering::Relaxed) {
                return fail("Stopped.");
            }
            // A full disk ends the near one first.
            if near.0.try_wait()?.is_some_and(|s| !s.success()) {
                let s = words(&mut near);
                if s.contains("No space") {
                    return Err(said(&s));
                }
            }
            r?;
            let s = words(&mut far);
            return Err(if s.trim().is_empty() || s.contains("curl: (28)") {
                Error("No connection to GitHub.".into())
            } else {
                said(&s)
            });
        }
    }
    if !near.0.wait()?.success() {
        return Err(said(&words(&mut near)));
    }
    Ok(())
}

/// Takes the pack out of the answer. True when it came to its end.
fn copy(from: &mut impl Read, to: &mut impl Write, stop: &AtomicBool) -> Result<bool> {
    let (mut pack, mut buf) = (false, vec![0; 65_536]);
    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let mut n = [0; 4];
        if from.read_exact(&mut n).is_err() {
            return Ok(false);
        }
        let n = std::str::from_utf8(&n)
            .ok()
            .and_then(|s| usize::from_str_radix(s, 16).ok())
            .ok_or(Error("GitHub sent something that is not git.".into()))?;
        match n {
            0 => return Ok(pack),
            1..=4 => continue,
            _ => {}
        }
        let b = &mut buf[..n - 4];
        if from.read_exact(b).is_err() {
            return Ok(false);
        }
        if let Some(e) = b.strip_prefix(b"ERR ") {
            return Err(said(&String::from_utf8_lossy(e)));
        }
        match (pack, b.first()) {
            (false, _) => pack = b.starts_with(b"packfile"),
            (true, Some(1)) => {
                if to.write_all(&b[1..]).is_err() {
                    return Ok(false);
                }
            }
            (true, Some(3)) => return Err(said(&String::from_utf8_lossy(&b[1..]))),
            _ => {}
        }
    }
}
