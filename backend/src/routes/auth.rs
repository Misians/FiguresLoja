use axum::{Json, extract::State, http::StatusCode};
use chrono::Utc;
use uuid::Uuid;

use crate::{
    auth::{create_token, hash_password, verify_password},
    error::AppError,
    models::{AuthResponse, LoginRequest, RegisterRequest, UserRow},
    routes::AppState,
};

pub async fn register(
    State(state): State<AppState>,
    Json(req): Json<RegisterRequest>,
) -> Result<(StatusCode, Json<AuthResponse>), AppError> {
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::BadRequest("Name cannot be empty.".to_string()));
    }

    let email = normalize_email(&req.email)?;
    if req.password.len() < 8 {
        return Err(AppError::BadRequest(
            "Password must be at least 8 characters long.".to_string(),
        ));
    }

    let password_hash = hash_password(&req.password)?;
    let now = Utc::now().to_rfc3339();
    let id = Uuid::new_v4().to_string();
    let phone = trim_optional(req.phone);
    let address = trim_optional(req.address);

    let insert_res = sqlx::query(
        "INSERT INTO users (id, name, email, password_hash, phone, address, role, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, 'customer', ?, ?)",
    )
    .bind(&id)
    .bind(&name)
    .bind(&email)
    .bind(&password_hash)
    .bind(&phone)
    .bind(&address)
    .bind(&now)
    .bind(&now)
    .execute(&state.pool)
    .await;

    if let Err(err) = insert_res {
        if AppError::is_unique_violation(&err) {
            return Err(AppError::Conflict(
                "An account with this email already exists.".to_string(),
            ));
        }
        return Err(err.into());
    }

    let user = UserRow {
        id,
        name,
        email,
        password_hash,
        phone,
        address,
        role: "customer".to_string(),
        created_at: now.clone(),
        updated_at: now,
    };

    let token = create_token(&state.config, &user)?;
    Ok((
        StatusCode::CREATED,
        Json(AuthResponse {
            token,
            user: user.into(),
        }),
    ))
}

pub async fn login(
    State(state): State<AppState>,
    Json(req): Json<LoginRequest>,
) -> Result<Json<AuthResponse>, AppError> {
    let email = req.email.trim().to_lowercase();
    if email.is_empty() || req.password.is_empty() {
        return Err(AppError::BadRequest(
            "Email and password are required.".to_string(),
        ));
    }

    let user: Option<UserRow> = sqlx::query_as("SELECT * FROM users WHERE email = ?")
        .bind(&email)
        .fetch_optional(&state.pool)
        .await?;

    let Some(user) = user else {
        return Err(AppError::Unauthorized(
            "Invalid email or password.".to_string(),
        ));
    };

    if !verify_password(&req.password, &user.password_hash)? {
        return Err(AppError::Unauthorized(
            "Invalid email or password.".to_string(),
        ));
    }

    let token = create_token(&state.config, &user)?;
    Ok(Json(AuthResponse {
        token,
        user: user.into(),
    }))
}

fn normalize_email(raw: &str) -> Result<String, AppError> {
    let email = raw.trim().to_lowercase();
    let valid = !email.is_empty()
        && !email.chars().any(char::is_whitespace)
        && email
            .split_once('@')
            .is_some_and(|(local, domain)| !local.is_empty() && domain.contains('.'));

    if !valid {
        return Err(AppError::BadRequest("Invalid email address.".to_string()));
    }
    Ok(email)
}

fn trim_optional(value: Option<String>) -> Option<String> {
    value
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}
