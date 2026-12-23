/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// The Assistant Interface to a Dokime Host
//
// A client of the host beside the desktop views: it offers the host's own operations as Model Context
// Protocol tools and holds no tests, evidence or rules of its own.

/* === Modules === */

mod key;
mod payloads;
mod schema;
mod tools;

/* === Re-Exports === */

pub use key::Key;

/* === Imports === */

// Standard Library Imports
use std::{
    io,
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
};

// Third Party Imports
use axum::{
    Router,
    extract::Request,
    http::{StatusCode, header::AUTHORIZATION},
    middleware::{self, Next},
    response::IntoResponse,
};
use dokime_client_internal::{CallOptions, Client};
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, ListToolsResult, PaginatedRequestParams,
        ServerCapabilities, ServerConfig,
    },
    service::RequestContext,
    transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager},
};
use tokio::{net::TcpListener, task::JoinHandle};
use tokio_util::sync::CancellationToken;

/* === Constants === */

const PATH: &str = "/mcp";

const INSTRUCTIONS: &str = "Dokime runs hardware tests and keeps their evidence. \
A suite holds templates; a template with parameter values is a case; a cycle groups executions of cases. \
To run a test: suites_list, cases_create, cycles_create with the origins of those cases, executions_list for the cycle, \
executions_start, then executions_get until its state is sealed. \
Starting an execution can move real equipment, so confirm with the operator first. \
A waiting run may need an answer: see prompts_list. Lists return next_page_token; send it back as page.page_token.";

/* === Type Aliases === */

/// The host to call now, or none while the application is not connected to one.
pub type Connected = Arc<dyn Fn() -> Option<Host> + Send + Sync>;

/* === Structs === */

/// One host connection and what every call on it presents.
#[derive(Clone)]
pub struct Host {
    pub client: Client,
    pub context: CallOptions,
}

/// A running interface on this computer's loopback address.
pub struct Server {
    address: SocketAddr,
    stop: CancellationToken,
    task: JoinHandle<io::Result<()>>,
}

#[derive(Clone)]
struct Assistant {
    connected: Connected,
}

/* === Implementations === */

impl Server {
    /// Listens on `port` of the loopback address, or on a free one for zero, and admits only callers with `key`.
    pub async fn start(port: u16, key: Key, connected: Connected) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
        let address = listener.local_addr()?;
        let stop = CancellationToken::new();
        // Every Call Stands Alone, and No Web Page May Call: Browsers Always Send an Origin
        let mut config = StreamableHttpServerConfig::default().enforce_origin_validation();
        config.legacy_session_mode = false;
        config.json_response = true;
        config.cancellation_token = stop.clone();
        let assistant = Assistant { connected };
        let service = StreamableHttpService::new(move || Ok(assistant.clone()), Arc::new(LocalSessionManager::default()), config);
        let admit = middleware::from_fn(move |request: Request, next: Next| {
            let admitted = key.admits(request.headers().get(AUTHORIZATION).map(|value| value.as_bytes()));
            async move { if admitted { next.run(request).await } else { StatusCode::UNAUTHORIZED.into_response() } }
        });
        let router = Router::new().route_service(PATH, service).layer(admit);
        let stopped = stop.clone().cancelled_owned();
        let task = tokio::spawn(async move { axum::serve(listener, router).with_graceful_shutdown(stopped).await });
        Ok(Self { address, stop, task })
    }

    pub fn url(&self) -> String {
        format!("http://{}{PATH}", self.address)
    }

    /// Stops listening and waits for the calls in progress.
    pub async fn close(mut self) -> io::Result<()> {
        self.stop.cancel();
        (&mut self.task).await.map_err(io::Error::other)?
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl Assistant {
    fn host(&self) -> Result<Host, ErrorData> {
        (self.connected)().ok_or_else(|| ErrorData::internal_error("Connect Dokime to a Host First", None))
    }
}

impl ServerHandler for Assistant {
    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::new(ServerCapabilities::builder().enable_tools().build());
        info.server_info = Implementation::new("dokime", env!("CARGO_PKG_VERSION"));
        info.instructions = Some(INSTRUCTIONS.into());
        info
    }

    async fn list_tools(&self, _: Option<PaginatedRequestParams>, _: RequestContext<RoleServer>) -> Result<ListToolsResult, ErrorData> {
        let tools = tools::list(&self.host()?).await.map_err(|status| ErrorData::internal_error(reason(&status).to_owned(), None))?;
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(&self, request: CallToolRequestParams, _: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
        // A Refusal Is a Result, So the Assistant Reads the Reason and Corrects Its Call
        let result = match tools::call(&self.host()?, &request.name, request.arguments.unwrap_or_default()).await {
            Ok(reply) => CallToolResult::success(vec![ContentBlock::text(reply)]),
            Err(status) => CallToolResult::error(vec![ContentBlock::text(reason(&status).to_owned())]),
        };
        Ok(result.into())
    }
}

/* === Private Functions === */

/// What went wrong, without the generic invocation every tool call travels through.
fn reason(status: &tonic::Status) -> &str {
    status.message().strip_prefix("Call invocations.create: ").unwrap_or(status.message())
}
