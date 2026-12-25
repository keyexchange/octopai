//! Structured, leak-free HTTP API errors. Internal/SQL details are logged server-side only.

use crate::state::StopReason;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
}

impl ApiError {
    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code: "invalid_input",
            message: msg.into(),
        }
    }
    pub fn unauthorized(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            code: "unauthorized",
            message: msg.into(),
        }
    }
    pub fn forbidden(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            code: "forbidden",
            message: msg.into(),
        }
    }
    pub fn csrf() -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            code: "csrf_failed",
            message: "Missing or invalid CSRF token. Refresh and try again.".into(),
        }
    }
    pub fn not_found(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: msg.into(),
        }
    }
    pub fn conflict(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            code: "conflict",
            message: msg.into(),
        }
    }
    pub fn rate_limited() -> Self {
        Self {
            status: StatusCode::TOO_MANY_REQUESTS,
            code: "rate_limited",
            message: "Too many requests. Please pause briefly and retry.".into(),
        }
    }
    pub fn too_many_streams(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::TOO_MANY_REQUESTS,
            code: "too_many_streams",
            message: msg.into(),
        }
    }
    pub fn mandate_exceeded(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            code: "mandate_exceeded",
            message: msg.into(),
        }
    }
    pub fn spend_limit(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            code: "spend_limit_reached",
            message: msg.into(),
        }
    }
    pub fn background_slots_full() -> Self {
        Self {
            message: "All background task slots are in use. Try again when one has finished."
                .into(),
            ..Self::rate_limited()
        }
    }
    pub fn memory_search_busy() -> Self {
        Self {
            message: "Too many memory searches are running. Try again shortly.".into(),
            ..Self::rate_limited()
        }
    }
    pub fn upstream(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_GATEWAY,
            code: "upstream_error",
            message: msg.into(),
        }
    }
    pub fn internal(context: &str, err: impl std::fmt::Display) -> Self {
        tracing::error!(context, error = %err, "internal server error");
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: "internal_error",
            message: "An unexpected server error occurred.".into(),
        }
    }
}

impl From<StopReason> for ApiError {
    fn from(reason: StopReason) -> Self {
        let (code, message) = match reason {
            StopReason::Cancelled => ("task_cancelled", "The task was cancelled."),
            StopReason::Shutdown => (
                "task_interrupted",
                "The node is shutting down. The task was stopped and its fee refunded.",
            ),
        };
        Self {
            status: StatusCode::CONFLICT,
            code,
            message: message.into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(json!({
                "error": {
                    "code": self.code,
                    "message": self.message,
                }
            })),
        )
            .into_response()
    }
}

pub type ApiResult<T> = Result<T, ApiError>;
