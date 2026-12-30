use crate::{
    client::Client,
    decode_id_pk, encode64, get_rs_pk,
    kcp_stream::KcpStream,
    p2p_mux::{MuxSession, MUX_CLIENT_HELLO, MUX_SERVER_ACK},
    server::{self, ServerPtr},
};
use hbb_common::{
    anyhow::{anyhow, Context},
    bail, chrono,
    config::{self, Config},
    log,
    sodiumoxide::crypto::sign,
    sysinfo::{Pid, ProcessRefreshKind, System},
    tokio::{
        self,
        io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
        net::{TcpListener, TcpStream},
        process::{Child, Command},
        runtime::Handle,
        sync::{Mutex as TokioMutex, Notify},
        time::{sleep, timeout},
    },
    ResultType, Stream,
};
use serde::{Deserialize, Serialize};
use std::{
    any::Any,
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, OpenOptions},
    io::Write,
    net::{Ipv4Addr, SocketAddr},
    path::PathBuf,
    process::Stdio,
    sync::{
        atomic::{AtomicBool, AtomicI32, AtomicU64, AtomicU8, AtomicUsize, Ordering},
        mpsc, Arc, Mutex as StdMutex, Once, OnceLock, Weak,
    },
    time::{Duration, Instant as StdInstant, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(100);
const CONNECT_RETRY_DELAY: Duration = Duration::from_secs(2);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const PROCESS_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);
const STALE_CLEANUP_MIN_INTERVAL: Duration = Duration::from_secs(2);
const MAX_CONNECT_ATTEMPTS: usize = 2;
const SHARED_TUNNEL_IDLE_GRACE: Duration = Duration::from_secs(30);
const SERVER_MUX_PEEK_TIMEOUT: Duration = Duration::from_millis(800);
const LEGACY_NON_MUX_TTL: Duration = Duration::from_secs(600);
const DIAG_LOG_FILENAME: &str = "nextp2p-diag.log";
const DIAG_MAX_FILE_BYTES: usize = 256 * 1024;
const DIAG_KEEP_FILE_BYTES: usize = 128 * 1024;
const DIAG_RING_MAX_LINES: usize = 600;
const DIAG_CHILD_STDERR_MAX_LINES: usize = 200;
const HOST: &str = "www.lyy9458.tech";
#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(target_os = "windows")]
const NEXTP2P_EXECUTABLE: &str = "nextp2p.exe";
#[cfg(any(target_os = "macos", target_os = "linux"))]
const NEXTP2P_EXECUTABLE: &str = "nextp2p";
#[cfg(target_os = "android")]
const NEXTP2P_EXECUTABLE: &str = "libnextp2p.so";

type ConnectionResult = ResultType<(
    (
        Stream,
        bool,
        Option<Vec<u8>>,
        Option<KcpStream>,
        &'static str,
    ),
    (i32, String),
)>;

#[derive(Debug)]
pub(crate) struct NativeDirectUnavailable {
    pub(crate) signed_peer: Vec<u8>,
    pub(crate) rendezvous_server: String,
}

impl std::fmt::Display for NativeDirectUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "Failed to make direct connection to remote desktop (relay disabled): Please try later",
        )
    }
}

impl std::error::Error for NativeDirectUnavailable {}

#[derive(Debug)]
struct FatalConnectError(String);

impl std::fmt::Display for FatalConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FatalConnectError {}

pub(crate) const NAT4_MULTIQUEUE_RETRYABLE_ERR: &str = "nat4_multiqueue_retryable";

#[derive(Debug)]
struct Nat4MultiqueueRetryableError(String);

impl std::fmt::Display for Nat4MultiqueueRetryableError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Nat4MultiqueueRetryableError {}

#[derive(Debug)]
struct LegacyPeerFallbackError;

impl std::fmt::Display for LegacyPeerFallbackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NextP2P peer does not support multiplexed tunnel")
    }
}

impl std::error::Error for LegacyPeerFallbackError {}

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
struct Device {
    id: String,
    key: String,
}

#[derive(Clone, Deserialize)]
struct Offer {
    offer_id: String,
    session_secret: String,
    initiator: Device,
    target: Device,
}

#[derive(Deserialize)]
struct Inbox {
    offers: Vec<Offer>,
}

#[derive(Deserialize)]
struct HelperEvent {
    event: String,
    #[serde(default)]
    engine: String,
    #[serde(default)]
    strategy: String,
    #[serde(default)]
    transport: String,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    listen: Option<String>,
}

#[derive(Clone)]
struct Coordinator {
    http: reqwest::Client,
    url: reqwest::Url,
    signal_server: String,
    executable: PathBuf,
}

static NETWORK_GEN: AtomicU64 = AtomicU64::new(0);
static NETWORK_NOTIFY: Notify = Notify::const_new();
static ACTIVE_CHILDREN: OnceLock<StdMutex<HashSet<u32>>> = OnceLock::new();
static LAST_STALE_CLEANUP: OnceLock<StdMutex<Option<StdInstant>>> = OnceLock::new();
static PENDING_INCOMING: OnceLock<StdMutex<HashMap<String, (String, Arc<Notify>)>>> =
    OnceLock::new();
static SHARED_TUNNELS: OnceLock<StdMutex<HashMap<String, Arc<SharedTunnel>>>> = OnceLock::new();
static PEER_CONNECT_LOCKS: OnceLock<StdMutex<HashMap<String, Arc<TokioMutex<()>>>>> =
    OnceLock::new();
static LEGACY_NON_MUX_PEERS: OnceLock<StdMutex<HashMap<String, StdInstant>>> = OnceLock::new();
static MUX_RT: OnceLock<Option<tokio::runtime::Runtime>> = OnceLock::new();
static DIAG_RING: OnceLock<StdMutex<VecDeque<String>>> = OnceLock::new();
static DIAG_WRITER: OnceLock<Option<mpsc::SyncSender<DiagWriterMsg>>> = OnceLock::new();
static SHUTDOWN_HOOK: Once = Once::new();
#[cfg(target_os = "android")]
static ANDROID_NATIVE_LIB_DIR: OnceLock<StdMutex<Option<PathBuf>>> = OnceLock::new();

#[cfg(target_os = "android")]
pub(crate) fn set_android_native_lib_dir(dir: String) {
    let trimmed = dir.trim();
    if trimmed.is_empty() {
        return;
    }
    let slot = ANDROID_NATIVE_LIB_DIR.get_or_init(|| StdMutex::new(None));
    *slot.lock().unwrap() = Some(PathBuf::from(trimmed));
}

#[cfg(any(target_os = "android", test))]
fn extract_lib_dir_from_proc_maps(maps: &str) -> Option<PathBuf> {
    for line in maps.lines() {
        if let Some(path_str) = line.split_whitespace().last() {
            if path_str.ends_with("/librustdesk.so") {
                if let Some(parent) = std::path::Path::new(path_str).parent() {
                    return Some(parent.to_path_buf());
                }
            }
        }
    }
    None
}

fn resolve_nextp2p_executable() -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    {
        if let Some(dir) = ANDROID_NATIVE_LIB_DIR
            .get()
            .and_then(|slot| slot.lock().unwrap().clone())
        {
            let candidate = dir.join(NEXTP2P_EXECUTABLE);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        if let Ok(maps) = fs::read_to_string("/proc/self/maps") {
            if let Some(dir) = extract_lib_dir_from_proc_maps(&maps) {
                return Some(dir.join(NEXTP2P_EXECUTABLE));
            }
        }
        ANDROID_NATIVE_LIB_DIR
            .get()
            .and_then(|slot| slot.lock().unwrap().clone())
            .map(|dir| dir.join(NEXTP2P_EXECUTABLE))
    }
    #[cfg(not(target_os = "android"))]
    {
        std::env::current_exe()
            .ok()
            .map(|p| p.with_file_name(NEXTP2P_EXECUTABLE))
    }
}

enum DiagWriterMsg {
    Append(String),
    Flush(mpsc::SyncSender<()>),
}

fn diag_ring() -> &'static StdMutex<VecDeque<String>> {
    DIAG_RING.get_or_init(|| StdMutex::new(VecDeque::with_capacity(DIAG_RING_MAX_LINES)))
}

fn diag_log_path() -> PathBuf {
    Config::log_path().join(DIAG_LOG_FILENAME)
}

fn trim_to_tail_lines(bytes: &[u8], keep_bytes: usize) -> &[u8] {
    if bytes.len() <= keep_bytes {
        return bytes;
    }
    let start = bytes.len() - keep_bytes;
    match bytes[start..].iter().position(|&b| b == b'\n') {
        Some(pos) => &bytes[start + pos + 1..],
        None => &bytes[start..],
    }
}

fn append_diag_line_to_file(path: &PathBuf, line: &str) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(meta) = fs::metadata(path) {
        if meta.len() as usize >= DIAG_MAX_FILE_BYTES {
            if let Ok(existing) = fs::read(path) {
                let tail = trim_to_tail_lines(&existing, DIAG_KEEP_FILE_BYTES);
                let _ = fs::write(path, tail);
            }
        }
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{line}");
    }
}

fn diag_writer() -> Option<&'static mpsc::SyncSender<DiagWriterMsg>> {
    DIAG_WRITER
        .get_or_init(|| {
            let (tx, rx) = mpsc::sync_channel::<DiagWriterMsg>(256);
            let started = std::thread::Builder::new()
                .name("nextp2p-diag-log".to_owned())
                .spawn(move || {
                    let path = diag_log_path();
                    while let Ok(msg) = rx.recv() {
                        match msg {
                            DiagWriterMsg::Append(line) => append_diag_line_to_file(&path, &line),
                            DiagWriterMsg::Flush(done) => {
                                let _ = done.send(());
                            }
                        }
                    }
                });
            started.ok().map(|_| tx)
        })
        .as_ref()
}

fn diag_record(tag: &str, message: impl AsRef<str>) {
    let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
    let pid = std::process::id();
    let line = format!("[{ts}][pid={pid}][{tag}] {}", message.as_ref().trim_end());
    {
        let mut ring = diag_ring().lock().unwrap();
        if ring.len() >= DIAG_RING_MAX_LINES {
            ring.pop_front();
        }
        ring.push_back(line.clone());
    }
    if let Some(tx) = diag_writer() {
        let _ = tx.try_send(DiagWriterMsg::Append(line));
    }
}

fn short_id(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

pub(crate) fn read_local_diag_log() -> String {
    if let Some(tx) = diag_writer() {
        let (done_tx, done_rx) = mpsc::sync_channel(1);
        if tx.try_send(DiagWriterMsg::Flush(done_tx)).is_ok() {
            let _ = done_rx.recv_timeout(Duration::from_millis(300));
        }
    }
    let path = diag_log_path();
    if let Ok(bytes) = fs::read(&path) {
        if !bytes.is_empty() {
            let tail = trim_to_tail_lines(&bytes, DIAG_MAX_FILE_BYTES);
            return String::from_utf8_lossy(tail).into_owned();
        }
    }
    let ring = diag_ring().lock().unwrap();
    let mut out = String::new();
    for line in ring.iter() {
        out.push_str(line);
        out.push('\n');
    }
    out
}

pub(crate) fn export_diag_log() -> String {
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f %:z");
    let exe = resolve_nextp2p_executable();
    let exe_status = match &exe {
        Some(path) => format!("{} (exists={})", path.display(), path.is_file()),
        None => "unknown".to_owned(),
    };
    let configured_url = Config::get_option("nextp2p-session-url");
    let session_url = if configured_url.is_empty() {
        format!("https://{HOST}/v1/nextp2p (default)")
    } else {
        configured_url
    };
    let configured_signal = Config::get_option("nextp2p-server");
    let signal_server = if configured_signal.is_empty() {
        format!("{HOST}:11010 (default)")
    } else {
        configured_signal
    };

    let mut report = String::new();
    report.push_str("=== RustDeskNext NextP2P Diagnostic Log ===\n");
    report.push_str(&format!("exported_at: {now}\n"));
    report.push_str(&format!(
        "version: {} ({}/{})\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    report.push_str(&format!("device_id: {}\n", Config::get_id()));
    report.push_str(&format!("local_udp_nat: {}\n", local_nat_type()));
    report.push_str(&format!("proxy_enabled: {}\n", Config::is_proxy()));
    report.push_str(&format!("session_url: {session_url}\n"));
    report.push_str(&format!("signal_server: {signal_server}\n"));
    report.push_str(&format!("nextp2p_bin: {exe_status}\n"));
    report.push_str(&format!("diag_log_path: {}\n", diag_log_path().display()));

    let local_log = read_local_diag_log();
    report.push_str("\n--- Client / UI Process Log ---\n");
    if local_log.trim().is_empty() {
        report.push_str("(no NextP2P events recorded in client process)\n");
    } else {
        report.push_str(&local_log);
        if !local_log.ends_with('\n') {
            report.push('\n');
        }
    }

    report.push_str("\n--- Background Service Process Log ---\n");
    #[cfg(target_os = "android")]
    {
        report.push_str("(same process as Client / UI on Android)\n");
    }
    #[cfg(not(target_os = "android"))]
    match crate::ipc::get_config("nextp2p-diag-log") {
        Ok(Some(svc_log)) => {
            if svc_log.trim().is_empty() {
                report.push_str("(no NextP2P events recorded in service process)\n");
            } else if svc_log == local_log {
                report.push_str("(same log file as Client / UI process above)\n");
            } else {
                report.push_str(&svc_log);
                if !svc_log.ends_with('\n') {
                    report.push('\n');
                }
            }
        }
        Ok(None) => {
            report.push_str("(service returned no NextP2P log)\n");
        }
        Err(err) => {
            report.push_str(&format!("(service IPC unavailable: {err})\n"));
        }
    }
    report
}

fn active_children() -> &'static StdMutex<HashSet<u32>> {
    ACTIVE_CHILDREN.get_or_init(|| StdMutex::new(HashSet::new()))
}

fn pending_incoming() -> &'static StdMutex<HashMap<String, (String, Arc<Notify>)>> {
    PENDING_INCOMING.get_or_init(|| StdMutex::new(HashMap::new()))
}

fn register_shutdown_hook() {
    SHUTDOWN_HOOK.call_once(|| {
        shutdown_hooks::add_shutdown_hook(kill_active_children_on_exit);
    });
}

extern "C" fn kill_active_children_on_exit() {
    let pids: Vec<u32> = active_children().lock().unwrap().iter().copied().collect();
    for pid in pids {
        terminate_pid(pid);
    }
}

#[cfg_attr(target_os = "android", allow(dead_code))]
pub(crate) fn on_network_changed() {
    NETWORK_GEN.fetch_add(1, Ordering::AcqRel);
    NETWORK_NOTIFY.notify_waiters();
    close_idle_shared_tunnels();
    refresh_local_nat_type();
}

// Dedicated I/O runtime for shared NextP2P mux tunnels so a tunnel survives
// when the session that first created it closes its own current_thread runtime.
fn mux_rt_handle() -> ResultType<Handle> {
    MUX_RT
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("nextp2p-mux-io")
                .enable_all()
                .build()
                .map_err(|err| log::error!("failed to build NextP2P mux runtime: {err}"))
                .ok()
        })
        .as_ref()
        .map(|rt| rt.handle().clone())
        .ok_or_else(|| anyhow!("NextP2P mux runtime unavailable"))
}

fn shared_tunnels() -> &'static StdMutex<HashMap<String, Arc<SharedTunnel>>> {
    SHARED_TUNNELS.get_or_init(|| StdMutex::new(HashMap::new()))
}

fn peer_connect_lock(peer: &str) -> Arc<TokioMutex<()>> {
    let mut map = PEER_CONNECT_LOCKS
        .get_or_init(|| StdMutex::new(HashMap::new()))
        .lock()
        .unwrap();
    if let Some(lock) = map.get(peer) {
        return lock.clone();
    }
    let lock = Arc::new(TokioMutex::new(()));
    map.insert(peer.to_owned(), lock.clone());
    lock
}

fn is_legacy_non_mux(peer: &str) -> bool {
    let mut map = LEGACY_NON_MUX_PEERS
        .get_or_init(|| StdMutex::new(HashMap::new()))
        .lock()
        .unwrap();
    if let Some(when) = map.get(peer) {
        if when.elapsed() < LEGACY_NON_MUX_TTL {
            return true;
        }
        map.remove(peer);
    }
    false
}

fn mark_legacy_non_mux(peer: &str) {
    LEGACY_NON_MUX_PEERS
        .get_or_init(|| StdMutex::new(HashMap::new()))
        .lock()
        .unwrap()
        .insert(peer.to_owned(), StdInstant::now());
}

fn evict_shared_tunnel(peer: &str, target: &Arc<SharedTunnel>) {
    let mut map = shared_tunnels().lock().unwrap();
    if map.get(peer).is_some_and(|cur| Arc::ptr_eq(cur, target)) {
        map.remove(peer);
    }
}

fn close_idle_shared_tunnels() {
    let idle: Vec<Arc<SharedTunnel>> = {
        let mut map = shared_tunnels().lock().unwrap();
        let keys: Vec<String> = map
            .iter()
            .filter(|(_, t)| t.active_streams.load(Ordering::Acquire) == 0 || t.is_closed())
            .map(|(k, _)| k.clone())
            .collect();
        keys.into_iter().filter_map(|k| map.remove(&k)).collect()
    };
    for tunnel in idle {
        tunnel.close();
    }
}

struct SharedTunnel {
    rt: Handle,
    peer_id: String,
    signed_peer: Vec<u8>,
    rendezvous_server: String,
    label: &'static str,
    mux: Arc<MuxSession>,
    process: StdMutex<Option<FallbackProcess>>,
    active_streams: AtomicUsize,
    idle_cancel: Notify,
    closed: AtomicBool,
}

impl SharedTunnel {
    fn new(
        rt: Handle,
        peer_id: String,
        signed_peer: Vec<u8>,
        rendezvous_server: String,
        label: &'static str,
        process: FallbackProcess,
        transport: TcpStream,
    ) -> Arc<Self> {
        Arc::new_cyclic(|weak: &Weak<Self>| {
            let weak_cb = weak.clone();
            let peer_cb = peer_id.clone();
            let mux = MuxSession::start_client(
                rt.clone(),
                transport,
                Some(Box::new(move || {
                    if let Some(tunnel) = weak_cb.upgrade() {
                        tunnel.on_mux_closed();
                    } else {
                        let mut map = shared_tunnels().lock().unwrap();
                        if map.get(&peer_cb).is_some_and(|cur| cur.is_closed()) {
                            map.remove(&peer_cb);
                        }
                    }
                })),
            );
            Self {
                rt,
                peer_id,
                signed_peer,
                rendezvous_server,
                label,
                mux,
                process: StdMutex::new(Some(process)),
                active_streams: AtomicUsize::new(0),
                idle_cancel: Notify::new(),
                closed: AtomicBool::new(false),
            }
        })
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire) || self.mux.is_closed()
    }

    fn on_mux_closed(self: &Arc<Self>) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        self.idle_cancel.notify_waiters();
        evict_shared_tunnel(&self.peer_id, self);
        if let Some(process) = self.process.lock().unwrap().take() {
            self.rt.spawn(async move {
                process.shutdown().await;
            });
        }
    }

    fn close(self: &Arc<Self>) {
        self.mux.close();
        self.on_mux_closed();
    }

    fn acquire_lease(self: &Arc<Self>) -> TunnelStreamLease {
        self.active_streams.fetch_add(1, Ordering::AcqRel);
        self.idle_cancel.notify_waiters();
        TunnelStreamLease(self.clone())
    }

    async fn open_secured_stream(
        self: &Arc<Self>,
        peer: &str,
        key: &str,
    ) -> ResultType<(Stream, Option<Vec<u8>>)> {
        if self.is_closed() {
            bail!("Shared NextP2P tunnel is closed");
        }
        let lease: Arc<dyn Any + Send + Sync> = Arc::new(self.acquire_lease());
        let tcp = self.mux.open_stream(Some(lease)).await?;
        let addr = tcp.local_addr()?;
        let mut stream = Stream::from(tcp, addr);
        let effective_key = if key.is_empty() {
            config::RS_PUB_KEY
        } else {
            key
        };
        let pk =
            Client::secure_connection(peer, self.signed_peer.clone(), effective_key, &mut stream)
                .await?;
        if !stream.is_secured() || pk.is_none() {
            return Err(FatalConnectError("NextP2P peer authentication failed".to_owned()).into());
        }
        Ok((stream, pk))
    }
}

struct TunnelStreamLease(Arc<SharedTunnel>);

impl Drop for TunnelStreamLease {
    fn drop(&mut self) {
        let prev = self.0.active_streams.fetch_sub(1, Ordering::AcqRel);
        if prev == 1 && !self.0.is_closed() {
            let tunnel = self.0.clone();
            self.0.rt.spawn(async move {
                let cancel = tunnel.idle_cancel.notified();
                if tunnel.active_streams.load(Ordering::Acquire) > 0 || tunnel.is_closed() {
                    return;
                }
                tokio::select! {
                    _ = cancel => {}
                    _ = sleep(SHARED_TUNNEL_IDLE_GRACE) => {
                        if tunnel.active_streams.load(Ordering::Acquire) == 0 && !tunnel.is_closed()
                        {
                            diag_record(
                                "pool",
                                format!(
                                    "closing idle shared NextP2P tunnel for peer={}",
                                    tunnel.peer_id
                                ),
                            );
                            tunnel.close();
                        }
                    }
                }
            });
        }
    }
}

pub(crate) struct FallbackProcess {
    child: Option<Child>,
    pid: Option<u32>,
    stderr_task: Option<tokio::task::JoinHandle<()>>,
}

impl FallbackProcess {
    fn new(mut child: Child, diag_tag: &'static str) -> Self {
        register_shutdown_hook();
        let pid = child.id();
        if let Some(pid) = pid {
            active_children().lock().unwrap().insert(pid);
        }
        #[cfg(target_os = "windows")]
        if let Some(handle) = child.raw_handle() {
            assign_to_kill_on_close_job(handle);
        }
        let stderr_task = child.stderr.take().map(|stderr| {
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                let mut count = 0usize;
                while let Ok(Some(line)) = lines.next_line().await {
                    if count < DIAG_CHILD_STDERR_MAX_LINES {
                        diag_record(diag_tag, &line);
                        log::debug!("[{diag_tag}] {line}");
                        count += 1;
                    } else if count == DIAG_CHILD_STDERR_MAX_LINES {
                        diag_record(diag_tag, "(stderr truncated for this invocation)");
                        count += 1;
                    }
                }
            })
        });
        Self {
            child: Some(child),
            pid,
            stderr_task,
        }
    }

    fn take_stdout(&mut self) -> Option<tokio::process::ChildStdout> {
        self.child.as_mut().and_then(|c| c.stdout.take())
    }

    async fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        match self.child.as_mut() {
            Some(child) => child.wait().await,
            None => std::future::pending().await,
        }
    }

    pub(crate) async fn shutdown(mut self) {
        let pid = self.pid.take();
        if let Some(mut child) = self.child.take() {
            let killed = matches!(
                timeout(PROCESS_SHUTDOWN_TIMEOUT, child.kill()).await,
                Ok(Ok(()))
            );
            if !killed {
                if let Some(pid) = pid {
                    terminate_pid(pid);
                }
                let _ = child.try_wait();
            }
        } else if let Some(pid) = pid {
            terminate_pid(pid);
        }
        if let Some(task) = self.stderr_task.take() {
            let _ = timeout(Duration::from_millis(200), task).await;
        }
        if let Some(pid) = pid {
            active_children().lock().unwrap().remove(&pid);
        }
    }
}

impl Drop for FallbackProcess {
    fn drop(&mut self) {
        let pid = self.pid.take();
        if let Some(mut child) = self.child.take() {
            let _ = child.start_kill();
            if let Some(pid) = pid {
                terminate_pid(pid);
            }
            let _ = child.try_wait();
        } else if let Some(pid) = pid {
            terminate_pid(pid);
        }
        if let Some(task) = self.stderr_task.take() {
            task.abort();
        }
        if let Some(pid) = pid {
            active_children().lock().unwrap().remove(&pid);
        }
    }
}

#[cfg(target_os = "windows")]
fn terminate_pid(pid: u32) {
    use windows::Win32::{
        Foundation::CloseHandle,
        System::Threading::{
            OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
            PROCESS_TERMINATE,
        },
    };

    if pid == 0 {
        return;
    }
    unsafe {
        if let Ok(handle) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid) {
            let _ = TerminateProcess(handle, 1);
            let _ = WaitForSingleObject(handle, 500);
            let _ = CloseHandle(handle);
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "android"))]
fn terminate_pid(pid: u32) {
    if let Ok(pid) = hbb_common::libc::pid_t::try_from(pid) {
        if pid > 1 {
            unsafe {
                hbb_common::libc::kill(pid, hbb_common::libc::SIGKILL);
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn assign_to_kill_on_close_job(process_handle: std::os::windows::io::RawHandle) {
    use std::ptr::{null, null_mut};
    use winapi::{
        shared::{
            minwindef::{BOOL, DWORD, FALSE, LPVOID},
            ntdef::LPCWSTR,
        },
        um::winnt::{
            JobObjectExtendedLimitInformation, HANDLE, JOBOBJECTINFOCLASS,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        },
    };

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateJobObjectW(lpJobAttributes: LPVOID, lpName: LPCWSTR) -> HANDLE;
        fn SetInformationJobObject(
            hJob: HANDLE,
            JobObjectInformationClass: JOBOBJECTINFOCLASS,
            lpJobObjectInformation: LPVOID,
            cbJobObjectInformationLength: DWORD,
        ) -> BOOL;
        fn AssignProcessToJobObject(hJob: HANDLE, hProcess: HANDLE) -> BOOL;
    }

    static CHILD_JOB: OnceLock<usize> = OnceLock::new();
    let job = *CHILD_JOB.get_or_init(|| unsafe {
        let handle = CreateJobObjectW(null_mut(), null());
        if handle.is_null() {
            return 0;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            &mut info as *mut _ as LPVOID,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as DWORD,
        ) == FALSE
        {
            return 0;
        }
        handle as usize
    });
    if job == 0 {
        return;
    }
    unsafe {
        if AssignProcessToJobObject(job as HANDLE, process_handle as HANDLE) == FALSE {
            log::debug!(
                "AssignProcessToJobObject failed for nextp2p child: {}",
                std::io::Error::last_os_error()
            );
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn spawn_bound_child(mut command: Command) -> std::io::Result<Child> {
    use std::sync::mpsc;

    struct SpawnRequest {
        command: Command,
        handle: tokio::runtime::Handle,
        reply: mpsc::SyncSender<std::io::Result<Child>>,
    }

    static SPAWNER: OnceLock<Option<mpsc::Sender<SpawnRequest>>> = OnceLock::new();
    let tx = SPAWNER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<SpawnRequest>();
        let started = std::thread::Builder::new()
            .name("nextp2p-spawner".to_owned())
            .spawn(move || {
                let parent_pid = unsafe { hbb_common::libc::getpid() };
                while let Ok(mut req) = rx.recv() {
                    unsafe {
                        req.command.pre_exec(move || {
                            if hbb_common::libc::prctl(
                                hbb_common::libc::PR_SET_PDEATHSIG,
                                hbb_common::libc::SIGKILL,
                            ) != 0
                            {
                                return Err(std::io::Error::last_os_error());
                            }
                            if hbb_common::libc::getppid() != parent_pid {
                                hbb_common::libc::_exit(1);
                            }
                            Ok(())
                        });
                    }
                    let _guard = req.handle.enter();
                    let _ = req.reply.send(req.command.spawn());
                }
            });
        started.ok().map(|_| tx)
    });
    if let Some(tx) = tx {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        if tx
            .send(SpawnRequest {
                command,
                handle: tokio::runtime::Handle::current(),
                reply: reply_tx,
            })
            .is_ok()
        {
            if let Ok(res) = reply_rx.recv() {
                return res;
            }
        }
        return Err(std::io::Error::new(
            std::io::ErrorKind::Other,
            "nextp2p spawner channel closed",
        ));
    }
    command.spawn()
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn spawn_bound_child(mut command: Command) -> std::io::Result<Child> {
    command.spawn()
}

#[derive(Clone, Debug)]
struct ProcessSnapshot {
    pid: u32,
    parent_pid: Option<u32>,
    name: String,
    cmd: Vec<String>,
    start_time: u64,
}

fn is_rustdesk_nextp2p_process(name: &str, cmd: &[String]) -> bool {
    let lower_name = name.to_ascii_lowercase();
    if lower_name != "nextp2p" && lower_name != "nextp2p.exe" && lower_name != "libnextp2p.so" {
        return false;
    }
    cmd.iter().any(|arg| arg == "--session")
}

fn is_rustdesk_parent_name(parent_name: &str, current_exe_name: &str) -> bool {
    let parent = parent_name.to_ascii_lowercase();
    let current = current_exe_name.to_ascii_lowercase();
    (!current.is_empty() && parent == current)
        || parent.contains("beamdesk")
        || parent.contains("rustdesk")
}

fn find_stale_nextp2p_pids(
    processes: &[ProcessSnapshot],
    active_pids: &HashSet<u32>,
    current_pid: u32,
    current_exe_name: &str,
    is_unix: bool,
) -> Vec<u32> {
    let by_pid: HashMap<u32, &ProcessSnapshot> =
        processes.iter().map(|proc| (proc.pid, proc)).collect();
    let mut stale = Vec::new();
    for proc in processes {
        if !is_rustdesk_nextp2p_process(&proc.name, &proc.cmd) || active_pids.contains(&proc.pid) {
            continue;
        }
        let is_orphan = match proc.parent_pid {
            None => true,
            Some(ppid) if ppid == current_pid => true,
            Some(1) if is_unix => true,
            Some(ppid) => match by_pid.get(&ppid) {
                None => true,
                Some(parent) => {
                    (parent.start_time > 0
                        && proc.start_time > 0
                        && parent.start_time > proc.start_time)
                        || !is_rustdesk_parent_name(&parent.name, current_exe_name)
                }
            },
        };
        if is_orphan {
            stale.push(proc.pid);
        }
    }
    stale
}

fn cleanup_stale_blocking(force: bool) {
    let last_cleanup = LAST_STALE_CLEANUP.get_or_init(|| StdMutex::new(None));
    {
        let mut guard = last_cleanup.lock().unwrap();
        if !force {
            if let Some(prev) = *guard {
                if prev.elapsed() < STALE_CLEANUP_MIN_INTERVAL {
                    return;
                }
            }
        }
        *guard = Some(StdInstant::now());
    }

    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessRefreshKind::new());
    let processes: Vec<ProcessSnapshot> = sys
        .processes()
        .iter()
        .map(|(pid, proc)| ProcessSnapshot {
            pid: pid.as_u32(),
            parent_pid: proc.parent().map(|p| p.as_u32()),
            name: proc.name().to_owned(),
            cmd: proc.cmd().to_vec(),
            start_time: proc.start_time(),
        })
        .collect();
    let active_pids = active_children().lock().unwrap().clone();
    let current_exe_name = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_default();
    let stale_pids = find_stale_nextp2p_pids(
        &processes,
        &active_pids,
        std::process::id(),
        &current_exe_name,
        cfg!(unix),
    );
    for pid in stale_pids {
        if let Some(proc) = sys.process(Pid::from_u32(pid)) {
            let _ = proc.kill();
        }
        terminate_pid(pid);
        log::warn!("Cleaned up stale nextp2p process pid={pid}");
    }
}

async fn cleanup_stale_async(force: bool) {
    let _ = tokio::task::spawn_blocking(move || cleanup_stale_blocking(force)).await;
}

struct PendingIncomingGuard {
    initiator_id: String,
    offer_id: String,
}

impl PendingIncomingGuard {
    fn register(initiator_id: &str, offer_id: &str) -> (Self, Arc<Notify>) {
        let cancel = Arc::new(Notify::new());
        {
            let mut pending = pending_incoming().lock().unwrap();
            if let Some((old_offer_id, old_cancel)) = pending.get(initiator_id) {
                if old_offer_id != offer_id {
                    old_cancel.notify_waiters();
                }
            }
            pending.insert(
                initiator_id.to_owned(),
                (offer_id.to_owned(), cancel.clone()),
            );
        }
        (
            Self {
                initiator_id: initiator_id.to_owned(),
                offer_id: offer_id.to_owned(),
            },
            cancel,
        )
    }
}

impl Drop for PendingIncomingGuard {
    fn drop(&mut self) {
        let mut pending = pending_incoming().lock().unwrap();
        if pending
            .get(&self.initiator_id)
            .is_some_and(|(id, _)| id == &self.offer_id)
        {
            pending.remove(&self.initiator_id);
        }
    }
}

impl Coordinator {
    fn build_http_client() -> ResultType<reqwest::Client> {
        let builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(4));
        #[cfg(target_os = "android")]
        let builder = {
            let client_config = hbb_common::verifier::client_config(false)?;
            builder.use_preconfigured_tls(client_config)
        };
        Ok(builder.build()?)
    }

    fn rebuild_http_client(&mut self) {
        if let Ok(http) = Self::build_http_client() {
            self.http = http;
        }
    }

    fn new() -> ResultType<Self> {
        let executable = resolve_nextp2p_executable().ok_or_else(|| {
            anyhow!("NextP2P fallback is unavailable: {NEXTP2P_EXECUTABLE} path unresolved")
        })?;
        if !executable.is_file() {
            bail!(
                "NextP2P fallback is unavailable: {} is missing",
                executable.display()
            );
        }
        let configured = Config::get_option("nextp2p-session-url");
        let url = if configured.is_empty() {
            reqwest::Url::parse("https://www.lyy9458.tech/v1/nextp2p")?
        } else {
            reqwest::Url::parse(&configured)?
        };
        if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
            bail!("NextP2P session URL must use HTTPS");
        }
        let configured_signal = Config::get_option("nextp2p-server");
        let signal_server = if configured_signal.is_empty() {
            format!("{HOST}:11010")
        } else {
            configured_signal
        };
        let http = Self::build_http_client()?;
        Ok(Self {
            http,
            url,
            signal_server,
            executable,
        })
    }

    async fn request<T: serde::de::DeserializeOwned>(
        &self,
        action: &str,
        fields: serde_json::Value,
    ) -> ResultType<T> {
        let (secret, public) = Config::get_key_pair();
        let secret = sign::SecretKey::from_slice(&secret)
            .ok_or_else(|| anyhow!("NextP2P device signing key is unavailable"))?;
        let device = Device {
            id: Config::get_id(),
            key: encode64(public),
        };
        let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let mut request = serde_json::json!({
            "device": device,
            "timestamp": timestamp,
            "nonce": Uuid::new_v4().simple().to_string(),
            "action": action,
        });
        if let (Some(request), Some(fields)) = (request.as_object_mut(), fields.as_object()) {
            request.extend(fields.clone());
        }
        let payload = serde_json::to_string(&request)?;
        let signed = serde_json::json!({
            "signature": encode64(sign::sign_detached(payload.as_bytes(), &secret).to_bytes()),
            "payload": payload,
        });
        let response = self
            .http
            .post(self.url.clone())
            .json(&signed)
            .send()
            .await?;
        if response.status() == reqwest::StatusCode::NOT_FOUND && action == "connect" {
            return Err(FatalConnectError(
                "NextP2P fallback is unavailable: target has not registered".to_owned(),
            )
            .into());
        }
        Ok(response.error_for_status()?.json().await?)
    }

    fn launch(
        &self,
        subcommand: &str,
        offer: &Offer,
        extra_args: &[&str],
        capture_stdout: bool,
    ) -> ResultType<FallbackProcess> {
        if !is_hex(&offer.offer_id, 32) || !is_hex(&offer.session_secret, 64) {
            bail!("Invalid NextP2P session offer");
        }
        let mut command = Command::new(&self.executable);
        command
            .arg(subcommand)
            .args([
                "--server",
                &self.signal_server,
                "--session",
                &offer.offer_id,
                "--timeout",
                "90",
            ])
            .args(extra_args)
            .env("NEXTP2P_SECRET", &offer.session_secret)
            .stdin(Stdio::null())
            .stdout(if capture_stdout {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(target_os = "windows")]
        command.creation_flags(CREATE_NO_WINDOW);
        let child = spawn_bound_child(command).context("Could not start nextp2p")?;
        let diag_tag = if subcommand == "accept" {
            "nextp2p-accept"
        } else {
            "nextp2p-connect"
        };
        Ok(FallbackProcess::new(child, diag_tag))
    }
}

fn is_hex(value: &str, length: usize) -> bool {
    value.len() == length && value.bytes().all(|b| b.is_ascii_hexdigit())
}

async fn try_open_from_pool(
    peer: &str,
    key: &str,
) -> Option<(Option<FallbackProcess>, ConnectionResult)> {
    let tunnel = {
        let map = shared_tunnels().lock().unwrap();
        map.get(peer).cloned()
    }?;
    if tunnel.is_closed() {
        evict_shared_tunnel(peer, &tunnel);
        return None;
    }
    let had_other_streams = tunnel.active_streams.load(Ordering::Acquire) > 0;
    match tunnel.open_secured_stream(peer, key).await {
        Ok((stream, pk)) => {
            diag_record(
                "pool",
                format!(
                    "reused shared NextP2P tunnel for peer={peer} label={} active={}",
                    tunnel.label,
                    tunnel.active_streams.load(Ordering::Acquire)
                ),
            );
            Some((
                None,
                Ok((
                    (stream, true, pk, None, tunnel.label),
                    (0, tunnel.rendezvous_server.clone()),
                )),
            ))
        }
        Err(err) => {
            let keep_tunnel = !tunnel.is_closed()
                && (err
                    .downcast_ref::<crate::p2p_mux::MuxStreamLimitError>()
                    .is_some()
                    || had_other_streams
                    || tunnel.active_streams.load(Ordering::Acquire) > 1);
            if keep_tunnel {
                diag_record(
                    "pool",
                    format!(
                        "cached NextP2P tunnel for peer={peer} failed to open stream ({err:#}); keeping tunnel active"
                    ),
                );
            } else {
                diag_record(
                    "pool",
                    format!("cached NextP2P tunnel for peer={peer} failed ({err:#}); evicting"),
                );
                tunnel.close();
            }
            None
        }
    }
}

pub(crate) async fn try_reuse_tunnel(
    peer: &str,
    key: &str,
) -> Option<(Option<FallbackProcess>, ConnectionResult)> {
    if Config::is_proxy() || hbb_common::is_ip_str(peer) {
        return None;
    }
    if let Some(reused) = try_open_from_pool(peer, key).await {
        return Some(reused);
    }
    // If another session is already establishing a NextP2P tunnel to this peer,
    // wait for it rather than starting a redundant native or NextP2P punch.
    let lock = peer_connect_lock(peer);
    if lock.try_lock().is_err() {
        diag_record(
            "pool",
            format!("waiting for in-flight NextP2P tunnel to peer={peer}"),
        );
        let _guard = lock.lock().await;
        return try_open_from_pool(peer, key).await;
    }
    None
}

pub(crate) async fn after_native_attempt(
    peer: &str,
    key: &str,
    result: ConnectionResult,
) -> (Option<FallbackProcess>, ConnectionResult) {
    let Err(error) = &result else {
        return (None, result);
    };
    let Some(native) = error.downcast_ref::<NativeDirectUnavailable>() else {
        return (None, result);
    };
    let effective_key = if key.is_empty() {
        config::RS_PUB_KEY
    } else {
        key
    };
    let Some(server_key) = get_rs_pk(effective_key) else {
        diag_record(
            "fallback",
            format!("skip peer={peer}: rendezvous public key unavailable"),
        );
        return (None, result);
    };
    let Ok((id, public)) = decode_id_pk(&native.signed_peer, &server_key) else {
        diag_record(
            "fallback",
            format!("skip peer={peer}: failed to decode signed peer key"),
        );
        return (None, result);
    };
    if id != peer
        || Config::is_proxy()
        || (Config::get_option("nextp2p-session-url").is_empty()
            && native.rendezvous_server != HOST
            && native.rendezvous_server != format!("{HOST}:21116"))
    {
        diag_record(
            "fallback",
            format!(
                "skip peer={peer}: id_match={} proxy={} rendezvous={}",
                id == peer,
                Config::is_proxy(),
                native.rendezvous_server
            ),
        );
        return (None, result);
    }

    let lock = peer_connect_lock(peer);
    let _connect_guard = lock.lock().await;
    if let Some(reused) = try_open_from_pool(peer, effective_key).await {
        return reused;
    }

    diag_record(
        "fallback",
        format!(
            "native direct unavailable for peer={peer} via {}, starting NextP2P (local_nat={})",
            native.rendezvous_server,
            local_nat_type()
        ),
    );
    let target = Device {
        id,
        key: encode64(public),
    };
    match connect(
        target,
        effective_key,
        &native.signed_peer,
        &native.rendezvous_server,
    )
    .await
    {
        Ok((process, stream, pk, label)) => {
            diag_record(
                "fallback",
                format!("NextP2P connected to peer={peer} label={label}"),
            );
            (
                process,
                Ok((
                    (stream, true, pk, None, label),
                    (0, native.rendezvous_server.clone()),
                )),
            )
        }
        Err(e) => {
            diag_record(
                "fallback",
                format!("NextP2P connection FAILED for peer={peer}: {e:#}"),
            );
            log::warn!("NextP2P connection failed: {e:#}");
            if e.is::<Nat4MultiqueueRetryableError>() {
                (None, Err(anyhow!(NAT4_MULTIQUEUE_RETRYABLE_ERR)))
            } else {
                (None, Err(anyhow!("Connection failed")))
            }
        }
    }
}

async fn connect(
    target: Device,
    key: &str,
    signed_peer: &[u8],
    rendezvous_server: &str,
) -> ResultType<(Option<FallbackProcess>, Stream, Option<Vec<u8>>, &'static str)> {
    let coordinator = Coordinator::new()?;
    cleanup_stale_async(false).await;
    let mut legacy_retried = false;
    let mut attempt = 1usize;
    while attempt <= MAX_CONNECT_ATTEMPTS {
        let try_mux = !is_legacy_non_mux(&target.id);
        diag_record(
            "connect",
            format!(
                "attempt {attempt}/{MAX_CONNECT_ATTEMPTS} target={} mux={try_mux}",
                target.id
            ),
        );
        match connect_once(
            &coordinator,
            &target,
            key,
            signed_peer,
            rendezvous_server,
            try_mux,
        )
        .await
        {
            Ok(conn) => return Ok(conn),
            Err(err) if err.is::<LegacyPeerFallbackError>() && !legacy_retried => {
                legacy_retried = true;
                diag_record(
                    "connect",
                    format!(
                        "peer={} does not support mux; retrying in legacy mode",
                        target.id
                    ),
                );
                continue;
            }
            Err(err)
                if !err.is::<FatalConnectError>()
                    && !err.is::<Nat4MultiqueueRetryableError>()
                    && attempt < MAX_CONNECT_ATTEMPTS =>
            {
                diag_record(
                    "connect",
                    format!(
                        "attempt {attempt}/{MAX_CONNECT_ATTEMPTS} failed: {err:#}; retrying in {}s",
                        CONNECT_RETRY_DELAY.as_secs()
                    ),
                );
                log::warn!(
                    "NextP2P attempt {attempt}/{MAX_CONNECT_ATTEMPTS} failed: {err:#}; retrying"
                );
                cleanup_stale_async(true).await;
                sleep(CONNECT_RETRY_DELAY).await;
                attempt += 1;
            }
            Err(err) => {
                diag_record(
                    "connect",
                    format!("attempt {attempt}/{MAX_CONNECT_ATTEMPTS} terminal error: {err:#}"),
                );
                return Err(err);
            }
        }
    }
    bail!("Connection failed")
}

enum MuxTransportOutcome {
    Muxed {
        process: FallbackProcess,
        stream: TcpStream,
        label: &'static str,
    },
    LegacyPeerDetected,
}

async fn connect_once(
    coordinator: &Coordinator,
    target: &Device,
    key: &str,
    signed_peer: &[u8],
    rendezvous_server: &str,
    try_mux: bool,
) -> ResultType<(Option<FallbackProcess>, Stream, Option<Vec<u8>>, &'static str)> {
    let offer: Offer = coordinator
        .request("connect", serde_json::json!({"target": target}))
        .await
        .context("session-service connect request failed")?;
    diag_record(
        "connect",
        format!(
            "offer issued offer={}.. target={} server={}",
            short_id(&offer.offer_id),
            target.id,
            coordinator.signal_server
        ),
    );
    if offer.target != *target
        || offer.initiator.id != Config::get_id()
        || offer.initiator.key != encode64(Config::get_key_pair().1)
    {
        return Err(FatalConnectError("NextP2P session identity mismatch".to_owned()).into());
    }

    if try_mux {
        if let Ok(rt) = mux_rt_handle() {
            let coord_cloned = coordinator.clone();
            let offer_cloned = offer.clone();
            let outcome = rt
                .spawn(async move { connect_transport_mux(&coord_cloned, &offer_cloned).await })
                .await
                .map_err(|err| anyhow!("NextP2P mux setup task failed: {err}"))??;
            match outcome {
                MuxTransportOutcome::LegacyPeerDetected => {
                    mark_legacy_non_mux(&target.id);
                    return Err(LegacyPeerFallbackError.into());
                }
                MuxTransportOutcome::Muxed {
                    process,
                    stream: transport,
                    label,
                } => {
                    let tunnel = SharedTunnel::new(
                        rt,
                        target.id.clone(),
                        signed_peer.to_vec(),
                        rendezvous_server.to_owned(),
                        label,
                        process,
                        transport,
                    );
                    match tunnel.open_secured_stream(&target.id, key).await {
                        Ok((stream, pk)) => {
                            let previous = {
                                let mut map = shared_tunnels().lock().unwrap();
                                map.insert(target.id.clone(), tunnel.clone())
                            };
                            if let Some(prev) = previous {
                                prev.close();
                            }
                            diag_record(
                                "pool",
                                format!(
                                    "established shared NextP2P mux tunnel for peer={} label={label}",
                                    target.id
                                ),
                            );
                            return Ok((None, stream, pk, label));
                        }
                        Err(err) => {
                            tunnel.close();
                            return Err(err);
                        }
                    }
                }
            }
        }
    }

    let (process, transport, label) = connect_transport(coordinator, &offer).await?;
    let secured = async {
        transport.set_nodelay(true)?;
        let addr = transport.local_addr()?;
        let mut stream = Stream::from(transport, addr);
        let pk =
            Client::secure_connection(&target.id, signed_peer.to_vec(), key, &mut stream).await?;
        if !stream.is_secured() || pk.is_none() {
            return Err(FatalConnectError("NextP2P peer authentication failed".to_owned()).into());
        }
        Ok::<_, hbb_common::anyhow::Error>((stream, pk))
    }
    .await;
    match secured {
        Ok((stream, pk)) => Ok((Some(process), stream, pk, label)),
        Err(err) => {
            process.shutdown().await;
            Err(err)
        }
    }
}

async fn connect_transport_mux(
    coordinator: &Coordinator,
    offer: &Offer,
) -> ResultType<MuxTransportOutcome> {
    let (process, local_addr, label) = launch_connect_helper(coordinator, offer).await?;
    match timeout(HANDSHAKE_TIMEOUT, negotiate_client_mux(local_addr)).await {
        Ok(Ok(Some(stream))) => Ok(MuxTransportOutcome::Muxed {
            process,
            stream,
            label,
        }),
        Ok(Ok(None)) => {
            process.shutdown().await;
            Ok(MuxTransportOutcome::LegacyPeerDetected)
        }
        Ok(Err(err)) => {
            diag_record(
                "connect",
                format!(
                    "mux handshake failed offer={}..: {err:#}",
                    short_id(&offer.offer_id)
                ),
            );
            process.shutdown().await;
            Err(err)
        }
        Err(_) => {
            diag_record(
                "connect",
                format!(
                    "mux handshake timed out after {}s offer={}..",
                    HANDSHAKE_TIMEOUT.as_secs(),
                    short_id(&offer.offer_id)
                ),
            );
            process.shutdown().await;
            bail!("NextP2P mux handshake timed out")
        }
    }
}

async fn launch_connect_helper(
    coordinator: &Coordinator,
    offer: &Offer,
) -> ResultType<(FallbackProcess, SocketAddr, &'static str)> {
    let mut process = coordinator.launch("connect", offer, &["--listen", "127.0.0.1:0"], true)?;
    let stdout = process
        .take_stdout()
        .ok_or_else(|| anyhow!("nextp2p stdout unavailable"))?;

    let ready_event = timeout(CONNECT_TIMEOUT, wait_helper_ready(stdout)).await;
    let (local_addr, label) = match ready_event {
        Ok(Ok(ev)) => {
            let addr: SocketAddr = match ev
                .listen
                .as_deref()
                .ok_or_else(|| anyhow!("nextp2p ready event missing listen address"))
                .and_then(|s| s.parse::<SocketAddr>().context("invalid nextp2p listen address"))
            {
                Ok(addr) if addr.ip().is_loopback() => addr,
                Ok(_) => {
                    process.shutdown().await;
                    bail!("nextp2p listen address must be loopback");
                }
                Err(err) => {
                    process.shutdown().await;
                    return Err(err);
                }
            };
            log::info!(
                "NextP2P tunnel ready: engine={} strategy={} transport={}",
                ev.engine,
                ev.strategy,
                ev.transport
            );
            diag_record(
                "connect",
                format!(
                    "tunnel ready offer={}.. engine={} strategy={} transport={} listen={addr}",
                    short_id(&offer.offer_id),
                    ev.engine,
                    ev.strategy,
                    ev.transport
                ),
            );
            let label = if ev.engine == "nat4-fastp2p" {
                "NextP2P/NAT4"
            } else {
                "NextP2P"
            };
            (addr, label)
        }
        Ok(Err(err)) => {
            diag_record(
                "connect",
                format!(
                    "helper failed offer={}..: {err:#}",
                    short_id(&offer.offer_id)
                ),
            );
            process.shutdown().await;
            return Err(err);
        }
        Err(_) => {
            diag_record(
                "connect",
                format!(
                    "helper ready timed out after {}s offer={}..",
                    CONNECT_TIMEOUT.as_secs(),
                    short_id(&offer.offer_id)
                ),
            );
            process.shutdown().await;
            bail!("NextP2P did not establish a direct tunnel in time");
        }
    };
    Ok((process, local_addr, label))
}

async fn connect_transport(
    coordinator: &Coordinator,
    offer: &Offer,
) -> ResultType<(FallbackProcess, TcpStream, &'static str)> {
    let (process, local_addr, label) = launch_connect_helper(coordinator, offer).await?;
    match timeout(HANDSHAKE_TIMEOUT, wait_for_forwarded_handshake(local_addr)).await {
        Ok(Ok(stream)) => Ok((process, stream, label)),
        Ok(Err(err)) => {
            diag_record(
                "connect",
                format!(
                    "forwarded handshake failed offer={}..: {err:#}",
                    short_id(&offer.offer_id)
                ),
            );
            process.shutdown().await;
            Err(err)
        }
        Err(_) => {
            diag_record(
                "connect",
                format!(
                    "forwarded handshake timed out after {}s offer={}..",
                    HANDSHAKE_TIMEOUT.as_secs(),
                    short_id(&offer.offer_id)
                ),
            );
            process.shutdown().await;
            bail!("NextP2P forwarded handshake timed out")
        }
    }
}

async fn negotiate_client_mux(local: SocketAddr) -> ResultType<Option<TcpStream>> {
    let mut stream = TcpStream::connect(local).await?;
    let _ = stream.set_nodelay(true);
    stream.write_all(&MUX_CLIENT_HELLO).await?;
    let mut first = [0u8; 1];
    if stream.peek(&mut first).await? == 0 {
        bail!("NextP2P closed the connection before the peer responded");
    }
    if first[0] != MUX_SERVER_ACK[0] {
        return Ok(None);
    }
    let mut ack = [0u8; 8];
    stream.read_exact(&mut ack).await?;
    if ack != MUX_SERVER_ACK {
        bail!("Unexpected NextP2P mux acknowledgement");
    }
    Ok(Some(stream))
}

async fn negotiate_server_mux(stream: &mut TcpStream) -> ResultType<bool> {
    let mut first = [0u8; 1];
    match timeout(SERVER_MUX_PEEK_TIMEOUT, stream.peek(&mut first)).await {
        Ok(Ok(0)) => bail!("NextP2P peer closed before handshake"),
        Ok(Ok(_)) if first[0] == MUX_CLIENT_HELLO[0] => {
            let mut hello = [0u8; 8];
            timeout(HANDSHAKE_TIMEOUT, stream.read_exact(&mut hello))
                .await
                .map_err(|_| anyhow!("NextP2P mux hello timed out"))??;
            if hello != MUX_CLIENT_HELLO {
                bail!("Invalid NextP2P mux hello");
            }
            stream.write_all(&MUX_SERVER_ACK).await?;
            Ok(true)
        }
        Ok(Ok(_)) => Ok(false),
        Ok(Err(err)) => Err(err.into()),
        Err(_) => Ok(false),
    }
}

async fn wait_helper_ready(stdout: tokio::process::ChildStdout) -> ResultType<HelperEvent> {
    let mut lines = BufReader::new(stdout).lines();
    while let Some(line) = lines.next_line().await? {
        if let Ok(ev) = serde_json::from_str::<HelperEvent>(&line) {
            if ev.event == "ready" {
                return Ok(ev);
            }
            if ev.event == "failed" {
                if ev.reason.contains("nat4-multiqueue-retryable") {
                    return Err(Nat4MultiqueueRetryableError(ev.reason).into());
                }
                bail!("nextp2p failed: {}", ev.reason);
            }
        }
    }
    bail!("nextp2p exited before tunnel became ready")
}

async fn wait_for_forwarded_handshake(local: SocketAddr) -> ResultType<TcpStream> {
    let stream = TcpStream::connect(local).await?;
    if stream.peek(&mut [0u8; 1]).await? == 0 {
        bail!("NextP2P closed the connection before the peer responded");
    }
    Ok(stream)
}

pub(crate) async fn receive_invites(server: ServerPtr) {
    use hbb_common::tokio::time::Instant;

    let mut coordinator = match Coordinator::new() {
        Ok(c) => c,
        Err(err) => {
            diag_record("service", format!("receive_invites disabled: {err:#}"));
            return;
        }
    };
    cleanup_stale_async(true).await;
    let mut seen = HashMap::new();
    let mut last_network_gen = NETWORK_GEN.load(Ordering::Acquire);
    let mut consecutive_poll_errors: u32 = 0;
    loop {
        let notified = NETWORK_NOTIFY.notified();
        tokio::select! {
            _ = sleep(Duration::from_secs(3)) => {}
            _ = notified => {}
        }
        let current_network_gen = NETWORK_GEN.load(Ordering::Acquire);
        if current_network_gen != last_network_gen {
            last_network_gen = current_network_gen;
            coordinator.rebuild_http_client();
            consecutive_poll_errors = 0;
            tokio::spawn(cleanup_stale_async(true));
            log::info!("NextP2P coordinator refreshing after network change");
        } else if consecutive_poll_errors >= 3 {
            coordinator.rebuild_http_client();
            consecutive_poll_errors = 0;
        }
        if !accepts_incoming() {
            continue;
        }
        let inbox: Inbox = match coordinator.request("poll", serde_json::Value::Null).await {
            Ok(inbox) => {
                if consecutive_poll_errors > 0 {
                    diag_record("service", "session-service poll reconnected");
                    log::info!("NextP2P coordinator reconnected");
                    consecutive_poll_errors = 0;
                }
                inbox
            }
            Err(err) => {
                consecutive_poll_errors = consecutive_poll_errors.saturating_add(1);
                if consecutive_poll_errors == 1 || consecutive_poll_errors % 20 == 0 {
                    diag_record(
                        "service",
                        format!("session-service poll error #{consecutive_poll_errors}: {err}"),
                    );
                }
                hbb_common::throttled_log!(
                    Duration::from_secs(60),
                    debug,
                    "NextP2P coordinator unavailable: {err}"
                );
                continue;
            }
        };
        seen.retain(|_, when: &mut Instant| when.elapsed() < Duration::from_secs(60));
        for offer in inbox.offers {
            if seen.contains_key(&offer.offer_id)
                || offer.target.id != Config::get_id()
                || offer.target.key != encode64(Config::get_key_pair().1)
            {
                continue;
            }
            seen.insert(offer.offer_id.clone(), Instant::now());
            let coordinator = coordinator.clone();
            let server = server.clone();
            tokio::spawn(async move {
                if let Err(err) = receive_offer(&coordinator, &offer, server).await {
                    log::trace!("NextP2P incoming connection ended: {err:#}");
                }
            });
        }
    }
}

fn accepts_incoming() -> bool {
    !config::is_outgoing_only()
        && !Config::is_proxy()
        && Config::get_option("whitelist").trim().is_empty()
        && !config::option2bool("stop-service", &Config::get_option("stop-service"))
}

async fn receive_offer(
    coordinator: &Coordinator,
    offer: &Offer,
    server: ServerPtr,
) -> ResultType<()> {
    diag_record(
        "accept",
        format!(
            "incoming offer={}.. from initiator={} server={}",
            short_id(&offer.offer_id),
            offer.initiator.id,
            coordinator.signal_server
        ),
    );
    cleanup_stale_async(false).await;
    let (pending_guard, cancel) = PendingIncomingGuard::register(&offer.initiator.id, &offer.offer_id);

    let accepted = timeout(CONNECT_TIMEOUT, async {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let forward_addr = listener.local_addr()?;
        let forward_arg = forward_addr.to_string();
        let mut process =
            coordinator.launch("accept", offer, &["--forward", &forward_arg], false)?;

        let stream_res = loop {
            let (stream, remote) = tokio::select! {
                accepted = listener.accept() => match accepted {
                    Ok(pair) => pair,
                    Err(err) => break Err(err.into()),
                },
                status = process.wait() => {
                    match status {
                        Ok(st) => break Err(anyhow!("nextp2p stopped before connecting ({st})")),
                        Err(err) => break Err(err.into()),
                    }
                }
                _ = cancel.notified() => {
                    break Err(anyhow!("NextP2P incoming offer superseded"));
                }
            };
            if remote.ip().is_loopback() {
                break Ok::<_, hbb_common::anyhow::Error>((stream, remote, forward_addr));
            }
        };

        match stream_res {
            Ok((stream, remote, local_addr)) => {
                drop(listener);
                Ok((process, stream, remote, local_addr))
            }
            Err(err) => {
                process.shutdown().await;
                Err(err)
            }
        }
    })
    .await;

    let (process, stream, remote, local_addr) = match accepted {
        Ok(Ok(res)) => {
            diag_record(
                "accept",
                format!(
                    "tunnel connected offer={}.. local_forward={}",
                    short_id(&offer.offer_id),
                    res.3
                ),
            );
            res
        }
        Ok(Err(err)) => {
            diag_record(
                "accept",
                format!(
                    "incoming handshake failed offer={}..: {err:#}",
                    short_id(&offer.offer_id)
                ),
            );
            hbb_common::throttled_log!(
                Duration::from_secs(60),
                warn,
                "NextP2P incoming handshake failed: {err:#}"
            );
            return Err(err);
        }
        Err(_) => {
            diag_record(
                "accept",
                format!(
                    "incoming connection timed out after {}s offer={}..",
                    CONNECT_TIMEOUT.as_secs(),
                    short_id(&offer.offer_id)
                ),
            );
            cleanup_stale_async(true).await;
            bail!("NextP2P incoming connection timed out");
        }
    };

    drop(pending_guard);
    let session_result = async {
        if !accepts_incoming() {
            bail!("NextP2P incoming connection is disabled");
        }
        let mut stream = stream;
        stream.set_nodelay(true)?;
        if negotiate_server_mux(&mut stream).await? {
            diag_record(
                "accept",
                format!(
                    "mux tunnel active offer={}.. initiator={}",
                    short_id(&offer.offer_id),
                    offer.initiator.id
                ),
            );
            let (mux, mut incoming) = MuxSession::start_server(stream);
            while let Some(sub_stream) = incoming.recv().await {
                if !accepts_incoming() {
                    mux.close();
                    break;
                }
                let server = server.clone();
                let sub_local = sub_stream.local_addr().unwrap_or(local_addr);
                tokio::spawn(async move {
                    let _ = sub_stream.set_nodelay(true);
                    if let Err(err) = server::create_tcp_connection(
                        server,
                        Stream::from(sub_stream, sub_local),
                        remote,
                        true,
                        Default::default(),
                    )
                    .await
                    {
                        log::trace!("NextP2P mux sub-session ended: {err:#}");
                    }
                });
            }
            mux.wait_closed().await;
            return Ok(());
        }
        server::create_tcp_connection(
            server,
            Stream::from(stream, local_addr),
            remote,
            true,
            Default::default(),
        )
        .await
    }
    .await;
    process.shutdown().await;
    session_result
}

static UDP_NAT: AtomicI32 = AtomicI32::new(-1);
// 0 = idle (needs probe), 1 = probing, 2 = done
static NAT_PROBE_STATE: AtomicU8 = AtomicU8::new(0);

fn spawn_local_nat_probe() {
    if NAT_PROBE_STATE
        .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let thread = std::thread::Builder::new()
        .name("nextp2p-nat-probe".to_owned())
        .spawn(|| {
            #[cfg(target_os = "windows")]
            use std::os::windows::process::CommandExt as _;
            let helper_probe = || {
                let server = Config::get_option("nextp2p-server");
                let server = if server.is_empty() {
                    format!("{HOST}:11010")
                } else {
                    server
                };
                resolve_nextp2p_executable()
                    .filter(|p| p.is_file())
                    .and_then(|path| {
                        let mut command = std::process::Command::new(path);
                        #[cfg(target_os = "windows")]
                        command.creation_flags(CREATE_NO_WINDOW);
                        let output = command
                            .args(["probe", "--server", &server])
                            .stdin(Stdio::null())
                            .output()
                            .ok()?;
                        if output.status.success() {
                            let stdout_str = String::from_utf8_lossy(&output.stdout);
                            diag_record("nat-probe", format!("probe ok: {}", stdout_str.trim()));
                            udp_nat_from_probe(&output.stdout)
                        } else {
                            let stderr_str = String::from_utf8_lossy(&output.stderr);
                            diag_record(
                                "nat-probe",
                                format!(
                                    "probe failed status={} stderr={}",
                                    output.status,
                                    stderr_str.trim()
                                ),
                            );
                            None
                        }
                    })
            };
            let nat = helper_probe().or_else(|| {
                let stun_nat = probe_symmetric_udp();
                if let Some(code) = stun_nat {
                    diag_record("nat-probe", format!("stun fallback detected {}", nat_label(code)));
                }
                stun_nat
            });
            UDP_NAT.store(nat.unwrap_or(0), Ordering::Relaxed);
            NAT_PROBE_STATE.store(2, Ordering::Release);
        });
    if thread.is_err() {
        UDP_NAT.store(0, Ordering::Relaxed);
        NAT_PROBE_STATE.store(2, Ordering::Release);
    }
}

fn refresh_local_nat_type() {
    if NAT_PROBE_STATE
        .compare_exchange(2, 0, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        spawn_local_nat_probe();
    }
}

pub(crate) fn local_nat_type() -> &'static str {
    spawn_local_nat_probe();
    nat_label(UDP_NAT.load(Ordering::Relaxed))
}

#[cfg_attr(not(feature = "flutter"), allow(dead_code))]
pub(crate) fn trigger_local_nat_reprobe() -> &'static str {
    if NAT_PROBE_STATE
        .compare_exchange(2, 0, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        UDP_NAT.store(-1, Ordering::Relaxed);
    }
    spawn_local_nat_probe();
    nat_label(UDP_NAT.load(Ordering::Relaxed))
}

fn probe_symmetric_udp() -> Option<i32> {
    use std::net::{ToSocketAddrs, UdpSocket};
    use stunclient::StunClient;

    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    let servers = [
        "stun.miwifi.com:3478",
        "stun.chat.bilibili.com:3478",
        "stun.hitv.com:3478",
    ];
    let mut reference: Option<(SocketAddr, StunClient, SocketAddr)> = None;
    for server in servers {
        let Some(addr) = server
            .to_socket_addrs()
            .ok()
            .and_then(|mut addrs| addrs.find(SocketAddr::is_ipv4))
        else {
            continue;
        };
        let mut client = StunClient::new(addr);
        client.set_timeout(Duration::from_secs(2));
        let Ok(mapped) = client.query_external_address(&socket) else {
            continue;
        };
        let Some((reference_addr, reference_client, reference_mapping)) = &reference else {
            reference = Some((addr, client, mapped));
            continue;
        };
        if addr.ip() != reference_addr.ip()
            && mapped.ip() == reference_mapping.ip()
            && mapped.port() != reference_mapping.port()
            && reference_client.query_external_address(&socket).ok() == Some(*reference_mapping)
            && client.query_external_address(&socket).ok() == Some(mapped)
        {
            return Some(6);
        }
    }
    None
}

fn udp_nat_from_probe(output: &[u8]) -> Option<i32> {
    let report: serde_json::Value = serde_json::from_slice(output).ok()?;
    let nat = report.get("udp_nat_type")?.as_str()?;
    match nat {
        "Unknown" => Some(0),
        "OpenInternet" => Some(1),
        "FullCone" => Some(3),
        "Restricted" => Some(4),
        "PortRestricted" => Some(5),
        "SymmetricStepped"
        | "SymmetricPba"
        | "SymmetricMultiEgress"
        | "SymmetricRandom"
        | "Symmetric" => Some(6),
        _ => None,
    }
}

fn nat_label(udp_nat: i32) -> &'static str {
    match udp_nat {
        -1 => "detecting",
        1 => "Open Internet",
        3 => "NAT1",
        4 => "NAT2",
        5 => "NAT3",
        6 => "NAT4",
        _ => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::{
        extract_lib_dir_from_proc_maps, find_stale_nextp2p_pids, is_rustdesk_nextp2p_process,
        nat_label, negotiate_client_mux, negotiate_server_mux, trim_to_tail_lines,
        udp_nat_from_probe, HelperEvent, ProcessSnapshot,
    };
    use hbb_common::tokio::{
        self,
        io::AsyncWriteExt,
        net::{TcpListener, TcpStream},
    };
    use std::{collections::HashSet, net::Ipv4Addr, path::PathBuf};

    #[test]
    fn trims_diag_log_on_line_boundary() {
        let data = b"line1\nline2\nline3\nline4\n";
        assert_eq!(trim_to_tail_lines(data, 12), b"line3\nline4\n");
        assert_eq!(trim_to_tail_lines(data, 64), data);
    }

    #[test]
    fn parses_nextp2p_ready_event() {
        let line = r#"{"event":"ready","engine":"nat4-fastp2p","strategy":"nat4-cross-stepped","transport":"quic","peer":"1.2.3.4:5678","local_nat":"SymmetricStepped","peer_nat":"SymmetricStepped","listen":"127.0.0.1:54321"}"#;
        let ev: HelperEvent = serde_json::from_str(line).unwrap();
        assert_eq!(ev.event, "ready");
        assert_eq!(ev.engine, "nat4-fastp2p");
        assert_eq!(ev.listen.as_deref(), Some("127.0.0.1:54321"));
    }

    #[test]
    fn parses_udp_nat_labels_from_nextp2p_probe() {
        let cases: &[(&[u8], &str)] = &[
            (br#"{"udp_nat_type":"PortRestricted","label":"NAT3"}"#, "NAT3"),
            (br#"{"udp_nat_type":"SymmetricStepped","label":"NAT4"}"#, "NAT4"),
            (br#"{"udp_nat_type":"SymmetricPba","label":"NAT4"}"#, "NAT4"),
            (br#"{"udp_nat_type":"OpenInternet"}"#, "Open Internet"),
            (br#"{"udp_nat_type":"Unknown"}"#, "unknown"),
        ];
        for (report, label) in cases {
            assert_eq!(nat_label(udp_nat_from_probe(report).unwrap_or(0)), *label);
        }
    }

    #[test]
    fn identifies_only_orphan_nextp2p_processes() {
        let cmd = vec![
            "nextp2p".to_owned(),
            "connect".to_owned(),
            "--session".to_owned(),
            "0123456789abcdef0123456789abcdef".to_owned(),
        ];
        let processes = vec![
            ProcessSnapshot {
                pid: 1000,
                parent_pid: Some(1),
                name: "rustdesk".to_owned(),
                cmd: vec!["rustdesk".to_owned()],
                start_time: 100,
            },
            ProcessSnapshot {
                pid: 2001,
                parent_pid: Some(9999),
                name: "nextp2p".to_owned(),
                cmd: cmd.clone(),
                start_time: 50,
            },
            ProcessSnapshot {
                pid: 2002,
                parent_pid: Some(1000),
                name: "nextp2p".to_owned(),
                cmd: cmd.clone(),
                start_time: 120,
            },
            ProcessSnapshot {
                pid: 2003,
                parent_pid: Some(1),
                name: "nextp2p".to_owned(),
                cmd: vec!["nextp2p".to_owned(), "probe".to_owned()],
                start_time: 120,
            },
        ];
        let active = HashSet::from([2002]);
        let stale = find_stale_nextp2p_pids(&processes, &active, 1000, "rustdesk", true);
        assert_eq!(stale, vec![2001]);
    }

    #[test]
    fn recognizes_android_libnextp2p_and_proc_maps_dir() {
        assert!(is_rustdesk_nextp2p_process(
            "libnextp2p.so",
            &[
                "libnextp2p.so".to_owned(),
                "connect".to_owned(),
                "--session".to_owned(),
                "0123456789abcdef0123456789abcdef".to_owned(),
            ]
        ));
        let maps = "7b12340000-7b12350000 r-xp 00000000 fd:00 1234 /data/app/~~abc==/com.carriez.flutter_hbb-xyz==/lib/arm64/librustdesk.so\n";
        assert_eq!(
            extract_lib_dir_from_proc_maps(maps),
            Some(PathBuf::from(
                "/data/app/~~abc==/com.carriez.flutter_hbb-xyz==/lib/arm64"
            ))
        );
    }

    #[tokio::test]
    async fn negotiates_mux_between_new_client_and_new_server() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server_task = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            negotiate_server_mux(&mut stream).await.unwrap()
        });
        let client_res = negotiate_client_mux(addr).await.unwrap();
        assert!(client_res.is_some());
        assert!(server_task.await.unwrap());
    }

    #[tokio::test]
    async fn detects_legacy_server_without_mux_support() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server_task = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            // Simulate a legacy RustDesk SignedId frame (BytesCodec 2-byte length header).
            stream.write_all(&[0x85, 0x01, 0x0a, 0x0b]).await.unwrap();
        });
        let client_res = negotiate_client_mux(addr).await.unwrap();
        assert!(client_res.is_none());
        server_task.await.unwrap();
    }

    #[tokio::test]
    async fn allows_legacy_client_to_connect_to_new_server() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let client_task = tokio::spawn(async move {
            // Legacy client waits for server's SignedId without sending anything first.
            let _stream = TcpStream::connect(addr).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
        });
        let (mut server_stream, _) = listener.accept().await.unwrap();
        assert!(!negotiate_server_mux(&mut server_stream).await.unwrap());
        client_task.await.unwrap();
    }
}
