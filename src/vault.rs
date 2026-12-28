//! The vault: encrypted, never the same content twice, every day kept.
//! All cryptography is the engine's (restic format); nothing here invents any.

use crate::error::fail;
use crate::{folder::Folder, Result};
use rustic_core::{
    last_modified_node, BackupOptions, CheckOptions, ConfigOptions, Credentials, KeyOptions,
    LocalDestination, LsOptions, OpenStatus, PathList, ReadSubsetOption, Repository,
    RepositoryBackends, RepositoryOptions, RestoreOptions, SnapshotOptions, WriteBackend,
};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Everything lies under this name in the vault, wherever it lay on the Mac.
const ROOT: &str = "/vault";
pub const GITHUB: &str = "github";
pub const MAC: &str = "mac";

pub struct Vault {
    place: Arc<dyn WriteBackend>,
    key: String,
    /// Copies of the small index files, so a slow place is asked less.
    cache: Option<PathBuf>,
}

/// One day in the vault.
#[derive(Debug, Clone, Serialize)]
pub struct Day {
    pub id: String,
    /// `github` or `mac`.
    pub label: String,
    /// Seconds since 1970.
    pub time: i64,
    pub files: u64,
    pub bytes: u64,
    /// What this day added, after packing.
    pub added: u64,
    /// Stands for the content: the same in every place.
    pub tree: String,
}

impl Vault {
    pub fn folder(path: impl Into<PathBuf>, key: &str) -> Self {
        Self::at(Arc::new(Folder(path.into())), key, None)
    }

    pub fn at(place: Arc<dyn WriteBackend>, key: &str, cache: Option<PathBuf>) -> Self {
        Vault {
            place,
            key: key.into(),
            cache,
        }
    }

    fn raw(&self) -> Result<Repository<()>> {
        let mut o = RepositoryOptions::default();
        o.no_cache = self.cache.is_none();
        o.cache_dir = self.cache.clone();
        Ok(Repository::new(
            &o,
            &RepositoryBackends::new(self.place.clone(), None),
        )?)
    }

    fn open(&self) -> Result<Repository<OpenStatus>> {
        Ok(self.raw()?.open(&Credentials::Password(self.key.clone()))?)
    }

    pub fn exists(&self) -> Result<bool> {
        Ok(self.raw()?.config_id()?.is_some())
    }

    /// Makes a new vault. Never touches one that is already there.
    pub fn create(&self) -> Result<()> {
        if self.exists()? {
            return fail("There is already a vault in this place.");
        }
        let c = Credentials::Password(self.key.clone());
        self.raw()?
            .init(&c, &KeyOptions::default(), &ConfigOptions::default())?;
        Ok(())
    }

    /// Adds a day: everything in `from` as it is now.
    pub fn save(&self, from: &Path) -> Result<Day> {
        self.save_as(from, GITHUB)
    }

    /// The same under a label: what came from GitHub, or from this Mac.
    pub fn save_as(&self, from: &Path, label: &str) -> Result<Day> {
        if !from.is_dir() {
            return fail(format!("{} is not there.", from.display()));
        }
        let repo = self.open()?.to_indexed_ids()?;
        let mut o = BackupOptions::default();
        o.as_path = Some(ROOT.into());
        let mut s = SnapshotOptions::default();
        s.label = Some(label.into());
        s.host = Some("TwinGit".into());
        s.command = Some("twingit".into());
        let snap = repo.backup(
            &o,
            &PathList::from_iter([from.to_path_buf()]),
            s.to_snapshot()?,
        )?;
        Ok(day(&snap))
    }

    /// Adds a day that is made of the day `base` and the news in `from`. The
    /// old part is neither here nor sent again. `parts` are steps on the way
    /// to this day, which nobody needs after it.
    pub fn add(&self, from: &Path, base: Option<&str>, parts: &[String]) -> Result<Day> {
        let mut new = self.save(from)?;
        let mut old = parts.to_vec();
        if let Some(base) = base {
            let repo = self.open()?.to_indexed()?;
            let two = repo.get_snapshots(&[base, &new.id])?;
            let mut s = SnapshotOptions::default();
            s.label = Some(GITHUB.into());
            s.host = Some("TwinGit".into());
            s.command = Some("twingit".into());
            // The same file in both: the one that was written later.
            let snap = repo.merge_snapshots(&two, &last_modified_node, s.to_snapshot()?)?;
            old.push(std::mem::replace(&mut new, day(&snap)).id);
        }
        if !old.is_empty() {
            let repo = self.open()?;
            let old: Vec<&str> = old.iter().map(String::as_str).collect();
            let ids: Vec<_> = repo.get_snapshots(&old)?.iter().map(|s| s.id).collect();
            // One day too many in the list harms nobody.
            let _ = repo.delete_snapshots(&ids);
        }
        Ok(new)
    }

    /// Brings the days that `to` does not have over from here.
    pub fn copy(&self, to: &Vault) -> Result<()> {
        let there: Vec<String> = to.days()?.into_iter().map(|d| d.tree).collect();
        let from = self.open()?;
        let mut all = from.get_all_snapshots()?;
        all.retain(|s| s.label == GITHUB && !there.iter().any(|t| *t == day(s).tree));
        if all.is_empty() {
            return Ok(());
        }
        let from = from.to_indexed()?;
        Ok(from.copy(&to.open()?.to_indexed_ids()?, all.iter())?)
    }

    pub fn days(&self) -> Result<Vec<Day>> {
        let mut all = self.open()?.get_all_snapshots()?;
        all.sort_by_key(|s| s.time.timestamp());
        Ok(all.iter().map(day).collect())
    }

    /// Brings back a day, or one folder of it, into `to`, which must be empty:
    /// a restore never writes over anything.
    pub fn restore(&self, day: &str, part: &str, to: &Path) -> Result<()> {
        if to.exists() && std::fs::read_dir(to)?.next().is_some() {
            return fail(format!("{} is not empty.", to.display()));
        }
        let part = part.trim_matches('/');
        if part.split('/').any(|p| p == "..") {
            return fail("This is not a path in the vault.");
        }
        let repo = self.open()?.to_indexed()?;
        let at = format!("{day}:{ROOT}/{part}");
        let node = repo.node_from_snapshot_path(at.trim_end_matches('/'), |_| true)?;
        let list = repo.ls(&node, &LsOptions::default())?;
        let to = LocalDestination::new(&to.to_string_lossy(), true, !node.is_dir())?;
        let mut o = RestoreOptions::default();
        o.no_ownership = true;
        let plan = repo.prepare_restore(&o, list.clone(), &to, false)?;
        repo.restore(plan, &o, list, &to)?;
        Ok(())
    }

    /// Looks whether the vault is whole. `percent` of the content is read
    /// back, decrypted and compared; 0 looks at the index only.
    pub fn check(&self, percent: u8) -> Result<()> {
        let mut o = CheckOptions::default();
        o.read_data = percent > 0;
        if percent < 100 {
            o.read_data_subset = ReadSubsetOption::Percentage(f64::from(percent));
        }
        let found = self.open()?.check(o)?;
        match found.0.len() {
            0 => Ok(()),
            n => fail(format!(
                "The vault is damaged in {n} places. First: {}",
                found.0[0].1
            )),
        }
    }
}

fn day(s: &rustic_core::repofile::SnapshotFile) -> Day {
    let n = s.summary.as_ref();
    Day {
        id: s.id.to_hex().as_str().into(),
        label: s.label.clone(),
        time: s.time.timestamp().as_second(),
        files: n.map_or(0, |n| n.total_files_processed),
        bytes: n.map_or(0, |n| n.total_bytes_processed),
        added: n.map_or(0, |n| n.data_added_packed),
        tree: s.tree.to_hex().as_str().into(),
    }
}
