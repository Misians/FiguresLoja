use axum::{Json, extract::State};
use chrono::Utc;

use crate::{
    auth::AuthUser,
    error::AppError,
    models::{UpdateProfileRequest, UserProfile, UserRow},
    routes::AppState,
};

pub async fn get_me(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<UserProfile>, AppError> {
    let user: UserRow = sqlx::query_as("SELECT * FROM users WHERE id = ?")
        .bind(&auth.id)
        .fetch_optional(&state.pool)
        .await?
        .ok_or_else(|| AppError::NotFound("User not found.".to_string()))?;

    Ok(Json(user.into()))
}

pub async fn update_me(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<UpdateProfileRequest>,
) -> Result<Json<UserProfile>, AppError> {
    let mut user: UserRow = sqlx::query_as("SELECT * FROM users WHERE id = ?")
        .bind(&auth.id)
        .fetch_optional(&state.pool)
        .await?
        .ok_or_else(|| AppError::NotFound("User not found.".to_string()))?;

    if let Some(name) = req.name {
        let trimmed = name.trim().to_string();
        if trimmed.is_empty() {
            return Err(AppError::BadRequest("Name cannot be empty.".to_string()));
        }
        user.name = trimmed;
    }

    if let Some(phone) = req.phone {
        let trimmed = phone.trim().to_string();
        user.phone = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        };
    }

    if let Some(address) = req.address {
        let trimmed = address.trim().to_string();
        user.address = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        };
    }

    user.updated_at = Utc::now().to_rfc3339();

    sqlx::query("UPDATE users SET name = ?, phone = ?, address = ?, updated_at = ? WHERE id = ?")
        .bind(&user.name)
        .bind(&user.phone)
        .bind(&user.address)
        .bind(&user.updated_at)
        .bind(&user.id)
        .execute(&state.pool)
        .await?;

    Ok(Json(user.into()))
}
