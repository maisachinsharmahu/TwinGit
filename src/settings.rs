//! What the person chose. Secrets are not here but in the Keychain.

use crate::drive::{self, Drive};
use crate::error::fail;
use crate::google::{self, Login};
use crate::schedule::Schedule;
use crate::vault::Vault;
use crate::{github, shelf, Error, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub accounts: Vec<Account>,
    pub places: Vec<Place>,
    /// Another GitHub account that holds a second copy.
    pub twin: Option<Twin>,
    /// Where the plain copies lie. Empty: beside the settings.
    pub shelf: Option<PathBuf>,
    /// Project folders on this Mac, for `.env` files and work not pushed.
    pub folders: Vec<PathBuf>,
    /// Runs by itself, at the times in `when`.
    pub daily: bool,
    pub when: Schedule,
    /// The recovery key was typed back once.
    pub key_noted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    pub login: String,
    pub name: String,
    pub api: String,
    /// Copies of other people's repositories.
    pub forks: bool,
    /// Repositories of others who invited this account.
    pub invited: bool,
    /// Switched off by hand, by GitHub's number.
    pub skip: Vec<u64>,
    /// "I lost my account": never asked again, and its copies stay as they are.
    pub lost: bool,
}
impl Default for Account {
    fn default() -> Self {
        let api = github::API.into();
        Account {
            login: String::new(),
            name: String::new(),
            api,
            forks: true,
            invited: true,
            skip: vec![],
            lost: false,
        }
    }
}

/// The sign-in lies in the Keychain under `twin:<login>`, apart from those
/// that only read.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Twin {
    pub login: String,
    pub api: String,
    pub site: String,
}
impl Default for Twin {
    fn default() -> Self {
        Twin {
            login: String::new(),
            api: github::API.into(),
            site: "https://github.com".into(),
        }
    }
}
impl Twin {
    pub fn id(&self) -> String {
        format!("github:{}", self.login)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Place {
    Folder { path: PathBuf },
    Drive { email: String, root: String },
}

impl Place {
    /// The name in the record of runs.
    pub fn id(&self) -> String {
        match self {
            Place::Folder { path } => format!("folder:{}", path.display()),
            Place::Drive { root, .. } => format!("drive:{root}"),
        }
    }

    pub fn vault(&self, key: &str, secrets: &Secrets, home: &Path) -> Result<Vault> {
        match self {
            Place::Folder { path } => Ok(Vault::folder(path, key)),
            Place::Drive { email, root } => {
                let Some(c) = google::client() else {
                    return fail("This build has no Google sign-in.");
                };
                let t =
                    secrets(&format!("google:{email}"))?.ok_or(Error(google::SIGN_IN.into()))?;
                let d = Drive::new(drive::API, Login::new(c, &t), root);
                Ok(Vault::at(Arc::new(d), key, Some(home.join("cache"))))
            }
        }
    }
}

/// Reads the Keychain; the tests have their own.
pub type Secrets<'a> = dyn Fn(&str) -> Result<Option<String>> + Sync + 'a;

/// The app's own folder.
pub fn home() -> PathBuf {
    if let Some(h) = std::env::var_os("TWINGIT_HOME") {
        return h.into();
    }
    let h = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    h.join("Library/Application Support/TwinGit")
}

impl Settings {
    pub fn read(home: &Path) -> Result<Self> {
        match std::fs::read(home.join("settings.json")) {
            // Not readable is an error: starting from nothing would forget the accounts.
            Ok(b) => Ok(serde_json::from_slice(&b)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }
    pub fn keep(&self, home: &Path) -> Result<()> {
        private(home)?;
        shelf::write(
            &home.join("settings.json"),
            &serde_json::to_vec_pretty(self)?,
        )
    }
    pub fn shelf(&self, home: &Path) -> PathBuf {
        self.shelf.clone().unwrap_or(home.join("copies"))
    }

    /// A chosen folder on a disk that is not connected must not be made anew.
    pub fn shelf_there(&self) -> Result<()> {
        match &self.shelf {
            Some(p) if !p.is_dir() => fail(format!(
                "The disk with the working copies is not connected: {}",
                p.display()
            )),
            _ => Ok(()),
        }
    }
}

/// A folder only this person can look into.
pub fn private(dir: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir).map_err(|e| match e.kind() {
        // The top of a second disk often belongs to the system.
        std::io::ErrorKind::PermissionDenied => Error(format!(
            "macOS does not allow a new folder here: {}. Choose a folder on that disk, not the disk itself.",
            dir.display()
        )),
        _ => e.into(),
    })?;
    Ok(std::fs::set_permissions(
        dir,
        std::fs::Permissions::from_mode(0o700),
    )?)
}
