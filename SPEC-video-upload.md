# Spec: thêm tính năng đăng video / Reels lên Facebook Page

**Repo:** `/workspace/verify` (Rust, axum + rmcp, SQLite, deploy bằng Docker).
**Mục tiêu:** MCP server hiện chỉ đăng được text/link. Thêm khả năng đăng **video
và Reels 9:16** lên Page, để pipeline render video đăng được trực tiếp.

---

## 1. Hiện trạng (đọc trước khi sửa)

| Thành phần | File | Ghi chú |
|---|---|---|
| Graph client | `src/meta_client.rs` (454 dòng) | `MetaGraphClient { http, base_url }`, `base_url = https://graph.facebook.com/{version}` |
| Tool definitions | `src/mcp_server.rs` (485 dòng) | Mỗi tool = 1 struct args (`#[derive(Deserialize, JsonSchema)]`) + 1 `#[tool(...)]` method |
| Config | `src/config.rs` | `META_GRAPH_API_VERSION`, mặc định `v21.0` |
| Deploy | `docker-compose.yml` | container `meta-page-mcp`, volume `meta_mcp_data` |

Pattern hiện có, **phải theo đúng**:

```rust
// client: mọi hàm trả Result<Value, MetaApiError>, dùng self.endpoint(path) + .bearer_auth(token)
pub async fn create_post(&self, access_token: &str, page_id: &str, ...) -> Result<Value, MetaApiError>

// server: resolve page + token, validate input, gọi client, bọc kết quả
let (page_id, token) = match self.resolve_page_auth(&ctx, args.page_id) { ... };
Self::to_tool_result(self.client.create_post(&token, &page_id, ...).await)
```

Scope OAuth hiện tại (`src/web.rs:365`) đã có **`pages_manage_posts`** — đủ quyền
đăng video. **Không cần xin thêm quyền, không cần App Review lại.**

---

## 2. API đích (Graph v27.0 — Reels Publishing, 3 bước)

### Bước 1 — mở phiên upload

```
POST https://graph.facebook.com/{version}/{page_id}/video_reels
Authorization: Bearer {page_token}
Content-Type: application/json

{ "upload_phase": "start" }
```

Trả về:

```json
{ "video_id": "1234567890", "upload_url": "rupload.facebook.com/video-upload/1234567890" }
```

### Bước 2 — gửi bytes

```
POST https://{upload_url}          ← upload_url trả về ở bước 1, KHÔNG tự ghép
Authorization: OAuth {page_token}   ← "OAuth", KHÔNG phải "Bearer"
offset: 0
file_size: {số byte}
Content-Type: application/octet-stream

<binary body>
```

Nếu file đã nằm trên server công khai (CDN/S3) thì bỏ body, thay bằng header
`file_url: https://.../video.mp4` — Meta tự tải. Cách này nhẹ hơn nhiều và là
đường ưu tiên khi agent chạy ở máy khác.

### Bước 3 — publish

```
POST https://graph.facebook.com/{version}/{page_id}/video_reels
Authorization: Bearer {page_token}
Content-Type: application/json

{
  "video_id": "1234567890",
  "upload_phase": "finish",
  "video_state": "PUBLISHED",          // hoặc "DRAFT" | "SCHEDULED"
  "description": "<caption + hashtag>",
  "title": "<tuỳ chọn>",
  "scheduled_publish_time": 1765288800  // chỉ khi video_state = SCHEDULED
}
```

### Bước 4 — kiểm tra (bắt buộc, đừng bỏ)

```
GET https://graph.facebook.com/{version}/{video_id}?fields=status,permalink_url
Authorization: Bearer {page_token}
```

`status.video_status` đi qua `uploading → processing → ready`, hoặc
`error / upload_failed / expired`. Chỉ coi là thành công khi `ready`.

---

## 3. Thay đổi cần làm

### 3.1 `src/meta_client.rs`

Thêm 3 hàm (hoặc 1 hàm gộp — xem ghi chú cuối):

```rust
/// Bước 1: mở phiên upload Reel. Trả về (video_id, upload_url).
pub async fn start_reel_upload(&self, token: &str, page_id: &str)
    -> Result<(String, String), MetaApiError>;

/// Bước 2: gửi file nhị phân lên upload_url.
pub async fn upload_reel_bytes(&self, token: &str, upload_url: &str, bytes: Vec<u8>)
    -> Result<Value, MetaApiError>;

/// Bước 2 (biến thể): để Meta tự tải từ URL công khai.
pub async fn upload_reel_from_url(&self, token: &str, upload_url: &str, file_url: &str, file_size: Option<u64>)
    -> Result<Value, MetaApiError>;

/// Bước 3: publish.
pub async fn finish_reel(&self, token: &str, page_id: &str, video_id: &str,
    description: &str, title: Option<&str>, video_state: &str, scheduled_publish_time: Option<i64>)
    -> Result<Value, MetaApiError>;

/// Bước 4: trạng thái + permalink.
pub async fn get_video_status(&self, token: &str, video_id: &str)
    -> Result<Value, MetaApiError>;
```

Yêu cầu kỹ thuật bắt buộc:

1. **Host của bước 2 khác host của bước 1.** `self.endpoint()` luôn gắn
   `graph.facebook.com` → không dùng được. Lấy `upload_url` từ bước 1, nếu thiếu
   scheme thì prepend `https://`, rồi POST thẳng vào đó.
2. **`Authorization: OAuth {token}`** cho bước 2 — không dùng `bearer_auth()`.
   Header `offset` và `file_size` phải có, dạng chuỗi số.
3. **Timeout.** `MetaGraphClient::new` đang set `timeout(30s)` cho toàn client —
   video 2 MB có thể vượt. Dùng timeout riêng cho request upload:
   `.timeout(Duration::from_secs(600))` trên `RequestBuilder`, đừng đổi timeout
   toàn cục (sẽ làm hỏng các call khác).
4. Không nuốt lỗi: bước 2 trả non-2xx thì phải trả `MetaApiError` kèm body, vì
   lỗi thường là `OAuth` sai hoặc `file_size` lệch.

### 3.2 `src/mcp_server.rs`

Thêm struct args (đặt cạnh `CreatePostArgs`):

```rust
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
```

Tool method `publish_page_reel`, theo đúng pattern của `create_page_post`:

- `resolve_page_auth(&ctx, args.page_id)` để lấy `(page_id, token)`.
- Validate: phải có **đúng một** trong `video_url` / `video_path`; `description`
  không rỗng; `video_state` thuộc {PUBLISHED, DRAFT, SCHEDULED}; nếu SCHEDULED
  thì bắt buộc có `scheduled_publish_time`.
- Chạy 4 bước, trả về JSON gộp:

```json
{
  "video_id": "1234567890",
  "state": "PUBLISHED",
  "permalink_url": "https://www.facebook.com/reel/1234567890",
  "video_status": "ready"
}
```

- Nếu `video_state=DRAFT`, **không** gọi bước 4 (draft không có permalink).
- `#[tool(description = "Publish a video / Reel (9:16) to a Facebook Page from a public URL or a local path.")]`

### 3.3 Không cần sửa

`config.rs`, `db.rs`, `web.rs`, `docker-compose.yml`. Không thêm biến môi trường.

---

## 4. Quyết định thiết kế (đừng tự đổi)

- **Ưu tiên `video_url`.** Agent thường chạy ở máy khác server; đẩy 2 MB qua
  JSON-RPC là sai hướng. Chỉ dùng `video_path` khi file nằm trên chính host đó.
- **Không nhận base64 trong tool args.** File 2 MB → 2.7 MB base64, phình context
  và dễ vượt giới hạn message.
- **Không tự ghép `upload_url`.** Meta trả gì dùng nấy; host và path có thể đổi
  giữa các version.
- **Không đổi timeout toàn cục của client.**
- **Luôn chạy bước 4** với PUBLISHED — `finish` trả `success: true` không có nghĩa
  video đã xử lý xong.

---

## 5. Test plan

Không test bằng cách đăng công khai ngay.

1. **Unit (không cần mạng):** tách phần dựng URL từ `upload_url` thành hàm thuần,
   test các dạng input: có `https://`, không có scheme, có version trong path.
2. **Smoke thật, chế độ DRAFT:**
   `video_state=DRAFT` với một video 5 giây. Kỳ vọng: `video_id` trả về, không
   hiện trên Page. Kiểm bằng `GET /{page_id}/video_reels` hoặc trang quản lý.
3. **Publish thật:** video 9:16, 20–30 giây, `video_state=PUBLISHED`, chờ
   `video_status=ready`, mở `permalink_url` xác nhận phát được.
4. **Lỗi:** gọi với cả `video_url` và `video_path` → phải trả lỗi rõ ràng, không
   gọi API. Gọi với URL 404 → phải trả lỗi của Meta, không panic.

---

## 6. Acceptance criteria

- [ ] Tool `publish_page_reel` xuất hiện trong `tools/list`.
- [ ] Đăng được Reel 9:16 từ `video_url`, trả về `video_id` + `permalink_url`.
- [ ] `video_state=DRAFT` không làm video hiện công khai.
- [ ] Truyền cả hai nguồn video → lỗi validate, không gọi Graph.
- [ ] Video 2 MB upload không bị timeout 30s.
- [ ] `cargo clippy -- -D warnings` sạch; `cargo build --release` qua.
- [ ] Không đổi hành vi 11 tool cũ.

---

## 7. Cạm bẫy (đã gặp hoặc đã biết trước)

1. `Authorization: OAuth` ở bước 2, không phải `Bearer`. Sai là 401 khó hiểu.
2. `upload_url` nằm trên `rupload.facebook.com` — dùng `self.endpoint()` là hỏng.
3. Thiếu `file_size` hoặc `offset` → 400 khó đọc.
4. Timeout 30s của client hiện tại không đủ cho upload.
5. `finish` trả `success: true` trước khi video xử lý xong — phải poll bước 4.
6. Reels API ghi giới hạn 3–90 giây, H.264 + AAC 48 kHz, khuyến nghị 9:16. Meta
   đã bỏ giới hạn độ dài cho Reels từ 2025 nhưng tài liệu endpoint vẫn ghi 3–90 s
   — cứ giữ trong khoảng này cho chắc. Video 1080×1920, 23.7 s, h264 + aac của
   pipeline hiện tại đã đúng chuẩn.
7. `scheduled_publish_time` phải là **Unix giây**, không phải mili giây.
8. Đừng log `access_token` — `resolve_page_auth` đã trả token, chỉ truyền, không in.

---

## 8. Ngoài phạm vi (đừng làm trong PR này)

- Upload nhiều phần (chunked/resumable) cho file > 100 MB.
- Đăng đồng thời nhiều Page.
- Endpoint HTTP nhận multipart để đẩy file từ máy khác lên server (nếu cần, làm
  PR riêng: `POST /api/videos` + token, trả `upload_id`).
- Đăng lên Instagram / TikTok / YouTube.

---

## 9. Cách agent sẽ gọi sau khi xong

```json
{
  "name": "publish_page_reel",
  "arguments": {
    "video_url": "https://vezido.ink/tmp/d01-cfop-la-gi.mp4",
    "description": "Giải Rubik nhanh không phải vì tay nhanh hơn — mà vì ít bước hơn.\n\n#rubik #cfop",
    "video_state": "PUBLISHED"
  }
}
```

Kiểm thử tay bằng curl (thay `{token}`, `{page_id}`):

```bash
VID=$(curl -s -X POST "https://graph.facebook.com/v27.0/{page_id}/video_reels" \
  -H "Authorization: Bearer {token}" -H "Content-Type: application/json" \
  -d '{"upload_phase":"start"}' | jq -r .video_id)

curl -s -X POST "https://rupload.facebook.com/video-upload/v27.0/$VID" \
  -H "Authorization: OAuth {token}" -H "offset: 0" \
  -H "file_size: $(stat -c%s video.mp4)" \
  -H "Content-Type: application/octet-stream" --data-binary @video.mp4

curl -s -X POST "https://graph.facebook.com/v27.0/{page_id}/video_reels" \
  -H "Authorization: Bearer {token}" -H "Content-Type: application/json" \
  -d "{\"video_id\":\"$VID\",\"upload_phase\":\"finish\",\"video_state\":\"PUBLISHED\",\"description\":\"test\"}"
```
