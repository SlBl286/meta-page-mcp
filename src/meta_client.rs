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
    #[serde(default)]
    expires_in: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LinkedIgInfo {
    pub id: String,
    #[serde(default)]
    pub username: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ThreadsTokenInfo {
    pub access_token: String,
    pub expires_in: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ThreadsProfile {
    pub id: String,
    pub username: String,
    #[serde(default)]
    pub name: Option<String>,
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

    /// Update the text message of an existing Facebook Page post.
    pub async fn update_post(
        &self,
        access_token: &str,
        post_id: &str,
        message: &str,
    ) -> Result<Value, MetaApiError> {
        let url = self.endpoint(post_id);
        let resp = self
            .http
            .post(&url)
            .bearer_auth(access_token)
            .json(&json!({ "message": message }))
            .send()
            .await?;

        self.parse_response(resp).await
    }

    /// List photo albums belonging to a Facebook Page.
    pub async fn list_albums(
        &self,
        access_token: &str,
        page_id: &str,
        limit: u32,
    ) -> Result<Value, MetaApiError> {
        let url = self.endpoint(&format!("{page_id}/albums"));
        let limit_str = limit.clamp(1, 100).to_string();
        let resp = self
            .http
            .get(&url)
            .bearer_auth(access_token)
            .query(&[
                (
                    "fields",
                    "id,name,description,count,link,created_time,updated_time",
                ),
                ("limit", limit_str.as_str()),
            ])
            .send()
            .await?;

        self.parse_response(resp).await
    }

    /// Upload a photo from a public URL into an existing Facebook Page album.
    pub async fn upload_photo_to_album(
        &self,
        access_token: &str,
        album_id: &str,
        image_url: &str,
        caption: Option<&str>,
        published: Option<bool>,
    ) -> Result<Value, MetaApiError> {
        let url = self.endpoint(&format!("{album_id}/photos"));
        let mut payload = serde_json::Map::new();
        payload.insert("url".to_string(), json!(image_url));
        if let Some(cap) = caption.filter(|s| !s.trim().is_empty()) {
            payload.insert("caption".to_string(), json!(cap));
        }
        if let Some(pub_flag) = published {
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

    /// Publish a single photo post directly to `/{page_id}/photos` from a public URL.
    pub async fn create_photo_post_from_url(
        &self,
        access_token: &str,
        page_id: &str,
        image_url: &str,
        message: Option<&str>,
        published: Option<bool>,
        scheduled_publish_time: Option<i64>,
    ) -> Result<Value, MetaApiError> {
        let url = self.endpoint(&format!("{page_id}/photos"));
        let mut payload = serde_json::Map::new();
        payload.insert("url".to_string(), json!(image_url));
        if let Some(msg) = message.filter(|s| !s.trim().is_empty()) {
            payload.insert("message".to_string(), json!(msg));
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

    /// Publish a single photo post directly to `/{page_id}/photos` from raw image bytes.
    #[allow(clippy::too_many_arguments)]
    pub async fn create_photo_post_bytes(
        &self,
        access_token: &str,
        page_id: &str,
        filename: &str,
        bytes: Vec<u8>,
        message: Option<&str>,
        published: Option<bool>,
        scheduled_publish_time: Option<i64>,
    ) -> Result<Value, MetaApiError> {
        let url = self.endpoint(&format!("{page_id}/photos"));
        let file_part = reqwest::multipart::Part::bytes(bytes).file_name(filename.to_string());
        let mut form = reqwest::multipart::Form::new().part("source", file_part);

        if let Some(msg) = message.filter(|s| !s.trim().is_empty()) {
            form = form.text("message", msg.to_string());
        }
        if let Some(ts) = scheduled_publish_time {
            form = form
                .text("published", "false")
                .text("scheduled_publish_time", ts.to_string());
        } else if let Some(pub_flag) = published {
            form = form.text("published", pub_flag.to_string());
        }

        let resp = self
            .http
            .post(&url)
            .timeout(Duration::from_secs(120))
            .bearer_auth(access_token)
            .multipart(form)
            .send()
            .await?;

        self.parse_response(resp).await
    }

    /// Publish a multi-photo post to `/{page_id}/feed` attaching previously uploaded unpublished photo IDs.
    pub async fn create_multi_photo_post(
        &self,
        access_token: &str,
        page_id: &str,
        photo_ids: &[String],
        message: Option<&str>,
        published: Option<bool>,
        scheduled_publish_time: Option<i64>,
    ) -> Result<Value, MetaApiError> {
        let url = self.endpoint(&format!("{page_id}/feed"));
        let mut payload = serde_json::Map::new();
        let attached: Vec<Value> = photo_ids
            .iter()
            .map(|id| json!({ "media_fbid": id }))
            .collect();
        payload.insert("attached_media".to_string(), Value::Array(attached));

        if let Some(msg) = message.filter(|s| !s.trim().is_empty()) {
            payload.insert("message".to_string(), json!(msg));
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

        let post_json = self.parse_response(resp).await?;
        Ok(json!({
            "id": post_json.get("id").cloned().unwrap_or(Value::Null),
            "attached_photo_ids": photo_ids,
            "post": post_json,
        }))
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

    // -------------------------------------------------------------------------
    // Instagram Graph API (via Facebook Page Access Token)
    // -------------------------------------------------------------------------

    /// Discover the Instagram Business/Creator account linked to a Facebook Page, if any.
    pub async fn get_linked_instagram_account(
        &self,
        page_access_token: &str,
        page_id: &str,
    ) -> Result<Option<LinkedIgInfo>, MetaApiError> {
        let url = self.endpoint(page_id);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(page_access_token)
            .query(&[("fields", "instagram_business_account{id,username}")])
            .send()
            .await?;

        let val = self.parse_response(resp).await?;
        let Some(ig_val) = val.get("instagram_business_account") else {
            return Ok(None);
        };
        if ig_val.is_null() {
            return Ok(None);
        }
        let info: LinkedIgInfo =
            serde_json::from_value(ig_val.clone()).map_err(|_| MetaApiError::Unexpected {
                status: 200,
                body: format!("Unexpected instagram_business_account payload: {val}"),
            })?;
        Ok(Some(info))
    }

    /// Fetch profile details for a linked Instagram Business/Creator account.
    pub async fn get_instagram_profile(
        &self,
        access_token: &str,
        ig_user_id: &str,
    ) -> Result<Value, MetaApiError> {
        let url = self.endpoint(ig_user_id);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(access_token)
            .query(&[(
                "fields",
                "id,username,name,biography,followers_count,follows_count,media_count,profile_picture_url",
            )])
            .send()
            .await?;

        self.parse_response(resp).await
    }

    /// List recent media posts on an Instagram Business/Creator account.
    pub async fn list_instagram_media(
        &self,
        access_token: &str,
        ig_user_id: &str,
        limit: u32,
    ) -> Result<Value, MetaApiError> {
        let url = self.endpoint(&format!("{ig_user_id}/media"));
        let limit_str = limit.clamp(1, 100).to_string();
        let resp = self
            .http
            .get(&url)
            .bearer_auth(access_token)
            .query(&[
                (
                    "fields",
                    "id,caption,media_type,media_url,permalink,timestamp,like_count,comments_count",
                ),
                ("limit", limit_str.as_str()),
            ])
            .send()
            .await?;

        self.parse_response(resp).await
    }

    /// Publish an image or video/reel post to Instagram in two steps:
    /// 1) POST /{ig_user_id}/media (create container)
    /// 2) POST /{ig_user_id}/media_publish (publish container)
    pub async fn create_instagram_post(
        &self,
        access_token: &str,
        ig_user_id: &str,
        image_url: Option<&str>,
        video_url: Option<&str>,
        caption: Option<&str>,
    ) -> Result<Value, MetaApiError> {
        let mut params: Vec<(&str, &str)> = Vec::new();
        let is_video = video_url.is_some();
        if let Some(v) = video_url {
            params.push(("media_type", "REELS"));
            params.push(("video_url", v));
        } else if let Some(img) = image_url {
            params.push(("image_url", img));
        } else {
            return Err(MetaApiError::Unexpected {
                status: 400,
                body: "Instagram requires either image_url or video_url (text-only posts are not supported by Instagram API).".to_string(),
            });
        }
        if let Some(c) = caption {
            params.push(("caption", c));
        }

        let create_url = self.endpoint(&format!("{ig_user_id}/media"));
        let create_resp = self
            .http
            .post(&create_url)
            .bearer_auth(access_token)
            .form(&params)
            .send()
            .await?;

        let create_json = self.parse_response(create_resp).await?;
        let creation_id = create_json
            .get("id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| MetaApiError::Unexpected {
                status: 200,
                body: format!("Missing container id in Instagram /media response: {create_json}"),
            })?
            .to_string();

        // Videos/Reels are processed asynchronously by Meta; poll container status before publishing.
        let max_polls = if is_video { 15 } else { 3 };
        let status_url = self.endpoint(&creation_id);
        for _ in 0..max_polls {
            let status_resp = self
                .http
                .get(&status_url)
                .bearer_auth(access_token)
                .query(&[("fields", "status_code,status")])
                .send()
                .await?;
            if let Ok(status_json) = self.parse_response(status_resp).await {
                match status_json.get("status_code").and_then(|v| v.as_str()) {
                    Some("FINISHED") | Some("PUBLISHED") | None => break,
                    Some("ERROR") | Some("EXPIRED") => {
                        return Err(MetaApiError::Unexpected {
                            status: 400,
                            body: format!("Instagram media container failed: {status_json}"),
                        });
                    }
                    Some(_) => {
                        tokio::time::sleep(Duration::from_secs(2)).await;
                    }
                }
            } else {
                break;
            }
        }

        let publish_url = self.endpoint(&format!("{ig_user_id}/media_publish"));
        let publish_resp = self
            .http
            .post(&publish_url)
            .bearer_auth(access_token)
            .form(&[("creation_id", creation_id.as_str())])
            .send()
            .await?;

        let publish_json = self.parse_response(publish_resp).await?;
        Ok(json!({
            "id": publish_json.get("id").cloned().unwrap_or(Value::Null),
            "creation_id": creation_id,
            "publish": publish_json,
        }))
    }

    // -------------------------------------------------------------------------
    // Threads API (https://graph.threads.net)
    // -------------------------------------------------------------------------

    fn threads_endpoint(&self, path: &str) -> String {
        let clean = path.trim_start_matches('/');
        format!("https://graph.threads.net/v1.0/{clean}")
    }

    /// Exchange a Threads OAuth authorization code for a long-lived Threads User Access Token (~60 days).
    pub async fn exchange_threads_oauth_code(
        &self,
        app_id: &str,
        app_secret: &str,
        redirect_uri: &str,
        code: &str,
    ) -> Result<ThreadsTokenInfo, MetaApiError> {
        let resp = self
            .http
            .post("https://graph.threads.net/oauth/access_token")
            .form(&[
                ("client_id", app_id),
                ("client_secret", app_secret),
                ("grant_type", "authorization_code"),
                ("redirect_uri", redirect_uri),
                ("code", code),
            ])
            .send()
            .await?;

        let short_val = self.parse_response(resp).await?;
        let short_token: OAuthTokenResponse =
            serde_json::from_value(short_val.clone()).map_err(|_| MetaApiError::Unexpected {
                status: 200,
                body: format!("Missing access_token in Threads OAuth response: {short_val}"),
            })?;

        let long_resp = self
            .http
            .get("https://graph.threads.net/access_token")
            .query(&[
                ("grant_type", "th_exchange_token"),
                ("client_secret", app_secret),
                ("access_token", short_token.access_token.as_str()),
            ])
            .send()
            .await?;

        if let Ok(long_val) = self.parse_response(long_resp).await {
            if let Ok(long_token) = serde_json::from_value::<OAuthTokenResponse>(long_val) {
                return Ok(ThreadsTokenInfo {
                    access_token: long_token.access_token,
                    expires_in: long_token.expires_in,
                });
            }
        }

        Ok(ThreadsTokenInfo {
            access_token: short_token.access_token,
            expires_in: short_token.expires_in,
        })
    }

    /// Fetch the authenticated Threads user's basic profile (/me).
    pub async fn get_threads_me(&self, access_token: &str) -> Result<ThreadsProfile, MetaApiError> {
        let url = self.threads_endpoint("me");
        let resp = self
            .http
            .get(&url)
            .bearer_auth(access_token)
            .query(&[("fields", "id,username,name")])
            .send()
            .await?;

        let val = self.parse_response(resp).await?;
        serde_json::from_value(val.clone()).map_err(|_| MetaApiError::Unexpected {
            status: 200,
            body: format!("Unexpected Threads /me payload: {val}"),
        })
    }

    /// Fetch profile details for a Threads account.
    pub async fn get_threads_profile(
        &self,
        access_token: &str,
        threads_user_id: &str,
    ) -> Result<Value, MetaApiError> {
        let url = self.threads_endpoint(threads_user_id);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(access_token)
            .query(&[(
                "fields",
                "id,username,name,threads_profile_picture_url,threads_biography",
            )])
            .send()
            .await?;

        self.parse_response(resp).await
    }

    /// List recent Threads posts for a Threads user.
    pub async fn list_threads_posts(
        &self,
        access_token: &str,
        threads_user_id: &str,
        limit: u32,
    ) -> Result<Value, MetaApiError> {
        let url = self.threads_endpoint(&format!("{threads_user_id}/threads"));
        let limit_str = limit.clamp(1, 100).to_string();
        let resp = self
            .http
            .get(&url)
            .bearer_auth(access_token)
            .query(&[
                (
                    "fields",
                    "id,media_product_type,media_type,media_url,permalink,username,text,timestamp,shortcode,is_quote_post",
                ),
                ("limit", limit_str.as_str()),
            ])
            .send()
            .await?;

        self.parse_response(resp).await
    }

    /// Publish a post to Threads in two steps:
    /// 1) POST /{threads_user_id}/threads (create container)
    /// 2) POST /{threads_user_id}/threads_publish (publish container)
    pub async fn create_threads_post(
        &self,
        access_token: &str,
        threads_user_id: &str,
        text: Option<&str>,
        image_url: Option<&str>,
        video_url: Option<&str>,
        reply_to_id: Option<&str>,
    ) -> Result<Value, MetaApiError> {
        let media_type = if video_url.is_some() {
            "VIDEO"
        } else if image_url.is_some() {
            "IMAGE"
        } else {
            "TEXT"
        };

        let mut params: Vec<(&str, &str)> = vec![("media_type", media_type)];
        if let Some(t) = text {
            params.push(("text", t));
        }
        if let Some(img) = image_url {
            params.push(("image_url", img));
        }
        if let Some(vid) = video_url {
            params.push(("video_url", vid));
        }
        if let Some(reply_id) = reply_to_id {
            params.push(("reply_to_id", reply_id));
        }

        let create_url = self.threads_endpoint(&format!("{threads_user_id}/threads"));
        let create_resp = self
            .http
            .post(&create_url)
            .bearer_auth(access_token)
            .form(&params)
            .send()
            .await?;

        let create_json = self.parse_response(create_resp).await?;
        let creation_id = create_json
            .get("id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| MetaApiError::Unexpected {
                status: 200,
                body: format!("Missing container id in Threads create response: {create_json}"),
            })?
            .to_string();

        if media_type != "TEXT" {
            let status_url = self.threads_endpoint(&creation_id);
            for _ in 0..15 {
                let status_resp = self
                    .http
                    .get(&status_url)
                    .bearer_auth(access_token)
                    .query(&[("fields", "status,error_message")])
                    .send()
                    .await?;
                if let Ok(status_json) = self.parse_response(status_resp).await {
                    match status_json.get("status").and_then(|v| v.as_str()) {
                        Some("FINISHED") | Some("PUBLISHED") | None => break,
                        Some("ERROR") | Some("EXPIRED") => {
                            return Err(MetaApiError::Unexpected {
                                status: 400,
                                body: format!("Threads media container failed: {status_json}"),
                            });
                        }
                        Some(_) => {
                            tokio::time::sleep(Duration::from_secs(2)).await;
                        }
                    }
                } else {
                    break;
                }
            }
        }

        let publish_url = self.threads_endpoint(&format!("{threads_user_id}/threads_publish"));
        let publish_resp = self
            .http
            .post(&publish_url)
            .bearer_auth(access_token)
            .form(&[("creation_id", creation_id.as_str())])
            .send()
            .await?;

        let publish_json = self.parse_response(publish_resp).await?;
        Ok(json!({
            "id": publish_json.get("id").cloned().unwrap_or(Value::Null),
            "creation_id": creation_id,
            "publish": publish_json,
        }))
    }

    // -------------------------------------------------------------------------
    // Facebook Page Reels Publishing (4-step upload flow)
    // -------------------------------------------------------------------------

    /// Step 1: start a Facebook Page Reel upload session. Returns `(video_id, upload_url)`.
    pub async fn start_reel_upload(
        &self,
        token: &str,
        page_id: &str,
    ) -> Result<(String, String), MetaApiError> {
        let url = self.endpoint(&format!("{page_id}/video_reels"));
        let resp = self
            .http
            .post(&url)
            .bearer_auth(token)
            .json(&json!({ "upload_phase": "start" }))
            .send()
            .await?;

        let val = self.parse_response(resp).await?;
        let video_id = val
            .get("video_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| MetaApiError::Unexpected {
                status: 200,
                body: format!("Missing video_id in start_reel_upload response: {val}"),
            })?
            .to_string();
        let upload_url = val
            .get("upload_url")
            .and_then(|v| v.as_str())
            .ok_or_else(|| MetaApiError::Unexpected {
                status: 200,
                body: format!("Missing upload_url in start_reel_upload response: {val}"),
            })?
            .to_string();

        Ok((video_id, upload_url))
    }

    /// Step 2 (binary): upload raw video bytes directly to `upload_url` with `Authorization: OAuth`.
    pub async fn upload_reel_bytes(
        &self,
        token: &str,
        upload_url: &str,
        bytes: Vec<u8>,
    ) -> Result<Value, MetaApiError> {
        let target_url = normalize_upload_url(upload_url);
        let file_size = bytes.len().to_string();
        let resp = self
            .http
            .post(&target_url)
            .timeout(Duration::from_secs(600))
            .header(reqwest::header::AUTHORIZATION, format!("OAuth {token}"))
            .header("offset", "0")
            .header("file_size", file_size)
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .body(bytes)
            .send()
            .await?;

        self.parse_response(resp).await
    }

    /// Step 2 (URL): instruct Meta's rupload endpoint to fetch the video from a public HTTPS URL.
    pub async fn upload_reel_from_url(
        &self,
        token: &str,
        upload_url: &str,
        file_url: &str,
        file_size: Option<u64>,
    ) -> Result<Value, MetaApiError> {
        let target_url = normalize_upload_url(upload_url);
        let mut req = self
            .http
            .post(&target_url)
            .timeout(Duration::from_secs(600))
            .header(reqwest::header::AUTHORIZATION, format!("OAuth {token}"))
            .header("file_url", file_url);

        if let Some(size) = file_size {
            req = req
                .header("offset", "0")
                .header("file_size", size.to_string());
        }

        let resp = req.send().await?;
        self.parse_response(resp).await
    }

    /// Step 3: finish and publish/draft/schedule the uploaded Reel.
    pub async fn finish_reel(
        &self,
        token: &str,
        page_id: &str,
        video_id: &str,
        description: &str,
        title: Option<&str>,
        video_state: &str,
        scheduled_publish_time: Option<i64>,
    ) -> Result<Value, MetaApiError> {
        let url = self.endpoint(&format!("{page_id}/video_reels"));
        let mut payload = serde_json::Map::new();
        payload.insert("video_id".to_string(), json!(video_id));
        payload.insert("upload_phase".to_string(), json!("finish"));
        payload.insert("video_state".to_string(), json!(video_state));
        payload.insert("description".to_string(), json!(description));
        if let Some(t) = title {
            payload.insert("title".to_string(), json!(t));
        }
        if let Some(ts) = scheduled_publish_time {
            payload.insert("scheduled_publish_time".to_string(), json!(ts));
        }

        let resp = self
            .http
            .post(&url)
            .bearer_auth(token)
            .json(&Value::Object(payload))
            .send()
            .await?;

        self.parse_response(resp).await
    }

    /// Step 4: check video processing status and permalink_url.
    pub async fn get_video_status(
        &self,
        token: &str,
        video_id: &str,
    ) -> Result<Value, MetaApiError> {
        let url = self.endpoint(video_id);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(token)
            .query(&[("fields", "status,permalink_url")])
            .send()
            .await?;

        self.parse_response(resp).await
    }

    // -------------------------------------------------------------------------
    // Facebook Page Regular Video Publishing (POST /{page_id}/videos)
    // -------------------------------------------------------------------------

    /// Publish a regular Facebook Page video from a public HTTPS URL (`file_url`).
    pub async fn publish_video_from_url(
        &self,
        token: &str,
        page_id: &str,
        file_url: &str,
        description: &str,
        title: Option<&str>,
        published: Option<bool>,
        scheduled_publish_time: Option<i64>,
    ) -> Result<Value, MetaApiError> {
        let url = self.endpoint(&format!("{page_id}/videos"));
        let mut payload = serde_json::Map::new();
        payload.insert("file_url".to_string(), json!(file_url));
        payload.insert("description".to_string(), json!(description));
        if let Some(t) = title {
            payload.insert("title".to_string(), json!(t));
        }
        if let Some(pub_flag) = published {
            payload.insert("published".to_string(), json!(pub_flag));
        }
        if let Some(ts) = scheduled_publish_time {
            payload.insert("scheduled_publish_time".to_string(), json!(ts));
        }

        let resp = self
            .http
            .post(&url)
            .timeout(Duration::from_secs(600))
            .bearer_auth(token)
            .json(&Value::Object(payload))
            .send()
            .await?;

        self.parse_response(resp).await
    }

    /// Publish a regular Facebook Page video from raw bytes using multipart `source`.
    #[allow(clippy::too_many_arguments)]
    pub async fn publish_video_bytes(
        &self,
        token: &str,
        page_id: &str,
        filename: &str,
        bytes: Vec<u8>,
        description: &str,
        title: Option<&str>,
        published: Option<bool>,
        scheduled_publish_time: Option<i64>,
    ) -> Result<Value, MetaApiError> {
        let url = self.endpoint(&format!("{page_id}/videos"));
        let file_part = reqwest::multipart::Part::bytes(bytes)
            .file_name(filename.to_string())
            .mime_str("video/mp4")
            .map_err(|e| MetaApiError::Unexpected {
                status: 400,
                body: format!("Invalid mime type for video upload: {e}"),
            })?;

        let mut form = reqwest::multipart::Form::new()
            .part("source", file_part)
            .text("description", description.to_string());

        if let Some(t) = title {
            form = form.text("title", t.to_string());
        }
        if let Some(pub_flag) = published {
            form = form.text("published", pub_flag.to_string());
        }
        if let Some(ts) = scheduled_publish_time {
            form = form.text("scheduled_publish_time", ts.to_string());
        }

        let resp = self
            .http
            .post(&url)
            .timeout(Duration::from_secs(600))
            .bearer_auth(token)
            .multipart(form)
            .send()
            .await?;

        self.parse_response(resp).await
    }
}

/// Normalize the `upload_url` returned by Meta's `video_reels` start phase.
pub fn normalize_upload_url(upload_url: &str) -> String {
    let trimmed = upload_url.trim();
    if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        trimmed.to_string()
    } else {
        format!("https://{}", trimmed.trim_start_matches('/'))
    }
}

#[cfg(test)]
mod tests {
    use super::normalize_upload_url;

    #[test]
    fn test_normalize_upload_url() {
        assert_eq!(
            normalize_upload_url("https://rupload.facebook.com/video-upload/v21.0/123"),
            "https://rupload.facebook.com/video-upload/v21.0/123"
        );
        assert_eq!(
            normalize_upload_url("rupload.facebook.com/video-upload/123"),
            "https://rupload.facebook.com/video-upload/123"
        );
        assert_eq!(
            normalize_upload_url("rupload.facebook.com/video-upload/v27.0/987654321"),
            "https://rupload.facebook.com/video-upload/v27.0/987654321"
        );
        assert_eq!(
            normalize_upload_url("  /rupload.facebook.com/video-upload/123  "),
            "https://rupload.facebook.com/video-upload/123"
        );
    }
}
