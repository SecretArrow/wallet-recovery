//! Error type shared across the engine.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum WrError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),

    #[error("invalid charset: {0}")]
    InvalidCharset(String),

    #[error("invalid search space: {0}")]
    InvalidSearchSpace(String),

    #[error("wallet error: {0}")]
    Wallet(String),

    #[error("state error: {0}")]
    State(String),

    #[error("engine error: {0}")]
    Engine(String),
}

pub type WrResult<T> = Result<T, WrError>;
