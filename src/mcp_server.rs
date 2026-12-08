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
                "Multi-user MCP server for managing Facebook Pages via the Meta Graph API. Call `list_my_pages` to see the user's linked Pages.",
            )
    }
}
