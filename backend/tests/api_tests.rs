use std::sync::Arc;

use axum::{
    Router,
    body::Body,
    http::{Method, Request, StatusCode, header},
};
use figures_loja_backend::{
    AppState, build_router,
    config::AppConfig,
    db::{create_pool, run_migrations, seed_admin_if_configured, seed_sample_products},
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

struct TestApp {
    router: Router,
    admin_token: String,
}

impl TestApp {
    async fn new() -> Self {
        let config = Arc::new(AppConfig {
            host: "127.0.0.1".to_string(),
            port: 0,
            database_url: "sqlite::memory:".to_string(),
            jwt_secret: "test-secret-for-figures-loja-v05".to_string(),
            jwt_expires_hours: 24,
            cors_origins: vec!["http://localhost:5173".to_string()],
            seed_admin_email: Some("admin@figuresloja.com.br".to_string()),
            seed_admin_password: Some("AdminSecret123!".to_string()),
        });

        let pool = create_pool(&config.database_url)
            .await
            .expect("create in-memory pool");
        run_migrations(&pool).await.expect("run migrations");
        seed_sample_products(&pool).await.expect("seed products");
        seed_admin_if_configured(&pool, &config)
            .await
            .expect("seed admin");

        let router = build_router(AppState { pool, config });

        let mut app = Self {
            router,
            admin_token: String::new(),
        };

        let (status, body) = app
            .request(
                Method::POST,
                "/api/auth/login",
                None,
                Some(json!({
                    "email": "admin@figuresloja.com.br",
                    "password": "AdminSecret123!"
                })),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        app.admin_token = body["token"]
            .as_str()
            .expect("admin login token")
            .to_string();

        app
    }

    async fn request(
        &self,
        method: Method,
        uri: &str,
        token: Option<&str>,
        json_body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder().method(method).uri(uri);
        if let Some(tok) = token {
            builder = builder.header(header::AUTHORIZATION, format!("Bearer {tok}"));
        }

        let body = match json_body {
            Some(payload) => {
                builder = builder.header(header::CONTENT_TYPE, "application/json");
                Body::from(payload.to_string())
            }
            None => Body::empty(),
        };

        let response = self
            .router
            .clone()
            .oneshot(builder.body(body).expect("build request"))
            .await
            .expect("execute request");

        let status = response.status();
        let bytes = response
            .into_body()
            .collect()
            .await
            .expect("read body")
            .to_bytes();

        if bytes.is_empty() {
            (status, Value::Null)
        } else {
            let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            (status, parsed)
        }
    }

    async fn register_customer(&self, name: &str, email: &str) -> (String, String) {
        let (status, body) = self
            .request(
                Method::POST,
                "/api/auth/register",
                None,
                Some(json!({
                    "name": name,
                    "email": email,
                    "password": "StrongPassword123",
                    "phone": "+55 11 99999-0000",
                    "address": "Rua das Resinas, 42 - Sao Paulo/SP"
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "register response: {body}");
        let token = body["token"].as_str().expect("token").to_string();
        let user_id = body["user"]["id"].as_str().expect("user id").to_string();
        (token, user_id)
    }
}

#[tokio::test]
async fn health_check_returns_ok() {
    let app = TestApp::new().await;
    let (status, body) = app.request(Method::GET, "/api/health", None, None).await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ok");
    assert_eq!(body["service"], "figures-loja-backend");
}

#[tokio::test]
async fn auth_register_login_and_profile_flow() {
    let app = TestApp::new().await;

    // Unauthenticated profile access is rejected.
    let (status, _) = app.request(Method::GET, "/api/users/me", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Register a new customer.
    let (token, _) = app
        .register_customer("Ewerton Lopes", "ewerton@example.com")
        .await;

    // Duplicate email returns 409 Conflict (case-insensitive).
    let (status, _) = app
        .request(
            Method::POST,
            "/api/auth/register",
            None,
            Some(json!({
                "name": "Outro Nome",
                "email": "EWERTON@example.com",
                "password": "StrongPassword123"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Login succeeds and wrong password fails.
    let (status, login_body) = app
        .request(
            Method::POST,
            "/api/auth/login",
            None,
            Some(json!({
                "email": "ewerton@example.com",
                "password": "StrongPassword123"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(login_body["token"].as_str().is_some());

    let (status, _) = app
        .request(
            Method::POST,
            "/api/auth/login",
            None,
            Some(json!({
                "email": "ewerton@example.com",
                "password": "WrongPassword"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Read and update profile.
    let (status, me) = app
        .request(Method::GET, "/api/users/me", Some(&token), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["name"], "Ewerton Lopes");
    assert_eq!(me["role"], "customer");

    let (status, updated) = app
        .request(
            Method::PATCH,
            "/api/users/me",
            Some(&token),
            Some(json!({
                "name": "Ewerton L.",
                "address": "Av. Paulista, 1000"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["name"], "Ewerton L.");
    assert_eq!(updated["address"], "Av. Paulista, 1000");
}

#[tokio::test]
async fn products_catalog_filtering_and_admin_crud() {
    let app = TestApp::new().await;
    let (customer_token, _) = app
        .register_customer("Cliente Teste", "cliente@example.com")
        .await;

    // Seeded 4 figures are returned.
    let (status, list) = app.request(Method::GET, "/api/products", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["total"], 4);
    assert_eq!(list["items"].as_array().expect("items").len(), 4);

    // Filter by category and search term.
    let (status, filtered) = app
        .request(
            Method::GET,
            "/api/products?category=Sci-Fi%20%26%20Mecha",
            None,
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(filtered["total"], 1);
    assert_eq!(
        filtered["items"][0]["slug"].as_str(),
        Some("eva-01-awakening")
    );

    let (status, searched) = app
        .request(Method::GET, "/api/products?search=ronin", None, None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(searched["total"], 1);

    // Fetch by slug and by id.
    let (status, by_slug) = app
        .request(Method::GET, "/api/products/ronin-cyberpunk-led", None, None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let ronin_id = by_slug["id"].as_str().expect("id");
    let (status, by_id) = app
        .request(
            Method::GET,
            &format!("/api/products/{ronin_id}"),
            None,
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(by_id["slug"], "ronin-cyberpunk-led");

    // Categories endpoint lists all 4 seeded categories.
    let (status, categories) = app
        .request(Method::GET, "/api/categories", None, None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(categories.as_array().expect("cats").len(), 4);

    // Customer cannot create products.
    let (status, _) = app
        .request(
            Method::POST,
            "/api/products",
            Some(&customer_token),
            Some(json!({
                "name": "Goku SSJ",
                "description": "Resina 8K",
                "category": "Anime & Mangá",
                "scale": "Escala 1/6",
                "price_cents": 29990,
                "stock": 2,
                "image_url": "https://example.com/goku.jpg"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Admin creates, updates, and soft-deletes a product.
    let (status, created) = app
        .request(
            Method::POST,
            "/api/products",
            Some(&app.admin_token),
            Some(json!({
                "name": "Dragão Ancião",
                "description": "Diorama pintado à mão",
                "category": "RPG & Dark Fantasy",
                "scale": "Escala 1/4",
                "price_cents": 59990,
                "stock": 2,
                "image_url": "https://example.com/dragon.jpg"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let created_id = created["id"].as_str().expect("created id").to_string();
    assert_eq!(created["slug"], "dragao-anciao");

    let (status, patched) = app
        .request(
            Method::PATCH,
            &format!("/api/products/{created_id}"),
            Some(&app.admin_token),
            Some(json!({ "price_cents": 54990, "stock": 4 })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(patched["price_cents"], 54990);
    assert_eq!(patched["stock"], 4);

    let (status, _) = app
        .request(
            Method::DELETE,
            &format!("/api/products/{created_id}"),
            Some(&app.admin_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, _) = app
        .request(
            Method::GET,
            &format!("/api/products/{created_id}"),
            None,
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn cart_lifecycle_and_stock_validation() {
    let app = TestApp::new().await;
    let (token, _) = app
        .register_customer("Comprador", "comprador@example.com")
        .await;

    let (_, ronin) = app
        .request(Method::GET, "/api/products/ronin-cyberpunk-led", None, None)
        .await;
    let ronin_id = ronin["id"].as_str().expect("ronin id").to_string();

    let (_, eva) = app
        .request(Method::GET, "/api/products/eva-01-awakening", None, None)
        .await;
    let eva_id = eva["id"].as_str().expect("eva id").to_string();

    // Add 2 Ronin figures, then 1 more -> quantity 3.
    let (status, cart) = app
        .request(
            Method::POST,
            "/api/cart/items",
            Some(&token),
            Some(json!({ "product_id": ronin_id, "quantity": 2 })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cart["item_count"], 2);
    assert_eq!(cart["subtotal_cents"], 34990 * 2);

    let (status, cart) = app
        .request(
            Method::POST,
            "/api/cart/items",
            Some(&token),
            Some(json!({ "product_id": ronin_id, "quantity": 1 })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cart["item_count"], 3);

    // Adding 3 more would total 6 > stock (5) -> 400.
    let (status, _) = app
        .request(
            Method::POST,
            "/api/cart/items",
            Some(&token),
            Some(json!({ "product_id": ronin_id, "quantity": 3 })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Add EVA-01, then update Ronin quantity to 1, then 0 (removes it).
    let (status, _) = app
        .request(
            Method::POST,
            "/api/cart/items",
            Some(&token),
            Some(json!({ "product_id": eva_id, "quantity": 1 })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    let (status, cart) = app
        .request(
            Method::PATCH,
            &format!("/api/cart/items/{ronin_id}"),
            Some(&token),
            Some(json!({ "quantity": 1 })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cart["item_count"], 2);
    assert_eq!(cart["subtotal_cents"], 34990 + 42000);

    let (status, cart) = app
        .request(
            Method::PATCH,
            &format!("/api/cart/items/{ronin_id}"),
            Some(&token),
            Some(json!({ "quantity": 0 })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cart["items"].as_array().expect("items").len(), 1);

    // Clear remaining cart.
    let (status, cart) = app
        .request(Method::DELETE, "/api/cart", Some(&token), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cart["item_count"], 0);
    assert_eq!(cart["subtotal_cents"], 0);
}

#[tokio::test]
async fn checkout_order_history_and_cancellation() {
    let app = TestApp::new().await;
    let (token_a, _) = app
        .register_customer("Ana Colecionadora", "ana@example.com")
        .await;
    let (token_b, _) = app
        .register_customer("Bruno Curioso", "bruno@example.com")
        .await;

    // Empty cart checkout fails.
    let (status, _) = app
        .request(
            Method::POST,
            "/api/orders",
            Some(&token_a),
            Some(json!({ "shipping_address": "Rua A, 100" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (_, ronin) = app
        .request(Method::GET, "/api/products/ronin-cyberpunk-led", None, None)
        .await;
    let ronin_id = ronin["id"].as_str().expect("ronin id").to_string();
    assert_eq!(ronin["stock"], 5);

    // Add 2 Ronin and checkout.
    let (status, _) = app
        .request(
            Method::POST,
            "/api/cart/items",
            Some(&token_a),
            Some(json!({ "product_id": ronin_id, "quantity": 2 })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    let (status, order) = app
        .request(
            Method::POST,
            "/api/orders",
            Some(&token_a),
            Some(json!({
                "shipping_address": "Rua das Flores, 123 - Curitiba/PR",
                "notes": "Embalagem reforçada por favor"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(order["status"], "confirmed");
    assert_eq!(order["total_cents"], 34990 * 2);
    let order_id = order["id"].as_str().expect("order id").to_string();

    // Stock decremented from 5 to 3, cart is now empty.
    let (_, ronin_after) = app
        .request(Method::GET, "/api/products/ronin-cyberpunk-led", None, None)
        .await;
    assert_eq!(ronin_after["stock"], 3);

    let (_, cart_after) = app
        .request(Method::GET, "/api/cart", Some(&token_a), None)
        .await;
    assert_eq!(cart_after["item_count"], 0);

    // Order history for Ana lists the order; Bruno cannot read Ana's order.
    let (status, history) = app
        .request(Method::GET, "/api/orders", Some(&token_a), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(history.as_array().expect("history").len(), 1);

    let (status, _) = app
        .request(
            Method::GET,
            &format!("/api/orders/{order_id}"),
            Some(&token_b),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Ana cancels the confirmed order -> stock restored to 5.
    let (status, cancelled) = app
        .request(
            Method::POST,
            &format!("/api/orders/{order_id}/cancel"),
            Some(&token_a),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cancelled["status"], "cancelled");

    let (_, ronin_restored) = app
        .request(Method::GET, "/api/products/ronin-cyberpunk-led", None, None)
        .await;
    assert_eq!(ronin_restored["stock"], 5);

    // Cancelling again fails.
    let (status, _) = app
        .request(
            Method::POST,
            &format!("/api/orders/{order_id}/cancel"),
            Some(&token_a),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn admin_order_status_pipeline() {
    let app = TestApp::new().await;
    let (customer_token, _) = app.register_customer("Carlos", "carlos@example.com").await;

    let (_, busto) = app
        .request(
            Method::GET,
            "/api/products/guardiao-astral-busto",
            None,
            None,
        )
        .await;
    let busto_id = busto["id"].as_str().expect("busto id").to_string();

    app.request(
        Method::POST,
        "/api/cart/items",
        Some(&customer_token),
        Some(json!({ "product_id": busto_id, "quantity": 1 })),
    )
    .await;

    let (status, order) = app
        .request(
            Method::POST,
            "/api/orders",
            Some(&customer_token),
            Some(json!({ "shipping_address": "Av. Brasil, 500" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let order_id = order["id"].as_str().expect("order id").to_string();

    // Customer cannot update order status.
    let (status, _) = app
        .request(
            Method::PATCH,
            &format!("/api/orders/{order_id}/status"),
            Some(&customer_token),
            Some(json!({ "status": "printing" })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Invalid status returns 400.
    let (status, _) = app
        .request(
            Method::PATCH,
            &format!("/api/orders/{order_id}/status"),
            Some(&app.admin_token),
            Some(json!({ "status": "teleported" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Admin advances through production stages.
    for next_status in ["printing", "painting", "shipped", "delivered"] {
        let (status, updated) = app
            .request(
                Method::PATCH,
                &format!("/api/orders/{order_id}/status"),
                Some(&app.admin_token),
                Some(json!({ "status": next_status })),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(updated["status"], next_status);

        // Once printing starts, customer cannot cancel.
        if next_status == "printing" {
            let (cancel_status, _) = app
                .request(
                    Method::POST,
                    &format!("/api/orders/{order_id}/cancel"),
                    Some(&customer_token),
                    None,
                )
                .await;
            assert_eq!(cancel_status, StatusCode::BAD_REQUEST);
        }
    }

    // Admin can list all orders with ?all=true.
    let (status, all_orders) = app
        .request(
            Method::GET,
            "/api/orders?all=true",
            Some(&app.admin_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(all_orders.as_array().expect("all orders").len(), 1);
}
