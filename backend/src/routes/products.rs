use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use chrono::Utc;
use sqlx::{QueryBuilder, Sqlite};
use uuid::Uuid;

use crate::{
    auth::AdminUser,
    error::AppError,
    models::{
        CategoryCount, CreateProductRequest, ProductListResponse, ProductQuery, ProductResponse,
        ProductRow, UpdateProductRequest,
    },
    routes::AppState,
};

pub async fn list_products(
    State(state): State<AppState>,
    Query(query): Query<ProductQuery>,
) -> Result<Json<ProductListResponse>, AppError> {
    let page = query.page.unwrap_or(1).max(1);
    let per_page = query.per_page.unwrap_or(20).clamp(1, 100);
    let offset = (page - 1) * per_page;

    let mut count_qb: QueryBuilder<'_, Sqlite> =
        QueryBuilder::new("SELECT COUNT(*) FROM products WHERE active = 1");
    apply_filters(&mut count_qb, &query);
    let total: i64 = count_qb.build_query_scalar().fetch_one(&state.pool).await?;

    let mut list_qb: QueryBuilder<'_, Sqlite> =
        QueryBuilder::new("SELECT * FROM products WHERE active = 1");
    apply_filters(&mut list_qb, &query);
    list_qb.push(" ORDER BY created_at DESC, name ASC LIMIT ");
    list_qb.push_bind(per_page);
    list_qb.push(" OFFSET ");
    list_qb.push_bind(offset);

    let rows: Vec<ProductRow> = list_qb.build_query_as().fetch_all(&state.pool).await?;
    let items = rows.into_iter().map(ProductResponse::from).collect();

    Ok(Json(ProductListResponse {
        items,
        total,
        page,
        per_page,
    }))
}

pub async fn get_product(
    State(state): State<AppState>,
    Path(id_or_slug): Path<String>,
) -> Result<Json<ProductResponse>, AppError> {
    let row: ProductRow =
        sqlx::query_as("SELECT * FROM products WHERE active = 1 AND (id = ? OR slug = ?)")
            .bind(&id_or_slug)
            .bind(&id_or_slug)
            .fetch_optional(&state.pool)
            .await?
            .ok_or_else(|| AppError::NotFound("Product not found.".to_string()))?;

    Ok(Json(row.into()))
}

pub async fn list_categories(
    State(state): State<AppState>,
) -> Result<Json<Vec<CategoryCount>>, AppError> {
    let categories: Vec<CategoryCount> = sqlx::query_as(
        "SELECT category, COUNT(*) AS count
         FROM products
         WHERE active = 1
         GROUP BY category
         ORDER BY category ASC",
    )
    .fetch_all(&state.pool)
    .await?;

    Ok(Json(categories))
}

pub async fn create_product(
    State(state): State<AppState>,
    _admin: AdminUser,
    Json(req): Json<CreateProductRequest>,
) -> Result<(StatusCode, Json<ProductResponse>), AppError> {
    let name = require_non_empty(&req.name, "name")?;
    let description = require_non_empty(&req.description, "description")?;
    let category = require_non_empty(&req.category, "category")?;
    let scale = require_non_empty(&req.scale, "scale")?;
    let image_url = require_non_empty(&req.image_url, "image_url")?;

    if req.price_cents < 0 {
        return Err(AppError::BadRequest(
            "price_cents cannot be negative.".to_string(),
        ));
    }
    if req.stock < 0 {
        return Err(AppError::BadRequest(
            "stock cannot be negative.".to_string(),
        ));
    }

    let slug_source = req
        .slug
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&name);
    let slug = slugify(slug_source);
    if slug.is_empty() {
        return Err(AppError::BadRequest(
            "Could not derive a valid product slug.".to_string(),
        ));
    }

    let id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();

    let insert_res = sqlx::query(
        "INSERT INTO products (id, slug, name, description, category, scale, price_cents, stock, image_url, active, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?)",
    )
    .bind(&id)
    .bind(&slug)
    .bind(&name)
    .bind(&description)
    .bind(&category)
    .bind(&scale)
    .bind(req.price_cents)
    .bind(req.stock)
    .bind(&image_url)
    .bind(&now)
    .bind(&now)
    .execute(&state.pool)
    .await;

    if let Err(err) = insert_res {
        if AppError::is_unique_violation(&err) {
            return Err(AppError::Conflict(format!(
                "A product with slug '{slug}' already exists."
            )));
        }
        return Err(err.into());
    }

    let row = ProductRow {
        id,
        slug,
        name,
        description,
        category,
        scale,
        price_cents: req.price_cents,
        stock: req.stock,
        image_url,
        active: 1,
        created_at: now.clone(),
        updated_at: now,
    };

    Ok((StatusCode::CREATED, Json(row.into())))
}

pub async fn update_product(
    State(state): State<AppState>,
    _admin: AdminUser,
    Path(id): Path<String>,
    Json(req): Json<UpdateProductRequest>,
) -> Result<Json<ProductResponse>, AppError> {
    let mut product: ProductRow = sqlx::query_as("SELECT * FROM products WHERE id = ?")
        .bind(&id)
        .fetch_optional(&state.pool)
        .await?
        .ok_or_else(|| AppError::NotFound("Product not found.".to_string()))?;

    if let Some(name) = req.name {
        product.name = require_non_empty(&name, "name")?;
    }
    if let Some(description) = req.description {
        product.description = require_non_empty(&description, "description")?;
    }
    if let Some(category) = req.category {
        product.category = require_non_empty(&category, "category")?;
    }
    if let Some(scale) = req.scale {
        product.scale = require_non_empty(&scale, "scale")?;
    }
    if let Some(image_url) = req.image_url {
        product.image_url = require_non_empty(&image_url, "image_url")?;
    }
    if let Some(price_cents) = req.price_cents {
        if price_cents < 0 {
            return Err(AppError::BadRequest(
                "price_cents cannot be negative.".to_string(),
            ));
        }
        product.price_cents = price_cents;
    }
    if let Some(stock) = req.stock {
        if stock < 0 {
            return Err(AppError::BadRequest(
                "stock cannot be negative.".to_string(),
            ));
        }
        product.stock = stock;
    }
    if let Some(active) = req.active {
        product.active = i64::from(active);
    }

    product.updated_at = Utc::now().to_rfc3339();

    sqlx::query(
        "UPDATE products
         SET name = ?, description = ?, category = ?, scale = ?, price_cents = ?, stock = ?, image_url = ?, active = ?, updated_at = ?
         WHERE id = ?",
    )
    .bind(&product.name)
    .bind(&product.description)
    .bind(&product.category)
    .bind(&product.scale)
    .bind(product.price_cents)
    .bind(product.stock)
    .bind(&product.image_url)
    .bind(product.active)
    .bind(&product.updated_at)
    .bind(&product.id)
    .execute(&state.pool)
    .await?;

    Ok(Json(product.into()))
}

pub async fn delete_product(
    State(state): State<AppState>,
    _admin: AdminUser,
    Path(id): Path<String>,
) -> Result<StatusCode, AppError> {
    let now = Utc::now().to_rfc3339();
    let mut tx = state.pool.begin().await?;

    let res =
        sqlx::query("UPDATE products SET active = 0, updated_at = ? WHERE id = ? AND active = 1")
            .bind(&now)
            .bind(&id)
            .execute(&mut *tx)
            .await?;

    if res.rows_affected() == 0 {
        return Err(AppError::NotFound("Product not found.".to_string()));
    }

    sqlx::query("DELETE FROM cart_items WHERE product_id = ?")
        .bind(&id)
        .execute(&mut *tx)
        .await?;

    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

fn apply_filters(qb: &mut QueryBuilder<'_, Sqlite>, query: &ProductQuery) {
    if let Some(category) = query
        .category
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        qb.push(" AND LOWER(category) = LOWER(");
        qb.push_bind(category.to_string());
        qb.push(")");
    }

    if let Some(in_stock) = query.in_stock {
        if in_stock {
            qb.push(" AND stock > 0");
        } else {
            qb.push(" AND stock = 0");
        }
    }

    if let Some(search) = query
        .search
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let pattern = format!("%{}%", search.to_lowercase());
        qb.push(" AND (LOWER(name) LIKE ");
        qb.push_bind(pattern.clone());
        qb.push(" OR LOWER(description) LIKE ");
        qb.push_bind(pattern);
        qb.push(")");
    }
}

fn require_non_empty(value: &str, field: &str) -> Result<String, AppError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(AppError::BadRequest(format!("{field} cannot be empty.")));
    }
    Ok(trimmed.to_string())
}

fn slugify(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut last_dash = true;

    for ch in input.trim().to_lowercase().chars() {
        let mapped = match ch {
            'á' | 'à' | 'â' | 'ã' | 'ä' => Some('a'),
            'é' | 'è' | 'ê' | 'ë' => Some('e'),
            'í' | 'ì' | 'î' | 'ï' => Some('i'),
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => Some('o'),
            'ú' | 'ù' | 'û' | 'ü' => Some('u'),
            'ç' => Some('c'),
            c if c.is_ascii_alphanumeric() => Some(c),
            _ => None,
        };

        match mapped {
            Some(c) => {
                out.push(c);
                last_dash = false;
            }
            None if !last_dash => {
                out.push('-');
                last_dash = true;
            }
            None => {}
        }
    }

    out.trim_matches('-').to_string()
}
