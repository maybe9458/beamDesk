use hbb_common::{
    anyhow::anyhow,
    bail, log,
    tokio::{
        self,
        io::{AsyncReadExt, AsyncWriteExt},
        net::{
            tcp::{OwnedReadHalf, OwnedWriteHalf},
            TcpListener, TcpStream,
        },
        runtime::Handle,
        sync::{mpsc, oneshot, Notify},
        time::{sleep, timeout},
    },
    ResultType,
};
use std::{
    any::Any,
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        Arc, Mutex as StdMutex,
    },
    time::Duration,
};

// Starts with 0xFF so it can never collide with RustDesk's BytesCodec SignedId
// preamble (a 0xFF first byte encodes a 4-byte length header over ~300 MB).
pub(crate) const MUX_CLIENT_HELLO: [u8; 8] = *b"\xffBDMUX01";
pub(crate) const MUX_SERVER_ACK: [u8; 8] = *b"\xffBDMOK01";

const FRAME_HEADER_LEN: usize = 9;
const FRAME_OPEN: u8 = 1;
const FRAME_DATA: u8 = 2;
const FRAME_FIN: u8 = 3;
const FRAME_RST: u8 = 4;
const FRAME_WINDOW_UPDATE: u8 = 5;
const FRAME_PING: u8 = 6;
const FRAME_PONG: u8 = 7;

const MAX_FRAME_PAYLOAD: usize = 16 * 1024;
const INITIAL_STREAM_WINDOW: u32 = 1024 * 1024;
const WINDOW_UPDATE_THRESHOLD: u32 = INITIAL_STREAM_WINDOW / 2;
const MAX_STREAMS_PER_TUNNEL: usize = 32;
const CTRL_CHANNEL_CAP: usize = 128;
const DATA_CHANNEL_CAP: usize = 64;
const SERVER_INCOMING_CAP: usize = 32;
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(15);
const KEEPALIVE_TIMEOUT: Duration = Duration::from_secs(10);
const SERVER_IDLE_TIMEOUT: Duration = Duration::from_secs(90);
const GRACEFUL_FIN_DRAIN: Duration = Duration::from_secs(2);
const LOOPBACK_ACCEPT_TIMEOUT: Duration = Duration::from_secs(2);

struct MuxFrame {
    kind: u8,
    stream_id: u32,
    payload: Vec<u8>,
}

impl MuxFrame {
    fn control(kind: u8, stream_id: u32) -> Self {
        Self {
            kind,
            stream_id,
            payload: Vec::new(),
        }
    }

    fn u32_frame(kind: u8, stream_id: u32, value: u32) -> Self {
        Self {
            kind,
            stream_id,
            payload: value.to_be_bytes().to_vec(),
        }
    }

    fn data(stream_id: u32, payload: Vec<u8>) -> Self {
        Self {
            kind: FRAME_DATA,
            stream_id,
            payload,
        }
    }
}

enum IncomingEvent {
    Data(Vec<u8>),
    Fin,
    Abort,
}

struct SendWindow {
    remaining: StdMutex<u32>,
    closed: AtomicBool,
    notify: Notify,
}

impl SendWindow {
    fn new() -> Self {
        Self {
            remaining: StdMutex::new(INITIAL_STREAM_WINDOW),
            closed: AtomicBool::new(false),
            notify: Notify::new(),
        }
    }

    fn add_credit(&self, delta: u32) {
        if delta == 0 {
            return;
        }
        {
            let mut rem = self.remaining.lock().unwrap();
            *rem = rem.saturating_add(delta);
        }
        self.notify.notify_waiters();
    }

    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.notify.notify_waiters();
    }

    async fn acquire(&self, desired: usize, shutdown: &Notify) -> Option<usize> {
        let want = desired.min(MAX_FRAME_PAYLOAD) as u32;
        if want == 0 {
            return Some(0);
        }
        loop {
            let notified = self.notify.notified();
            let shut = shutdown.notified();
            if self.closed.load(Ordering::Acquire) {
                return None;
            }
            {
                let mut rem = self.remaining.lock().unwrap();
                if *rem > 0 {
                    let take = (*rem).min(want);
                    *rem -= take;
                    return Some(take as usize);
                }
            }
            tokio::select! {
                _ = notified => {}
                _ = shut => return None,
            }
        }
    }
}

struct StreamEntry {
    rx_tx: mpsc::UnboundedSender<IncomingEvent>,
    send_window: Arc<SendWindow>,
    recv_window_remaining: u32,
    local_fin: bool,
    remote_fin: bool,
}

struct MuxInner {
    rt: Handle,
    is_client: bool,
    next_stream_id: AtomicU32,
    closed: AtomicBool,
    shutdown: Notify,
    ctrl_tx: mpsc::Sender<MuxFrame>,
    data_tx: mpsc::Sender<MuxFrame>,
    streams: StdMutex<HashMap<u32, StreamEntry>>,
    ping_seq: AtomicU32,
    last_pong_seq: AtomicU32,
    pong_notify: Notify,
    on_closed: StdMutex<Option<Box<dyn FnOnce() + Send + 'static>>>,
}

impl MuxInner {
    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    fn close_all(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        self.shutdown.notify_waiters();
        self.pong_notify.notify_waiters();
        let drained: Vec<StreamEntry> = {
            let mut map = self.streams.lock().unwrap();
            map.drain().map(|(_, entry)| entry).collect()
        };
        for entry in drained {
            entry.send_window.close();
            drop(entry.rx_tx);
        }
        let callback = self.on_closed.lock().unwrap().take();
        if let Some(cb) = callback {
            cb();
        }
    }

    fn try_send_ctrl(&self, frame: MuxFrame) {
        let _ = self.ctrl_tx.try_send(frame);
    }

    fn remove_stream(&self, stream_id: u32) -> Option<StreamEntry> {
        let removed = self.streams.lock().unwrap().remove(&stream_id);
        if let Some(entry) = &removed {
            entry.send_window.close();
        }
        removed
    }
}

struct StreamDoneGuard {
    inner: Arc<MuxInner>,
    stream_id: u32,
    _lease: Option<Arc<dyn Any + Send + Sync>>,
}

impl Drop for StreamDoneGuard {
    fn drop(&mut self) {
        self.inner.remove_stream(self.stream_id);
    }
}

#[derive(Debug)]
pub(crate) struct MuxStreamLimitError;

impl std::fmt::Display for MuxStreamLimitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("mux tunnel stream limit reached")
    }
}

impl std::error::Error for MuxStreamLimitError {}

pub(crate) struct MuxSession {
    inner: Arc<MuxInner>,
}

impl MuxSession {
    /// Start a client mux session whose I/O tasks and bridge sockets all live on `rt`.
    /// `transport` must have been created on `rt`.
    pub(crate) fn start_client(
        rt: Handle,
        transport: TcpStream,
        on_closed: Option<Box<dyn FnOnce() + Send + 'static>>,
    ) -> Arc<Self> {
        let _ = transport.set_nodelay(true);
        let (rd, wr) = transport.into_split();
        let (ctrl_tx, ctrl_rx) = mpsc::channel(CTRL_CHANNEL_CAP);
        let (data_tx, data_rx) = mpsc::channel(DATA_CHANNEL_CAP);
        let inner = Arc::new(MuxInner {
            rt: rt.clone(),
            is_client: true,
            next_stream_id: AtomicU32::new(1),
            closed: AtomicBool::new(false),
            shutdown: Notify::new(),
            ctrl_tx,
            data_tx,
            streams: StdMutex::new(HashMap::new()),
            ping_seq: AtomicU32::new(0),
            last_pong_seq: AtomicU32::new(0),
            pong_notify: Notify::new(),
            on_closed: StdMutex::new(on_closed),
        });
        rt.spawn(writer_loop(inner.clone(), wr, ctrl_rx, data_rx));
        rt.spawn(reader_loop(inner.clone(), rd, None));
        rt.spawn(keepalive_loop(inner.clone()));
        Arc::new(Self { inner })
    }

    pub(crate) fn start_server(transport: TcpStream) -> (Arc<Self>, mpsc::Receiver<TcpStream>) {
        let rt = Handle::current();
        let _ = transport.set_nodelay(true);
        let (rd, wr) = transport.into_split();
        let (ctrl_tx, ctrl_rx) = mpsc::channel(CTRL_CHANNEL_CAP);
        let (data_tx, data_rx) = mpsc::channel(DATA_CHANNEL_CAP);
        let (incoming_tx, incoming_rx) = mpsc::channel(SERVER_INCOMING_CAP);
        let inner = Arc::new(MuxInner {
            rt: rt.clone(),
            is_client: false,
            next_stream_id: AtomicU32::new(1),
            closed: AtomicBool::new(false),
            shutdown: Notify::new(),
            ctrl_tx,
            data_tx,
            streams: StdMutex::new(HashMap::new()),
            ping_seq: AtomicU32::new(0),
            last_pong_seq: AtomicU32::new(0),
            pong_notify: Notify::new(),
            on_closed: StdMutex::new(None),
        });
        rt.spawn(writer_loop(inner.clone(), wr, ctrl_rx, data_rx));
        rt.spawn(reader_loop(inner.clone(), rd, Some(incoming_tx)));
        (Arc::new(Self { inner }), incoming_rx)
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.inner.is_closed()
    }

    pub(crate) fn close(&self) {
        self.inner.close_all();
    }

    pub(crate) async fn wait_closed(&self) {
        loop {
            let notified = self.inner.shutdown.notified();
            if self.inner.is_closed() {
                return;
            }
            notified.await;
        }
    }

    /// Open a new logical stream over this mux tunnel.
    /// The returned `TcpStream` is connected on the caller's Tokio runtime, while
    /// the mux-side bridge socket runs on `self.inner.rt` so closing one session's
    /// runtime never disrupts sibling sessions sharing the same tunnel.
    pub(crate) async fn open_stream(
        &self,
        lease: Option<Arc<dyn Any + Send + Sync>>,
    ) -> ResultType<TcpStream> {
        if !self.inner.is_client {
            bail!("only client mux session can open streams");
        }
        if self.inner.is_closed() {
            bail!("mux tunnel is closed");
        }
        let (app_side, bridge_side) = cross_runtime_loopback_pair(&self.inner.rt).await?;
        let (rx_tx, rx_rx) = mpsc::unbounded_channel();
        let send_window = Arc::new(SendWindow::new());

        let stream_id = {
            let mut map = self.inner.streams.lock().unwrap();
            if self.inner.is_closed() {
                bail!("mux tunnel is closed");
            }
            if map.len() >= MAX_STREAMS_PER_TUNNEL {
                return Err(MuxStreamLimitError.into());
            }
            let mut id = self.inner.next_stream_id.fetch_add(1, Ordering::Relaxed);
            if id == 0 {
                id = self.inner.next_stream_id.fetch_add(1, Ordering::Relaxed);
            }
            while map.contains_key(&id) || id == 0 {
                id = id.wrapping_add(1);
                if id == 0 {
                    id = 1;
                }
            }
            map.insert(
                id,
                StreamEntry {
                    rx_tx,
                    send_window: send_window.clone(),
                    recv_window_remaining: INITIAL_STREAM_WINDOW,
                    local_fin: false,
                    remote_fin: false,
                },
            );
            id
        };

        if self
            .inner
            .ctrl_tx
            .send(MuxFrame::control(FRAME_OPEN, stream_id))
            .await
            .is_err()
        {
            self.inner.remove_stream(stream_id);
            self.inner.close_all();
            bail!("mux tunnel closed while opening stream");
        }

        spawn_stream_bridge(
            self.inner.clone(),
            stream_id,
            bridge_side,
            rx_rx,
            send_window,
            lease,
        );
        Ok(app_side)
    }
}

async fn cross_runtime_loopback_pair(bridge_rt: &Handle) -> ResultType<(TcpStream, TcpStream)> {
    let (addr_tx, addr_rx) = oneshot::channel::<ResultType<SocketAddr>>();
    let (expected_tx, expected_rx) = oneshot::channel::<SocketAddr>();
    let (bridge_tx, bridge_rx) = oneshot::channel::<ResultType<TcpStream>>();

    bridge_rt.spawn(async move {
        let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await {
            Ok(l) => l,
            Err(e) => {
                let _ = addr_tx.send(Err(e.into()));
                return;
            }
        };
        let addr = match listener.local_addr() {
            Ok(a) => a,
            Err(e) => {
                let _ = addr_tx.send(Err(e.into()));
                return;
            }
        };
        if addr_tx.send(Ok(addr)).is_err() {
            return;
        }
        let Ok(expected_peer) = expected_rx.await else {
            return;
        };
        let accepted = timeout(LOOPBACK_ACCEPT_TIMEOUT, async {
            loop {
                let (sock, peer) = listener.accept().await?;
                if peer == expected_peer {
                    return Ok::<_, std::io::Error>(sock);
                }
            }
        })
        .await;
        let res = match accepted {
            Ok(Ok(sock)) => {
                let _ = sock.set_nodelay(true);
                Ok(sock)
            }
            Ok(Err(e)) => Err(e.into()),
            Err(_) => Err(anyhow!("loopback mux bridge accept timed out")),
        };
        let _ = bridge_tx.send(res);
    });

    let listen_addr = addr_rx
        .await
        .map_err(|_| anyhow!("mux loopback listener task cancelled"))??;
    let app_side = TcpStream::connect(listen_addr).await?;
    let _ = app_side.set_nodelay(true);
    let app_local = app_side.local_addr()?;
    let _ = expected_tx.send(app_local);
    let bridge_side = bridge_rx
        .await
        .map_err(|_| anyhow!("mux loopback accept task cancelled"))??;
    Ok((app_side, bridge_side))
}

async fn loopback_tcp_pair() -> ResultType<(TcpStream, TcpStream)> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let addr = listener.local_addr()?;
    let client = TcpStream::connect(addr).await?;
    let expected_peer = client.local_addr()?;
    let server = timeout(LOOPBACK_ACCEPT_TIMEOUT, async {
        loop {
            let (accepted, peer) = listener.accept().await?;
            if peer == expected_peer {
                return Ok::<_, std::io::Error>(accepted);
            }
        }
    })
    .await
    .map_err(|_| anyhow!("loopback tcp pair accept timed out"))??;
    let _ = client.set_nodelay(true);
    let _ = server.set_nodelay(true);
    Ok((client, server))
}

fn spawn_stream_bridge(
    inner: Arc<MuxInner>,
    stream_id: u32,
    bridge_socket: TcpStream,
    mut rx_rx: mpsc::UnboundedReceiver<IncomingEvent>,
    send_window: Arc<SendWindow>,
    lease: Option<Arc<dyn Any + Send + Sync>>,
) {
    let rt = inner.rt.clone();
    let (mut bridge_rd, mut bridge_wr) = bridge_socket.into_split();
    let done_guard = Arc::new(StreamDoneGuard {
        inner: inner.clone(),
        stream_id,
        _lease: lease,
    });
    let write_done = Arc::new(Notify::new());
    let write_finished = Arc::new(AtomicBool::new(false));

    let rd_inner = inner.clone();
    let rd_guard = done_guard.clone();
    let rd_write_done = write_done.clone();
    let rd_write_finished = write_finished.clone();
    rt.spawn(async move {
        let _guard = rd_guard;
        let mut buf = vec![0u8; MAX_FRAME_PAYLOAD];
        let mut graceful_eof = false;
        loop {
            let n = match bridge_rd.read(&mut buf).await {
                Ok(0) => {
                    graceful_eof = true;
                    break;
                }
                Ok(n) => n,
                Err(_) => {
                    break;
                }
            };
            let mut offset = 0usize;
            let mut aborted = false;
            while offset < n {
                let Some(grant) = send_window
                    .acquire(n - offset, &rd_inner.shutdown)
                    .await
                else {
                    aborted = true;
                    break;
                };
                let chunk = buf[offset..offset + grant].to_vec();
                offset += grant;
                if rd_inner
                    .data_tx
                    .send(MuxFrame::data(stream_id, chunk))
                    .await
                    .is_err()
                {
                    aborted = true;
                    break;
                }
            }
            if aborted {
                break;
            }
        }

        if rd_inner.is_closed() {
            return;
        }
        if graceful_eof {
            // Send FIN on data_tx so it never overtakes queued DATA frames for this stream.
            let _ = rd_inner
                .data_tx
                .send(MuxFrame::control(FRAME_FIN, stream_id))
                .await;
            let should_remove = {
                let mut map = rd_inner.streams.lock().unwrap();
                if let Some(entry) = map.get_mut(&stream_id) {
                    entry.local_fin = true;
                    entry.remote_fin
                } else {
                    false
                }
            };
            if should_remove {
                rd_inner.remove_stream(stream_id);
                return;
            }
            // Wait briefly for the remote peer to finish draining and send FIN;
            // if it stays quiet after the local app dropped the stream, abort so
            // the stream entry and tunnel lease cannot leak.
            let notified = rd_write_done.notified();
            if !rd_write_finished.load(Ordering::Acquire) {
                let _ = timeout(GRACEFUL_FIN_DRAIN, notified).await;
            }
            if !rd_write_finished.load(Ordering::Acquire) {
                if let Some(entry) = rd_inner.remove_stream(stream_id) {
                    let _ = entry.rx_tx.send(IncomingEvent::Abort);
                }
                rd_inner.try_send_ctrl(MuxFrame::control(FRAME_RST, stream_id));
            }
        } else {
            if let Some(entry) = rd_inner.remove_stream(stream_id) {
                let _ = entry.rx_tx.send(IncomingEvent::Abort);
            }
            rd_inner.try_send_ctrl(MuxFrame::control(FRAME_RST, stream_id));
        }
    });

    let wr_inner = inner;
    let wr_guard = done_guard;
    rt.spawn(async move {
        let _guard = wr_guard;
        let mut consumed: u32 = 0;
        let mut write_failed = false;
        while let Some(ev) = rx_rx.recv().await {
            match ev {
                IncomingEvent::Data(bytes) => {
                    if bridge_wr.write_all(&bytes).await.is_err() {
                        write_failed = true;
                        break;
                    }
                    consumed = consumed.saturating_add(bytes.len() as u32);
                    if consumed >= WINDOW_UPDATE_THRESHOLD {
                        let credit = consumed;
                        consumed = 0;
                        let still_open = {
                            let mut map = wr_inner.streams.lock().unwrap();
                            if let Some(entry) = map.get_mut(&stream_id) {
                                entry.recv_window_remaining = entry
                                    .recv_window_remaining
                                    .saturating_add(credit)
                                    .min(INITIAL_STREAM_WINDOW);
                                true
                            } else {
                                false
                            }
                        };
                        if still_open
                            && wr_inner
                                .ctrl_tx
                                .send(MuxFrame::u32_frame(
                                    FRAME_WINDOW_UPDATE,
                                    stream_id,
                                    credit,
                                ))
                                .await
                                .is_err()
                        {
                            break;
                        }
                    }
                }
                IncomingEvent::Fin => {
                    let _ = bridge_wr.shutdown().await;
                    let should_remove = {
                        let mut map = wr_inner.streams.lock().unwrap();
                        if let Some(entry) = map.get_mut(&stream_id) {
                            entry.remote_fin = true;
                            entry.local_fin
                        } else {
                            false
                        }
                    };
                    if should_remove {
                        wr_inner.remove_stream(stream_id);
                    }
                    break;
                }
                IncomingEvent::Abort => {
                    break;
                }
            }
        }
        if write_failed && !wr_inner.is_closed() {
            wr_inner.remove_stream(stream_id);
            wr_inner.try_send_ctrl(MuxFrame::control(FRAME_RST, stream_id));
        }
        write_finished.store(true, Ordering::Release);
        write_done.notify_waiters();
    });
}

async fn writer_loop(
    inner: Arc<MuxInner>,
    mut wr: OwnedWriteHalf,
    mut ctrl_rx: mpsc::Receiver<MuxFrame>,
    mut data_rx: mpsc::Receiver<MuxFrame>,
) {
    loop {
        let shutdown = inner.shutdown.notified();
        if inner.is_closed() {
            break;
        }
        let frame = tokio::select! {
            biased;
            _ = shutdown => break,
            f = ctrl_rx.recv() => match f {
                Some(f) => f,
                None => break,
            },
            f = data_rx.recv() => match f {
                Some(f) => f,
                None => break,
            },
        };
        let mut header = [0u8; FRAME_HEADER_LEN];
        header[0] = frame.kind;
        header[1..5].copy_from_slice(&frame.stream_id.to_be_bytes());
        header[5..9].copy_from_slice(&(frame.payload.len() as u32).to_be_bytes());
        if wr.write_all(&header).await.is_err() {
            break;
        }
        if !frame.payload.is_empty() && wr.write_all(&frame.payload).await.is_err() {
            break;
        }
    }
    let _ = wr.shutdown().await;
    inner.close_all();
}

async fn reader_loop(
    inner: Arc<MuxInner>,
    mut rd: OwnedReadHalf,
    incoming_tx: Option<mpsc::Sender<TcpStream>>,
) {
    let mut header = [0u8; FRAME_HEADER_LEN];
    loop {
        if inner.is_closed() {
            break;
        }
        let read_header = async {
            let shutdown = inner.shutdown.notified();
            tokio::select! {
                _ = shutdown => Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "shutdown")),
                res = rd.read_exact(&mut header) => res.map(|_| ()),
            }
        };
        if inner.is_client {
            if read_header.await.is_err() {
                break;
            }
        } else {
            match timeout(SERVER_IDLE_TIMEOUT, read_header).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) => break,
                Err(_) => {
                    if inner.streams.lock().unwrap().is_empty() {
                        log::trace!("Closing idle server mux tunnel");
                        break;
                    }
                    continue;
                }
            }
        }

        let kind = header[0];
        let stream_id = u32::from_be_bytes([header[1], header[2], header[3], header[4]]);
        let payload_len =
            u32::from_be_bytes([header[5], header[6], header[7], header[8]]) as usize;

        let valid_len = match kind {
            FRAME_OPEN | FRAME_FIN | FRAME_RST => payload_len == 0,
            FRAME_WINDOW_UPDATE | FRAME_PING | FRAME_PONG => payload_len == 4,
            FRAME_DATA => payload_len > 0 && payload_len <= MAX_FRAME_PAYLOAD,
            _ => false,
        };
        if !valid_len {
            log::trace!("Invalid mux frame kind={kind} len={payload_len}; closing tunnel");
            break;
        }

        let mut payload = if payload_len > 0 {
            let mut buf = vec![0u8; payload_len];
            let shutdown = inner.shutdown.notified();
            let ok = tokio::select! {
                _ = shutdown => false,
                res = rd.read_exact(&mut buf) => res.is_ok(),
            };
            if !ok {
                break;
            }
            buf
        } else {
            Vec::new()
        };

        match kind {
            FRAME_OPEN => {
                if inner.is_client || stream_id == 0 {
                    break;
                }
                let Some(tx) = incoming_tx.as_ref() else {
                    break;
                };
                let (rx_tx, rx_rx) = mpsc::unbounded_channel();
                let send_window = Arc::new(SendWindow::new());
                let inserted = {
                    let mut map = inner.streams.lock().unwrap();
                    if map.len() < MAX_STREAMS_PER_TUNNEL && !map.contains_key(&stream_id) {
                        map.insert(
                            stream_id,
                            StreamEntry {
                                rx_tx,
                                send_window: send_window.clone(),
                                recv_window_remaining: INITIAL_STREAM_WINDOW,
                                local_fin: false,
                                remote_fin: false,
                            },
                        );
                        true
                    } else {
                        false
                    }
                };
                if !inserted {
                    inner.try_send_ctrl(MuxFrame::control(FRAME_RST, stream_id));
                    continue;
                }
                let setup_inner = inner.clone();
                let setup_tx = tx.clone();
                inner.rt.spawn(async move {
                    match loopback_tcp_pair().await {
                        Ok((app_side, bridge_side)) => {
                            spawn_stream_bridge(
                                setup_inner.clone(),
                                stream_id,
                                bridge_side,
                                rx_rx,
                                send_window,
                                None,
                            );
                            if setup_tx.send(app_side).await.is_err() {
                                setup_inner.remove_stream(stream_id);
                                setup_inner.try_send_ctrl(MuxFrame::control(FRAME_RST, stream_id));
                            }
                        }
                        Err(_) => {
                            setup_inner.remove_stream(stream_id);
                            setup_inner.try_send_ctrl(MuxFrame::control(FRAME_RST, stream_id));
                        }
                    }
                });
            }
            FRAME_DATA => {
                let mut flow_violation = false;
                let mut unknown_stream = false;
                {
                    let mut map = inner.streams.lock().unwrap();
                    if let Some(entry) = map.get_mut(&stream_id) {
                        let len_u32 = payload.len() as u32;
                        if len_u32 > entry.recv_window_remaining {
                            flow_violation = true;
                        } else {
                            entry.recv_window_remaining -= len_u32;
                            if entry
                                .rx_tx
                                .send(IncomingEvent::Data(std::mem::take(&mut payload)))
                                .is_err()
                            {
                                unknown_stream = true;
                            }
                        }
                    } else {
                        unknown_stream = true;
                    }
                }
                if flow_violation || unknown_stream {
                    inner.remove_stream(stream_id);
                    inner.try_send_ctrl(MuxFrame::control(FRAME_RST, stream_id));
                }
            }
            FRAME_FIN => {
                let map = inner.streams.lock().unwrap();
                if let Some(entry) = map.get(&stream_id) {
                    let _ = entry.rx_tx.send(IncomingEvent::Fin);
                }
            }
            FRAME_RST => {
                if let Some(entry) = inner.remove_stream(stream_id) {
                    let _ = entry.rx_tx.send(IncomingEvent::Abort);
                }
            }
            FRAME_WINDOW_UPDATE => {
                let delta = u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]);
                let send_window = {
                    let map = inner.streams.lock().unwrap();
                    map.get(&stream_id).map(|e| e.send_window.clone())
                };
                if let Some(sw) = send_window {
                    sw.add_credit(delta);
                }
            }
            FRAME_PING => {
                let seq = u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]);
                inner.try_send_ctrl(MuxFrame::u32_frame(FRAME_PONG, 0, seq));
            }
            FRAME_PONG => {
                let seq = u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]);
                inner.last_pong_seq.store(seq, Ordering::Release);
                inner.pong_notify.notify_waiters();
            }
            _ => break,
        }
    }
    inner.close_all();
}

async fn keepalive_loop(inner: Arc<MuxInner>) {
    loop {
        let shutdown = inner.shutdown.notified();
        if inner.is_closed() {
            return;
        }
        tokio::select! {
            _ = shutdown => return,
            _ = sleep(KEEPALIVE_INTERVAL) => {}
        }
        if inner.is_closed() {
            return;
        }
        let seq = inner.ping_seq.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        let seq = if seq == 0 { 1 } else { seq };
        if inner
            .ctrl_tx
            .send(MuxFrame::u32_frame(FRAME_PING, 0, seq))
            .await
            .is_err()
        {
            inner.close_all();
            return;
        }
        let deadline = tokio::time::Instant::now() + KEEPALIVE_TIMEOUT;
        let got_pong = loop {
            let pong = inner.pong_notify.notified();
            let shutdown = inner.shutdown.notified();
            if inner.last_pong_seq.load(Ordering::Acquire) == seq {
                break true;
            }
            if inner.is_closed() {
                return;
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                break false;
            }
            tokio::select! {
                _ = pong => {}
                _ = shutdown => return,
                _ = sleep(deadline - now) => break inner.last_pong_seq.load(Ordering::Acquire) == seq,
            }
        };
        if !got_pong {
            log::trace!("NextP2P mux keepalive timed out; closing tunnel");
            inner.close_all();
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[tokio::test]
    async fn multiplexes_concurrent_streams_and_large_payloads() {
        let (client_transport, server_transport) = loopback_tcp_pair().await.unwrap();
        let client = MuxSession::start_client(Handle::current(), client_transport, None);
        let (_server, mut incoming) = MuxSession::start_server(server_transport);

        let echo_task = tokio::spawn(async move {
            while let Some(mut stream) = incoming.recv().await {
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 32 * 1024];
                    loop {
                        match stream.read(&mut buf).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                if stream.write_all(&buf[..n]).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                });
            }
        });

        let mut handles = Vec::new();
        for (idx, size) in [(0usize, 3 * 1024 * 1024usize), (1, 128 * 1024), (2, 4096)] {
            let client = client.clone();
            handles.push(tokio::spawn(async move {
                let s = client.open_stream(None).await.unwrap();
                let payload: Vec<u8> = (0..size).map(|i| ((i + idx * 17) % 251) as u8).collect();
                let expected = payload.clone();
                let (mut rd, mut wr) = s.into_split();
                let writer = tokio::spawn(async move {
                    wr.write_all(&payload).await.unwrap();
                    let _ = wr.shutdown().await;
                });
                let mut received = Vec::with_capacity(size);
                rd.read_to_end(&mut received).await.unwrap();
                writer.await.unwrap();
                assert_eq!(received.len(), expected.len());
                assert_eq!(received, expected);
            }));
        }
        for h in handles {
            h.await.unwrap();
        }
        client.close();
        let _ = timeout(Duration::from_secs(2), echo_task).await;
    }

    #[tokio::test]
    async fn slow_stream_does_not_block_fast_stream() {
        let (client_transport, server_transport) = loopback_tcp_pair().await.unwrap();
        let client = MuxSession::start_client(Handle::current(), client_transport, None);
        let (_server, mut incoming) = MuxSession::start_server(server_transport);

        let slow_client = client.open_stream(None).await.unwrap();
        let mut slow_server = incoming.recv().await.unwrap();

        let mut fast_client = client.open_stream(None).await.unwrap();
        let mut fast_server = incoming.recv().await.unwrap();

        let flood = tokio::spawn(async move {
            let chunk = vec![0xABu8; 64 * 1024];
            for _ in 0..24 {
                if slow_server.write_all(&chunk).await.is_err() {
                    break;
                }
            }
        });
        sleep(Duration::from_millis(80)).await;

        let fast_io = timeout(Duration::from_secs(2), async {
            fast_client.write_all(b"ping-fast").await.unwrap();
            let mut buf = [0u8; 9];
            fast_server.read_exact(&mut buf).await.unwrap();
            assert_eq!(&buf, b"ping-fast");
            fast_server.write_all(b"pong-fast").await.unwrap();
            fast_client.read_exact(&mut buf).await.unwrap();
            assert_eq!(&buf, b"pong-fast");
        })
        .await;
        assert!(fast_io.is_ok(), "fast stream stalled behind slow stream");

        drop(slow_client);
        client.close();
        let _ = timeout(Duration::from_secs(2), flood).await;
    }

    #[tokio::test]
    async fn releases_lease_guard_when_stream_drops() {
        struct DropCounter(Arc<AtomicUsize>);
        impl Drop for DropCounter {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::AcqRel);
            }
        }

        let (client_transport, server_transport) = loopback_tcp_pair().await.unwrap();
        let client = MuxSession::start_client(Handle::current(), client_transport, None);
        let (_server, mut incoming) = MuxSession::start_server(server_transport);

        let dropped = Arc::new(AtomicUsize::new(0));
        let lease: Arc<dyn Any + Send + Sync> = Arc::new(DropCounter(dropped.clone()));
        let mut c = client.open_stream(Some(lease)).await.unwrap();
        let mut s = incoming.recv().await.unwrap();
        c.write_all(b"hi").await.unwrap();
        let mut b = [0u8; 2];
        s.read_exact(&mut b).await.unwrap();
        assert_eq!(dropped.load(Ordering::Acquire), 0);

        drop(c);
        drop(s);

        let waited = timeout(Duration::from_secs(2), async {
            while dropped.load(Ordering::Acquire) == 0 {
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        assert!(waited.is_ok(), "stream lease guard was not dropped");
        client.close();
    }

    #[test]
    fn sibling_session_survives_closing_creator_runtime() {
        let mux_rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let server_rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();

        let (client_transport, server_transport) = mux_rt.block_on(async {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
            let addr = listener.local_addr().unwrap();
            let server_fut = server_rt.spawn(async move { TcpStream::connect(addr).await.unwrap() });
            let (client_t, _) = listener.accept().await.unwrap();
            let server_t = server_fut.await.unwrap();
            (client_t, server_t)
        });

        let client = MuxSession::start_client(mux_rt.handle().clone(), client_transport, None);
        let _server_task = server_rt.spawn(async move {
            let (_server, mut incoming) = MuxSession::start_server(server_transport);
            while let Some(mut s) = incoming.recv().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 64];
                    while let Ok(n) = s.read(&mut buf).await {
                        if n == 0 || s.write_all(&buf[..n]).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });

        // Session 1 opens and closes on its own short-lived current_thread runtime.
        let rt1 = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt1.block_on(async {
            let mut s1 = client.open_stream(None).await.unwrap();
            s1.write_all(b"session1").await.unwrap();
            let mut out = [0u8; 8];
            s1.read_exact(&mut out).await.unwrap();
            assert_eq!(&out, b"session1");
        });
        drop(rt1);

        // Session 2 on a completely separate current_thread runtime must still work.
        let rt2 = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt2.block_on(async {
            let mut s2 = client.open_stream(None).await.unwrap();
            s2.write_all(b"session2").await.unwrap();
            let mut out = [0u8; 8];
            s2.read_exact(&mut out).await.unwrap();
            assert_eq!(&out, b"session2");
        });
        drop(rt2);

        client.close();
        drop(server_rt);
        drop(mux_rt);
    }

    #[tokio::test]
    async fn stream_limit_error_keeps_existing_streams_alive() {
        let (client_transport, server_transport) = loopback_tcp_pair().await.unwrap();
        let client = MuxSession::start_client(Handle::current(), client_transport, None);
        let (_server, mut incoming) = MuxSession::start_server(server_transport);

        let mut client_streams = Vec::with_capacity(MAX_STREAMS_PER_TUNNEL);
        let mut server_streams = Vec::with_capacity(MAX_STREAMS_PER_TUNNEL);
        for _ in 0..MAX_STREAMS_PER_TUNNEL {
            client_streams.push(client.open_stream(None).await.unwrap());
            server_streams.push(incoming.recv().await.unwrap());
        }

        let err = client.open_stream(None).await.unwrap_err();
        assert!(err.downcast_ref::<MuxStreamLimitError>().is_some());
        assert!(!client.is_closed());

        client_streams[0].write_all(b"still-alive").await.unwrap();
        let mut buf = [0u8; 11];
        server_streams[0].read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"still-alive");

        client.close();
    }
}
