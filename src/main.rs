mod config;
mod db;
mod mcp_server;
mod meta_client;
mod web;

use std::sync::Arc;

use axum::{
    extract::{Request, State},
    http::{header::AUTHORIZATION, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use rmcp::transport::streamable_http_server::{
    session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService,
};
use serde_json::json;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

use crate::{
    config::AppConfig,
    db::Database,
    mcp_server::{AuthenticatedIdentity, MetaPageMcpServer},
    meta_client::MetaGraphClient,
    web::{web_router, WebState},
};

#[derive(Clone)]
struct McpAuthState {
    db: Database,
    fallback_mcp_token: Option<String>,
    has_fallback_meta: bool,
}

async fn mcp_bearer_auth_middleware(
    State(state): State<Arc<McpAuthState>>,
    mut req: Request,
    next: Next,
) -> Response {
    let token = req
        .headers()
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|t| !t.is_empty());

    let Some(token) = token else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Unauthorized: missing Bearer MCP token" })),
        )
            .into_response();
    };

    // 1. Check per-user MCP token in SQLite
    if let Ok(Some(user)) = state.db.get_user_by_mcp_token(token) {
        req.extensions_mut().insert(AuthenticatedIdentity::User {
            user_id: user.id,
            username: user.username,
        });
        return next.run(req).await;
    }

    // 2. Optional legacy single-tenant fallback from .env
    if state.has_fallback_meta {
        if let Some(expected) = &state.fallback_mcp_token {
            if token == expected {
                req.extensions_mut()
                    .insert(AuthenticatedIdentity::FallbackEnv);
                return next.run(req).await;
            }
        }
    }

    (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": "Unauthorized: invalid MCP Bearer token" })),
    )
        .into_response()
}

async fn health_handler() -> impl IntoResponse {
    Json(json!({ "status": "ok", "service": "meta-page-mcp" }))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,meta_page_mcp=debug".into()),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    let cfg = AppConfig::from_env().map_err(|e| {
        tracing::error!("Configuration error: {e}");
        e
    })?;

    let db = Database::open(&cfg.database_path).map_err(|e| {
        tracing::error!("Database initialization error: {e}");
        e
    })?;

    let meta_client = MetaGraphClient::new(cfg.graph_api_version.clone());
    let mcp_server = MetaPageMcpServer::new(
        meta_client.clone(),
        db.clone(),
        cfg.fallback_meta_access_token.clone(),
        cfg.fallback_page_id.clone(),
    );

    let mut http_config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true);

    if let Some(hosts_raw) = &cfg.mcp_allowed_hosts {
        let hosts: Vec<String> = hosts_raw
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if hosts.iter().any(|h| h == "*") {
            http_config = http_config.disable_allowed_hosts();
        } else if !hosts.is_empty() {
            http_config = http_config.with_allowed_hosts(hosts);
        }
    } else {
        // Behind a reverse proxy (NPM/Traefik/Caddy) in Portainer, allow forwarded Host headers.
        // Set MCP_ALLOWED_HOSTS=domain1,domain2 to enforce a strict Host allowlist.
        http_config = http_config.disable_allowed_hosts();
    }

    let mcp_service = StreamableHttpService::new(
        move || Ok(mcp_server.clone()),
        LocalSessionManager::default().into(),
        http_config,
    );

    let auth_state = Arc::new(McpAuthState {
        db: db.clone(),
        fallback_mcp_token: cfg.fallback_mcp_auth_token.clone(),
        has_fallback_meta: cfg.fallback_meta_access_token.is_some(),
    });

    let mcp_router = Router::new()
        .nest_service("/mcp", mcp_service)
        .layer(middleware::from_fn_with_state(
            auth_state,
            mcp_bearer_auth_middleware,
        ));

    let web_state = WebState {
        db,
        meta_client,
        config: cfg.clone(),
    };

    let app = Router::new()
        .route("/health", get(health_handler))
        .merge(web_router(web_state))
        .merge(mcp_router);

    let bind_addr = format!("0.0.0.0:{}", cfg.port);
    let listener = tokio::net::TcpListener::bind(&bind_addr).await?;
    tracing::info!(
        "meta-page-mcp listening on http://{bind_addr} (Web UI: /, MCP: /mcp, Graph API {})",
        cfg.graph_api_version
    );

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }

    tracing::info!("Shutting down meta-page-mcp gracefully...");
}
