use axum::http::request::Parts;
use rmcp::{
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig},
    schemars,
    service::RequestContext,
    tool, tool_handler, tool_router, ErrorData as McpError, RoleServer, ServerHandler,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    db::Database,
    meta_client::{MetaApiError, MetaGraphClient},
};

#[derive(Clone, Debug)]
pub enum AuthenticatedIdentity {
    User { user_id: i64, username: String },
    FallbackEnv,
}

#[derive(Clone)]
pub struct MetaPageMcpServer {
    client: MetaGraphClient,
    db: Database,
    fallback_meta_token: Option<String>,
    fallback_page_id: Option<String>,
    tool_router: ToolRouter<Self>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PageIdArgs {
    #[schemars(description = "Facebook Page ID. Optional if you have a default Page linked in the Web UI.")]
    pub page_id: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ListPostsArgs {
    #[schemars(description = "Facebook Page ID. Optional if you have a default Page linked.")]
    pub page_id: Option<String>,
    #[schemars(description = "Maximum number of posts to return (1-100, default 10).")]
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CreatePostArgs {
    #[schemars(description = "Facebook Page ID. Optional if you have a default Page linked.")]
    pub page_id: Option<String>,
    #[schemars(description = "Text content of the post.")]
    pub message: String,
    #[schemars(description = "Optional URL link to attach to the post.")]
    pub link: Option<String>,
    #[schemars(description = "Whether to publish immediately (true) or create an unpublished draft (false).")]
    pub published: Option<bool>,
    #[schemars(description = "Optional Unix timestamp (seconds) to schedule the post in the future (10 min to 30 days ahead).")]
    pub scheduled_publish_time: Option<i64>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CreatePhotoPostArgs {
    #[schemars(description = "Facebook Page ID. Optional if you have a default Page linked.")]
    pub page_id: Option<String>,
    #[schemars(description = "Optional caption / text content of the post.")]
    pub message: Option<String>,
    #[schemars(description = "One or more publicly accessible HTTP/HTTPS image URLs to attach to the post (supports single photo or multi-photo post).")]
    pub image_urls: Option<Vec<String>>,
    #[schemars(description = "One or more absolute local image file paths on the server host (optional alternative to image_urls).")]
    pub image_paths: Option<Vec<String>>,
    #[schemars(description = "Whether to publish immediately (true, default) or create an unpublished draft (false).")]
    pub published: Option<bool>,
    #[schemars(description = "Optional Unix timestamp (seconds) to schedule the post in the future (10 min to 30 days ahead).")]
    pub scheduled_publish_time: Option<i64>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct UpdatePostArgs {
    #[schemars(description = "Facebook Page ID owning the post. Optional if you have a default Page linked.")]
    pub page_id: Option<String>,
    #[schemars(description = "Graph API ID of the Page post to update (e.g., 123456789_987654321).")]
    pub post_id: String,
    #[schemars(description = "New full text content (message) for the post.")]
    pub message: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ListAlbumsArgs {
    #[schemars(description = "Facebook Page ID. Optional if you have a default Page linked.")]
    pub page_id: Option<String>,
    #[schemars(description = "Maximum number of albums to return (1-100, default 25).")]
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct UploadPhotoToAlbumArgs {
    #[schemars(description = "Facebook Page ID owning the album. Optional if you have a default Page linked.")]
    pub page_id: Option<String>,
    #[schemars(description = "Facebook Album ID (get this from `list_page_albums`).")]
    pub album_id: String,
    #[schemars(description = "Publicly accessible HTTP/HTTPS URL of the image to upload (JPEG, PNG, etc., < 10 MB).")]
    pub image_url: String,
    #[schemars(description = "Optional caption / description text for the photo.")]
    pub caption: Option<String>,
    #[schemars(description = "Whether to publish immediately to the album (true, default) or upload unpublished (false).")]
    pub published: Option<bool>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PublishVideoArgs {
    #[schemars(description = "Facebook Page ID. Optional if you have a default Page linked.")]
    pub page_id: Option<String>,
    #[schemars(description = "Public HTTPS URL of the video. Use this when the file is hosted (preferred).")]
    pub video_url: Option<String>,
    #[schemars(description = "Absolute path to the video on the server host. Use only if the file is local to the server.")]
    pub video_path: Option<String>,
    #[schemars(description = "Caption / description, supports emoji and hashtags.")]
    pub description: String,
    #[schemars(description = "Optional title shown above the Reel.")]
    pub title: Option<String>,
    #[schemars(description = "PUBLISHED (default), DRAFT (test, not visible) or SCHEDULED.")]
    pub video_state: Option<String>,
    #[schemars(description = "Unix timestamp (seconds), required when video_state=SCHEDULED.")]
    pub scheduled_publish_time: Option<i64>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PublishPageVideoArgs {
    #[schemars(description = "Facebook Page ID. Optional if you have a default Page linked.")]
    pub page_id: Option<String>,
    #[schemars(description = "Public HTTPS URL of the video. Use this when the file is hosted (preferred).")]
    pub video_url: Option<String>,
    #[schemars(description = "Absolute path to the video on the server host. Use only if the file is local to the server.")]
    pub video_path: Option<String>,
    #[schemars(description = "Caption / description of the video post.")]
    pub description: String,
    #[schemars(description = "Optional title of the video (max 255 characters).")]
    pub title: Option<String>,
    #[schemars(description = "Whether to publish immediately (true, default) or create an unpublished/scheduled video (false).")]
    pub published: Option<bool>,
    #[schemars(description = "Optional Unix timestamp (seconds) to schedule the video (10 min to 6 months ahead; requires published=false or omitted).")]
    pub scheduled_publish_time: Option<i64>,
}

enum VideoSource {
    Url(String),
    Local { filename: String, bytes: Vec<u8> },
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ListCommentsArgs {
    #[schemars(description = "Facebook Page ID owning the post (optional; uses your default Page if omitted).")]
    pub page_id: Option<String>,
    #[schemars(description = "Graph API ID of the post or parent comment (e.g., 123456789_987654321).")]
    pub object_id: String,
    #[schemars(description = "Maximum number of comments to return (1-100, default 25).")]
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ReplyCommentArgs {
    #[schemars(description = "Facebook Page ID owning the post (optional; uses your default Page if omitted).")]
    pub page_id: Option<String>,
    #[schemars(description = "Graph API ID of the post or comment to reply to.")]
    pub object_id: String,
    #[schemars(description = "Reply message text.")]
    pub message: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct DeleteObjectArgs {
    #[schemars(description = "Facebook Page ID owning the object (optional; uses your default Page if omitted).")]
    pub page_id: Option<String>,
    #[schemars(description = "Graph API ID of the post or comment to delete.")]
    pub object_id: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PageInsightsArgs {
    #[schemars(description = "Facebook Page ID. Optional if you have a default Page linked.")]
    pub page_id: Option<String>,
    #[schemars(description = "Comma-separated Meta Insights metrics, e.g. 'page_impressions,page_post_engagements,page_views_total'.")]
    pub metrics: String,
    #[schemars(description = "Aggregation period: 'day', 'week', 'days_28', or 'lifetime' (default: 'day').")]
    pub period: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct UpdatePageInfoArgs {
    #[schemars(description = "Facebook Page ID. Optional if you have a default Page linked.")]
    pub page_id: Option<String>,
    #[schemars(description = "Short bio/tagline of the Page. Pass empty string \"\" to clear.")]
    pub about: Option<String>,
    #[schemars(description = "Detailed description / About section of the Page. Pass empty string \"\" to clear.")]
    pub description: Option<String>,
    #[schemars(description = "Website URL linked to the Page. Pass empty string \"\" to clear.")]
    pub website: Option<String>,
    #[schemars(description = "Contact phone number for the Page. Pass empty string \"\" to clear.")]
    pub phone: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct UpdatePagePictureArgs {
    #[schemars(description = "Facebook Page ID. Optional if you have a default Page linked.")]
    pub page_id: Option<String>,
    #[schemars(description = "Publicly accessible HTTP/HTTPS URL of the new profile picture.")]
    pub picture_url: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct IgAccountIdArgs {
    #[schemars(description = "Instagram Business/Creator User ID. Optional if you have a default Instagram account linked.")]
    pub ig_user_id: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ListIgMediaArgs {
    #[schemars(description = "Instagram Business/Creator User ID. Optional if you have a default Instagram account linked.")]
    pub ig_user_id: Option<String>,
    #[schemars(description = "Maximum number of media items to return (1-100, default 10).")]
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CreateIgPostArgs {
    #[schemars(description = "Instagram Business/Creator User ID. Optional if you have a default Instagram account linked.")]
    pub ig_user_id: Option<String>,
    #[schemars(description = "Publicly accessible HTTPS URL of the image to publish (use either image_url or video_url).")]
    pub image_url: Option<String>,
    #[schemars(description = "Publicly accessible HTTPS URL of the video/Reel to publish (use either image_url or video_url).")]
    pub video_url: Option<String>,
    #[schemars(description = "Optional caption for the Instagram post.")]
    pub caption: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ThreadsAccountIdArgs {
    #[schemars(description = "Threads User ID. Optional if you have a default Threads account linked.")]
    pub threads_user_id: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ListThreadsPostsArgs {
    #[schemars(description = "Threads User ID. Optional if you have a default Threads account linked.")]
    pub threads_user_id: Option<String>,
    #[schemars(description = "Maximum number of Threads posts to return (1-100, default 10).")]
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CreateThreadsPostArgs {
    #[schemars(description = "Threads User ID. Optional if you have a default Threads account linked.")]
    pub threads_user_id: Option<String>,
    #[schemars(description = "Text content of the Threads post (max 500 characters). Required for text-only posts; optional caption for image/video posts.")]
    pub text: Option<String>,
    #[schemars(description = "Optional publicly accessible HTTPS URL of an image to attach.")]
    pub image_url: Option<String>,
    #[schemars(description = "Optional publicly accessible HTTPS URL of a video to attach.")]
    pub video_url: Option<String>,
    #[schemars(description = "Optional Threads post ID to reply to.")]
    pub reply_to_id: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct UpdatePageCoverArgs {
    #[schemars(description = "Facebook Page ID. Optional if you have a default Page linked.")]
    pub page_id: Option<String>,
    #[schemars(description = "Publicly accessible HTTP/HTTPS URL of the new cover photo.")]
    pub cover_url: String,
    #[schemars(description = "Vertical crop offset percentage (0-100, optional).")]
    pub offset_y: Option<u32>,
    #[schemars(description = "Whether to also publish the uploaded cover photo to the Page feed (default: false).")]
    pub published: Option<bool>,
}

impl MetaPageMcpServer {
    pub fn new(
        client: MetaGraphClient,
        db: Database,
        fallback_meta_token: Option<String>,
        fallback_page_id: Option<String>,
    ) -> Self {
        Self {
            client,
            db,
            fallback_meta_token,
            fallback_page_id,
            tool_router: Self::tool_router(),
        }
    }

    fn extract_identity(ctx: &RequestContext<RoleServer>) -> Result<AuthenticatedIdentity, CallToolResult> {
        let parts = ctx.extensions.get::<Parts>().ok_or_else(|| {
            CallToolResult::error(vec![ContentBlock::text(
                "Internal error: missing HTTP request parts in MCP context.",
            )])
        })?;

        parts
            .extensions
            .get::<AuthenticatedIdentity>()
            .cloned()
            .ok_or_else(|| {
                CallToolResult::error(vec![ContentBlock::text(
                    "Unauthorized: missing authenticated user identity.",
                )])
            })
    }

    /// Resolve (page_id, page_access_token) for the current authenticated user.
    fn resolve_page_auth(
        &self,
        ctx: &RequestContext<RoleServer>,
        requested_page_id: Option<String>,
    ) -> Result<(String, String), CallToolResult> {
        let identity = Self::extract_identity(ctx)?;
        let clean_requested = requested_page_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        match identity {
            AuthenticatedIdentity::User { user_id, username } => {
                match self
                    .db
                    .resolve_page_credentials(user_id, clean_requested.as_deref())
                {
                    Ok(Some(creds)) => Ok((creds.page_id, creds.page_access_token)),
                    Ok(None) => {
                        let msg = if let Some(pid) = clean_requested {
                            format!(
                                "Page `{pid}` is not linked to user `{username}`. Please link it in the Web UI first."
                            )
                        } else {
                            format!(
                                "No Facebook Page is linked to user `{username}` yet. Open the Web UI to link your Page."
                            )
                        };
                        Err(CallToolResult::error(vec![ContentBlock::text(msg)]))
                    }
                    Err(e) => Err(CallToolResult::error(vec![ContentBlock::text(format!(
                        "Database error resolving Page credentials: {e}"
                    ))])),
                }
            }
            AuthenticatedIdentity::FallbackEnv => {
                let token = self.fallback_meta_token.clone().ok_or_else(|| {
                    CallToolResult::error(vec![ContentBlock::text(
                        "Server fallback META_ACCESS_TOKEN is not configured.",
                    )])
                })?;
                let page_id = clean_requested
                    .or_else(|| self.fallback_page_id.clone())
                    .ok_or_else(|| {
                        CallToolResult::error(vec![ContentBlock::text(
                            "Missing page_id: pass `page_id` or set META_PAGE_ID.",
                        )])
                    })?;
                Ok((page_id, token))
            }
        }
    }

    fn to_tool_result(res: Result<Value, MetaApiError>) -> Result<CallToolResult, McpError> {
        match res {
            Ok(val) => {
                let pretty = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
                Ok(CallToolResult::success(vec![ContentBlock::text(pretty)]))
            }
            Err(err) => Ok(CallToolResult::error(vec![ContentBlock::text(err.to_string())])),
        }
    }

    async fn resolve_video_source(
        video_url: Option<&str>,
        video_path: Option<&str>,
    ) -> Result<VideoSource, CallToolResult> {
        let url = video_url.map(str::trim).filter(|s| !s.is_empty());
        let path = video_path.map(str::trim).filter(|s| !s.is_empty());

        match (url, path) {
            (Some(_), Some(_)) => Err(CallToolResult::error(vec![ContentBlock::text(
                "Error: Provide either `video_url` or `video_path`, not both.",
            )])),
            (None, None) => Err(CallToolResult::error(vec![ContentBlock::text(
                "Error: Must provide either `video_url` or `video_path`.",
            )])),
            (Some(u), None) => Ok(VideoSource::Url(u.to_string())),
            (None, Some(p)) => match tokio::fs::read(p).await {
                Ok(bytes) if bytes.is_empty() => Err(CallToolResult::error(vec![ContentBlock::text(
                    format!("Error: Video file at `{p}` is empty."),
                )])),
                Ok(bytes) => {
                    let filename = std::path::Path::new(p)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("video.mp4")
                        .to_string();
                    Ok(VideoSource::Local { filename, bytes })
                }
                Err(e) => Err(CallToolResult::error(vec![ContentBlock::text(format!(
                    "Error reading local video file `{p}`: {e}"
                ))])),
            },
        }
    }

    async fn poll_video_until_ready(
        &self,
        token: &str,
        video_id: &str,
    ) -> Result<(String, Option<String>), CallToolResult> {
        let mut last_status = "processing".to_string();
        let mut permalink_url: Option<String> = None;

        for _ in 0..30 {
            match self.client.get_video_status(token, video_id).await {
                Ok(status_json) => {
                    if let Some(link) = status_json.get("permalink_url").and_then(|v| v.as_str()) {
                        permalink_url = Some(link.to_string());
                    }
                    if let Some(vs) = status_json
                        .pointer("/status/video_status")
                        .and_then(|v| v.as_str())
                    {
                        last_status = vs.to_string();
                        match vs {
                            "ready" => break,
                            "error" | "upload_failed" | "expired" => {
                                return Err(CallToolResult::error(vec![ContentBlock::text(
                                    format!(
                                        "Facebook video processing failed (video_id={video_id}, status={vs}): {status_json}"
                                    ),
                                )]));
                            }
                            _ => {}
                        }
                    }
                }
                Err(err) => {
                    return Err(CallToolResult::error(vec![ContentBlock::text(
                        err.to_string(),
                    )]));
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }

        Ok((last_status, permalink_url))
    }

    /// Resolve (ig_user_id, access_token) for the current authenticated user.
    fn resolve_instagram_auth(
        &self,
        ctx: &RequestContext<RoleServer>,
        requested_ig_user_id: Option<String>,
    ) -> Result<(String, String), CallToolResult> {
        let identity = Self::extract_identity(ctx)?;
        let clean_requested = requested_ig_user_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        match identity {
            AuthenticatedIdentity::User { user_id, username } => {
                match self
                    .db
                    .resolve_instagram_credentials(user_id, clean_requested.as_deref())
                {
                    Ok(Some(creds)) => Ok((creds.ig_user_id, creds.access_token)),
                    Ok(None) => {
                        let msg = if let Some(ig_id) = clean_requested {
                            format!(
                                "Instagram account `{ig_id}` is not linked to user `{username}`. Link the parent Facebook Page in the Web UI first."
                            )
                        } else {
                            format!(
                                "No Instagram Business/Creator account is linked to user `{username}` yet. Ensure your Instagram account is a Professional account linked to your Facebook Page, then re-link the Page in the Web UI."
                            )
                        };
                        Err(CallToolResult::error(vec![ContentBlock::text(msg)]))
                    }
                    Err(e) => Err(CallToolResult::error(vec![ContentBlock::text(format!(
                        "Database error resolving Instagram credentials: {e}"
                    ))])),
                }
            }
            AuthenticatedIdentity::FallbackEnv => Err(CallToolResult::error(vec![ContentBlock::text(
                "Instagram tools require a per-user Web UI account (not supported with legacy single-tenant fallback).",
            )])),
        }
    }

    /// Resolve (threads_user_id, access_token) for the current authenticated user.
    fn resolve_threads_auth(
        &self,
        ctx: &RequestContext<RoleServer>,
        requested_threads_user_id: Option<String>,
    ) -> Result<(String, String), CallToolResult> {
        let identity = Self::extract_identity(ctx)?;
        let clean_requested = requested_threads_user_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        match identity {
            AuthenticatedIdentity::User { user_id, username } => {
                match self
                    .db
                    .resolve_threads_credentials(user_id, clean_requested.as_deref())
                {
                    Ok(Some(creds)) => Ok((creds.threads_user_id, creds.access_token)),
                    Ok(None) => {
                        let msg = if let Some(tid) = clean_requested {
                            format!(
                                "Threads account `{tid}` is not linked to user `{username}`. Link it in the Web UI first."
                            )
                        } else {
                            format!(
                                "No Threads account is linked to user `{username}` yet. Open the Web UI to connect your Threads account."
                            )
                        };
                        Err(CallToolResult::error(vec![ContentBlock::text(msg)]))
                    }
                    Err(e) => Err(CallToolResult::error(vec![ContentBlock::text(format!(
                        "Database error resolving Threads credentials: {e}"
                    ))])),
                }
            }
            AuthenticatedIdentity::FallbackEnv => Err(CallToolResult::error(vec![ContentBlock::text(
                "Threads tools require a per-user Web UI account (not supported with legacy single-tenant fallback).",
            )])),
        }
    }
}

#[tool_router]
impl MetaPageMcpServer {
    #[tool(description = "List all Facebook Pages linked to your account in the Web UI (returns Page IDs, names, and default status).")]
    async fn list_my_pages(
        &self,
        ctx: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, McpError> {
        let identity = match Self::extract_identity(&ctx) {
            Ok(id) => id,
            Err(err_res) => return Ok(err_res),
        };

        match identity {
            AuthenticatedIdentity::User { user_id, username } => {
                match self.db.list_pages_for_user(user_id) {
                    Ok(pages) => {
                        let out = json!({
                            "username": username,
                            "pages": pages,
                        });
                        Ok(CallToolResult::success(vec![ContentBlock::text(
                            serde_json::to_string_pretty(&out).unwrap_or_else(|_| out.to_string()),
                        )]))
                    }
                    Err(e) => Ok(CallToolResult::error(vec![ContentBlock::text(format!(
                        "Database error: {e}"
                    ))])),
                }
            }
            AuthenticatedIdentity::FallbackEnv => {
                let out = json!({
                    "mode": "fallback_env",
                    "default_page_id": self.fallback_page_id,
                });
                Ok(CallToolResult::success(vec![ContentBlock::text(
                    serde_json::to_string_pretty(&out).unwrap_or_else(|_| out.to_string()),
                )]))
            }
        }
    }

    #[tool(description = "Get Facebook Page metadata including name, about, category, fan count, followers count, and links.")]
    async fn get_page_info(
        &self,
        ctx: RequestContext<RoleServer>,
        Parameters(args): Parameters<PageIdArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (page_id, token) = match self.resolve_page_auth(&ctx, args.page_id) {
            Ok(v) => v,
            Err(err_res) => return Ok(err_res),
        };
        Self::to_tool_result(self.client.get_page_info(&token, &page_id).await)
    }

    #[tool(description = "List recent posts from a Facebook Page feed with likes, comments, and shares summary.")]
    async fn list_page_posts(
        &self,
        ctx: RequestContext<RoleServer>,
        Parameters(args): Parameters<ListPostsArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (page_id, token) = match self.resolve_page_auth(&ctx, args.page_id) {
            Ok(v) => v,
            Err(err_res) => return Ok(err_res),
        };
        let limit = args.limit.unwrap_or(10);
        Self::to_tool_result(self.client.list_posts(&token, &page_id, limit).await)
    }

    #[tool(description = "Publish a new post (or schedule/draft a post) to a Facebook Page feed.")]
    async fn create_page_post(
        &self,
        ctx: RequestContext<RoleServer>,
        Parameters(args): Parameters<CreatePostArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (page_id, token) = match self.resolve_page_auth(&ctx, args.page_id) {
            Ok(v) => v,
            Err(err_res) => return Ok(err_res),
        };
        if args.message.trim().is_empty() {
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                "Error: `message` cannot be empty.",
            )]));
        }
        Self::to_tool_result(
            self.client
                .create_post(
                    &token,
                    &page_id,
                    &args.message,
                    args.link.as_deref(),
                    args.published,
                    args.scheduled_publish_time,
                )
                .await,
        )
    }

    #[tool(description = "Publish a post with one or multiple photos to a Facebook Page feed (from public image_urls or local image_paths; supports drafts and scheduling).")]
    async fn create_page_photo_post(
        &self,
        ctx: RequestContext<RoleServer>,
        Parameters(args): Parameters<CreatePhotoPostArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (page_id, token) = match self.resolve_page_auth(&ctx, args.page_id) {
            Ok(v) => v,
            Err(err_res) => return Ok(err_res),
        };

        let mut sources: Vec<VideoSource> = Vec::new();
        if let Some(urls) = args.image_urls {
            for u in urls {
                let trimmed = u.trim();
                if !trimmed.is_empty() {
                    sources.push(VideoSource::Url(trimmed.to_string()));
                }
            }
        }
        if let Some(paths) = args.image_paths {
            for p in paths {
                let trimmed = p.trim();
                if trimmed.is_empty() {
                    continue;
                }
                match tokio::fs::read(trimmed).await {
                    Ok(bytes) if bytes.is_empty() => {
                        return Ok(CallToolResult::error(vec![ContentBlock::text(format!(
                            "Error: Image file at `{trimmed}` is empty."
                        ))]));
                    }
                    Ok(bytes) => {
                        let filename = std::path::Path::new(trimmed)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("photo.jpg")
                            .to_string();
                        sources.push(VideoSource::Local { filename, bytes });
                    }
                    Err(e) => {
                        return Ok(CallToolResult::error(vec![ContentBlock::text(format!(
                            "Error reading local image file `{trimmed}`: {e}"
                        ))]));
                    }
                }
            }
        }

        if sources.is_empty() {
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                "Error: Provide at least one image in `image_urls` or `image_paths`.",
            )]));
        }

        let message = args
            .message
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        if sources.len() == 1 {
            let single = sources.into_iter().next().unwrap();
            let res = match single {
                VideoSource::Url(url) => {
                    self.client
                        .create_photo_post_from_url(
                            &token,
                            &page_id,
                            &url,
                            message,
                            args.published,
                            args.scheduled_publish_time,
                        )
                        .await
                }
                VideoSource::Local { filename, bytes } => {
                    self.client
                        .create_photo_post_bytes(
                            &token,
                            &page_id,
                            &filename,
                            bytes,
                            message,
                            args.published,
                            args.scheduled_publish_time,
                        )
                        .await
                }
            };
            return Self::to_tool_result(res);
        }

        // Multiple photos: upload each as unpublished first, then attach them to a single /{page_id}/feed post.
        let mut photo_ids: Vec<String> = Vec::with_capacity(sources.len());
        for src in sources {
            let upload_res = match src {
                VideoSource::Url(url) => {
                    self.client
                        .create_photo_post_from_url(&token, &page_id, &url, None, Some(false), None)
                        .await
                }
                VideoSource::Local { filename, bytes } => {
                    self.client
                        .create_photo_post_bytes(
                            &token,
                            &page_id,
                            &filename,
                            bytes,
                            None,
                            Some(false),
                            None,
                        )
                        .await
                }
            };

            let val = match upload_res {
                Ok(v) => v,
                Err(err) => {
                    return Ok(CallToolResult::error(vec![ContentBlock::text(
                        err.to_string(),
                    )]));
                }
            };
            let Some(pid) = val.get("id").and_then(|v| v.as_str()).map(str::to_string) else {
                return Ok(CallToolResult::error(vec![ContentBlock::text(format!(
                    "Unexpected response uploading photo for multi-photo post: {val}"
                ))]));
            };
            photo_ids.push(pid);
        }

        Self::to_tool_result(
            self.client
                .create_multi_photo_post(
                    &token,
                    &page_id,
                    &photo_ids,
                    message,
                    args.published,
                    args.scheduled_publish_time,
                )
                .await,
        )
    }

    #[tool(description = "Update the text message of an existing Facebook Page post (useful for maintaining a pinned table-of-contents / index post).")]
    async fn update_page_post(
        &self,
        ctx: RequestContext<RoleServer>,
        Parameters(args): Parameters<UpdatePostArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (_, token) = match self.resolve_page_auth(&ctx, args.page_id) {
            Ok(v) => v,
            Err(err_res) => return Ok(err_res),
        };
        let post_id = args.post_id.trim();
        if post_id.is_empty() {
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                "Error: `post_id` cannot be empty.",
            )]));
        }
        if args.message.trim().is_empty() {
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                "Error: `message` cannot be empty.",
            )]));
        }
        Self::to_tool_result(
            self.client
                .update_post(&token, post_id, &args.message)
                .await,
        )
    }

    #[tool(description = "List existing photo albums on a Facebook Page (returns album IDs, names, descriptions, photo counts, and links).")]
    async fn list_page_albums(
        &self,
        ctx: RequestContext<RoleServer>,
        Parameters(args): Parameters<ListAlbumsArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (page_id, token) = match self.resolve_page_auth(&ctx, args.page_id) {
            Ok(v) => v,
            Err(err_res) => return Ok(err_res),
        };
        let limit = args.limit.unwrap_or(25);
        Self::to_tool_result(self.client.list_albums(&token, &page_id, limit).await)
    }

    #[tool(description = "Upload a photo from a public URL into an existing Facebook Page album (get album_id from `list_page_albums`).")]
    async fn upload_photo_to_album(
        &self,
        ctx: RequestContext<RoleServer>,
        Parameters(args): Parameters<UploadPhotoToAlbumArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (_, token) = match self.resolve_page_auth(&ctx, args.page_id) {
            Ok(v) => v,
            Err(err_res) => return Ok(err_res),
        };
        let album_id = args.album_id.trim();
        if album_id.is_empty() {
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                "Error: `album_id` cannot be empty.",
            )]));
        }
        let image_url = args.image_url.trim();
        if image_url.is_empty() {
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                "Error: `image_url` cannot be empty.",
            )]));
        }
        Self::to_tool_result(
            self.client
                .upload_photo_to_album(
                    &token,
                    album_id,
                    image_url,
                    args.caption.as_deref(),
                    args.published,
                )
                .await,
        )
    }

    #[tool(description = "Publish a video / Reel (9:16) to a Facebook Page from a public URL or a local path.")]
    async fn publish_page_reel(
        &self,
        ctx: RequestContext<RoleServer>,
        Parameters(args): Parameters<PublishVideoArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (page_id, token) = match self.resolve_page_auth(&ctx, args.page_id) {
            Ok(v) => v,
            Err(err_res) => return Ok(err_res),
        };

        let description = args.description.trim();
        if description.is_empty() {
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                "Error: `description` cannot be empty.",
            )]));
        }

        let state = args
            .video_state
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("PUBLISHED")
            .to_uppercase();

        if !matches!(state.as_str(), "PUBLISHED" | "DRAFT" | "SCHEDULED") {
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                "Error: `video_state` must be one of PUBLISHED, DRAFT, or SCHEDULED.",
            )]));
        }

        if state == "SCHEDULED" && args.scheduled_publish_time.is_none() {
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                "Error: `scheduled_publish_time` (Unix seconds) is required when `video_state` is SCHEDULED.",
            )]));
        }

        let source = match Self::resolve_video_source(
            args.video_url.as_deref(),
            args.video_path.as_deref(),
        )
        .await
        {
            Ok(s) => s,
            Err(err_res) => return Ok(err_res),
        };

        let (video_id, upload_url) = match self.client.start_reel_upload(&token, &page_id).await {
            Ok(v) => v,
            Err(err) => {
                return Ok(CallToolResult::error(vec![ContentBlock::text(
                    err.to_string(),
                )]));
            }
        };

        let upload_res = match source {
            VideoSource::Local { bytes, .. } => {
                self.client
                    .upload_reel_bytes(&token, &upload_url, bytes)
                    .await
            }
            VideoSource::Url(url) => {
                self.client
                    .upload_reel_from_url(&token, &upload_url, &url, None)
                    .await
            }
        };

        if let Err(err) = upload_res {
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                err.to_string(),
            )]));
        }

        let title = args
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        if let Err(err) = self
            .client
            .finish_reel(
                &token,
                &page_id,
                &video_id,
                description,
                title,
                &state,
                args.scheduled_publish_time,
            )
            .await
        {
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                err.to_string(),
            )]));
        }

        if state == "DRAFT" {
            let out = json!({
                "video_id": video_id,
                "state": state,
                "video_status": "draft",
            });
            return Ok(CallToolResult::success(vec![ContentBlock::text(
                serde_json::to_string_pretty(&out).unwrap_or_else(|_| out.to_string()),
            )]));
        }

        let (last_status, permalink_url) = match self.poll_video_until_ready(&token, &video_id).await
        {
            Ok(v) => v,
            Err(err_res) => return Ok(err_res),
        };

        let out = json!({
            "video_id": video_id,
            "state": state,
            "permalink_url": permalink_url,
            "video_status": last_status,
        });
        Ok(CallToolResult::success(vec![ContentBlock::text(
            serde_json::to_string_pretty(&out).unwrap_or_else(|_| out.to_string()),
        )]))
    }

    #[tool(description = "Publish a regular video post (not a Reel) to a Facebook Page feed from a public URL or a local path.")]
    async fn publish_page_video(
        &self,
        ctx: RequestContext<RoleServer>,
        Parameters(args): Parameters<PublishPageVideoArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (page_id, token) = match self.resolve_page_auth(&ctx, args.page_id) {
            Ok(v) => v,
            Err(err_res) => return Ok(err_res),
        };

        let description = args.description.trim();
        if description.is_empty() {
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                "Error: `description` cannot be empty.",
            )]));
        }

        let source = match Self::resolve_video_source(
            args.video_url.as_deref(),
            args.video_path.as_deref(),
        )
        .await
        {
            Ok(s) => s,
            Err(err_res) => return Ok(err_res),
        };

        let title = args
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let effective_published = if args.scheduled_publish_time.is_some() {
            Some(false)
        } else {
            args.published
        };

        let res = match source {
            VideoSource::Url(url) => {
                self.client
                    .publish_video_from_url(
                        &token,
                        &page_id,
                        &url,
                        description,
                        title,
                        effective_published,
                        args.scheduled_publish_time,
                    )
                    .await
            }
            VideoSource::Local { filename, bytes } => {
                self.client
                    .publish_video_bytes(
                        &token,
                        &page_id,
                        &filename,
                        bytes,
                        description,
                        title,
                        effective_published,
                        args.scheduled_publish_time,
                    )
                    .await
            }
        };

        let val = match res {
            Ok(v) => v,
            Err(err) => {
                return Ok(CallToolResult::error(vec![ContentBlock::text(
                    err.to_string(),
                )]));
            }
        };

        let Some(video_id) = val.get("id").and_then(|v| v.as_str()).map(str::to_string) else {
            return Self::to_tool_result(Ok(val));
        };

        if effective_published == Some(false) && args.scheduled_publish_time.is_none() {
            let out = json!({
                "video_id": video_id,
                "published": false,
                "video_status": "draft",
            });
            return Ok(CallToolResult::success(vec![ContentBlock::text(
                serde_json::to_string_pretty(&out).unwrap_or_else(|_| out.to_string()),
            )]));
        }

        let (last_status, permalink_url) = match self.poll_video_until_ready(&token, &video_id).await
        {
            Ok(v) => v,
            Err(err_res) => return Ok(err_res),
        };

        let out = json!({
            "video_id": video_id,
            "published": effective_published.unwrap_or(true),
            "scheduled_publish_time": args.scheduled_publish_time,
            "permalink_url": permalink_url,
            "video_status": last_status,
        });
        Ok(CallToolResult::success(vec![ContentBlock::text(
            serde_json::to_string_pretty(&out).unwrap_or_else(|_| out.to_string()),
        )]))
    }

    #[tool(description = "List comments on a Facebook Page post or parent comment.")]
    async fn list_post_comments(
        &self,
        ctx: RequestContext<RoleServer>,
        Parameters(args): Parameters<ListCommentsArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (_, token) = match self.resolve_page_auth(&ctx, args.page_id) {
            Ok(v) => v,
            Err(err_res) => return Ok(err_res),
        };
        let limit = args.limit.unwrap_or(25);
        Self::to_tool_result(self.client.list_comments(&token, &args.object_id, limit).await)
    }

    #[tool(description = "Reply to a Facebook Page post or comment with a message.")]
    async fn reply_to_comment(
        &self,
        ctx: RequestContext<RoleServer>,
        Parameters(args): Parameters<ReplyCommentArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (_, token) = match self.resolve_page_auth(&ctx, args.page_id) {
            Ok(v) => v,
            Err(err_res) => return Ok(err_res),
        };
        if args.message.trim().is_empty() {
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                "Error: `message` cannot be empty.",
            )]));
        }
        Self::to_tool_result(
            self.client
                .reply_comment(&token, &args.object_id, &args.message)
                .await,
        )
    }

    #[tool(description = "Delete a Facebook Page post or comment by its Graph API object ID.")]
    async fn delete_page_object(
        &self,
        ctx: RequestContext<RoleServer>,
        Parameters(args): Parameters<DeleteObjectArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (_, token) = match self.resolve_page_auth(&ctx, args.page_id) {
            Ok(v) => v,
            Err(err_res) => return Ok(err_res),
        };
        Self::to_tool_result(self.client.delete_object(&token, &args.object_id).await)
    }

    #[tool(description = "Fetch Meta Page Insights analytics metrics (e.g. page_impressions, page_post_engagements) for a given period.")]
    async fn get_page_insights(
        &self,
        ctx: RequestContext<RoleServer>,
        Parameters(args): Parameters<PageInsightsArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (page_id, token) = match self.resolve_page_auth(&ctx, args.page_id) {
            Ok(v) => v,
            Err(err_res) => return Ok(err_res),
        };
        let period = args.period.as_deref().unwrap_or("day");
        Self::to_tool_result(
            self.client
                .get_page_insights(&token, &page_id, &args.metrics, period)
                .await,
        )
    }

    #[tool(description = "Update Facebook Page bio (about), detailed description, website, or phone number.")]
    async fn update_page_info(
        &self,
        ctx: RequestContext<RoleServer>,
        Parameters(args): Parameters<UpdatePageInfoArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (page_id, token) = match self.resolve_page_auth(&ctx, args.page_id) {
            Ok(v) => v,
            Err(err_res) => return Ok(err_res),
        };
        if args.about.is_none()
            && args.description.is_none()
            && args.website.is_none()
            && args.phone.is_none()
        {
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                "Error: provide at least one field to update (`about`, `description`, `website`, or `phone`).",
            )]));
        }
        Self::to_tool_result(
            self.client
                .update_page_info(
                    &token,
                    &page_id,
                    args.about.as_deref(),
                    args.description.as_deref(),
                    args.website.as_deref(),
                    args.phone.as_deref(),
                )
                .await,
        )
    }

    #[tool(description = "Update a Facebook Page profile picture from a publicly accessible image URL.")]
    async fn update_page_picture(
        &self,
        ctx: RequestContext<RoleServer>,
        Parameters(args): Parameters<UpdatePagePictureArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (page_id, token) = match self.resolve_page_auth(&ctx, args.page_id) {
            Ok(v) => v,
            Err(err_res) => return Ok(err_res),
        };
        if args.picture_url.trim().is_empty() {
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                "Error: `picture_url` cannot be empty.",
            )]));
        }
        Self::to_tool_result(
            self.client
                .update_page_picture(&token, &page_id, args.picture_url.trim())
                .await,
        )
    }

    #[tool(description = "Update a Facebook Page cover photo from a publicly accessible image URL (uploads photo then sets cover).")]
    async fn update_page_cover(
        &self,
        ctx: RequestContext<RoleServer>,
        Parameters(args): Parameters<UpdatePageCoverArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (page_id, token) = match self.resolve_page_auth(&ctx, args.page_id) {
            Ok(v) => v,
            Err(err_res) => return Ok(err_res),
        };
        if args.cover_url.trim().is_empty() {
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                "Error: `cover_url` cannot be empty.",
            )]));
        }
        Self::to_tool_result(
            self.client
                .update_page_cover(
                    &token,
                    &page_id,
                    args.cover_url.trim(),
                    args.offset_y,
                    args.published,
                )
                .await,
        )
    }

    // -------------------------------------------------------------------------
    // Instagram Tools
    // -------------------------------------------------------------------------

    #[tool(description = "List all Instagram Business/Creator accounts linked to your account in the Web UI.")]
    async fn list_my_instagram_accounts(
        &self,
        ctx: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, McpError> {
        let identity = match Self::extract_identity(&ctx) {
            Ok(id) => id,
            Err(err_res) => return Ok(err_res),
        };

        let val = match identity {
            AuthenticatedIdentity::User { user_id, .. } => {
                match self.db.list_instagram_accounts_for_user(user_id) {
                    Ok(accounts) => json!({ "instagram_accounts": accounts }),
                    Err(e) => {
                        return Ok(CallToolResult::error(vec![ContentBlock::text(format!(
                            "Database error: {e}"
                        ))]))
                    }
                }
            }
            AuthenticatedIdentity::FallbackEnv => json!({
                "instagram_accounts": [],
                "note": "Instagram accounts are only available with Web UI user accounts."
            }),
        };

        let pretty = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
        Ok(CallToolResult::success(vec![ContentBlock::text(pretty)]))
    }

    #[tool(description = "Get profile details (username, bio, follower/media counts) for a linked Instagram Business/Creator account.")]
    async fn get_instagram_profile(
        &self,
        ctx: RequestContext<RoleServer>,
        Parameters(args): Parameters<IgAccountIdArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (ig_user_id, token) = match self.resolve_instagram_auth(&ctx, args.ig_user_id) {
            Ok(v) => v,
            Err(err_res) => return Ok(err_res),
        };
        Self::to_tool_result(self.client.get_instagram_profile(&token, &ig_user_id).await)
    }

    #[tool(description = "List recent media posts on a linked Instagram Business/Creator account.")]
    async fn list_instagram_media(
        &self,
        ctx: RequestContext<RoleServer>,
        Parameters(args): Parameters<ListIgMediaArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (ig_user_id, token) = match self.resolve_instagram_auth(&ctx, args.ig_user_id) {
            Ok(v) => v,
            Err(err_res) => return Ok(err_res),
        };
        let limit = args.limit.unwrap_or(10);
        Self::to_tool_result(
            self.client
                .list_instagram_media(&token, &ig_user_id, limit)
                .await,
        )
    }

    #[tool(description = "Publish an image or video/Reel post to Instagram (requires a publicly accessible HTTPS image_url or video_url).")]
    async fn create_instagram_post(
        &self,
        ctx: RequestContext<RoleServer>,
        Parameters(args): Parameters<CreateIgPostArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (ig_user_id, token) = match self.resolve_instagram_auth(&ctx, args.ig_user_id) {
            Ok(v) => v,
            Err(err_res) => return Ok(err_res),
        };
        let image_url = args
            .image_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let video_url = args
            .video_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        if image_url.is_none() && video_url.is_none() {
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                "Error: Instagram requires either `image_url` or `video_url` (text-only posts are not supported).",
            )]));
        }
        if image_url.is_some() && video_url.is_some() {
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                "Error: Provide either `image_url` or `video_url`, not both.",
            )]));
        }

        let caption = args
            .caption
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        Self::to_tool_result(
            self.client
                .create_instagram_post(&token, &ig_user_id, image_url, video_url, caption)
                .await,
        )
    }

    // -------------------------------------------------------------------------
    // Threads Tools
    // -------------------------------------------------------------------------

    #[tool(description = "List all Threads accounts linked to your account in the Web UI.")]
    async fn list_my_threads_accounts(
        &self,
        ctx: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, McpError> {
        let identity = match Self::extract_identity(&ctx) {
            Ok(id) => id,
            Err(err_res) => return Ok(err_res),
        };

        let val = match identity {
            AuthenticatedIdentity::User { user_id, .. } => {
                match self.db.list_threads_accounts_for_user(user_id) {
                    Ok(accounts) => json!({ "threads_accounts": accounts }),
                    Err(e) => {
                        return Ok(CallToolResult::error(vec![ContentBlock::text(format!(
                            "Database error: {e}"
                        ))]))
                    }
                }
            }
            AuthenticatedIdentity::FallbackEnv => json!({
                "threads_accounts": [],
                "note": "Threads accounts are only available with Web UI user accounts."
            }),
        };

        let pretty = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
        Ok(CallToolResult::success(vec![ContentBlock::text(pretty)]))
    }

    #[tool(description = "Get profile details for a linked Threads account.")]
    async fn get_threads_profile(
        &self,
        ctx: RequestContext<RoleServer>,
        Parameters(args): Parameters<ThreadsAccountIdArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (threads_user_id, token) = match self.resolve_threads_auth(&ctx, args.threads_user_id) {
            Ok(v) => v,
            Err(err_res) => return Ok(err_res),
        };
        Self::to_tool_result(
            self.client
                .get_threads_profile(&token, &threads_user_id)
                .await,
        )
    }

    #[tool(description = "List recent Threads posts for a linked Threads account.")]
    async fn list_threads_posts(
        &self,
        ctx: RequestContext<RoleServer>,
        Parameters(args): Parameters<ListThreadsPostsArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (threads_user_id, token) = match self.resolve_threads_auth(&ctx, args.threads_user_id) {
            Ok(v) => v,
            Err(err_res) => return Ok(err_res),
        };
        let limit = args.limit.unwrap_or(10);
        Self::to_tool_result(
            self.client
                .list_threads_posts(&token, &threads_user_id, limit)
                .await,
        )
    }

    #[tool(description = "Publish a text, image, or video post to Threads (and optionally reply to an existing Threads post).")]
    async fn create_threads_post(
        &self,
        ctx: RequestContext<RoleServer>,
        Parameters(args): Parameters<CreateThreadsPostArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (threads_user_id, token) = match self.resolve_threads_auth(&ctx, args.threads_user_id) {
            Ok(v) => v,
            Err(err_res) => return Ok(err_res),
        };
        let text = args
            .text
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let image_url = args
            .image_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let video_url = args
            .video_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let reply_to_id = args
            .reply_to_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        if text.is_none() && image_url.is_none() && video_url.is_none() {
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                "Error: Provide at least `text`, `image_url`, or `video_url`.",
            )]));
        }
        if image_url.is_some() && video_url.is_some() {
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                "Error: Provide either `image_url` or `video_url`, not both.",
            )]));
        }

        Self::to_tool_result(
            self.client
                .create_threads_post(
                    &token,
                    &threads_user_id,
                    text,
                    image_url,
                    video_url,
                    reply_to_id,
                )
                .await,
        )
    }
}

#[tool_handler]
impl ServerHandler for MetaPageMcpServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "meta-page-mcp",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(
                "Multi-user MCP server for managing Facebook Pages, Instagram Business/Creator accounts, and Threads accounts via Meta APIs. Call `list_my_pages`, `list_my_instagram_accounts`, or `list_my_threads_accounts` to see linked accounts.",
            )
    }
}
