# FiguresLoja Backend (Rust v0.5)

REST API backend in Rust (`Axum 0.8 + SQLx SQLite`) for the **FiguresLoja** artisanal 3D resin figures store ([Issue #4](https://github.com/Misians/FiguresLoja/issues/4)).

## Quick Start

```bash
cd backend
cp .env.example .env
cargo run
```

On first startup the server automatically:
1. Creates the SQLite database (`figures_loja.sqlite` by default) in WAL mode with foreign keys enabled.
2. Runs SQL migrations in `migrations/`.
3. Seeds the 4 featured artisanal figures from `index.html` if the `products` table is empty.
4. Optionally seeds an admin account if `SEED_ADMIN_EMAIL` and `SEED_ADMIN_PASSWORD` are set.

Run tests:

```bash
cargo test
```

## API Endpoints

All prices are represented in integer BRL cents (`price_cents`, e.g. `34990` = `R$ 349,90`).

| Method | Path | Auth | Description |
|---|---|---|---|
| `GET` | `/api/health` | Public | Service health & version |
| `POST` | `/api/auth/register` | Public | Register a new customer (`role: customer`) and return JWT |
| `POST` | `/api/auth/login` | Public | Authenticate user and return JWT |
| `GET` | `/api/users/me` | Bearer | Get authenticated user profile |
| `PATCH` | `/api/users/me` | Bearer | Update `name`, `phone`, `address` |
| `GET` | `/api/products` | Public | List active products (`?category=&search=&in_stock=&page=&per_page=`) |
| `GET` | `/api/products/{id}` | Public | Get active product by UUID or `slug` |
| `GET` | `/api/categories` | Public | List active product categories and counts |
| `POST` | `/api/products` | Admin | Create a new figure in the catalog |
| `PATCH` | `/api/products/{id}` | Admin | Update figure details, stock, price, or `active` flag |
| `DELETE` | `/api/products/{id}` | Admin | Soft-delete product (`active = 0`) and remove from carts |
| `GET` | `/api/cart` | Bearer | Get current user's cart with computed subtotal |
| `POST` | `/api/cart/items` | Bearer | Add product to cart (checks available stock) |
| `PATCH` | `/api/cart/items/{product_id}` | Bearer | Set item quantity (`0` removes item) |
| `DELETE` | `/api/cart/items/{product_id}` | Bearer | Remove a product from cart |
| `DELETE` | `/api/cart` | Bearer | Clear cart |
| `POST` | `/api/orders` | Bearer | Checkout cart atomically (decrements stock, clears cart) |
| `GET` | `/api/orders` | Bearer | List user's orders (`?all=true` lists all orders for admins) |
| `GET` | `/api/orders/{id}` | Bearer | Get order details (owner or admin) |
| `PATCH` | `/api/orders/{id}/status` | Admin | Advance order status |
| `POST` | `/api/orders/{id}/cancel` | Bearer | Cancel a `confirmed` order and restore product stock |

## Order Production Status Workflow

Orders follow the artisanal 3D resin production pipeline:

`confirmed` -> `printing` -> `painting` -> `shipped` -> `delivered` (or `cancelled`)

- Customers can cancel orders only while status is `confirmed`.
- Cancelling restores item quantities back to `products.stock` inside a database transaction.

## Connecting the Frontend (Vue 3 / Vite)

1. Point API calls to `http://127.0.0.1:8080/api` (or configure a Vite `/api` proxy to `http://127.0.0.1:8080`).
2. Store the JWT returned by `/api/auth/login` or `/api/auth/register` and send it in `Authorization: Bearer <token>`.
3. Update `CORS_ORIGINS` in `.env` if your frontend runs on a different origin.
