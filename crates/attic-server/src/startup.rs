use crate::*;
use std::sync::RwLock;

#[derive(Clone)]
pub(crate) struct StartupServer {
    spec_advertised: bool,
    state: Arc<RwLock<State>>,
    initialization: Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
}

enum State {
    Initializing,
    Ready(Box<AtticServer>),
    Failed(Value),
    Stopping,
}

fn initialization_failure(error: &anyhow::Error) -> Value {
    let mut failure = json!({
        "status": "failed",
        "content_available": false,
        "retryable": false,
        "error": format!("{error:#}"),
        "process_id": std::process::id(),
        "recovery": "Preserve database, WAL and SHM files; inspect startup diagnostics before restarting."
    });
    for cause in error.chain() {
        if let Some(StorageError::SqliteConnectionIo {
            source,
            path,
            operation,
            os_error,
            attempts,
        }) = cause.downcast_ref::<StorageError>()
            && let rusqlite::Error::SqliteFailure(code, _) = source.as_ref()
        {
            failure["database_path"] = json!(path);
            failure["operation"] = json!(operation);
            failure["os_error"] = json!(os_error);
            failure["os_error_source"] = json!("thread_last_os_error; not SQLite VFS errno");
            failure["attempts"] = json!(attempts);
            failure["sqlite_extended_code"] = json!(code.extended_code);
            failure["sqlite_primary_code"] = json!(code.extended_code & 0xff);
            if code.extended_code == rusqlite::ffi::SQLITE_IOERR_TRUNCATE {
                failure["code"] = json!("SQLITE_IOERR_TRUNCATE");
                if *attempts > 1 {
                    failure["recovery"] = json!(
                        "Connection setup retries exhausted. Preserve database, WAL and SHM files; inspect file-sharing/storage conditions before restarting."
                    );
                }
            }
            break;
        }
        if let Some(rusqlite::Error::SqliteFailure(code, _)) =
            cause.downcast_ref::<rusqlite::Error>()
        {
            failure["sqlite_extended_code"] = json!(code.extended_code);
            failure["sqlite_primary_code"] = json!(code.extended_code & 0xff);
        }
    }
    failure
}

fn spec_advertised(db_path: &Path) -> bool {
    match std::fs::read_to_string(attic_core::sibling(db_path, "attic.toml")) {
        Ok(text) => attic_core::AtticConfig::parse_str(&text).is_ok_and(|cfg| cfg.planning.enabled),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            attic_core::config::PlanningConfig::default().enabled
        }
        Err(_) => false,
    }
}

impl StartupServer {
    pub(crate) fn start(db_path: &Path, paths: &attic_core::AtticPaths) -> Self {
        let spec_advertised = spec_advertised(db_path);
        let db_path = db_path.to_path_buf();
        let paths = paths.clone();
        let mut server = Self::initialize(move || build_server_and_enricher(&db_path, &paths));
        server.spec_advertised = spec_advertised;
        server
    }

    fn initialize(
        initialize: impl FnOnce() -> anyhow::Result<AtticServer> + Send + 'static,
    ) -> Self {
        let state = Arc::new(RwLock::new(State::Initializing));
        let shared = state.clone();
        let initialization = tokio::spawn(async move {
            let result = tokio::task::spawn_blocking(initialize).await;
            let next = match result {
                Ok(Ok(server)) => State::Ready(Box::new(server)),
                Ok(Err(error)) => {
                    error!("index initialization failed; content unavailable: {error:#}");
                    State::Failed(initialization_failure(&error))
                }
                Err(error) => {
                    error!("index initialization task failed: {error}");
                    State::Failed(initialization_failure(
                        &anyhow::Error::new(error).context("initialization task failed"),
                    ))
                }
            };
            *shared.write().unwrap_or_else(|e| e.into_inner()) = next;
        });
        Self {
            spec_advertised: false,
            state,
            initialization: Arc::new(Mutex::new(Some(initialization))),
        }
    }

    pub(crate) fn refresh_resources(&self) {
        if let State::Ready(server) = &*self.state.read().unwrap_or_else(|e| e.into_inner())
            && let Some(monitor) = &server.resource_monitor
        {
            monitor.refresh_process_memory();
            let _ = monitor.guidance_pressure();
        }
    }

    fn engine(&self) -> Result<AtticServer, Value> {
        match &*self.state.read().unwrap_or_else(|e| e.into_inner()) {
            State::Ready(server) => Ok(server.as_ref().clone()),
            State::Initializing => Err(json!({
                "status": "initializing",
                "content_available": false,
                "retryable": true,
                "retry_after_ms": 1000,
                "message": "Verifying local indexes. MCP remains connected; content is not served before verification completes."
            })),
            State::Failed(failure) => Err(failure.clone()),
            State::Stopping => Err(json!({
                "status": "stopping",
                "content_available": false,
                "retryable": true,
            })),
        }
    }

    pub(crate) async fn shutdown(&self, reason: &str) {
        let initialization = self
            .initialization
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(task) = initialization
            && let Err(error) = task.await
        {
            warn!("initialization join failed during shutdown: {error}");
        }
        let previous = {
            let mut state = self.state.write().unwrap_or_else(|e| e.into_inner());
            std::mem::replace(&mut *state, State::Stopping)
        };
        if let State::Ready(server) = previous {
            let handles = ShutdownHandles::capture(&server);
            run_shutdown_sequence(handles, reason).await;
        }
    }
}

impl ServerHandler for StartupServer {
    fn get_info(&self) -> InitializeResult {
        server_info(self.spec_advertised)
    }

    async fn list_tools(
        &self,
        request: Option<PaginatedRequestParams>,
        cx: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        if let Ok(server) = self.engine() {
            return server.list_tools(request, cx).await;
        }
        let mut tools = listed_tools(self.spec_advertised);
        if self.spec_advertised {
            tools.push(spec_tool::tool());
        }
        Ok(ListToolsResult {
            tools,
            ..Default::default()
        })
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        cx: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        if request.name.as_ref() == "logging" {
            let args = request.arguments.unwrap_or_default().into_iter().collect();
            return Ok(match AtticServer::handle_logging(&args) {
                Ok(result) => result,
                Err(error) => CallToolResult::error(vec![ContentBlock::text(error.to_string())]),
            }
            .into());
        }
        match self.engine() {
            Ok(server) => server.call_tool(request, cx).await,
            Err(state) => {
                let content = vec![ContentBlock::text(state.to_string())];
                Ok(if request.name.as_ref() == "status" {
                    CallToolResult::success(content)
                } else {
                    CallToolResult::error(content)
                }
                .into())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rmcp::ServiceExt;

    #[test]
    fn initialization_failure_preserves_typed_sqlite_diagnostics() {
        let error = anyhow::Error::new(ServerError::Storage(StorageError::SqliteConnectionIo {
            source: Box::new(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_IOERR_TRUNCATE),
                None,
            )),
            path: "catalog.db".into(),
            operation: "configure connection pragmas",
            os_error: Some(1224),
            attempts: 5,
        }))
        .context("opening catalog");
        let failure = initialization_failure(&error);
        assert_eq!(failure["sqlite_extended_code"], 1546);
        assert_eq!(failure["sqlite_primary_code"], 10);
        assert_eq!(failure["code"], "SQLITE_IOERR_TRUNCATE");
        assert_eq!(failure["database_path"], "catalog.db");
        assert_eq!(failure["operation"], "configure connection pragmas");
        assert_eq!(failure["os_error"], 1224);
        assert_eq!(failure["attempts"], 5);
        assert_eq!(failure["retryable"], false);
    }

    #[tokio::test]
    async fn logging_remains_callable_while_initialization_has_failed() {
        let server = StartupServer::initialize(|| anyhow::bail!("verification rejected index"));
        let task = server.initialization.lock().unwrap().take().unwrap();
        task.await.unwrap();
        let (client_transport, server_transport) = tokio::io::duplex(64 * 1024);
        let endpoint = server.clone();
        let serving = tokio::spawn(async move {
            let running = endpoint.serve(server_transport).await.unwrap();
            let _ = running.waiting().await;
        });
        let client = ().serve(client_transport).await.unwrap();
        let response = client
            .call_tool(CallToolRequestParams::new("logging"))
            .await
            .unwrap();
        assert_eq!(response.is_error, Some(true));
        assert!(
            response.content[0]
                .as_text()
                .unwrap()
                .text
                .contains("missing 'action'")
        );
        for name in ["status", "egm", "context"] {
            let response = client
                .call_tool(CallToolRequestParams::new(name))
                .await
                .unwrap();
            let text = response.content[0].as_text().unwrap();
            let failure: Value = serde_json::from_str(&text.text).unwrap();
            assert_eq!(failure["status"], "failed");
            assert_eq!(failure["content_available"], false);
            assert_eq!(response.is_error.unwrap_or(false), name != "status");
        }
        client.cancel().await.unwrap();
        serving.await.unwrap();
        server.shutdown("test").await;
    }

    #[test]
    fn spec_discovery_uses_default_and_respects_explicit_disable() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("catalog.db");
        let config = attic_core::sibling(&db, "attic.toml");
        assert!(spec_advertised(&db));
        std::fs::write(&config, "[planning]\nenabled = false\n").unwrap();
        assert!(!spec_advertised(&db));
        std::fs::write(&config, "[planning]\nmode = 'manual'\n").unwrap();
        assert!(spec_advertised(&db));
        std::fs::write(&config, "[planning]\nenabled = 'invalid'\n").unwrap();
        assert!(!spec_advertised(&db));
    }

    #[tokio::test]
    async fn mcp_remains_responsive_beyond_client_timeout_and_after_reconnect() {
        let (release, blocked) = std::sync::mpsc::channel();
        let server = StartupServer::initialize(move || {
            blocked.recv().expect("release verification");
            anyhow::bail!("corrupt repository")
        });
        for connection in 0..2 {
            let (client_transport, server_transport) = tokio::io::duplex(64 * 1024);
            let endpoint = server.clone();
            let serving = tokio::spawn(async move {
                let running = endpoint.serve(server_transport).await.unwrap();
                let _ = running.waiting().await;
            });
            let client = tokio::time::timeout(Duration::from_secs(2), ().serve(client_transport))
                .await
                .expect("handshake independent of verification")
                .unwrap();
            let tools = tokio::time::timeout(Duration::from_secs(2), client.list_all_tools())
                .await
                .expect("tool discovery independent of verification")
                .unwrap();
            assert!(!tools.is_empty());
            if connection == 0 {
                tokio::time::sleep(Duration::from_secs(31)).await;
            }
            for name in ["status", "context"] {
                let response = tokio::time::timeout(
                    Duration::from_secs(2),
                    client.call_tool(CallToolRequestParams::new(name)),
                )
                .await
                .expect("tool reply independent of blocked verification")
                .unwrap();
                assert_eq!(response.is_error.unwrap_or(false), name != "status");
                let text = response.content[0].as_text().unwrap();
                let state: Value = serde_json::from_str(&text.text).unwrap();
                assert_eq!(state["status"], "initializing");
                assert_eq!(state["content_available"], false);
            }
            client.cancel().await.unwrap();
            serving.await.unwrap();
        }
        release.send(()).unwrap();
        let task = server.initialization.lock().unwrap().take().unwrap();
        task.await.unwrap();
        assert_eq!(server.engine().err().unwrap()["status"], "failed");
    }

    #[tokio::test]
    async fn handshake_and_state_do_not_wait_for_verification() {
        let (release, blocked) = std::sync::mpsc::channel();
        let server = StartupServer::initialize(move || {
            blocked.recv().expect("release initialization");
            anyhow::bail!("verification rejected index")
        });
        let _info = server.get_info();
        let state = server.engine().err().expect("not verified");
        assert_eq!(state["status"], "initializing");
        assert_eq!(state["content_available"], false);
        assert_eq!(state["retryable"], true);
        // A second transport sees the same daemon-owned initialization.
        assert_eq!(server.clone().engine().err().unwrap(), state);
        release.send(()).unwrap();
        let task = server.initialization.lock().unwrap().take().unwrap();
        task.await.unwrap();
        let failed = server.engine().err().expect("failed closed");
        assert_eq!(failed["status"], "failed");
        assert_eq!(failed["retryable"], false);
        assert!(
            failed["error"]
                .as_str()
                .unwrap()
                .contains("verification rejected")
        );
        server.shutdown("test").await;
        assert_eq!(server.engine().err().unwrap()["status"], "stopping");
    }
}
