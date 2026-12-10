use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, QueryBuilder, Sqlite, SqlitePool};
use std::collections::{HashMap, HashSet};

pub fn router(pool: SqlitePool) -> Router {
    Router::new()
        .route("/api/health", get(|| async { "ok" }))
        .route("/api/status", get(status))
        .route("/api/categories", get(categories))
        .route("/api/products", get(products))
        .route("/api/products/prices", get(product_prices))
        .route("/api/products/{id}", get(product))
        .with_state(pool)
}

struct AppError(anyhow::Error);

impl<E: Into<anyhow::Error>> From<E> for AppError {
    fn from(e: E) -> Self {
        Self(e.into())
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        tracing::error!("request failed: {:#}", self.0);
        (StatusCode::INTERNAL_SERVER_ERROR, "internal error").into_response()
    }
}

type ApiResult<T> = Result<T, AppError>;

#[derive(Serialize, FromRow)]
struct ScrapeRun {
    started_at: String,
    finished_at: Option<String>,
    status: String,
    products_total: Option<i64>,
    products_new: Option<i64>,
    error: Option<String>,
}

#[derive(Serialize)]
struct Status {
    active_products: i64,
    last_run: Option<ScrapeRun>,
}

async fn status(State(pool): State<SqlitePool>) -> ApiResult<Json<Status>> {
    let active_products = sqlx::query_scalar("SELECT COUNT(*) FROM products WHERE active = 1")
        .fetch_one(&pool)
        .await?;
    let last_run = sqlx::query_as(
        "SELECT started_at, finished_at, status, products_total, products_new, error \
         FROM scrape_runs ORDER BY id DESC LIMIT 1",
    )
    .fetch_optional(&pool)
    .await?;
    Ok(Json(Status { active_products, last_run }))
}

#[derive(Serialize, FromRow)]
struct CategoryRow {
    id: i64,
    name: String,
    slug: String,
    parent_id: i64,
}

#[derive(Serialize)]
struct Category {
    id: i64,
    name: String,
    slug: String,
    parent_id: i64,
    /// Products in this category or any of its subcategories.
    product_count: usize,
}

async fn categories(State(pool): State<SqlitePool>) -> ApiResult<Json<Vec<Category>>> {
    let rows: Vec<CategoryRow> =
        sqlx::query_as("SELECT id, name, slug, parent_id FROM categories ORDER BY name")
            .fetch_all(&pool)
            .await?;
    let links: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT pc.category_id, pc.product_id FROM product_categories pc \
         JOIN products p ON p.id = pc.product_id WHERE p.active = 1",
    )
    .fetch_all(&pool)
    .await?;

    let mut products_of: HashMap<i64, HashSet<i64>> = HashMap::new();
    for (category, product) in links {
        products_of.entry(category).or_default().insert(product);
    }
    let parent_of: HashMap<i64, i64> = rows.iter().map(|c| (c.id, c.parent_id)).collect();

    // Push each category's products up through all of its ancestors.
    let mut totals = products_of.clone();
    for (category, products) in &products_of {
        let mut current = parent_of.get(category).copied().unwrap_or(0);
        let mut hops = 0;
        while current != 0 && hops < 16 {
            totals.entry(current).or_default().extend(products);
            current = parent_of.get(&current).copied().unwrap_or(0);
            hops += 1;
        }
    }

    let result = rows
        .into_iter()
        .filter_map(|c| {
            let product_count = totals.get(&c.id).map_or(0, HashSet::len);
            (product_count > 0).then_some(Category {
                id: c.id,
                name: c.name,
                slug: c.slug,
                parent_id: c.parent_id,
                product_count,
            })
        })
        .collect();
    Ok(Json(result))
}

#[derive(Deserialize)]
struct ProductsQuery {
    category: Option<i64>,
    q: Option<String>,
    page: Option<i64>,
    per_page: Option<i64>,
}

#[derive(Serialize, FromRow)]
struct ProductSummary {
    id: i64,
    name: String,
    brand: Option<String>,
    price_cents: Option<i64>,
    /// Range agreed on by people reporting prices; empty until enough of them agree.
    price_min_cents: Option<i64>,
    price_max_cents: Option<i64>,
    thumbnail_url: Option<String>,
    in_stock: bool,
}

#[derive(Serialize)]
struct ProductPage {
    items: Vec<ProductSummary>,
    total: i64,
    page: i64,
    per_page: i64,
}

fn push_filters(qb: &mut QueryBuilder<Sqlite>, query: &ProductsQuery) {
    qb.push(" WHERE p.active = 1");
    if let Some(category) = query.category {
        qb.push(
            " AND p.id IN (SELECT product_id FROM product_categories WHERE category_id IN (\
             WITH RECURSIVE sub(id) AS (SELECT ",
        );
        qb.push_bind(category);
        qb.push(" UNION SELECT c.id FROM categories c JOIN sub ON c.parent_id = sub.id) SELECT id FROM sub))");
    }
    if let Some(text) = query.q.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        let escaped = text.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        let pattern = format!("%{escaped}%");
        qb.push(" AND (p.name LIKE ");
        qb.push_bind(pattern.clone());
        qb.push(" ESCAPE '\\' OR p.brand LIKE ");
        qb.push_bind(pattern);
        qb.push(" ESCAPE '\\')");
    }
}

async fn products(
    State(pool): State<SqlitePool>,
    Query(query): Query<ProductsQuery>,
) -> ApiResult<Json<ProductPage>> {
    let page = query.page.unwrap_or(1).max(1);
    let per_page = query.per_page.unwrap_or(24).clamp(1, 100);

    let mut count = QueryBuilder::new("SELECT COUNT(*) FROM products p");
    push_filters(&mut count, &query);
    let total: i64 = count.build_query_scalar().fetch_one(&pool).await?;

    let mut list = QueryBuilder::new(
        "SELECT p.id, p.name, p.brand, p.price_cents, r.min_cents AS price_min_cents, \
         r.max_cents AS price_max_cents, p.thumbnail_url, p.in_stock FROM products p \
         LEFT JOIN price_ranges r ON r.product_id = p.id AND r.active = 1",
    );
    push_filters(&mut list, &query);
    list.push(" ORDER BY p.name COLLATE NOCASE LIMIT ");
    list.push_bind(per_page);
    list.push(" OFFSET ");
    list.push_bind((page - 1) * per_page);
    let items: Vec<ProductSummary> = list.build_query_as().fetch_all(&pool).await?;

    Ok(Json(ProductPage { items, total, page, per_page }))
}

#[derive(Serialize, FromRow)]
struct ProductDetail {
    id: i64,
    name: String,
    sku: Option<String>,
    brand: Option<String>,
    short_description: String,
    description: String,
    price_cents: Option<i64>,
    price_min_cents: Option<i64>,
    price_max_cents: Option<i64>,
    /// How many reports back the current range.
    price_reports: i64,
    image_url: Option<String>,
    permalink: String,
    in_stock: bool,
}

#[derive(Serialize)]
struct ProductFull {
    #[serde(flatten)]
    product: ProductDetail,
    category_ids: Vec<i64>,
    /// The price this device reported, so the app can offer to change it.
    my_price_cents: Option<i64>,
}

async fn product(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Response> {
    let product: Option<ProductDetail> = sqlx::query_as(
        "SELECT p.id, p.name, p.sku, p.brand, p.short_description, p.description, p.price_cents, \
         r.min_cents AS price_min_cents, r.max_cents AS price_max_cents, \
         (SELECT MIN(COUNT(DISTINCT ip_hash), COUNT(DISTINCT fp_hash)) FROM price_reports WHERE range_id = r.id) AS price_reports, \
         p.image_url, p.permalink, p.in_stock \
         FROM products p LEFT JOIN price_ranges r ON r.product_id = p.id AND r.active = 1 \
         WHERE p.id = ? AND p.active = 1",
    )
    .bind(id)
    .fetch_optional(&pool)
    .await?;
    let Some(product) = product else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let category_ids =
        sqlx::query_scalar("SELECT category_id FROM product_categories WHERE product_id = ?")
            .bind(id)
            .fetch_all(&pool)
            .await?;
    let my_price_cents = match crate::prices::reporter_hash(&headers) {
        Some(hash) => {
            sqlx::query_scalar("SELECT cents FROM price_reports WHERE product_id = ? AND reporter_hash = ?")
                .bind(id)
                .bind(hash)
                .fetch_optional(&pool)
                .await?
        }
        None => None,
    };
    Ok(Json(ProductFull { product, category_ids, my_price_cents }).into_response())
}

const MAX_PRICE_IDS: usize = 200;

#[derive(Deserialize)]
struct PricesQuery {
    /// Comma separated product ids, e.g. `12,40,977`.
    ids: String,
}

#[derive(Serialize, FromRow)]
struct ProductPrice {
    id: i64,
    price_cents: Option<i64>,
    price_min_cents: Option<i64>,
    price_max_cents: Option<i64>,
}

/// Current prices of several products at once, so the shopping list can add up a total
/// without one request per item. Unknown ids are simply left out of the answer.
async fn product_prices(State(pool): State<SqlitePool>, Query(query): Query<PricesQuery>) -> ApiResult<Response> {
    let ids: Result<Vec<i64>, _> =
        query.ids.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::parse).collect();
    let Ok(ids) = ids else {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    };
    if ids.len() > MAX_PRICE_IDS {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    }
    if ids.is_empty() {
        return Ok(Json(Vec::<ProductPrice>::new()).into_response());
    }

    let mut qb = QueryBuilder::<Sqlite>::new(
        "SELECT p.id, p.price_cents, r.min_cents AS price_min_cents, r.max_cents AS price_max_cents \
         FROM products p LEFT JOIN price_ranges r ON r.product_id = p.id AND r.active = 1 \
         WHERE p.id IN (",
    );
    let mut sep = qb.separated(", ");
    for id in &ids {
        sep.push_bind(*id);
    }
    qb.push(")");
    let rows: Vec<ProductPrice> = qb.build_query_as().fetch_all(&pool).await?;
    Ok(Json(rows).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use serde_json::Value;
    use sqlx::sqlite::SqlitePoolOptions;
    use tower::ServiceExt;

    async fn get_json(app: &Router, uri: &str) -> (StatusCode, Value) {
        let res = app.clone().oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap()).await.unwrap();
        let status = res.status();
        let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    #[tokio::test]
    async fn prices_of_several_products_in_one_request() {
        let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        crate::db::init_schema(&pool).await.unwrap();
        for (id, cents) in [(1, Some(500)), (2, None), (3, None)] {
            sqlx::query(
                "INSERT INTO products (id, name, slug, permalink, price_cents, first_seen_at, last_seen_at) \
                 VALUES (?, 'p', 's', 'x', ?, 't', 't')",
            )
            .bind(id)
            .bind(cents)
            .execute(&pool)
            .await
            .unwrap();
        }
        sqlx::query("INSERT INTO price_ranges (product_id, min_cents, max_cents, created_at) VALUES (2, 2990, 3100, 't')")
            .execute(&pool)
            .await
            .unwrap();
        let app = router(pool);

        let (status, body) = get_json(&app, "/api/products/prices?ids=1,2,3,999").await;
        assert_eq!(status, StatusCode::OK);
        let rows = body.as_array().unwrap();
        assert_eq!(rows.len(), 3, "the unknown id 999 is left out");
        let row = |id: i64| rows.iter().find(|r| r["id"] == id).unwrap();
        assert_eq!(row(1)["price_cents"], 500);
        assert_eq!((row(2)["price_min_cents"].as_i64(), row(2)["price_max_cents"].as_i64()), (Some(2990), Some(3100)));
        assert!(row(3)["price_cents"].is_null() && row(3)["price_min_cents"].is_null());

        assert_eq!(get_json(&app, "/api/products/prices?ids=").await.1, serde_json::json!([]));
        assert_eq!(get_json(&app, "/api/products/prices?ids=1,abc").await.0, StatusCode::BAD_REQUEST);
        let many = (1..=MAX_PRICE_IDS as i64 + 1).map(|n| n.to_string()).collect::<Vec<_>>().join(",");
        assert_eq!(get_json(&app, &format!("/api/products/prices?ids={many}")).await.0, StatusCode::BAD_REQUEST);
    }
}
