//! By itself, at the times that were set. macOS starts us every few minutes;
//! when nothing is due we end at once, so nothing waits in memory.

use crate::error::fail;
use crate::run::{alone, due, round, State};
use crate::settings::{home, Settings};
use crate::{keychain, now, Error, Result};
use objc2::AnyThread;
use objc2_foundation::NSString;
use objc2_service_management::{SMAppService, SMAppServiceStatus};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const DAY: i64 = 86_400;
const LABEL: &str = "dev.sachinsharma.twingit.auto";

/// Up to 0.2.2 macOS kept the starter itself (SMAppService). It ties that to
/// one exact program, and without a certificate from Apple it blocks every
/// update of it. A plain file in LaunchAgents starts whatever is installed.
fn old() -> objc2::rc::Retained<SMAppService> {
    let _ = NSString::alloc;
    let name = NSString::from_str("dev.sachinsharma.twingit.daily.plist");
    unsafe { SMAppService::agentServiceWithPlistName(&name) }
}

fn file() -> Result<PathBuf> {
    let h = std::env::var_os("HOME").ok_or(Error("There is no home folder.".into()))?;
    let name = format!("{LABEL}.plist");
    Ok(PathBuf::from(h).join("Library/LaunchAgents").join(name))
}

fn plist(me: &str) -> String {
    let me = me
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key><string>{LABEL}</string>
	<key>ProgramArguments</key><array><string>{me}</string><string>daily</string></array>
	<key>AssociatedBundleIdentifiers</key><string>dev.sachinsharma.twingit</string>
	<key>RunAtLoad</key><true/>
	<key>StartInterval</key><integer>300</integer>
	<key>ProcessType</key><string>Background</string>
	<key>LowPriorityIO</key><true/>
	<key>Nice</key><integer>10</integer>
</dict>
</plist>
"#
    )
}

fn launchctl(args: &[&str]) -> Result<bool> {
    let o = Command::new("/bin/launchctl").args(args).output()?;
    Ok(o.status.success())
}
fn space() -> String {
    format!("gui/{}", unsafe { libc::getuid() })
}
fn known() -> Result<bool> {
    launchctl(&["print", &format!("{}/{LABEL}", space())])
}

pub fn set(on: bool) -> Result<()> {
    let to = file()?;
    if !on {
        if to.exists() {
            std::fs::remove_file(&to)?;
        }
        if known()? {
            launchctl(&["bootout", &format!("{}/{LABEL}", space())])?;
        }
        return Ok(());
    }
    let me = std::env::current_exe()?;
    let me = me.to_string_lossy();
    // Opened from the download, macOS runs it from a place that goes away.
    if me.contains("/AppTranslocation/") || me.starts_with("/Volumes/TwinGit") {
        return fail("Move TwinGit into Applications first, then open it from there.");
    }
    let text = plist(&me);
    let same = std::fs::read_to_string(&to).is_ok_and(|t| t == text);
    if same && known()? {
        return Ok(());
    }
    if !same {
        crate::shelf::write(&to, text.as_bytes())?;
    }
    if known()? {
        launchctl(&["bootout", &format!("{}/{LABEL}", space())])?;
    }
    for _ in 0..10 {
        if launchctl(&["bootstrap", &space(), &to.to_string_lossy()])? {
            return Ok(());
        }
        // It may take a moment until the old one is gone.
        std::thread::sleep(Duration::from_millis(500));
    }
    fail("macOS did not allow the automatic start. Look in System Settings, General, Login Items.")
}

/// When the window opens: the starter of older versions goes, ours is there.
pub fn renew(home: &std::path::Path) -> Result<()> {
    // Only the installed app, never a test or a build.
    if !std::env::current_exe()?.starts_with("/Applications") {
        return Ok(());
    }
    if unsafe { old().status() } != SMAppServiceStatus::NotRegistered {
        let _ = unsafe { old().unregisterAndReturnError() };
    }
    if !Settings::read(home)?.daily {
        return Ok(());
    }
    // Changing it would end a round that goes on.
    while crate::run::busy(home) {
        std::thread::sleep(Duration::from_secs(5));
    }
    set(true)
}

/// What each start by macOS does.
pub fn look() -> Result<()> {
    let home = home();
    // The first copy is large. The person starts it and sees it.
    let first = State::read(&home).last == 0;
    if first || !Settings::read(&home)?.daily || !due(&home, now()) {
        return Ok(());
    }
    // After a round that did not work, an hour of peace.
    let tried = home.join("tried");
    let age = std::fs::metadata(&tried)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok());
    if age.is_some_and(|a| a < Duration::from_secs(3600)) {
        return Ok(());
    }
    // The Mac has just started and has enough to do.
    let up = uptime();
    if up < 300 {
        std::thread::sleep(Duration::from_secs(300 - up));
    }
    let _ = std::fs::write(&tried, "");
    let r = alone(&home, &keychain::get);
    if r.is_ok() && !due(&home, now()) {
        let _ = std::fs::remove_file(&tried);
    }
    if let Some(text) = worry(&home) {
        notice(&text);
    }
    r.map(|_| ())
}

/// Said once a day, only when a copy is really getting old.
fn worry(home: &std::path::Path) -> Option<String> {
    let set = Settings::read(home).ok()?;
    let s = State::read(home);
    let banned = s.accounts.iter().find(|(n, h)| {
        h.error.as_deref() == Some(crate::github::SUSPENDED)
            && set.accounts.iter().any(|a| &a.login == *n && !a.lost)
    });
    let text = if let Some((n, _)) = banned {
        format!("GitHub has suspended {n}. Your copy is safe. Open TwinGit to see what to do.")
    } else {
        let old = |h: &crate::run::Health| h.error.is_some() && now() - h.good > 3 * DAY;
        let (n, h) = s.places.iter().chain(&s.accounts).find(|(_, h)| old(h))?;
        let n = n.split_once(':').map_or(n.as_str(), |(_, p)| p);
        format!("No good backup for 3 days ({n}). {}", h.error.clone()?)
    };
    let told = home.join("told");
    let today = crate::run::today(now());
    if std::fs::read_to_string(&told).is_ok_and(|t| t == today) {
        return None;
    }
    let _ = std::fs::write(told, today);
    Some(text)
}

fn notice(text: &str) {
    // The text goes in as an argument, never as part of the script.
    let script = "on run a\ndisplay notification (item 1 of a) with title \"TwinGit\"\nend run";
    let _ = Command::new("/usr/bin/osascript")
        .args(["-e", script, text])
        .status();
}

fn uptime() -> u64 {
    let mut t: libc::timespec = unsafe { std::mem::zeroed() };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    t.tv_sec as u64
}

/// `twingit <command>` for the terminal.
pub fn command(args: &[String]) -> Result<()> {
    let home = home();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["daily"] => look(),
        ["run"] => {
            let say = |s| {
                if let crate::run::Step::Repo { name, at, of } = s {
                    println!("{at}/{of}  {name}")
                }
            };
            let s = round(&home, &keychain::get, &AtomicBool::new(false), &say)?;
            let bad: Vec<_> = s
                .accounts
                .iter()
                .chain(&s.places)
                .filter_map(|(n, h)| Some((n, h.error.as_ref()?)))
                .collect();
            for (n, e) in &bad {
                println!("{n}: {e}");
            }
            if bad.is_empty() {
                Ok(())
            } else {
                fail("Not everything went well.")
            }
        }
        ["status"] => {
            let s = State::read(&home);
            for (n, h) in s.accounts.iter().chain(&s.places) {
                let day = if h.good == 0 {
                    "never".into()
                } else {
                    crate::run::today(h.good)
                };
                println!("{day}  {n}  {}", h.error.as_deref().unwrap_or("good"));
            }
            Ok(())
        }
        _ => {
            println!("twingit {}\n\n  run      back up now\n  status   when each account and place was last good\n  daily    what macOS starts every few minutes: runs when it is time", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_starter_is_a_right_file() {
        let t = crate::tests::Temp::new("starter");
        let f = t.0.join("a.plist");
        std::fs::write(&f, super::plist("/Applications/A & <B>.app/x")).unwrap();
        let o = std::process::Command::new("/usr/bin/plutil")
            .args(["-extract", "ProgramArguments.0", "raw"])
            .arg(&f)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&o.stdout);
        assert_eq!(said.trim(), "/Applications/A & <B>.app/x");
    }
}
