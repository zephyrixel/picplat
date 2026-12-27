use crate::{
    config::AppConfig,
    error::{api_error, ApiResult},
};
use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use chrono::{Duration, Utc};
use cookie::{Cookie, SameSite};
use rand_core::OsRng;
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    fs,
    path::Path,
    sync::Mutex,
    time::{Duration as StdDuration, Instant},
};
use uuid::Uuid;

const SESSION_COOKIE: &str = "picplat_session";
const CSRF_COOKIE: &str = "picplat_csrf";

#[derive(Clone, Debug)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub quota_bytes: u64,
    pub quota_files: u64,
    pub used_bytes: u64,
    pub used_files: u64,
}

#[derive(Clone, Debug)]
pub struct Identity {
    pub user: User,
    pub via_token: bool,
    pub csrf: Option<String>,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct TokenInfo {
    pub id: i64,
    pub name: String,
    pub created_at: String,
}

#[derive(Debug)]
struct RateWindow {
    hits: VecDeque<Instant>,
}

pub struct AuthStore {
    connection: Mutex<Connection>,
    cookie_secure: bool,
    session_hours: i64,
    upload_limit: u32,
    api_limit: u32,
    login_limit: u32,
    rate_windows: Mutex<HashMap<String, RateWindow>>,
}

impl AuthStore {
    pub fn open(config: &AppConfig) -> anyhow::Result<Option<Self>> {
        if !config.auth_enabled {
            return Ok(None);
        }
        let path = Path::new(&config.auth_db_path);
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            fs::create_dir_all(parent)?;
        }
        let connection = Connection::open(path)?;
        connection.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA journal_mode = WAL;
             PRAGMA busy_timeout = 5000;
             CREATE TABLE IF NOT EXISTS users (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                username TEXT NOT NULL UNIQUE,
                password_hash TEXT NOT NULL,
                quota_bytes INTEGER NOT NULL DEFAULT 0,
                quota_files INTEGER NOT NULL DEFAULT 0,
                used_bytes INTEGER NOT NULL DEFAULT 0,
                used_files INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS api_tokens (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                name TEXT NOT NULL,
                token_hash TEXT NOT NULL UNIQUE,
                created_at TEXT NOT NULL,
                last_used_at TEXT
             );
             CREATE TABLE IF NOT EXISTS sessions (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                session_hash TEXT NOT NULL UNIQUE,
                csrf_hash TEXT NOT NULL,
                expires_at TEXT NOT NULL,
                created_at TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS audit_log (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                user_id INTEGER,
                event TEXT NOT NULL,
                details TEXT NOT NULL DEFAULT '{}',
                created_at TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS sessions_expiry_idx ON sessions(expires_at);
             CREATE INDEX IF NOT EXISTS audit_log_created_idx ON audit_log(created_at);",
        )?;
        let user_count: i64 =
            connection.query_row("SELECT COUNT(*) FROM users", [], |row| row.get(0))?;
        if user_count == 0 {
            let username = config.bootstrap_username.as_deref().ok_or_else(|| anyhow::anyhow!("AUTH_ADMIN_USERNAME is required when authentication is enabled for a new database"))?;
            let password = config.bootstrap_password.as_deref().ok_or_else(|| anyhow::anyhow!("AUTH_ADMIN_PASSWORD is required when authentication is enabled for a new database"))?;
            if username.trim().is_empty() || password.is_empty() {
                return Err(anyhow::anyhow!(
                    "bootstrap account credentials cannot be empty"
                ));
            }
            let hash = hash_password(password)?;
            connection.execute(
                "INSERT INTO users (username,password_hash,quota_bytes,quota_files,created_at) VALUES (?1,?2,?3,?4,?5)",
                params![username.trim(), hash, config.user_quota_bytes as i64, config.user_quota_files as i64, Utc::now().to_rfc3339()],
            )?;
        }
        Ok(Some(Self {
            connection: Mutex::new(connection),
            cookie_secure: config.auth_cookie_secure,
            session_hours: config.auth_session_hours,
            upload_limit: config.rate_limit_upload,
            api_limit: config.rate_limit_api,
            login_limit: config.rate_limit_login,
            rate_windows: Mutex::new(HashMap::new()),
        }))
    }

    pub fn login(&self, username: &str, password: &str) -> ApiResult<(User, String, String)> {
        let user = {
            let connection = self.connection.lock().map_err(|_| {
                api_error(
                    axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                    "账户存储暂不可用",
                )
            })?;
            connection.query_row(
                "SELECT id,username,password_hash,quota_bytes,quota_files,used_bytes,used_files FROM users WHERE username=?1",
                params![username],
                |row| Ok((
                    row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?, row.get::<_, i64>(4)?, row.get::<_, i64>(5)?, row.get::<_, i64>(6)?,
                )),
            ).optional().map_err(|_| api_error(axum::http::StatusCode::INTERNAL_SERVER_ERROR, "账户存储暂不可用"))?
        };
        let Some((
            id,
            found_username,
            password_hash,
            quota_bytes,
            quota_files,
            used_bytes,
            used_files,
        )) = user
        else {
            self.audit(
                None,
                "login_failed",
                serde_json::json!({"reason":"unknown_user"}),
            );
            return Err(api_error(
                axum::http::StatusCode::UNAUTHORIZED,
                "用户名或密码错误",
            ));
        };
        let parsed = PasswordHash::new(&password_hash).map_err(|_| {
            api_error(
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                "账户密码哈希无效",
            )
        })?;
        if Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_err()
        {
            self.audit(
                Some(id),
                "login_failed",
                serde_json::json!({"reason":"invalid_password"}),
            );
            return Err(api_error(
                axum::http::StatusCode::UNAUTHORIZED,
                "用户名或密码错误",
            ));
        }
        let session = random_value();
        let csrf = random_value();
        let now = Utc::now();
        let expires = now + Duration::hours(self.session_hours.max(1));
        let connection = self.connection.lock().map_err(|_| {
            api_error(
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                "账户存储暂不可用",
            )
        })?;
        connection.execute(
            "INSERT INTO sessions (user_id,session_hash,csrf_hash,expires_at,created_at) VALUES (?1,?2,?3,?4,?5)",
            params![id, hash_value(&session), hash_value(&csrf), expires.to_rfc3339(), now.to_rfc3339()],
        ).map_err(|_| api_error(axum::http::StatusCode::INTERNAL_SERVER_ERROR, "无法创建登录会话"))?;
        drop(connection);
        self.audit(Some(id), "login", serde_json::json!({}));
        Ok((
            User {
                id,
                username: found_username,
                quota_bytes: quota_bytes.max(0) as u64,
                quota_files: quota_files.max(0) as u64,
                used_bytes: used_bytes.max(0) as u64,
                used_files: used_files.max(0) as u64,
            },
            session,
            csrf,
        ))
    }

    pub fn identity_from_headers(
        &self,
        headers: &axum::http::HeaderMap,
    ) -> ApiResult<Option<Identity>> {
        if let Some(value) = headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
        {
            if let Some(token) = value
                .strip_prefix("Bearer ")
                .or_else(|| value.strip_prefix("bearer "))
            {
                if let Some(user) = self.user_for_token(token.trim())? {
                    return Ok(Some(Identity {
                        user,
                        via_token: true,
                        csrf: None,
                    }));
                }
            }
        }
        let Some(session) = cookie_value(headers, SESSION_COOKIE) else {
            return Ok(None);
        };
        let connection = self.connection.lock().map_err(|_| {
            api_error(
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                "账户存储暂不可用",
            )
        })?;
        let found = connection.query_row(
            "SELECT u.id,u.username,u.quota_bytes,u.quota_files,u.used_bytes,u.used_files,s.csrf_hash,s.expires_at FROM sessions s JOIN users u ON u.id=s.user_id WHERE s.session_hash=?1",
            params![hash_value(&session)],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, i64>(2)?, row.get::<_, i64>(3)?, row.get::<_, i64>(4)?, row.get::<_, i64>(5)?, row.get::<_, String>(6)?, row.get::<_, String>(7)?)),
        ).optional().map_err(|_| api_error(axum::http::StatusCode::INTERNAL_SERVER_ERROR, "账户存储暂不可用"))?;
        let Some((
            id,
            username,
            quota_bytes,
            quota_files,
            used_bytes,
            used_files,
            csrf_hash,
            expires_at,
        )) = found
        else {
            return Ok(None);
        };
        if expires_at <= Utc::now().to_rfc3339() {
            let _ = connection.execute(
                "DELETE FROM sessions WHERE session_hash=?1",
                params![hash_value(&session)],
            );
            return Ok(None);
        }
        let csrf = cookie_value(headers, CSRF_COOKIE);
        let user = User {
            id,
            username,
            quota_bytes: quota_bytes.max(0) as u64,
            quota_files: quota_files.max(0) as u64,
            used_bytes: used_bytes.max(0) as u64,
            used_files: used_files.max(0) as u64,
        };
        if csrf
            .as_deref()
            .is_none_or(|value| hash_value(value) != csrf_hash)
        {
            return Ok(Some(Identity {
                user,
                via_token: false,
                csrf: None,
            }));
        }
        Ok(Some(Identity {
            user,
            via_token: false,
            csrf,
        }))
    }

    pub fn csrf_valid(&self, identity: &Identity, headers: &axum::http::HeaderMap) -> bool {
        if identity.via_token {
            return true;
        }
        let Some(expected) = identity.csrf.as_deref() else {
            return false;
        };
        headers
            .get("x-csrf-token")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value == expected)
    }

    pub fn logout(&self, headers: &axum::http::HeaderMap) {
        if let Some(session) = cookie_value(headers, SESSION_COOKIE) {
            if let Ok(connection) = self.connection.lock() {
                let _ = connection.execute(
                    "DELETE FROM sessions WHERE session_hash=?1",
                    params![hash_value(&session)],
                );
            }
        }
    }

    fn user_for_token(&self, token: &str) -> ApiResult<Option<User>> {
        let connection = self.connection.lock().map_err(|_| {
            api_error(
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                "账户存储暂不可用",
            )
        })?;
        connection.query_row(
            "SELECT u.id,u.username,u.quota_bytes,u.quota_files,u.used_bytes,u.used_files FROM api_tokens t JOIN users u ON u.id=t.user_id WHERE t.token_hash=?1",
            params![hash_value(token)],
            |row| Ok(User { id: row.get(0)?, username: row.get(1)?, quota_bytes: row.get::<_, i64>(2)?.max(0) as u64, quota_files: row.get::<_, i64>(3)?.max(0) as u64, used_bytes: row.get::<_, i64>(4)?.max(0) as u64, used_files: row.get::<_, i64>(5)?.max(0) as u64 }),
        ).optional().map_err(|_| api_error(axum::http::StatusCode::INTERNAL_SERVER_ERROR, "账户存储暂不可用"))
    }

    pub fn create_token(&self, user_id: i64, name: &str) -> ApiResult<(TokenInfo, String)> {
        let token = random_value();
        let now = Utc::now().to_rfc3339();
        let token_name: String = name.trim().chars().take(80).collect();
        if token_name.is_empty() {
            return Err(api_error(
                axum::http::StatusCode::BAD_REQUEST,
                "Token 名称不能为空",
            ));
        }
        let connection = self.connection.lock().map_err(|_| {
            api_error(
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                "账户存储暂不可用",
            )
        })?;
        connection
            .execute(
                "INSERT INTO api_tokens (user_id,name,token_hash,created_at) VALUES (?1,?2,?3,?4)",
                params![user_id, token_name, hash_value(&token), now],
            )
            .map_err(|_| api_error(axum::http::StatusCode::BAD_REQUEST, "无法创建 Token"))?;
        let id = connection.last_insert_rowid();
        drop(connection);
        self.audit(
            Some(user_id),
            "token_created",
            serde_json::json!({"token_id":id,"name":token_name}),
        );
        Ok((
            TokenInfo {
                id,
                name: token_name,
                created_at: now,
            },
            token,
        ))
    }

    pub fn list_tokens(&self, user_id: i64) -> ApiResult<Vec<TokenInfo>> {
        let connection = self.connection.lock().map_err(|_| {
            api_error(
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                "账户存储暂不可用",
            )
        })?;
        let mut statement = connection
            .prepare("SELECT id,name,created_at FROM api_tokens WHERE user_id=?1 ORDER BY id DESC")
            .map_err(|_| {
                api_error(
                    axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                    "账户存储暂不可用",
                )
            })?;
        let rows = statement
            .query_map(params![user_id], |row| {
                Ok(TokenInfo {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    created_at: row.get(2)?,
                })
            })
            .map_err(|_| {
                api_error(
                    axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                    "账户存储暂不可用",
                )
            })?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn revoke_token(&self, user_id: i64, token_id: i64) -> ApiResult<()> {
        let connection = self.connection.lock().map_err(|_| {
            api_error(
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                "账户存储暂不可用",
            )
        })?;
        let changed = connection
            .execute(
                "DELETE FROM api_tokens WHERE user_id=?1 AND id=?2",
                params![user_id, token_id],
            )
            .map_err(|_| {
                api_error(
                    axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                    "账户存储暂不可用",
                )
            })?;
        drop(connection);
        if changed == 0 {
            return Err(api_error(axum::http::StatusCode::NOT_FOUND, "Token 不存在"));
        }
        self.audit(
            Some(user_id),
            "token_revoked",
            serde_json::json!({"token_id":token_id}),
        );
        Ok(())
    }

    pub fn reserve_quota(&self, user_id: i64, bytes: u64) -> ApiResult<()> {
        let mut connection = self.connection.lock().map_err(|_| {
            api_error(
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                "账户存储暂不可用",
            )
        })?;
        let transaction = connection.transaction().map_err(|_| {
            api_error(
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                "账户存储暂不可用",
            )
        })?;
        let (quota_bytes, quota_files, used_bytes, used_files): (i64, i64, i64, i64) = transaction
            .query_row(
                "SELECT quota_bytes,quota_files,used_bytes,used_files FROM users WHERE id=?1",
                params![user_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .map_err(|_| api_error(axum::http::StatusCode::UNAUTHORIZED, "账户不存在"))?;
        if quota_bytes > 0 && (used_bytes as u64).saturating_add(bytes) > quota_bytes as u64 {
            return Err(api_error(
                axum::http::StatusCode::PAYLOAD_TOO_LARGE,
                format!("已超过账户容量配额（{}）", format_bytes(quota_bytes as u64)),
            ));
        }
        if quota_files > 0 && used_files >= quota_files {
            return Err(api_error(
                axum::http::StatusCode::PAYLOAD_TOO_LARGE,
                format!("已超过账户文件数配额（{} 个）", quota_files),
            ));
        }
        transaction
            .execute(
                "UPDATE users SET used_bytes=used_bytes+?1,used_files=used_files+1 WHERE id=?2",
                params![bytes as i64, user_id],
            )
            .map_err(|_| {
                api_error(
                    axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                    "无法更新账户配额",
                )
            })?;
        transaction.commit().map_err(|_| {
            api_error(
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                "无法更新账户配额",
            )
        })?;
        Ok(())
    }

    pub fn release_quota(&self, user_id: i64, bytes: u64) {
        if let Ok(connection) = self.connection.lock() {
            let _ = connection.execute("UPDATE users SET used_bytes=MAX(0,used_bytes-?1),used_files=MAX(0,used_files-1) WHERE id=?2", params![bytes as i64,user_id]);
        }
    }

    pub fn audit(&self, user_id: Option<i64>, event: &str, details: serde_json::Value) {
        if let Ok(connection) = self.connection.lock() {
            let _ = connection.execute(
                "INSERT INTO audit_log (user_id,event,details,created_at) VALUES (?1,?2,?3,?4)",
                params![user_id, event, details.to_string(), Utc::now().to_rfc3339()],
            );
        }
    }

    pub fn allow_rate(&self, kind: &str, key: &str) -> bool {
        let limit = match kind {
            "login" => self.login_limit,
            "upload" => self.upload_limit,
            _ => self.api_limit,
        };
        if limit == 0 {
            return true;
        }
        let now = Instant::now();
        let mut windows = match self.rate_windows.lock() {
            Ok(value) => value,
            Err(_) => return false,
        };
        if windows.len() > 10_000 {
            windows.retain(|_, window| {
                window
                    .hits
                    .back()
                    .is_some_and(|hit| now.duration_since(*hit) < StdDuration::from_secs(60))
            });
        }
        let window = windows
            .entry(format!("{kind}:{key}"))
            .or_insert_with(|| RateWindow {
                hits: VecDeque::new(),
            });
        while window
            .hits
            .front()
            .is_some_and(|hit| now.duration_since(*hit) >= StdDuration::from_secs(60))
        {
            window.hits.pop_front();
        }
        if window.hits.len() >= limit as usize {
            return false;
        }
        window.hits.push_back(now);
        true
    }

    pub fn session_cookie(&self, value: &str) -> String {
        make_cookie(SESSION_COOKIE, value, self.cookie_secure, true, None)
    }
    pub fn csrf_cookie(&self, value: &str) -> String {
        make_cookie(CSRF_COOKIE, value, self.cookie_secure, false, None)
    }
    pub fn clear_session_cookie(&self) -> String {
        make_cookie(SESSION_COOKIE, "", self.cookie_secure, true, Some(0))
    }
    pub fn clear_csrf_cookie(&self) -> String {
        make_cookie(CSRF_COOKIE, "", self.cookie_secure, false, Some(0))
    }
}

fn make_cookie(
    name: &str,
    value: &str,
    secure: bool,
    http_only: bool,
    max_age: Option<i64>,
) -> String {
    let mut cookie = Cookie::build((name, value.to_owned()))
        .path("/")
        .same_site(SameSite::Lax)
        .http_only(http_only);
    if secure {
        cookie = cookie.secure(true);
    }
    if let Some(max_age) = max_age {
        cookie = cookie.max_age(cookie::time::Duration::seconds(max_age));
    }
    cookie.build().to_string()
}

fn cookie_value(headers: &axum::http::HeaderMap, name: &str) -> Option<String> {
    headers
        .get(axum::http::header::COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| {
            value.split(';').find_map(|part| {
                let (key, val) = part.trim().split_once('=')?;
                (key == name).then(|| val.to_owned())
            })
        })
}

fn hash_password(password: &str) -> anyhow::Result<String> {
    Argon2::default()
        .hash_password(password.as_bytes(), &SaltString::generate(&mut OsRng))
        .map(|hash| hash.to_string())
        .map_err(|error| anyhow::anyhow!("password hash failed: {error:?}"))
}
fn hash_value(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}
fn random_value() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}
fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / 1024.0 / 1024.0)
    } else {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn password_and_token_values_are_only_stored_as_hashes() {
        let dir = tempdir().unwrap();
        let config = AppConfig::test_auth_defaults(dir.path().join("accounts.sqlite"));
        let store = AuthStore::open(&config).unwrap().unwrap();
        let username = config.bootstrap_username.as_ref().unwrap();
        let password = config.bootstrap_password.as_ref().unwrap();
        let (user, _, _) = store.login(username, password).unwrap();
        let (_, token) = store.create_token(user.id, "automation").unwrap();
        let db = Connection::open(config.auth_db_path).unwrap();
        let password_hash: String = db
            .query_row("SELECT password_hash FROM users", [], |r| r.get(0))
            .unwrap();
        let token_hash: String = db
            .query_row("SELECT token_hash FROM api_tokens", [], |r| r.get(0))
            .unwrap();
        assert!(!password_hash.contains(password));
        assert!(!token_hash.contains(&token));
        assert_eq!(token_hash, hash_value(&token));
    }

    #[test]
    fn quota_and_rate_limits_are_enforced() {
        let dir = tempdir().unwrap();
        let config = AppConfig::test_auth_defaults(dir.path().join("accounts.sqlite"));
        let store = AuthStore::open(&config).unwrap().unwrap();
        let user = store
            .login(
                config.bootstrap_username.as_ref().unwrap(),
                config.bootstrap_password.as_ref().unwrap(),
            )
            .unwrap()
            .0;
        store.reserve_quota(user.id, 5).unwrap();
        assert!(store.reserve_quota(user.id, 1).is_err());
        store.release_quota(user.id, 5);
        store.reserve_quota(user.id, 5).unwrap();
        assert!(store.allow_rate("upload", "runtime-key"));
        assert!(!store.allow_rate("upload", "runtime-key"));
    }
}
