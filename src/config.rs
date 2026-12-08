use std::env;

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub meta_access_token: String,
    pub default_page_id: Option<String>,
    pub graph_api_version: String,
    pub mcp_auth_token: Option<String>,
    pub port: u16,
}

impl AppConfig {
    /// Load configuration from environment variables.
    pub fn from_env() -> Result<Self, String> {
        let meta_access_token = env::var("META_ACCESS_TOKEN")
            .map_err(|_| "META_ACCESS_TOKEN environment variable is required".to_string())?;

        if meta_access_token.trim().is_empty() {
            return Err("META_ACCESS_TOKEN cannot be empty".to_string());
        }

        let default_page_id = env::var("META_PAGE_ID")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());

        let graph_api_version = env::var("META_GRAPH_API_VERSION")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "v21.0".to_string());

        let mcp_auth_token = env::var("MCP_AUTH_TOKEN")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());

        let port = env::var("PORT")
            .ok()
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(8080);

        Ok(Self {
            meta_access_token,
            default_page_id,
            graph_api_version,
            mcp_auth_token,
            port,
        })
    }
}
