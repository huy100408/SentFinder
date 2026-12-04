//! Local HTTP transports for the MCP server:
//! - legacy SSE: `GET /sse` (sends an `endpoint` event) + `POST /message?session=<id>`
//! - streamable HTTP: `POST /mcp` returning the JSON-RPC response directly.
//! Binds to loopback only; agents on this machine connect, other machines sync via iroh.

use crate::mcp::McpServer;
use anyhow::{Result, bail};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::{Mutex, mpsc};
use tokio_stream::wrappers::UnboundedReceiverStream;

#[derive(Clone)]
struct AppState {
    server: Arc<McpServer>,
    sessions: Arc<Mutex<HashMap<String, mpsc::UnboundedSender<Result<Event, Infallible>>>>>,
}

#[derive(Deserialize)]
struct SessionQuery {
    session: Option<String>,
    #[serde(rename = "sessionId")]
    session_id: Option<String>,
}

pub fn router(server: Arc<McpServer>) -> Router {
    let state = AppState { server, sessions: Arc::new(Mutex::new(HashMap::new())) };
    Router::new()
        .route("/sse", get(sse_handler))
        .route("/message", post(message_handler))
        .route("/mcp", post(streamable_handler))
        .with_state(state)
}

/// Serve on `addr` (must be a loopback address) until the process exits.
pub async fn serve(server: Arc<McpServer>, addr: SocketAddr) -> Result<()> {
    if !addr.ip().is_loopback() {
        bail!("refusing to expose the MCP server on non-loopback address {addr}");
    }
    let listener = tokio::net::TcpListener::bind(addr).await?;
    eprintln!("sentfinder MCP (SSE) listening on http://{addr}/sse  (streamable HTTP: http://{addr}/mcp)");
    axum::serve(listener, router(server)).await?;
    Ok(())
}

async fn sse_handler(State(st): State<AppState>) -> impl IntoResponse {
    let id = uuid::Uuid::new_v4().simple().to_string();
    let (tx, rx) = mpsc::unbounded_channel();
    let _ = tx.send(Ok(Event::default().event("endpoint").data(format!("/message?session={id}"))));
    st.sessions.lock().await.insert(id, tx);
    Sse::new(UnboundedReceiverStream::new(rx)).keep_alive(KeepAlive::default())
}

async fn message_handler(
    State(st): State<AppState>,
    Query(q): Query<SessionQuery>,
    Json(msg): Json<Value>,
) -> Response {
    let Some(id) = q.session.or(q.session_id) else {
        return (StatusCode::BAD_REQUEST, "missing session").into_response();
    };
    let Some(tx) = st.sessions.lock().await.get(&id).cloned() else {
        return (StatusCode::NOT_FOUND, "unknown session").into_response();
    };
    if let Some(reply) = st.server.handle(msg).await {
        if tx.send(Ok(Event::default().event("message").data(reply.to_string()))).is_err() {
            st.sessions.lock().await.remove(&id);
            return (StatusCode::GONE, "session closed").into_response();
        }
    }
    StatusCode::ACCEPTED.into_response()
}

async fn streamable_handler(State(st): State<AppState>, Json(msg): Json<Value>) -> Response {
    match st.server.handle(msg).await {
        Some(reply) => Json(reply).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}
