use std::time::Duration;

use reqwest::Client;
use serde::Deserialize;
use serde_json::{json, Value};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum MetaApiError {
    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),

    #[error("Meta Graph API permission error (missing scope '{scope}'): {hint}")]
    Permission { scope: String, hint: String },

    #[error("Meta Graph API error (code {code}, type {error_type}): {message}")]
    Graph {
        code: i64,
        error_type: String,
        message: String,
    },

    #[error("Unexpected response from Meta Graph API (status {status}): {body}")]
    Unexpected { status: u16, body: String },
}

#[derive(Debug, Deserialize)]
struct GraphErrorEnvelope {
    error: GraphErrorDetail,
}

#[derive(Debug, Deserialize)]
struct GraphErrorDetail {
    message: String,
    #[serde(rename = "type", default = "default_error_type")]
    error_type: String,
    #[serde(default)]
    code: i64,
}

fn default_error_type() -> String {
    "Unknown".to_string()
}

fn extract_missing_permission(message: &str) -> Option<String> {
    let prefix = "requires the '";
    let start = message.find(prefix)? + prefix.len();
    let rest = &message[start..];
    let end = rest.find("' permission")?;
    let scope = rest[..end].trim();
    if scope.is_empty() {
        None
    } else {
        Some(scope.to_string())
    }
}

#[derive(Debug, Deserialize)]
pub struct ManagedPage {
    pub id: String,
    pub name: String,
    pub access_token: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AccountsResponse {
    data: Vec<ManagedPage>,
}

#[derive(Debug, Deserialize)]
struct OAuthTokenResponse {
    access_token: String,
}

#[derive(Clone)]
pub struct MetaGraphClient {
    http: Client,
    base_url: String,
}

impl MetaGraphClient {
    pub fn new(graph_api_version: String) -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .expect("failed to build reqwest client");

        let version = graph_api_version.trim_start_matches('/');
        let base_url = format!("https://graph.facebook.com/{version}");

        Self { http, base_url }
    }

    fn endpoint(&self, path: &str) -> String {
        let clean = path.trim_start_matches('/');
        format!("{}/{clean}", self.base_url)
    }

    async fn parse_response(&self, resp: reqwest::Response) -> Result<Value, MetaApiError> {
        let status = resp.status();
        let body = resp.text().await?;

        if status.is_success() {
            let parsed: Value =
                serde_json::from_str(&body).unwrap_or_else(|_| json!({ "raw": body }));
            return Ok(parsed);
        }

        if let Ok(err_env) = serde_json::from_str::<GraphErrorEnvelope>(&body) {
            if err_env.error.code == 10 {
                if let Some(scope) = extract_missing_permission(&err_env.error.message) {
                    return Err(MetaApiError::Permission {
                        scope,
                        hint: "Token đang thiếu scope này. Vào portal, xoá liên kết Page rồi bấm 'Kết nối nhanh bằng Facebook (OAuth)' lại để cấp quyền mới.".to_string(),
                    });
                }
            }
            return Err(MetaApiError::Graph {
                code: err_env.error.code,
                error_type: err_env.error.error_type,
                message: err_env.error.message,
            });
        }

        Err(MetaApiError::Unexpected {
            status: status.as_u16(),
            body,
        })
    }

    /// Exchange OAuth authorization code for a long-lived User Access Token.
    pub async fn exchange_oauth_code(
        &self,
        app_id: &str,
        app_secret: &str,
        redirect_uri: &str,
        code: &str,
    ) -> Result<String, MetaApiError> {
        let url = self.endpoint("oauth/access_token");
        let resp = self
            .http
            .get(&url)
            .query(&[
                ("client_id", app_id),
                ("client_secret", app_secret),
                ("redirect_uri", redirect_uri),
                ("code", code),
            ])
            .send()
            .await?;

        let short_val = self.parse_response(resp).await?;
        let short_token: OAuthTokenResponse =
            serde_json::from_value(short_val.clone()).map_err(|_| MetaApiError::Unexpected {
                status: 200,
                body: format!("Missing access_token in OAuth response: {short_val}"),
            })?;

        // Upgrade short-lived user token to long-lived (~60 days) so derived Page tokens don't expire
        let long_resp = self
            .http
            .get(&url)
            .query(&[
                ("grant_type", "fb_exchange_token"),
                ("client_id", app_id),
                ("client_secret", app_secret),
                ("fb_exchange_token", &short_token.access_token),
            ])
            .send()
            .await?;

        if let Ok(long_val) = self.parse_response(long_resp).await {
            if let Ok(long_token) = serde_json::from_value::<OAuthTokenResponse>(long_val) {
                return Ok(long_token.access_token);
            }
        }

        Ok(short_token.access_token)
    }

    /// Fetch all Facebook Pages managed by a User Access Token via /me/accounts.
    pub async fn fetch_managed_pages(
        &self,
        user_access_token: &str,
    ) -> Result<Vec<ManagedPage>, MetaApiError> {
        let url = self.endpoint("me/accounts");
        let resp = self
            .http
            .get(&url)
            .bearer_auth(user_access_token)
            .query(&[("fields", "id,name,access_token"), ("limit", "100")])
            .send()
            .await?;

        let val = self.parse_response(resp).await?;
        let parsed: AccountsResponse =
            serde_json::from_value(val.clone()).map_err(|_| MetaApiError::Unexpected {
                status: 200,
                body: format!("Unexpected /me/accounts payload: {val}"),
            })?;

        Ok(parsed.data)
    }

    /// Fetch basic metadata and follower counts for a Facebook Page.
    pub async fn get_page_info(
        &self,
        access_token: &str,
        page_id: &str,
    ) -> Result<Value, MetaApiError> {
        let url = self.endpoint(page_id);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(access_token)
            .query(&[(
                "fields",
                "id,name,about,category,fan_count,followers_count,link,website,phone",
            )])
            .send()
            .await?;

        self.parse_response(resp).await
    }

    /// List recent posts on the Page feed.
    pub async fn list_posts(
        &self,
        access_token: &str,
        page_id: &str,
        limit: u32,
    ) -> Result<Value, MetaApiError> {
        let url = self.endpoint(&format!("{page_id}/posts"));
        let limit_str = limit.clamp(1, 100).to_string();
        let resp = self
            .http
            .get(&url)
            .bearer_auth(access_token)
            .query(&[
                (
                    "fields",
                    "id,message,created_time,permalink_url,shares,likes.summary(true),comments.summary(true)",
                ),
                ("limit", limit_str.as_str()),
            ])
            .send()
            .await?;

        self.parse_response(resp).await
    }

    /// Publish or schedule a post on the Page feed.
    pub async fn create_post(
        &self,
        access_token: &str,
        page_id: &str,
        message: &str,
        link: Option<&str>,
        published: Option<bool>,
        scheduled_publish_time: Option<i64>,
    ) -> Result<Value, MetaApiError> {
        let url = self.endpoint(&format!("{page_id}/feed"));
        let mut payload = serde_json::Map::new();
        payload.insert("message".to_string(), json!(message));

        if let Some(l) = link.filter(|s| !s.trim().is_empty()) {
            payload.insert("link".to_string(), json!(l));
        }

        if let Some(ts) = scheduled_publish_time {
            payload.insert("published".to_string(), json!(false));
            payload.insert("scheduled_publish_time".to_string(), json!(ts));
        } else if let Some(pub_flag) = published {
            payload.insert("published".to_string(), json!(pub_flag));
        }

        let resp = self
            .http
            .post(&url)
            .bearer_auth(access_token)
            .json(&Value::Object(payload))
            .send()
            .await?;

        self.parse_response(resp).await
    }

    /// List comments on a post or comment object.
    pub async fn list_comments(
        &self,
        access_token: &str,
        object_id: &str,
        limit: u32,
    ) -> Result<Value, MetaApiError> {
        let url = self.endpoint(&format!("{object_id}/comments"));
        let limit_str = limit.clamp(1, 100).to_string();
        let resp = self
            .http
            .get(&url)
            .bearer_auth(access_token)
            .query(&[
                (
                    "fields",
                    "id,from,message,created_time,like_count,comment_count",
                ),
                ("limit", limit_str.as_str()),
            ])
            .send()
            .await?;

        self.parse_response(resp).await
    }

    /// Reply to a specific comment (or post) with a text message.
    pub async fn reply_comment(
        &self,
        access_token: &str,
        object_id: &str,
        message: &str,
    ) -> Result<Value, MetaApiError> {
        let url = self.endpoint(&format!("{object_id}/comments"));
        let resp = self
            .http
            .post(&url)
            .bearer_auth(access_token)
            .json(&json!({ "message": message }))
            .send()
            .await?;

        self.parse_response(resp).await
    }

    /// Delete a post or comment by its Graph API object ID.
    pub async fn delete_object(
        &self,
        access_token: &str,
        object_id: &str,
    ) -> Result<Value, MetaApiError> {
        let url = self.endpoint(object_id);
        let resp = self
            .http
            .delete(&url)
            .bearer_auth(access_token)
            .send()
            .await?;

        self.parse_response(resp).await
    }

    /// Fetch Page Insights metrics.
    pub async fn get_page_insights(
        &self,
        access_token: &str,
        page_id: &str,
        metrics: &str,
        period: &str,
    ) -> Result<Value, MetaApiError> {
        let url = self.endpoint(&format!("{page_id}/insights"));
        let resp = self
            .http
            .get(&url)
            .bearer_auth(access_token)
            .query(&[("metric", metrics), ("period", period)])
            .send()
            .await?;

        self.parse_response(resp).await
    }

    /// Update Page metadata fields (about, description, website, phone).
    pub async fn update_page_info(
        &self,
        access_token: &str,
        page_id: &str,
        about: Option<&str>,
        description: Option<&str>,
        website: Option<&str>,
        phone: Option<&str>,
    ) -> Result<Value, MetaApiError> {
        let url = self.endpoint(page_id);
        let mut payload = serde_json::Map::new();

        if let Some(v) = about {
            payload.insert("about".to_string(), json!(v));
        }
        if let Some(v) = description {
            payload.insert("description".to_string(), json!(v));
        }
        if let Some(v) = website {
            payload.insert("website".to_string(), json!(v));
        }
        if let Some(v) = phone {
            payload.insert("phone".to_string(), json!(v));
        }

        let resp = self
            .http
            .post(&url)
            .bearer_auth(access_token)
            .json(&Value::Object(payload))
            .send()
            .await?;

        self.parse_response(resp).await
    }

    /// Update the Page profile picture from a publicly accessible image URL.
    pub async fn update_page_picture(
        &self,
        access_token: &str,
        page_id: &str,
        picture_url: &str,
    ) -> Result<Value, MetaApiError> {
        let url = self.endpoint(&format!("{page_id}/picture"));
        let resp = self
            .http
            .post(&url)
            .bearer_auth(access_token)
            .json(&json!({ "picture": picture_url }))
            .send()
            .await?;

        self.parse_response(resp).await
    }

    /// Update the Page cover photo in two steps: upload to /{page_id}/photos, then assign cover on /{page_id}.
    pub async fn update_page_cover(
        &self,
        access_token: &str,
        page_id: &str,
        cover_url: &str,
        offset_y: Option<u32>,
        published: Option<bool>,
    ) -> Result<Value, MetaApiError> {
        let photos_url = self.endpoint(&format!("{page_id}/photos"));
        let upload_resp = self
            .http
            .post(&photos_url)
            .bearer_auth(access_token)
            .json(&json!({
                "url": cover_url,
                "published": published.unwrap_or(false),
            }))
            .send()
            .await?;

        let upload_json = self.parse_response(upload_resp).await?;
        let photo_id = upload_json
            .get("id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| MetaApiError::Unexpected {
                status: 200,
                body: format!("Missing photo id in upload response: {upload_json}"),
            })?
            .to_string();

        let page_url = self.endpoint(page_id);
        let mut cover_payload = serde_json::Map::new();
        cover_payload.insert("cover".to_string(), json!(photo_id));
        if let Some(y) = offset_y {
            cover_payload.insert("offset_y".to_string(), json!(y.min(100)));
        }

        let cover_resp = self
            .http
            .post(&page_url)
            .bearer_auth(access_token)
            .json(&Value::Object(cover_payload))
            .send()
            .await?;

        let cover_json = self.parse_response(cover_resp).await?;
        Ok(json!({
            "photo_id": photo_id,
            "cover_update": cover_json,
        }))
    }
}
