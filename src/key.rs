//! The recovery key: 160 random bits, written so that a person can copy it by
//! hand. It is also the restic password, exactly as shown.

use crate::error::fail;
use crate::settings::Place;
use crate::Result;
use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

/// No I, L, O or U: they are misread or make words.
const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const GROUPS: usize = 8;

pub fn new() -> Result<String> {
    let mut raw = [0u8; GROUPS * 4];
    getrandom::fill(&mut raw).map_err(|e| crate::Error(format!("No random numbers: {e}")))?;
    // 256 is a multiple of 32, so every letter is equally likely.
    let text: Vec<u8> = raw.iter().map(|b| LETTERS[(b % 32) as usize]).collect();
    Ok(join(&text))
}

fn join(text: &[u8]) -> String {
    let parts: Vec<_> = text
        .chunks(4)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect();
    parts.join("-")
}

/// Accepts what people type: small letters, spaces, O for 0, I or L for 1.
pub fn read(typed: &str) -> Result<String> {
    let text: Vec<u8> = typed
        .bytes()
        .filter(|b| !b.is_ascii_whitespace() && *b != b'-')
        .map(|b| match b.to_ascii_uppercase() {
            b'O' => b'0',
            b'I' | b'L' => b'1',
            b => b,
        })
        .collect();
    if text.len() != GROUPS * 4 {
        return fail(format!(
            "The recovery key has {} letters, this has {}.",
            GROUPS * 4,
            text.len()
        ));
    }
    if !text.iter().all(|b| LETTERS.contains(b)) {
        return fail("There is a letter in it that a recovery key never has.");
    }
    Ok(join(&text))
}

/// The key as 32 numbers from 0 to 31, one for each letter.
pub fn numbers(key: &str) -> Result<Vec<u8>> {
    let place = |b: u8| LETTERS.iter().position(|l| *l == b).map(|n| n as u8);
    Ok(read(key)?.bytes().filter_map(place).collect())
}

pub fn from_numbers(n: &[u8]) -> Option<String> {
    let text: Option<Vec<u8>> = n
        .iter()
        .map(|n| LETTERS.get(*n as usize).copied())
        .collect();
    text.filter(|t| t.len() == GROUPS * 4).map(|t| join(&t))
}

/// The key as its 160 bits.
pub fn bytes(key: &str) -> Result<Vec<u8>> {
    let whole = |c: &[u8]| c.iter().fold(0u64, |n, l| n << 5 | u64::from(*l));
    let n = numbers(key)?;
    Ok(n.chunks(8)
        .flat_map(|c| whole(c).to_be_bytes()[3..].to_vec())
        .collect())
}

pub fn from_bytes(b: &[u8; 20]) -> String {
    let mut text = vec![];
    for c in b.chunks(5) {
        let whole = c.iter().fold(0u64, |n, b| n << 8 | u64::from(*b));
        text.extend(
            (0..8)
                .rev()
                .map(|i| LETTERS[(whole >> (5 * i) & 31) as usize]),
        );
    }
    join(&text)
}

/// What the file with the key says.
pub fn page(key: &str) -> String {
    format!(
        "TwinGit recovery key\n\n{key}\n\nThis key opens your backup. You need it only if your Mac is lost:\nopen TwinGit on another Mac, choose the same disk or Google Drive,\nand type the key. Whoever has this file can read your backup.\n"
    )
}

/// Writes the key into a file only its owner can read. Beside the backup it
/// would open the backup for whoever finds the disk, so not there.
pub fn write(file: &Path, key: &str, places: &[Place]) -> Result<()> {
    let folder = file.parent().unwrap_or(file).canonicalize()?;
    for p in places {
        let Place::Folder { path } = p else { continue };
        if folder.starts_with(path.canonicalize().unwrap_or(path.clone())) {
            return fail("This is inside the backup. Whoever finds that disk could open it. Choose another folder.");
        }
    }
    let mut f = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(file)?;
    f.write_all(page(key).as_bytes())?;
    f.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_holds_the_key_and_stays_out_of_the_backup() {
        let t = std::env::temp_dir().join(format!("twingit-key-{}", std::process::id()));
        let vault = t.join("vault");
        std::fs::create_dir_all(vault.join("in")).unwrap();
        let (k, places) = (
            new().unwrap(),
            [Place::Folder {
                path: vault.clone(),
            }],
        );
        write(&t.join("key.txt"), &k, &places).unwrap();
        let text = std::fs::read_to_string(t.join("key.txt")).unwrap();
        assert!(text.lines().any(|l| read(l).as_deref() == Ok(k.as_str())));
        assert!(write(&vault.join("in/key.txt"), &k, &places).is_err());
        assert!(!vault.join("in/key.txt").exists());
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn keys_survive_handwriting() {
        let k = new().unwrap();
        assert_eq!(k.len(), 39);
        assert_ne!(k, new().unwrap());
        assert_eq!(read(&k).unwrap(), k);
        assert_eq!(from_bytes(&bytes(&k).unwrap().try_into().unwrap()), k);
        assert_eq!(read(&k.to_lowercase().replace('-', " ")).unwrap(), k);
        assert_eq!(read(&k.replace('0', "o").replace('1', "l")).unwrap(), k);
        assert!(read("too short").is_err());
        assert!(read(&k.replacen(|c: char| c != '-', "U", 1)).is_err());
    }
}
