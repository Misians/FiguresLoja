use std::str::FromStr;

use chrono::Utc;
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
};
use uuid::Uuid;

use crate::{auth::hash_password, config::AppConfig, error::AppError};

struct SeedProduct {
    slug: &'static str,
    name: &'static str,
    description: &'static str,
    category: &'static str,
    scale: &'static str,
    price_cents: i64,
    stock: i64,
    image_url: &'static str,
}

const SAMPLE_PRODUCTS: &[SeedProduct] = &[
    SeedProduct {
        slug: "ronin-cyberpunk-led",
        name: "Ronin Cyberpunk — Base com Iluminação Neon",
        description: "Impressão em resina cinza 8K, pintura metálica cromada e base temática urbana.",
        category: "Diorama Collector",
        scale: "Escala 1/6 • 28cm",
        price_cents: 34990,
        stock: 5,
        image_url: "https://images.unsplash.com/photo-1608889175123-8ee362201f81?auto=format&fit=crop&w=600&q=80",
    },
    SeedProduct {
        slug: "eva-01-awakening",
        name: "Unidade EVA-01 Awakening Edition",
        description: "Acabamento weathering realista e detalhes fluorescentes sob luz negra.",
        category: "Sci-Fi & Mecha",
        scale: "Escala 1/8 • 22cm",
        price_cents: 42000,
        stock: 3,
        image_url: "https://images.unsplash.com/photo-1618336753974-aae8e04506aa?auto=format&fit=crop&w=600&q=80",
    },
    SeedProduct {
        slug: "guardiao-astral-busto",
        name: "Guardião Astral — Busto Colecionável",
        description: "Técnica Non-Metallic Metal (NMM) pintada a pincel com base em madeira nobre.",
        category: "RPG & Dark Fantasy",
        scale: "Escala 1/10 • 18cm",
        price_cents: 23990,
        stock: 8,
        image_url: "https://images.unsplash.com/photo-1566576912321-d58ddd7a6088?auto=format&fit=crop&w=600&q=80",
    },
    SeedProduct {
        slug: "robo-social-articulado-lar",
        name: "Miniatura Robô Social Articulado (Edição LAR)",
        description: "Peça comemorativa articulada com pintura automotiva perolizada.",
        category: "Mascotes & Chibi",
        scale: "Custom • 15cm",
        price_cents: 15990,
        stock: 12,
        image_url: "https://images.unsplash.com/photo-1589254065878-42c9da997008?auto=format&fit=crop&w=600&q=80",
    },
];

/// Create a SQLite connection pool configured for WAL mode (or single-conn for `:memory:`).
pub async fn create_pool(database_url: &str) -> Result<SqlitePool, sqlx::Error> {
    let is_memory = database_url.contains(":memory:");
    let mut options = SqliteConnectOptions::from_str(database_url)?
        .create_if_missing(true)
        .foreign_keys(true);

    if !is_memory {
        options = options.journal_mode(SqliteJournalMode::Wal);
    }

    let max_conns = if is_memory { 1 } else { 5 };
    SqlitePoolOptions::new()
        .max_connections(max_conns)
        .connect_with(options)
        .await
}

/// Run embedded SQLx migrations against the SQLite pool.
pub async fn run_migrations(pool: &SqlitePool) -> Result<(), sqlx::migrate::MigrateError> {
    sqlx::migrate!("./migrations").run(pool).await
}

/// Seed the 4 sample artisanal figures if the products table is empty.
pub async fn seed_sample_products(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM products")
        .fetch_one(pool)
        .await?;

    if count > 0 {
        return Ok(());
    }

    let now = Utc::now().to_rfc3339();
    for item in SAMPLE_PRODUCTS {
        sqlx::query(
            "INSERT INTO products (id, slug, name, description, category, scale, price_cents, stock, image_url, active, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(item.slug)
        .bind(item.name)
        .bind(item.description)
        .bind(item.category)
        .bind(item.scale)
        .bind(item.price_cents)
        .bind(item.stock)
        .bind(item.image_url)
        .bind(&now)
        .bind(&now)
        .execute(pool)
        .await?;
    }

    Ok(())
}

/// Seed an admin user when both SEED_ADMIN_EMAIL and SEED_ADMIN_PASSWORD are configured.
pub async fn seed_admin_if_configured(
    pool: &SqlitePool,
    config: &AppConfig,
) -> Result<(), AppError> {
    let (Some(email), Some(password)) = (&config.seed_admin_email, &config.seed_admin_password)
    else {
        return Ok(());
    };

    let password_hash = hash_password(password)?;
    let now = Utc::now().to_rfc3339();

    sqlx::query(
        "INSERT OR IGNORE INTO users (id, name, email, password_hash, role, created_at, updated_at)
         VALUES (?, ?, ?, ?, 'admin', ?, ?)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind("Admin FiguresLoja")
    .bind(email.trim().to_lowercase())
    .bind(password_hash)
    .bind(&now)
    .bind(&now)
    .execute(pool)
    .await?;

    Ok(())
}
