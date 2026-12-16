use std::env;

#[derive(Clone, Debug)]
pub struct AppConfig {
    pub host: String,
    pub port: u16,
    pub database_url: String,
    pub jwt_secret: String,
    pub jwt_expires_hours: i64,
    pub cors_origins: Vec<String>,
    pub seed_admin_email: Option<String>,
    pub seed_admin_password: Option<String>,
}

impl AppConfig {
    /// Load configuration from environment variables with sensible development defaults.
    pub fn from_env() -> Self {
        let host = env_non_empty("HOST").unwrap_or_else(|| "127.0.0.1".to_string());
        let port = env_non_empty("PORT")
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(8080);
        let database_url = env_non_empty("DATABASE_URL")
            .unwrap_or_else(|| "sqlite://figures_loja.sqlite".to_string());

        let jwt_secret = match env_non_empty("JWT_SECRET") {
            Some(secret) => secret,
            None => {
                tracing::warn!(
                    "JWT_SECRET is not set; using insecure development default. Set JWT_SECRET before deploying."
                );
                "dev-insecure-jwt-secret-change-me".to_string()
            }
        };

        let jwt_expires_hours = env_non_empty("JWT_EXPIRES_HOURS")
            .and_then(|v| v.parse::<i64>().ok())
            .filter(|&h| h > 0)
            .unwrap_or(24);

        let cors_origins = env_non_empty("CORS_ORIGINS")
            .map(|raw| {
                raw.split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
            })
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| {
                vec![
                    "http://localhost:5173".to_string(),
                    "http://127.0.0.1:5173".to_string(),
                    "http://localhost:8000".to_string(),
                ]
            });

        Self {
            host,
            port,
            database_url,
            jwt_secret,
            jwt_expires_hours,
            cors_origins,
            seed_admin_email: env_non_empty("SEED_ADMIN_EMAIL"),
            seed_admin_password: env_non_empty("SEED_ADMIN_PASSWORD"),
        }
    }
}

fn env_non_empty(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}
