//! Prices reported by people. The catalog does not show prices, so they come from the community.
//!
//! * A product shows a price range once at least `FIRST_RANGE_MIN` people reported similar prices
//!   (30, 29.90 and 31 become the range 29.90 - 31.00).
//! * Once there is a range, a price inside it just confirms it. Only when `NEW_RANGE_MIN` people
//!   report similar prices that are all higher (or all lower) than the range does a new range
//!   replace it, built from those prices. A few odd reports never move a range on their own.
//! * "Similar" means the highest price is at most 20% above the lowest of the group.
//! * Each device counts once per product (reporting again replaces its previous price).

use crate::common::{
    Error, Limiter, Res, bad, check_rate, client_ip, device_token, sha256_hex, trust_proxy_from_env,
};
use axum::extract::{ConnectInfo, Path, State};
use axum::http::HeaderMap;
use axum::routing::post;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use sqlx::{SqliteConnection, SqlitePool};
use std::net::SocketAddr;

/// People that must agree before a product shows its first range.
const FIRST_RANGE_MIN: usize = 3;
/// People that must agree on a higher (or lower) price before it replaces the current range.
const NEW_RANGE_MIN: usize = 5;
/// Prices are "similar" when `highest * 100 <= lowest * SIMILAR_PERCENT`.
const SIMILAR_PERCENT: i64 = 120;
const MAX_CENTS: i64 = 10_000_000;
const REPORTS_PER_WINDOW: usize = 30;
const TOO_MANY: &str = "Enviaste muchos precios seguidos. Intenta más tarde.";
const NO_PRODUCT: &str = "El producto no existe.";

#[derive(Clone)]
struct Prices {
    pool: SqlitePool,
    limiter: Limiter,
    trust_proxy: bool,
}

pub fn router(pool: SqlitePool) -> Router {
    let state = Prices { pool, limiter: Limiter::default(), trust_proxy: trust_proxy_from_env() };
    Router::new().route("/api/products/{id}/prices", post(report)).with_state(state)
}

/// Identifies a device for price reports. Kept apart from the community-recipes identity.
pub fn reporter_hash(headers: &HeaderMap) -> Option<String> {
    device_token(headers).ok().map(|t| sha256_hex(&format!("price:{t}")))
}

// ---- the rule --------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct Pending {
    /// Ascending with arrival order.
    id: i64,
    cents: i64,
}

/// The biggest group of at least `min` similar prices, as report ids. Ties go to the lower group.
fn find_cluster(reports: &[Pending], min: usize) -> Option<Vec<i64>> {
    let mut sorted = reports.to_vec();
    sorted.sort_by_key(|r| (r.cents, r.id));

    let mut best: Option<(usize, usize)> = None;
    let mut end = 0;
    for start in 0..sorted.len() {
        end = end.max(start);
        while end + 1 < sorted.len() && sorted[end + 1].cents * 100 <= sorted[start].cents * SIMILAR_PERCENT {
            end += 1;
        }
        let len = end - start + 1;
        if len >= min && best.is_none_or(|(_, best_len)| len > best_len) {
            best = Some((start, len));
        }
    }
    best.map(|(start, len)| sorted[start..start + len].iter().map(|r| r.id).collect())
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
        let rows: Vec<(i64, i64)> =
            sqlx::query_as("SELECT id, cents FROM price_reports WHERE product_id = ? AND range_id IS NULL ORDER BY id")
                .bind(product_id)
                .fetch_all(&mut *conn)
                .await?;
        let pending: Vec<Pending> = rows.into_iter().map(|(id, cents)| Pending { id, cents }).collect();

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
                let higher: Vec<Pending> = pending.iter().copied().filter(|p| p.cents > hi).collect();
                let lower: Vec<Pending> = pending.iter().copied().filter(|p| p.cents < lo).collect();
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
    check_rate(&app.limiter, client_ip(&headers, addr.ip(), app.trust_proxy), REPORTS_PER_WINDOW, TOO_MANY)?;

    let mut tx = app.pool.begin().await?;
    sqlx::query(
        "INSERT INTO price_reports (product_id, cents, reporter_hash, created_at) \
         VALUES (?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ','now')) \
         ON CONFLICT(product_id, reporter_hash) DO UPDATE SET \
           cents = excluded.cents, created_at = excluded.created_at, range_id = NULL",
    )
    .bind(product_id)
    .bind(cents)
    .bind(&reporter)
    .execute(&mut *tx)
    .await?;
    recompute(&mut tx, product_id).await?;

    let range: Option<(i64, i64, i64)> = sqlx::query_as(
        "SELECT min_cents, max_cents, (SELECT COUNT(*) FROM price_reports WHERE range_id = price_ranges.id) \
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
        prices.iter().enumerate().map(|(i, &cents)| Pending { id: i as i64 + 1, cents }).collect()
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

    async fn app() -> Router {
        let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        crate::db::init_schema(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO products (id, name, slug, permalink, first_seen_at, last_seen_at) \
             VALUES (7, 'Salsa verde', 'salsa', 'x', 't', 't')",
        )
        .execute(&pool)
        .await
        .unwrap();
        router(pool)
    }

    fn token(n: u32) -> String {
        format!("{n:0>32}")
    }

    async fn send(app: &Router, product: i64, token: Option<String>, body: Value) -> (StatusCode, Value) {
        let mut req = Request::builder()
            .method("POST")
            .uri(format!("/api/products/{product}/prices"))
            .header("content-type", "application/json");
        if let Some(t) = token {
            req = req.header(TOKEN_HEADER, t);
        }
        let mut req = req.body(Body::from(body.to_string())).unwrap();
        req.extensions_mut().insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 1))));
        let res = app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    /// Reports `price` (pesos) from device number `n` and returns the range shown afterwards.
    async fn report_price(app: &Router, n: u32, price: f64) -> Option<(i64, i64, i64)> {
        let (status, body) = send(app, 7, Some(token(n)), json!({ "price": price })).await;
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
        assert_eq!(send(&app, 7, t(), json!({ "price": 0 })).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(send(&app, 7, t(), json!({ "price": -5 })).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(send(&app, 7, t(), json!({ "price": 1e12 })).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(send(&app, 7, None, json!({ "price": 10 })).await.0, StatusCode::BAD_REQUEST, "no device token");
        assert_eq!(send(&app, 999, t(), json!({ "price": 10 })).await.0, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn limits_how_many_reports_one_address_can_send() {
        let app = app().await;
        for n in 1..=REPORTS_PER_WINDOW as u32 {
            assert_eq!(send(&app, 7, Some(token(n)), json!({ "price": 30 })).await.0, StatusCode::OK);
        }
        let over = REPORTS_PER_WINDOW as u32 + 1;
        assert_eq!(send(&app, 7, Some(token(over)), json!({ "price": 30 })).await.0, StatusCode::TOO_MANY_REQUESTS);
    }
}
