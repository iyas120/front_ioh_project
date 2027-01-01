use std::env;

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub server_bind: String,
    pub sqlite_path: String,
    pub odoo_base_url: String,
    /// Priority 1: Native Odoo 20 API Key (scope='rpc') — avoids storing passwords in .env.
    pub odoo_service_api_key: Option<String>,
    /// Optional dev fallback when `ODOO_SERVICE_API_KEY` is not provided.
    pub odoo_service_login: Option<String>,
    pub odoo_service_password: Option<String>,
    pub odoo_project_code: String,
    pub internal_sync_secret: String,
    pub odoo_webhook_secret: String,
    pub fallback_poll_interval_sec: u64,
    pub sla_watchdog_interval_sec: u64,
    pub prune_interval_sec: u64,
    pub retention_days: i64,
    pub web_dist_dir: String,
}

impl AppConfig {
    pub fn from_env() -> Self {
        let _ = dotenvy::dotenv();
        Self {
            server_bind: env_or("SERVER_BIND", "0.0.0.0:6121"),
            sqlite_path: env_or("SQLITE_PATH", "./data/ioh_monitor.db"),
            odoo_base_url: env_or("ODOO_BASE_URL", "http://127.0.0.1:6120")
                .trim_end_matches('/')
                .to_string(),
            odoo_service_api_key: env_opt("ODOO_SERVICE_API_KEY"),
            odoo_service_login: env_opt("ODOO_SERVICE_LOGIN"),
            odoo_service_password: env_opt("ODOO_SERVICE_PASSWORD"),
            odoo_project_code: env_or("ODOO_PROJECT_CODE", "PRJ-IOH-CJ"),
            internal_sync_secret: env_or("INTERNAL_SYNC_SECRET", "dev_internal_sync_secret"),
            odoo_webhook_secret: env_or("ODOO_WEBHOOK_SECRET", "dev_odoo_webhook_secret"),
            fallback_poll_interval_sec: env_u64("FALLBACK_POLL_INTERVAL_SEC", 300),
            sla_watchdog_interval_sec: env_u64("SLA_WATCHDOG_INTERVAL_SEC", 60),
            prune_interval_sec: env_u64("PRUNE_INTERVAL_SEC", 21600),
            retention_days: env_u64("RETENTION_DAYS", 30) as i64,
            web_dist_dir: env_or("WEB_DIST_DIR", "./web_dist"),
        }
    }

    pub fn odoo_auth_mode(&self) -> &'static str {
        if self.odoo_service_api_key.is_some() {
            "api_key"
        } else {
            "login_fallback"
        }
    }
}

fn env_opt(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn env_or(key: &str, default: &str) -> String {
    env_opt(key).unwrap_or_else(|| default.to_string())
}

fn env_u64(key: &str, default: u64) -> u64 {
    env_opt(key)
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(default)
}
