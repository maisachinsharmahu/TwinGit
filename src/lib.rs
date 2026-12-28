//! TwinGit keeps a copy of everything you have on GitHub, encrypted, in
//! storage you own. docs/PLAN.md says what must always be true.

pub mod camera;
pub mod daily;
pub mod desk;
pub mod drive;
pub mod error;
pub mod folder;
pub mod gh;
pub mod github;
pub mod google;
pub mod key;
pub mod keychain;
pub mod mirror;
pub mod pack;
pub mod phone;
pub mod run;
pub mod schedule;
pub mod settings;
pub mod shelf;
pub mod signin;
pub mod story;
pub mod twin;
pub mod vault;
pub mod window;

pub use error::{Error, Result};

/// Seconds since 1970.
pub fn now() -> i64 {
    rustic_core::jiff::Timestamp::now().as_second()
}

#[cfg(test)]
mod stand_in;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_github;
#[cfg(test)]
mod tests_google;
#[cfg(test)]
mod tests_run;
#[cfg(test)]
mod tests_twin;
