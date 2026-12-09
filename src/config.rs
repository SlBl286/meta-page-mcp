use std::env;

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub database_path: String,
    pub graph_api_version: String,
    pub port: u16,
    pub public_base_url: Option<String>,
    pub mcp_allowed_hosts: Option<String>,
    // Optional Meta OAuth app credentials (for "Connect with Facebook" button)
    pub meta_app_id: Option<String>,
    pub meta_app_secret: Option<String>,
    // Optional Threads OAuth app credentials (for "Connect with Threads" button)
    pub threads_app_id: Option<String>,
    pub threads_app_secret: Option<String>,
    // Optional legacy single-tenant fallback
    pub fallback_meta_access_token: Option<String>,
    pub fallback_page_id: Option<String>,
    pub fallback_mcp_auth_token: Option<String>,
}

fn opt_env(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

impl AppConfig {
    /// Load configuration from environment variables.
    pub fn from_env() -> Result<Self, String> {
        let database_path =
            opt_env("DATABASE_PATH").unwrap_or_else(|| "/app/data/meta_mcp.db".to_string());

        let graph_api_version =
            opt_env("META_GRAPH_API_VERSION").unwrap_or_else(|| "v21.0".to_string());

        let port = env::var("PORT")
            .ok()
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(8080);

        Ok(Self {
            database_path,
            graph_api_version,
            port,
            public_base_url: opt_env("PUBLIC_BASE_URL"),
            mcp_allowed_hosts: opt_env("MCP_ALLOWED_HOSTS"),
            meta_app_id: opt_env("META_APP_ID"),
            meta_app_secret: opt_env("META_APP_SECRET"),
            threads_app_id: opt_env("THREADS_APP_ID"),
            threads_app_secret: opt_env("THREADS_APP_SECRET"),
            fallback_meta_access_token: opt_env("META_ACCESS_TOKEN"),
            fallback_page_id: opt_env("META_PAGE_ID"),
            fallback_mcp_auth_token: opt_env("MCP_AUTH_TOKEN"),
        })
    }

    pub fn oauth_enabled(&self) -> bool {
        self.meta_app_id.is_some() && self.meta_app_secret.is_some()
    }

    pub fn threads_oauth_enabled(&self) -> bool {
        self.threads_app_id.is_some() && self.threads_app_secret.is_some()
    }
}
