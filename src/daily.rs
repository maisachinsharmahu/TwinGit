//! By itself, at the times that were set. macOS starts us every few minutes;
//! when nothing is due we end at once, so nothing waits in memory.

use crate::error::fail;
use crate::run::{alone, due, round, State};
use crate::settings::{home, Settings};
use crate::{keychain, now, Error, Result};
use objc2::AnyThread;
use objc2_foundation::NSString;
use objc2_service_management::{SMAppService, SMAppServiceStatus};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const PLIST: &str = "dev.sachinsharma.twingit.daily.plist";
const DAY: i64 = 86_400;

fn service() -> objc2::rc::Retained<SMAppService> {
    let _ = NSString::alloc;
    unsafe { SMAppService::agentServiceWithPlistName(&NSString::from_str(PLIST)) }
}

/// Whether macOS will start us. The person can switch it off in the settings.
pub fn on() -> bool {
    unsafe { service().status() == SMAppServiceStatus::Enabled }
}

pub fn set(on: bool) -> Result<()> {
    let r = unsafe {
        if on {
            service().registerAndReturnError()
        } else {
            service().unregisterAndReturnError()
        }
    };
    r.map_err(|e| {
        Error(format!(
            "macOS did not allow it: {}",
            e.localizedDescription()
        ))
    })
}

/// macOS ties the automatic start to the exact program it was switched on with.
/// After an update it no longer starts the new one, without a word. So every
/// new program signs itself in again when its window opens.
pub fn renew(home: &std::path::Path) -> Result<()> {
    let me = std::env::current_exe()?;
    // Only the installed app, never a test or a build.
    if !me.starts_with("/Applications") || !Settings::read(home)?.daily {
        return Ok(());
    }
    let made = std::fs::metadata(&me)?.modified()?;
    let made = made
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let stamp = format!("{} {}", env!("CARGO_PKG_VERSION"), made.as_secs());
    let file = home.join("starter");
    if std::fs::read_to_string(&file).is_ok_and(|s| s == stamp) {
        return Ok(());
    }
    // Switched off by the person in the settings of macOS: that stays.
    if unsafe { service().status() == SMAppServiceStatus::RequiresApproval } {
        return Ok(());
    }
    // Signing out would end a round that goes on.
    while crate::run::busy(home) {
        std::thread::sleep(Duration::from_secs(5));
    }
    if on() {
        set(false)?;
    }
    // macOS needs a moment to forget the old one.
    let mut done = Ok(());
    for _ in 0..10 {
        std::thread::sleep(Duration::from_secs(1));
        done = set(true);
        if done.is_ok() {
            std::fs::write(&file, &stamp)?;
            break;
        }
    }
    done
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
