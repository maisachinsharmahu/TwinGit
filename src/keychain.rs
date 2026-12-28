//! Tokens and the recovery key live in the macOS Keychain and nowhere else.
//!
//! All of them lie in one entry, read once. macOS ties an entry to the very
//! build that made it and asks again after every update: one entry is one
//! question, an entry for each account would be many.

use crate::{Error, Result};
use security_framework::passwords as pw;
use std::collections::BTreeMap;
use std::sync::Mutex;

const SERVICE: &str = "TwinGit";
/// The entry with everything.
const ALL: &str = "everything";
const NOT_FOUND: i32 = -25300;

trait Entries {
    fn read(&self, entry: &str) -> Result<Option<String>>;
    fn write(&self, entry: &str, text: &str) -> Result<()>;
    fn delete(&self, entry: &str) -> Result<()>;
}

struct Mac;
impl Entries for Mac {
    fn read(&self, entry: &str) -> Result<Option<String>> {
        match pw::get_generic_password(SERVICE, entry) {
            Ok(b) => Ok(String::from_utf8(b).ok()),
            Err(e) if e.code() == NOT_FOUND => Ok(None),
            Err(e) => Err(wrong(e)),
        }
    }
    fn write(&self, entry: &str, text: &str) -> Result<()> {
        pw::set_generic_password(SERVICE, entry, text.as_bytes()).map_err(wrong)
    }
    fn delete(&self, entry: &str) -> Result<()> {
        match pw::delete_generic_password(SERVICE, entry) {
            Err(e) if e.code() != NOT_FOUND => Err(wrong(e)),
            _ => Ok(()),
        }
    }
}

fn wrong(e: security_framework::base::Error) -> Error {
    Error(format!(
        "The Keychain said no: {e}. When macOS asks, choose Always Allow."
    ))
}

type Names = BTreeMap<String, String>;

struct Safe<E> {
    entries: E,
    /// Held while macOS asks, so that two threads do not ask twice.
    known: Mutex<Option<Names>>,
}

impl<E: Entries> Safe<E> {
    fn with<T>(&self, act: impl FnOnce(&mut Names) -> Result<T>) -> Result<T> {
        let mut known = self.known.lock().unwrap_or_else(|e| e.into_inner());
        if known.is_none() {
            let text = self.entries.read(ALL)?;
            // Never taken for empty when it is only unreadable: the key is in it.
            let names = text.map_or(Ok(Names::new()), |t| serde_json::from_str(&t));
            let bad = |_| Error("The TwinGit entry in the Keychain is damaged.".into());
            *known = Some(names.map_err(bad)?);
        }
        act(known.as_mut().expect("just read"))
    }

    /// Changes the entry first, and what is known only when that went well.
    fn change(&self, names: &mut Names, act: impl FnOnce(&mut Names)) -> Result<()> {
        let mut new = names.clone();
        act(&mut new);
        if new != *names {
            let text = serde_json::to_string(&new).map_err(|e| Error(e.to_string()))?;
            self.entries.write(ALL, &text)?;
            *names = new;
        }
        Ok(())
    }

    fn put(&self, name: &str, secret: &str) -> Result<()> {
        self.with(|all| {
            self.change(all, |n| {
                n.insert(name.into(), secret.into());
            })
        })?;
        self.entries.delete(name)
    }

    fn get(&self, name: &str) -> Result<Option<String>> {
        self.with(|all| {
            if let Some(s) = all.get(name) {
                return Ok(Some(s.clone()));
            }
            // The first builds made an entry for each: move it over.
            let Some(s) = self.entries.read(name)? else {
                return Ok(None);
            };
            self.change(all, |n| {
                n.insert(name.into(), s.clone());
            })?;
            let _ = self.entries.delete(name);
            Ok(Some(s))
        })
    }

    fn remove(&self, name: &str) -> Result<()> {
        self.with(|all| {
            self.change(all, |n| {
                n.remove(name);
            })
        })?;
        self.entries.delete(name)
    }
}

static SAFE: Safe<Mac> = Safe {
    entries: Mac,
    known: Mutex::new(None),
};

pub fn put(name: &str, secret: &str) -> Result<()> {
    SAFE.put(name, secret)
}
pub fn get(name: &str) -> Result<Option<String>> {
    SAFE.get(name)
}
pub fn remove(name: &str) -> Result<()> {
    SAFE.remove(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    struct Fake {
        entries: RefCell<Names>,
        asked: Cell<usize>,
        no: Cell<bool>,
    }
    impl Entries for &Fake {
        fn read(&self, entry: &str) -> Result<Option<String>> {
            if self.no.get() {
                return crate::error::fail("no");
            }
            let s = self.entries.borrow().get(entry).cloned();
            self.asked.set(self.asked.get() + usize::from(s.is_some()));
            Ok(s)
        }
        fn write(&self, entry: &str, text: &str) -> Result<()> {
            if self.no.get() {
                return crate::error::fail("no");
            }
            self.entries.borrow_mut().insert(entry.into(), text.into());
            Ok(())
        }
        fn delete(&self, entry: &str) -> Result<()> {
            self.entries.borrow_mut().remove(entry);
            Ok(())
        }
    }
    fn start(f: &Fake) -> Safe<&Fake> {
        f.asked.set(0);
        Safe {
            entries: f,
            known: Mutex::new(None),
        }
    }

    #[test]
    fn one_question_for_everything() {
        let f = Fake::default();
        let s = start(&f);
        for n in ["key", "github:a", "github:b", "google:c"] {
            s.put(n, &format!("{n}!")).unwrap();
        }
        let s = start(&f);
        for _ in 0..3 {
            assert_eq!(s.get("github:b").unwrap().as_deref(), Some("github:b!"));
            assert_eq!(s.get("key").unwrap().as_deref(), Some("key!"));
            assert_eq!(s.get("nobody").unwrap(), None);
        }
        assert_eq!(f.asked.get(), 1);
        s.remove("github:b").unwrap();
        assert_eq!(start(&f).get("github:b").unwrap(), None);
        assert_eq!(start(&f).get("key").unwrap().as_deref(), Some("key!"));
    }

    #[test]
    fn old_entries_move_over_and_nothing_is_lost() {
        let f = Fake::default();
        for n in ["key", "github:a"] {
            f.entries.borrow_mut().insert(n.into(), format!("{n}!"));
        }
        let s = start(&f);
        s.get("key").unwrap();
        s.get("github:a").unwrap();
        assert_eq!(f.entries.borrow().keys().collect::<Vec<_>>(), [ALL]);
        let s = start(&f);
        assert_eq!(s.get("key").unwrap().as_deref(), Some("key!"));
        assert_eq!(f.asked.get(), 1);
        // A no from the person is an error, never an empty Keychain.
        f.no.set(true);
        assert!(start(&f).get("key").is_err());
        assert!(start(&f).put("github:z", "z").is_err());
        assert!(s.put("github:z", "z").is_err());
        assert_eq!(s.get("key").unwrap().as_deref(), Some("key!"));
        f.no.set(false);
        assert_eq!(s.get("github:z").unwrap(), None);
        // Neither is a damaged one.
        f.entries.borrow_mut().insert(ALL.into(), "{".into());
        assert!(start(&f).put("github:z", "z").is_err());
    }
}
