//! The MCP HTTP server on 127.0.0.1: the listener, the single tool worker,
//! the session table and clean shutdown.

use std::io;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::engine::Engine;
use crate::http;
use crate::protocol::{SessionStore, ToolRegistry};
use crate::tools;
use crate::worker::Worker;

/// The port the original app listens on (`MCPServer.port`).
pub const DEFAULT_PORT: u16 = 47920;

/// Most connections served at the same time before new ones get 503.
const MAX_CONNECTIONS: usize = 64;

/// What the server starts on.
#[derive(Debug, Clone)]
pub enum InitialProject {
    /// An empty 1920×1080@30 project (`Editor::empty`).
    New,
    /// A project file opened with `Editor::open`.
    Open(PathBuf),
}

/// How to start [`McpServer`].
#[derive(Debug, Clone)]
pub struct McpServerConfig {
    /// The project to open at start.
    pub project: InitialProject,
    /// Loopback port; 0 asks the OS for a free one (see [`McpServer::port`]).
    pub port: u16,
    /// If set, the project is saved here after every successful mutating
    /// tool and on shutdown.
    pub auto_save: Option<PathBuf>,
    /// How long a tool call waits for the single worker before being turned
    /// away as busy (the original's 15 s tool wait).
    pub busy_timeout: Duration,
    /// Largest accepted HTTP request body.
    pub max_body_bytes: usize,
    /// Total time allowed to receive one HTTP request (head + body).
    pub request_timeout: Duration,
}

impl McpServerConfig {
    /// Defaults: port 47920, 15 s busy timeout, 4 MiB body limit, 30 s
    /// request deadline, no auto-save.
    pub fn new(project: InitialProject) -> McpServerConfig {
        McpServerConfig {
            project,
            port: DEFAULT_PORT,
            auto_save: None,
            busy_timeout: Duration::from_secs(15),
            max_body_bytes: 4 * 1024 * 1024,
            request_timeout: Duration::from_secs(30),
        }
    }
}

/// What every connection shares.
pub(crate) struct ServerCore {
    pub registry: ToolRegistry,
    pub sessions: SessionStore,
    pub worker: Worker,
    pub busy_timeout: Duration,
    pub max_body_bytes: usize,
    pub request_timeout: Duration,
}

struct ServerInner {
    stop: Arc<AtomicBool>,
    accept: JoinHandle<()>,
    core: Arc<ServerCore>,
}

/// A running MCP HTTP server. Dropping it stops the listener, the worker
/// (running the engine's auto-save-on-shutdown) and joins their threads.
pub struct McpServer {
    addr: SocketAddr,
    inner: Option<ServerInner>,
}

impl McpServer {
    /// Starts the server. Binds `127.0.0.1:<port>` only; a bind failure or a
    /// project that cannot be opened is returned as an error.
    pub fn start(config: McpServerConfig) -> io::Result<McpServer> {
        let engine = Engine::new(config.project, config.auto_save)
            .map_err(|message| io::Error::new(io::ErrorKind::InvalidInput, message))?;
        let worker = Worker::spawn(engine)?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, config.port))?;
        let addr = listener.local_addr()?;
        listener.set_nonblocking(true)?;
        let core = Arc::new(ServerCore {
            registry: ToolRegistry::new(tools::definitions()),
            sessions: SessionStore::new(),
            worker,
            busy_timeout: config.busy_timeout,
            max_body_bytes: config.max_body_bytes,
            request_timeout: config.request_timeout,
        });
        let stop = Arc::new(AtomicBool::new(false));
        let active = Arc::new(AtomicUsize::new(0));
        let accept = {
            let stop = Arc::clone(&stop);
            let core = Arc::clone(&core);
            let active = Arc::clone(&active);
            thread::Builder::new()
                .name("editroom-mcp-accept".to_owned())
                .spawn(move || accept_loop(listener, stop, core, active))?
        };
        Ok(McpServer {
            addr,
            inner: Some(ServerInner { stop, accept, core }),
        })
    }

    /// The address the listener is bound to.
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// The port actually bound (useful with `port: 0`).
    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// The MCP endpoint URL (`http://127.0.0.1:<port>/mcp`).
    pub fn endpoint(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.addr.port())
    }

    /// Stops the server: the listener stops accepting, the worker's cancel
    /// flag aborts an in-flight export, its shutdown hook runs (auto-save)
    /// and its thread is joined with a bound. Idempotent.
    pub fn shutdown(&mut self) {
        let Some(inner) = self.inner.take() else {
            return;
        };
        inner.stop.store(true, Ordering::SeqCst);
        let _ = inner.accept.join();
        inner.core.worker.shutdown();
    }
}

impl Drop for McpServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn accept_loop(
    listener: TcpListener,
    stop: Arc<AtomicBool>,
    core: Arc<ServerCore>,
    active: Arc<AtomicUsize>,
) {
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _peer)) => {
                let count = active.fetch_add(1, Ordering::SeqCst) + 1;
                if count > MAX_CONNECTIONS {
                    active.fetch_sub(1, Ordering::SeqCst);
                    refuse_overloaded(stream);
                    continue;
                }
                let core = Arc::clone(&core);
                let active_for_thread = Arc::clone(&active);
                let spawned = thread::Builder::new()
                    .name("editroom-mcp-conn".to_owned())
                    .spawn(move || {
                        struct ActiveGuard(Arc<AtomicUsize>);
                        impl Drop for ActiveGuard {
                            fn drop(&mut self) {
                                self.0.fetch_sub(1, Ordering::SeqCst);
                            }
                        }
                        let _guard = ActiveGuard(active_for_thread);
                        http::handle_connection(stream, &core);
                    });
                if spawned.is_err() {
                    eprintln!("editroom-mcp: could not spawn a connection thread");
                    active.fetch_sub(1, Ordering::SeqCst);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(5));
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => {
                eprintln!("editroom-mcp: accept failed: {error}");
                thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

fn refuse_overloaded(mut stream: TcpStream) {
    use std::io::Write;
    let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
    let _ = stream.write_all(
        b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    );
    let _ = stream.flush();
    let _ = stream.shutdown(std::net::Shutdown::Both);
}
