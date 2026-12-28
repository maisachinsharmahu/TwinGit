//! The recovery key in an authenticator app. The secret behind the six digits
//! is the key itself: the digits prove that the phone has it, and the app's
//! own export gives it back on a new Mac.

use crate::error::fail;
use crate::{key, Error, Result};
use base64::engine::general_purpose::{STANDARD, URL_SAFE};
use base64::Engine;
use hmac::{Hmac, Mac};
use qrcodegen::{QrCode, QrCodeEcc};
use sha1::Sha1;

const BASE32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// What the authenticator reads from the picture.
fn link(k: &str) -> Result<String> {
    let secret: String = key::numbers(k)?
        .iter()
        .map(|n| BASE32[*n as usize] as char)
        .collect();
    Ok(format!(
        "otpauth://totp/TwinGit:Backup%20key?secret={secret}&issuer=TwinGit"
    ))
}

/// The picture to scan: how many squares wide, and the dark ones as a path.
pub fn picture(k: &str) -> Result<(i32, String)> {
    let q = QrCode::encode_text(&link(k)?, QrCodeEcc::Medium)
        .map_err(|e| Error(format!("No picture for the phone: {e}")))?;
    let mut path = String::new();
    for y in 0..q.size() {
        for x in (0..q.size()).filter(|x| q.get_module(*x, y)) {
            path += &format!("M{x} {y}h1v1h-1z");
        }
    }
    Ok((q.size(), path))
}

fn digits(secret: &[u8], step: u64) -> String {
    let mut m = Hmac::<Sha1>::new_from_slice(secret).expect("any length is fine");
    m.update(&step.to_be_bytes());
    let h = m.finalize().into_bytes();
    let at = (h[19] & 15) as usize;
    let n = u32::from_be_bytes([h[at], h[at + 1], h[at + 2], h[at + 3]]) & 0x7fff_ffff;
    format!("{:06}", n % 1_000_000)
}

/// Whether the phone shows the right digits. Its clock may be a minute off.
pub fn fits(k: &str, typed: &str, now: u64) -> Result<bool> {
    let typed: String = typed.chars().filter(char::is_ascii_digit).collect();
    let secret = key::bytes(k)?;
    let step = now / 30;
    Ok((step.saturating_sub(2)..=step + 2).any(|s| digits(&secret, s) == typed))
}

/// The keys in a scanned picture: an export of Google Authenticator, or the
/// picture of the setup itself. Other people's codes in it are passed over.
pub fn keys(scanned: &str) -> Vec<String> {
    if let Some(data) = scanned.strip_prefix("otpauth-migration://offline?data=") {
        return export(&plain(data.split('&').next().unwrap_or(""))).unwrap_or_default();
    }
    let secret = scanned
        .strip_prefix("otpauth://totp/")
        .and_then(|s| s.split(['?', '&']).find_map(|p| p.strip_prefix("secret=")));
    let numbers: Option<Vec<u8>> = secret.and_then(|s| {
        s.bytes()
            .map(|b| BASE32.iter().position(|l| *l == b).map(|n| n as u8))
            .collect()
    });
    numbers
        .and_then(|n| key::from_numbers(&n))
        .into_iter()
        .collect()
}

/// %2B and the like.
fn plain(s: &str) -> Vec<u8> {
    let (b, mut out, mut i) = (s.as_bytes(), vec![], 0);
    while i < b.len() {
        let two = b
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok());
        match two.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(c) if b[i] == b'%' => {
                out.push(c);
                i += 3;
            }
            _ => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    out
}

fn export(data: &[u8]) -> Result<Vec<String>> {
    let Ok(all) = STANDARD.decode(data).or_else(|_| URL_SAFE.decode(data)) else {
        return fail("This picture cannot be read.");
    };
    let mut found = vec![];
    // Field 1, again and again: one account each. In it, field 1 is the secret.
    for account in parts(&all).unwrap_or_default() {
        for secret in parts(account).unwrap_or_default() {
            if let Ok(b) = <[u8; 20]>::try_from(secret) {
                found.push(key::from_bytes(&b));
            }
        }
    }
    Ok(found)
}

/// The byte fields with the number 1 of a protobuf message.
fn parts(mut b: &[u8]) -> Option<Vec<&[u8]>> {
    fn number(b: &mut &[u8]) -> Option<u64> {
        let mut n = 0u64;
        for i in 0..10 {
            let (c, rest) = b.split_first()?;
            *b = rest;
            n |= u64::from(c & 127) << (7 * i).min(63);
            if c & 128 == 0 {
                return Some(n);
            }
        }
        None
    }
    let mut all = vec![];
    while !b.is_empty() {
        let tag = number(&mut b)?;
        match tag & 7 {
            0 => {
                number(&mut b)?;
            }
            2 => {
                let long = usize::try_from(number(&mut b)?).ok()?;
                if long > b.len() {
                    return None;
                }
                let (part, rest) = b.split_at(long);
                b = rest;
                if tag >> 3 == 1 {
                    all.push(part);
                }
            }
            _ => return None,
        }
    }
    Some(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_digits_are_those_of_the_standard() {
        // RFC 6238, appendix B, cut to six digits.
        let secret = b"12345678901234567890";
        for (time, code) in [
            (59, "287082"),
            (1111111109, "081804"),
            (20000000000, "353130"),
        ] {
            assert_eq!(digits(secret, time / 30), code);
        }
        let k = key::from_bytes(secret);
        assert!(fits(&k, "287 082", 59).unwrap());
        assert!(fits(&k, "287082", 100).unwrap(), "a slow clock");
        assert!(!fits(&k, "287082", 300).unwrap());
        assert!(!fits(&k, "", 59).unwrap());
    }

    #[test]
    fn the_phone_gives_the_key_back() {
        let k = key::new().unwrap();
        assert_eq!(keys(&link(&k).unwrap()), std::slice::from_ref(&k));
        let (size, path) = picture(&k).unwrap();
        assert!(size > 20 && path.len() > 500);

        // An export as Google Authenticator writes it, with a stranger in it.
        let field = |n: u8, b: &[u8]| [&[n << 3 | 2, b.len() as u8], b].concat();
        let account = |s: &[u8], name: &str| {
            let body = [
                field(1, s),
                field(2, name.as_bytes()),
                vec![0x20, 1, 0x28, 1, 0x30, 2],
            ];
            field(1, &body.concat())
        };
        let ours = key::bytes(&k).unwrap();
        let all = [
            account(b"0123456789", "a mail"),
            account(&ours, "TwinGit:Backup key"),
            vec![0x10, 1, 0x18, 1, 0x20, 0, 0x28, 200, 1],
        ]
        .concat();
        let data = STANDARD
            .encode(&all)
            .replace('+', "%2B")
            .replace('/', "%2F")
            .replace('=', "%3D");
        let scanned = format!("otpauth-migration://offline?data={data}");
        assert_eq!(keys(&scanned), [k]);
        // Nonsense and cut-off pictures give nothing and do not crash.
        for n in 0..scanned.len() {
            keys(&scanned[..n]);
        }
        for i in 0..all.len() {
            let mut bad = all.clone();
            bad[i] ^= 0xff;
            let _ = export(STANDARD.encode(&bad).as_bytes());
        }
        assert!(keys("https://example.com").is_empty());
    }

    #[test]
    fn a_photo_of_the_picture_is_read() {
        let k = key::new().unwrap();
        let q = QrCode::encode_text(&link(&k).unwrap(), QrCodeEcc::Medium).unwrap();
        // An uncompressed grey picture (BMP), eight points for a square.
        let wide = (q.size() + 8) * 8;
        let mut dots = vec![];
        for y in (0..wide).rev() {
            for x in 0..wide {
                let dark = q.get_module(x / 8 - 4, y / 8 - 4);
                dots.extend([if dark { 30u8 } else { 225 }; 4]);
            }
        }
        let mut bmp = b"BM".to_vec();
        for n in [54 + dots.len() as u32, 0, 54, 40, wide as u32, wide as u32] {
            bmp.extend(n.to_le_bytes());
        }
        bmp.extend([1, 0, 32, 0]);
        bmp.extend([0u8; 24]);
        bmp.extend(&dots);
        let t = crate::tests::Temp::new("photo");
        let file = t.0.join("photo.bmp");
        std::fs::write(&file, bmp).unwrap();
        let read = crate::camera::read(&file).unwrap();
        assert_eq!(read.iter().flat_map(|s| keys(s)).collect::<Vec<_>>(), [k]);
        std::fs::write(&file, "no picture").unwrap();
        assert!(crate::camera::read(&file).is_err());
    }
}
