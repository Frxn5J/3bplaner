use anyhow::{Context, bail};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use sqlx::SqlitePool;
use std::collections::HashSet;
use std::time::Duration;

const BASE: &str = "https://tiendas3b.com";
const PAGE_SIZE: u32 = 100;
const PAGE_DELAY: Duration = Duration::from_secs(1);
pub const SCRAPE_INTERVAL: Duration = Duration::from_secs(3 * 60 * 60);

#[derive(Deserialize)]
struct WcCategory {
    id: i64,
    name: String,
    slug: String,
    parent: i64,
}

#[derive(Deserialize)]
struct WcPrices {
    price: String,
}

#[derive(Deserialize)]
struct WcImage {
    src: String,
    thumbnail: String,
}

#[derive(Deserialize)]
struct WcRef {
    id: i64,
}

#[derive(Deserialize)]
struct WcBrand {
    name: String,
}

#[derive(Deserialize)]
struct WcProduct {
    id: i64,
    name: String,
    slug: String,
    permalink: String,
    sku: String,
    short_description: String,
    description: String,
    prices: WcPrices,
    #[serde(default)]
    images: Vec<WcImage>,
    #[serde(default)]
    categories: Vec<WcRef>,
    #[serde(default)]
    brands: Vec<WcBrand>,
    #[serde(default = "yes")]
    is_in_stock: bool,
}

fn yes() -> bool {
    true
}

pub fn client() -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent("3bPlaner/0.1 (product catalog sync)")
        .timeout(Duration::from_secs(60))
        .build()?)
}

/// Runs forever: scrape now, then every 3 hours.
pub async fn run_forever(pool: SqlitePool) {
    let client = match client() {
        Ok(c) => c,
        Err(e) => {
            tracing::error!("cannot build http client: {e:#}");
            return;
        }
    };
    loop {
        match run_once(&pool, &client).await {
            Ok((total, new)) => tracing::info!("scrape ok: {total} products, {new} new"),
            Err(e) => tracing::error!("scrape failed: {e:#}"),
        }
        tokio::time::sleep(SCRAPE_INTERVAL).await;
    }
}

pub async fn run_once(pool: &SqlitePool, client: &reqwest::Client) -> anyhow::Result<(i64, i64)> {
    let started: String = sqlx::query_scalar("SELECT strftime('%Y-%m-%dT%H:%M:%SZ','now')")
        .fetch_one(pool)
        .await?;
    let run_id = sqlx::query("INSERT INTO scrape_runs (started_at, status) VALUES (?, 'running')")
        .bind(&started)
        .execute(pool)
        .await?
        .last_insert_rowid();

    let result = scrape(pool, client, &started).await;

    match &result {
        Ok((total, new)) => {
            sqlx::query(
                "UPDATE scrape_runs SET status = 'ok', products_total = ?, products_new = ?, \
                 finished_at = strftime('%Y-%m-%dT%H:%M:%SZ','now') WHERE id = ?",
            )
            .bind(total)
            .bind(new)
            .bind(run_id)
            .execute(pool)
            .await?;
        }
        Err(e) => {
            sqlx::query(
                "UPDATE scrape_runs SET status = 'failed', error = ?, \
                 finished_at = strftime('%Y-%m-%dT%H:%M:%SZ','now') WHERE id = ?",
            )
            .bind(format!("{e:#}"))
            .bind(run_id)
            .execute(pool)
            .await?;
        }
    }
    result
}

async fn scrape(
    pool: &SqlitePool,
    client: &reqwest::Client,
    started: &str,
) -> anyhow::Result<(i64, i64)> {
    let categories: Vec<WcCategory> = fetch_all(client, "products/categories").await?;
    let products: Vec<WcProduct> = fetch_all(client, "products").await?;

    // Never wipe the catalog because of a bad or partial response.
    let previous: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM products WHERE active = 1")
        .fetch_one(pool)
        .await?;
    if products.is_empty() || (previous > 0 && (products.len() as i64) < previous / 2) {
        bail!("suspicious response: {} products (had {previous})", products.len());
    }

    let known: HashSet<i64> = sqlx::query_scalar::<_, i64>("SELECT id FROM products")
        .fetch_all(pool)
        .await?
        .into_iter()
        .collect();
    let new = products.iter().filter(|p| !known.contains(&p.id)).count() as i64;

    let mut tx = pool.begin().await?;

    for c in &categories {
        sqlx::query(
            "INSERT INTO categories (id, name, slug, parent_id) VALUES (?, ?, ?, ?) \
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, slug = excluded.slug, \
             parent_id = excluded.parent_id",
        )
        .bind(c.id)
        .bind(clean_text(&c.name))
        .bind(&c.slug)
        .bind(c.parent)
        .execute(&mut *tx)
        .await?;
    }

    for p in &products {
        let image = p.images.first();
        // A price of 0 means "not shown on the site". Keep any price we already have.
        let price = parse_price(&p.prices);
        sqlx::query(
            "INSERT INTO products (id, name, slug, sku, brand, short_description, description, \
               price_cents, image_url, thumbnail_url, permalink, in_stock, active, \
               first_seen_at, last_seen_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?) \
             ON CONFLICT(id) DO UPDATE SET \
               name = excluded.name, slug = excluded.slug, sku = excluded.sku, \
               brand = excluded.brand, short_description = excluded.short_description, \
               description = excluded.description, \
               price_cents = COALESCE(excluded.price_cents, products.price_cents), \
               image_url = excluded.image_url, thumbnail_url = excluded.thumbnail_url, \
               permalink = excluded.permalink, in_stock = excluded.in_stock, \
               active = 1, last_seen_at = excluded.last_seen_at",
        )
        .bind(p.id)
        .bind(clean_text(&p.name))
        .bind(&p.slug)
        .bind(Some(p.sku.as_str()).filter(|s| !s.is_empty()))
        .bind(p.brands.first().map(|b| clean_text(&b.name)))
        .bind(clean_text(&p.short_description))
        .bind(clean_text(&p.description))
        .bind(price)
        .bind(image.map(|i| absolute(&i.src)))
        .bind(image.map(|i| absolute(&i.thumbnail)))
        .bind(&p.permalink)
        .bind(p.is_in_stock)
        .bind(started)
        .bind(started)
        .execute(&mut *tx)
        .await?;

        sqlx::query("DELETE FROM product_categories WHERE product_id = ?")
            .bind(p.id)
            .execute(&mut *tx)
            .await?;
        for c in &p.categories {
            sqlx::query(
                "INSERT OR IGNORE INTO product_categories (product_id, category_id) VALUES (?, ?)",
            )
            .bind(p.id)
            .bind(c.id)
            .execute(&mut *tx)
            .await?;
        }
    }

    // Anything not seen in this run is gone from the site.
    sqlx::query("UPDATE products SET active = 0 WHERE last_seen_at < ?")
        .bind(started)
        .execute(&mut *tx)
        .await?;

    tx.commit().await?;
    Ok((products.len() as i64, new))
}

async fn fetch_all<T: DeserializeOwned>(
    client: &reqwest::Client,
    path: &str,
) -> anyhow::Result<Vec<T>> {
    let mut out = Vec::new();
    let mut page = 1u32;
    loop {
        let url = format!("{BASE}/wp-json/wc/store/v1/{path}?per_page={PAGE_SIZE}&page={page}");
        let resp = client
            .get(&url)
            .send()
            .await
            .with_context(|| format!("GET {url}"))?
            .error_for_status()?;
        let total_pages: u32 = resp
            .headers()
            .get("x-wp-totalpages")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse().ok())
            .unwrap_or(1);
        let items: Vec<T> = resp.json().await.with_context(|| format!("parse {url}"))?;
        out.extend(items);
        if page >= total_pages {
            return Ok(out);
        }
        page += 1;
        tokio::time::sleep(PAGE_DELAY).await;
    }
}

fn absolute(url: &str) -> String {
    if url.starts_with('/') {
        format!("{BASE}{url}")
    } else {
        url.to_string()
    }
}

/// Price in cents (the Store API already returns minor units), or None when
/// the site shows no price.
fn parse_price(p: &WcPrices) -> Option<i64> {
    let raw: i64 = p.price.trim().parse().ok()?;
    (raw > 0).then_some(raw)
}

/// Strip HTML tags and decode the entities WordPress emits.
fn clean_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    let decoded = decode_entities(&out);
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.find(';').filter(|&end| end <= 10);
        let decoded = end.and_then(|end| {
            let entity = &rest[1..end];
            match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                _ => entity
                    .strip_prefix('#')
                    .and_then(|n| match n.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok(),
                        None => n.parse().ok(),
                    })
                    .and_then(char::from_u32),
            }
        });
        match (decoded, end) {
            (Some(c), Some(end)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_html_and_entities() {
        assert_eq!(clean_text("<p>Leche &amp; crema&#8211;1L</p>"), "Leche & crema–1L");
        assert_eq!(clean_text("a &unknown; b & c"), "a &unknown; b & c");
    }

    #[test]
    fn zero_price_is_none() {
        let p = |s: &str| WcPrices { price: s.into() };
        assert_eq!(parse_price(&p("0")), None);
        assert_eq!(parse_price(&p("")), None);
        assert_eq!(parse_price(&p("1250")), Some(1250));
    }
}
