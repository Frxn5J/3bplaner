//! Pieces shared by the endpoints that people write to (community recipes, price reports).

use axum::Json;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const TOKEN_HEADER: &str = "x-owner-token";
pub const WINDOW: Duration = Duration::from_secs(60 * 60);

pub type Limiter = Arc<Mutex<HashMap<IpAddr, VecDeque<Instant>>>>;

pub enum Error {
    Bad(String),
    Forbidden,
    NotFound(&'static str),
    TooMany(&'static str),
    /// Something this request depends on is not answering: try again later.
    Unavailable(&'static str),
    Internal(anyhow::Error),
}

impl<E: Into<anyhow::Error>> From<E> for Error {
    fn from(e: E) -> Self {
        Self::Internal(e.into())
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            Self::Bad(m) => (StatusCode::BAD_REQUEST, m),
            Self::Forbidden => (StatusCode::FORBIDDEN, "No puedes modificar esto.".into()),
            Self::NotFound(m) => (StatusCode::NOT_FOUND, m.into()),
            Self::TooMany(m) => (StatusCode::TOO_MANY_REQUESTS, m.into()),
            Self::Unavailable(m) => (StatusCode::SERVICE_UNAVAILABLE, m.into()),
            Self::Internal(e) => {
                tracing::error!("request failed: {e:#}");
                (StatusCode::INTERNAL_SERVER_ERROR, "Error interno.".into())
            }
        };
        (status, Json(serde_json::json!({ "error": message }))).into_response()
    }
}

pub type Res<T> = Result<T, Error>;

pub fn bad<T>(message: &str) -> Res<T> {
    Err(Error::Bad(message.into()))
}

/// Behind a reverse proxy every request comes from the proxy's address, so the real client is
/// read from `X-Real-IP`. Only turn this on when the proxy always sets that header and the
/// backend cannot be reached directly (see TRUST_PROXY in DEPLOY.md).
pub fn trust_proxy_from_env() -> bool {
    std::env::var("TRUST_PROXY").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

/// The random per-device id sent by the app. No accounts: this is the only identity there is.
pub fn device_token(headers: &HeaderMap) -> Res<&str> {
    let token = headers.get(TOKEN_HEADER).and_then(|v| v.to_str().ok()).unwrap_or("");
    if !(16..=128).contains(&token.len()) || !token.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return bad("Falta la identificación del dispositivo.");
    }
    Ok(token)
}

pub fn sha256_hex(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

pub fn client_ip(headers: &HeaderMap, peer: IpAddr, trust_proxy: bool) -> IpAddr {
    if trust_proxy {
        if let Some(ip) = headers.get("x-real-ip").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse().ok()) {
            return ip;
        }
    }
    peer
}

/// What the app sends to identify the browser: a SHA-256 in hex. Returns it hashed once more, so
/// what is stored is not what the browser sent. `None` if it is not in that shape.
pub fn fingerprint_hash(raw: Option<&str>) -> Option<String> {
    let raw = raw?.trim();
    (raw.len() == 64 && raw.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| sha256_hex(&format!("fp:{}", raw.to_ascii_lowercase())))
}

/// Hash of a sender's network address. IPv6 is cut to its /64, the block one connection normally
/// owns, so rotating inside it does not look like a new sender.
pub fn ip_key(ip: IpAddr) -> String {
    let net = match ip.to_canonical() {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => {
            let s = v6.segments();
            format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
        }
    };
    sha256_hex(&format!("ip:{net}"))
}

/// Allows `max` actions per address per hour. Each endpoint keeps its own `Limiter`.
pub fn check_rate(limiter: &Limiter, ip: IpAddr, max: usize, too_many: &'static str) -> Res<()> {
    let mut map = limiter.lock().map_err(|_| Error::Internal(anyhow::anyhow!("limiter poisoned")))?;
    let now = Instant::now();
    if map.len() > 10_000 {
        // Forget addresses that have not acted within the window, so the map cannot grow forever.
        map.retain(|_, hits| hits.back().is_some_and(|t| now.duration_since(*t) <= WINDOW));
    }
    let hits = map.entry(ip).or_default();
    while hits.front().is_some_and(|t| now.duration_since(*t) > WINDOW) {
        hits.pop_front();
    }
    if hits.len() >= max {
        return Err(Error::TooMany(too_many));
    }
    hits.push_back(now);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn ipv6_counts_by_its_64_block() {
        let ip = |s: &str| ip_key(s.parse().unwrap());
        assert_eq!(ip("2001:db8:1:2::1"), ip("2001:db8:1:2:ffff::9"), "same /64");
        assert_ne!(ip("2001:db8:1:2::1"), ip("2001:db8:1:3::1"), "other /64");
        assert_eq!(ip("::ffff:203.0.113.9"), ip("203.0.113.9"), "mapped IPv4 is the same address");
    }

    #[test]
    fn client_ip_only_trusts_the_header_when_told_to() {
        let peer: IpAddr = "10.0.0.5".parse().unwrap();
        let mut h = HeaderMap::new();
        h.insert("x-real-ip", HeaderValue::from_static("203.0.113.9"));
        assert_eq!(client_ip(&h, peer, false), peer, "a client must not be able to pick its own address");
        assert_eq!(client_ip(&h, peer, true), "203.0.113.9".parse::<IpAddr>().unwrap());
        h.insert("x-real-ip", HeaderValue::from_static("not an ip"));
        assert_eq!(client_ip(&h, peer, true), peer, "garbage falls back to the real peer");
    }
}
