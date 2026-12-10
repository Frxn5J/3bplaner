//! "Los irrepetibles": offers from the store's section of one-off products. They are not in the
//! catalog, so people post them: a photo, a description and the price they saw.
//!
//! * Others can say "I saw it too". Then they say if it was at the same price or another one.
//! * The poster's price and each of those answers are prices, and they make a range the same way
//!   prices of catalog products do (see `prices`): three different people with similar prices make
//!   one, five higher or lower ones replace it, and it is withdrawn if it loses its backers.
//! * While no range exists, the price shown is the one that was posted.
//! * Posting and answering carry the same protection as recipes and prices: proof of work, a
//!   fingerprint, limits, a text filter, a checked photo, reports, and blocked devices.

use crate::altcha::Altcha;
use crate::common::{
    Error, Limiter, Res, bad, check_rate, client_ip, fingerprint_hash, ip_key, sha256_hex, trust_proxy_from_env,
};
use crate::community::{REASONS, check_text, clean_steps, decode_photo, is_blocked, owner_hash, public_photo};
use crate::photo_check::PhotoCheck;
use crate::prices::{FIRST_RANGE_MIN, MAX_CENTS, NEW_RANGE_MIN, Pending, find_cluster};
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, QueryBuilder, Sqlite, SqliteConnection, SqlitePool};
use std::net::SocketAddr;

const MAX_BODY: usize = 700_000;
const DESCRIPTION_MIN: usize = 8;
const DESCRIPTION_MAX: usize = 400;
const POSTS_PER_WINDOW: usize = 5;
const DEVICE_POSTS_PER_DAY: i64 = 10;
const GLOBAL_POSTS_PER_DAY: i64 = 300;
const SEEN_PER_WINDOW: usize = 30;
const REPORTS_PER_WINDOW: usize = 20;
/// Different people (by address and by browser) that must report an offer to hide it.
const HIDE_AFTER_PEOPLE: i64 = 3;

const TOO_MANY_POSTS: &str = "Publicaste muchas ofertas seguidas. Intenta más tarde.";
const TOO_MANY_TODAY: &str = "Llegaste al límite de ofertas por hoy. Intenta mañana.";
const FULL: &str = "Hoy se publicaron muchas ofertas. Intenta mañana.";
const TOO_MANY_SEEN: &str = "Respondiste a muchas ofertas seguidas. Intenta más tarde.";
const TOO_MANY_REPORTS: &str = "Enviaste muchos reportes seguidos. Intenta más tarde.";
const NO_ITEM: &str = "La oferta no existe.";
const BLOCKED: &str = "No puedes publicar en la comunidad.";
const NO_DEVICE: &str = "Falta la identificación del dispositivo. Actualiza la app e intenta de nuevo.";

#[derive(Clone)]
struct Irrepetibles {
    pool: SqlitePool,
    altcha: Altcha,
    photo_check: PhotoCheck,
    limiter: Limiter,
    seen_limiter: Limiter,
    report_limiter: Limiter,
    trust_proxy: bool,
}

pub fn router(pool: SqlitePool, altcha: Altcha, photo_check: PhotoCheck) -> Router {
    let state = Irrepetibles {
        pool,
        altcha,
        photo_check,
        limiter: Limiter::default(),
        seen_limiter: Limiter::default(),
        report_limiter: Limiter::default(),
        trust_proxy: trust_proxy_from_env(),
    };
    Router::new()
        .route("/api/irrepetibles", get(list).post(create).layer(DefaultBodyLimit::max(MAX_BODY)))
        .route("/api/irrepetibles/{id}", get(detail).delete(remove))
        .route("/api/irrepetibles/{id}/photo", get(photo))
        .route("/api/irrepetibles/{id}/seen", post(seen).delete(unseen))
        .route("/api/irrepetibles/{id}/report", post(report))
        .with_state(state)
}

// ---- what is sent ------------------------------------------------------------

#[derive(Serialize)]
struct PriceRange {
    min_cents: i64,
    max_cents: i64,
    /// How many different people back it.
    people: i64,
}

#[derive(Serialize)]
struct Item {
    id: i64,
    description: String,
    /// The price as it was posted: what to show while there is no range.
    price_cents: i64,
    created_at: String,
    mine: bool,
    /// Different people, besides the poster, who said they saw it too.
    seen: i64,
    /// The price this device gave when it said it saw it, if it did.
    my_cents: Option<i64>,
    range: Option<PriceRange>,
}

#[derive(FromRow)]
struct Row {
    id: i64,
    description: String,
    price_cents: i64,
    created_at: String,
    mine: bool,
    seen: i64,
    my_cents: Option<i64>,
    range_min: Option<i64>,
    range_max: Option<i64>,
    range_people: Option<i64>,
}

impl From<Row> for Item {
    fn from(r: Row) -> Self {
        let range = match (r.range_min, r.range_max, r.range_people) {
            (Some(min_cents), Some(max_cents), Some(people)) => Some(PriceRange { min_cents, max_cents, people }),
            _ => None,
        };
        Item {
            id: r.id,
            description: r.description,
            price_cents: r.price_cents,
            created_at: r.created_at,
            mine: r.mine,
            seen: r.seen,
            my_cents: r.my_cents,
            range,
        }
    }
}

/// The offers as `viewer` (a device hash, or empty) sees them. The caller adds WHERE, ORDER and LIMIT.
fn items(viewer: &str) -> QueryBuilder<Sqlite> {
    let mut qb = QueryBuilder::<Sqlite>::new("SELECT i.id, i.description, i.price_cents, i.created_at, i.owner_hash = ");
    qb.push_bind(viewer.to_string());
    // "Seen" leaves out anyone who is the poster again (same address and same browser).
    qb.push(
        " AS mine, \
         (SELECT MIN(COUNT(DISTINCT p.ip_hash), COUNT(DISTINCT p.fp_hash)) FROM irrepetible_prices p \
           WHERE p.item_id = i.id AND p.is_original = 0 AND NOT (p.ip_hash = i.ip_hash AND p.fp_hash = i.fp_hash)) AS seen, \
         (SELECT m.cents FROM irrepetible_prices m WHERE m.item_id = i.id AND m.is_original = 0 AND m.reporter_hash = ",
    );
    qb.push_bind(viewer.to_string());
    qb.push(
        ") AS my_cents, r.min_cents AS range_min, r.max_cents AS range_max, \
         (SELECT MIN(COUNT(DISTINCT q.ip_hash), COUNT(DISTINCT q.fp_hash)) FROM irrepetible_prices q \
           WHERE q.range_id = r.id) AS range_people \
         FROM irrepetibles i LEFT JOIN irrepetible_ranges r ON r.item_id = i.id AND r.active = 1",
    );
    qb
}

async fn get_item(pool: &SqlitePool, viewer: &str, id: i64) -> Res<Option<Item>> {
    let mut qb = items(viewer);
    qb.push(" WHERE i.id = ");
    qb.push_bind(id);
    qb.push(" AND i.hidden = 0");
    let row: Option<Row> = qb.build_query_as().fetch_optional(pool).await?;
    Ok(row.map(Item::from))
}

fn viewer(headers: &HeaderMap) -> String {
    owner_hash(headers).unwrap_or_default()
}

fn to_cents(price: f64) -> Res<i64> {
    if !price.is_finite() {
        return bad("Precio inválido.");
    }
    let cents = (price * 100.0).round() as i64;
    if !(1..=MAX_CENTS).contains(&cents) {
        return bad("El precio debe estar entre $0.01 y $100,000.");
    }
    Ok(cents)
}

// ---- the range ---------------------------------------------------------------

async fn publish_range(conn: &mut SqliteConnection, item_id: i64, group: &[i64], all: &[Pending]) -> Res<()> {
    let prices: Vec<i64> = all.iter().filter(|p| group.contains(&p.id)).map(|p| p.cents).collect();
    let (min, max) = (prices.iter().min().copied().unwrap_or(0), prices.iter().max().copied().unwrap_or(0));

    sqlx::query("UPDATE irrepetible_ranges SET active = 0 WHERE item_id = ? AND active = 1")
        .bind(item_id)
        .execute(&mut *conn)
        .await?;
    let range_id = sqlx::query(
        "INSERT INTO irrepetible_ranges (item_id, min_cents, max_cents, created_at) \
         VALUES (?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ','now'))",
    )
    .bind(item_id)
    .bind(min)
    .bind(max)
    .execute(&mut *conn)
    .await?
    .last_insert_rowid();
    for id in group {
        sqlx::query("UPDATE irrepetible_prices SET range_id = ? WHERE id = ?")
            .bind(range_id)
            .bind(id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// The same rule as for catalog products: see the docs of `prices`.
async fn recompute(conn: &mut SqliteConnection, item_id: i64) -> Res<()> {
    loop {
        let active: Option<(i64, i64, i64)> = sqlx::query_as(
            "SELECT id, min_cents, max_cents FROM irrepetible_ranges WHERE item_id = ? AND active = 1",
        )
        .bind(item_id)
        .fetch_optional(&mut *conn)
        .await?;

        // A range whose backers changed their price no longer says what people agree on.
        if let Some((range_id, _, _)) = active {
            let backers: i64 = sqlx::query_scalar(
                "SELECT MIN(COUNT(DISTINCT ip_hash), COUNT(DISTINCT fp_hash)) FROM irrepetible_prices WHERE range_id = ?",
            )
            .bind(range_id)
            .fetch_one(&mut *conn)
            .await?;
            if backers < FIRST_RANGE_MIN as i64 {
                sqlx::query("UPDATE irrepetible_ranges SET active = 0 WHERE id = ?")
                    .bind(range_id)
                    .execute(&mut *conn)
                    .await?;
                sqlx::query("UPDATE irrepetible_prices SET range_id = NULL WHERE range_id = ?")
                    .bind(range_id)
                    .execute(&mut *conn)
                    .await?;
                continue;
            }
        }

        let rows: Vec<(i64, i64, String, String)> = sqlx::query_as(
            "SELECT id, cents, ip_hash, fp_hash FROM irrepetible_prices \
             WHERE item_id = ? AND range_id IS NULL ORDER BY id",
        )
        .bind(item_id)
        .fetch_all(&mut *conn)
        .await?;
        let pending: Vec<Pending> =
            rows.into_iter().map(|(id, cents, ip, fp)| Pending { id, cents, ip, fp }).collect();

        let mut changed = false;
        match active {
            Some((range_id, lo, hi)) => {
                for p in pending.iter().filter(|p| (lo..=hi).contains(&p.cents)) {
                    sqlx::query("UPDATE irrepetible_prices SET range_id = ? WHERE id = ?")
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
                    publish_range(&mut *conn, item_id, &group, &pending).await?;
                    changed = true;
                }
            }
            None => {
                if let Some(group) = find_cluster(&pending, FIRST_RANGE_MIN) {
                    publish_range(&mut *conn, item_id, &group, &pending).await?;
                    changed = true;
                }
            }
        }
        if !changed {
            return Ok(());
        }
    }
}

// ---- post, list, read ---------------------------------------------------------

#[derive(Deserialize)]
struct NewItem {
    description: String,
    /// In pesos, e.g. 29.9.
    price: f64,
    /// JPEG, base64 without the `data:` prefix. Required.
    photo: Option<String>,
    altcha: Option<String>,
    fingerprint: Option<String>,
}

#[derive(Serialize)]
struct Created {
    id: i64,
}

async fn create(
    State(app): State<Irrepetibles>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<NewItem>,
) -> Res<(StatusCode, Json<Created>)> {
    let owner = owner_hash(&headers)?;
    let fp = fingerprint_hash(body.fingerprint.as_deref()).ok_or_else(|| Error::Bad(NO_DEVICE.into()))?;
    let ip = client_ip(&headers, addr.ip(), app.trust_proxy);
    let ip_hash = ip_key(ip);
    if is_blocked(&app.pool, &owner, &fp, &ip_hash).await? {
        return bad(BLOCKED);
    }

    let description = clean_steps(&body.description);
    if !(DESCRIPTION_MIN..=DESCRIPTION_MAX).contains(&description.chars().count()) {
        return bad("La descripción debe tener entre 8 y 400 caracteres.");
    }
    check_text(&description)?;
    let cents = to_cents(body.price)?;
    let photo_b64 = body.photo.as_deref().ok_or_else(|| Error::Bad("La foto es obligatoria.".into()))?;
    let photo = decode_photo(photo_b64)?;
    let photo_hash = sha256_hex(photo_b64.trim());
    let repeated: Option<i64> = sqlx::query_scalar("SELECT 1 FROM irrepetibles WHERE photo_hash = ? LIMIT 1")
        .bind(&photo_hash)
        .fetch_optional(&app.pool)
        .await?;
    if repeated.is_some() {
        return bad("Esa foto ya fue publicada.");
    }

    // The limits and the proof go last, so invalid requests do not use up the allowance.
    check_rate(&app.limiter, ip, POSTS_PER_WINDOW, TOO_MANY_POSTS)?;
    let by_device: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM irrepetibles \
         WHERE owner_hash = ? AND created_at >= strftime('%Y-%m-%dT%H:%M:%SZ','now','-1 day')",
    )
    .bind(&owner)
    .fetch_one(&app.pool)
    .await?;
    if by_device >= DEVICE_POSTS_PER_DAY {
        return Err(Error::TooMany(TOO_MANY_TODAY));
    }
    let by_everyone: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM irrepetibles WHERE created_at >= strftime('%Y-%m-%dT%H:%M:%SZ','now','-1 day')",
    )
    .fetch_one(&app.pool)
    .await?;
    if by_everyone >= GLOBAL_POSTS_PER_DAY {
        return Err(Error::TooMany(FULL));
    }
    app.altcha.verify(body.altcha.as_deref(), ip)?;
    app.photo_check.check(photo_b64).await?;

    let mut tx = app.pool.begin().await?;
    let id = sqlx::query(
        "INSERT INTO irrepetibles \
         (description, price_cents, photo, photo_hash, owner_hash, fp_hash, ip_hash, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ','now'))",
    )
    .bind(&description)
    .bind(cents)
    .bind(&photo)
    .bind(&photo_hash)
    .bind(&owner)
    .bind(&fp)
    .bind(&ip_hash)
    .execute(&mut *tx)
    .await?
    .last_insert_rowid();
    // The poster's price is the first one, and counts as a person like any other.
    sqlx::query(
        "INSERT INTO irrepetible_prices (item_id, reporter_hash, ip_hash, fp_hash, cents, is_original, created_at) \
         VALUES (?, ?, ?, ?, ?, 1, strftime('%Y-%m-%dT%H:%M:%SZ','now'))",
    )
    .bind(id)
    .bind(&owner)
    .bind(&ip_hash)
    .bind(&fp)
    .bind(cents)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    Ok((StatusCode::CREATED, Json(Created { id })))
}

#[derive(Deserialize)]
struct ListQuery {
    page: Option<i64>,
    per_page: Option<i64>,
}

#[derive(Serialize)]
struct Page {
    items: Vec<Item>,
    total: i64,
    page: i64,
    per_page: i64,
}

async fn list(State(app): State<Irrepetibles>, headers: HeaderMap, Query(query): Query<ListQuery>) -> Res<Json<Page>> {
    let page = query.page.unwrap_or(1).max(1);
    let per_page = query.per_page.unwrap_or(20).clamp(1, 50);
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM irrepetibles WHERE hidden = 0").fetch_one(&app.pool).await?;

    let mut qb = items(&viewer(&headers));
    qb.push(" WHERE i.hidden = 0 ORDER BY i.created_at DESC, i.id DESC LIMIT ");
    qb.push_bind(per_page);
    qb.push(" OFFSET ");
    qb.push_bind((page - 1) * per_page);
    let rows: Vec<Row> = qb.build_query_as().fetch_all(&app.pool).await?;
    Ok(Json(Page { items: rows.into_iter().map(Item::from).collect(), total, page, per_page }))
}

async fn detail(State(app): State<Irrepetibles>, headers: HeaderMap, Path(id): Path<i64>) -> Res<Json<Item>> {
    let item = get_item(&app.pool, &viewer(&headers), id).await?;
    Ok(Json(item.ok_or(Error::NotFound(NO_ITEM))?))
}

async fn photo(State(app): State<Irrepetibles>, Path(id): Path<i64>) -> Res<Response> {
    let bytes: Option<Vec<u8>> = sqlx::query_scalar("SELECT photo FROM irrepetibles WHERE id = ? AND hidden = 0")
        .bind(id)
        .fetch_optional(&app.pool)
        .await?;
    Ok(public_photo(bytes.ok_or(Error::NotFound(NO_ITEM))?))
}

/// Removes an offer and what hangs from it.
pub async fn delete_item(pool: &SqlitePool, id: i64) -> Res<()> {
    for sql in [
        "DELETE FROM irrepetible_prices WHERE item_id = ?",
        "DELETE FROM irrepetible_ranges WHERE item_id = ?",
        "DELETE FROM irrepetible_reports WHERE item_id = ?",
        "DELETE FROM irrepetibles WHERE id = ?",
    ] {
        sqlx::query(sql).bind(id).execute(pool).await?;
    }
    Ok(())
}

async fn remove(State(app): State<Irrepetibles>, headers: HeaderMap, Path(id): Path<i64>) -> Res<StatusCode> {
    let owner = owner_hash(&headers)?;
    let stored: Option<String> = sqlx::query_scalar("SELECT owner_hash FROM irrepetibles WHERE id = ?")
        .bind(id)
        .fetch_optional(&app.pool)
        .await?;
    match stored {
        None => Err(Error::NotFound(NO_ITEM)),
        Some(h) if h != owner => Err(Error::Forbidden),
        Some(_) => {
            delete_item(&app.pool, id).await?;
            Ok(StatusCode::NO_CONTENT)
        }
    }
}

// ---- "I saw it too" -----------------------------------------------------------

#[derive(Deserialize)]
struct Seen {
    /// In pesos. Missing or null means "at the same price as posted".
    price: Option<f64>,
    altcha: Option<String>,
    fingerprint: Option<String>,
}

/// What is needed to know about an offer before answering about it.
async fn open_item(pool: &SqlitePool, id: i64) -> Res<(String, i64)> {
    let found: Option<(String, i64)> =
        sqlx::query_as("SELECT owner_hash, price_cents FROM irrepetibles WHERE id = ? AND hidden = 0")
            .bind(id)
            .fetch_optional(pool)
            .await?;
    found.ok_or(Error::NotFound(NO_ITEM))
}

async fn seen(
    State(app): State<Irrepetibles>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(body): Json<Seen>,
) -> Res<Json<Item>> {
    let who = owner_hash(&headers)?;
    let fp = fingerprint_hash(body.fingerprint.as_deref()).ok_or_else(|| Error::Bad(NO_DEVICE.into()))?;
    let (owner, posted) = open_item(&app.pool, id).await?;
    if owner == who {
        return bad("Tú publicaste esta oferta.");
    }
    let cents = match body.price {
        None => posted,
        Some(price) => to_cents(price)?,
    };

    let ip = client_ip(&headers, addr.ip(), app.trust_proxy);
    let ip_hash = ip_key(ip);
    if is_blocked(&app.pool, &who, &fp, &ip_hash).await? {
        return bad(BLOCKED);
    }
    check_rate(&app.seen_limiter, ip, SEEN_PER_WINDOW, TOO_MANY_SEEN)?;
    app.altcha.verify(body.altcha.as_deref(), ip)?;

    let mut tx = app.pool.begin().await?;
    // Answering again replaces what this device said before.
    sqlx::query(
        "INSERT INTO irrepetible_prices (item_id, reporter_hash, ip_hash, fp_hash, cents, is_original, created_at) \
         VALUES (?, ?, ?, ?, ?, 0, strftime('%Y-%m-%dT%H:%M:%SZ','now')) \
         ON CONFLICT(item_id, reporter_hash) DO UPDATE SET \
           cents = excluded.cents, ip_hash = excluded.ip_hash, fp_hash = excluded.fp_hash, \
           created_at = excluded.created_at, range_id = NULL",
    )
    .bind(id)
    .bind(&who)
    .bind(&ip_hash)
    .bind(&fp)
    .bind(cents)
    .execute(&mut *tx)
    .await?;
    recompute(&mut tx, id).await?;
    tx.commit().await?;

    let item = get_item(&app.pool, &who, id).await?;
    Ok(Json(item.ok_or(Error::NotFound(NO_ITEM))?))
}

/// "I did not see it after all": takes back what this device said.
async fn unseen(State(app): State<Irrepetibles>, headers: HeaderMap, Path(id): Path<i64>) -> Res<Json<Item>> {
    let who = owner_hash(&headers)?;
    open_item(&app.pool, id).await?;

    let mut tx = app.pool.begin().await?;
    sqlx::query("DELETE FROM irrepetible_prices WHERE item_id = ? AND reporter_hash = ? AND is_original = 0")
        .bind(id)
        .bind(&who)
        .execute(&mut *tx)
        .await?;
    recompute(&mut tx, id).await?;
    tx.commit().await?;

    let item = get_item(&app.pool, &who, id).await?;
    Ok(Json(item.ok_or(Error::NotFound(NO_ITEM))?))
}

// ---- reports -------------------------------------------------------------------

#[derive(Deserialize)]
struct NewReport {
    /// One of `REASONS`.
    reason: String,
    altcha: Option<String>,
    fingerprint: Option<String>,
}

async fn report(
    State(app): State<Irrepetibles>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(body): Json<NewReport>,
) -> Res<StatusCode> {
    let reporter = owner_hash(&headers)?;
    let fp = fingerprint_hash(body.fingerprint.as_deref()).ok_or_else(|| Error::Bad(NO_DEVICE.into()))?;
    if !REASONS.contains(&body.reason.as_str()) {
        return bad("Motivo inválido.");
    }
    let (owner, _) = open_item(&app.pool, id).await?;
    if owner == reporter {
        return bad("No puedes reportar tu propia oferta.");
    }

    let ip = client_ip(&headers, addr.ip(), app.trust_proxy);
    check_rate(&app.report_limiter, ip, REPORTS_PER_WINDOW, TOO_MANY_REPORTS)?;
    app.altcha.verify(body.altcha.as_deref(), ip)?;

    sqlx::query(
        "INSERT OR IGNORE INTO irrepetible_reports (item_id, reporter_hash, ip_hash, fp_hash, reason, created_at) \
         VALUES (?, ?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ','now'))",
    )
    .bind(id)
    .bind(&reporter)
    .bind(ip_key(ip))
    .bind(&fp)
    .bind(&body.reason)
    .execute(&app.pool)
    .await?;

    let (addresses, browsers): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(DISTINCT ip_hash), COUNT(DISTINCT fp_hash) FROM irrepetible_reports WHERE item_id = ?",
    )
    .bind(id)
    .fetch_one(&app.pool)
    .await?;
    if addresses.min(browsers) >= HIDE_AFTER_PEOPLE {
        sqlx::query("UPDATE irrepetibles SET hidden = 1 WHERE id = ?").bind(id).execute(&app.pool).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::TOKEN_HEADER;
    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde_json::{Value, json};
    use sqlx::sqlite::SqlitePoolOptions;
    use tower::ServiceExt;

    const TOKEN_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const TOKEN_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    /// A JPEG that is complete and well-formed enough, with room to make each one different.
    fn jpeg(n: u8) -> Vec<u8> {
        let mut b = vec![
            0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x00, 0x20, 0x00, 0x20, 0x03, 0x01, 0x22, 0x00, 0x02, 0x11,
            0x01, 0x03, 0x11, 0x01, 0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00, 0x12, 0x34, 0x56,
            0x78, 0xFF, 0xD9,
        ];
        b[31] = n;
        b
    }

    fn fp(n: u32) -> String {
        format!("{n:0>64x}")
    }

    fn token(n: u32) -> String {
        format!("{n:0>32}")
    }

    async fn setup_with(altcha: Altcha, photo_check: PhotoCheck) -> (Router, SqlitePool) {
        let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        crate::db::init_schema(&pool).await.unwrap();
        (router(pool.clone(), altcha, photo_check), pool)
    }

    async fn setup() -> (Router, SqlitePool) {
        setup_with(Altcha::off(), PhotoCheck::Off).await
    }

    async fn call_from(
        app: &Router,
        ip: [u8; 4],
        method: &str,
        uri: &str,
        who: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut req = Request::builder().method(method).uri(uri);
        if let Some(t) = who {
            req = req.header(TOKEN_HEADER, t);
        }
        let mut req = match body {
            Some(b) => req.header("content-type", "application/json").body(Body::from(b.to_string())).unwrap(),
            None => req.body(Body::empty()).unwrap(),
        };
        req.extensions_mut().insert(ConnectInfo(SocketAddr::from((ip, 1234))));
        let res = app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn call(app: &Router, method: &str, uri: &str, who: Option<&str>, body: Option<Value>) -> (StatusCode, Value) {
        call_from(app, [127, 0, 0, 1], method, uri, who, body).await
    }

    fn offer(description: &str, price: f64, photo: u8) -> Value {
        json!({ "description": description, "price": price, "photo": STANDARD.encode(jpeg(photo)), "fingerprint": fp(1) })
    }

    /// The poster is TOKEN_A, from 127.0.0.1 with browser 1. Returns the offer's id.
    async fn post_offer(app: &Router, price: f64, photo: u8) -> i64 {
        let (status, created) = call(app, "POST", "/api/irrepetibles", Some(TOKEN_A), Some(offer("Sartén antiadherente 28 cm", price, photo))).await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        created["id"].as_i64().unwrap()
    }

    /// Person number `n` (own token, address and browser) says they saw it too.
    async fn saw(app: &Router, id: i64, n: u32, price: Option<f64>) -> (StatusCode, Value) {
        let body = json!({ "price": price, "fingerprint": fp(100 + n) });
        call_from(app, [10, 0, 0, n as u8], "POST", &format!("/api/irrepetibles/{id}/seen"), Some(&token(n)), Some(body)).await
    }

    async fn item(app: &Router, id: i64, who: Option<&str>) -> Value {
        let (status, v) = call(app, "GET", &format!("/api/irrepetibles/{id}"), who, None).await;
        assert_eq!(status, StatusCode::OK, "{v}");
        v
    }

    #[tokio::test]
    async fn an_offer_needs_a_photo_a_description_and_a_price() {
        let (app, _) = setup().await;
        let post = |body: Value| call(&app, "POST", "/api/irrepetibles", Some(TOKEN_A), Some(body));

        let mut no_photo = offer("Sartén antiadherente 28 cm", 199.0, 1);
        no_photo.as_object_mut().unwrap().remove("photo");
        assert_eq!(post(no_photo).await.0, StatusCode::BAD_REQUEST, "no photo");

        let mut not_a_jpeg = offer("Sartén antiadherente 28 cm", 199.0, 1);
        not_a_jpeg["photo"] = json!(STANDARD.encode(b"<script>no</script>"));
        assert_eq!(post(not_a_jpeg).await.0, StatusCode::BAD_REQUEST, "not a JPEG");

        assert_eq!(post(offer("corto", 199.0, 1)).await.0, StatusCode::BAD_REQUEST, "description too short");
        assert_eq!(post(offer(&"a".repeat(401), 199.0, 1)).await.0, StatusCode::BAD_REQUEST, "description too long");
        assert_eq!(post(offer("   \n   ", 199.0, 1)).await.0, StatusCode::BAD_REQUEST, "only blanks");
        for price in [0.0, -5.0, 1e12] {
            assert_eq!(post(offer("Sartén antiadherente 28 cm", price, 1)).await.0, StatusCode::BAD_REQUEST, "price {price}");
        }
        let mut no_fp = offer("Sartén antiadherente 28 cm", 199.0, 1);
        no_fp.as_object_mut().unwrap().remove("fingerprint");
        assert_eq!(post(no_fp).await.0, StatusCode::BAD_REQUEST, "no fingerprint");
        let (status, _) = call(&app, "POST", "/api/irrepetibles", None, Some(offer("Sartén antiadherente 28 cm", 199.0, 1))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "no device token");

        assert_eq!(post(offer("Sartén antiadherente 28 cm", 199.0, 1)).await.0, StatusCode::CREATED);
    }

    #[tokio::test]
    async fn the_description_follows_the_same_text_rules_as_recipes() {
        let (app, _) = setup().await;
        for (what, text) in [
            ("a link", "Oferta en www.ofertas.com hoy"),
            ("an email", "Escríbeme a ana@correo para más"),
            ("a phone number", "Llama al 55 1234 5678 para pedirlo"),
            ("an insult", "Sartén de la pendeja marca"),
        ] {
            let (status, _) = call(&app, "POST", "/api/irrepetibles", Some(TOKEN_A), Some(offer(text, 99.0, 1))).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{what}");
        }
    }

    #[tokio::test]
    async fn a_posted_offer_shows_its_price_until_there_is_a_range() {
        let (app, _) = setup().await;
        let id = post_offer(&app, 199.0, 1).await;

        let (_, page) = call(&app, "GET", "/api/irrepetibles", Some(TOKEN_A), None).await;
        assert_eq!(page["total"], 1);
        let first = &page["items"][0];
        assert_eq!(first["price_cents"], 19900);
        assert_eq!(first["seen"], 0);
        assert_eq!(first["mine"], true);
        assert!(first["range"].is_null());
        assert!(first["my_cents"].is_null());
        assert_eq!(item(&app, id, Some(TOKEN_B)).await["mine"], false);

        let photo = Request::builder().uri(format!("/api/irrepetibles/{id}/photo")).body(Body::empty()).unwrap();
        let res = app.clone().oneshot(photo).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn the_same_picture_cannot_be_posted_twice() {
        let (app, _) = setup().await;
        post_offer(&app, 199.0, 1).await;
        let (status, _) = call(&app, "POST", "/api/irrepetibles", Some(TOKEN_B), Some(offer("Otra descripción distinta", 150.0, 1))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        post_offer(&app, 150.0, 2).await;
    }

    #[tokio::test]
    async fn two_more_people_at_the_same_price_make_a_range() {
        let (app, _) = setup().await;
        let id = post_offer(&app, 30.0, 1).await;

        let (status, one) = saw(&app, id, 2, None).await;
        assert_eq!(status, StatusCode::OK, "{one}");
        assert_eq!(one["seen"], 1);
        assert_eq!(one["my_cents"], 3000, "no price given means the posted one");
        assert!(one["range"].is_null(), "two people are not enough");

        let (_, two) = saw(&app, id, 3, None).await;
        assert_eq!(two["seen"], 2);
        assert_eq!(two["range"], json!({ "min_cents": 3000, "max_cents": 3000, "people": 3 }));
        assert_eq!(two["price_cents"], 3000, "the posted price is still there");
    }

    #[tokio::test]
    async fn other_prices_make_the_range_from_all_of_them() {
        let (app, _) = setup().await;
        let id = post_offer(&app, 30.0, 1).await;
        saw(&app, id, 2, Some(29.90)).await;
        let (_, v) = saw(&app, id, 3, Some(31.0)).await;
        assert_eq!(v["range"], json!({ "min_cents": 2990, "max_cents": 3100, "people": 3 }), "29.90 to 31.00, with the poster's 30.00");
        assert_eq!(v["price_cents"], 3000);
    }

    #[tokio::test]
    async fn without_agreement_the_posted_price_stays() {
        let (app, _) = setup().await;
        let id = post_offer(&app, 30.0, 1).await;
        saw(&app, id, 2, Some(90.0)).await;
        let (_, v) = saw(&app, id, 3, Some(5.0)).await;
        assert!(v["range"].is_null(), "three very different prices are not a group");
        assert_eq!(v["price_cents"], 3000, "the posted price is what is kept");
        assert_eq!(v["seen"], 2);
    }

    #[tokio::test]
    async fn a_range_is_withdrawn_when_it_loses_its_backers_and_five_higher_prices_replace_it() {
        let (app, _) = setup().await;
        let id = post_offer(&app, 30.0, 1).await;
        saw(&app, id, 2, None).await;
        let (_, v) = saw(&app, id, 3, Some(31.0)).await;
        assert!(v["range"].is_object());

        // One of the three changes to something far: only two back the range now.
        let (_, v) = saw(&app, id, 2, Some(80.0)).await;
        assert!(v["range"].is_null(), "withdrawn");
        assert_eq!(v["price_cents"], 3000);

        // Back to agreeing, then five higher prices replace it.
        let (_, v) = saw(&app, id, 2, Some(30.5)).await;
        assert!(v["range"].is_object());
        for (n, price) in [(4, 40.0), (5, 41.0), (6, 42.0), (7, 40.5)] {
            let (_, v) = saw(&app, id, n, Some(price)).await;
            assert_eq!(v["range"]["min_cents"], 3000, "four higher prices are not enough");
        }
        let (_, v) = saw(&app, id, 8, Some(41.5)).await;
        assert_eq!((&v["range"]["min_cents"], &v["range"]["max_cents"]), (&json!(4000), &json!(4200)));
    }

    #[tokio::test]
    async fn one_person_with_many_tokens_is_one_person() {
        let (app, _) = setup().await;
        let id = post_offer(&app, 30.0, 1).await;
        // Same address and browser as the poster, several tokens.
        for n in 20..24 {
            let body = json!({ "price": null, "fingerprint": fp(1) });
            let uri = format!("/api/irrepetibles/{id}/seen");
            let (status, v) = call_from(&app, [127, 0, 0, 1], "POST", &uri, Some(&token(n)), Some(body)).await;
            assert_eq!(status, StatusCode::OK, "{v}");
        }
        let v = item(&app, id, None).await;
        assert!(v["range"].is_null(), "the poster again is still one person");
        assert_eq!(v["seen"], 0, "and does not count as someone who saw it");
    }

    #[tokio::test]
    async fn the_poster_cannot_say_they_saw_their_own_offer_and_anyone_can_take_it_back() {
        let (app, _) = setup().await;
        let id = post_offer(&app, 30.0, 1).await;
        let body = json!({ "price": null, "fingerprint": fp(1) });
        let (status, _) = call(&app, "POST", &format!("/api/irrepetibles/{id}/seen"), Some(TOKEN_A), Some(body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        saw(&app, id, 2, Some(35.0)).await;
        assert_eq!(item(&app, id, Some(&token(2))).await["my_cents"], 3500);
        assert!(item(&app, id, Some(TOKEN_B)).await["my_cents"].is_null(), "only the device that answered sees its answer");

        let (status, v) = call(&app, "DELETE", &format!("/api/irrepetibles/{id}/seen"), Some(&token(2)), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!((&v["seen"], &v["my_cents"]), (&json!(0), &json!(null)));
        let (status, v) = call(&app, "DELETE", &format!("/api/irrepetibles/{id}/seen"), Some(&token(2)), None).await;
        assert_eq!((status, &v["seen"]), (StatusCode::OK, &json!(0)), "taking back twice changes nothing");

        // The poster's own price cannot be removed this way.
        call(&app, "DELETE", &format!("/api/irrepetibles/{id}/seen"), Some(TOKEN_A), None).await;
        let (_, price) = (0, item(&app, id, None).await);
        assert_eq!(price["price_cents"], 3000);
    }

    #[tokio::test]
    async fn answers_are_checked() {
        let (app, _) = setup().await;
        let id = post_offer(&app, 30.0, 1).await;
        let url = format!("/api/irrepetibles/{id}/seen");

        let (status, _) = call(&app, "POST", &url, None, Some(json!({ "fingerprint": fp(2) }))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "no device token");
        let (status, _) = call(&app, "POST", &url, Some(TOKEN_B), Some(json!({}))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "no fingerprint");
        for price in [0.0, -1.0, 1e12] {
            let (status, _) = call(&app, "POST", &url, Some(TOKEN_B), Some(json!({ "price": price, "fingerprint": fp(2) }))).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "price {price}");
        }
        let (status, _) = call(&app, "POST", "/api/irrepetibles/9999/seen", Some(TOKEN_B), Some(json!({ "fingerprint": fp(2) }))).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn posting_and_answering_need_a_solved_challenge() {
        let altcha = Altcha::easy();
        let (app, _) = setup_with(altcha.clone(), PhotoCheck::Off).await;
        let ip = [127, 0, 0, 1];
        let proof = || crate::altcha::solve(&altcha.issue(ip.into()));

        let (status, _) = call(&app, "POST", "/api/irrepetibles", Some(TOKEN_A), Some(offer("Sartén antiadherente 28 cm", 30.0, 1))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "no proof");
        let mut with_proof = offer("Sartén antiadherente 28 cm", 30.0, 1);
        with_proof["altcha"] = json!(proof());
        let (status, created) = call(&app, "POST", "/api/irrepetibles", Some(TOKEN_A), Some(with_proof)).await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let id = created["id"].as_i64().unwrap();

        let url = format!("/api/irrepetibles/{id}/seen");
        let (status, _) = call(&app, "POST", &url, Some(TOKEN_B), Some(json!({ "fingerprint": fp(2) }))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "no proof to answer");
        let answer = json!({ "fingerprint": fp(2), "altcha": proof() });
        assert_eq!(call(&app, "POST", &url, Some(TOKEN_B), Some(answer.clone())).await.0, StatusCode::OK);
        assert_eq!(call(&app, "POST", &url, Some(TOKEN_B), Some(answer)).await.0, StatusCode::BAD_REQUEST, "a proof works once");
    }

    #[tokio::test]
    async fn the_photo_is_checked_before_an_offer_is_published() {
        let (app, _) = setup_with(Altcha::off(), PhotoCheck::NoPhotos).await;
        let (status, body) = call(&app, "POST", "/api/irrepetibles", Some(TOKEN_A), Some(offer("Sartén antiadherente 28 cm", 30.0, 1))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(body["error"].as_str().unwrap().contains("fotos"));
        let (_, page) = call(&app, "GET", "/api/irrepetibles", None, None).await;
        assert_eq!(page["total"], 0);
    }

    #[tokio::test]
    async fn only_the_poster_can_delete_and_everything_goes_with_it() {
        let (app, pool) = setup().await;
        let id = post_offer(&app, 30.0, 1).await;
        saw(&app, id, 2, None).await;
        saw(&app, id, 3, None).await;
        let uri = format!("/api/irrepetibles/{id}");

        assert_eq!(call(&app, "DELETE", &uri, Some(TOKEN_B), None).await.0, StatusCode::FORBIDDEN);
        assert_eq!(call(&app, "DELETE", &uri, None, None).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(call(&app, "DELETE", &uri, Some(TOKEN_A), None).await.0, StatusCode::NO_CONTENT);
        assert_eq!(call(&app, "GET", &uri, None, None).await.0, StatusCode::NOT_FOUND);
        for table in ["irrepetible_prices", "irrepetible_ranges", "irrepetible_reports", "irrepetibles"] {
            let sql: &'static str = match table {
                "irrepetible_prices" => "SELECT COUNT(*) FROM irrepetible_prices",
                "irrepetible_ranges" => "SELECT COUNT(*) FROM irrepetible_ranges",
                "irrepetible_reports" => "SELECT COUNT(*) FROM irrepetible_reports",
                _ => "SELECT COUNT(*) FROM irrepetibles",
            };
            let left: i64 = sqlx::query_scalar(sql).fetch_one(&pool).await.unwrap();
            assert_eq!(left, 0, "{table}");
        }
    }

    #[tokio::test]
    async fn three_different_people_hide_an_offer() {
        let (app, _) = setup().await;
        let id = post_offer(&app, 30.0, 1).await;
        let report = |n: u32| {
            let body = json!({ "reason": "spam", "fingerprint": fp(100 + n) });
            let (app, uri) = (app.clone(), format!("/api/irrepetibles/{id}/report"));
            async move { call_from(&app, [10, 0, 0, n as u8], "POST", &uri, Some(&token(n)), Some(body)).await.0 }
        };
        assert_eq!(report(1).await, StatusCode::NO_CONTENT);
        assert_eq!(report(1).await, StatusCode::NO_CONTENT, "the same device again counts once");
        assert_eq!(report(2).await, StatusCode::NO_CONTENT);
        assert_eq!(call(&app, "GET", &format!("/api/irrepetibles/{id}"), None, None).await.0, StatusCode::OK);
        assert_eq!(report(3).await, StatusCode::NO_CONTENT);
        assert_eq!(call(&app, "GET", &format!("/api/irrepetibles/{id}"), None, None).await.0, StatusCode::NOT_FOUND);
        assert_eq!(call(&app, "GET", &format!("/api/irrepetibles/{id}/photo"), None, None).await.0, StatusCode::NOT_FOUND);
        let (_, page) = call(&app, "GET", "/api/irrepetibles", None, None).await;
        assert_eq!(page["total"], 0);
        // A hidden offer takes no answers either.
        assert_eq!(saw(&app, id, 9, None).await.0, StatusCode::NOT_FOUND);

        let body = json!({ "reason": "spam", "fingerprint": fp(2) });
        let id2 = post_offer(&app, 30.0, 2).await;
        let own = call(&app, "POST", &format!("/api/irrepetibles/{id2}/report"), Some(TOKEN_A), Some(body.clone())).await.0;
        assert_eq!(own, StatusCode::BAD_REQUEST, "your own offer");
        let bad_reason = json!({ "reason": "porque sí", "fingerprint": fp(2) });
        assert_eq!(call(&app, "POST", &format!("/api/irrepetibles/{id2}/report"), Some(TOKEN_B), Some(bad_reason)).await.0, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn a_blocked_device_can_neither_post_nor_answer() {
        let (app, pool) = setup().await;
        let id = post_offer(&app, 30.0, 1).await;
        sqlx::query("INSERT INTO blocked_devices (kind, a, b, created_at) VALUES ('owner', ?, '', 't')")
            .bind(sha256_hex(TOKEN_B))
            .execute(&pool)
            .await
            .unwrap();
        let (status, _) = call(&app, "POST", "/api/irrepetibles", Some(TOKEN_B), Some(offer("Sartén antiadherente 28 cm", 30.0, 3))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, _) = call(&app, "POST", &format!("/api/irrepetibles/{id}/seen"), Some(TOKEN_B), Some(json!({ "fingerprint": fp(2) }))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn there_are_daily_limits() {
        let (app, pool) = setup().await;
        for n in 0..DEVICE_POSTS_PER_DAY {
            sqlx::query(
                "INSERT INTO irrepetibles (description, price_cents, photo, photo_hash, owner_hash, fp_hash, ip_hash, created_at) \
                 VALUES ('relleno', 100, x'00', ?, ?, 'f', 'i', strftime('%Y-%m-%dT%H:%M:%SZ','now'))",
            )
            .bind(format!("filler-{n}"))
            .bind(sha256_hex(TOKEN_A))
            .execute(&pool)
            .await
            .unwrap();
        }
        let (status, _) = call(&app, "POST", "/api/irrepetibles", Some(TOKEN_A), Some(offer("Sartén antiadherente 28 cm", 30.0, 1))).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "one device");
        let (status, _) = call(&app, "POST", "/api/irrepetibles", Some(TOKEN_B), Some(offer("Sartén antiadherente 28 cm", 30.0, 2))).await;
        assert_eq!(status, StatusCode::CREATED, "another one is fine");
    }

    #[tokio::test]
    async fn the_list_is_newest_first_and_pages() {
        let (app, _) = setup().await;
        for n in 1..=3u8 {
            call(&app, "POST", "/api/irrepetibles", Some(&token(50 + u32::from(n))), Some(offer(&format!("Producto número {n} de prueba"), 10.0 * f64::from(n), n))).await;
        }
        let (_, page) = call(&app, "GET", "/api/irrepetibles?per_page=2", None, None).await;
        assert_eq!(page["total"], 3);
        let names: Vec<&str> = page["items"].as_array().unwrap().iter().map(|i| i["description"].as_str().unwrap()).collect();
        assert_eq!(names, ["Producto número 3 de prueba", "Producto número 2 de prueba"]);
        let (_, page) = call(&app, "GET", "/api/irrepetibles?per_page=2&page=2", None, None).await;
        assert_eq!(page["items"].as_array().unwrap().len(), 1);
    }
}
