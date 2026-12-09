use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use std::path::Path;
use std::str::FromStr;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS categories (
    id        INTEGER PRIMARY KEY,
    name      TEXT NOT NULL,
    slug      TEXT NOT NULL,
    parent_id INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS products (
    id                INTEGER PRIMARY KEY,
    name              TEXT NOT NULL,
    slug              TEXT NOT NULL,
    sku               TEXT,
    brand             TEXT,
    short_description TEXT NOT NULL DEFAULT '',
    description       TEXT NOT NULL DEFAULT '',
    price_cents       INTEGER,
    image_url         TEXT,
    thumbnail_url     TEXT,
    permalink         TEXT NOT NULL,
    in_stock          INTEGER NOT NULL DEFAULT 1,
    active            INTEGER NOT NULL DEFAULT 1,
    first_seen_at     TEXT NOT NULL,
    last_seen_at      TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_products_active_name ON products(active, name);

CREATE TABLE IF NOT EXISTS product_categories (
    product_id  INTEGER NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    category_id INTEGER NOT NULL,
    PRIMARY KEY (product_id, category_id)
);
CREATE INDEX IF NOT EXISTS idx_pc_category ON product_categories(category_id);

CREATE TABLE IF NOT EXISTS community_recipes (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    name        TEXT NOT NULL,
    author      TEXT,
    ingredients TEXT NOT NULL,
    photo       BLOB,
    owner_hash  TEXT NOT NULL,
    created_at  TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_community_created ON community_recipes(created_at DESC, id DESC);

-- One row per device and product: reporting again replaces that device's own price.
-- range_id stays NULL until the price is part of a published range.
CREATE TABLE IF NOT EXISTS price_reports (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    product_id    INTEGER NOT NULL,
    cents         INTEGER NOT NULL,
    reporter_hash TEXT NOT NULL,
    created_at    TEXT NOT NULL,
    range_id      INTEGER,
    UNIQUE (product_id, reporter_hash)
);
CREATE INDEX IF NOT EXISTS idx_price_reports_pending ON price_reports(product_id, range_id);

-- Old ranges are kept (active = 0) as history of how the price moved.
CREATE TABLE IF NOT EXISTS price_ranges (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    product_id INTEGER NOT NULL,
    min_cents  INTEGER NOT NULL,
    max_cents  INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    active     INTEGER NOT NULL DEFAULT 1
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_one_active_range ON price_ranges(product_id) WHERE active = 1;

CREATE TABLE IF NOT EXISTS scrape_runs (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    started_at     TEXT NOT NULL,
    finished_at    TEXT,
    status         TEXT NOT NULL,
    products_total INTEGER,
    products_new   INTEGER,
    error          TEXT
);
";

pub async fn init_schema(pool: &SqlitePool) -> anyhow::Result<()> {
    sqlx::raw_sql(SCHEMA).execute(pool).await?;
    Ok(())
}

pub async fn connect() -> anyhow::Result<SqlitePool> {
    let path = std::env::var("DATABASE_PATH").unwrap_or_else(|_| "data/3bplaner.db".into());
    if let Some(dir) = Path::new(&path).parent() {
        std::fs::create_dir_all(dir)?;
    }

    let options = SqliteConnectOptions::from_str(&format!("sqlite://{path}"))?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(options)
        .await?;

    init_schema(&pool).await?;
    // A previous process may have died mid-scrape.
    sqlx::query(
        "UPDATE scrape_runs SET status = 'failed', error = 'interrupted', \
         finished_at = strftime('%Y-%m-%dT%H:%M:%SZ','now') WHERE status = 'running'",
    )
    .execute(&pool)
    .await?;
    Ok(pool)
}
