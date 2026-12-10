//! Prices reported by people. The catalog does not show prices, so they come from the community.
//!
//! * A product shows a price range once at least `FIRST_RANGE_MIN` people reported similar prices
//!   (30, 29.90 and 31 become the range 29.90 - 31.00).
//! * Once there is a range, a price inside it just confirms it. Only when `NEW_RANGE_MIN` people
//!   report similar prices that are all higher (or all lower) than the range does a new range
//!   replace it, built from those prices. A few odd reports never move a range on their own.
//! * "Similar" means the highest price is at most 20% above the lowest of the group.
//! * Each device counts once per product (reporting again replaces its previous price).
//! * People are counted by network address and by browser fingerprint, not by device token: a token
//!   is free to make up, so one person could otherwise play several voters. The number of people
//!   behind some reports is the smaller of "different addresses" and "different fingerprints"
//!   (an IPv6 address counts by its /64). Changing only the address, or only the browser, is
//!   still one voice. The fingerprint is a weak signal: phones of the same model can look alike,
//!   which counts them as one, and a program that calls the API directly can invent fingerprints.
//! * A range lasts only while `FIRST_RANGE_MIN` people still back it. If reporters change their
//!   price and the support drops, the range is withdrawn and its prices wait again.
//! * Each report carries a solved proof-of-work challenge (see `altcha`), so sending one costs
//!   some CPU.

use crate::altcha::Altcha;
use crate::common::{
    Error, Limiter, Res, bad, check_rate, client_ip, device_token, fingerprint_hash, ip_key, sha256_hex,
    trust_proxy_from_env,
};
use axum::extract::{ConnectInfo, Path, State};
use axum::http::HeaderMap;
use axum::routing::post;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use sqlx::{SqliteConnection, SqlitePool};
use std::collections::HashSet;
use std::net::SocketAddr;

/// People that must agree before a product shows its first range.
pub(crate) const FIRST_RANGE_MIN: usize = 3;
/// People that must agree on a higher (or lower) price before it replaces the current range.
pub(crate) const NEW_RANGE_MIN: usize = 5;
/// Prices are "similar" when `highest * 100 <= lowest * SIMILAR_PERCENT`.
const SIMILAR_PERCENT: i64 = 120;
pub(crate) const MAX_CENTS: i64 = 10_000_000;
const REPORTS_PER_WINDOW: usize = 30;
const TOO_MANY: &str = "Enviaste muchos precios seguidos. Intenta más tarde.";
const NO_PRODUCT: &str = "El producto no existe.";

#[derive(Clone)]
struct Prices {
    pool: SqlitePool,
    limiter: Limiter,
    trust_proxy: bool,
    altcha: Altcha,
}

pub fn router(pool: SqlitePool, altcha: Altcha) -> Router {
    let state = Prices { pool, limiter: Limiter::default(), trust_proxy: trust_proxy_from_env(), altcha };
    Router::new().route("/api/products/{id}/prices", post(report)).with_state(state)
}

/// Identifies a device for price reports. Kept apart from the community-recipes identity.
pub fn reporter_hash(headers: &HeaderMap) -> Option<String> {
    device_token(headers).ok().map(|t| sha256_hex(&format!("price:{t}")))
}

// ---- the rule --------------------------------------------------------------

#[derive(Clone, Debug)]
pub(crate) struct Pending {
    /// Ascending with arrival order.
    pub(crate) id: i64,
    pub(crate) cents: i64,
    /// Where it came from and from which browser. See the module docs for how they count.
    pub(crate) ip: String,
    pub(crate) fp: String,
}

/// How many people are behind these reports.
fn people(reports: &[Pending]) -> usize {
    let ips = reports.iter().map(|r| r.ip.as_str()).collect::<HashSet<_>>().len();
    let fps = reports.iter().map(|r| r.fp.as_str()).collect::<HashSet<_>>().len();
    ips.min(fps)
}

/// The group of similar prices backed by the most different people, if at least `min` of them,
/// as report ids. Ties go to the lower group.
pub(crate) fn find_cluster(reports: &[Pending], min: usize) -> Option<Vec<i64>> {
    let mut sorted = reports.to_vec();
    sorted.sort_by_key(|r| (r.cents, r.id));

    let mut best: Option<(usize, usize, usize)> = None; // (start, len, people)
    let mut end = 0;
    for start in 0..sorted.len() {
        end = end.max(start);
        while end + 1 < sorted.len() && sorted[end + 1].cents * 100 <= sorted[start].cents * SIMILAR_PERCENT {
            end += 1;
        }
        let window = &sorted[start..=end];
        let count = people(window);
        if count >= min && best.is_none_or(|(_, _, best_count)| count > best_count) {
            best = Some((start, window.len(), count));
        }
    }
    best.map(|(start, len, _)| sorted[start..start + len].iter().map(|r| r.id).collect())
}

async fn publish(conn: &mut SqliteConnection, product_id: i64, group: &[i64], cents: &[Pending]) -> Res<i64> {
    let prices: Vec<i64> = cents.iter().filter(|p| group.contains(&p.id)).map(|p| p.cents).collect();
    let (min, max) = (prices.iter().min().copied().unwrap_or(0), prices.iter().max().copied().unwrap_or(0));

    sqlx::query("UPDATE price_ranges SET active = 0 WHERE product_id = ? AND active = 1")
        .bind(product_id)
        .execute(&mut *conn)
        .await?;
    let range_id = sqlx::query(
        "INSERT INTO price_ranges (product_id, min_cents, max_cents, created_at) \
         VALUES (?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ','now'))",
    )
    .bind(product_id)
    .bind(min)
    .bind(max)
    .execute(&mut *conn)
    .await?
    .last_insert_rowid();

    for id in group {
        sqlx::query("UPDATE price_reports SET range_id = ? WHERE id = ?")
            .bind(range_id)
            .bind(id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(range_id)
}

/// Applies the rule to the reports that are not part of a range yet. Repeats while something
/// changes, because a new range can absorb reports that were waiting.
async fn recompute(conn: &mut SqliteConnection, product_id: i64) -> Res<()> {
    loop {
        let active: Option<(i64, i64, i64)> = sqlx::query_as(
            "SELECT id, min_cents, max_cents FROM price_ranges WHERE product_id = ? AND active = 1",
        )
        .bind(product_id)
        .fetch_optional(&mut *conn)
        .await?;
        // A range whose backers changed their price no longer says what people agree on.
        if let Some((range_id, _, _)) = active {
            let backers: i64 = sqlx::query_scalar(
                "SELECT MIN(COUNT(DISTINCT ip_hash), COUNT(DISTINCT fp_hash)) FROM price_reports WHERE range_id = ?",
            )
            .bind(range_id)
            .fetch_one(&mut *conn)
            .await?;
            if backers < FIRST_RANGE_MIN as i64 {
                sqlx::query("UPDATE price_ranges SET active = 0 WHERE id = ?").bind(range_id).execute(&mut *conn).await?;
                sqlx::query("UPDATE price_reports SET range_id = NULL WHERE range_id = ?")
                    .bind(range_id)
                    .execute(&mut *conn)
                    .await?;
                continue;
            }
        }

        let rows: Vec<(i64, i64, String, String)> = sqlx::query_as(
            "SELECT id, cents, COALESCE(ip_hash, reporter_hash), COALESCE(fp_hash, reporter_hash) \
             FROM price_reports WHERE product_id = ? AND range_id IS NULL ORDER BY id",
        )
        .bind(product_id)
        .fetch_all(&mut *conn)
        .await?;
        let pending: Vec<Pending> =
            rows.into_iter().map(|(id, cents, ip, fp)| Pending { id, cents, ip, fp }).collect();

        let mut changed = false;
        match active {
            Some((range_id, lo, hi)) => {
                for p in pending.iter().filter(|p| (lo..=hi).contains(&p.cents)) {
                    sqlx::query("UPDATE price_reports SET range_id = ? WHERE id = ?")
                        .bind(range_id)
                        .bind(p.id)
                        .execute(&mut *conn)
                        .await?;
                    changed = true;
                }
                let higher: Vec<Pending> = pending.iter().filter(|p| p.cents > hi).cloned().collect();
                let lower: Vec<Pending> = pending.iter().filter(|p| p.cents < lo).cloned().collect();
                let group = find_cluster(&higher, NEW_RANGE_MIN).or_else(|| find_cluster(&lower, NEW_RANGE_MIN));
                if let Some(group) = group {
                    publish(&mut *conn, product_id, &group, &pending).await?;
                    changed = true;
                }
            }
            None => {
                if let Some(group) = find_cluster(&pending, FIRST_RANGE_MIN) {
                    publish(&mut *conn, product_id, &group, &pending).await?;
                    changed = true;
                }
            }
        }
        if !changed {
            return Ok(());
        }
    }
}

// ---- endpoint --------------------------------------------------------------

#[derive(Deserialize)]
struct NewReport {
    /// In pesos, e.g. 29.9.
    price: f64,
    /// Solution to a challenge from `/api/altcha/challenge`.
    altcha: Option<String>,
    /// SHA-256 (hex) of what the browser reports about itself.
    fingerprint: Option<String>,
}

#[derive(Serialize)]
struct Range {
    min_cents: i64,
    max_cents: i64,
    reports: i64,
}

#[derive(Serialize)]
struct Reported {
    /// What the app should show now. Empty while not enough people agree.
    range: Option<Range>,
    your_price_cents: i64,
    /// People that must agree before a first range is shown.
    needed_for_first_range: usize,
}

async fn report(
    State(app): State<Prices>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(product_id): Path<i64>,
    Json(body): Json<NewReport>,
) -> Res<Json<Reported>> {
    let reporter = reporter_hash(&headers).ok_or_else(|| Error::Bad("Falta la identificación del dispositivo.".into()))?;
    let fingerprint = fingerprint_hash(body.fingerprint.as_deref())
        .ok_or_else(|| Error::Bad("Falta la identificación del dispositivo. Actualiza la app e intenta de nuevo.".into()))?;

    if !body.price.is_finite() {
        return bad("Precio inválido.");
    }
    let cents = (body.price * 100.0).round() as i64;
    if !(1..=MAX_CENTS).contains(&cents) {
        return bad("El precio debe estar entre $0.01 y $100,000.");
    }

    let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM products WHERE id = ? AND active = 1")
        .bind(product_id)
        .fetch_optional(&app.pool)
        .await?;
    if exists.is_none() {
        return Err(Error::NotFound(NO_PRODUCT));
    }

    // After the cheap checks, so invalid requests do not use up the allowance.
    let ip = client_ip(&headers, addr.ip(), app.trust_proxy);
    check_rate(&app.limiter, ip, REPORTS_PER_WINDOW, TOO_MANY)?;
    // Last of the checks: a solved challenge is spent as soon as it is accepted.
    app.altcha.verify(body.altcha.as_deref(), ip)?;

    let mut tx = app.pool.begin().await?;
    sqlx::query(
        "INSERT INTO price_reports (product_id, cents, reporter_hash, ip_hash, fp_hash, created_at) \
         VALUES (?, ?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ','now')) \
         ON CONFLICT(product_id, reporter_hash) DO UPDATE SET \
           cents = excluded.cents, ip_hash = excluded.ip_hash, fp_hash = excluded.fp_hash, \
           created_at = excluded.created_at, range_id = NULL",
    )
    .bind(product_id)
    .bind(cents)
    .bind(&reporter)
    .bind(ip_key(ip))
    .bind(&fingerprint)
    .execute(&mut *tx)
    .await?;
    recompute(&mut tx, product_id).await?;

    let range: Option<(i64, i64, i64)> = sqlx::query_as(
        "SELECT min_cents, max_cents, \
         (SELECT MIN(COUNT(DISTINCT ip_hash), COUNT(DISTINCT fp_hash)) FROM price_reports \
          WHERE range_id = price_ranges.id) \
         FROM price_ranges WHERE product_id = ? AND active = 1",
    )
    .bind(product_id)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;

    Ok(Json(Reported {
        range: range.map(|(min_cents, max_cents, reports)| Range { min_cents, max_cents, reports }),
        your_price_cents: cents,
        needed_for_first_range: FIRST_RANGE_MIN,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::TOKEN_HEADER;
    use axum::body::{Body, to_bytes};
    use axum::http::{Request, StatusCode};
    use serde_json::{Value, json};
    use sqlx::sqlite::SqlitePoolOptions;
    use tower::ServiceExt;

    fn pending(prices: &[i64]) -> Vec<Pending> {
        prices
            .iter()
            .enumerate()
            .map(|(i, &cents)| Pending { id: i as i64 + 1, cents, ip: format!("ip{i}"), fp: format!("fp{i}") })
            .collect()
    }

    #[test]
    fn cluster_counts_people_not_reports() {
        let mut reports = pending(&[3000, 2990, 3100]);
        for r in &mut reports {
            r.ip = "same".into();
        }
        assert_eq!(find_cluster(&reports, 3), None, "three reports from one address are one voice");
        reports[2].ip = "other".into();
        assert_eq!(find_cluster(&reports, 3), None, "two addresses are still not enough");
        reports[1].ip = "third".into();
        assert!(find_cluster(&reports, 3).is_some());
    }

    #[test]
    fn people_are_the_fewer_of_addresses_and_fingerprints() {
        let mut reports = pending(&[3000, 2990, 3100]);
        for r in &mut reports {
            r.fp = "same browser".into();
        }
        assert_eq!(people(&reports), 1, "three addresses but one browser: one person on a VPN");
        reports[1].fp = "second".into();
        assert_eq!(people(&reports), 2);
        reports[2].fp = "third".into();
        assert_eq!(people(&reports), 3);
        for r in &mut reports {
            r.ip = "same".into();
        }
        assert_eq!(people(&reports), 1, "three browsers behind one address");
    }

    #[test]
    fn fingerprints_must_be_a_sha256_in_hex() {
        let ok = "a".repeat(64);
        assert!(fingerprint_hash(Some(&ok)).is_some());
        assert_eq!(fingerprint_hash(Some(&ok)), fingerprint_hash(Some(&ok.to_uppercase())), "case does not matter");
        assert!(fingerprint_hash(Some(&"a".repeat(63))).is_none());
        assert!(fingerprint_hash(Some(&"g".repeat(64))).is_none());
        assert!(fingerprint_hash(Some("")).is_none());
        assert!(fingerprint_hash(None).is_none());
    }

    #[test]
    fn cluster_needs_enough_similar_prices() {
        assert_eq!(find_cluster(&pending(&[3000, 2990, 3100]), 3).map(|mut v| { v.sort(); v }), Some(vec![1, 2, 3]));
        assert_eq!(find_cluster(&pending(&[3000, 2990]), 3), None, "two are not enough");
        assert_eq!(find_cluster(&pending(&[3000, 5000, 7000]), 3), None, "far apart prices are not a group");
    }

    #[test]
    fn cluster_ignores_an_outlier_and_prefers_the_bigger_group() {
        let mut ids = find_cluster(&pending(&[3000, 30000, 2990, 3100]), 3).unwrap();
        ids.sort();
        assert_eq!(ids, vec![1, 3, 4], "the 300.00 typo is left out");
        // 20% rule: 36.00 is exactly 20% above 30.00, 36.01 is not.
        assert!(find_cluster(&pending(&[3000, 3300, 3600]), 3).is_some());
        assert!(find_cluster(&pending(&[3000, 3300, 3601]), 3).is_none());
    }

    /// The price rules, without the proof of work (it has its own tests below).
    async fn app() -> Router {
        app_with(Altcha::off()).await
    }

    async fn app_with(altcha: Altcha) -> Router {
        let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        crate::db::init_schema(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO products (id, name, slug, permalink, first_seen_at, last_seen_at) \
             VALUES (7, 'Salsa verde', 'salsa', 'x', 't', 't')",
        )
        .execute(&pool)
        .await
        .unwrap();
        router(pool, altcha)
    }

    #[tokio::test]
    async fn a_report_needs_a_solved_challenge_that_is_used_once() {
        let altcha = Altcha::easy();
        let app = app_with(altcha.clone()).await;
        let ip = [10, 0, 0, 1];
        let report = |proof: Option<String>| {
            let mut body = price_body(30.0, 1);
            body["altcha"] = json!(proof);
            send_from(&app, ip, 7, Some(token(1)), body)
        };
        let challenge = || altcha.issue(std::net::IpAddr::from(ip));

        assert_eq!(report(None).await.0, StatusCode::BAD_REQUEST, "no proof");
        assert_eq!(report(Some("forged".into())).await.0, StatusCode::BAD_REQUEST, "made up proof");

        let proof = crate::altcha::solve(&challenge());
        assert_eq!(report(Some(proof.clone())).await.0, StatusCode::OK);
        assert_eq!(report(Some(proof)).await.0, StatusCode::BAD_REQUEST, "the same proof twice");
        assert_eq!(report(Some(crate::altcha::solve(&challenge()))).await.0, StatusCode::OK, "a fresh one works");
    }

    #[tokio::test]
    async fn a_proof_for_another_address_is_refused() {
        let altcha = Altcha::easy();
        let app = app_with(altcha.clone()).await;
        let proof = crate::altcha::solve(&altcha.issue([10, 0, 0, 2].into()));
        let mut body = price_body(30.0, 1);
        body["altcha"] = json!(proof);
        assert_eq!(send_from(&app, [10, 0, 0, 1], 7, Some(token(1)), body).await.0, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn a_report_needs_a_fingerprint() {
        let app = app().await;
        let (status, _) = send(&app, 7, Some(token(1)), json!({ "price": 30 })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "no fingerprint");
        let (status, _) = send(&app, 7, Some(token(1)), json!({ "price": 30, "fingerprint": "short" })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "not a SHA-256");
    }

    fn token(n: u32) -> String {
        format!("{n:0>32}")
    }

    /// A browser fingerprint (SHA-256 in hex) for browser number `n`.
    fn fp(n: u32) -> String {
        format!("{n:0>64x}")
    }

    fn price_body(price: f64, browser: u32) -> Value {
        json!({ "price": price, "fingerprint": fp(browser) })
    }

    async fn send(app: &Router, product: i64, token: Option<String>, body: Value) -> (StatusCode, Value) {
        send_from(app, [127, 0, 0, 1], product, token, body).await
    }

    async fn send_from(
        app: &Router,
        ip: [u8; 4],
        product: i64,
        token: Option<String>,
        body: Value,
    ) -> (StatusCode, Value) {
        let mut req = Request::builder()
            .method("POST")
            .uri(format!("/api/products/{product}/prices"))
            .header("content-type", "application/json");
        if let Some(t) = token {
            req = req.header(TOKEN_HEADER, t);
        }
        let mut req = req.body(Body::from(body.to_string())).unwrap();
        req.extensions_mut().insert(ConnectInfo(SocketAddr::from((ip, 1))));
        let res = app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    /// Reports `price` (pesos) from device number `n`, which has its own address, and returns the
    /// range shown afterwards.
    async fn report_price(app: &Router, n: u32, price: f64) -> Option<(i64, i64, i64)> {
        report_price_from(app, [10, 0, 0, n as u8], n, price).await
    }

    /// Device `n` (its own token and browser) reporting from a given address.
    async fn report_price_from(app: &Router, ip: [u8; 4], n: u32, price: f64) -> Option<(i64, i64, i64)> {
        report_as(app, ip, n, n, price).await
    }

    async fn report_as(app: &Router, ip: [u8; 4], token_n: u32, browser: u32, price: f64) -> Option<(i64, i64, i64)> {
        let (status, body) = send_from(app, ip, 7, Some(token(token_n)), price_body(price, browser)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let r = &body["range"];
        r.is_object().then(|| (r["min_cents"].as_i64().unwrap(), r["max_cents"].as_i64().unwrap(), r["reports"].as_i64().unwrap()))
    }

    #[tokio::test]
    async fn three_similar_prices_make_the_first_range() {
        let app = app().await;
        assert_eq!(report_price(&app, 1, 30.0).await, None);
        assert_eq!(report_price(&app, 2, 29.90).await, None);
        assert_eq!(report_price(&app, 3, 31.0).await, Some((2990, 3100, 3)), "29.90 - 31.00 from 3 people");
    }

    #[tokio::test]
    async fn one_device_counts_once() {
        let app = app().await;
        for price in [30.0, 29.9, 31.0, 30.5] {
            assert_eq!(report_price(&app, 1, price).await, None, "a single device cannot make a range");
        }
    }

    #[tokio::test]
    async fn a_typo_does_not_spoil_the_range() {
        let app = app().await;
        report_price(&app, 1, 30.0).await;
        report_price(&app, 2, 300.0).await;
        report_price(&app, 3, 29.9).await;
        assert_eq!(report_price(&app, 4, 31.0).await, Some((2990, 3100, 3)));
    }

    #[tokio::test]
    async fn many_tokens_from_one_address_cannot_make_a_range() {
        let app = app().await;
        for (n, price) in [(1, 30.0), (2, 29.9), (3, 31.0), (4, 30.5), (5, 30.2)] {
            assert_eq!(report_price_from(&app, [10, 9, 9, 9], n, price).await, None, "token {n}");
        }
        // Two real, different people join: now three addresses agree, and the range counts them once each.
        assert_eq!(report_price(&app, 6, 30.0).await, None);
        assert_eq!(report_price(&app, 7, 30.0).await, Some((2990, 3100, 3)));
    }

    #[tokio::test]
    async fn one_browser_behind_many_addresses_cannot_make_a_range() {
        let app = app().await;
        // The same browser (fingerprint 1) switching address and token each time, as through a VPN.
        for (n, price) in [(1, 30.0), (2, 29.9), (3, 31.0), (4, 30.5), (5, 30.2)] {
            assert_eq!(report_as(&app, [10, 8, 8, n as u8], n, 1, price).await, None, "report {n}");
        }
        // Two other browsers join from their own addresses: now three people agree.
        assert_eq!(report_price(&app, 6, 30.0).await, None);
        assert_eq!(report_price(&app, 7, 30.0).await, Some((2990, 3100, 3)));
    }

    #[tokio::test]
    async fn a_range_is_withdrawn_when_its_backers_change_their_price() {
        let app = app().await;
        first_range(&app).await;
        // Two of the three change their mind: only one address backs the range now.
        report_price(&app, 1, 60.0).await;
        assert_eq!(report_price(&app, 2, 90.0).await, None, "no range with a single backer");
        // The old range does not come back by itself, but three agreeing addresses make a new one.
        assert_eq!(report_price(&app, 4, 61.0).await, None);
        let range = report_price(&app, 5, 62.0).await;
        assert_eq!(range, Some((6000, 6200, 3)), "the 60.00 - 62.00 group has the support");
    }

    #[tokio::test]
    async fn a_range_with_enough_backers_survives_one_change() {
        let app = app().await;
        first_range(&app).await;
        assert_eq!(report_price(&app, 4, 30.5).await, Some((2990, 3100, 4)));
        // One of four leaves: three still back it.
        assert_eq!(report_price(&app, 1, 80.0).await, Some((2990, 3100, 3)));
    }

    async fn first_range(app: &Router) {
        report_price(app, 1, 30.0).await;
        report_price(app, 2, 29.9).await;
        report_price(app, 3, 31.0).await;
    }

    #[tokio::test]
    async fn a_price_inside_the_range_confirms_it() {
        let app = app().await;
        first_range(&app).await;
        assert_eq!(report_price(&app, 4, 30.5).await, Some((2990, 3100, 4)));
    }

    #[tokio::test]
    async fn five_higher_prices_replace_the_range_and_fewer_do_not() {
        let app = app().await;
        first_range(&app).await;
        for (n, price) in [(4, 40.0), (5, 41.0), (6, 42.0), (7, 40.5)] {
            assert_eq!(report_price(&app, n, price).await.map(|r| (r.0, r.1)), Some((2990, 3100)), "4 higher prices are not enough");
        }
        let range = report_price(&app, 8, 41.5).await.map(|r| (r.0, r.1));
        assert_eq!(range, Some((4000, 4200)), "the 5th higher price creates the new range");
    }

    #[tokio::test]
    async fn higher_prices_that_disagree_do_not_make_a_range() {
        let app = app().await;
        first_range(&app).await;
        for (n, price) in [(4, 40.0), (5, 55.0), (6, 70.0), (7, 90.0), (8, 120.0)] {
            assert_eq!(report_price(&app, n, price).await.map(|r| (r.0, r.1)), Some((2990, 3100)));
        }
    }

    #[tokio::test]
    async fn five_lower_prices_also_replace_the_range() {
        let app = app().await;
        first_range(&app).await;
        let mut last = None;
        for (n, price) in [(4, 20.0), (5, 21.0), (6, 20.5), (7, 21.5), (8, 22.0)] {
            last = report_price(&app, n, price).await.map(|r| (r.0, r.1));
        }
        assert_eq!(last, Some((2000, 2200)));
    }

    #[tokio::test]
    async fn rejects_bad_requests() {
        let app = app().await;
        let t = || Some(token(1));
        assert_eq!(send(&app, 7, t(), price_body(0.0, 1)).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(send(&app, 7, t(), price_body(-5.0, 1)).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(send(&app, 7, t(), price_body(1e12, 1)).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(send(&app, 7, None, price_body(10.0, 1)).await.0, StatusCode::BAD_REQUEST, "no device token");
        assert_eq!(send(&app, 999, t(), price_body(10.0, 1)).await.0, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn limits_how_many_reports_one_address_can_send() {
        let app = app().await;
        for n in 1..=REPORTS_PER_WINDOW as u32 {
            assert_eq!(send(&app, 7, Some(token(n)), price_body(30.0, n)).await.0, StatusCode::OK);
        }
        let over = REPORTS_PER_WINDOW as u32 + 1;
        assert_eq!(send(&app, 7, Some(token(over)), price_body(30.0, over)).await.0, StatusCode::TOO_MANY_REQUESTS);
    }
}
