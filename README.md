# Meta Page MCP Server (Rust + Streamable HTTP for Hermes Agent & Portainer)

MCP (Model Context Protocol) server viết bằng **Rust** (`rmcp` + `axum` + `reqwest`), cung cấp các tools tương tác với **Meta Page Graph API** qua giao thức **Streamable HTTP** (`POST/GET /mcp`), sẵn sàng deploy lên **Portainer** và kết nối với **Hermes Agent**.

## Các MCP Tools được hỗ trợ

| Tool | Mô tả |
| :--- | :--- |
| `get_page_info` | Lấy thông tin cơ bản của Facebook Page (tên, mô tả, lượt thích, followers, link) |
| `list_page_posts` | Lấy danh sách bài viết gần đây kèm thống kê likes, comments, shares |
| `create_page_post` | Đăng bài viết mới, tạo bản nháp (`published: false`), hoặc hẹn giờ đăng (`scheduled_publish_time`) |
| `list_post_comments` | Lấy danh sách bình luận của một bài viết hoặc bình luận cha |
| `reply_to_comment` | Trả lời bình luận hoặc bình luận vào bài viết |
| `delete_page_object` | Xóa bài viết hoặc bình luận theo `object_id` |
| `get_page_insights` | Lấy số liệu thống kê (Insights) của Page theo metric và period |
| `update_page_info` | Cập nhật tiểu sử (`about`), mô tả (`description`), `website`, `phone` của Page |
| `update_page_picture` | Đổi ảnh đại diện (avatar) của Page từ URL ảnh công khai |
| `update_page_cover` | Đổi ảnh bìa (cover) của Page từ URL ảnh công khai (upload + gắn cover) |

## 1. Chuẩn bị Meta Page Access Token

1. Tạo App tại [Meta for Developers](https://developers.facebook.com/).
2. Cấp các quyền cần thiết cho Page:
   - `pages_show_list`
   - `pages_read_engagement`
   - `pages_manage_posts`
   - `pages_manage_engagement`
   - `pages_manage_metadata` *(cần để sửa thông tin Page, ảnh đại diện, ảnh bìa)*
3. Lấy **Page Access Token** (nên dùng System User Token trong Business Portfolio hoặc đổi từ Long-lived User Token qua `/me/accounts` để token không bị hết hạn sau 1–2 giờ).

## 2. Deploy lên Portainer

1. Push repo này lên Git (GitHub/GitLab) hoặc copy thư mục lên server.
2. Trong **Portainer** -> **Stacks** -> **Add stack**:
   - Chọn **Repository** (trỏ tới repo) hoặc **Web editor** (dán nội dung `docker-compose.yml`).
   - Thêm các biến môi trường trong phần **Environment variables**:
     - `META_ACCESS_TOKEN`: Page Access Token của bạn *(bắt buộc)*
     - `META_PAGE_ID`: ID mặc định của Page *(tùy chọn)*
     - `META_GRAPH_API_VERSION`: `v21.0`
     - `MCP_AUTH_TOKEN`: Chuỗi bí mật Bearer token để bảo vệ endpoint `/mcp` *(khuyến nghị)*
3. Deploy stack. Kiểm tra healthcheck tại `http://<server-ip>:8080/health`.

> **Lưu ý bảo mật:** Nếu mở port ra Internet, hãy đặt reverse proxy (Nginx Proxy Manager / Traefik / Caddy) với HTTPS trước `http://<server-ip>:8080` và luôn cấu hình `MCP_AUTH_TOKEN`.

## 3. Kết nối với Hermes Agent

Thêm cấu hình sau vào `~/.hermes/config.yaml`:

```yaml
mcp_servers:
  meta_page:
    url: "https://your-mcp-domain.example.com/mcp" # hoặc http://<portainer-host>:8080/mcp
    headers:
      Authorization: "Bearer change_me_to_a_strong_secret" # khớp với MCP_AUTH_TOKEN
    timeout: 60
```

Kiểm tra kết nối từ CLI của Hermes:

```bash
hermes mcp test meta_page
hermes chat
```
