# Sửa quyền Facebook cho `meta-page-mcp`

**Triệu chứng:** sau khi liên kết Page, các tool đọc dữ liệu trả lỗi:

```
list_page_posts    → (#10) requires 'pages_read_engagement'
list_post_comments → (#10) requires 'pages_read_user_content'
get_page_insights  → OK
get_page_info      → OK
create_page_post   → OK (đã test tạo + xoá draft thành công)
```

Quyền ghi đủ, quyền đọc thiếu. Đây **không phải** lỗi cấu hình Meta App Dashboard — là lỗi trong code.

---

## 1. Fix bắt buộc — thiếu scope trong luồng OAuth

**File:** `src/web.rs`
**Dòng:** 365 (trong `meta_oauth_login_handler`)

**Hiện tại:**

```rust
let scopes = "pages_show_list,pages_read_engagement,pages_manage_posts,pages_manage_engagement,pages_manage_metadata";
```

**Sửa thành:**

```rust
let scopes = "pages_show_list,pages_read_engagement,pages_read_user_content,pages_manage_posts,pages_manage_engagement,pages_manage_metadata,read_insights";
```

**Thay đổi:** thêm `pages_read_user_content` và `read_insights`.

**Vì sao:**

| Scope | Endpoint cần nó | Tool bị ảnh hưởng |
|---|---|---|
| `pages_read_engagement` | `GET /{page-id}/posts` | `list_page_posts` |
| `pages_read_user_content` | `GET /{object-id}/comments` | `list_post_comments`, `reply_to_comment` |
| `read_insights` | `GET /{page-id}/insights` | `get_page_insights` |

Hai điểm quan trọng:

1. **`pages_read_user_content` chưa từng được xin** trong toàn bộ repo (chỉ có đúng 1 chỗ khai báo scope, dòng 365). Không có scope này thì `GET /{object-id}/comments` **không bao giờ** chạy được, dù bấm OAuth bao nhiêu lần.

2. **Scope list hiện tại tự mâu thuẫn.** Theo docs Meta, `pages_manage_engagement` có **dependency là `pages_read_user_content`**. Đang xin quyền con mà không xin quyền cha → Facebook có thể bỏ luôn cả cụm, rất có thể đây là lý do `pages_read_engagement` cũng không vào token dù đã khai báo.

---

## 2. Fix khuyến nghị — báo lỗi thiếu scope cho rõ ràng

Hiện lỗi Graph API được trả nguyên văn, người dùng không biết phải làm gì. Thêm mapping trong `MetaApiError` để khi gặp `code 10` thì trả về thông báo hành động được.

**File:** `src/meta_client.rs`, trong `parse_response` (hoặc chỗ dựng `MetaApiError`)

**Logic cần thêm:**

```
nếu response có error.code == 10:
    đọc error.message, tìm chuỗi 'requires the \'<scope>\' permission'
    trả về MetaApiError::Permission {
        scope: <scope bắt được>,
        hint: "Token đang thiếu scope này. Vào portal, xoá liên kết Page rồi bấm \
               'Kết nối nhanh bằng Facebook (OAuth)' lại để cấp quyền mới."
    }
```

Đây là phần tùy chọn — không sửa cũng chạy được, nhưng lần sau debug sẽ nhanh hơn nhiều.

---

## 3. Những phần ĐÃ ĐÚNG — code agent không được sửa

Kiểm tra rồi, các chỗ sau hoạt động chính xác. Sửa vào là hỏng:

- **`meta_client.rs:108` `exchange_oauth_code`** — đã đổi short-lived token sang long-lived bằng `grant_type=fb_exchange_token` trước khi lấy Page token. Đúng, giữ nguyên.
- **`meta_client.rs:265` `list_comments`** — gọi đúng `GET /{object_id}/comments`, fields `id,from,message,created_time,like_count,comment_count`. Đúng.
- **`meta_client.rs:204` `list_posts`** — gọi đúng `GET /{page_id}/posts` với `comments.summary(true)`, `likes.summary(true)`. Đúng.
- **`db.rs:264` `upsert_page`** — có `ON CONFLICT DO UPDATE SET page_access_token = excluded.page_access_token`, nên **liên kết lại sẽ ghi đè token mới**, không cần xoá bản ghi cũ trong DB. Đúng.
- **`web.rs:378` `meta_oauth_callback_handler`** — sau khi lấy token thì gọi `/me/accounts` và upsert từng Page. Đúng.

---

## 4. Các bước triển khai (bắt buộc, không phải code)

Sửa code xong vẫn chưa ăn nếu thiếu bước 3:

1. Build lại: `docker compose up -d --build`
2. Kiểm tra server sống: `curl -s https://meta-mcp.qy286.me/health` → `{"service":"meta-page-mcp","status":"ok"}`
3. **Cấp lại quyền** — token cũ vẫn nằm trong SQLite và không tự đổi scope:
   - Vào portal → mục **3. Liên kết thêm Facebook Page**
   - Bấm **"Kết nối nhanh bằng Facebook (OAuth)"**
   - Màn hình consent của Facebook **phải hiện thêm quyền đọc nội dung do người dùng tạo**. Nếu không thấy, dừng lại: app chưa được cấp quyền đó (xem mục 6).
4. Trong Hermes: ngắt và kết nối lại MCP `meta_mcp` để nạp lại phiên.

Không cần xoá bản ghi Page cũ trong DB — `upsert_page` đã ghi đè token.

---

## 5. Checklist kiểm chứng

Sau khi deploy + liên kết lại, chạy lần lượt và so kết quả:

| Tool | Kết quả mong đợi |
|---|---|
| `get_page_info` | JSON có `name: "Góc Rubik"`, `category: "Education"` |
| `list_page_posts` | Mảng `data` có ít nhất 1 bài (bài Rubik đã đăng) — **đây là dấu hiệu `pages_read_engagement` đã vào token** |
| `list_post_comments` | `data: []` (bài chưa có comment) — **quan trọng là không còn lỗi `#10`** |
| `get_page_insights` với `metrics=page_views_total` | `data: []` kèm `paging` |

Tiêu chí hoàn thành: **không còn lỗi `code 10 / OAuthException`** ở 3 tool đọc. `data` rỗng là bình thường với Page mới, không phải lỗi.

Nếu vẫn lỗi `#10` sau khi liên kết lại → vấn đề nằm ở phía app, xem mục 6.

---

## 6. Nếu Facebook không cấp quyền (App Review)

Hai scope đọc này thuộc nhóm cần được app **được duyệt** khi app ở **Live mode**:

- `pages_read_engagement`
- `pages_read_user_content`

Cách xử lý, chọn một:

- **Development mode + tài khoản admin** — nhanh nhất. App để Development, chỉ tài khoản có role (admin/dev/tester) dùng được. Đủ cho Page cá nhân.
- **Live mode** — phải qua **App Review** cho từng quyền, kèm screencast mô tả cách dùng. Lâu hơn, cần cho app phục vụ người ngoài.

**Cảnh báo liên quan:** ở Development mode, bài đăng qua API **chỉ admin thấy**, người ngoài không thấy. Nếu chuyển sang Live mode thì phải verify business. Cần xác định rõ b đang ở mode nào trước khi kết luận "đăng thành công".

---

## Tóm tắt cho code agent

> Sửa đúng 1 dòng: `src/web.rs:365`, thêm `pages_read_user_content` và `read_insights` vào chuỗi scope. Không sửa gì khác trong `meta_client.rs` hay `db.rs` — các phần đó đã đúng. Sau khi build lại, phải liên kết lại Page qua OAuth thì token mới có scope mới.
