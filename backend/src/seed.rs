//! Sample recipes for the community, so the screens can be seen with content in them.
//!
//! * `SEED_DEMO=1`: adds the samples, only if the community has no recipes yet.
//! * `SEED_DEMO=clear`: removes the samples (and only them).
//! * Anything else, or nothing: does nothing. It never runs by itself.
//!
//! The samples have no photos (the app shows its placeholder). They all belong to one made-up
//! device, so they can be told apart from real recipes and removed.

use crate::common::sha256_hex;
use crate::community::content_hash;
use sqlx::SqlitePool;

struct Sample {
    name: &'static str,
    author: Option<&'static str>,
    /// (emoji, name, quantity, unit)
    ingredients: &'static [(&'static str, &'static str, f64, &'static str)],
    steps: &'static str,
    likes: u32,
    views: u32,
    hours_ago: u32,
}

const SAMPLES: &[Sample] = &[
    Sample {
        name: "Sopa de verduras (ejemplo)",
        author: Some("Autor de ejemplo"),
        ingredients: &[
            ("🥕", "Zanahoria", 3.0, "pza"),
            ("🥔", "Papa", 2.0, "pza"),
            ("🧅", "Cebolla", 1.0, "pza"),
            ("🥬", "Espinaca", 1.0, "manojo"),
            ("🧂", "Sal", 1.0, "cdta"),
        ],
        steps: "Pica todas las verduras en cubos.\nSofríe la cebolla con un poco de aceite.\nAgrega la zanahoria y la papa, cubre con agua y cocina 25 minutos.\nAl final agrega la espinaca y la sal.",
        likes: 14,
        views: 63,
        hours_ago: 2,
    },
    Sample {
        name: "Tacos de pollo (ejemplo)",
        author: Some("Autor de ejemplo"),
        ingredients: &[
            ("🍗", "Pollo", 500.0, "g"),
            ("🫓", "Tortillas", 12.0, "pza"),
            ("🧅", "Cebolla", 1.0, "pza"),
            ("🌿", "Cilantro", 1.0, "manojo"),
            ("🍋", "Limón", 3.0, "pza"),
            ("🥑", "Aguacate", 2.0, "pza"),
        ],
        steps: "Cuece el pollo con sal y deshébralo.\nCalienta las tortillas en un comal.\nSirve el pollo con cebolla y cilantro picados.\nAcompaña con aguacate y limón al gusto.",
        likes: 31,
        views: 120,
        hours_ago: 5,
    },
    Sample {
        name: "Guacamole (ejemplo)",
        author: Some("Autor de ejemplo"),
        ingredients: &[
            ("🥑", "Aguacate", 3.0, "pza"),
            ("🍅", "Jitomate", 1.0, "pza"),
            ("🧅", "Cebolla", 0.5, "pza"),
            ("🌿", "Cilantro", 1.0, "manojo"),
            ("🍋", "Limón", 2.0, "pza"),
            ("🌶️", "Chile", 1.0, "pza"),
        ],
        steps: "Machaca los aguacates con un tenedor.\nPica el jitomate, la cebolla, el cilantro y el chile muy finos.\nMezcla todo con el jugo de limón y sal.",
        likes: 22,
        views: 98,
        hours_ago: 26,
    },
    Sample {
        name: "Hot cakes (ejemplo)",
        author: Some("Autor de ejemplo"),
        ingredients: &[
            ("🥚", "Huevo", 2.0, "pza"),
            ("🥛", "Leche", 1.0, "taza"),
            ("🧈", "Mantequilla", 2.0, "cda"),
            ("🍌", "Plátano", 2.0, "pza"),
        ],
        steps: "Mezcla los huevos, la leche y la mantequilla derretida.\nAgrega harina hasta tener una masa suave.\nCuece cada hot cake en un sartén caliente, 2 minutos por lado.\nSirve con plátano en rebanadas.",
        likes: 9,
        views: 40,
        hours_ago: 50,
    },
    Sample {
        name: "Arroz con huevo (ejemplo)",
        author: Some("Autor de ejemplo"),
        ingredients: &[
            ("🍚", "Arroz", 2.0, "taza"),
            ("🥚", "Huevo", 3.0, "pza"),
            ("🧄", "Ajo", 2.0, "pza"),
            ("🧅", "Cebolla", 1.0, "pza"),
        ],
        steps: "Fríe el ajo y la cebolla, agrega el arroz y dóralo.\nAñade agua y cocina tapado hasta que se seque.\nFríe los huevos y sírvelos encima.",
        likes: 4,
        views: 25,
        hours_ago: 74,
    },
    Sample {
        name: "Ensalada fresca (ejemplo)",
        author: Some("Autor de ejemplo"),
        ingredients: &[
            ("🥬", "Lechuga", 1.0, "pza"),
            ("🥒", "Pepino", 1.0, "pza"),
            ("🍅", "Jitomate", 2.0, "pza"),
            ("🥕", "Zanahoria", 1.0, "pza"),
            ("🍋", "Limón", 1.0, "pza"),
        ],
        steps: "Lava y corta todas las verduras.\nMezcla en un tazón y aliña con limón y sal.",
        likes: 6,
        views: 33,
        hours_ago: 98,
    },
    Sample {
        name: "Pasta con champiñones (ejemplo)",
        author: Some("Autor de ejemplo"),
        ingredients: &[
            ("🍝", "Pasta", 250.0, "g"),
            ("🍄", "Champiñones", 200.0, "g"),
            ("🧄", "Ajo", 2.0, "pza"),
            ("🧈", "Mantequilla", 1.0, "cda"),
            ("🧀", "Queso", 100.0, "g"),
        ],
        steps: "Cuece la pasta en agua con sal.\nSofríe el ajo y los champiñones en mantequilla.\nMezcla con la pasta y cubre con queso rallado.",
        likes: 17,
        views: 71,
        hours_ago: 146,
    },
    Sample {
        name: "Pescado al limón (ejemplo)",
        author: Some("Autor de ejemplo"),
        ingredients: &[
            ("🐟", "Pescado", 2.0, "pza"),
            ("🍋", "Limón", 2.0, "pza"),
            ("🧄", "Ajo", 1.0, "pza"),
            ("🧂", "Sal", 1.0, "cdta"),
            ("🌿", "Cilantro", 1.0, "manojo"),
        ],
        steps: "Marina el pescado con limón, ajo picado y sal durante 15 minutos.\nCocínalo a la plancha 4 minutos por lado.\nSirve con cilantro picado.",
        likes: 2,
        views: 12,
        hours_ago: 200,
    },
];

/// The made-up device that owns every sample.
fn owner() -> String {
    sha256_hex("demo-seed")
}

/// Reads `SEED_DEMO` and does what it says.
pub async fn from_env(pool: &SqlitePool) -> anyhow::Result<()> {
    match std::env::var("SEED_DEMO").ok().as_deref().map(str::trim) {
        Some("1") => {
            let added = seed(pool).await?;
            if added > 0 {
                tracing::info!("SEED_DEMO: added {added} sample recipes to the community");
            } else {
                tracing::info!("SEED_DEMO: the community already has recipes, nothing was added");
            }
        }
        Some("clear") => {
            let removed = clear(pool).await?;
            tracing::info!("SEED_DEMO=clear: removed {removed} sample recipes");
        }
        _ => {}
    }
    Ok(())
}

/// Adds the samples if the community is empty. Returns how many were added.
pub async fn seed(pool: &SqlitePool) -> anyhow::Result<usize> {
    let existing: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM community_recipes").fetch_one(pool).await?;
    if existing > 0 {
        return Ok(0);
    }

    // A few real products from the catalog, if it is loaded, so the samples also show those.
    let products: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM products WHERE active = 1 ORDER BY id LIMIT 8").fetch_all(pool).await?;

    let mut tx = pool.begin().await?;
    for (n, sample) in SAMPLES.iter().enumerate() {
        let mut ingredients: Vec<serde_json::Value> = sample
            .ingredients
            .iter()
            .map(|(emoji, name, qty, unit)| {
                serde_json::json!({ "kind": "generic", "name": name, "emoji": emoji, "qty": qty, "unit": unit })
            })
            .collect();
        if let Some(id) = products.get(n) {
            ingredients.push(serde_json::json!({ "kind": "product", "productId": id, "qty": 1 }));
        }
        let ingredients = serde_json::to_string(&ingredients)?;

        let id = sqlx::query(
            "INSERT INTO community_recipes \
             (name, author, ingredients, steps, owner_hash, fp_hash, ip_hash, content_hash, created_at) \
             VALUES (?, ?, ?, ?, ?, 'demo', 'demo', ?, strftime('%Y-%m-%dT%H:%M:%SZ','now', ?))",
        )
        .bind(sample.name)
        .bind(sample.author)
        .bind(&ingredients)
        .bind(sample.steps)
        .bind(owner())
        .bind(content_hash(sample.name, &ingredients))
        .bind(format!("-{} hours", sample.hours_ago))
        .execute(&mut *tx)
        .await?
        .last_insert_rowid();

        for who in 0..sample.likes {
            sqlx::query(
                "INSERT INTO recipe_likes (recipe_id, liker_hash, created_at) VALUES (?, ?, strftime('%Y-%m-%dT%H:%M:%SZ','now'))",
            )
            .bind(id)
            .bind(format!("demo-person-{who}"))
            .execute(&mut *tx)
            .await?;
        }
        for who in 0..sample.views {
            sqlx::query(
                "INSERT INTO recipe_views (recipe_id, viewer_hash, created_at) VALUES (?, ?, strftime('%Y-%m-%dT%H:%M:%SZ','now'))",
            )
            .bind(id)
            .bind(format!("demo-person-{who}"))
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await?;
    Ok(SAMPLES.len())
}

/// Removes the samples, with their likes and views, and nothing else.
pub async fn clear(pool: &SqlitePool) -> anyhow::Result<u64> {
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM recipe_likes WHERE recipe_id IN (SELECT id FROM community_recipes WHERE owner_hash = ?)")
        .bind(owner())
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM recipe_views WHERE recipe_id IN (SELECT id FROM community_recipes WHERE owner_hash = ?)")
        .bind(owner())
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM recipe_reports WHERE recipe_id IN (SELECT id FROM community_recipes WHERE owner_hash = ?)")
        .bind(owner())
        .execute(&mut *tx)
        .await?;
    let removed = sqlx::query("DELETE FROM community_recipes WHERE owner_hash = ?")
        .bind(owner())
        .execute(&mut *tx)
        .await?
        .rows_affected();
    tx.commit().await?;
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::community::check_text;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn pool() -> SqlitePool {
        let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        crate::db::init_schema(&pool).await.unwrap();
        pool
    }

    async fn count(pool: &SqlitePool, table: &str) -> i64 {
        let sql: &'static str = match table {
            "community_recipes" => "SELECT COUNT(*) FROM community_recipes",
            "recipe_likes" => "SELECT COUNT(*) FROM recipe_likes",
            _ => "SELECT COUNT(*) FROM recipe_views",
        };
        sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
    }

    #[test]
    fn the_samples_follow_the_rules_real_recipes_must_follow() {
        for s in SAMPLES {
            check_text(s.name).unwrap_or_else(|_| panic!("{}", s.name));
            check_text(s.steps).unwrap_or_else(|_| panic!("{}: steps", s.name));
            if let Some(author) = s.author {
                assert!(check_text(author).is_ok(), "{author}");
            }
            assert!(s.steps.chars().count() <= 3000);
            assert!(s.name.chars().count() <= 80);
            for (emoji, name, qty, unit) in s.ingredients {
                assert!(!emoji.is_ascii() && !emoji.is_empty(), "{emoji}");
                assert!(check_text(name).is_ok(), "{name}");
                assert!(*qty > 0.0 && !unit.is_empty() && unit.chars().count() <= 12);
            }
        }
        for s in SAMPLES {
            // Fake people and numbers must never pass for real ones.
            assert!(s.name.ends_with(" (ejemplo)"), "{} is not marked as an example", s.name);
            assert_eq!(s.author, Some("Autor de ejemplo"), "{}", s.name);
        }
        let names: std::collections::HashSet<_> = SAMPLES.iter().map(|s| s.name).collect();
        assert_eq!(names.len(), SAMPLES.len(), "each sample has its own name");
    }

    #[tokio::test]
    async fn seeds_an_empty_community_once() {
        let pool = pool().await;
        assert_eq!(seed(&pool).await.unwrap(), SAMPLES.len());
        assert_eq!(count(&pool, "community_recipes").await, SAMPLES.len() as i64);
        let (likes, views): (u32, u32) = SAMPLES.iter().fold((0, 0), |(l, v), s| (l + s.likes, v + s.views));
        assert_eq!(count(&pool, "recipe_likes").await, likes as i64);
        assert_eq!(count(&pool, "recipe_views").await, views as i64);

        assert_eq!(seed(&pool).await.unwrap(), 0, "running it again adds nothing");
        assert_eq!(count(&pool, "community_recipes").await, SAMPLES.len() as i64);
    }

    #[tokio::test]
    async fn it_does_not_touch_a_community_that_already_has_recipes() {
        let pool = pool().await;
        sqlx::query("INSERT INTO community_recipes (name, ingredients, owner_hash, created_at) VALUES ('Real', '[]', 'someone', 't')")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(seed(&pool).await.unwrap(), 0);
        assert_eq!(count(&pool, "community_recipes").await, 1);
    }

    #[tokio::test]
    async fn uses_products_from_the_catalog_when_there_are_some() {
        let pool = pool().await;
        sqlx::query(
            "INSERT INTO products (id, name, slug, permalink, first_seen_at, last_seen_at) VALUES (7, 'Salsa verde', 's', 'x', 't', 't')",
        )
        .execute(&pool)
        .await
        .unwrap();
        seed(&pool).await.unwrap();
        let with_product: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM community_recipes WHERE ingredients LIKE '%\"productId\":7%'")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(with_product, 1, "the first sample got the only product there is");
    }

    #[tokio::test]
    async fn clearing_removes_the_samples_and_only_them() {
        let pool = pool().await;
        seed(&pool).await.unwrap();
        sqlx::query("INSERT INTO community_recipes (name, ingredients, owner_hash, created_at) VALUES ('Real', '[]', 'someone', 't')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO recipe_likes (recipe_id, liker_hash, created_at) SELECT id, 'x', 't' FROM community_recipes WHERE name = 'Real'")
            .execute(&pool)
            .await
            .unwrap();

        assert_eq!(clear(&pool).await.unwrap(), SAMPLES.len() as u64);
        assert_eq!(count(&pool, "community_recipes").await, 1, "the real recipe stays");
        assert_eq!(count(&pool, "recipe_likes").await, 1, "and its like");
        assert_eq!(count(&pool, "recipe_views").await, 0);
        assert_eq!(clear(&pool).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn the_samples_appear_in_the_community_in_the_orders_people_can_pick() {
        let pool = pool().await;
        seed(&pool).await.unwrap();
        let app = crate::community::router(pool, crate::altcha::Altcha::off(), crate::photo_check::PhotoCheck::Off);
        use axum::body::{Body, to_bytes};
        use axum::extract::ConnectInfo;
        use axum::http::Request;
        use tower::ServiceExt;
        let get = |sort: &'static str| {
            let app = app.clone();
            async move {
                let mut req = Request::builder().uri(format!("/api/community/recipes?sort={sort}")).body(Body::empty()).unwrap();
                req.extensions_mut().insert(ConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 1))));
                let res = app.oneshot(req).await.unwrap();
                let body: serde_json::Value = serde_json::from_slice(&to_bytes(res.into_body(), usize::MAX).await.unwrap()).unwrap();
                body["items"][0]["name"].as_str().unwrap().to_string()
            }
        };
        assert_eq!(get("new").await, "Sopa de verduras (ejemplo)", "the newest");
        assert_eq!(get("likes").await, "Tacos de pollo (ejemplo)", "the most liked");
        assert_eq!(get("views").await, "Tacos de pollo (ejemplo)", "the most viewed");
    }
}
