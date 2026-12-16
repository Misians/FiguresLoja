use axum::{
    Json,
    extract::{Path, State},
};
use chrono::Utc;
use sqlx::SqlitePool;

use crate::{
    auth::AuthUser,
    error::AppError,
    models::{AddCartItemRequest, CartItemResponse, CartResponse, UpdateCartItemRequest},
    routes::AppState,
};

pub async fn get_cart(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<CartResponse>, AppError> {
    let cart = load_cart(&state.pool, &auth.id).await?;
    Ok(Json(cart))
}

pub async fn add_item(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<AddCartItemRequest>,
) -> Result<Json<CartResponse>, AppError> {
    if req.quantity < 1 {
        return Err(AppError::BadRequest(
            "Quantity must be at least 1.".to_string(),
        ));
    }

    let product: Option<(String, i64)> =
        sqlx::query_as("SELECT name, stock FROM products WHERE id = ? AND active = 1")
            .bind(&req.product_id)
            .fetch_optional(&state.pool)
            .await?;

    let (product_name, stock) =
        product.ok_or_else(|| AppError::NotFound("Product not found.".to_string()))?;

    let existing_qty: i64 =
        sqlx::query_scalar("SELECT quantity FROM cart_items WHERE user_id = ? AND product_id = ?")
            .bind(&auth.id)
            .bind(&req.product_id)
            .fetch_optional(&state.pool)
            .await?
            .unwrap_or(0);

    let new_qty = existing_qty
        .checked_add(req.quantity)
        .ok_or_else(|| AppError::BadRequest("Requested quantity is too large.".to_string()))?;

    if new_qty > stock {
        return Err(AppError::BadRequest(format!(
            "Insufficient stock for '{product_name}': available {stock}, requested {new_qty}."
        )));
    }

    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO cart_items (user_id, product_id, quantity, added_at)
         VALUES (?, ?, ?, ?)
         ON CONFLICT(user_id, product_id) DO UPDATE SET quantity = quantity + excluded.quantity",
    )
    .bind(&auth.id)
    .bind(&req.product_id)
    .bind(req.quantity)
    .bind(&now)
    .execute(&state.pool)
    .await?;

    let cart = load_cart(&state.pool, &auth.id).await?;
    Ok(Json(cart))
}

pub async fn update_item(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(product_id): Path<String>,
    Json(req): Json<UpdateCartItemRequest>,
) -> Result<Json<CartResponse>, AppError> {
    if req.quantity < 0 {
        return Err(AppError::BadRequest(
            "Quantity cannot be negative.".to_string(),
        ));
    }

    if req.quantity == 0 {
        sqlx::query("DELETE FROM cart_items WHERE user_id = ? AND product_id = ?")
            .bind(&auth.id)
            .bind(&product_id)
            .execute(&state.pool)
            .await?;

        let cart = load_cart(&state.pool, &auth.id).await?;
        return Ok(Json(cart));
    }

    let product: Option<(String, i64)> =
        sqlx::query_as("SELECT name, stock FROM products WHERE id = ? AND active = 1")
            .bind(&product_id)
            .fetch_optional(&state.pool)
            .await?;

    let (product_name, stock) =
        product.ok_or_else(|| AppError::NotFound("Product not found.".to_string()))?;

    if req.quantity > stock {
        return Err(AppError::BadRequest(format!(
            "Insufficient stock for '{product_name}': available {stock}, requested {}.",
            req.quantity
        )));
    }

    let res =
        sqlx::query("UPDATE cart_items SET quantity = ? WHERE user_id = ? AND product_id = ?")
            .bind(req.quantity)
            .bind(&auth.id)
            .bind(&product_id)
            .execute(&state.pool)
            .await?;

    if res.rows_affected() == 0 {
        return Err(AppError::NotFound("Cart item not found.".to_string()));
    }

    let cart = load_cart(&state.pool, &auth.id).await?;
    Ok(Json(cart))
}

pub async fn remove_item(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(product_id): Path<String>,
) -> Result<Json<CartResponse>, AppError> {
    sqlx::query("DELETE FROM cart_items WHERE user_id = ? AND product_id = ?")
        .bind(&auth.id)
        .bind(&product_id)
        .execute(&state.pool)
        .await?;

    let cart = load_cart(&state.pool, &auth.id).await?;
    Ok(Json(cart))
}

pub async fn clear_cart(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<CartResponse>, AppError> {
    sqlx::query("DELETE FROM cart_items WHERE user_id = ?")
        .bind(&auth.id)
        .execute(&state.pool)
        .await?;

    let cart = load_cart(&state.pool, &auth.id).await?;
    Ok(Json(cart))
}

pub async fn load_cart(pool: &SqlitePool, user_id: &str) -> Result<CartResponse, AppError> {
    let items: Vec<CartItemResponse> = sqlx::query_as(
        "SELECT
            p.id AS product_id,
            p.slug,
            p.name,
            p.category,
            p.scale,
            p.image_url,
            p.price_cents AS unit_price_cents,
            ci.quantity,
            p.stock,
            (p.price_cents * ci.quantity) AS line_total_cents
         FROM cart_items ci
         INNER JOIN products p ON p.id = ci.product_id
         WHERE ci.user_id = ? AND p.active = 1
         ORDER BY ci.added_at ASC",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;

    let item_count = items.iter().map(|i| i.quantity).sum();
    let subtotal_cents = items.iter().map(|i| i.line_total_cents).sum();

    Ok(CartResponse {
        items,
        item_count,
        subtotal_cents,
    })
}
