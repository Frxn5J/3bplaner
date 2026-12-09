//! Recipes shared by people using the app. There are no accounts: each device keeps a random
//! token and the server stores only its hash, which is what lets that device delete its own posts.

use crate::common::{
    Error, Limiter, Res, bad, check_rate, client_ip, device_token, sha256_hex, trust_proxy_from_env,
};
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, QueryBuilder, Sqlite, SqlitePool};
use std::collections::HashMap;
use std::net::SocketAddr;

const MAX_BODY: usize = 700_000;
const MAX_PHOTO_BYTES: usize = 400_000;
const POSTS_PER_WINDOW: usize = 5;
const TOO_MANY_POSTS: &str = "Publicaste muchas recetas seguidas. Intenta más tarde.";
const NO_RECIPE: &str = "La receta no existe.";

#[derive(Clone)]
struct Community {
    pool: SqlitePool,
    limiter: Limiter,
    trust_proxy: bool,
}

pub fn router(pool: SqlitePool) -> Router {
    let trust_proxy = trust_proxy_from_env();
    let state = Community { pool, limiter: Limiter::default(), trust_proxy };
    Router::new()
        .route(
            "/api/community/recipes",
            get(list).post(create).layer(DefaultBodyLimit::max(MAX_BODY)),
        )
        .route("/api/community/recipes/{id}", get(detail).delete(remove))
        .route("/api/community/recipes/{id}/photo", get(photo))
        .with_state(state)
}

// ---- model -----------------------------------------------------------------

/// What is stored. Products keep only their id: name and picture are read from our own catalog,
/// so nobody can attach an arbitrary image link to a recipe.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Stored {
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
    /// JPEG, base64 without the `data:` prefix.
    photo: Option<String>,
}

fn clean(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn valid_qty(q: f64) -> bool {
    q.is_finite() && q > 0.0 && q <= 10_000.0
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
                if emoji.is_empty() || emoji.chars().count() > 8 {
                    return bad("Ícono inválido.");
                }
                if !valid_qty(qty) {
                    return bad("Cantidad inválida.");
                }
                out.push(Stored::Generic { name, emoji, qty, unit });
            }
        }
    }
    Ok(out)
}

fn decode_photo(b64: &str) -> Res<Vec<u8>> {
    // Reject before decoding: base64 is ~4/3 of the real size.
    if b64.len() > MAX_PHOTO_BYTES * 4 / 3 + 8 {
        return bad("La foto es demasiado grande.");
    }
    let bytes = STANDARD.decode(b64.trim()).map_err(|_| Error::Bad("Foto inválida.".into()))?;
    if bytes.len() > MAX_PHOTO_BYTES || !bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return bad("La foto debe ser una imagen JPEG de menos de 400 KB.");
    }
    Ok(bytes)
}

fn owner_hash(headers: &HeaderMap) -> Res<String> {
    Ok(sha256_hex(device_token(headers)?))
}

/// Same hash for "no token" requests lists, which only need `mine` to be false.
fn optional_owner_hash(headers: &HeaderMap) -> String {
    owner_hash(headers).unwrap_or_default()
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

    let name = clean(&body.name);
    if name.is_empty() || name.chars().count() > 80 {
        return bad("El nombre debe tener entre 1 y 80 caracteres.");
    }
    let author = body.author.as_deref().map(clean).filter(|a| !a.is_empty());
    if author.as_ref().is_some_and(|a| a.chars().count() > 40) {
        return bad("El nombre del autor es demasiado largo.");
    }
    let ingredients = validate_ingredients(body.ingredients)?;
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

    // Rate limit last, so invalid requests do not use up the allowance.
    check_rate(&app.limiter, client_ip(&headers, addr.ip(), app.trust_proxy), POSTS_PER_WINDOW, TOO_MANY_POSTS)?;

    let id = sqlx::query(
        "INSERT INTO community_recipes (name, author, ingredients, photo, owner_hash, created_at) \
         VALUES (?, ?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ','now'))",
    )
    .bind(&name)
    .bind(&author)
    .bind(serde_json::to_string(&ingredients)?)
    .bind(&photo)
    .bind(&owner)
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
}

#[derive(Serialize)]
struct Page {
    items: Vec<Summary>,
    total: i64,
    page: i64,
    per_page: i64,
}

fn push_search(qb: &mut QueryBuilder<Sqlite>, q: &ListQuery) {
    if let Some(text) = q.q.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        let escaped = text.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        qb.push(" WHERE name LIKE ");
        qb.push_bind(format!("%{escaped}%"));
        qb.push(" ESCAPE '\\'");
    }
}

async fn list(
    State(app): State<Community>,
    headers: HeaderMap,
    Query(query): Query<ListQuery>,
) -> Res<Json<Page>> {
    let page = query.page.unwrap_or(1).max(1);
    let per_page = query.per_page.unwrap_or(20).clamp(1, 50);

    let mut count = QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM community_recipes");
    push_search(&mut count, &query);
    let total: i64 = count.build_query_scalar().fetch_one(&app.pool).await?;

    let mut qb = QueryBuilder::<Sqlite>::new(
        "SELECT id, name, author, created_at, json_array_length(ingredients) AS ingredient_count, \
         photo IS NOT NULL AS has_photo, owner_hash = ",
    );
    qb.push_bind(optional_owner_hash(&headers));
    qb.push(" AS mine FROM community_recipes");
    push_search(&mut qb, &query);
    qb.push(" ORDER BY created_at DESC, id DESC LIMIT ");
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
    has_photo: bool,
    mine: bool,
}

#[derive(Serialize)]
struct Detail {
    id: i64,
    name: String,
    author: Option<String>,
    created_at: String,
    has_photo: bool,
    mine: bool,
    ingredients: Vec<Resolved>,
}

async fn detail(State(app): State<Community>, headers: HeaderMap, Path(id): Path<i64>) -> Res<Json<Detail>> {
    let row: Option<Row> = sqlx::query_as(
        "SELECT id, name, author, created_at, ingredients, photo IS NOT NULL AS has_photo, \
         owner_hash = ? AS mine FROM community_recipes WHERE id = ?",
    )
    .bind(optional_owner_hash(&headers))
    .bind(id)
    .fetch_optional(&app.pool)
    .await?;
    let row = row.ok_or(Error::NotFound(NO_RECIPE))?;

    let stored: Vec<Stored> = serde_json::from_str(&row.ingredients)?;
    let ingredients = resolve(&app.pool, stored).await?;
    Ok(Json(Detail {
        id: row.id,
        name: row.name,
        author: row.author,
        created_at: row.created_at,
        has_photo: row.has_photo,
        mine: row.mine,
        ingredients,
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

async fn photo(State(app): State<Community>, Path(id): Path<i64>) -> Res<Response> {
    let bytes: Option<Option<Vec<u8>>> = sqlx::query_scalar("SELECT photo FROM community_recipes WHERE id = ?")
        .bind(id)
        .fetch_optional(&app.pool)
        .await?;
    let Some(Some(bytes)) = bytes else {
        return Err(Error::NotFound(NO_RECIPE));
    };
    Ok((
        [
            (header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg")),
            (header::CACHE_CONTROL, HeaderValue::from_static("public, max-age=86400")),
            (header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")),
        ],
        bytes,
    )
        .into_response())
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
            sqlx::query("DELETE FROM community_recipes WHERE id = ?").bind(id).execute(&app.pool).await?;
            Ok(StatusCode::NO_CONTENT)
        }
    }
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

    async fn app() -> Router {
        let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        crate::db::init_schema(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO products (id, name, slug, permalink, thumbnail_url, first_seen_at, last_seen_at) \
             VALUES (7, 'Salsa verde', 'salsa', 'x', 'https://img/7.jpg', 't', 't')",
        )
        .execute(&pool)
        .await
        .unwrap();
        router(pool)
    }

    async fn call(app: &Router, method: &str, uri: &str, token: Option<&str>, body: Option<Value>) -> (StatusCode, Value) {
        let mut req = Request::builder().method(method).uri(uri);
        if let Some(t) = token {
            req = req.header(TOKEN_HEADER, t);
        }
        let mut req = match body {
            Some(b) => req.header("content-type", "application/json").body(Body::from(b.to_string())).unwrap(),
            None => req.body(Body::empty()).unwrap(),
        };
        req.extensions_mut().insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 1234))));
        let res = app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    fn recipe() -> Value {
        json!({
            "name": "  Sopa   de verduras ",
            "author": "Ana",
            "ingredients": [
                { "kind": "product", "productId": 7, "qty": 2 },
                { "kind": "generic", "name": "Jitomate", "emoji": "🍅", "qty": 3, "unit": "pza" }
            ]
        })
    }

    #[tokio::test]
    async fn publish_list_detail_delete() {
        let app = app().await;

        let (status, created) = call(&app, "POST", "/api/community/recipes", Some(TOKEN_A), Some(recipe())).await;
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
        let post = |body: Value| call(&app, "POST", "/api/community/recipes", Some(TOKEN_A), Some(body));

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
        r["photo"] = json!(STANDARD.encode(b"<script>not a jpeg</script>"));
        assert_eq!(post(r).await.0, StatusCode::BAD_REQUEST, "photo that is not a JPEG");

        let (status, _) = call(&app, "POST", "/api/community/recipes", None, Some(recipe())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "missing device token");
    }

    #[tokio::test]
    async fn serves_photo_and_limits_posts() {
        let app = app().await;
        let mut r = recipe();
        r["photo"] = json!(STANDARD.encode([0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3]));
        let (status, created) = call(&app, "POST", "/api/community/recipes", Some(TOKEN_A), Some(r)).await;
        assert_eq!(status, StatusCode::CREATED);
        let id = created["id"].as_i64().unwrap();

        let mut req = Request::builder().uri(format!("/api/community/recipes/{id}/photo")).body(Body::empty()).unwrap();
        req.extensions_mut().insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 1))));
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[header::CONTENT_TYPE], "image/jpeg");
        assert_eq!(res.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");

        // One post is done; the rest of the hourly allowance goes, then the next one is refused.
        for _ in 1..POSTS_PER_WINDOW {
            assert_eq!(call(&app, "POST", "/api/community/recipes", Some(TOKEN_A), Some(recipe())).await.0, StatusCode::CREATED);
        }
        assert_eq!(
            call(&app, "POST", "/api/community/recipes", Some(TOKEN_A), Some(recipe())).await.0,
            StatusCode::TOO_MANY_REQUESTS
        );
    }
}
