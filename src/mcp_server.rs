use rmcp::{
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, Content, Implementation, ServerCapabilities, ServerInfo},
    schemars, tool, tool_handler, tool_router,
    ErrorData as McpError, ServerHandler,
};
use serde::Deserialize;
use serde_json::Value;

use crate::meta_client::{MetaApiError, MetaGraphClient};

#[derive(Clone)]
pub struct MetaPageMcpServer {
    client: MetaGraphClient,
    default_page_id: Option<String>,
    tool_router: ToolRouter<Self>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PageIdArgs {
    #[schemars(description = "Facebook Page ID. Optional if META_PAGE_ID is configured on the server.")]
    pub page_id: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ListPostsArgs {
    #[schemars(description = "Facebook Page ID. Optional if META_PAGE_ID is configured on the server.")]
    pub page_id: Option<String>,
    #[schemars(description = "Maximum number of posts to return (1-100, default 10).")]
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CreatePostArgs {
    #[schemars(description = "Facebook Page ID. Optional if META_PAGE_ID is configured on the server.")]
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
    #[schemars(description = "Graph API ID of the post or parent comment (e.g., 123456789_987654321).")]
    pub object_id: String,
    #[schemars(description = "Maximum number of comments to return (1-100, default 25).")]
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ReplyCommentArgs {
    #[schemars(description = "Graph API ID of the post or comment to reply to.")]
    pub object_id: String,
    #[schemars(description = "Reply message text.")]
    pub message: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct DeleteObjectArgs {
    #[schemars(description = "Graph API ID of the post or comment to delete.")]
    pub object_id: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PageInsightsArgs {
    #[schemars(description = "Facebook Page ID. Optional if META_PAGE_ID is configured on the server.")]
    pub page_id: Option<String>,
    #[schemars(description = "Comma-separated Meta Insights metrics, e.g. 'page_impressions,page_post_engagements,page_views_total'.")]
    pub metrics: String,
    #[schemars(description = "Aggregation period: 'day', 'week', 'days_28', or 'lifetime' (default: 'day').")]
    pub period: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct UpdatePageInfoArgs {
    #[schemars(description = "Facebook Page ID. Optional if META_PAGE_ID is configured on the server.")]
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
    #[schemars(description = "Facebook Page ID. Optional if META_PAGE_ID is configured on the server.")]
    pub page_id: Option<String>,
    #[schemars(description = "Publicly accessible HTTP/HTTPS URL of the new profile picture.")]
    pub picture_url: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct UpdatePageCoverArgs {
    #[schemars(description = "Facebook Page ID. Optional if META_PAGE_ID is configured on the server.")]
    pub page_id: Option<String>,
    #[schemars(description = "Publicly accessible HTTP/HTTPS URL of the new cover photo.")]
    pub cover_url: String,
    #[schemars(description = "Vertical crop offset percentage (0-100, optional).")]
    pub offset_y: Option<u32>,
    #[schemars(description = "Whether to also publish the uploaded cover photo to the Page feed (default: false).")]
    pub published: Option<bool>,
}

impl MetaPageMcpServer {
    pub fn new(client: MetaGraphClient, default_page_id: Option<String>) -> Self {
        Self {
            client,
            default_page_id,
            tool_router: Self::tool_router(),
        }
    }

    fn resolve_page_id(&self, provided: Option<String>) -> Result<String, CallToolResult> {
        if let Some(id) = provided.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            return Ok(id);
        }
        if let Some(default_id) = &self.default_page_id {
            return Ok(default_id.clone());
        }
        Err(CallToolResult::error(vec![Content::text(
            "Missing page_id: pass `page_id` in the tool arguments or set `META_PAGE_ID` in the server environment.",
        )]))
    }

    fn to_tool_result(res: Result<Value, MetaApiError>) -> Result<CallToolResult, McpError> {
        match res {
            Ok(val) => {
                let pretty = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
                Ok(CallToolResult::success(vec![Content::text(pretty)]))
            }
            Err(err) => Ok(CallToolResult::error(vec![Content::text(err.to_string())])),
        }
    }
}

#[tool_router]
impl MetaPageMcpServer {
    #[tool(description = "Get Facebook Page metadata including name, about, category, fan count, followers count, and links.")]
    async fn get_page_info(
        &self,
        Parameters(args): Parameters<PageIdArgs>,
    ) -> Result<CallToolResult, McpError> {
        let page_id = match self.resolve_page_id(args.page_id) {
            Ok(id) => id,
            Err(err_res) => return Ok(err_res),
        };
        Self::to_tool_result(self.client.get_page_info(&page_id).await)
    }

    #[tool(description = "List recent posts from a Facebook Page feed with likes, comments, and shares summary.")]
    async fn list_page_posts(
        &self,
        Parameters(args): Parameters<ListPostsArgs>,
    ) -> Result<CallToolResult, McpError> {
        let page_id = match self.resolve_page_id(args.page_id) {
            Ok(id) => id,
            Err(err_res) => return Ok(err_res),
        };
        let limit = args.limit.unwrap_or(10);
        Self::to_tool_result(self.client.list_posts(&page_id, limit).await)
    }

    #[tool(description = "Publish a new post (or schedule/draft a post) to a Facebook Page feed.")]
    async fn create_page_post(
        &self,
        Parameters(args): Parameters<CreatePostArgs>,
    ) -> Result<CallToolResult, McpError> {
        let page_id = match self.resolve_page_id(args.page_id) {
            Ok(id) => id,
            Err(err_res) => return Ok(err_res),
        };
        if args.message.trim().is_empty() {
            return Ok(CallToolResult::error(vec![Content::text(
                "Error: `message` cannot be empty.",
            )]));
        }
        Self::to_tool_result(
            self.client
                .create_post(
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
        Parameters(args): Parameters<ListCommentsArgs>,
    ) -> Result<CallToolResult, McpError> {
        let limit = args.limit.unwrap_or(25);
        Self::to_tool_result(self.client.list_comments(&args.object_id, limit).await)
    }

    #[tool(description = "Reply to a Facebook Page post or comment with a message.")]
    async fn reply_to_comment(
        &self,
        Parameters(args): Parameters<ReplyCommentArgs>,
    ) -> Result<CallToolResult, McpError> {
        if args.message.trim().is_empty() {
            return Ok(CallToolResult::error(vec![Content::text(
                "Error: `message` cannot be empty.",
            )]));
        }
        Self::to_tool_result(self.client.reply_comment(&args.object_id, &args.message).await)
    }

    #[tool(description = "Delete a Facebook Page post or comment by its Graph API object ID.")]
    async fn delete_page_object(
        &self,
        Parameters(args): Parameters<DeleteObjectArgs>,
    ) -> Result<CallToolResult, McpError> {
        Self::to_tool_result(self.client.delete_object(&args.object_id).await)
    }

    #[tool(description = "Fetch Meta Page Insights analytics metrics (e.g. page_impressions, page_post_engagements) for a given period.")]
    async fn get_page_insights(
        &self,
        Parameters(args): Parameters<PageInsightsArgs>,
    ) -> Result<CallToolResult, McpError> {
        let page_id = match self.resolve_page_id(args.page_id) {
            Ok(id) => id,
            Err(err_res) => return Ok(err_res),
        };
        let period = args.period.as_deref().unwrap_or("day");
        Self::to_tool_result(
            self.client
                .get_page_insights(&page_id, &args.metrics, period)
                .await,
        )
    }

    #[tool(description = "Update Facebook Page bio (about), detailed description, website, or phone number.")]
    async fn update_page_info(
        &self,
        Parameters(args): Parameters<UpdatePageInfoArgs>,
    ) -> Result<CallToolResult, McpError> {
        let page_id = match self.resolve_page_id(args.page_id) {
            Ok(id) => id,
            Err(err_res) => return Ok(err_res),
        };
        if args.about.is_none()
            && args.description.is_none()
            && args.website.is_none()
            && args.phone.is_none()
        {
            return Ok(CallToolResult::error(vec![Content::text(
                "Error: provide at least one field to update (`about`, `description`, `website`, or `phone`).",
            )]));
        }
        Self::to_tool_result(
            self.client
                .update_page_info(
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
        Parameters(args): Parameters<UpdatePagePictureArgs>,
    ) -> Result<CallToolResult, McpError> {
        let page_id = match self.resolve_page_id(args.page_id) {
            Ok(id) => id,
            Err(err_res) => return Ok(err_res),
        };
        if args.picture_url.trim().is_empty() {
            return Ok(CallToolResult::error(vec![Content::text(
                "Error: `picture_url` cannot be empty.",
            )]));
        }
        Self::to_tool_result(
            self.client
                .update_page_picture(&page_id, args.picture_url.trim())
                .await,
        )
    }

    #[tool(description = "Update a Facebook Page cover photo from a publicly accessible image URL (uploads photo then sets cover).")]
    async fn update_page_cover(
        &self,
        Parameters(args): Parameters<UpdatePageCoverArgs>,
    ) -> Result<CallToolResult, McpError> {
        let page_id = match self.resolve_page_id(args.page_id) {
            Ok(id) => id,
            Err(err_res) => return Ok(err_res),
        };
        if args.cover_url.trim().is_empty() {
            return Ok(CallToolResult::error(vec![Content::text(
                "Error: `cover_url` cannot be empty.",
            )]));
        }
        Self::to_tool_result(
            self.client
                .update_page_cover(&page_id, args.cover_url.trim(), args.offset_y, args.published)
                .await,
        )
    }
}

#[tool_handler]
impl ServerHandler for MetaPageMcpServer {
    fn get_info(&self) -> ServerInfo {
        ServerInfo {
            capabilities: ServerCapabilities::builder().enable_tools().build(),
            server_info: Implementation::from_build_env(),
            instructions: Some(
                "MCP server for managing Facebook Pages via the Meta Graph API (read info, list/create/delete posts, list/reply comments, read insights)."
                    .to_string(),
            ),
            ..Default::default()
        }
    }
}
