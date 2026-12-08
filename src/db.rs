use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use argon2::{
    password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use rand::RngCore;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

#[derive(Debug, Clone)]
pub struct UserRecord {
    pub id: i64,
    pub username: String,
    pub mcp_token: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct LinkedPageSummary {
    pub id: i64,
    pub page_id: String,
    pub page_name: String,
    pub is_default: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct LinkedPageCredentials {
    pub page_id: String,
    #[allow(dead_code)]
    pub page_name: String,
    pub page_access_token: String,
}

#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
}

impl Database {
    pub fn open(path: &str) -> Result<Self, String> {
        if let Some(parent) = Path::new(path).parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("Failed to create database directory: {e}"))?;
            }
        }

        let conn = Connection::open(path)
            .map_err(|e| format!("Failed to open SQLite database at {path}: {e}"))?;

        conn.execute_batch(
            "
            PRAGMA foreign_keys = ON;
            PRAGMA journal_mode = WAL;

            CREATE TABLE IF NOT EXISTS users (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                username TEXT UNIQUE NOT NULL,
                password_hash TEXT NOT NULL,
                mcp_token TEXT UNIQUE NOT NULL,
                created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
            );

            CREATE TABLE IF NOT EXISTS sessions (
                token TEXT PRIMARY KEY,
                user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
            );

            CREATE TABLE IF NOT EXISTS oauth_states (
                state TEXT PRIMARY KEY,
                user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
            );

            CREATE TABLE IF NOT EXISTS pages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                page_id TEXT NOT NULL,
                page_name TEXT NOT NULL,
                page_access_token TEXT NOT NULL,
                is_default INTEGER NOT NULL DEFAULT 0,
                updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                UNIQUE(user_id, page_id)
            );
            ",
        )
        .map_err(|e| format!("Failed to initialize database schema: {e}"))?;

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn register_user(&self, username: &str, password: &str) -> Result<UserRecord, String> {
        let clean_user = username.trim().to_lowercase();
        if clean_user.len() < 3 || clean_user.len() > 40 {
            return Err("Username must be between 3 and 40 characters".to_string());
        }
        if !clean_user
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
        {
            return Err("Username can only contain letters, numbers, '_', '-', '.'".to_string());
        }
        if password.len() < 6 {
            return Err("Password must be at least 6 characters".to_string());
        }

        let password_hash = hash_password(password)?;
        let mcp_token = generate_token("mcp");

        let conn = self.conn.lock().map_err(|_| "Database lock poisoned".to_string())?;
        let exists: Option<i64> = conn
            .query_row(
                "SELECT id FROM users WHERE username = ?1",
                params![clean_user],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;

        if exists.is_some() {
            return Err("Username is already taken".to_string());
        }

        conn.execute(
            "INSERT INTO users (username, password_hash, mcp_token) VALUES (?1, ?2, ?3)",
            params![clean_user, password_hash, mcp_token],
        )
        .map_err(|e| e.to_string())?;

        let id = conn.last_insert_rowid();
        Ok(UserRecord {
            id,
            username: clean_user,
            mcp_token,
        })
    }

    pub fn authenticate_user(&self, username: &str, password: &str) -> Result<UserRecord, String> {
        let clean_user = username.trim().to_lowercase();
        let conn = self.conn.lock().map_err(|_| "Database lock poisoned".to_string())?;

        let row: Option<(i64, String, String, String)> = conn
            .query_row(
                "SELECT id, username, password_hash, mcp_token FROM users WHERE username = ?1",
                params![clean_user],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;

        let (id, uname, password_hash, mcp_token) =
            row.ok_or_else(|| "Invalid username or password".to_string())?;

        verify_password(password, &password_hash)?;
        Ok(UserRecord {
            id,
            username: uname,
            mcp_token,
        })
    }

    pub fn create_session(&self, user_id: i64) -> Result<String, String> {
        let token = generate_token("sess");
        let conn = self.conn.lock().map_err(|_| "Database lock poisoned".to_string())?;
        conn.execute(
            "INSERT INTO sessions (token, user_id) VALUES (?1, ?2)",
            params![token, user_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(token)
    }

    pub fn delete_session(&self, token: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|_| "Database lock poisoned".to_string())?;
        conn.execute("DELETE FROM sessions WHERE token = ?1", params![token])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_user_by_session(&self, token: &str) -> Result<Option<UserRecord>, String> {
        let conn = self.conn.lock().map_err(|_| "Database lock poisoned".to_string())?;
        conn.query_row(
            "SELECT u.id, u.username, u.mcp_token
             FROM sessions s
             JOIN users u ON u.id = s.user_id
             WHERE s.token = ?1",
            params![token],
            |row| {
                Ok(UserRecord {
                    id: row.get(0)?,
                    username: row.get(1)?,
                    mcp_token: row.get(2)?,
                })
            },
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn get_user_by_mcp_token(&self, token: &str) -> Result<Option<UserRecord>, String> {
        let conn = self.conn.lock().map_err(|_| "Database lock poisoned".to_string())?;
        conn.query_row(
            "SELECT id, username, mcp_token FROM users WHERE mcp_token = ?1",
            params![token],
            |row| {
                Ok(UserRecord {
                    id: row.get(0)?,
                    username: row.get(1)?,
                    mcp_token: row.get(2)?,
                })
            },
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn rotate_mcp_token(&self, user_id: i64) -> Result<String, String> {
        let new_token = generate_token("mcp");
        let conn = self.conn.lock().map_err(|_| "Database lock poisoned".to_string())?;
        conn.execute(
            "UPDATE users SET mcp_token = ?1 WHERE id = ?2",
            params![new_token, user_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(new_token)
    }

    pub fn create_oauth_state(&self, user_id: i64) -> Result<String, String> {
        let state = generate_token("oauth");
        let conn = self.conn.lock().map_err(|_| "Database lock poisoned".to_string())?;
        conn.execute(
            "INSERT INTO oauth_states (state, user_id) VALUES (?1, ?2)",
            params![state, user_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(state)
    }

    pub fn consume_oauth_state(&self, state: &str) -> Result<Option<i64>, String> {
        let conn = self.conn.lock().map_err(|_| "Database lock poisoned".to_string())?;
        let user_id: Option<i64> = conn
            .query_row(
                "SELECT user_id FROM oauth_states WHERE state = ?1",
                params![state],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;

        if user_id.is_some() {
            conn.execute("DELETE FROM oauth_states WHERE state = ?1", params![state])
                .map_err(|e| e.to_string())?;
        }
        Ok(user_id)
    }

    pub fn upsert_page(
        &self,
        user_id: i64,
        page_id: &str,
        page_name: &str,
        page_access_token: &str,
        make_default: bool,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|_| "Database lock poisoned".to_string())?;
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pages WHERE user_id = ?1",
                params![user_id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;

        let should_default = make_default || count == 0;
        if should_default {
            conn.execute(
                "UPDATE pages SET is_default = 0 WHERE user_id = ?1",
                params![user_id],
            )
            .map_err(|e| e.to_string())?;
        }

        let default_flag = if should_default { 1 } else { 0 };
        conn.execute(
            "INSERT INTO pages (user_id, page_id, page_name, page_access_token, is_default, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, CURRENT_TIMESTAMP)
             ON CONFLICT(user_id, page_id) DO UPDATE SET
               page_name = excluded.page_name,
               page_access_token = excluded.page_access_token,
               is_default = CASE WHEN excluded.is_default = 1 THEN 1 ELSE pages.is_default END,
               updated_at = CURRENT_TIMESTAMP",
            params![user_id, page_id, page_name, page_access_token, default_flag],
        )
        .map_err(|e| e.to_string())?;

        Ok(())
    }

    pub fn list_pages_for_user(&self, user_id: i64) -> Result<Vec<LinkedPageSummary>, String> {
        let conn = self.conn.lock().map_err(|_| "Database lock poisoned".to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, page_id, page_name, is_default, updated_at
                 FROM pages
                 WHERE user_id = ?1
                 ORDER BY is_default DESC, id ASC",
            )
            .map_err(|e| e.to_string())?;

        let rows = stmt
            .query_map(params![user_id], |row| {
                Ok(LinkedPageSummary {
                    id: row.get(0)?,
                    page_id: row.get(1)?,
                    page_name: row.get(2)?,
                    is_default: row.get::<_, i64>(3)? == 1,
                    updated_at: row.get(4)?,
                })
            })
            .map_err(|e| e.to_string())?;

        let mut pages = Vec::new();
        for row in rows {
            pages.push(row.map_err(|e| e.to_string())?);
        }
        Ok(pages)
    }

    pub fn set_default_page(&self, user_id: i64, page_id: &str) -> Result<bool, String> {
        let conn = self.conn.lock().map_err(|_| "Database lock poisoned".to_string())?;
        let exists: Option<i64> = conn
            .query_row(
                "SELECT id FROM pages WHERE user_id = ?1 AND page_id = ?2",
                params![user_id, page_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;

        if exists.is_none() {
            return Ok(false);
        }

        conn.execute(
            "UPDATE pages SET is_default = 0 WHERE user_id = ?1",
            params![user_id],
        )
        .map_err(|e| e.to_string())?;

        conn.execute(
            "UPDATE pages SET is_default = 1 WHERE user_id = ?1 AND page_id = ?2",
            params![user_id, page_id],
        )
        .map_err(|e| e.to_string())?;

        Ok(true)
    }

    pub fn delete_page(&self, user_id: i64, page_id: &str) -> Result<bool, String> {
        let conn = self.conn.lock().map_err(|_| "Database lock poisoned".to_string())?;
        let affected = conn
            .execute(
                "DELETE FROM pages WHERE user_id = ?1 AND page_id = ?2",
                params![user_id, page_id],
            )
            .map_err(|e| e.to_string())?;

        if affected > 0 {
            let has_default: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM pages WHERE user_id = ?1 AND is_default = 1",
                    params![user_id],
                    |row| row.get(0),
                )
                .map_err(|e| e.to_string())?;

            if has_default == 0 {
                conn.execute(
                    "UPDATE pages SET is_default = 1
                     WHERE id = (SELECT id FROM pages WHERE user_id = ?1 ORDER BY id ASC LIMIT 1)",
                    params![user_id],
                )
                .map_err(|e| e.to_string())?;
            }
        }

        Ok(affected > 0)
    }

    /// Resolve a user's Page credentials (by explicit page_id, or their default page if None).
    pub fn resolve_page_credentials(
        &self,
        user_id: i64,
        requested_page_id: Option<&str>,
    ) -> Result<Option<LinkedPageCredentials>, String> {
        let conn = self.conn.lock().map_err(|_| "Database lock poisoned".to_string())?;
        if let Some(pid) = requested_page_id {
            conn.query_row(
                "SELECT page_id, page_name, page_access_token
                 FROM pages
                 WHERE user_id = ?1 AND page_id = ?2",
                params![user_id, pid],
                |row| {
                    Ok(LinkedPageCredentials {
                        page_id: row.get(0)?,
                        page_name: row.get(1)?,
                        page_access_token: row.get(2)?,
                    })
                },
            )
            .optional()
            .map_err(|e| e.to_string())
        } else {
            conn.query_row(
                "SELECT page_id, page_name, page_access_token
                 FROM pages
                 WHERE user_id = ?1
                 ORDER BY is_default DESC, id ASC
                 LIMIT 1",
                params![user_id],
                |row| {
                    Ok(LinkedPageCredentials {
                        page_id: row.get(0)?,
                        page_name: row.get(1)?,
                        page_access_token: row.get(2)?,
                    })
                },
            )
            .optional()
            .map_err(|e| e.to_string())
        }
    }
}

fn generate_token(prefix: &str) -> String {
    let mut bytes = [0u8; 24];
    rand::thread_rng().fill_bytes(&mut bytes);
    format!("{prefix}_{}", hex::encode(bytes))
}

fn hash_password(password: &str) -> Result<String, String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| format!("Failed to hash password: {e}"))
}

fn verify_password(password: &str, hash: &str) -> Result<(), String> {
    let parsed = PasswordHash::new(hash).map_err(|_| "Invalid password hash".to_string())?;
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .map_err(|_| "Invalid username or password".to_string())
}
