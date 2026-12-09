use axum::{
    extract::{Path, Query, State},
    http::{
        header::{COOKIE, HOST, SET_COOKIE},
        HeaderMap, StatusCode,
    },
    response::{Html, IntoResponse, Redirect, Response},
    routing::{delete, get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;

use crate::{
    config::AppConfig,
    db::{Database, UserRecord},
    meta_client::MetaGraphClient,
};

const SESSION_COOKIE_NAME: &str = "meta_mcp_session";
const INDEX_HTML: &str = include_str!("../web/index.html");

#[derive(Clone)]
pub struct WebState {
    pub db: Database,
    pub meta_client: MetaGraphClient,
    pub config: AppConfig,
}

#[derive(Deserialize)]
pub struct AuthPayload {
    pub username: String,
    pub password: String,
}

#[derive(Deserialize)]
pub struct ImportUserTokenPayload {
    pub user_access_token: String,
}

#[derive(Deserialize)]
pub struct ManualPagePayload {
    pub page_id: String,
    pub page_access_token: String,
    pub page_name: Option<String>,
}

#[derive(Deserialize)]
pub struct ImportThreadsTokenPayload {
    pub access_token: String,
}

#[derive(Deserialize)]
pub struct OAuthCallbackQuery {
    pub code: Option<String>,
    pub state: Option<String>,
    pub error_message: Option<String>,
}

#[derive(Deserialize)]
pub struct OAuthLoginQuery {
    pub rerequest: Option<String>,
}

pub fn web_router(state: WebState) -> Router {
    Router::new()
        .route("/", get(index_handler))
        .route("/privacy", get(privacy_handler))
        .route("/data-deletion", get(data_deletion_handler))
        .route("/api/register", post(register_handler))
        .route("/api/login", post(login_handler))
        .route("/api/logout", post(logout_handler))
        .route("/api/me", get(me_handler))
        .route("/api/mcp-key/rotate", post(rotate_key_handler))
        .route("/api/pages/import-user-token", post(import_user_token_handler))
        .route("/api/pages/manual", post(manual_page_handler))
        .route("/api/pages/{page_id}/default", post(set_default_page_handler))
        .route("/api/pages/{page_id}", delete(delete_page_handler))
        .route("/api/instagram/{ig_user_id}/default", post(set_default_instagram_handler))
        .route("/api/instagram/{ig_user_id}", delete(delete_instagram_handler))
        .route("/api/threads/import-token", post(import_threads_token_handler))
        .route("/api/threads/{threads_user_id}/default", post(set_default_threads_handler))
        .route("/api/threads/{threads_user_id}", delete(delete_threads_handler))
        .route("/auth/meta/login", get(meta_oauth_login_handler))
        .route("/auth/meta/callback", get(meta_oauth_callback_handler))
        .route("/auth/threads/login", get(threads_oauth_login_handler))
        .route("/auth/threads/callback", get(threads_oauth_callback_handler))
        .with_state(state)
}

async fn index_handler() -> Html<&'static str> {
    Html(INDEX_HTML)
}

async fn privacy_handler() -> Html<&'static str> {
    Html(PRIVACY_HTML)
}

async fn data_deletion_handler() -> Html<&'static str> {
    Html(DATA_DELETION_HTML)
}

const PRIVACY_HTML: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1.0" />
  <title>Privacy Policy — Meta Page MCP</title>
  <style>
    body { font-family: system-ui, -apple-system, Segoe UI, Roboto, sans-serif; max-width: 760px; margin: 40px auto; padding: 0 20px; line-height: 1.6; color: #1e293b; }
    h1, h2 { color: #0f172a; }
    .muted { color: #64748b; font-size: 0.9rem; }
  </style>
</head>
<body>
  <h1>Privacy Policy</h1>
  <p class="muted">Last updated: 2026</p>

  <h2>1. Overview</h2>
  <p>Meta Page MCP ("the Service") is a self-hosted tool that allows Page administrators to connect and manage their own Facebook Pages, linked Instagram Business/Creator accounts, and Threads accounts via official Meta APIs.</p>

  <h2>2. Information We Collect</h2>
  <ul>
    <li><strong>Account credentials:</strong> Username and salted password hash (Argon2) created by the user on the self-hosted portal.</li>
    <li><strong>Meta API tokens and metadata:</strong> Page IDs, Page names, linked Instagram/Threads account IDs, and OAuth access tokens explicitly authorized by the user.</li>
  </ul>

  <h2>3. How We Use Information</h2>
  <p>Collected data is used solely to authenticate requests to the Meta Graph API and Threads API on behalf of the user (such as publishing posts, photos, videos, reading comments, and viewing Page insights). We do not sell, rent, or share user data with any third parties.</p>

  <h2>4. Data Storage &amp; Security</h2>
  <p>All tokens and account records are stored locally in the operator's private SQLite database. Access to the MCP endpoint is protected by per-user Bearer API keys.</p>

  <h2>5. Data Deletion</h2>
  <p>Users may revoke access and delete their stored Facebook Page, Instagram, or Threads tokens at any time directly from the Web UI dashboard, or by removing the app in Facebook Settings &rarr; Business Integrations. See <a href="/data-deletion">Data Deletion Instructions</a> for details.</p>
</body>
</html>"#;

const DATA_DELETION_HTML: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1.0" />
  <title>Data Deletion Instructions — Meta Page MCP</title>
  <style>
    body { font-family: system-ui, -apple-system, Segoe UI, Roboto, sans-serif; max-width: 760px; margin: 40px auto; padding: 0 20px; line-height: 1.6; color: #1e293b; }
    h1, h2 { color: #0f172a; }
  </style>
</head>
<body>
  <h1>User Data Deletion Instructions</h1>
  <p>To remove your connected Facebook Page, Instagram, or Threads data from Meta Page MCP:</p>
  <ol>
    <li>Log in to your Meta Page MCP Web UI dashboard.</li>
    <li>Click <strong>Delete / Remove</strong> next to any linked Facebook Page, Instagram account, or Threads account. This immediately deletes the stored access token and metadata from our database.</li>
    <li>Optionally, revoke app permissions in your Facebook account under <strong>Settings &amp; Privacy &rarr; Settings &rarr; Business Integrations</strong>.</li>
  </ol>
</body>
</html>"#;

fn extract_session_token(headers: &HeaderMap) -> Option<String> {
    let cookie_header = headers.get(COOKIE)?.to_str().ok()?;
    for part in cookie_header.split(';') {
        let trimmed = part.trim();
        if let Some(val) = trimmed.strip_prefix(&format!("{SESSION_COOKIE_NAME}=")) {
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }
    None
}

fn require_user(state: &WebState, headers: &HeaderMap) -> Result<UserRecord, Response> {
    let token = extract_session_token(headers).ok_or_else(|| {
        (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Not authenticated" })),
        )
            .into_response()
    })?;

    match state.db.get_user_by_session(&token) {
        Ok(Some(user)) => Ok(user),
        _ => Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Invalid or expired session" })),
        )
            .into_response()),
    }
}

fn session_cookie_header(token: &str) -> String {
    format!("{SESSION_COOKIE_NAME}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age=2592000")
}

fn err_response(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

async fn register_handler(
    State(state): State<WebState>,
    Json(payload): Json<AuthPayload>,
) -> Response {
    let user = match state.db.register_user(&payload.username, &payload.password) {
        Ok(u) => u,
        Err(e) => return err_response(StatusCode::BAD_REQUEST, e),
    };

    let sess = match state.db.create_session(user.id) {
        Ok(s) => s,
        Err(e) => return err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    (
        StatusCode::CREATED,
        [(SET_COOKIE, session_cookie_header(&sess))],
        Json(json!({ "username": user.username })),
    )
        .into_response()
}

async fn login_handler(
    State(state): State<WebState>,
    Json(payload): Json<AuthPayload>,
) -> Response {
    let user = match state.db.authenticate_user(&payload.username, &payload.password) {
        Ok(u) => u,
        Err(e) => return err_response(StatusCode::UNAUTHORIZED, e),
    };

    let sess = match state.db.create_session(user.id) {
        Ok(s) => s,
        Err(e) => return err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    (
        StatusCode::OK,
        [(SET_COOKIE, session_cookie_header(&sess))],
        Json(json!({ "username": user.username })),
    )
        .into_response()
}

async fn logout_handler(State(state): State<WebState>, headers: HeaderMap) -> Response {
    if let Some(token) = extract_session_token(&headers) {
        let _ = state.db.delete_session(&token);
    }

    let clear_cookie = format!("{SESSION_COOKIE_NAME}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0");
    (
        StatusCode::OK,
        [(SET_COOKIE, clear_cookie)],
        Json(json!({ "ok": true })),
    )
        .into_response()
}

async fn me_handler(State(state): State<WebState>, headers: HeaderMap) -> Response {
    let user = match require_user(&state, &headers) {
        Ok(u) => u,
        Err(resp) => return resp,
    };

    let pages = match state.db.list_pages_for_user(user.id) {
        Ok(p) => p,
        Err(e) => return err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let instagram_accounts = match state.db.list_instagram_accounts_for_user(user.id) {
        Ok(ig) => ig,
        Err(e) => return err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let threads_accounts = match state.db.list_threads_accounts_for_user(user.id) {
        Ok(th) => th,
        Err(e) => return err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    Json(json!({
        "username": user.username,
        "mcp_token": user.mcp_token,
        "oauth_enabled": state.config.oauth_enabled(),
        "threads_oauth_enabled": state.config.threads_oauth_enabled(),
        "pages": pages,
        "instagram_accounts": instagram_accounts,
        "threads_accounts": threads_accounts,
    }))
    .into_response()
}

async fn rotate_key_handler(State(state): State<WebState>, headers: HeaderMap) -> Response {
    let user = match require_user(&state, &headers) {
        Ok(u) => u,
        Err(resp) => return resp,
    };

    match state.db.rotate_mcp_token(user.id) {
        Ok(new_token) => Json(json!({ "mcp_token": new_token })).into_response(),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn import_user_token_handler(
    State(state): State<WebState>,
    headers: HeaderMap,
    Json(payload): Json<ImportUserTokenPayload>,
) -> Response {
    let user = match require_user(&state, &headers) {
        Ok(u) => u,
        Err(resp) => return resp,
    };

    let user_token = payload.user_access_token.trim();
    if user_token.is_empty() {
        return err_response(StatusCode::BAD_REQUEST, "user_access_token cannot be empty");
    }

    let pages = match state.meta_client.fetch_managed_pages(user_token).await {
        Ok(p) => p,
        Err(e) => return err_response(StatusCode::BAD_GATEWAY, e.to_string()),
    };

    let mut imported_count = 0usize;
    let mut ig_count = 0usize;
    for page in pages {
        if let Some(page_token) = page.access_token {
            if let Err(e) = state
                .db
                .upsert_page(user.id, &page.id, &page.name, &page_token, false)
            {
                return err_response(StatusCode::INTERNAL_SERVER_ERROR, e);
            }
            if discover_and_upsert_instagram(&state, user.id, &page.id, &page_token).await {
                ig_count += 1;
            }
            imported_count += 1;
        }
    }

    if imported_count == 0 {
        return err_response(
            StatusCode::BAD_REQUEST,
            "No Pages with access_token found for this User Access Token (check pages_show_list permission).",
        );
    }

    Json(json!({ "imported_count": imported_count, "instagram_count": ig_count })).into_response()
}

async fn manual_page_handler(
    State(state): State<WebState>,
    headers: HeaderMap,
    Json(payload): Json<ManualPagePayload>,
) -> Response {
    let user = match require_user(&state, &headers) {
        Ok(u) => u,
        Err(resp) => return resp,
    };

    let page_id = payload.page_id.trim();
    let page_token = payload.page_access_token.trim();
    if page_id.is_empty() || page_token.is_empty() {
        return err_response(
            StatusCode::BAD_REQUEST,
            "page_id and page_access_token are required",
        );
    }

    let resolved_name = match payload
        .page_name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        Some(name) => name,
        None => match state.meta_client.get_page_info(page_token, page_id).await {
            Ok(info) => info
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(page_id)
                .to_string(),
            Err(e) => {
                return err_response(
                    StatusCode::BAD_REQUEST,
                    format!("Failed to verify Page token with Meta: {e}"),
                )
            }
        },
    };

    if let Err(e) = state
        .db
        .upsert_page(user.id, page_id, &resolved_name, page_token, false)
    {
        return err_response(StatusCode::INTERNAL_SERVER_ERROR, e);
    }

    let ig_linked = discover_and_upsert_instagram(&state, user.id, page_id, page_token).await;

    Json(json!({
        "ok": true,
        "page_id": page_id,
        "page_name": resolved_name,
        "instagram_linked": ig_linked,
    }))
    .into_response()
}

async fn set_default_page_handler(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(page_id): Path<String>,
) -> Response {
    let user = match require_user(&state, &headers) {
        Ok(u) => u,
        Err(resp) => return resp,
    };

    match state.db.set_default_page(user.id, &page_id) {
        Ok(true) => Json(json!({ "ok": true })).into_response(),
        Ok(false) => err_response(StatusCode::NOT_FOUND, "Page not found"),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn delete_page_handler(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(page_id): Path<String>,
) -> Response {
    let user = match require_user(&state, &headers) {
        Ok(u) => u,
        Err(resp) => return resp,
    };

    match state.db.delete_page(user.id, &page_id) {
        Ok(true) => Json(json!({ "ok": true })).into_response(),
        Ok(false) => err_response(StatusCode::NOT_FOUND, "Page not found"),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn discover_and_upsert_instagram(
    state: &WebState,
    user_id: i64,
    page_id: &str,
    page_token: &str,
) -> bool {
    match state
        .meta_client
        .get_linked_instagram_account(page_token, page_id)
        .await
    {
        Ok(Some(ig)) => {
            let uname = ig.username.as_deref().unwrap_or(&ig.id);
            state
                .db
                .upsert_instagram_account(user_id, &ig.id, uname, page_id, page_token, false)
                .is_ok()
        }
        _ => false,
    }
}

async fn set_default_instagram_handler(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(ig_user_id): Path<String>,
) -> Response {
    let user = match require_user(&state, &headers) {
        Ok(u) => u,
        Err(resp) => return resp,
    };

    match state.db.set_default_instagram_account(user.id, &ig_user_id) {
        Ok(true) => Json(json!({ "ok": true })).into_response(),
        Ok(false) => err_response(StatusCode::NOT_FOUND, "Instagram account not found"),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn delete_instagram_handler(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(ig_user_id): Path<String>,
) -> Response {
    let user = match require_user(&state, &headers) {
        Ok(u) => u,
        Err(resp) => return resp,
    };

    match state.db.delete_instagram_account(user.id, &ig_user_id) {
        Ok(true) => Json(json!({ "ok": true })).into_response(),
        Ok(false) => err_response(StatusCode::NOT_FOUND, "Instagram account not found"),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn import_threads_token_handler(
    State(state): State<WebState>,
    headers: HeaderMap,
    Json(payload): Json<ImportThreadsTokenPayload>,
) -> Response {
    let user = match require_user(&state, &headers) {
        Ok(u) => u,
        Err(resp) => return resp,
    };

    let token = payload.access_token.trim();
    if token.is_empty() {
        return err_response(StatusCode::BAD_REQUEST, "access_token cannot be empty");
    }

    let profile = match state.meta_client.get_threads_me(token).await {
        Ok(p) => p,
        Err(e) => return err_response(StatusCode::BAD_GATEWAY, e.to_string()),
    };

    let display_name = profile.name.as_deref().unwrap_or(&profile.username);
    if let Err(e) = state.db.upsert_threads_account(
        user.id,
        &profile.id,
        &profile.username,
        display_name,
        token,
        None,
        false,
    ) {
        return err_response(StatusCode::INTERNAL_SERVER_ERROR, e);
    }

    Json(json!({
        "ok": true,
        "threads_user_id": profile.id,
        "username": profile.username,
    }))
    .into_response()
}

async fn set_default_threads_handler(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(threads_user_id): Path<String>,
) -> Response {
    let user = match require_user(&state, &headers) {
        Ok(u) => u,
        Err(resp) => return resp,
    };

    match state.db.set_default_threads_account(user.id, &threads_user_id) {
        Ok(true) => Json(json!({ "ok": true })).into_response(),
        Ok(false) => err_response(StatusCode::NOT_FOUND, "Threads account not found"),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn delete_threads_handler(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(threads_user_id): Path<String>,
) -> Response {
    let user = match require_user(&state, &headers) {
        Ok(u) => u,
        Err(resp) => return resp,
    };

    match state.db.delete_threads_account(user.id, &threads_user_id) {
        Ok(true) => Json(json!({ "ok": true })).into_response(),
        Ok(false) => err_response(StatusCode::NOT_FOUND, "Threads account not found"),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

fn resolve_callback_uri(config: &AppConfig, headers: &HeaderMap, callback_path: &str) -> String {
    if let Some(base) = &config.public_base_url {
        return format!("{}{}", base.trim_end_matches('/'), callback_path);
    }
    let proto = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("http");
    let host = headers
        .get("x-forwarded-host")
        .or_else(|| headers.get(HOST))
        .and_then(|v| v.to_str().ok())
        .unwrap_or("localhost:8080");
    format!("{proto}://{host}{callback_path}")
}

async fn meta_oauth_login_handler(
    State(state): State<WebState>,
    headers: HeaderMap,
    Query(query): Query<OAuthLoginQuery>,
) -> Response {
    let user = match require_user(&state, &headers) {
        Ok(u) => u,
        Err(_) => return Redirect::to("/").into_response(),
    };

    let Some(app_id) = &state.config.meta_app_id else {
        return Redirect::to("/?oauth_error=OAuth+is+not+configured+on+this+server").into_response();
    };

    let oauth_state = match state.db.create_oauth_state(user.id) {
        Ok(s) => s,
        Err(e) => return Redirect::to(&format!("/?oauth_error={}", urlencoding::encode(&e))).into_response(),
    };

    let redirect_uri = resolve_callback_uri(&state.config, &headers, "/auth/meta/callback");
    let scopes = "pages_show_list,pages_read_engagement,pages_read_user_content,pages_manage_posts,pages_manage_engagement,pages_manage_metadata,read_insights,instagram_basic,instagram_content_publish";
    let is_rerequest = matches!(
        query.rerequest.as_deref().map(str::trim),
        Some("1") | Some("true") | Some("yes")
    );
    let mut auth_url = format!(
        "https://www.facebook.com/{}/dialog/oauth?client_id={}&redirect_uri={}&state={}&scope={}",
        state.config.graph_api_version,
        urlencoding::encode(app_id),
        urlencoding::encode(&redirect_uri),
        urlencoding::encode(&oauth_state),
        urlencoding::encode(scopes),
    );
    if is_rerequest {
        auth_url.push_str("&auth_type=rerequest");
    }

    Redirect::to(&auth_url).into_response()
}

async fn meta_oauth_callback_handler(
    State(state): State<WebState>,
    headers: HeaderMap,
    Query(query): Query<OAuthCallbackQuery>,
) -> Response {
    if let Some(err) = query.error_message {
        return Redirect::to(&format!("/?oauth_error={}", urlencoding::encode(&err))).into_response();
    }

    let (Some(code), Some(oauth_state)) = (query.code, query.state) else {
        return Redirect::to("/?oauth_error=Missing+code+or+state").into_response();
    };

    let user_id = match state.db.consume_oauth_state(&oauth_state) {
        Ok(Some(uid)) => uid,
        _ => return Redirect::to("/?oauth_error=Invalid+OAuth+state").into_response(),
    };

    let (Some(app_id), Some(app_secret)) = (&state.config.meta_app_id, &state.config.meta_app_secret) else {
        return Redirect::to("/?oauth_error=OAuth+not+configured").into_response();
    };

    let redirect_uri = resolve_callback_uri(&state.config, &headers, "/auth/meta/callback");
    let user_token = match state
        .meta_client
        .exchange_oauth_code(app_id, app_secret, &redirect_uri, &code)
        .await
    {
        Ok(t) => t,
        Err(e) => {
            return Redirect::to(&format!(
                "/?oauth_error={}",
                urlencoding::encode(&e.to_string())
            ))
            .into_response()
        }
    };

    let pages = match state.meta_client.fetch_managed_pages(&user_token).await {
        Ok(p) => p,
        Err(e) => {
            return Redirect::to(&format!(
                "/?oauth_error={}",
                urlencoding::encode(&e.to_string())
            ))
            .into_response()
        }
    };

    for page in pages {
        if let Some(page_token) = page.access_token {
            let _ = state
                .db
                .upsert_page(user_id, &page.id, &page.name, &page_token, false);
            let _ = discover_and_upsert_instagram(&state, user_id, &page.id, &page_token).await;
        }
    }

    Redirect::to("/?oauth=ok").into_response()
}

async fn threads_oauth_login_handler(State(state): State<WebState>, headers: HeaderMap) -> Response {
    let user = match require_user(&state, &headers) {
        Ok(u) => u,
        Err(_) => return Redirect::to("/").into_response(),
    };

    let Some(app_id) = &state.config.threads_app_id else {
        return Redirect::to("/?oauth_error=Threads+OAuth+is+not+configured+on+this+server")
            .into_response();
    };

    let oauth_state = match state.db.create_oauth_state(user.id) {
        Ok(s) => s,
        Err(e) => {
            return Redirect::to(&format!("/?oauth_error={}", urlencoding::encode(&e)))
                .into_response()
        }
    };

    let redirect_uri = resolve_callback_uri(&state.config, &headers, "/auth/threads/callback");
    let scopes = "threads_basic,threads_content_publish,threads_read_replies,threads_manage_replies";
    let auth_url = format!(
        "https://threads.net/oauth/authorize?client_id={}&redirect_uri={}&scope={}&response_type=code&state={}",
        urlencoding::encode(app_id),
        urlencoding::encode(&redirect_uri),
        urlencoding::encode(scopes),
        urlencoding::encode(&oauth_state),
    );

    Redirect::to(&auth_url).into_response()
}

async fn threads_oauth_callback_handler(
    State(state): State<WebState>,
    headers: HeaderMap,
    Query(query): Query<OAuthCallbackQuery>,
) -> Response {
    if let Some(err) = query.error_message {
        return Redirect::to(&format!("/?oauth_error={}", urlencoding::encode(&err)))
            .into_response();
    }

    let (Some(raw_code), Some(oauth_state)) = (query.code, query.state) else {
        return Redirect::to("/?oauth_error=Missing+Threads+code+or+state").into_response();
    };

    let user_id = match state.db.consume_oauth_state(&oauth_state) {
        Ok(Some(uid)) => uid,
        _ => return Redirect::to("/?oauth_error=Invalid+Threads+OAuth+state").into_response(),
    };

    let (Some(app_id), Some(app_secret)) = (
        &state.config.threads_app_id,
        &state.config.threads_app_secret,
    ) else {
        return Redirect::to("/?oauth_error=Threads+OAuth+not+configured").into_response();
    };

    let code = raw_code.trim_end_matches("#_");
    let redirect_uri = resolve_callback_uri(&state.config, &headers, "/auth/threads/callback");
    let token_info = match state
        .meta_client
        .exchange_threads_oauth_code(app_id, app_secret, &redirect_uri, code)
        .await
    {
        Ok(t) => t,
        Err(e) => {
            return Redirect::to(&format!(
                "/?oauth_error={}",
                urlencoding::encode(&e.to_string())
            ))
            .into_response()
        }
    };

    let profile = match state.meta_client.get_threads_me(&token_info.access_token).await {
        Ok(p) => p,
        Err(e) => {
            return Redirect::to(&format!(
                "/?oauth_error={}",
                urlencoding::encode(&e.to_string())
            ))
            .into_response()
        }
    };

    let expires_at = token_info.expires_in.and_then(|secs| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .map(|d| d.as_secs() as i64 + secs)
    });
    let display_name = profile.name.as_deref().unwrap_or(&profile.username);

    if let Err(e) = state.db.upsert_threads_account(
        user_id,
        &profile.id,
        &profile.username,
        display_name,
        &token_info.access_token,
        expires_at,
        false,
    ) {
        return Redirect::to(&format!(
            "/?oauth_error={}",
            urlencoding::encode(&e)
        ))
        .into_response();
    }

    Redirect::to("/?oauth=threads_ok").into_response()
}
