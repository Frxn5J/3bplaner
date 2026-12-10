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
    created_at  TEXT NOT NULL,
    -- Hashes of where it came from, so a device can be blocked (see blocked_devices).
    fp_hash     TEXT,
    ip_hash     TEXT,
    -- Same name and ingredients: the same recipe, however many times it is sent.
    content_hash TEXT,
    -- How it is made. Optional free text, several lines.
    steps       TEXT,
    -- Hidden from everyone once enough different people reported it, until someone reviews it.
    hidden      INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_community_created ON community_recipes(created_at DESC, id DESC);

-- Los irrepetibles: one-off offers from the store that are not in the catalog, posted by people.
CREATE TABLE IF NOT EXISTS irrepetibles (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    description TEXT NOT NULL,
    -- The price as it was posted. It is what is shown while no range has formed.
    price_cents INTEGER NOT NULL,
    photo       BLOB NOT NULL,
    -- The same picture cannot be posted twice.
    photo_hash  TEXT NOT NULL,
    owner_hash  TEXT NOT NULL,
    fp_hash     TEXT NOT NULL,
    ip_hash     TEXT NOT NULL,
    hidden      INTEGER NOT NULL DEFAULT 0,
    created_at  TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_irrepetibles_visible ON irrepetibles(hidden, created_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_irrepetibles_photo ON irrepetibles(photo_hash);
CREATE INDEX IF NOT EXISTS idx_irrepetibles_owner ON irrepetibles(owner_hash, created_at);

-- Prices for an offer, one row per device. The poster's own price is the first one (is_original = 1);
-- Saying I saw it too adds the same price or another one. range_id stays NULL until the price is part of a range.
CREATE TABLE IF NOT EXISTS irrepetible_prices (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    item_id       INTEGER NOT NULL,
    reporter_hash TEXT NOT NULL,
    ip_hash       TEXT NOT NULL,
    fp_hash       TEXT NOT NULL,
    cents         INTEGER NOT NULL,
    is_original   INTEGER NOT NULL DEFAULT 0,
    range_id      INTEGER,
    created_at    TEXT NOT NULL,
    UNIQUE (item_id, reporter_hash)
);
CREATE INDEX IF NOT EXISTS idx_irrepetible_prices_pending ON irrepetible_prices(item_id, range_id);

CREATE TABLE IF NOT EXISTS irrepetible_ranges (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    item_id    INTEGER NOT NULL,
    min_cents  INTEGER NOT NULL,
    max_cents  INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    active     INTEGER NOT NULL DEFAULT 1
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_one_active_irrepetible_range ON irrepetible_ranges(item_id) WHERE active = 1;

CREATE TABLE IF NOT EXISTS irrepetible_reports (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    item_id       INTEGER NOT NULL,
    reporter_hash TEXT NOT NULL,
    ip_hash       TEXT NOT NULL,
    fp_hash       TEXT NOT NULL,
    reason        TEXT NOT NULL,
    created_at    TEXT NOT NULL,
    UNIQUE (item_id, reporter_hash)
);

-- One row per device and recipe: a second like from the same device changes nothing.
CREATE TABLE IF NOT EXISTS recipe_likes (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    recipe_id  INTEGER NOT NULL,
    liker_hash TEXT NOT NULL,
    created_at TEXT NOT NULL,
    UNIQUE (recipe_id, liker_hash)
);

-- One row per device and recipe: opening it again does not add a view.
CREATE TABLE IF NOT EXISTS recipe_views (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    recipe_id   INTEGER NOT NULL,
    viewer_hash TEXT NOT NULL,
    created_at  TEXT NOT NULL,
    UNIQUE (recipe_id, viewer_hash)
);

-- One row per device and recipe. ip_hash and fp_hash decide how many different people reported.
CREATE TABLE IF NOT EXISTS recipe_reports (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    recipe_id     INTEGER NOT NULL,
    reporter_hash TEXT NOT NULL,
    ip_hash       TEXT NOT NULL,
    fp_hash       TEXT NOT NULL,
    reason        TEXT NOT NULL,
    created_at    TEXT NOT NULL,
    UNIQUE (recipe_id, reporter_hash)
);

-- kind 'owner': a = the device token's hash. kind 'browser': a = fingerprint, b = address, so
-- one browser on one connection (phones of the same model are not all blocked together).
CREATE TABLE IF NOT EXISTS blocked_devices (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    kind       TEXT NOT NULL,
    a          TEXT NOT NULL,
    b          TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    UNIQUE (kind, a, b)
);

-- One row per device and product: reporting again replaces that device's own price.
-- range_id stays NULL until the price is part of a published range.
CREATE TABLE IF NOT EXISTS price_reports (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    product_id    INTEGER NOT NULL,
    cents         INTEGER NOT NULL,
    reporter_hash TEXT NOT NULL,
    -- Hash of the sender's network address. Prices only agree when they come from different
    -- addresses, because a device token is free to make up.
    ip_hash       TEXT,
    -- Hash of the browser's fingerprint (screen, graphics, language...). Two phones of the same
    -- model can share it, so it only ever merges voters; it never tells people apart on its own.
    fp_hash       TEXT,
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

    // Databases created before these columns existed. Old rows count as one address and one
    // fingerprint per device.
    for (table, column, add, fill) in [
        (
            "price_reports",
            "ip_hash",
            "ALTER TABLE price_reports ADD COLUMN ip_hash TEXT",
            "UPDATE price_reports SET ip_hash = reporter_hash WHERE ip_hash IS NULL",
        ),
        (
            "price_reports",
            "fp_hash",
            "ALTER TABLE price_reports ADD COLUMN fp_hash TEXT",
            "UPDATE price_reports SET fp_hash = reporter_hash WHERE fp_hash IS NULL",
        ),
        (
            "community_recipes",
            "fp_hash",
            "ALTER TABLE community_recipes ADD COLUMN fp_hash TEXT",
            "UPDATE community_recipes SET fp_hash = owner_hash WHERE fp_hash IS NULL",
        ),
        (
            "community_recipes",
            "ip_hash",
            "ALTER TABLE community_recipes ADD COLUMN ip_hash TEXT",
            "UPDATE community_recipes SET ip_hash = owner_hash WHERE ip_hash IS NULL",
        ),
        (
            "community_recipes",
            "content_hash",
            "ALTER TABLE community_recipes ADD COLUMN content_hash TEXT",
            "SELECT 1",
        ),
        (
            "community_recipes",
            "steps",
            "ALTER TABLE community_recipes ADD COLUMN steps TEXT",
            "SELECT 1",
        ),
        (
            "community_recipes",
            "hidden",
            "ALTER TABLE community_recipes ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0",
            "SELECT 1",
        ),
    ] {
        let has: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM pragma_table_info(?) WHERE name = ?")
            .bind(table)
            .bind(column)
            .fetch_one(pool)
            .await?;
        if has == 0 {
            sqlx::query(add).execute(pool).await?;
        }
        sqlx::query(fill).execute(pool).await?;
    }

    // After the migration: they need the new columns.
    sqlx::raw_sql(
        "CREATE INDEX IF NOT EXISTS idx_community_visible ON community_recipes(hidden, created_at DESC, id DESC);
         CREATE INDEX IF NOT EXISTS idx_community_owner ON community_recipes(owner_hash, created_at);
         CREATE INDEX IF NOT EXISTS idx_community_content ON community_recipes(content_hash);
         CREATE INDEX IF NOT EXISTS idx_reports_recipe ON recipe_reports(recipe_id);",
    )
    .execute(pool)
    .await?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn adds_the_new_columns_to_existing_community_recipes() {
        let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        // The table as the first version created it, with a recipe already in it.
        sqlx::query(
            "CREATE TABLE community_recipes (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, author TEXT, \
             ingredients TEXT NOT NULL, photo BLOB, owner_hash TEXT NOT NULL, created_at TEXT NOT NULL)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO community_recipes (name, ingredients, owner_hash, created_at) VALUES ('Vieja', '[]', 'dev', 't')")
            .execute(&pool)
            .await
            .unwrap();

        init_schema(&pool).await.unwrap();
        init_schema(&pool).await.unwrap(); // running it again changes nothing

        let (hidden, fp, ip, content, steps): (bool, String, String, Option<String>, Option<String>) =
            sqlx::query_as("SELECT hidden, fp_hash, ip_hash, content_hash, steps FROM community_recipes")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert!(!hidden, "an old recipe stays visible");
        assert_eq!((fp.as_str(), ip.as_str()), ("dev", "dev"));
        assert_eq!(content, None);
        assert_eq!(steps, None, "an old recipe has no steps");
        // And the new tables are there.
        sqlx::query("SELECT COUNT(*) FROM recipe_reports").fetch_one(&pool).await.unwrap();
        sqlx::query("SELECT COUNT(*) FROM blocked_devices").fetch_one(&pool).await.unwrap();
    }

    #[tokio::test]
    async fn adds_ip_and_fingerprint_to_an_existing_price_reports_table() {
        let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::query(
            "CREATE TABLE price_reports (id INTEGER PRIMARY KEY AUTOINCREMENT, product_id INTEGER NOT NULL, \
             cents INTEGER NOT NULL, reporter_hash TEXT NOT NULL, created_at TEXT NOT NULL, range_id INTEGER, \
             UNIQUE (product_id, reporter_hash))",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO price_reports (product_id, cents, reporter_hash, created_at) VALUES (1, 100, 'dev', 't')")
            .execute(&pool)
            .await
            .unwrap();

        init_schema(&pool).await.unwrap();
        init_schema(&pool).await.unwrap(); // running it again changes nothing

        let (ip, fp): (String, String) =
            sqlx::query_as("SELECT ip_hash, fp_hash FROM price_reports").fetch_one(&pool).await.unwrap();
        assert_eq!((ip.as_str(), fp.as_str()), ("dev", "dev"), "an old report counts as its own address and fingerprint");
    }
}
