//! Recipes shared by people using the app. There are no accounts: each device keeps a random
//! token and the server stores only its hash, which is what lets that device delete its own posts.
//!
//! What keeps it from being abused (see also `moderation`, where the owner reviews reports):
//! * Publishing carries a solved proof-of-work challenge and a browser fingerprint.
//! * Limits per address (hourly), per device (daily) and for everyone (daily).
//! * Text with links, emails, phone numbers or insults is refused; invisible characters are removed.
//! * The same recipe cannot be sent twice. Photos must be well-formed JPEGs of a sane size.
//! * Photos are checked by a moderation service before they are published (see `photo_check`).
//! * Anyone can report a recipe. Enough different people hide it until it is reviewed.
//! * A blocked device cannot publish.

use crate::altcha::Altcha;
use crate::photo_check::PhotoCheck;
use crate::common::{
    Error, Limiter, Res, bad, check_rate, client_ip, device_token, fingerprint_hash, ip_key, sha256_hex,
    trust_proxy_from_env,
};
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, QueryBuilder, Sqlite, SqlitePool};
use std::collections::HashMap;
use std::net::SocketAddr;

const MAX_BODY: usize = 700_000;
const MAX_PHOTO_BYTES: usize = 400_000;
const MAX_STEPS_CHARS: usize = 3000;
/// Photos are shown small; nothing legitimate is bigger than this on either side.
const MIN_PHOTO_SIDE: u16 = 16;
const MAX_PHOTO_SIDE: u16 = 4096;

const POSTS_PER_WINDOW: usize = 5;
/// Per device token, in the last 24 hours.
const DEVICE_POSTS_PER_DAY: i64 = 10;
/// For the whole community, in the last 24 hours: so nobody can fill the disk.
const GLOBAL_POSTS_PER_DAY: i64 = 500;
const REPORTS_PER_WINDOW: usize = 20;
/// Likes are cheap and many people can share one address, so this is generous.
const LIKES_PER_WINDOW: usize = 200;
/// Views counted per address per hour. Past it, recipes still open but do not add views.
const VIEWS_PER_WINDOW: usize = 300;
/// Different people (by address and by browser) that must report a recipe to hide it.
const HIDE_AFTER_PEOPLE: i64 = 3;
pub const REASONS: [&str; 4] = ["ofensivo", "spam", "personal", "otro"];

const TOO_MANY_POSTS: &str = "Publicaste muchas recetas seguidas. Intenta más tarde.";
const TOO_MANY_TODAY: &str = "Llegaste al límite de recetas por hoy. Intenta mañana.";
const COMMUNITY_FULL: &str = "La comunidad recibió muchas recetas hoy. Intenta mañana.";
const TOO_MANY_REPORTS: &str = "Enviaste muchos reportes seguidos. Intenta más tarde.";
const TOO_MANY_LIKES: &str = "Diste muchos me gusta seguidos. Intenta más tarde.";
const NO_RECIPE: &str = "La receta no existe.";
const BLOCKED: &str = "No puedes publicar en la comunidad.";
const NO_DEVICE: &str = "Falta la identificación del dispositivo. Actualiza la app e intenta de nuevo.";

#[derive(Clone)]
struct Community {
    pool: SqlitePool,
    altcha: Altcha,
    photo_check: PhotoCheck,
    limiter: Limiter,
    report_limiter: Limiter,
    like_limiter: Limiter,
    view_limiter: Limiter,
    trust_proxy: bool,
}

pub fn router(pool: SqlitePool, altcha: Altcha, photo_check: PhotoCheck) -> Router {
    let state = Community {
        pool,
        altcha,
        photo_check,
        limiter: Limiter::default(),
        report_limiter: Limiter::default(),
        like_limiter: Limiter::default(),
        view_limiter: Limiter::default(),
        trust_proxy: trust_proxy_from_env(),
    };
    Router::new()
        .route(
            "/api/community/recipes",
            get(list).post(create).layer(DefaultBodyLimit::max(MAX_BODY)),
        )
        .route("/api/community/recipes/{id}", get(detail).delete(remove))
        .route("/api/community/recipes/{id}/photo", get(photo))
        .route("/api/community/recipes/{id}/report", post(report))
        .route("/api/community/recipes/{id}/like", post(like).delete(unlike))
        .with_state(state)
}

// ---- model -----------------------------------------------------------------

/// What is stored. Products keep only their id: name and picture are read from our own catalog,
/// so nobody can attach an arbitrary image link to a recipe.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Stored {
    Product {
        #[serde(rename = "productId")]
        product_id: i64,
        qty: f64,
    },
    Generic {
        name: String,
        emoji: String,
        qty: f64,
        unit: String,
    },
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Resolved {
    Product {
        #[serde(rename = "productId")]
        product_id: i64,
        name: String,
        image: Option<String>,
        qty: f64,
    },
    Generic {
        name: String,
        emoji: String,
        qty: f64,
        unit: String,
    },
}

#[derive(Deserialize)]
struct NewRecipe {
    name: String,
    author: Option<String>,
    ingredients: Vec<Stored>,
    /// How it is made: optional, free text, several lines.
    steps: Option<String>,
    /// JPEG, base64 without the `data:` prefix.
    photo: Option<String>,
    /// Solution to a challenge from `/api/altcha/challenge`.
    altcha: Option<String>,
    /// SHA-256 (hex) of what the browser reports about itself.
    fingerprint: Option<String>,
}

// ---- text rules ------------------------------------------------------------

/// Characters that show nothing or change how text is laid out: used to hide words or to make
/// one text look like another.
fn invisible(c: char) -> bool {
    (c.is_control() && !c.is_whitespace())
        || matches!(
            c,
            '\u{00AD}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}'
        )
}

pub(crate) fn clean(s: &str) -> String {
    s.chars().filter(|c| !invisible(*c)).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Text with several lines: each line is tidied like `clean`, and empty lines at the ends or in
/// runs shrink to nothing or to a single one, so it cannot be used to push the rest out of view.
pub(crate) fn clean_steps(s: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    for line in s.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        let line = clean(line);
        if line.is_empty() && lines.last().is_none_or(|last| last.is_empty()) {
            continue;
        }
        lines.push(line);
    }
    while lines.last().is_some_and(|last| last.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

/// A run of at least 8 digits, allowing the separators phone numbers use between them. Digits
/// spread over a long text (times, temperatures, quantities) are separated by words and do not count.
fn has_phone_number(text: &str) -> bool {
    let mut digits = 0;
    for c in text.chars() {
        if c.is_ascii_digit() {
            digits += 1;
            if digits >= 8 {
                return true;
            }
        } else if !matches!(c, ' ' | '-' | '.' | '(' | ')' | '+') {
            digits = 0;
        }
    }
    false
}

/// Lowercase without accents, for comparing against the word lists.
fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            other => other,
        })
        .collect()
}

/// What makes two recipes "the same": name (ignoring case and accents) and ingredients.
pub(crate) fn content_hash(name: &str, ingredients_json: &str) -> String {
    sha256_hex(&format!("{}\n{}", fold(name), ingredients_json))
}

/// Spam is nearly always an advert: a link, an email or handle, or a phone number.
const DOMAIN_ENDINGS: &[&str] = &[
    ".com", ".mx", ".net", ".org", ".io", ".co", ".me", ".ly", ".info", ".xyz", ".shop", ".app", ".site", ".online",
];

/// A short list of common insults, matched as whole words. It will not catch everything, and
/// that is fine: it only keeps out the obvious ones; reports handle the rest.
const BLOCKED_WORDS: &[&str] = &[
    "puto", "puta", "putos", "putas", "pendejo", "pendeja", "pendejos", "pendejas", "chinga", "chingar",
    "chingada", "chingado", "verga", "culero", "culera", "mamada", "cabron", "cabrona", "mierda", "joto", "maricon",
    "marica", "culo", "nazi", "hitler", "zorra",
];

/// True if `ending` (like ".com") closes a word: letters before it, and no letter right after.
fn ends_a_word(text: &str, ending: &str) -> bool {
    text.match_indices(ending).any(|(at, _)| {
        let before = text[..at].chars().next_back().is_some_and(char::is_alphabetic);
        let after = text[at + ending.len()..].chars().next().is_none_or(|c| !c.is_alphabetic());
        before && after
    })
}

pub(crate) fn check_text(text: &str) -> Res<()> {
    let low = fold(text);
    if low.contains('@')
        || low.contains("http")
        || low.contains("www.")
        || low.contains("://")
        || DOMAIN_ENDINGS.iter().any(|d| ends_a_word(&low, d))
    {
        return bad("No incluyas enlaces, correos ni usuarios en la receta.");
    }
    if has_phone_number(&low) {
        return bad("No incluyas números de teléfono en la receta.");
    }
    if low.split(|c: char| !c.is_alphanumeric()).any(|word| BLOCKED_WORDS.contains(&word)) {
        return bad("La receta tiene palabras que no se permiten en la comunidad.");
    }
    Ok(())
}

fn valid_qty(q: f64) -> bool {
    q.is_finite() && q > 0.0 && q <= 10_000.0
}

/// An icon, not text: every character is outside ASCII and is not a letter or a digit.
fn is_emoji(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| !c.is_ascii() && !c.is_alphanumeric() && !c.is_whitespace())
}

fn validate_ingredients(items: Vec<Stored>) -> Res<Vec<Stored>> {
    if items.is_empty() || items.len() > 40 {
        return bad("La receta debe tener entre 1 y 40 ingredientes.");
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        match item {
            Stored::Product { product_id, qty } => {
                if !valid_qty(qty) {
                    return bad("Cantidad inválida.");
                }
                out.push(Stored::Product { product_id, qty });
            }
            Stored::Generic { name, emoji, qty, unit } => {
                let (name, unit) = (clean(&name), clean(&unit));
                let emoji = emoji.trim().to_string();
                if name.is_empty() || name.chars().count() > 60 {
                    return bad("Nombre de ingrediente inválido.");
                }
                if unit.is_empty() || unit.chars().count() > 12 {
                    return bad("Unidad inválida.");
                }
                if emoji.chars().count() > 8 || !is_emoji(&emoji) {
                    return bad("Ícono inválido.");
                }
                if !valid_qty(qty) {
                    return bad("Cantidad inválida.");
                }
                check_text(&name)?;
                check_text(&unit)?;
                out.push(Stored::Generic { name, emoji, qty, unit });
            }
        }
    }
    Ok(out)
}

// ---- photos ----------------------------------------------------------------

/// A JPEG that is complete and well-formed enough to hold a picture: starts and ends right, and
/// declares a sensible size before its image data begins. It does not decode the image.
fn jpeg_ok(b: &[u8]) -> bool {
    if b.len() < 4 || !b.starts_with(&[0xFF, 0xD8]) || !b.ends_with(&[0xFF, 0xD9]) {
        return false;
    }
    let mut i = 2;
    let mut size: Option<(u16, u16)> = None;
    while i + 4 <= b.len() {
        if b[i] != 0xFF {
            return false;
        }
        let marker = b[i + 1];
        if marker == 0xFF {
            i += 1; // padding
            continue;
        }
        if marker == 0x01 || (0xD0..=0xD8).contains(&marker) {
            i += 2; // markers without a length
            continue;
        }
        if marker == 0xD9 {
            return false; // the end, with no image before it
        }
        let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
        if len < 2 || i + 2 + len > b.len() {
            return false;
        }
        match marker {
            0xC0 | 0xC1 | 0xC2 => {
                if len < 8 {
                    return false;
                }
                let height = u16::from_be_bytes([b[i + 5], b[i + 6]]);
                let width = u16::from_be_bytes([b[i + 7], b[i + 8]]);
                size = Some((width, height));
            }
            0xDA => {
                let sane = MIN_PHOTO_SIDE..=MAX_PHOTO_SIDE;
                return size.is_some_and(|(w, h)| sane.contains(&w) && sane.contains(&h));
            }
            _ => {}
        }
        i += 2 + len;
    }
    false
}

pub(crate) fn decode_photo(b64: &str) -> Res<Vec<u8>> {
    // Reject before decoding: base64 is ~4/3 of the real size.
    if b64.len() > MAX_PHOTO_BYTES * 4 / 3 + 8 {
        return bad("La foto es demasiado grande.");
    }
    let bytes = STANDARD.decode(b64.trim()).map_err(|_| Error::Bad("Foto inválida.".into()))?;
    if bytes.len() > MAX_PHOTO_BYTES || !jpeg_ok(&bytes) {
        return bad("La foto debe ser una imagen JPEG de menos de 400 KB.");
    }
    Ok(bytes)
}

pub(crate) fn owner_hash(headers: &HeaderMap) -> Res<String> {
    Ok(sha256_hex(device_token(headers)?))
}

/// Same hash for "no token" requests lists, which only need `mine` to be false.
fn optional_owner_hash(headers: &HeaderMap) -> String {
    owner_hash(headers).unwrap_or_default()
}

pub(crate) async fn is_blocked(pool: &SqlitePool, owner: &str, fp: &str, ip: &str) -> Res<bool> {
    let hit: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM blocked_devices \
         WHERE (kind = 'owner' AND a = ?) OR (kind = 'browser' AND a = ? AND b = ?) LIMIT 1",
    )
    .bind(owner)
    .bind(fp)
    .bind(ip)
    .fetch_optional(pool)
    .await?;
    Ok(hit.is_some())
}

// ---- handlers --------------------------------------------------------------

#[derive(Serialize)]
struct Created {
    id: i64,
}

async fn create(
    State(app): State<Community>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<NewRecipe>,
) -> Res<(StatusCode, Json<Created>)> {
    let owner = owner_hash(&headers)?;
    let fp = fingerprint_hash(body.fingerprint.as_deref()).ok_or_else(|| Error::Bad(NO_DEVICE.into()))?;
    let ip = client_ip(&headers, addr.ip(), app.trust_proxy);
    let ip_hash = ip_key(ip);
    if is_blocked(&app.pool, &owner, &fp, &ip_hash).await? {
        return bad(BLOCKED);
    }

    let name = clean(&body.name);
    if name.is_empty() || name.chars().count() > 80 {
        return bad("El nombre debe tener entre 1 y 80 caracteres.");
    }
    check_text(&name)?;
    let author = body.author.as_deref().map(clean).filter(|a| !a.is_empty());
    if let Some(author) = &author {
        if author.chars().count() > 40 {
            return bad("El nombre del autor es demasiado largo.");
        }
        check_text(author)?;
    }
    let ingredients = validate_ingredients(body.ingredients)?;
    let steps = body.steps.as_deref().map(clean_steps).filter(|s| !s.is_empty());
    if let Some(steps) = &steps {
        if steps.chars().count() > MAX_STEPS_CHARS {
            return bad("Cómo se hace puede tener hasta 3000 caracteres.");
        }
        check_text(steps)?;
    }
    let photo = body.photo.as_deref().map(decode_photo).transpose()?;

    // Every product must exist in our catalog.
    let ids: Vec<i64> = ingredients
        .iter()
        .filter_map(|i| match i {
            Stored::Product { product_id, .. } => Some(*product_id),
            Stored::Generic { .. } => None,
        })
        .collect();
    if !ids.is_empty() {
        let mut qb = QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM products WHERE id IN (");
        let mut sep = qb.separated(", ");
        for id in &ids {
            sep.push_bind(*id);
        }
        qb.push(")");
        let found: i64 = qb.build_query_scalar().fetch_one(&app.pool).await?;
        let unique = ids.iter().collect::<std::collections::HashSet<_>>().len() as i64;
        if found != unique {
            return bad("Algún producto de la receta ya no existe en el catálogo.");
        }
    }

    let ingredients_json = serde_json::to_string(&ingredients)?;
    let content_hash = content_hash(&name, &ingredients_json);
    let repeated: Option<i64> = sqlx::query_scalar("SELECT 1 FROM community_recipes WHERE content_hash = ? LIMIT 1")
        .bind(&content_hash)
        .fetch_optional(&app.pool)
        .await?;
    if repeated.is_some() {
        return bad("Esta receta ya fue compartida en la comunidad.");
    }

    // The limits and the proof go last, so invalid requests do not use up the allowance.
    check_rate(&app.limiter, ip, POSTS_PER_WINDOW, TOO_MANY_POSTS)?;
    let by_device: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM community_recipes \
         WHERE owner_hash = ? AND created_at >= strftime('%Y-%m-%dT%H:%M:%SZ','now','-1 day')",
    )
    .bind(&owner)
    .fetch_one(&app.pool)
    .await?;
    if by_device >= DEVICE_POSTS_PER_DAY {
        return Err(Error::TooMany(TOO_MANY_TODAY));
    }
    let by_everyone: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM community_recipes WHERE created_at >= strftime('%Y-%m-%dT%H:%M:%SZ','now','-1 day')",
    )
    .fetch_one(&app.pool)
    .await?;
    if by_everyone >= GLOBAL_POSTS_PER_DAY {
        return Err(Error::TooMany(COMMUNITY_FULL));
    }
    app.altcha.verify(body.altcha.as_deref(), ip)?;
    // After the proof, so a script that skips it cannot make us call the moderation service.
    if let Some(photo) = body.photo.as_deref() {
        app.photo_check.check(photo).await?;
    }

    let id = sqlx::query(
        "INSERT INTO community_recipes \
         (name, author, ingredients, steps, photo, owner_hash, fp_hash, ip_hash, content_hash, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ','now'))",
    )
    .bind(&name)
    .bind(&author)
    .bind(&ingredients_json)
    .bind(&steps)
    .bind(&photo)
    .bind(&owner)
    .bind(&fp)
    .bind(&ip_hash)
    .bind(&content_hash)
    .execute(&app.pool)
    .await?
    .last_insert_rowid();

    Ok((StatusCode::CREATED, Json(Created { id })))
}

#[derive(Deserialize)]
struct ListQuery {
    q: Option<String>,
    page: Option<i64>,
    per_page: Option<i64>,
    /// `new` (the default), `likes` or `views`.
    sort: Option<String>,
    /// Ingredients to leave out by name, separated by commas: "cebolla, chile".
    exclude: Option<String>,
    /// Catalog products to leave out, by id, separated by commas: "7,12".
    exclude_products: Option<String>,
}

const MAX_EXCLUDED: usize = 10;
const MAX_EXCLUDED_LEN: usize = 40;
const MAX_EXCLUDED_PRODUCTS: usize = 30;

/// The product ids to leave out; whatever is not a number is ignored.
fn excluded_products(raw: &str) -> Vec<i64> {
    raw.split(',').filter_map(|id| id.trim().parse().ok()).take(MAX_EXCLUDED_PRODUCTS).collect()
}

/// Like `fold`, and the letter ñ counts as n, so "jalapeno" finds "Jalapeño".
fn fold_search(s: &str) -> String {
    fold(s).replace('ñ', "n")
}

/// The words to leave out, ready to compare: without accents or capitals, no empty ones, no
/// absurdly long ones, and not more than `MAX_EXCLUDED`.
fn excluded_terms(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(|t| fold_search(&clean(t)))
        .filter(|t| !t.is_empty() && t.chars().count() <= MAX_EXCLUDED_LEN)
        .take(MAX_EXCLUDED)
        .collect()
}

/// SQL that lowercases and removes accents from `expr`, as `fold_search` does. SQLite's own
/// `lower` only knows ASCII, so capitals with accents are replaced one by one.
fn fold_sql(expr: &str) -> String {
    const FROM_TO: [(&str, &str); 17] = [
        ("Á", "a"), ("É", "e"), ("Í", "i"), ("Ó", "o"), ("Ú", "u"), ("Ü", "u"), ("Ñ", "n"),
        ("á", "a"), ("é", "e"), ("í", "i"), ("ó", "o"), ("ú", "u"), ("ü", "u"), ("ñ", "n"),
        ("à", "a"), ("è", "e"), ("ê", "e"),
    ];
    let mut sql = format!("lower({expr})");
    for (from, to) in FROM_TO {
        sql = format!("replace({sql}, '{from}', '{to}')");
    }
    sql
}

#[derive(Serialize, FromRow)]
struct Summary {
    id: i64,
    name: String,
    author: Option<String>,
    created_at: String,
    ingredient_count: i64,
    has_photo: bool,
    mine: bool,
    likes: i64,
    /// Whether the device asking has liked it.
    liked: bool,
    /// Different devices that opened it.
    views: i64,
}

#[derive(Serialize)]
struct Page {
    items: Vec<Summary>,
    total: i64,
    page: i64,
    per_page: i64,
}

/// Only what is visible: recipes hidden after reports are left out for everyone.
fn push_search(qb: &mut QueryBuilder<Sqlite>, q: &ListQuery) {
    qb.push(" WHERE hidden = 0");
    if let Some(text) = q.q.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        let escaped = text.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        qb.push(" AND name LIKE ");
        qb.push_bind(format!("%{escaped}%"));
        qb.push(" ESCAPE '\\'");
    }
    // A recipe is left out if any of its ingredients has the word in its name. Generic
    // ingredients keep their name in the recipe; products are looked up in the catalog.
    let name = fold_sql("json_extract(j.value, '$.name')");
    let product = fold_sql("p.name");
    for term in q.exclude.as_deref().map(excluded_terms).unwrap_or_default() {
        let like = format!("%{}%", term.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        qb.push(
            " AND NOT EXISTS (SELECT 1 FROM json_each(community_recipes.ingredients) j WHERE \
             (json_extract(j.value, '$.kind') = 'generic' AND ",
        );
        qb.push(&name);
        qb.push(" LIKE ");
        qb.push_bind(like.clone());
        qb.push(
            " ESCAPE '\\') OR (json_extract(j.value, '$.kind') = 'product' AND EXISTS \
             (SELECT 1 FROM products p WHERE p.id = json_extract(j.value, '$.productId') AND ",
        );
        qb.push(&product);
        qb.push(" LIKE ");
        qb.push_bind(like);
        qb.push(" ESCAPE '\\')))");
    }
    // Products picked from the catalog are left out by id: exact, whatever their name.
    let ids = q.exclude_products.as_deref().map(excluded_products).unwrap_or_default();
    if !ids.is_empty() {
        qb.push(
            " AND NOT EXISTS (SELECT 1 FROM json_each(community_recipes.ingredients) j WHERE \
             json_extract(j.value, '$.kind') = 'product' AND json_extract(j.value, '$.productId') IN (",
        );
        let mut sep = qb.separated(", ");
        for id in ids {
            sep.push_bind(id);
        }
        qb.push("))");
    }
}

async fn list(
    State(app): State<Community>,
    headers: HeaderMap,
    Query(query): Query<ListQuery>,
) -> Res<Json<Page>> {
    let page = query.page.unwrap_or(1).max(1);
    let per_page = query.per_page.unwrap_or(20).clamp(1, 50);
    // Ties go to the newest, so the order is the same every time.
    let order = match query.sort.as_deref() {
        None | Some("new") => "created_at DESC, id DESC",
        Some("likes") => "likes DESC, created_at DESC, id DESC",
        Some("views") => "views DESC, created_at DESC, id DESC",
        Some(_) => return bad("Orden inválido."),
    };

    let mut count = QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM community_recipes");
    push_search(&mut count, &query);
    let total: i64 = count.build_query_scalar().fetch_one(&app.pool).await?;

    let mut qb = QueryBuilder::<Sqlite>::new(
        "SELECT id, name, author, created_at, json_array_length(ingredients) AS ingredient_count, \
         photo IS NOT NULL AS has_photo, owner_hash = ",
    );
    qb.push_bind(optional_owner_hash(&headers));
    qb.push(
        " AS mine, \
         (SELECT COUNT(*) FROM recipe_likes l WHERE l.recipe_id = community_recipes.id) AS likes, \
         EXISTS (SELECT 1 FROM recipe_likes l WHERE l.recipe_id = community_recipes.id AND l.liker_hash = ",
    );
    qb.push_bind(optional_owner_hash(&headers));
    qb.push(
        ") AS liked, \
         (SELECT COUNT(*) FROM recipe_views v WHERE v.recipe_id = community_recipes.id) AS views \
         FROM community_recipes",
    );
    push_search(&mut qb, &query);
    qb.push(" ORDER BY ");
    qb.push(order);
    qb.push(" LIMIT ");
    qb.push_bind(per_page);
    qb.push(" OFFSET ");
    qb.push_bind((page - 1) * per_page);
    let items: Vec<Summary> = qb.build_query_as().fetch_all(&app.pool).await?;

    Ok(Json(Page { items, total, page, per_page }))
}

#[derive(FromRow)]
struct Row {
    id: i64,
    name: String,
    author: Option<String>,
    created_at: String,
    ingredients: String,
    steps: Option<String>,
    has_photo: bool,
    mine: bool,
    likes: i64,
    liked: bool,
    views: i64,
}

#[derive(Serialize)]
struct Detail {
    id: i64,
    name: String,
    author: Option<String>,
    created_at: String,
    has_photo: bool,
    mine: bool,
    likes: i64,
    liked: bool,
    views: i64,
    ingredients: Vec<Resolved>,
    steps: Option<String>,
}

async fn detail(
    State(app): State<Community>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Res<Json<Detail>> {
    let row: Option<Row> = sqlx::query_as(
        "SELECT id, name, author, created_at, ingredients, steps, photo IS NOT NULL AS has_photo, \
         owner_hash = ? AS mine, \
         (SELECT COUNT(*) FROM recipe_likes l WHERE l.recipe_id = community_recipes.id) AS likes, \
         EXISTS (SELECT 1 FROM recipe_likes l WHERE l.recipe_id = community_recipes.id AND l.liker_hash = ?) AS liked, \
         (SELECT COUNT(*) FROM recipe_views v WHERE v.recipe_id = community_recipes.id) AS views \
         FROM community_recipes WHERE id = ? AND hidden = 0",
    )
    .bind(optional_owner_hash(&headers))
    .bind(optional_owner_hash(&headers))
    .bind(id)
    .fetch_optional(&app.pool)
    .await?;
    let row = row.ok_or(Error::NotFound(NO_RECIPE))?;

    // Opening a recipe counts once per device, and not for its author. Past the limit the recipe
    // still opens; it just is not counted, so a script cannot push a recipe up the list.
    let mut views = row.views;
    if !row.mine
        && let Ok(viewer) = owner_hash(&headers)
        && check_rate(&app.view_limiter, client_ip(&headers, addr.ip(), app.trust_proxy), VIEWS_PER_WINDOW, "").is_ok()
    {
        let added = sqlx::query(
            "INSERT OR IGNORE INTO recipe_views (recipe_id, viewer_hash, created_at) \
             VALUES (?, ?, strftime('%Y-%m-%dT%H:%M:%SZ','now'))",
        )
        .bind(id)
        .bind(&viewer)
        .execute(&app.pool)
        .await?
        .rows_affected();
        views += added as i64;
    }

    let stored: Vec<Stored> = serde_json::from_str(&row.ingredients)?;
    let ingredients = resolve(&app.pool, stored).await?;
    Ok(Json(Detail {
        id: row.id,
        name: row.name,
        author: row.author,
        created_at: row.created_at,
        has_photo: row.has_photo,
        mine: row.mine,
        likes: row.likes,
        liked: row.liked,
        views,
        ingredients,
        steps: row.steps,
    }))
}

async fn resolve(pool: &SqlitePool, stored: Vec<Stored>) -> Res<Vec<Resolved>> {
    let ids: Vec<i64> = stored
        .iter()
        .filter_map(|i| match i {
            Stored::Product { product_id, .. } => Some(*product_id),
            Stored::Generic { .. } => None,
        })
        .collect();

    let mut products: HashMap<i64, (String, Option<String>)> = HashMap::new();
    if !ids.is_empty() {
        let mut qb = QueryBuilder::<Sqlite>::new("SELECT id, name, thumbnail_url FROM products WHERE id IN (");
        let mut sep = qb.separated(", ");
        for id in &ids {
            sep.push_bind(*id);
        }
        qb.push(")");
        let rows: Vec<(i64, String, Option<String>)> = qb.build_query_as().fetch_all(pool).await?;
        products = rows.into_iter().map(|(id, name, image)| (id, (name, image))).collect();
    }

    Ok(stored
        .into_iter()
        .filter_map(|i| match i {
            Stored::Product { product_id, qty } => products
                .get(&product_id)
                .map(|(name, image)| Resolved::Product { product_id, name: name.clone(), image: image.clone(), qty }),
            Stored::Generic { name, emoji, qty, unit } => Some(Resolved::Generic { name, emoji, qty, unit }),
        })
        .collect())
}

/// Ingredient names of a stored recipe, one text each, for whoever reviews reports.
pub async fn ingredient_lines(pool: &SqlitePool, stored_json: &str) -> Res<Vec<String>> {
    let stored: Vec<Stored> = serde_json::from_str(stored_json)?;
    Ok(resolve(pool, stored)
        .await?
        .into_iter()
        .map(|i| match i {
            Resolved::Product { name, qty, .. } => format!("{qty} × {name}"),
            Resolved::Generic { name, qty, unit, .. } => format!("{qty} {unit} {name}"),
        })
        .collect())
}

fn jpeg_response(bytes: Vec<u8>, cache: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg")),
            (header::CACHE_CONTROL, HeaderValue::from_static(cache)),
            (header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")),
        ],
        bytes,
    )
        .into_response()
}

/// The picture as served to the public. Reviewers get theirs from `moderation`.
pub fn public_photo(bytes: Vec<u8>) -> Response {
    jpeg_response(bytes, "public, max-age=86400")
}

pub fn private_photo(bytes: Vec<u8>) -> Response {
    jpeg_response(bytes, "no-store")
}

async fn photo(State(app): State<Community>, Path(id): Path<i64>) -> Res<Response> {
    let bytes: Option<Option<Vec<u8>>> =
        sqlx::query_scalar("SELECT photo FROM community_recipes WHERE id = ? AND hidden = 0")
            .bind(id)
            .fetch_optional(&app.pool)
            .await?;
    let Some(Some(bytes)) = bytes else {
        return Err(Error::NotFound(NO_RECIPE));
    };
    Ok(public_photo(bytes))
}

/// Removes a recipe and what points to it.
pub async fn delete_recipe(pool: &SqlitePool, id: i64) -> Res<()> {
    sqlx::query("DELETE FROM recipe_reports WHERE recipe_id = ?").bind(id).execute(pool).await?;
    sqlx::query("DELETE FROM recipe_likes WHERE recipe_id = ?").bind(id).execute(pool).await?;
    sqlx::query("DELETE FROM recipe_views WHERE recipe_id = ?").bind(id).execute(pool).await?;
    sqlx::query("DELETE FROM community_recipes WHERE id = ?").bind(id).execute(pool).await?;
    Ok(())
}

async fn remove(State(app): State<Community>, headers: HeaderMap, Path(id): Path<i64>) -> Res<StatusCode> {
    let owner = owner_hash(&headers)?;
    let stored: Option<String> = sqlx::query_scalar("SELECT owner_hash FROM community_recipes WHERE id = ?")
        .bind(id)
        .fetch_optional(&app.pool)
        .await?;
    match stored {
        None => Err(Error::NotFound(NO_RECIPE)),
        Some(h) if h != owner => Err(Error::Forbidden),
        Some(_) => {
            delete_recipe(&app.pool, id).await?;
            Ok(StatusCode::NO_CONTENT)
        }
    }
}

#[derive(Serialize)]
struct Liked {
    likes: i64,
    liked: bool,
}

async fn like(
    State(app): State<Community>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Res<Json<Liked>> {
    set_like(&app, addr, &headers, id, true).await
}

async fn unlike(
    State(app): State<Community>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Res<Json<Liked>> {
    set_like(&app, addr, &headers, id, false).await
}

/// One like per device and recipe: liking twice, or unliking what was not liked, changes nothing.
/// Returns the count after the change. Likes are a plain count of devices; they are for showing
/// what people enjoy, so they are not worth the cost of the checks that prices and reports need.
async fn set_like(app: &Community, addr: SocketAddr, headers: &HeaderMap, id: i64, on: bool) -> Res<Json<Liked>> {
    let liker = owner_hash(headers)?;
    let owner: Option<String> =
        sqlx::query_scalar("SELECT owner_hash FROM community_recipes WHERE id = ? AND hidden = 0")
            .bind(id)
            .fetch_optional(&app.pool)
            .await?;
    let owner = owner.ok_or(Error::NotFound(NO_RECIPE))?;
    if on && owner == liker {
        return bad("No puedes dar me gusta a tu propia receta.");
    }
    check_rate(&app.like_limiter, client_ip(headers, addr.ip(), app.trust_proxy), LIKES_PER_WINDOW, TOO_MANY_LIKES)?;

    if on {
        sqlx::query(
            "INSERT OR IGNORE INTO recipe_likes (recipe_id, liker_hash, created_at) \
             VALUES (?, ?, strftime('%Y-%m-%dT%H:%M:%SZ','now'))",
        )
        .bind(id)
        .bind(&liker)
        .execute(&app.pool)
        .await?;
    } else {
        sqlx::query("DELETE FROM recipe_likes WHERE recipe_id = ? AND liker_hash = ?")
            .bind(id)
            .bind(&liker)
            .execute(&app.pool)
            .await?;
    }
    let likes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM recipe_likes WHERE recipe_id = ?")
        .bind(id)
        .fetch_one(&app.pool)
        .await?;
    Ok(Json(Liked { likes, liked: on }))
}

#[derive(Deserialize)]
struct NewReport {
    /// One of `REASONS`.
    reason: String,
    altcha: Option<String>,
    fingerprint: Option<String>,
}

async fn report(
    State(app): State<Community>,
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

    let owner: Option<String> =
        sqlx::query_scalar("SELECT owner_hash FROM community_recipes WHERE id = ? AND hidden = 0")
            .bind(id)
            .fetch_optional(&app.pool)
            .await?;
    let owner = owner.ok_or(Error::NotFound(NO_RECIPE))?;
    if owner == reporter {
        return bad("No puedes reportar tu propia receta.");
    }

    let ip = client_ip(&headers, addr.ip(), app.trust_proxy);
    check_rate(&app.report_limiter, ip, REPORTS_PER_WINDOW, TOO_MANY_REPORTS)?;
    app.altcha.verify(body.altcha.as_deref(), ip)?;

    // A device reporting twice changes nothing.
    sqlx::query(
        "INSERT OR IGNORE INTO recipe_reports (recipe_id, reporter_hash, ip_hash, fp_hash, reason, created_at) \
         VALUES (?, ?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ','now'))",
    )
    .bind(id)
    .bind(&reporter)
    .bind(ip_key(ip))
    .bind(&fp)
    .bind(&body.reason)
    .execute(&app.pool)
    .await?;

    // People, not reports: different addresses and different browsers, as with prices.
    let (addresses, browsers): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(DISTINCT ip_hash), COUNT(DISTINCT fp_hash) FROM recipe_reports WHERE recipe_id = ?",
    )
    .bind(id)
    .fetch_one(&app.pool)
    .await?;
    if addresses.min(browsers) >= HIDE_AFTER_PEOPLE {
        sqlx::query("UPDATE community_recipes SET hidden = 1 WHERE id = ?").bind(id).execute(&app.pool).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::TOKEN_HEADER;
    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use serde_json::{Value, json};
    use sqlx::sqlite::SqlitePoolOptions;
    use tower::ServiceExt;

    const TOKEN_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const TOKEN_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    /// A JPEG with the parts that matter and no picture: 32 x 32, one scan, closed properly.
    const JPEG: [u8; 37] = [
        0xFF, 0xD8, // start
        0xFF, 0xC0, 0x00, 0x11, 0x08, 0x00, 0x20, 0x00, 0x20, 0x03, 0x01, 0x22, 0x00, 0x02, 0x11, 0x01, 0x03, 0x11,
        0x01, // frame: 8 bits, 32 x 32, 3 components
        0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00, // scan header
        0x12, 0x34, 0x56, 0x78, // image data
        0xFF, 0xD9, // end
    ];

    /// A browser fingerprint (SHA-256 in hex) for browser number `n`.
    fn fp(n: u32) -> String {
        format!("{n:0>64x}")
    }

    async fn setup() -> (Router, SqlitePool) {
        setup_with(PhotoCheck::Off).await
    }

    async fn setup_with(photo_check: PhotoCheck) -> (Router, SqlitePool) {
        let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        crate::db::init_schema(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO products (id, name, slug, permalink, thumbnail_url, first_seen_at, last_seen_at) \
             VALUES (7, 'Salsa verde', 'salsa', 'x', 'https://img/7.jpg', 't', 't')",
        )
        .execute(&pool)
        .await
        .unwrap();
        (router(pool.clone(), Altcha::off(), photo_check), pool)
    }

    async fn app() -> Router {
        setup().await.0
    }

    async fn call(app: &Router, method: &str, uri: &str, token: Option<&str>, body: Option<Value>) -> (StatusCode, Value) {
        call_from(app, [127, 0, 0, 1], method, uri, token, body).await
    }

    async fn call_from(
        app: &Router,
        ip: [u8; 4],
        method: &str,
        uri: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut req = Request::builder().method(method).uri(uri);
        if let Some(t) = token {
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

    fn recipe_named(name: &str) -> Value {
        json!({
            "name": name,
            "author": "Ana",
            "fingerprint": fp(1),
            "ingredients": [
                { "kind": "product", "productId": 7, "qty": 2 },
                { "kind": "generic", "name": "Jitomate", "emoji": "🍅", "qty": 3, "unit": "pza" }
            ]
        })
    }

    fn recipe() -> Value {
        recipe_named("  Sopa   de verduras ")
    }

    async fn publish(app: &Router, token: &str, body: Value) -> (StatusCode, Value) {
        call(app, "POST", "/api/community/recipes", Some(token), Some(body)).await
    }

    async fn report_as(app: &Router, id: i64, n: u32) -> StatusCode {
        // Reporter `n` has its own token, address and browser.
        let token = format!("{n:0>32}");
        let body = json!({ "reason": "spam", "fingerprint": fp(100 + n) });
        call_from(app, [10, 0, 0, n as u8], "POST", &format!("/api/community/recipes/{id}/report"), Some(&token), Some(body))
            .await
            .0
    }

    #[tokio::test]
    async fn publish_list_detail_delete() {
        let app = app().await;

        let (status, created) = publish(&app, TOKEN_A, recipe()).await;
        assert_eq!(status, StatusCode::CREATED);
        let id = created["id"].as_i64().unwrap();

        let (_, page) = call(&app, "GET", "/api/community/recipes", Some(TOKEN_A), None).await;
        assert_eq!(page["total"], 1);
        assert_eq!(page["items"][0]["name"], "Sopa de verduras");
        assert_eq!(page["items"][0]["ingredient_count"], 2);
        assert_eq!(page["items"][0]["mine"], true);

        let (_, page) = call(&app, "GET", "/api/community/recipes", Some(TOKEN_B), None).await;
        assert_eq!(page["items"][0]["mine"], false, "another device does not own it");

        let (_, d) = call(&app, "GET", &format!("/api/community/recipes/{id}"), None, None).await;
        assert_eq!(d["ingredients"][0]["name"], "Salsa verde", "product name comes from our catalog");
        assert_eq!(d["ingredients"][0]["image"], "https://img/7.jpg");
        assert_eq!(d["ingredients"][1]["emoji"], "🍅");

        let uri = format!("/api/community/recipes/{id}");
        assert_eq!(call(&app, "DELETE", &uri, Some(TOKEN_B), None).await.0, StatusCode::FORBIDDEN);
        assert_eq!(call(&app, "DELETE", &uri, None, None).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(call(&app, "DELETE", &uri, Some(TOKEN_A), None).await.0, StatusCode::NO_CONTENT);
        assert_eq!(call(&app, "GET", &uri, None, None).await.0, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn rejects_bad_input() {
        let app = app().await;
        let post = |body: Value| publish(&app, TOKEN_A, body);

        let mut r = recipe();
        r["name"] = json!("   ");
        assert_eq!(post(r).await.0, StatusCode::BAD_REQUEST, "empty name");

        let mut r = recipe();
        r["ingredients"] = json!([]);
        assert_eq!(post(r).await.0, StatusCode::BAD_REQUEST, "no ingredients");

        let mut r = recipe();
        r["ingredients"] = json!([{ "kind": "product", "productId": 999, "qty": 1 }]);
        assert_eq!(post(r).await.0, StatusCode::BAD_REQUEST, "unknown product");

        let mut r = recipe();
        r["ingredients"] = json!([{ "kind": "generic", "name": "Sal", "emoji": "🧂", "qty": -1, "unit": "g" }]);
        assert_eq!(post(r).await.0, StatusCode::BAD_REQUEST, "negative quantity");

        let mut r = recipe();
        r["ingredients"] = json!([{ "kind": "generic", "name": "Sal", "emoji": "abc", "qty": 1, "unit": "g" }]);
        assert_eq!(post(r).await.0, StatusCode::BAD_REQUEST, "an icon that is text");

        let mut r = recipe();
        r["photo"] = json!(STANDARD.encode(b"<script>not a jpeg</script>"));
        assert_eq!(post(r).await.0, StatusCode::BAD_REQUEST, "photo that is not a JPEG");

        let (status, _) = call(&app, "POST", "/api/community/recipes", None, Some(recipe())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "missing device token");

        let mut r = recipe();
        r.as_object_mut().unwrap().remove("fingerprint");
        assert_eq!(post(r).await.0, StatusCode::BAD_REQUEST, "missing fingerprint");
    }

    #[tokio::test]
    async fn keeps_out_links_emails_phones_and_insults() {
        let app = app().await;
        for (what, name) in [
            ("a link", "Tacos www.tacos.com"),
            ("a link with http", "Mira http://x"),
            ("a domain", "Pide en tacosya.mx hoy"),
            ("an email", "Escribe a ana@correo"),
            ("a handle", "Sigueme @ana"),
            ("a phone number", "Llama al 55 1234 5678"),
            ("an insult", "Sopa del PENDEJO"),
            ("an insult with accents", "Cabrón al pastor"),
        ] {
            let mut r = recipe_named(name);
            r["author"] = json!(null);
            assert_eq!(publish(&app, TOKEN_A, r).await.0, StatusCode::BAD_REQUEST, "{what}");
        }

        let mut r = recipe();
        r["author"] = json!("visita tacos.com");
        assert_eq!(publish(&app, TOKEN_A, r).await.0, StatusCode::BAD_REQUEST, "a link in the author");

        let mut r = recipe();
        r["ingredients"] = json!([{ "kind": "generic", "name": "Puta madre", "emoji": "🧂", "qty": 1, "unit": "g" }]);
        assert_eq!(publish(&app, TOKEN_A, r).await.0, StatusCode::BAD_REQUEST, "an insult in an ingredient");

        // Ordinary text that looks a little like those cases is fine.
        for name in ["Salsa 3.5 picante", "Computadora de tacos", "Pollo con mole 2x1"] {
            let (status, body) = publish(&app, TOKEN_A, recipe_named(name)).await;
            assert_eq!(status, StatusCode::CREATED, "{name}: {body}");
        }
    }

    #[tokio::test]
    async fn invisible_characters_are_removed() {
        let app = app().await;
        let (status, created) = publish(&app, TOKEN_A, recipe_named("So\u{200B}pa\u{202E} de\u{00AD} ajo")).await;
        assert_eq!(status, StatusCode::CREATED);
        let id = created["id"].as_i64().unwrap();
        let (_, d) = call(&app, "GET", &format!("/api/community/recipes/{id}"), None, None).await;
        assert_eq!(d["name"], "Sopa de ajo");

        // Hiding a word between invisible characters does not get it past the filter.
        let (status, _) = publish(&app, TOKEN_A, recipe_named("pen\u{200B}dejo")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn the_same_recipe_cannot_be_shared_twice() {
        let app = app().await;
        assert_eq!(publish(&app, TOKEN_A, recipe_named("Pozole")).await.0, StatusCode::CREATED);
        let (status, body) = publish(&app, TOKEN_B, recipe_named("  POZOLE ")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "same name and ingredients, even from another device: {body}");
        let mut other = recipe_named("Pozole");
        other["ingredients"] = json!([{ "kind": "product", "productId": 7, "qty": 5 }]);
        assert_eq!(publish(&app, TOKEN_B, other).await.0, StatusCode::CREATED, "other ingredients: another recipe");
    }

    async fn like_as(app: &Router, id: i64, token: &str, method: &str) -> (StatusCode, Value) {
        call(app, method, &format!("/api/community/recipes/{id}/like"), Some(token), None).await
    }

    const TOKEN_C: &str = "cccccccccccccccccccccccccccccccc";

    #[tokio::test]
    async fn a_like_counts_once_per_device_and_can_be_taken_back() {
        let (app, pool) = setup().await;
        let (_, created) = publish(&app, TOKEN_A, recipe()).await;
        let id = created["id"].as_i64().unwrap();
        let uri = format!("/api/community/recipes/{id}");

        let (status, body) = like_as(&app, id, TOKEN_B, "POST").await;
        assert_eq!((status, &body["likes"], &body["liked"]), (StatusCode::OK, &json!(1), &json!(true)));
        let (_, body) = like_as(&app, id, TOKEN_B, "POST").await;
        assert_eq!(body["likes"], 1, "the same device again counts once");
        let (_, body) = like_as(&app, id, TOKEN_C, "POST").await;
        assert_eq!(body["likes"], 2);

        // Everyone sees the count; each device sees whether it liked.
        let (_, page) = call(&app, "GET", "/api/community/recipes", Some(TOKEN_B), None).await;
        assert_eq!((&page["items"][0]["likes"], &page["items"][0]["liked"]), (&json!(2), &json!(true)));
        let (_, page) = call(&app, "GET", "/api/community/recipes", Some(TOKEN_A), None).await;
        assert_eq!((&page["items"][0]["likes"], &page["items"][0]["liked"]), (&json!(2), &json!(false)));
        let (_, d) = call(&app, "GET", &uri, Some(TOKEN_C), None).await;
        assert_eq!((&d["likes"], &d["liked"]), (&json!(2), &json!(true)));
        let (_, d) = call(&app, "GET", &uri, None, None).await;
        assert_eq!((&d["likes"], &d["liked"]), (&json!(2), &json!(false)), "without a token: the count, not liked");

        let (_, body) = like_as(&app, id, TOKEN_B, "DELETE").await;
        assert_eq!((&body["likes"], &body["liked"]), (&json!(1), &json!(false)));
        let (_, body) = like_as(&app, id, TOKEN_B, "DELETE").await;
        assert_eq!(body["likes"], 1, "taking back what was not given changes nothing");

        // The likes go with the recipe.
        assert_eq!(call(&app, "DELETE", &uri, Some(TOKEN_A), None).await.0, StatusCode::NO_CONTENT);
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM recipe_likes").fetch_one(&pool).await.unwrap();
        assert_eq!(left, 0);
    }

    #[tokio::test]
    async fn likes_are_checked() {
        let app = app().await;
        let (_, created) = publish(&app, TOKEN_A, recipe()).await;
        let id = created["id"].as_i64().unwrap();

        assert_eq!(like_as(&app, id, TOKEN_A, "POST").await.0, StatusCode::BAD_REQUEST, "your own recipe");
        let (status, _) = call(&app, "POST", &format!("/api/community/recipes/{id}/like"), None, None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "no device token");
        assert_eq!(like_as(&app, 9999, TOKEN_B, "POST").await.0, StatusCode::NOT_FOUND, "no such recipe");

        // A hidden recipe cannot be liked.
        for n in 1..=3 {
            report_as(&app, id, n).await;
        }
        assert_eq!(like_as(&app, id, TOKEN_B, "POST").await.0, StatusCode::NOT_FOUND, "hidden");
    }

    #[tokio::test]
    async fn likes_are_limited_per_address() {
        let app = app().await;
        let (_, created) = publish(&app, TOKEN_A, recipe()).await;
        let id = created["id"].as_i64().unwrap();
        for _ in 0..LIKES_PER_WINDOW {
            assert_eq!(like_as(&app, id, TOKEN_B, "POST").await.0, StatusCode::OK);
        }
        assert_eq!(like_as(&app, id, TOKEN_B, "POST").await.0, StatusCode::TOO_MANY_REQUESTS);
    }

    const TOKEN_D: &str = "dddddddddddddddddddddddddddddddd";

    async fn names(app: &Router, query: &str) -> Vec<String> {
        let (status, page) = call(app, "GET", &format!("/api/community/recipes?{query}"), Some(TOKEN_A), None).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        page["items"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap().to_string()).collect()
    }

    #[tokio::test]
    async fn recipes_can_be_listed_newest_most_liked_or_most_viewed() {
        let app = app().await;
        let mut ids = Vec::new();
        for name in ["Primera", "Segunda", "Tercera"] {
            let (status, created) = publish(&app, TOKEN_A, recipe_named(name)).await;
            assert_eq!(status, StatusCode::CREATED, "{created}");
            ids.push(created["id"].as_i64().unwrap());
        }
        let [first, second, third] = [ids[0], ids[1], ids[2]];

        // Likes: second has 2, first has 1, third none.
        for (id, who) in [(second, TOKEN_B), (second, TOKEN_C), (first, TOKEN_B)] {
            assert_eq!(like_as(&app, id, who, "POST").await.0, StatusCode::OK);
        }
        // Views: first has 3 devices, third has 1, second none.
        for (id, who) in [(first, TOKEN_B), (first, TOKEN_C), (first, TOKEN_D), (third, TOKEN_B)] {
            assert_eq!(call(&app, "GET", &format!("/api/community/recipes/{id}"), Some(who), None).await.0, StatusCode::OK);
        }

        assert_eq!(names(&app, "").await, ["Tercera", "Segunda", "Primera"], "newest first by default");
        assert_eq!(names(&app, "sort=new").await, ["Tercera", "Segunda", "Primera"]);
        assert_eq!(names(&app, "sort=likes").await, ["Segunda", "Primera", "Tercera"]);
        assert_eq!(names(&app, "sort=views").await, ["Primera", "Tercera", "Segunda"]);
        assert_eq!(names(&app, "sort=views&q=seg").await, ["Segunda"], "the order works with a search");
        let (status, _) = call(&app, "GET", "/api/community/recipes?sort=popular", None, None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "an order that does not exist");

        // The counts are in the list.
        let (_, page) = call(&app, "GET", "/api/community/recipes?sort=views", None, None).await;
        assert_eq!((&page["items"][0]["views"], &page["items"][0]["likes"]), (&json!(3), &json!(1)));
    }

    #[tokio::test]
    async fn a_device_counts_once_and_its_author_not_at_all() {
        let app = app().await;
        let (_, created) = publish(&app, TOKEN_A, recipe()).await;
        let uri = format!("/api/community/recipes/{}", created["id"]);

        let views = |who: Option<&'static str>| {
            let (app, uri) = (app.clone(), uri.clone());
            async move { call(&app, "GET", &uri, who, None).await.1["views"].as_i64().unwrap() }
        };
        assert_eq!(views(Some(TOKEN_A)).await, 0, "the author opening it adds nothing");
        assert_eq!(views(Some(TOKEN_B)).await, 1);
        assert_eq!(views(Some(TOKEN_B)).await, 1, "again, same device");
        assert_eq!(views(None).await, 1, "without a device token it is shown but not counted");
        assert_eq!(views(Some(TOKEN_C)).await, 2);
    }

    #[tokio::test]
    async fn views_stop_counting_past_the_limit_but_recipes_keep_opening() {
        let app = app().await;
        let (_, created) = publish(&app, TOKEN_A, recipe()).await;
        let uri = format!("/api/community/recipes/{}", created["id"]);
        for _ in 0..VIEWS_PER_WINDOW {
            assert_eq!(call(&app, "GET", &uri, Some(TOKEN_B), None).await.0, StatusCode::OK);
        }
        let (status, body) = call(&app, "GET", &uri, Some(TOKEN_C), None).await;
        assert_eq!(status, StatusCode::OK, "it still opens");
        assert_eq!(body["views"], 1, "but a new device is not counted any more from this address");
    }

    fn with_ingredients(name: &str, ingredients: Value) -> Value {
        let mut r = recipe_named(name);
        r["ingredients"] = ingredients;
        r
    }

    fn generic(name: &str) -> Value {
        json!({ "kind": "generic", "name": name, "emoji": "🥣", "qty": 1, "unit": "pza" })
    }

    #[tokio::test]
    async fn recipes_with_some_ingredients_can_be_left_out() {
        let app = app().await;
        // The product with id 7 is "Salsa verde" in this database.
        for (name, ingredients) in [
            ("Con salsa", json!([generic("Jitomate"), { "kind": "product", "productId": 7, "qty": 1 }])),
            ("Con cebolla", json!([generic("Cebolla morada"), generic("Jalapeño")])),
            ("Con ajo", json!([generic("Ajo")])),
        ] {
            let (status, created) = publish(&app, TOKEN_A, with_ingredients(name, ingredients)).await;
            assert_eq!(status, StatusCode::CREATED, "{name}: {created}");
        }
        // `names` sorts nothing: newest first, so the expected lists are in that order.
        assert_eq!(names(&app, "").await, ["Con ajo", "Con cebolla", "Con salsa"]);
        assert_eq!(names(&app, "exclude=").await.len(), 3, "an empty list leaves nothing out");

        assert_eq!(names(&app, "exclude=cebolla").await, ["Con ajo", "Con salsa"], "part of a name is enough");
        assert_eq!(names(&app, "exclude=CEBOLLA").await, ["Con ajo", "Con salsa"], "capitals do not matter");
        assert_eq!(names(&app, "exclude=jalapeno").await, ["Con ajo", "Con salsa"], "accents and the letter ñ do not matter");
        assert_eq!(names(&app, "exclude=salsa").await, ["Con ajo", "Con cebolla"], "products are found by their catalog name");
        assert_eq!(names(&app, "exclude=cebolla,%20salsa").await, ["Con ajo"], "several at once");
        assert_eq!(names(&app, "exclude=cebolla,,%20,ajo,salsa").await.len(), 0, "empty ones are ignored");
        assert_eq!(names(&app, "exclude=pollo").await.len(), 3, "nothing has chicken");
        assert_eq!(names(&app, "exclude=%25").await.len(), 3, "a % is a plain character, not a wildcard");
        assert_eq!(names(&app, "exclude=cebolla&q=con").await, ["Con ajo", "Con salsa"], "with a search");
        assert_eq!(names(&app, "exclude=cebolla&sort=views").await.len(), 2, "with an order");

        // The total counts what is left, so "load more" is right.
        let (_, page) = call(&app, "GET", "/api/community/recipes?exclude=cebolla", None, None).await;
        assert_eq!(page["total"], 2);

        // Products picked from the catalog are left out by id (7 is "Salsa verde").
        assert_eq!(names(&app, "exclude_products=7").await, ["Con ajo", "Con cebolla"]);
        assert_eq!(names(&app, "exclude_products=8,99").await.len(), 3, "ids no recipe uses leave everything in");
        assert_eq!(names(&app, "exclude_products=abc,,%207").await, ["Con ajo", "Con cebolla"], "what is not a number is ignored");
        assert_eq!(names(&app, "exclude_products=7&exclude=ajo").await, ["Con cebolla"], "together with words");
        let (_, page) = call(&app, "GET", "/api/community/recipes?exclude_products=7", None, None).await;
        assert_eq!(page["total"], 2);
    }

    #[test]
    fn the_product_ids_to_leave_out_are_read_carefully() {
        assert_eq!(excluded_products("7, 12,x,,-3"), [7, 12, -3]);
        assert!(excluded_products("").is_empty());
        assert_eq!(excluded_products(&(1..=100).map(|n| n.to_string()).collect::<Vec<_>>().join(",")).len(), MAX_EXCLUDED_PRODUCTS);
    }

    #[test]
    fn the_words_to_leave_out_are_tidied() {
        assert_eq!(excluded_terms(" Cebolla , JALAPEÑO,, chile  "), ["cebolla", "jalapeno", "chile"]);
        assert_eq!(excluded_terms("a,b,c,d,e,f,g,h,i,j,k,l").len(), MAX_EXCLUDED);
        assert!(excluded_terms(&"x".repeat(MAX_EXCLUDED_LEN + 1)).is_empty(), "too long to be an ingredient");
        assert!(excluded_terms("  ,  ").is_empty());
    }

    #[test]
    fn phone_numbers_are_runs_of_digits_not_digits_in_a_text() {
        for phone in ["Llama al 55 1234 5678", "5512345678", "55-1234-5678", "(55) 1234 5678", "+52 55 1234 5678"] {
            assert!(has_phone_number(phone), "{phone}");
        }
        for text in [
            "Hornea a 180 °C por 45 minutos con 250 g de harina y 2 huevos",
            "2x1 en tortillas",
            "1234567",
            "Paso 1.\nPaso 2.\nPaso 3: 10 12 15",
        ] {
            assert!(!has_phone_number(text), "{text}");
        }
    }

    #[test]
    fn steps_keep_their_lines_but_not_blank_runs_or_invisible_characters() {
        assert_eq!(clean_steps("  1. Pica  la\u{200B} cebolla.\r\n\r\n\r\n\r\n2.\tFríe.\n\n"), "1. Pica la cebolla.\n\n2. Fríe.");
        assert_eq!(clean_steps("\n\n  \n"), "");
        assert_eq!(clean_steps("uno\ndos\ntres"), "uno\ndos\ntres");
    }

    #[tokio::test]
    async fn steps_are_optional_and_come_back_tidied() {
        let app = app().await;
        let steps = "  1. Pica la\u{200B} cebolla.\r\n\r\n\r\n\r\n2.   Hornea a 180 °C por 45 minutos, con 250 g de harina y 2 huevos.\n\n";
        let mut with = recipe_named("Con pasos");
        with["steps"] = json!(steps);
        let (status, created) = publish(&app, TOKEN_A, with).await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let (_, d) = call(&app, "GET", &format!("/api/community/recipes/{}", created["id"]), None, None).await;
        assert_eq!(d["steps"], "1. Pica la cebolla.\n\n2. Hornea a 180 °C por 45 minutos, con 250 g de harina y 2 huevos.");

        let (_, created) = publish(&app, TOKEN_A, recipe_named("Sin pasos")).await;
        let (_, d) = call(&app, "GET", &format!("/api/community/recipes/{}", created["id"]), None, None).await;
        assert!(d["steps"].is_null(), "optional");

        let mut blank = recipe_named("Pasos en blanco");
        blank["steps"] = json!("  \n \n");
        let (_, created) = publish(&app, TOKEN_A, blank).await;
        let (_, d) = call(&app, "GET", &format!("/api/community/recipes/{}", created["id"]), None, None).await;
        assert!(d["steps"].is_null(), "only blanks is the same as nothing");
    }

    #[tokio::test]
    async fn steps_follow_the_same_rules_as_the_rest_of_the_recipe() {
        let app = app().await;
        for (what, text) in [
            ("a link", "Mezcla y mira www.tacos.com para más".to_string()),
            ("an email", "Escribe a ana@correo".to_string()),
            ("a phone number", "Cuando termines llama al 55 1234 5678".to_string()),
            ("an insult", "Mezcla bien, pendejo".to_string()),
            ("too long", "a".repeat(MAX_STEPS_CHARS + 1)),
        ] {
            let mut r = recipe_named(what);
            r["steps"] = json!(text);
            assert_eq!(publish(&app, TOKEN_A, r).await.0, StatusCode::BAD_REQUEST, "{what}");
        }
        let mut longest = recipe_named("Lo más largo");
        longest["steps"] = json!("a".repeat(MAX_STEPS_CHARS));
        assert_eq!(publish(&app, TOKEN_A, longest).await.0, StatusCode::CREATED, "exactly the limit is fine");
    }

    #[test]
    fn photos_must_be_complete_jpegs_of_a_sane_size() {
        let jpeg = &JPEG[..];
        assert!(jpeg_ok(jpeg));
        assert!(!jpeg_ok(&jpeg[..jpeg.len() - 2]), "not closed");
        assert!(!jpeg_ok(&jpeg[2..]), "does not start right");
        assert!(!jpeg_ok(&[0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3]), "no frame, no scan");
        assert!(!jpeg_ok(b"<script>alert(1)</script>"));
        let mut tiny = jpeg.to_vec();
        tiny[9] = 0x00;
        tiny[10] = 0x01; // 1 pixel wide
        assert!(!jpeg_ok(&tiny), "too small");
        let mut huge = jpeg.to_vec();
        huge[7] = 0xFF; // over 65,000 pixels tall
        assert!(!jpeg_ok(&huge), "too big");
        let mut cut = jpeg.to_vec();
        cut[4] = 0xFF; // a frame header that claims to be longer than the file
        assert!(!jpeg_ok(&cut));
    }

    #[tokio::test]
    async fn serves_photo_and_limits_posts() {
        let app = app().await;
        let mut r = recipe_named("Con foto");
        r["photo"] = json!(STANDARD.encode(JPEG));
        let (status, created) = publish(&app, TOKEN_A, r).await;
        assert_eq!(status, StatusCode::CREATED);
        let id = created["id"].as_i64().unwrap();

        let mut req = Request::builder().uri(format!("/api/community/recipes/{id}/photo")).body(Body::empty()).unwrap();
        req.extensions_mut().insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 1))));
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[header::CONTENT_TYPE], "image/jpeg");
        assert_eq!(res.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");

        // One post is done; the rest of the hourly allowance goes, then the next one is refused.
        for n in 1..POSTS_PER_WINDOW {
            assert_eq!(publish(&app, TOKEN_A, recipe_named(&format!("Receta {n}"))).await.0, StatusCode::CREATED);
        }
        assert_eq!(publish(&app, TOKEN_A, recipe_named("Una más")).await.0, StatusCode::TOO_MANY_REQUESTS);
    }

    /// Stands in for OpenAI's moderation endpoint: flags a picture whose image data contains the
    /// bytes BA D0, and counts how many times it was asked.
    async fn fake_moderation(status: StatusCode) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let handler = move |headers: HeaderMap, Json(body): Json<Value>| {
            let seen = seen.clone();
            async move {
                seen.fetch_add(1, Ordering::SeqCst);
                assert_eq!(headers[header::AUTHORIZATION], "Bearer test-key");
                assert_eq!(body["model"], "omni-moderation-latest");
                assert_eq!(body["input"].as_array().unwrap().len(), 1, "the picture and nothing else");
                assert_eq!(body["input"][0]["type"], "image_url");
                let url = body["input"][0]["image_url"]["url"].as_str().unwrap();
                let data = url.strip_prefix("data:image/jpeg;base64,").expect("a JPEG data URL");
                let flagged = STANDARD.decode(data).unwrap().windows(2).any(|w| w == [0xBA, 0xD0]);
                (status, Json(json!({ "results": [{ "flagged": flagged, "categories": { "sexual": flagged, "violence": false } }] })))
            }
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1/moderations", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, Router::new().route("/v1/moderations", post(handler))).await });
        (url, calls)
    }

    /// The test JPEG with different image data.
    fn jpeg_with(data: [u8; 4]) -> String {
        let mut bytes = JPEG.to_vec();
        bytes[31..35].copy_from_slice(&data);
        assert!(jpeg_ok(&bytes));
        STANDARD.encode(bytes)
    }

    #[tokio::test]
    async fn photos_are_checked_before_they_are_published() {
        use std::sync::atomic::Ordering;
        let (url, calls) = fake_moderation(StatusCode::OK).await;
        let (app, _) = setup_with(PhotoCheck::for_tests(url)).await;

        let mut clean = recipe_named("Con foto limpia");
        clean["photo"] = json!(jpeg_with([1, 2, 3, 4]));
        assert_eq!(publish(&app, TOKEN_A, clean).await.0, StatusCode::CREATED);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let mut flagged = recipe_named("Con foto mala");
        flagged["photo"] = json!(jpeg_with([0xBA, 0xD0, 3, 4]));
        let (status, body) = publish(&app, TOKEN_A, flagged).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body["error"].as_str().unwrap().contains("reglas de la comunidad"), "{body}");
        let (_, page) = call(&app, "GET", "/api/community/recipes", None, None).await;
        assert_eq!(page["total"], 1, "the recipe with the flagged photo was not published");

        // Nothing is sent when there is no picture, or when it is not even a valid JPEG.
        assert_eq!(publish(&app, TOKEN_A, recipe_named("Sin foto")).await.0, StatusCode::CREATED);
        let mut broken = recipe_named("Foto rota");
        broken["photo"] = json!(STANDARD.encode(b"not a jpeg"));
        assert_eq!(publish(&app, TOKEN_A, broken).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn a_photo_that_cannot_be_checked_is_not_published() {
        let with_photo = |name: &str| {
            let mut r = recipe_named(name);
            r["photo"] = json!(jpeg_with([1, 2, 3, 4]));
            r
        };
        let (url, _) = fake_moderation(StatusCode::INTERNAL_SERVER_ERROR).await;
        let down = "http://127.0.0.1:9/v1/moderations".to_string(); // nothing listens on port 9 here
        for (what, url) in [("the service fails", url), ("the service is unreachable", down)] {
            let (app, _) = setup_with(PhotoCheck::for_tests(url)).await;
            let (status, body) = publish(&app, TOKEN_A, with_photo("Foto sin revisar")).await;
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{what}: {body}");
            let (_, page) = call(&app, "GET", "/api/community/recipes", None, None).await;
            assert_eq!(page["total"], 0, "{what}: nothing was published");
            assert_eq!(publish(&app, TOKEN_A, recipe_named("Sin foto")).await.0, StatusCode::CREATED, "{what}: text is fine");
        }
    }

    #[tokio::test]
    async fn without_a_key_photos_are_refused_and_recipes_without_them_are_not() {
        let (app, _) = setup_with(PhotoCheck::NoPhotos).await;
        let mut r = recipe_named("Con foto");
        r["photo"] = json!(jpeg_with([1, 2, 3, 4]));
        let (status, body) = publish(&app, TOKEN_A, r).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body["error"].as_str().unwrap().contains("no se aceptan fotos"), "{body}");
        assert_eq!(publish(&app, TOKEN_A, recipe_named("Sin foto")).await.0, StatusCode::CREATED);
    }

    async fn insert_recipes(pool: &SqlitePool, owner: &str, count: i64) {
        for n in 0..count {
            sqlx::query(
                "INSERT INTO community_recipes (name, ingredients, owner_hash, created_at) \
                 VALUES (?, '[]', ?, strftime('%Y-%m-%dT%H:%M:%SZ','now'))",
            )
            .bind(format!("Relleno {owner} {n}"))
            .bind(owner)
            .execute(pool)
            .await
            .unwrap();
        }
    }

    #[tokio::test]
    async fn a_device_has_a_daily_limit_and_so_does_the_whole_community() {
        let (app, pool) = setup().await;
        insert_recipes(&pool, &sha256_hex(TOKEN_A), DEVICE_POSTS_PER_DAY).await;
        assert_eq!(publish(&app, TOKEN_A, recipe_named("Otra")).await.0, StatusCode::TOO_MANY_REQUESTS, "device");
        assert_eq!(publish(&app, TOKEN_B, recipe_named("Otra")).await.0, StatusCode::CREATED, "another device is fine");

        insert_recipes(&pool, "relleno", GLOBAL_POSTS_PER_DAY).await;
        let (status, body) = publish(&app, "cccccccccccccccccccccccccccccccc", recipe_named("Ya no cabe")).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "everyone: {body}");
    }

    #[tokio::test]
    async fn proof_of_work_is_needed_to_publish_and_to_report() {
        let altcha = Altcha::easy();
        let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        crate::db::init_schema(&pool).await.unwrap();
        let app = router(pool, altcha.clone(), PhotoCheck::Off);
        let ip = [127, 0, 0, 1];

        // No products here (this database has none): the only thing wrong with these is the proof.
        let salt_only = json!([{ "kind": "generic", "name": "Sal", "emoji": "🧂", "qty": 1, "unit": "g" }]);
        let mut no_proof = recipe_named("Sin prueba");
        no_proof["ingredients"] = salt_only.clone();
        assert_eq!(publish(&app, TOKEN_A, no_proof).await.0, StatusCode::BAD_REQUEST);

        let mut r = recipe_named("Con prueba");
        r["ingredients"] = salt_only;
        r["altcha"] = json!(crate::altcha::solve(&altcha.issue(ip.into())));
        let (status, created) = publish(&app, TOKEN_A, r.clone()).await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let id = created["id"].as_i64().unwrap();

        // The same proof does not work again, even for another recipe.
        r["name"] = json!("Otra con la misma prueba");
        assert_eq!(publish(&app, TOKEN_A, r).await.0, StatusCode::BAD_REQUEST);

        let uri = format!("/api/community/recipes/{id}/report");
        let report = json!({ "reason": "spam", "fingerprint": fp(2) });
        assert_eq!(call(&app, "POST", &uri, Some(TOKEN_B), Some(report.clone())).await.0, StatusCode::BAD_REQUEST);
        let mut with_proof = report;
        with_proof["altcha"] = json!(crate::altcha::solve(&altcha.issue(ip.into())));
        assert_eq!(call(&app, "POST", &uri, Some(TOKEN_B), Some(with_proof)).await.0, StatusCode::NO_CONTENT);
    }

    #[tokio::test]
    async fn three_different_people_hide_a_recipe() {
        let app = app().await;
        let (_, created) = publish(&app, TOKEN_A, recipe()).await;
        let id = created["id"].as_i64().unwrap();
        let uri = format!("/api/community/recipes/{id}");

        assert_eq!(report_as(&app, id, 1).await, StatusCode::NO_CONTENT);
        assert_eq!(report_as(&app, id, 1).await, StatusCode::NO_CONTENT, "the same device again counts once");
        assert_eq!(report_as(&app, id, 2).await, StatusCode::NO_CONTENT);
        assert_eq!(call(&app, "GET", &uri, None, None).await.0, StatusCode::OK, "two people are not enough");

        assert_eq!(report_as(&app, id, 3).await, StatusCode::NO_CONTENT);
        assert_eq!(call(&app, "GET", &uri, None, None).await.0, StatusCode::NOT_FOUND, "hidden");
        assert_eq!(call(&app, "GET", &format!("{uri}/photo"), None, None).await.0, StatusCode::NOT_FOUND);
        let (_, page) = call(&app, "GET", "/api/community/recipes", Some(TOKEN_A), None).await;
        assert_eq!(page["total"], 0, "gone from the list too");
        let (_, page) = call(&app, "GET", "/api/community/recipes?q=sopa", Some(TOKEN_A), None).await;
        assert_eq!(page["total"], 0, "and from searches");
    }

    #[tokio::test]
    async fn one_person_with_many_tokens_cannot_hide_a_recipe() {
        let app = app().await;
        let (_, created) = publish(&app, TOKEN_A, recipe()).await;
        let id = created["id"].as_i64().unwrap();
        // Five tokens, but the same address and the same browser.
        for n in 1..=5u32 {
            let token = format!("{n:0>32}");
            let body = json!({ "reason": "spam", "fingerprint": fp(9) });
            let uri = format!("/api/community/recipes/{id}/report");
            let status = call_from(&app, [10, 9, 9, 9], "POST", &uri, Some(&token), Some(body)).await.0;
            assert_eq!(status, StatusCode::NO_CONTENT);
        }
        assert_eq!(call(&app, "GET", &format!("/api/community/recipes/{id}"), None, None).await.0, StatusCode::OK);
    }

    #[tokio::test]
    async fn reports_are_checked() {
        let app = app().await;
        let (_, created) = publish(&app, TOKEN_A, recipe()).await;
        let id = created["id"].as_i64().unwrap();
        let uri = format!("/api/community/recipes/{id}/report");
        let ok = json!({ "reason": "spam", "fingerprint": fp(2) });

        assert_eq!(call(&app, "POST", &uri, Some(TOKEN_A), Some(ok.clone())).await.0, StatusCode::BAD_REQUEST, "own recipe");
        assert_eq!(call(&app, "POST", &uri, None, Some(ok.clone())).await.0, StatusCode::BAD_REQUEST, "no token");
        let bad_reason = json!({ "reason": "porque sí", "fingerprint": fp(2) });
        assert_eq!(call(&app, "POST", &uri, Some(TOKEN_B), Some(bad_reason)).await.0, StatusCode::BAD_REQUEST);
        let no_fp = json!({ "reason": "spam" });
        assert_eq!(call(&app, "POST", &uri, Some(TOKEN_B), Some(no_fp)).await.0, StatusCode::BAD_REQUEST);
        let missing = "/api/community/recipes/9999/report";
        assert_eq!(call(&app, "POST", missing, Some(TOKEN_B), Some(ok.clone())).await.0, StatusCode::NOT_FOUND);
        assert_eq!(call(&app, "POST", &uri, Some(TOKEN_B), Some(ok)).await.0, StatusCode::NO_CONTENT);
    }

    #[tokio::test]
    async fn blocked_devices_cannot_publish() {
        let (app, pool) = setup().await;
        let blocked = |kind: &'static str, a: String, b: String| {
            let pool = pool.clone();
            async move {
                sqlx::query("INSERT INTO blocked_devices (kind, a, b, created_at) VALUES (?, ?, ?, 't')")
                    .bind(kind)
                    .bind(a)
                    .bind(b)
                    .execute(&pool)
                    .await
                    .unwrap();
            }
        };

        // By token: wherever it comes from.
        blocked("owner", sha256_hex(TOKEN_A), String::new()).await;
        assert_eq!(publish(&app, TOKEN_A, recipe_named("Uno")).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(publish(&app, TOKEN_B, recipe_named("Uno")).await.0, StatusCode::CREATED);

        // By browser and address together: a new token does not help, another address does.
        blocked("browser", fingerprint_hash(Some(&fp(5))).unwrap(), ip_key([127, 0, 0, 1].into())).await;
        let mut r = recipe_named("Dos");
        r["fingerprint"] = json!(fp(5));
        let token = "dddddddddddddddddddddddddddddddd";
        assert_eq!(publish(&app, token, r.clone()).await.0, StatusCode::BAD_REQUEST, "same browser, same address");
        let (status, _) =
            call_from(&app, [10, 1, 1, 1], "POST", "/api/community/recipes", Some(token), Some(r.clone())).await;
        assert_eq!(status, StatusCode::CREATED, "same browser model on another connection is not blocked");
    }
}
