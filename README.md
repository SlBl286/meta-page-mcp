# Meta Page MCP Server (Multi-User + Web UI + Rust + Portainer)

MCP (Model Context Protocol) server viết bằng **Rust** (`rmcp` + `axum` + `reqwest` + `rusqlite`), hỗ trợ **nhiều người dùng** tự đăng ký/đăng nhập qua **Web UI**, liên kết **Facebook Page** của riêng họ và lấy **MCP Bearer Token** riêng để kết nối với **Hermes Agent**.

## Kiến trúc Multi-user

1. **Web UI (`GET /`)**:
   - Người dùng tự tạo tài khoản / đăng nhập (mật khẩu băm bằng `Argon2`).
   - Mỗi người dùng được cấp một **MCP API Key** riêng (`mcp_...`), có nút tạo lại key và đoạn YAML cấu hình `~/.hermes/config.yaml` sẵn sàng sao chép.
   - Hỗ trợ **3 cách liên kết Facebook Page**:
     1. **Facebook OAuth** (`GET /auth/meta/login`, tự bật khi cấu hình `META_APP_ID` & `META_APP_SECRET`).
     2. **Nhập User Access Token** (hệ thống tự gọi `/me/accounts` để quét và lưu toàn bộ Page bạn quản lý).
     3. **Nhập thủ công `Page ID` & `Page Access Token`**.
   - Dữ liệu được lưu bền vững trong **SQLite** (`/app/data/meta_mcp.db`, mount volume trong Docker/Portainer).

2. **MCP Endpoint (`POST/GET /mcp`)**:
   - Xác thực qua header `Authorization: Bearer <MCP_API_KEY>`.
   - Tự động ánh xạ request tới đúng `user_id` và sử dụng **Page Access Token riêng của người dùng đó** khi gọi Meta Graph API.

## Các MCP Tools được hỗ trợ

| Tool | Mô tả |
| :--- | :--- |
| `list_my_pages` | Liệt kê các Facebook Page mà tài khoản của bạn đã liên kết trên Web UI |
| `get_page_info` | Lấy thông tin cơ bản của Facebook Page (tên, mô tả, lượt thích, followers, link) |
| `list_page_posts` | Lấy danh sách bài viết gần đây kèm thống kê likes, comments, shares |
| `create_page_post` | Đăng bài viết mới, tạo bản nháp (`published: false`), hoặc hẹn giờ đăng (`scheduled_publish_time`) |
| `create_page_photo_post` | Đăng bài viết kèm 1 hoặc nhiều ảnh lên Facebook Page (từ `image_urls` công khai hoặc `image_paths` trên server; hỗ trợ bản nháp và hẹn giờ) |
| `update_page_post` | Chỉnh sửa nội dung chữ (`message`) của bài viết đã đăng (tiện cập nhật bài Mục lục ghim đầu Page) |
| `list_page_albums` | Liệt kê các album ảnh hiện có trên Facebook Page kèm `album_id`, tên, mô tả, số ảnh và link |
| `upload_photo_to_album` | Đăng ảnh từ URL công khai kèm caption vào một album có sẵn trên Facebook Page |
| `list_post_comments` | Lấy danh sách bình luận của một bài viết hoặc bình luận cha |
| `reply_to_comment` | Trả lời bình luận hoặc bình luận vào bài viết |
| `delete_page_object` | Xóa bài viết hoặc bình luận theo `object_id` |
| `get_page_insights` | Lấy số liệu thống kê (Insights) của Page theo metric và period |
| `update_page_info` | Cập nhật tiểu sử (`about`), mô tả (`description`), `website`, `phone` của Page |
| `update_page_picture` | Đổi ảnh đại diện (avatar) của Page từ URL ảnh công khai |
| `update_page_cover` | Đổi ảnh bìa (cover) của Page từ URL ảnh công khai (upload + gắn cover) |

## Deploy lên Portainer

1. Push repo lên Git hoặc copy thư mục lên server.
2. Trong **Portainer** -> **Stacks** -> **Add stack**, sử dụng [docker-compose.yml](docker-compose.yml).
3. Nếu muốn bật nút **Đăng nhập Facebook (OAuth)** cho người dùng:
   - Điền `PUBLIC_BASE_URL` (vd: `https://mcp.yourdomain.com`), `META_APP_ID`, `META_APP_SECRET`.
   - Thêm `<PUBLIC_BASE_URL>/auth/meta/callback` vào **Valid OAuth Redirect URIs** trong Meta App Dashboard.
   - *(Nếu không cấu hình OAuth, người dùng vẫn liên kết Page bình thường bằng User Access Token hoặc Page Access Token trong Web UI).*
4. Deploy stack và truy cập `http://<server-ip>:8080/` để mở Web UI.

## Kết nối với Hermes Agent

Sau khi đăng nhập Web UI, sao chép đoạn YAML hiển thị sẵn trên giao diện và dán vào `~/.hermes/config.yaml`:

```yaml
mcp_servers:
  meta_page:
    url: "https://mcp.yourdomain.com/mcp"
    headers:
      Authorization: "Bearer mcp_xxxxxxxxxxxxxxxx"
    timeout: 60
```

Kiểm tra kết nối từ CLI của Hermes:

```bash
hermes mcp test meta_page
hermes chat
```
