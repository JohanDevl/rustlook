//! The server itself: MCP over HTTP, on this computer only.
//!
//! Shaped after the one of rusty-teams (MIT, see `LICENSE-rusty-teams`).

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::middleware::from_fn_with_state;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::auth::{Door, guard};
use crate::hub::Hub;
use crate::tools::MailTools;

const MAX_REQUEST_BYTES: usize = 1024 * 1024;
/// How long the answers in flight are waited for when the server stops.
const FAREWELL: Duration = Duration::from_secs(1);

#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    #[error("port {0} is used by another program")]
    PortInUse(u16),
    #[error("cannot listen on port {port}: {source}")]
    Listen { port: u16, source: std::io::Error },
    #[error("the access token cannot be read or saved: {0}")]
    Token(#[from] std::io::Error),
}

/// A running server. Dropping it stops it too, without waiting.
pub struct Server {
    port: u16,
    stop: CancellationToken,
    task: JoinHandle<()>,
}

impl Server {
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Stops the server; its port is free afterwards.
    pub async fn shut_down(mut self) {
        self.stop.cancel();
        if tokio::time::timeout(FAREWELL, &mut self.task)
            .await
            .is_err()
        {
            self.task.abort();
            _ = (&mut self.task).await;
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.cancel();
        self.task.abort();
    }
}

/// Starts the server on `port` of 127.0.0.1. `0` takes any free port.
pub async fn start(hub: Arc<Hub>, port: u16, token: String) -> Result<Server, ServerError> {
    let listener = TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|source| match source.kind() {
            std::io::ErrorKind::AddrInUse => ServerError::PortInUse(port),
            _ => ServerError::Listen { port, source },
        })?;
    let port = listener
        .local_addr()
        .map_err(|source| ServerError::Listen { port, source })?
        .port();
    let door = Door { port, token };
    let stop = CancellationToken::new();
    let mut config = StreamableHttpServerConfig::default()
        .with_allowed_hosts(door.hosts())
        .with_allowed_origins(door.origins());
    config.cancellation_token = stop.child_token();
    config.max_request_body_bytes = MAX_REQUEST_BYTES;
    let service: StreamableHttpService<MailTools, LocalSessionManager> = StreamableHttpService::new(
        move || Ok(MailTools::new(hub.clone())),
        Default::default(),
        config,
    );
    let router = Router::new()
        .nest_service("/mcp", service)
        .layer(from_fn_with_state(door, guard));
    let stopped = stop.clone();
    let task = tokio::spawn(async move {
        let served = axum::serve(listener, router)
            .with_graceful_shutdown(stopped.cancelled_owned())
            .await;
        if let Err(error) = served {
            tracing::warn!(%error, "the MCP server stopped");
        }
    });
    Ok(Server { port, stop, task })
}
