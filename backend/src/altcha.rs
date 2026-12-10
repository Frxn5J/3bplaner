//! Proof of work, in the scheme Altcha uses: no third party, no account, no domain.
//!
//! The server hands out a challenge: a hash of `salt + secret number`, signed with a key only the
//! server knows. The browser finds the number by trying them one by one, which takes a moment of
//! CPU, and sends it back with the challenge. So every report costs some work, and a script that
//! does not do that work is refused.
//!
//! * The key is random and lives in memory; restarting the server voids pending challenges.
//! * A challenge is tied to the address it was issued to and expires after `VALID_FOR` seconds.
//! * Each one works once: the signatures already spent are remembered until they would expire.
//!
//! It makes automation cost something. It does not prove that a person is behind the browser: a
//! program written for this can solve it quickly.

use crate::common::{Error, Limiter, Res, check_rate, client_ip, ip_key, trust_proxy_from_env};
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

const ALGORITHM: &str = "SHA-256";
/// The secret number is somewhere in `0..=MAX_NUMBER`: about half of that many hashes on average.
const MAX_NUMBER: u64 = 200_000;
const VALID_FOR: u64 = 5 * 60;
const CHALLENGES_PER_WINDOW: usize = 60;
const TOO_MANY: &str = "Pediste muchas verificaciones seguidas. Intenta más tarde.";
const MAX_PAYLOAD: usize = 1024;
const FAILED: &str = "No pudimos comprobar tu solicitud. Intenta de nuevo.";

type HmacSha256 = Hmac<Sha256>;

#[derive(Clone)]
pub struct Altcha {
    inner: Arc<Inner>,
}

struct Inner {
    key: [u8; 32],
    max_number: u64,
    /// Signature of each spent challenge -> when it stops being valid anyway.
    spent: Mutex<HashMap<String, u64>>,
    #[cfg(test)]
    enabled: bool,
}

#[derive(Serialize, Debug)]
pub struct Challenge {
    algorithm: &'static str,
    challenge: String,
    salt: String,
    signature: String,
    maxnumber: u64,
}

/// What the browser sends back, as base64 of this JSON.
#[derive(Deserialize)]
struct Solution {
    algorithm: String,
    challenge: String,
    salt: String,
    signature: String,
    number: u64,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Bytes from the operating system's random number generator.
fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    fill_random(&mut bytes);
    bytes
}

#[cfg(unix)]
fn fill_random(buf: &mut [u8]) {
    use std::io::Read;
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(buf))
        .expect("the operating system provides random numbers");
}

#[cfg(windows)]
fn fill_random(buf: &mut [u8]) {
    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptGenRandom(algorithm: *mut std::ffi::c_void, buffer: *mut u8, len: u32, flags: u32) -> i32;
    }
    const USE_SYSTEM_PREFERRED_RNG: u32 = 2;
    // SAFETY: `buf` is valid for `len` bytes and the call writes at most that many. With the
    // system-preferred flag the algorithm handle must be null.
    let status = unsafe {
        BCryptGenRandom(std::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32, USE_SYSTEM_PREFERRED_RNG)
    };
    assert_eq!(status, 0, "the operating system provides random numbers");
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 || !text.is_ascii() {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok()).collect()
}

fn sha256_text(text: &str) -> String {
    hex(&Sha256::digest(text.as_bytes()))
}

/// Short tag of the address a challenge was issued to; part of the salt, so it cannot be changed.
fn ip_tag(ip: IpAddr) -> String {
    ip_key(ip)[..16].to_string()
}

impl Altcha {
    pub fn new() -> Self {
        Self::with(random_bytes(), MAX_NUMBER)
    }

    fn with(key: [u8; 32], max_number: u64) -> Self {
        Self {
            inner: Arc::new(Inner {
                key,
                max_number,
                spent: Mutex::new(HashMap::new()),
                #[cfg(test)]
                enabled: true,
            }),
        }
    }

    fn sign(&self, challenge: &str) -> HmacSha256 {
        let mut mac = HmacSha256::new_from_slice(&self.inner.key).expect("HMAC takes keys of any size");
        mac.update(challenge.as_bytes());
        mac
    }

    pub fn issue(&self, ip: IpAddr) -> Challenge {
        self.issue_at(ip, now())
    }

    fn issue_at(&self, ip: IpAddr, now: u64) -> Challenge {
        let number = u64::from_be_bytes(random_bytes()) % (self.inner.max_number + 1);
        let salt = format!("{}?expires={}&ip={}", hex(&random_bytes::<12>()), now + VALID_FOR, ip_tag(ip));
        let challenge = sha256_text(&format!("{salt}{number}"));
        let signature = hex(&self.sign(&challenge).finalize().into_bytes());
        Challenge { algorithm: ALGORITHM, challenge, salt, signature, maxnumber: self.inner.max_number }
    }

    /// Accepts the request only with a solution to a challenge this server issued to `ip`, that has
    /// not expired and has not been used before.
    pub fn verify(&self, solution: Option<&str>, ip: IpAddr) -> Res<()> {
        self.verify_at(solution, ip, now())
    }

    fn verify_at(&self, solution: Option<&str>, ip: IpAddr, now: u64) -> Res<()> {
        #[cfg(test)]
        if !self.inner.enabled {
            return Ok(());
        }
        let fail = || Error::Bad(FAILED.into());

        let solution = solution.filter(|s| !s.is_empty() && s.len() <= MAX_PAYLOAD).ok_or_else(fail)?;
        let raw = STANDARD.decode(solution).map_err(|_| fail())?;
        let s: Solution = serde_json::from_slice(&raw).map_err(|_| fail())?;
        if s.algorithm != ALGORITHM {
            return Err(fail());
        }

        // Ours and untouched.
        let signature = from_hex(&s.signature).ok_or_else(fail)?;
        self.sign(&s.challenge).verify_slice(&signature).map_err(|_| fail())?;

        // Still valid, and issued to this sender.
        let (_, params) = s.salt.split_once('?').ok_or_else(fail)?;
        let param = |name: &str| params.split('&').find_map(|p| p.strip_prefix(name)?.strip_prefix('='));
        let expires: u64 = param("expires").and_then(|v| v.parse().ok()).ok_or_else(fail)?;
        if expires < now {
            return Err(Error::Bad("La verificación caducó. Intenta de nuevo.".into()));
        }
        if param("ip") != Some(ip_tag(ip).as_str()) {
            return Err(fail());
        }

        // The work was done.
        if sha256_text(&format!("{}{}", s.salt, s.number)) != s.challenge {
            return Err(fail());
        }

        // Once only.
        let mut spent = self.inner.spent.lock().map_err(|_| Error::Internal(anyhow::anyhow!("altcha poisoned")))?;
        spent.retain(|_, until| *until >= now);
        if spent.insert(s.signature, expires).is_some() {
            return Err(fail());
        }
        Ok(())
    }

    /// For tests of other modules: accepts everything, as if the work had been done.
    #[cfg(test)]
    pub fn off() -> Self {
        let mut altcha = Self::with([0; 32], 10);
        Arc::get_mut(&mut altcha.inner).expect("just created").enabled = false;
        altcha
    }

    /// For tests: the same checks with a number small enough to find instantly.
    #[cfg(test)]
    pub fn easy() -> Self {
        Self::with(random_bytes(), 50)
    }
}

/// For tests: does what the browser does with a challenge and returns what it would send.
#[cfg(test)]
pub fn solve(challenge: &Challenge) -> String {
    let number = (0..=challenge.maxnumber)
        .find(|n| sha256_text(&format!("{}{n}", challenge.salt)) == challenge.challenge)
        .expect("the challenge has a solution");
    STANDARD.encode(
        serde_json::json!({
            "algorithm": challenge.algorithm,
            "challenge": challenge.challenge,
            "salt": challenge.salt,
            "signature": challenge.signature,
            "number": number,
        })
        .to_string(),
    )
}

// ---- endpoint --------------------------------------------------------------

#[derive(Clone)]
struct Endpoint {
    altcha: Altcha,
    limiter: Limiter,
    trust_proxy: bool,
}

pub fn router(altcha: Altcha) -> Router {
    let state = Endpoint { altcha, limiter: Limiter::default(), trust_proxy: trust_proxy_from_env() };
    Router::new().route("/api/altcha/challenge", get(challenge)).with_state(state)
}

async fn challenge(
    State(app): State<Endpoint>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: axum::http::HeaderMap,
) -> Res<Response> {
    let ip = client_ip(&headers, addr.ip(), app.trust_proxy);
    check_rate(&app.limiter, ip, CHALLENGES_PER_WINDOW, TOO_MANY)?;
    Ok(([(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))], Json(app.altcha.issue(ip))).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    const IP: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(203, 0, 113, 9));
    const OTHER: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(203, 0, 113, 10));

    fn bad(r: Res<()>) -> bool {
        matches!(r, Err(Error::Bad(_)))
    }

    #[test]
    fn a_solved_challenge_is_accepted_once() {
        let altcha = Altcha::easy();
        let proof = solve(&altcha.issue(IP));
        assert!(altcha.verify(Some(&proof), IP).is_ok());
        assert!(bad(altcha.verify(Some(&proof), IP)), "the same proof cannot be used twice");
    }

    #[test]
    fn rejects_missing_and_garbage() {
        let altcha = Altcha::easy();
        assert!(bad(altcha.verify(None, IP)));
        assert!(bad(altcha.verify(Some(""), IP)));
        assert!(bad(altcha.verify(Some("not base64 !!"), IP)));
        assert!(bad(altcha.verify(Some(&STANDARD.encode("{}")), IP)));
        assert!(bad(altcha.verify(Some(&"A".repeat(MAX_PAYLOAD + 1)), IP)));
    }

    #[test]
    fn a_challenge_belongs_to_the_address_it_was_issued_to() {
        let altcha = Altcha::easy();
        let proof = solve(&altcha.issue(IP));
        assert!(bad(altcha.verify(Some(&proof), OTHER)));
        assert!(altcha.verify(Some(&proof), IP).is_ok(), "a failed try does not burn it");
    }

    #[test]
    fn challenges_expire() {
        let altcha = Altcha::easy();
        let proof = solve(&altcha.issue_at(IP, 1_000));
        assert!(bad(altcha.verify_at(Some(&proof), IP, 1_000 + VALID_FOR + 1)));
        assert!(altcha.verify_at(Some(&proof), IP, 1_000 + VALID_FOR).is_ok());
    }

    #[test]
    fn a_challenge_from_another_server_is_rejected() {
        let proof = solve(&Altcha::easy().issue(IP));
        assert!(bad(Altcha::easy().verify(Some(&proof), IP)), "different key, different signature");
    }

    #[test]
    fn the_work_must_match_and_the_challenge_cannot_be_edited() {
        let altcha = Altcha::easy();
        let c = altcha.issue(IP);
        let edit = |f: &dyn Fn(&mut serde_json::Value)| {
            let mut v: serde_json::Value = serde_json::from_slice(&STANDARD.decode(solve(&c)).unwrap()).unwrap();
            f(&mut v);
            STANDARD.encode(v.to_string())
        };

        let wrong_number = edit(&|v| v["number"] = (v["number"].as_u64().unwrap() + 1).into());
        assert!(bad(altcha.verify(Some(&wrong_number), IP)), "a number that does not hash to the challenge");

        // Someone who made up an easy challenge and signed nothing.
        let forged = edit(&|v| {
            let salt = format!("x?expires={}&ip={}", now() + 60, ip_tag(IP));
            v["challenge"] = sha256_text(&format!("{salt}1")).into();
            v["salt"] = salt.into();
            v["number"] = 1.into();
        });
        assert!(bad(altcha.verify(Some(&forged), IP)), "not signed by this server");

        let longer_life = edit(&|v| {
            let salt = v["salt"].as_str().unwrap().replace("expires=", "expires=9");
            v["salt"] = salt.into();
        });
        assert!(bad(altcha.verify(Some(&longer_life), IP)), "the salt is part of the hash");
        assert!(altcha.verify(Some(&solve(&c)), IP).is_ok(), "the untouched one still works");
    }

    #[test]
    fn hex_round_trips() {
        assert_eq!(from_hex(&hex(&[0, 1, 254, 255])), Some(vec![0, 1, 254, 255]));
        assert_eq!(from_hex("abc"), None);
        assert_eq!(from_hex("zz"), None);
        assert_eq!(from_hex("é1"), None);
    }
}
