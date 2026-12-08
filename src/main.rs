mod config;
mod mcp_server;
mod meta_client;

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

use crate::{config::AppConfig, mcp_server::MetaPageMcpServer, meta_client::MetaGraphClient};

#[derive(Clone)]
struct AuthState {
    expected_token: Option<String>,
}

async fn bearer_auth_middleware(
    State(state): State<Arc<AuthState>>,
    req: Request,
    next: Next,
) -> Response {
    if let Some(expected) = &state.expected_token {
        let authorized = req
            .headers()
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(|token| token == expected)
            .unwrap_or(false);

        if !authorized {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "Unauthorized: invalid or missing Bearer token" })),
            )
                .into_response();
        }
    }

    next.run(req).await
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

    let meta_client = MetaGraphClient::new(cfg.meta_access_token, cfg.graph_api_version.clone());
    let mcp_server = MetaPageMcpServer::new(meta_client, cfg.default_page_id.clone());

    let http_config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true);

    let mcp_service = StreamableHttpService::new(
        move || Ok(mcp_server.clone()),
        LocalSessionManager::default().into(),
        http_config,
    );

    let auth_state = Arc::new(AuthState {
        expected_token: cfg.mcp_auth_token.clone(),
    });

    if cfg.mcp_auth_token.is_some() {
        tracing::info!("Bearer authentication enabled for /mcp endpoint");
    } else {
        tracing::warn!("MCP_AUTH_TOKEN is not set; /mcp endpoint is unauthenticated");
    }

    let mcp_router = Router::new()
        .nest_service("/mcp", mcp_service)
        .layer(middleware::from_fn_with_state(auth_state, bearer_auth_middleware));

    let app = Router::new()
        .route("/health", get(health_handler))
        .merge(mcp_router);

    let bind_addr = format!("0.0.0.0:{}", cfg.port);
    let listener = tokio::net::TcpListener::bind(&bind_addr).await?;
    tracing::info!(
        "meta-page-mcp listening on http://{bind_addr}/mcp (Graph API {})",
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
