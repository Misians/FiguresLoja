use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use chrono::Utc;
use sqlx::{FromRow, Sqlite, Transaction};
use uuid::Uuid;

use crate::{
    auth::{AdminUser, AuthUser},
    error::AppError,
    models::{
        ALLOWED_ORDER_STATUSES, CreateOrderRequest, OrderItemResponse, OrderListQuery,
        OrderResponse, OrderRow, UpdateOrderStatusRequest,
    },
    routes::AppState,
};

#[derive(Debug, FromRow)]
struct CheckoutCartRow {
    product_id: String,
    product_name: String,
    unit_price_cents: i64,
    quantity: i64,
    active: i64,
}

pub async fn create_order(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<CreateOrderRequest>,
) -> Result<(StatusCode, Json<OrderResponse>), AppError> {
    let shipping_address = req.shipping_address.trim().to_string();
    if shipping_address.is_empty() {
        return Err(AppError::BadRequest(
            "shipping_address cannot be empty.".to_string(),
        ));
    }
    let notes = req
        .notes
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty());

    let mut tx = state.pool.begin().await?;

    let cart_rows: Vec<CheckoutCartRow> = sqlx::query_as(
        "SELECT
            ci.product_id,
            p.name AS product_name,
            p.price_cents AS unit_price_cents,
            ci.quantity,
            p.active
         FROM cart_items ci
         INNER JOIN products p ON p.id = ci.product_id
         WHERE ci.user_id = ?
         ORDER BY ci.added_at ASC",
    )
    .bind(&auth.id)
    .fetch_all(&mut *tx)
    .await?;

    if cart_rows.is_empty() {
        return Err(AppError::BadRequest(
            "Cannot checkout with an empty cart.".to_string(),
        ));
    }

    let now = Utc::now().to_rfc3339();
    let mut total_cents: i64 = 0;

    for item in &cart_rows {
        if item.active == 0 {
            return Err(AppError::BadRequest(format!(
                "Product '{}' is no longer available.",
                item.product_name
            )));
        }

        let updated = sqlx::query(
            "UPDATE products
             SET stock = stock - ?, updated_at = ?
             WHERE id = ? AND active = 1 AND stock >= ?",
        )
        .bind(item.quantity)
        .bind(&now)
        .bind(&item.product_id)
        .bind(item.quantity)
        .execute(&mut *tx)
        .await?;

        if updated.rows_affected() == 0 {
            return Err(AppError::BadRequest(format!(
                "Insufficient stock for '{}'.",
                item.product_name
            )));
        }

        let line_total = item
            .unit_price_cents
            .checked_mul(item.quantity)
            .ok_or_else(|| AppError::BadRequest("Order total overflow.".to_string()))?;
        total_cents = total_cents
            .checked_add(line_total)
            .ok_or_else(|| AppError::BadRequest("Order total overflow.".to_string()))?;
    }

    let order_id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO orders (id, user_id, status, total_cents, shipping_address, notes, created_at, updated_at)
         VALUES (?, ?, 'confirmed', ?, ?, ?, ?, ?)",
    )
    .bind(&order_id)
    .bind(&auth.id)
    .bind(total_cents)
    .bind(&shipping_address)
    .bind(&notes)
    .bind(&now)
    .bind(&now)
    .execute(&mut *tx)
    .await?;

    let mut order_items = Vec::with_capacity(cart_rows.len());
    for item in cart_rows {
        let item_id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO order_items (id, order_id, product_id, product_name, unit_price_cents, quantity)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(&item_id)
        .bind(&order_id)
        .bind(&item.product_id)
        .bind(&item.product_name)
        .bind(item.unit_price_cents)
        .bind(item.quantity)
        .execute(&mut *tx)
        .await?;

        order_items.push(OrderItemResponse {
            id: item_id,
            product_id: item.product_id,
            product_name: item.product_name,
            unit_price_cents: item.unit_price_cents,
            quantity: item.quantity,
            line_total_cents: item.unit_price_cents * item.quantity,
        });
    }

    sqlx::query("DELETE FROM cart_items WHERE user_id = ?")
        .bind(&auth.id)
        .execute(&mut *tx)
        .await?;

    tx.commit().await?;

    Ok((
        StatusCode::CREATED,
        Json(OrderResponse {
            id: order_id,
            user_id: auth.id,
            status: "confirmed".to_string(),
            total_cents,
            shipping_address,
            notes,
            items: order_items,
            created_at: now.clone(),
            updated_at: now,
        }),
    ))
}

pub async fn list_orders(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(query): Query<OrderListQuery>,
) -> Result<Json<Vec<OrderResponse>>, AppError> {
    let show_all = query.all.unwrap_or(false) && auth.role == "admin";

    let orders: Vec<OrderRow> = if show_all {
        sqlx::query_as("SELECT * FROM orders ORDER BY created_at DESC")
            .fetch_all(&state.pool)
            .await?
    } else {
        sqlx::query_as("SELECT * FROM orders WHERE user_id = ? ORDER BY created_at DESC")
            .bind(&auth.id)
            .fetch_all(&state.pool)
            .await?
    };

    let mut responses = Vec::with_capacity(orders.len());
    for order in orders {
        responses.push(load_order_with_items(&state.pool, order).await?);
    }

    Ok(Json(responses))
}

pub async fn get_order(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<OrderResponse>, AppError> {
    let order: OrderRow = sqlx::query_as("SELECT * FROM orders WHERE id = ?")
        .bind(&id)
        .fetch_optional(&state.pool)
        .await?
        .ok_or_else(|| AppError::NotFound("Order not found.".to_string()))?;

    if order.user_id != auth.id && auth.role != "admin" {
        return Err(AppError::Forbidden(
            "You do not have access to this order.".to_string(),
        ));
    }

    let response = load_order_with_items(&state.pool, order).await?;
    Ok(Json(response))
}

pub async fn update_order_status(
    State(state): State<AppState>,
    _admin: AdminUser,
    Path(id): Path<String>,
    Json(req): Json<UpdateOrderStatusRequest>,
) -> Result<Json<OrderResponse>, AppError> {
    let next_status = req.status.trim().to_lowercase();
    if !ALLOWED_ORDER_STATUSES.contains(&next_status.as_str()) {
        return Err(AppError::BadRequest(format!(
            "Invalid status '{}'. Allowed values: {}.",
            req.status,
            ALLOWED_ORDER_STATUSES.join(", ")
        )));
    }

    let mut tx = state.pool.begin().await?;

    let mut order: OrderRow = sqlx::query_as("SELECT * FROM orders WHERE id = ?")
        .bind(&id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound("Order not found.".to_string()))?;

    if order.status == "cancelled" && next_status != "cancelled" {
        return Err(AppError::BadRequest(
            "Cannot transition a cancelled order back to an active status.".to_string(),
        ));
    }

    let now = Utc::now().to_rfc3339();
    if order.status != "cancelled" && next_status == "cancelled" {
        restore_order_stock(&mut tx, &order.id, &now).await?;
    }

    order.status = next_status;
    order.updated_at = now;

    sqlx::query("UPDATE orders SET status = ?, updated_at = ? WHERE id = ?")
        .bind(&order.status)
        .bind(&order.updated_at)
        .bind(&order.id)
        .execute(&mut *tx)
        .await?;

    let items = fetch_order_items_tx(&mut tx, &order.id).await?;
    tx.commit().await?;

    Ok(Json(build_order_response(order, items)))
}

pub async fn cancel_order(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<OrderResponse>, AppError> {
    let mut tx = state.pool.begin().await?;

    let mut order: OrderRow = sqlx::query_as("SELECT * FROM orders WHERE id = ?")
        .bind(&id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound("Order not found.".to_string()))?;

    if order.user_id != auth.id && auth.role != "admin" {
        return Err(AppError::Forbidden(
            "You do not have permission to cancel this order.".to_string(),
        ));
    }

    if order.status != "confirmed" {
        return Err(AppError::BadRequest(format!(
            "Order cannot be cancelled while in '{}' status.",
            order.status
        )));
    }

    let now = Utc::now().to_rfc3339();
    restore_order_stock(&mut tx, &order.id, &now).await?;

    order.status = "cancelled".to_string();
    order.updated_at = now;

    sqlx::query("UPDATE orders SET status = ?, updated_at = ? WHERE id = ?")
        .bind(&order.status)
        .bind(&order.updated_at)
        .bind(&order.id)
        .execute(&mut *tx)
        .await?;

    let items = fetch_order_items_tx(&mut tx, &order.id).await?;
    tx.commit().await?;

    Ok(Json(build_order_response(order, items)))
}

async fn restore_order_stock(
    tx: &mut Transaction<'_, Sqlite>,
    order_id: &str,
    now: &str,
) -> Result<(), AppError> {
    let items: Vec<(String, i64)> =
        sqlx::query_as("SELECT product_id, quantity FROM order_items WHERE order_id = ?")
            .bind(order_id)
            .fetch_all(&mut **tx)
            .await?;

    for (product_id, quantity) in items {
        sqlx::query("UPDATE products SET stock = stock + ?, updated_at = ? WHERE id = ?")
            .bind(quantity)
            .bind(now)
            .bind(&product_id)
            .execute(&mut **tx)
            .await?;
    }

    Ok(())
}

async fn fetch_order_items_tx(
    tx: &mut Transaction<'_, Sqlite>,
    order_id: &str,
) -> Result<Vec<OrderItemResponse>, AppError> {
    let items = sqlx::query_as(
        "SELECT
            id,
            product_id,
            product_name,
            unit_price_cents,
            quantity,
            (unit_price_cents * quantity) AS line_total_cents
         FROM order_items
         WHERE order_id = ?",
    )
    .bind(order_id)
    .fetch_all(&mut **tx)
    .await?;

    Ok(items)
}

async fn load_order_with_items(
    pool: &sqlx::SqlitePool,
    order: OrderRow,
) -> Result<OrderResponse, AppError> {
    let items: Vec<OrderItemResponse> = sqlx::query_as(
        "SELECT
            id,
            product_id,
            product_name,
            unit_price_cents,
            quantity,
            (unit_price_cents * quantity) AS line_total_cents
         FROM order_items
         WHERE order_id = ?",
    )
    .bind(&order.id)
    .fetch_all(pool)
    .await?;

    Ok(build_order_response(order, items))
}

fn build_order_response(order: OrderRow, items: Vec<OrderItemResponse>) -> OrderResponse {
    OrderResponse {
        id: order.id,
        user_id: order.user_id,
        status: order.status,
        total_cents: order.total_cents,
        shipping_address: order.shipping_address,
        notes: order.notes,
        items,
        created_at: order.created_at,
        updated_at: order.updated_at,
    }
}
