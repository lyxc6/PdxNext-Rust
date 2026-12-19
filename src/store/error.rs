//! Errors raised by the unified store.

use crate::contracts::{AppError, ErrorKind};
use std::fmt;

/// Low-level store failure.
///
/// Repositories surface these as [`AppError`] through [`StoreError::into_app`];
/// callers that need to distinguish "retry later" from a real failure match on
/// [`StoreError::Busy`] first.
#[derive(Debug)]
pub enum StoreError {
    /// SQLite reported an error.
    Sqlite(rusqlite::Error),
    /// Filesystem error while opening, backing up or migrating the database.
    Io(std::io::Error),
    /// A stored JSON document or a migration input could not be parsed.
    Json(serde_json::Error),
    /// The database file is locked by another process or connection.
    Busy,
    /// The background writer thread is gone.
    WorkerClosed,
    /// A schema or data migration failed; the transaction was rolled back.
    Migration(String),
    /// The caller passed inconsistent data.
    Invalid(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(error) => write!(f, "sqlite: {error}"),
            Self::Io(error) => write!(f, "io: {error}"),
            Self::Json(error) => write!(f, "json: {error}"),
            Self::Busy => f.write_str("数据库忙，请重试"),
            Self::WorkerClosed => f.write_str("数据库写线程已退出"),
            Self::Migration(message) => write!(f, "迁移失败: {message}"),
            Self::Invalid(message) => write!(f, "无效数据: {message}"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        match &error {
            rusqlite::Error::SqliteFailure(code, _)
                if code.code == rusqlite::ErrorCode::DatabaseBusy
                    || code.code == rusqlite::ErrorCode::DatabaseLocked =>
            {
                Self::Busy
            }
            _ => Self::Sqlite(error),
        }
    }
}

impl From<std::io::Error> for StoreError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<serde_json::Error> for StoreError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

impl StoreError {
    /// Whether retrying the same operation later may succeed.
    pub fn retryable(&self) -> bool {
        matches!(self, Self::Busy)
    }

    /// Map to the product error type used by pages and services.
    pub fn into_app(self) -> AppError {
        let kind = match &self {
            Self::Busy => ErrorKind::Conflict,
            Self::Invalid(_) | Self::Json(_) => ErrorKind::InvalidData,
            Self::Io(_) => ErrorKind::Io,
            Self::Migration(_) => ErrorKind::Io,
            Self::Sqlite(_) | Self::WorkerClosed => ErrorKind::Io,
        };
        AppError::new(kind, self.to_string())
    }
}

impl From<StoreError> for AppError {
    fn from(error: StoreError) -> Self {
        error.into_app()
    }
}
