//! Where the owner reviews what people reported. Open `/api/admin` in a browser and enter the key.
//!
//! Turned on by setting `ADMIN_TOKEN` (at least 20 characters). Without it these endpoints do not
//! exist. The key is checked in constant time, and wrong guesses are limited per address.
//!
//! A recipe or an irrepetible offer is hidden on its own once enough different people report it.
//! From here the owner can leave it visible (dropping the reports), delete it, or block the device
//! that sent it, which also deletes everything else that device published.

use crate::common::{Error, Limiter, Res, check_rate, client_ip, trust_proxy_from_env};
use crate::community::{delete_recipe, ingredient_lines, private_photo};
use crate::irrepetibles::delete_item;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{FromRow, SqlitePool};
use std::net::SocketAddr;

const MIN_TOKEN_LEN: usize = 20;
const WRONG_GUESSES_PER_WINDOW: usize = 30;
const TOO_MANY: &str = "Demasiados intentos. Intenta más tarde.";
const NO_RECIPE: &str = "La receta no existe.";
const NO_ITEM: &str = "La oferta no existe.";
const LIMIT: i64 = 100;

#[derive(Clone)]
struct Moderation {
    pool: SqlitePool,
    token: Option<String>,
    limiter: Limiter,
    trust_proxy: bool,
}

pub fn router(pool: SqlitePool) -> Router {
    build(pool, usable_key(std::env::var("ADMIN_TOKEN").ok()))
}

/// The key as configured, if it is there and long enough to be worth anything.
fn usable_key(configured: Option<String>) -> Option<String> {
    match configured.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()) {
        Some(t) if t.chars().count() >= MIN_TOKEN_LEN => Some(t),
        Some(_) => {
            tracing::warn!("ADMIN_TOKEN is shorter than {MIN_TOKEN_LEN} characters: the review page is off");
            None
        }
        None => {
            tracing::warn!("ADMIN_TOKEN is not set: there is no way to review reported recipes");
            None
        }
    }
}

fn build(pool: SqlitePool, token: Option<String>) -> Router {
    let state = Moderation { pool, token, limiter: Limiter::default(), trust_proxy: trust_proxy_from_env() };
    Router::new()
        .route("/api/admin", get(page))
        .route("/api/admin/recipes", get(recipes))
        .route("/api/admin/recipes/{id}", delete(remove))
        .route("/api/admin/recipes/{id}/photo", get(photo))
        .route("/api/admin/recipes/{id}/restore", post(restore))
        .route("/api/admin/recipes/{id}/block", post(block))
        .route("/api/admin/irrepetibles", get(offers))
        .route("/api/admin/irrepetibles/{id}", delete(remove_offer))
        .route("/api/admin/irrepetibles/{id}/photo", get(offer_photo))
        .route("/api/admin/irrepetibles/{id}/restore", post(restore_offer))
        .route("/api/admin/irrepetibles/{id}/block", post(block_offer))
        .route("/api/admin/blocked", get(blocked))
        .route("/api/admin/blocked/{id}", delete(unblock))
        .with_state(state)
}

/// Compares without stopping at the first difference.
fn same(a: &str, b: &str) -> bool {
    let (a, b) = (Sha256::digest(a.as_bytes()), Sha256::digest(b.as_bytes()));
    a.iter().zip(b.iter()).fold(0u8, |diff, (x, y)| diff | (x ^ y)) == 0
}

fn authorize(app: &Moderation, headers: &HeaderMap, ip: std::net::IpAddr) -> Res<()> {
    let Some(token) = &app.token else {
        return Err(Error::NotFound("No disponible."));
    };
    let given = headers
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    if same(given, token) {
        return Ok(());
    }
    // Only wrong guesses count, so guessing cannot lock the owner out.
    check_rate(&app.limiter, ip, WRONG_GUESSES_PER_WINDOW, TOO_MANY)?;
    Err(Error::Forbidden)
}

fn guard(app: &Moderation, headers: &HeaderMap, addr: SocketAddr) -> Res<()> {
    authorize(app, headers, client_ip(headers, addr.ip(), app.trust_proxy))
}

/// Nothing from here should be kept by the browser or by the app's offline cache.
fn private(body: impl IntoResponse) -> Response {
    ([(CACHE_CONTROL, HeaderValue::from_static("no-store"))], body).into_response()
}

// ---- the page --------------------------------------------------------------

async fn page(State(app): State<Moderation>) -> Res<Response> {
    if app.token.is_none() {
        return Err(Error::NotFound("No disponible."));
    }
    Ok((
        [
            (CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8")),
            (CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (
                CONTENT_SECURITY_POLICY,
                HeaderValue::from_static(
                    "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; \
                     img-src blob:; connect-src 'self'; base-uri 'none'; form-action 'none'",
                ),
            ),
        ],
        PAGE,
    )
        .into_response())
}

// ---- recipes ---------------------------------------------------------------

#[derive(FromRow)]
struct Row {
    id: i64,
    name: String,
    author: Option<String>,
    created_at: String,
    hidden: bool,
    ingredients: String,
    steps: Option<String>,
    has_photo: bool,
    reports: i64,
    reasons: String,
}

#[derive(Serialize)]
struct Item {
    id: i64,
    name: String,
    author: Option<String>,
    created_at: String,
    hidden: bool,
    has_photo: bool,
    reports: i64,
    reasons: String,
    ingredients: Vec<String>,
    steps: Option<String>,
}

async fn recipes(
    State(app): State<Moderation>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Res<Response> {
    guard(&app, &headers, addr)?;
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT r.id, r.name, r.author, r.created_at, r.hidden, r.ingredients, r.steps, r.photo IS NOT NULL AS has_photo, \
         (SELECT COUNT(*) FROM recipe_reports p WHERE p.recipe_id = r.id) AS reports, \
         COALESCE((SELECT group_concat(p.reason, ', ') FROM recipe_reports p WHERE p.recipe_id = r.id), '') AS reasons \
         FROM community_recipes r \
         WHERE r.hidden = 1 OR EXISTS (SELECT 1 FROM recipe_reports p WHERE p.recipe_id = r.id) \
         ORDER BY r.hidden DESC, reports DESC, r.id DESC LIMIT ?",
    )
    .bind(LIMIT)
    .fetch_all(&app.pool)
    .await?;

    let mut items = Vec::with_capacity(rows.len());
    for r in rows {
        items.push(Item {
            ingredients: ingredient_lines(&app.pool, &r.ingredients).await?,
            steps: r.steps,
            id: r.id,
            name: r.name,
            author: r.author,
            created_at: r.created_at,
            hidden: r.hidden,
            has_photo: r.has_photo,
            reports: r.reports,
            reasons: r.reasons,
        });
    }
    Ok(private(Json(items)))
}

async fn photo(
    State(app): State<Moderation>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Res<Response> {
    guard(&app, &headers, addr)?;
    let bytes: Option<Option<Vec<u8>>> = sqlx::query_scalar("SELECT photo FROM community_recipes WHERE id = ?")
        .bind(id)
        .fetch_optional(&app.pool)
        .await?;
    let Some(Some(bytes)) = bytes else {
        return Err(Error::NotFound(NO_RECIPE));
    };
    Ok(private_photo(bytes))
}

/// Leaves it visible and forgets the reports. It takes new reports from other people to hide it again.
async fn restore(
    State(app): State<Moderation>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Res<StatusCode> {
    guard(&app, &headers, addr)?;
    let done = sqlx::query("UPDATE community_recipes SET hidden = 0 WHERE id = ?").bind(id).execute(&app.pool).await?;
    if done.rows_affected() == 0 {
        return Err(Error::NotFound(NO_RECIPE));
    }
    sqlx::query("DELETE FROM recipe_reports WHERE recipe_id = ?").bind(id).execute(&app.pool).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove(
    State(app): State<Moderation>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Res<StatusCode> {
    guard(&app, &headers, addr)?;
    delete_recipe(&app.pool, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
struct Blocked {
    deleted: usize,
}

/// Blocks the device that sent this recipe, by its token and by its browser on its connection,
/// and deletes everything that device published.
async fn block(
    State(app): State<Moderation>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Res<Json<Blocked>> {
    guard(&app, &headers, addr)?;
    let sender: Option<(String, Option<String>, Option<String>)> =
        sqlx::query_as("SELECT owner_hash, fp_hash, ip_hash FROM community_recipes WHERE id = ?")
            .bind(id)
            .fetch_optional(&app.pool)
            .await?;
    let (owner, fp, ip) = sender.ok_or(Error::NotFound(NO_RECIPE))?;
    let deleted = block_device(&app.pool, &owner, fp.as_deref(), ip.as_deref()).await?;
    Ok(Json(Blocked { deleted }))
}

/// Blocks a device, by its token and by its browser on its connection, and deletes everything it
/// published: recipes and irrepetibles. Returns how many were deleted.
async fn block_device(pool: &SqlitePool, owner: &str, fp: Option<&str>, ip: Option<&str>) -> Res<usize> {
    sqlx::query(
        "INSERT OR IGNORE INTO blocked_devices (kind, a, b, created_at) \
         VALUES ('owner', ?, '', strftime('%Y-%m-%dT%H:%M:%SZ','now'))",
    )
    .bind(owner)
    .execute(pool)
    .await?;
    if let (Some(fp), Some(ip)) = (fp, ip) {
        sqlx::query(
            "INSERT OR IGNORE INTO blocked_devices (kind, a, b, created_at) \
             VALUES ('browser', ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ','now'))",
        )
        .bind(fp)
        .bind(ip)
        .execute(pool)
        .await?;
    }

    let recipes: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM community_recipes WHERE owner_hash = ? OR (fp_hash = ? AND ip_hash = ?)")
            .bind(owner)
            .bind(fp)
            .bind(ip)
            .fetch_all(pool)
            .await?;
    for id in &recipes {
        delete_recipe(pool, *id).await?;
    }
    let offers: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM irrepetibles WHERE owner_hash = ? OR (fp_hash = ? AND ip_hash = ?)")
            .bind(owner)
            .bind(fp)
            .bind(ip)
            .fetch_all(pool)
            .await?;
    for id in &offers {
        delete_item(pool, *id).await?;
    }
    Ok(recipes.len() + offers.len())
}

// ---- irrepetibles ------------------------------------------------------------

#[derive(Serialize, FromRow)]
struct ItemReview {
    id: i64,
    description: String,
    price_cents: i64,
    created_at: String,
    hidden: bool,
    reports: i64,
    reasons: String,
}

async fn offers(
    State(app): State<Moderation>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Res<Response> {
    guard(&app, &headers, addr)?;
    let rows: Vec<ItemReview> = sqlx::query_as(
        "SELECT i.id, i.description, i.price_cents, i.created_at, i.hidden, \
         (SELECT COUNT(*) FROM irrepetible_reports p WHERE p.item_id = i.id) AS reports, \
         COALESCE((SELECT group_concat(p.reason, ', ') FROM irrepetible_reports p WHERE p.item_id = i.id), '') AS reasons \
         FROM irrepetibles i \
         WHERE i.hidden = 1 OR EXISTS (SELECT 1 FROM irrepetible_reports p WHERE p.item_id = i.id) \
         ORDER BY i.hidden DESC, reports DESC, i.id DESC LIMIT ?",
    )
    .bind(LIMIT)
    .fetch_all(&app.pool)
    .await?;
    Ok(private(Json(rows)))
}

async fn offer_photo(
    State(app): State<Moderation>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Res<Response> {
    guard(&app, &headers, addr)?;
    let bytes: Option<Vec<u8>> = sqlx::query_scalar("SELECT photo FROM irrepetibles WHERE id = ?")
        .bind(id)
        .fetch_optional(&app.pool)
        .await?;
    Ok(private_photo(bytes.ok_or(Error::NotFound(NO_ITEM))?))
}

async fn restore_offer(
    State(app): State<Moderation>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Res<StatusCode> {
    guard(&app, &headers, addr)?;
    let done = sqlx::query("UPDATE irrepetibles SET hidden = 0 WHERE id = ?").bind(id).execute(&app.pool).await?;
    if done.rows_affected() == 0 {
        return Err(Error::NotFound(NO_ITEM));
    }
    sqlx::query("DELETE FROM irrepetible_reports WHERE item_id = ?").bind(id).execute(&app.pool).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_offer(
    State(app): State<Moderation>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Res<StatusCode> {
    guard(&app, &headers, addr)?;
    delete_item(&app.pool, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn block_offer(
    State(app): State<Moderation>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Res<Json<Blocked>> {
    guard(&app, &headers, addr)?;
    let sender: Option<(String, String, String)> =
        sqlx::query_as("SELECT owner_hash, fp_hash, ip_hash FROM irrepetibles WHERE id = ?")
            .bind(id)
            .fetch_optional(&app.pool)
            .await?;
    let (owner, fp, ip) = sender.ok_or(Error::NotFound(NO_ITEM))?;
    let deleted = block_device(&app.pool, &owner, Some(&fp), Some(&ip)).await?;
    Ok(Json(Blocked { deleted }))
}

// ---- blocked devices -------------------------------------------------------

#[derive(Serialize, FromRow)]
struct BlockedDevice {
    id: i64,
    kind: String,
    /// Start of the hash: enough to tell entries apart, not to identify anyone.
    tag: String,
    created_at: String,
}

async fn blocked(
    State(app): State<Moderation>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Res<Response> {
    guard(&app, &headers, addr)?;
    let rows: Vec<BlockedDevice> =
        sqlx::query_as("SELECT id, kind, substr(a, 1, 8) AS tag, created_at FROM blocked_devices ORDER BY id DESC")
            .fetch_all(&app.pool)
            .await?;
    Ok(private(Json(rows)))
}

async fn unblock(
    State(app): State<Moderation>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Res<StatusCode> {
    guard(&app, &headers, addr)?;
    sqlx::query("DELETE FROM blocked_devices WHERE id = ?").bind(id).execute(&app.pool).await?;
    Ok(StatusCode::NO_CONTENT)
}

const PAGE: &str = r####"<!doctype html>
<html lang="es">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Moderación · 3bPlaner</title>
<style>
  body { font: 16px/1.4 system-ui, sans-serif; margin: 0 auto; padding: 16px; max-width: 760px; color: #2a201c; }
  h1 { font-size: 1.4rem; } h2 { font-size: 1.1rem; margin-top: 28px; }
  input, button { font: inherit; padding: 8px 12px; border-radius: 8px; border: 1px solid #8a7f78; background: #fff; }
  button { cursor: pointer; } button.danger { border-color: #d7121e; color: #d7121e; }
  .card { border: 1px solid #e3dbd5; border-radius: 12px; padding: 12px; margin: 12px 0; display: grid; gap: 6px; }
  .card.hidden { border-color: #d7121e; background: #fff0df; }
  .card img { max-width: 100%; max-height: 220px; object-fit: cover; border-radius: 8px; }
  .steps { white-space: pre-wrap; background: #f6f2ee; border-radius: 8px; padding: 8px; font-size: .9rem; }
  .meta { color: #6b5f59; font-size: .85rem; } .row { display: flex; gap: 8px; flex-wrap: wrap; margin-top: 6px; }
  .tag { display: inline-block; padding: 1px 8px; border-radius: 99px; background: #d7121e; color: #fff; font-size: .8rem; }
  #msg { color: #d7121e; min-height: 1.4em; }
  #status { color: #4a3f39; min-height: 1.4em; }
  button:disabled { opacity: .5; cursor: not-allowed; }
</style>
</head>
<body>
<h1>Moderación de recetas</h1>
<form id="login">
  <input id="token" type="password" placeholder="Clave de administración" autocomplete="current-password" required>
  <button>Entrar</button>
</form>
<p id="status" role="status"></p>
<p id="msg" role="alert"></p>
<main id="app" hidden>
  <button id="refresh">Actualizar</button>
  <h2>Recetas reportadas u ocultas</h2>
  <div id="recipes"></div>
  <h2>Irrepetibles reportados u ocultos</h2>
  <div id="items"></div>
  <h2>Dispositivos bloqueados</h2>
  <div id="blocked"></div>
</main>
<script>
const $ = (id) => document.getElementById(id);
let token = sessionStorage.getItem('admin') || '';

function el(tag, text, cls) {
  const e = document.createElement(tag);
  if (text !== undefined) e.textContent = text;
  if (cls) e.className = cls;
  return e;
}
function button(label, onclick, cls) {
  const b = el('button', label, cls);
  b.type = 'button';
  b.onclick = onclick;
  return b;
}

async function api(path, options = {}) {
  const res = await fetch('/api/admin' + path, { ...options, headers: { Authorization: 'Bearer ' + token } });
  if (!res.ok) {
    const body = await res.json().catch(() => null);
    throw new Error((body && body.error) || 'Error ' + res.status);
  }
  return res;
}

// While something is happening: say so, and keep the buttons from being pressed twice.
function working(text) {
  $('status').textContent = text;
  document.querySelectorAll('#app button').forEach((b) => { b.disabled = Boolean(text); });
}

async function act(task) {
  $('msg').textContent = '';
  working('Trabajando…');
  try { await task(); await load(); } catch (e) { $('msg').textContent = e.message; } finally { working(''); }
}

function recipeCard(r) {
  const card = el('div', undefined, r.hidden ? 'card hidden' : 'card');
  const title = el('strong', r.name);
  if (r.hidden) { title.append(' ', el('span', 'OCULTA', 'tag')); }
  card.append(title);
  card.append(el('div', (r.author ? 'Por ' + r.author : 'Anónima') + ' · ' + r.created_at, 'meta'));
  card.append(el('div', r.reports + ' reporte(s): ' + (r.reasons || 'sin motivo'), 'meta'));
  if (r.has_photo) {
    const img = el('img');
    img.alt = '';
    api('/recipes/' + r.id + '/photo').then((res) => res.blob()).then((b) => { img.src = URL.createObjectURL(b); });
    card.append(img);
  }
  card.append(el('div', r.ingredients.join(' · ')));
  if (r.steps) card.append(el('div', r.steps, 'steps'));
  const row = el('div', undefined, 'row');
  row.append(
    button('Dejar visible', () => act(() => api('/recipes/' + r.id + '/restore', { method: 'POST' }))),
    button('Eliminar', () => confirm('¿Eliminar esta receta?') && act(() => api('/recipes/' + r.id, { method: 'DELETE' })), 'danger'),
    button('Bloquear dispositivo y eliminar todo lo suyo', () => confirm('Se bloqueará quien la envió y se borrará todo lo que publicó. ¿Seguir?') &&
      act(async () => { const res = await api('/recipes/' + r.id + '/block', { method: 'POST' }); const n = (await res.json()).deleted; $('msg').textContent = n + ' publicación(es) eliminadas.'; }), 'danger'),
  );
  card.append(row);
  return card;
}

function itemCard(r) {
  const card = el('div', undefined, r.hidden ? 'card hidden' : 'card');
  const title = el('strong', '$' + (r.price_cents / 100).toFixed(2));
  if (r.hidden) { title.append(' ', el('span', 'OCULTA', 'tag')); }
  card.append(title);
  card.append(el('div', r.created_at, 'meta'));
  card.append(el('div', r.reports + ' reporte(s): ' + (r.reasons || 'sin motivo'), 'meta'));
  const img = el('img');
  img.alt = '';
  api('/irrepetibles/' + r.id + '/photo').then((res) => res.blob()).then((b) => { img.src = URL.createObjectURL(b); });
  card.append(img);
  card.append(el('div', r.description, 'steps'));
  const row = el('div', undefined, 'row');
  row.append(
    button('Dejar visible', () => act(() => api('/irrepetibles/' + r.id + '/restore', { method: 'POST' }))),
    button('Eliminar', () => confirm('¿Eliminar esta oferta?') && act(() => api('/irrepetibles/' + r.id, { method: 'DELETE' })), 'danger'),
    button('Bloquear dispositivo y eliminar todo lo suyo', () => confirm('Se bloqueará quien la envió y se borrará todo lo que publicó. ¿Seguir?') &&
      act(async () => { const res = await api('/irrepetibles/' + r.id + '/block', { method: 'POST' }); const n = (await res.json()).deleted; $('msg').textContent = n + ' publicación(es) eliminadas.'; }), 'danger'),
  );
  card.append(row);
  return card;
}

async function load() {
  const recipes = await (await api('/recipes')).json();
  const list = $('recipes');
  list.replaceChildren();
  if (!recipes.length) list.append(el('p', 'No hay recetas reportadas.'));
  for (const r of recipes) list.append(recipeCard(r));

  const offers = await (await api('/irrepetibles')).json();
  const box2 = $('items');
  box2.replaceChildren();
  if (!offers.length) box2.append(el('p', 'No hay ofertas reportadas.'));
  for (const r of offers) box2.append(itemCard(r));

  const blocked = await (await api('/blocked')).json();
  const box = $('blocked');
  box.replaceChildren();
  if (!blocked.length) box.append(el('p', 'Ninguno.'));
  for (const b of blocked) {
    const row = el('div', undefined, 'row');
    row.append(
      el('span', (b.kind === 'owner' ? 'Dispositivo' : 'Navegador y conexión') + ' ' + b.tag + '… · ' + b.created_at, 'meta'),
      button('Desbloquear', () => act(() => api('/blocked/' + b.id, { method: 'DELETE' }))),
    );
    box.append(row);
  }
}

async function enter() {
  $('msg').textContent = '';
  $('status').textContent = 'Cargando…';
  try {
    await load();
    $('login').hidden = true;
    $('app').hidden = false;
  } catch (e) {
    sessionStorage.removeItem('admin');
    token = '';
    $('msg').textContent = e.message;
  } finally {
    $('status').textContent = '';
  }
}

$('login').onsubmit = (e) => {
  e.preventDefault();
  token = $('token').value.trim();
  sessionStorage.setItem('admin', token);
  enter();
};
$('refresh').onclick = () => act(async () => {});
if (token) enter();
</script>
</body>
</html>
"####;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::altcha::Altcha;
    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use serde_json::{Value, json};
    use sqlx::sqlite::SqlitePoolOptions;
    use tower::ServiceExt;

    const KEY: &str = "una-clave-larga-de-administracion";
    const DEVICE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    async fn setup(token: Option<&str>) -> (Router, SqlitePool) {
        let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        crate::db::init_schema(&pool).await.unwrap();
        let app = crate::community::router(pool.clone(), Altcha::off(), crate::photo_check::PhotoCheck::Off)
            .merge(crate::irrepetibles::router(pool.clone(), Altcha::off(), crate::photo_check::PhotoCheck::Off))
            .merge(build(pool.clone(), usable_key(token.map(String::from))));
        (app, pool)
    }

    /// An irrepetible offer from the device `owner`, reported by `reports` different people.
    async fn offer(pool: &SqlitePool, description: &str, owner: &str, fp: &str, reports: u32, hidden: bool) -> i64 {
        let id = sqlx::query(
            "INSERT INTO irrepetibles (description, price_cents, photo, photo_hash, owner_hash, fp_hash, ip_hash, hidden, created_at) \
             VALUES (?, 1999, x'010203', ?, ?, ?, 'ip', ?, 't')",
        )
        .bind(description)
        .bind(format!("hash-{description}"))
        .bind(crate::common::sha256_hex(owner))
        .bind(fp)
        .bind(hidden)
        .execute(pool)
        .await
        .unwrap()
        .last_insert_rowid();
        for n in 0..reports {
            sqlx::query(
                "INSERT INTO irrepetible_reports (item_id, reporter_hash, ip_hash, fp_hash, reason, created_at) \
                 VALUES (?, ?, ?, ?, 'spam', 't')",
            )
            .bind(id)
            .bind(format!("r{n}"))
            .bind(format!("ip{n}"))
            .bind(format!("fp{n}"))
            .execute(pool)
            .await
            .unwrap();
        }
        id
    }

    async fn send(
        app: &Router,
        method: &str,
        uri: &str,
        key: Option<&str>,
        device: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut req = Request::builder().method(method).uri(uri);
        if let Some(k) = key {
            req = req.header(AUTHORIZATION, format!("Bearer {k}"));
        }
        if let Some(d) = device {
            req = req.header(crate::common::TOKEN_HEADER, d);
        }
        let mut req = match body {
            Some(b) => req.header("content-type", "application/json").body(Body::from(b.to_string())).unwrap(),
            None => req.body(Body::empty()).unwrap(),
        };
        req.extensions_mut().insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 1))));
        let res = app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn admin(app: &Router, method: &str, uri: &str) -> (StatusCode, Value) {
        send(app, method, uri, Some(KEY), None, None).await
    }

    /// A recipe from the device `owner`, reported by `reports` different people.
    async fn recipe(pool: &SqlitePool, name: &str, owner: &str, fp: &str, reports: u32, hidden: bool) -> i64 {
        let id = sqlx::query(
            "INSERT INTO community_recipes (name, ingredients, owner_hash, fp_hash, ip_hash, hidden, created_at) \
             VALUES (?, '[{\"kind\":\"generic\",\"name\":\"Sal\",\"emoji\":\"🧂\",\"qty\":1,\"unit\":\"g\"}]', ?, ?, 'ip', ?, 't')",
        )
        .bind(name)
        .bind(crate::common::sha256_hex(owner))
        .bind(fp)
        .bind(hidden)
        .execute(pool)
        .await
        .unwrap()
        .last_insert_rowid();
        for n in 0..reports {
            sqlx::query(
                "INSERT INTO recipe_reports (recipe_id, reporter_hash, ip_hash, fp_hash, reason, created_at) \
                 VALUES (?, ?, ?, ?, 'spam', 't')",
            )
            .bind(id)
            .bind(format!("r{n}"))
            .bind(format!("ip{n}"))
            .bind(format!("fp{n}"))
            .execute(pool)
            .await
            .unwrap();
        }
        id
    }

    #[tokio::test]
    async fn it_does_not_exist_without_a_key_and_a_short_key_is_not_enough() {
        for token in [None, Some("corta")] {
            let (app, _) = setup(token).await;
            assert_eq!(send(&app, "GET", "/api/admin", None, None, None).await.0, StatusCode::NOT_FOUND);
            let (status, _) = send(&app, "GET", "/api/admin/recipes", Some("corta"), None, None).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{token:?}");
        }
    }

    #[test]
    fn keys_are_checked_for_length_and_compared_whole() {
        assert_eq!(usable_key(Some(format!("  {KEY}  "))), Some(KEY.to_string()), "spaces around it are dropped");
        assert_eq!(usable_key(Some("corta".into())), None);
        assert_eq!(usable_key(Some("   ".into())), None);
        assert_eq!(usable_key(None), None);
        assert!(same("abc", "abc") && !same("abc", "abd") && !same("abc", "abcd") && !same("", "abc"));
    }

    #[tokio::test]
    async fn only_the_key_opens_it_and_guessing_is_limited() {
        let (app, pool) = setup(Some(KEY)).await;
        recipe(&pool, "Spam", DEVICE, "f", 1, false).await;

        assert_eq!(send(&app, "GET", "/api/admin/recipes", None, None, None).await.0, StatusCode::FORBIDDEN);
        let wrong = Some("otra-clave-de-administracion");
        assert_eq!(send(&app, "GET", "/api/admin/recipes", wrong, None, None).await.0, StatusCode::FORBIDDEN);
        assert_eq!(admin(&app, "GET", "/api/admin/recipes").await.0, StatusCode::OK);
        assert_eq!(send(&app, "POST", "/api/admin/recipes/1/block", None, None, None).await.0, StatusCode::FORBIDDEN);
        assert_eq!(send(&app, "DELETE", "/api/admin/recipes/1", None, None, None).await.0, StatusCode::FORBIDDEN);

        for _ in 0..WRONG_GUESSES_PER_WINDOW {
            send(&app, "GET", "/api/admin/blocked", wrong, None, None).await;
        }
        assert_eq!(send(&app, "GET", "/api/admin/blocked", wrong, None, None).await.0, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(admin(&app, "GET", "/api/admin/blocked").await.0, StatusCode::OK, "the right key still works");
    }

    #[tokio::test]
    async fn lists_what_needs_review_and_lets_the_owner_decide() {
        let (app, pool) = setup(Some(KEY)).await;
        let ok = recipe(&pool, "Normal", DEVICE, "f1", 0, false).await;
        let one = recipe(&pool, "Con un reporte", DEVICE, "f1", 1, false).await;
        let hidden = recipe(&pool, "Oculta", DEVICE, "f1", 3, true).await;

        let (_, list) = admin(&app, "GET", "/api/admin/recipes").await;
        let ids: Vec<i64> = list.as_array().unwrap().iter().map(|r| r["id"].as_i64().unwrap()).collect();
        assert_eq!(ids, vec![hidden, one], "hidden first, and the one nobody reported is left out");
        assert_eq!(list[0]["reports"], 3);
        assert_eq!(list[0]["ingredients"][0], "1 g Sal");
        assert!(!ids.contains(&ok));

        // Leave it visible: reports are dropped and it is public again.
        assert_eq!(admin(&app, "POST", &format!("/api/admin/recipes/{hidden}/restore")).await.0, StatusCode::NO_CONTENT);
        assert_eq!(send(&app, "GET", &format!("/api/community/recipes/{hidden}"), None, None, None).await.0, StatusCode::OK);
        let (_, list) = admin(&app, "GET", "/api/admin/recipes").await;
        assert_eq!(list.as_array().unwrap().len(), 1);

        // Delete one.
        assert_eq!(admin(&app, "DELETE", &format!("/api/admin/recipes/{one}")).await.0, StatusCode::NO_CONTENT);
        assert_eq!(send(&app, "GET", &format!("/api/community/recipes/{one}"), None, None, None).await.0, StatusCode::NOT_FOUND);
        assert_eq!(admin(&app, "POST", "/api/admin/recipes/9999/restore").await.0, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn the_owner_can_see_a_hidden_recipes_photo_and_the_public_cannot() {
        let (app, pool) = setup(Some(KEY)).await;
        let id = recipe(&pool, "Oculta", DEVICE, "f", 3, true).await;
        sqlx::query("UPDATE community_recipes SET photo = ? WHERE id = ?").bind(vec![1u8, 2, 3]).bind(id).execute(&pool).await.unwrap();

        let mut req = Request::builder()
            .uri(format!("/api/admin/recipes/{id}/photo"))
            .header(AUTHORIZATION, format!("Bearer {KEY}"))
            .body(Body::empty())
            .unwrap();
        req.extensions_mut().insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 1))));
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[CACHE_CONTROL], "no-store");

        let public = send(&app, "GET", &format!("/api/community/recipes/{id}/photo"), None, None, None).await;
        assert_eq!(public.0, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn blocking_a_device_deletes_what_it_sent_and_can_be_undone() {
        let (app, pool) = setup(Some(KEY)).await;
        let bad_one = recipe(&pool, "Spam 1", DEVICE, "f-bad", 3, true).await;
        let bad_two = recipe(&pool, "Spam 2", DEVICE, "f-bad", 0, false).await;
        let other = recipe(&pool, "De otra persona", "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "f-good", 0, false).await;

        let (status, body) = admin(&app, "POST", &format!("/api/admin/recipes/{bad_one}/block")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["deleted"], 2);
        for gone in [bad_one, bad_two] {
            assert_eq!(send(&app, "GET", &format!("/api/community/recipes/{gone}"), None, None, None).await.0, StatusCode::NOT_FOUND);
        }
        assert_eq!(send(&app, "GET", &format!("/api/community/recipes/{other}"), None, None, None).await.0, StatusCode::OK);

        // That device can no longer publish.
        let body = json!({
            "name": "Otra", "fingerprint": format!("{:0>64x}", 1),
            "ingredients": [{ "kind": "generic", "name": "Sal", "emoji": "🧂", "qty": 1, "unit": "g" }]
        });
        let publish = |device: &'static str| send(&app, "POST", "/api/community/recipes", None, Some(device), Some(body.clone()));
        assert_eq!(publish(DEVICE).await.0, StatusCode::BAD_REQUEST, "blocked");

        let (_, list) = admin(&app, "GET", "/api/admin/blocked").await;
        assert_eq!(list.as_array().unwrap().len(), 2, "by device and by browser");
        assert!(list[0]["tag"].as_str().unwrap().len() <= 8, "only the start of the hash is shown");
        for entry in list.as_array().unwrap() {
            let id = entry["id"].as_i64().unwrap();
            assert_eq!(admin(&app, "DELETE", &format!("/api/admin/blocked/{id}")).await.0, StatusCode::NO_CONTENT);
        }
        assert_eq!(publish(DEVICE).await.0, StatusCode::CREATED, "unblocked");
    }

    #[tokio::test]
    async fn offers_are_reviewed_like_recipes() {
        let (app, pool) = setup(Some(KEY)).await;
        let fine = offer(&pool, "Sin reportes", DEVICE, "f", 0, false).await;
        let one = offer(&pool, "Con un reporte", DEVICE, "f", 1, false).await;
        let hidden = offer(&pool, "Oculta", DEVICE, "f", 3, true).await;

        for (method, path) in [("GET", "/api/admin/irrepetibles"), ("DELETE", "/api/admin/irrepetibles/1"), ("POST", "/api/admin/irrepetibles/1/block")] {
            assert_eq!(send(&app, method, path, None, None, None).await.0, StatusCode::FORBIDDEN, "{path} without the key");
        }

        let (_, list) = admin(&app, "GET", "/api/admin/irrepetibles").await;
        let ids: Vec<i64> = list.as_array().unwrap().iter().map(|r| r["id"].as_i64().unwrap()).collect();
        assert_eq!(ids, vec![hidden, one], "hidden first; the one nobody reported is left out");
        assert!(!ids.contains(&fine));
        assert_eq!((&list[0]["reports"], &list[0]["hidden"], &list[0]["price_cents"]), (&json!(3), &json!(true), &json!(1999)));

        // The owner can see the photo of a hidden offer; the public cannot.
        let mut req = Request::builder()
            .uri(format!("/api/admin/irrepetibles/{hidden}/photo"))
            .header(AUTHORIZATION, format!("Bearer {KEY}"))
            .body(Body::empty())
            .unwrap();
        req.extensions_mut().insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 1))));
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[CACHE_CONTROL], "no-store");
        let public = |id: i64| { let app = app.clone(); async move { send(&app, "GET", &format!("/api/irrepetibles/{id}"), None, None, None).await.0 } };
        assert_eq!(public(hidden).await, StatusCode::NOT_FOUND);

        // Leave it visible: reports are dropped and it is public again.
        assert_eq!(admin(&app, "POST", &format!("/api/admin/irrepetibles/{hidden}/restore")).await.0, StatusCode::NO_CONTENT);
        assert_eq!(public(hidden).await, StatusCode::OK);
        assert_eq!(admin(&app, "GET", "/api/admin/irrepetibles").await.1.as_array().unwrap().len(), 1);
        assert_eq!(admin(&app, "POST", "/api/admin/irrepetibles/9999/restore").await.0, StatusCode::NOT_FOUND);

        // Delete one.
        assert_eq!(admin(&app, "DELETE", &format!("/api/admin/irrepetibles/{one}")).await.0, StatusCode::NO_CONTENT);
        assert_eq!(public(one).await, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn blocking_from_an_offer_deletes_the_recipes_and_offers_of_that_device() {
        let (app, pool) = setup(Some(KEY)).await;
        let bad_offer = offer(&pool, "Oferta mala", DEVICE, "f-bad", 3, true).await;
        let other_offer = offer(&pool, "Otra oferta suya", DEVICE, "f-bad", 0, false).await;
        let its_recipe = recipe(&pool, "Receta suya", DEVICE, "f-bad", 0, false).await;
        let someone_else = offer(&pool, "De otra persona", "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "f-good", 0, false).await;

        let (status, body) = admin(&app, "POST", &format!("/api/admin/irrepetibles/{bad_offer}/block")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["deleted"], 3, "two offers and one recipe");
        for gone in [bad_offer, other_offer] {
            assert_eq!(send(&app, "GET", &format!("/api/irrepetibles/{gone}"), None, None, None).await.0, StatusCode::NOT_FOUND);
        }
        assert_eq!(send(&app, "GET", &format!("/api/community/recipes/{its_recipe}"), None, None, None).await.0, StatusCode::NOT_FOUND);
        assert_eq!(send(&app, "GET", &format!("/api/irrepetibles/{someone_else}"), None, None, None).await.0, StatusCode::OK);

        // That device can no longer post.
        let body = json!({ "description": "Una oferta nueva de prueba", "price": 10, "fingerprint": format!("{:0>64x}", 1), "photo": "AAAA" });
        let (status, _) = send(&app, "POST", "/api/irrepetibles", None, Some(DEVICE), Some(body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn the_page_is_served_with_a_strict_policy() {
        let (app, _) = setup(Some(KEY)).await;
        let mut req = Request::builder().uri("/api/admin").body(Body::empty()).unwrap();
        req.extensions_mut().insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 1))));
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[CACHE_CONTROL], "no-store");
        assert!(res.headers()[CONTENT_SECURITY_POLICY].to_str().unwrap().contains("default-src 'none'"));
        let html = String::from_utf8(to_bytes(res.into_body(), usize::MAX).await.unwrap().to_vec()).unwrap();
        assert!(html.contains("Moderación de recetas"));
        assert!(html.contains("Cargando…") && html.contains("Trabajando…"), "it says when it is busy");
        assert!(!html.contains('\u{2014}'), "no em dash in anything shown");
        assert!(html.contains("#d7121e") && !html.contains("#c0392b"), "it uses the brand red, not its own");
    }
}
