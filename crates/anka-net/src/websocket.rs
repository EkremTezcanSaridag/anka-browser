// Anka Browser - Sıfır Bağımlılıklı Saf Rust WebSocket İstemcisi (RFC 6455)
// - Saf Rust SHA-1 (RFC 3174) & Base64 ile `Sec-WebSocket-Accept` el sıkışma doğrulaması
// - Maskeli istemci frame yazıcı, parçalı mesaj birleştirici, Ping->Pong ve Close kontrolü
// - Arka plan okuma iş parçacığı ve non-blocking `WsEvent` kuyruğu (`ws://` & Linux `wss://`)

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anka_url::Url;

use crate::NetError;

pub const WS_STATE_CONNECTING: u16 = 0;
pub const WS_STATE_OPEN: u16 = 1;
pub const WS_STATE_CLOSING: u16 = 2;
pub const WS_STATE_CLOSED: u16 = 3;

const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const MAX_WS_MESSAGE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsEvent {
    Open { protocol: String },
    Message(String),
    Binary(Vec<u8>),
    Close { code: u16, reason: String },
    Error(String),
}

/// Saf Rust SHA-1 (RFC 3174) özeti — yalnızca WebSocket `Sec-WebSocket-Accept` el sıkışması içindir.
pub fn sha1_digest(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDCu32),
                _ => (b ^ c ^ d, 0xCA62_C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    for (idx, val) in [h0, h1, h2, h3, h4].into_iter().enumerate() {
        out[idx * 4..idx * 4 + 4].copy_from_slice(&val.to_be_bytes());
    }
    out
}

pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub fn ws_accept_key(client_key_b64: &str) -> String {
    let combined = format!("{}{WS_GUID}", client_key_b64.trim());
    let hash = sha1_digest(combined.as_bytes());
    base64_encode(&hash)
}

fn next_nonce_bytes16() -> [u8; 16] {
    static COUNTER: AtomicU64 = AtomicU64::new(0x9E37_79B9_7F4A_7C15);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(1, |d| d.as_nanos() as u64);
    let c1 = COUNTER.fetch_add(0xBF58_476D_1CE4_E5B9, Ordering::Relaxed);
    let c2 = COUNTER.fetch_add(0x94D0_49BB_1331_11EB, Ordering::Relaxed);
    let x1 = (nanos ^ c1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let x2 = (nanos.rotate_left(17) ^ c2).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let mut out = [0u8; 16];
    out[..8].copy_from_slice(&x1.to_le_bytes());
    out[8..].copy_from_slice(&x2.to_le_bytes());
    out
}

fn encode_ws_frame_rsv(opcode: u8, payload: &[u8], fin: bool, rsv1: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(14 + payload.len());
    let b0 = (if fin { 0x80 } else { 0 }) | (if rsv1 { 0x40 } else { 0 }) | (opcode & 0x0f);
    out.push(b0);

    let len = payload.len();
    if len <= 125 {
        out.push(0x80 | (len as u8));
    } else if len <= 65535 {
        out.push(0x80 | 126);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(0x80 | 127);
        out.extend_from_slice(&(len as u64).to_be_bytes());
    }

    let n = next_nonce_bytes16();
    let mask = [n[0], n[1], n[2], n[3]];
    out.extend_from_slice(&mask);
    for (i, &b) in payload.iter().enumerate() {
        out.push(b ^ mask[i % 4]);
    }
    out
}

fn encode_ws_frame(opcode: u8, payload: &[u8], fin: bool) -> Vec<u8> {
    encode_ws_frame_rsv(opcode, payload, fin, false)
}

struct PrefixedReader<R> {
    prefix: Vec<u8>,
    pos: usize,
    inner: R,
}

impl<R: Read> PrefixedReader<R> {
    fn new(prefix: Vec<u8>, inner: R) -> Self {
        Self {
            prefix,
            pos: 0,
            inner,
        }
    }
}

impl<R: Read> Read for PrefixedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.pos < self.prefix.len() {
            let avail = self.prefix.len() - self.pos;
            let n = avail.min(buf.len());
            buf[..n].copy_from_slice(&self.prefix[self.pos..self.pos + n]);
            self.pos += n;
            return Ok(n);
        }
        self.inner.read(buf)
    }
}

struct WsFrame {
    fin: bool,
    rsv1: bool,
    opcode: u8,
    payload: Vec<u8>,
}

fn read_ws_frame<R: Read>(reader: &mut R) -> std::io::Result<WsFrame> {
    let mut hdr = [0u8; 2];
    reader.read_exact(&mut hdr)?;
    let fin = (hdr[0] & 0x80) != 0;
    let rsv1 = (hdr[0] & 0x40) != 0;
    let opcode = hdr[0] & 0x0f;
    let masked = (hdr[1] & 0x80) != 0;
    let len7 = (hdr[1] & 0x7f) as u64;

    let payload_len = match len7 {
        0..=125 => len7 as usize,
        126 => {
            let mut b = [0u8; 2];
            reader.read_exact(&mut b)?;
            u16::from_be_bytes(b) as usize
        }
        _ => {
            let mut b = [0u8; 8];
            reader.read_exact(&mut b)?;
            let v = u64::from_be_bytes(b);
            if v > MAX_WS_MESSAGE_BYTES as u64 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "WebSocket frame too large",
                ));
            }
            v as usize
        }
    };
    if payload_len > MAX_WS_MESSAGE_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "WebSocket frame limit exceeded",
        ));
    }

    let mut mask_key = [0u8; 4];
    if masked {
        reader.read_exact(&mut mask_key)?;
    }
    let mut payload = vec![0u8; payload_len];
    if payload_len > 0 {
        reader.read_exact(&mut payload)?;
    }
    if masked {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= mask_key[i % 4];
        }
    }
    Ok(WsFrame {
        fin,
        rsv1,
        opcode,
        payload,
    })
}

trait WsWriteHalf: Write + Send {}
impl<T: Write + Send> WsWriteHalf for T {}

trait WsReadHalf: Read + Send {}
impl<T: Read + Send> WsReadHalf for T {}

type WsStreamPair = (Box<dyn WsReadHalf>, Box<dyn WsWriteHalf>);

fn open_ws_streams(url: &Url) -> Result<WsStreamPair, NetError> {
    let port = url.effective_port().ok_or(NetError::MissingPort)?;
    match url.scheme.as_str() {
        "ws" => {
            let stream =
                crate::connect_tcp_with_timeouts(url.host.as_str(), port, Duration::from_secs(5), Duration::from_secs(10))?;
            let read_sock = stream.try_clone()?;
            let _ = read_sock.set_read_timeout(Some(Duration::from_millis(80)));
            Ok((Box::new(read_sock), Box::new(stream)))
        }
        "wss" => {
            #[cfg(not(windows))]
            {
                let io = crate::linux_tls::open_tls_stream_http11(
                    url.host.as_str(),
                    port,
                    Some(Duration::from_secs(8)),
                )?;
                let shared = Arc::new(Mutex::new(io));
                Ok((
                    Box::new(SharedTlsHalf(Arc::clone(&shared))),
                    Box::new(SharedTlsHalf(shared)),
                ))
            }
            #[cfg(windows)]
            {
                Err(NetError::UnsupportedScheme(url.scheme.clone()))
            }
        }
        _ => Err(NetError::UnsupportedScheme(url.scheme.clone())),
    }
}

#[cfg(not(windows))]
struct SharedTlsHalf(Arc<Mutex<crate::linux_tls::TlsIoStream>>);

#[cfg(not(windows))]
impl Read for SharedTlsHalf {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut g = self
            .0
            .lock()
            .map_err(|_| std::io::Error::other("tls lock poisoned"))?;
        g.read_nonblocking_slice(buf)
    }
}

#[cfg(not(windows))]
impl Write for SharedTlsHalf {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut g = self
            .0
            .lock()
            .map_err(|_| std::io::Error::other("tls lock poisoned"))?;
        g.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let mut g = self
            .0
            .lock()
            .map_err(|_| std::io::Error::other("tls lock poisoned"))?;
        g.flush()
    }
}

fn parse_permessage_deflate_ext(ext_hdr: &str) -> (bool, bool) {
    for offer in ext_hdr.split(',') {
        let mut parts = offer.split(';').map(|s| s.trim());
        if let Some(name) = parts.next()
            && name.eq_ignore_ascii_case("permessage-deflate")
        {
            let server_no_context = parts.any(|p| p.eq_ignore_ascii_case("server_no_context_takeover"));
            return (true, server_no_context);
        }
    }
    (false, false)
}

fn decode_ws_message_payload(
    raw: Vec<u8>,
    compressed: bool,
    rx_window: &mut Vec<u8>,
    server_no_context: bool,
) -> Option<Vec<u8>> {
    if !compressed {
        return Some(raw);
    }
    let hist = if server_no_context {
        None
    } else {
        Some(rx_window)
    };
    crate::gzip::inflate_ws_message(&raw, hist)
}

/// Non-blocking WebSocket (`ws://` & `wss://`) istemci oturumu:
pub struct WsClient {
    ready_state: Arc<AtomicU16>,
    stop_flag: Arc<AtomicBool>,
    events: Arc<Mutex<VecDeque<WsEvent>>>,
    writer: Arc<Mutex<Option<Box<dyn WsWriteHalf>>>>,
    deflate_active: bool,
}

impl WsClient {
    pub fn connect(
        url: &Url,
        origin: Option<&str>,
        protocols: &[String],
    ) -> Result<Self, NetError> {
        if !matches!(url.scheme.as_str(), "ws" | "wss") {
            return Err(NetError::UnsupportedScheme(url.scheme.clone()));
        }
        let port = url.effective_port().ok_or(NetError::MissingPort)?;
        let default_port = if url.scheme == "wss" { 443 } else { 80 };
        let host_hdr = if port == default_port {
            url.host.clone()
        } else {
            format!("{}:{port}", url.host)
        };
        let path_q = match &url.query {
            Some(q) => format!("{}?{}", url.path, q),
            None => url.path.clone(),
        };

        let ready_state = Arc::new(AtomicU16::new(WS_STATE_CONNECTING));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let events = Arc::new(Mutex::new(VecDeque::new()));
        let writer_slot: Arc<Mutex<Option<Box<dyn WsWriteHalf>>>> = Arc::new(Mutex::new(None));

        let url_clone = url.clone();
        let origin_opt = origin.map(|s| s.to_string());
        let protos = protocols.to_vec();
        let rs_c = Arc::clone(&ready_state);
        let sf_c = Arc::clone(&stop_flag);
        let ev_c = Arc::clone(&events);
        let wr_c = Arc::clone(&writer_slot);

        let push_ev = |q: &Arc<Mutex<VecDeque<WsEvent>>>, ev: WsEvent| {
            if let Ok(mut g) = q.lock() {
                g.push_back(ev);
            }
        };

        let (mut r_half, mut w_half) = open_ws_streams(&url_clone)?;
        let key = base64_encode(&next_nonce_bytes16());
        let expected_accept = ws_accept_key(&key);

        let mut req = format!(
            "GET {path_q} HTTP/1.1\r\nHost: {host_hdr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Extensions: permessage-deflate; client_no_context_takeover; client_max_window_bits\r\nUser-Agent: AnkaBrowser/0.7.0 (TelekEngine)\r\n"
        );
        if let Some(orig) = &origin_opt
            && !orig.trim().is_empty()
        {
            req.push_str(&format!("Origin: {}\r\n", orig.trim()));
        }
        if !protos.is_empty() {
            req.push_str(&format!("Sec-WebSocket-Protocol: {}\r\n", protos.join(", ")));
        }
        req.push_str("\r\n");

        w_half.write_all(req.as_bytes())?;
        w_half.flush()?;

        // Sunucu 101 Switching Protocols başlığını oku
        let mut raw_hdr = Vec::new();
        let mut tmp = [0u8; 1024];
        let deadline = std::time::Instant::now() + Duration::from_secs(6);
        let split_pos = loop {
            if let Some(pos) = raw_hdr.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos;
            }
            if raw_hdr.len() > 16_384 || std::time::Instant::now() > deadline {
                return Err(NetError::InvalidResponse);
            }
            match r_half.read(&mut tmp) {
                Ok(0) => return Err(NetError::InvalidResponse),
                Ok(n) => raw_hdr.extend_from_slice(&tmp[..n]),
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::Interrupted
                    ) =>
                {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(e) => return Err(NetError::IoError(e)),
            }
        };

        let hdr_text = String::from_utf8_lossy(&raw_hdr[..split_pos]);
        let leftover = raw_hdr[split_pos + 4..].to_vec();
        let mut lines = hdr_text.lines();
        let status_line = lines.next().ok_or(NetError::InvalidResponse)?;
        let status_code = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse::<u16>().ok())
            .ok_or(NetError::InvalidResponse)?;
        if status_code != 101 {
            return Err(NetError::InvalidResponse);
        }
        let mut accept_ok = false;
        let mut selected_proto = String::new();
        let mut deflate_active = false;
        let mut server_no_context = false;
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                if k.trim().eq_ignore_ascii_case("sec-websocket-accept") {
                    accept_ok = v.trim() == expected_accept;
                } else if k.trim().eq_ignore_ascii_case("sec-websocket-protocol") {
                    selected_proto = v.trim().to_string();
                } else if k.trim().eq_ignore_ascii_case("sec-websocket-extensions") {
                    let (neg, s_no_ctx) = parse_permessage_deflate_ext(v.trim());
                    if neg {
                        deflate_active = true;
                        server_no_context = s_no_ctx;
                    }
                }
            }
        }
        if !accept_ok {
            return Err(NetError::InvalidResponse);
        }
        if deflate_active {
            crate::record_ws_deflate_connection();
        }

        if let Ok(mut wg) = wr_c.lock() {
            *wg = Some(w_half);
        }
        rs_c.store(WS_STATE_OPEN, Ordering::Relaxed);
        push_ev(&ev_c, WsEvent::Open {
            protocol: selected_proto,
        });

        let mut reader = PrefixedReader::new(leftover, r_half);
        std::thread::spawn(move || {
            let mut frag_opcode: Option<u8> = None;
            let mut frag_rsv1 = false;
            let mut frag_buf: Vec<u8> = Vec::new();
            let mut rx_window: Vec<u8> = Vec::new();
            let mut close_code = 1005u16;
            let mut close_reason = String::new();

            loop {
                if sf_c.load(Ordering::Relaxed) {
                    break;
                }
                match read_ws_frame(&mut reader) {
                    Ok(frame) => match frame.opcode {
                        0x8 => {
                            if frame.payload.len() >= 2 {
                                close_code =
                                    u16::from_be_bytes([frame.payload[0], frame.payload[1]]);
                                close_reason = String::from_utf8_lossy(&frame.payload[2..])
                                    .into_owned();
                            } else {
                                close_code = 1000;
                            }
                            let mut ack = Vec::with_capacity(2);
                            ack.extend_from_slice(&close_code.to_be_bytes());
                            let raw = encode_ws_frame(0x8, &ack, true);
                            if let Ok(mut wg) = wr_c.lock()
                                && let Some(w) = wg.as_mut()
                            {
                                let _ = w.write_all(&raw);
                                let _ = w.flush();
                            }
                            break;
                        }
                        0x9 => {
                            // Ping -> otomatik maskeli Pong yanıtı!
                            let pong = encode_ws_frame(0xA, &frame.payload, true);
                            if let Ok(mut wg) = wr_c.lock()
                                && let Some(w) = wg.as_mut()
                            {
                                let _ = w.write_all(&pong);
                                let _ = w.flush();
                            }
                        }
                        0xA => {}
                        0x1 | 0x2 => {
                            if frame.fin {
                                let compressed = deflate_active && frame.rsv1;
                                match decode_ws_message_payload(
                                    frame.payload,
                                    compressed,
                                    &mut rx_window,
                                    server_no_context,
                                ) {
                                    Some(data) => {
                                        let ev = if frame.opcode == 0x1 {
                                            WsEvent::Message(
                                                String::from_utf8_lossy(&data).into_owned(),
                                            )
                                        } else {
                                            WsEvent::Binary(data)
                                        };
                                        push_ev(&ev_c, ev);
                                    }
                                    None => {
                                        push_ev(
                                            &ev_c,
                                            WsEvent::Error(
                                                "WebSocket permessage-deflate decode failed"
                                                    .to_string(),
                                            ),
                                        );
                                        break;
                                    }
                                }
                            } else {
                                frag_opcode = Some(frame.opcode);
                                frag_rsv1 = deflate_active && frame.rsv1;
                                frag_buf = frame.payload;
                            }
                        }
                        0x0 => {
                            if let Some(op) = frag_opcode {
                                if frag_buf.len() + frame.payload.len() > MAX_WS_MESSAGE_BYTES {
                                    push_ev(
                                        &ev_c,
                                        WsEvent::Error("WebSocket message too large".to_string()),
                                    );
                                    break;
                                }
                                frag_buf.extend_from_slice(&frame.payload);
                                if frame.fin {
                                    let raw = std::mem::take(&mut frag_buf);
                                    let was_comp = frag_rsv1;
                                    frag_opcode = None;
                                    frag_rsv1 = false;
                                    match decode_ws_message_payload(
                                        raw,
                                        was_comp,
                                        &mut rx_window,
                                        server_no_context,
                                    ) {
                                        Some(data) => {
                                            let ev = if op == 0x1 {
                                                WsEvent::Message(
                                                    String::from_utf8_lossy(&data).into_owned(),
                                                )
                                            } else {
                                                WsEvent::Binary(data)
                                            };
                                            push_ev(&ev_c, ev);
                                        }
                                        None => {
                                            push_ev(
                                                &ev_c,
                                                WsEvent::Error(
                                                    "WebSocket permessage-deflate decode failed"
                                                        .to_string(),
                                                ),
                                            );
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                        _ => {}
                    },
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::WouldBlock
                                | std::io::ErrorKind::TimedOut
                                | std::io::ErrorKind::Interrupted
                        ) =>
                    {
                        std::thread::sleep(Duration::from_millis(8));
                    }
                    Err(e) => {
                        if !sf_c.load(Ordering::Relaxed)
                            && e.kind() != std::io::ErrorKind::UnexpectedEof
                        {
                            push_ev(&ev_c, WsEvent::Error(e.to_string()));
                        }
                        if close_code == 1005 {
                            close_code = 1006;
                        }
                        break;
                    }
                }
            }

            rs_c.store(WS_STATE_CLOSED, Ordering::Relaxed);
            push_ev(
                &ev_c,
                WsEvent::Close {
                    code: close_code,
                    reason: close_reason,
                },
            );
        });

        Ok(Self {
            ready_state,
            stop_flag,
            events,
            writer: writer_slot,
            deflate_active,
        })
    }

    pub fn is_permessage_deflate_active(&self) -> bool {
        self.deflate_active
    }

    pub fn ready_state(&self) -> u16 {
        self.ready_state.load(Ordering::Relaxed)
    }

    fn send_data_frame(&self, opcode: u8, payload: &[u8]) -> bool {
        if self.ready_state() != WS_STATE_OPEN {
            return false;
        }
        let frame = if self.deflate_active && payload.len() >= 32 {
            let compressed = crate::gzip::deflate_ws_message(payload);
            if compressed.len() < payload.len() {
                encode_ws_frame_rsv(opcode, &compressed, true, true)
            } else {
                encode_ws_frame(opcode, payload, true)
            }
        } else {
            encode_ws_frame(opcode, payload, true)
        };
        if let Ok(mut wg) = self.writer.lock()
            && let Some(w) = wg.as_mut()
        {
            return w.write_all(&frame).is_ok() && w.flush().is_ok();
        }
        false
    }

    pub fn send_text(&self, text: &str) -> bool {
        self.send_data_frame(0x1, text.as_bytes())
    }

    pub fn send_binary(&self, data: &[u8]) -> bool {
        self.send_data_frame(0x2, data)
    }

    pub fn close(&self, code: Option<u16>, reason: &str) {
        let cur = self.ready_state();
        if cur == WS_STATE_CLOSED || cur == WS_STATE_CLOSING {
            return;
        }
        self.ready_state.store(WS_STATE_CLOSING, Ordering::Relaxed);
        let mut payload = Vec::new();
        if let Some(c) = code {
            payload.extend_from_slice(&c.to_be_bytes());
            payload.extend_from_slice(reason.as_bytes());
        }
        let frame = encode_ws_frame(0x8, &payload, true);
        if let Ok(mut wg) = self.writer.lock()
            && let Some(w) = wg.as_mut()
        {
            let _ = w.write_all(&frame);
            let _ = w.flush();
        }
        self.stop_flag.store(true, Ordering::Relaxed);
    }

    pub fn drain_events(&self) -> Vec<WsEvent> {
        let Ok(mut g) = self.events.lock() else {
            return Vec::new();
        };
        g.drain(..).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn test_rfc6455_sha1_ve_accept_anahtari() {
        // RFC 6455 Bölüm 1.3 resmi test vektörü:
        assert_eq!(
            ws_accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn test_websocket_el_sikisma_yanki_ping_pong_ve_parcali_mesaj() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let srv = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let n = sock.read(&mut buf).unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            let key = req
                .lines()
                .find_map(|l| {
                    l.split_once(':').and_then(|(k, v)| {
                        k.trim()
                            .eq_ignore_ascii_case("sec-websocket-key")
                            .then(|| v.trim().to_string())
                    })
                })
                .unwrap();
            let accept = ws_accept_key(&key);
            let resp = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\nSec-WebSocket-Protocol: chat\r\n\r\n"
            );
            sock.write_all(resp.as_bytes()).unwrap();
            sock.flush().unwrap();

            // 1. İstemciden maskeli metin karesi oku ("Merhaba Anka WS"):
            let f_in = read_ws_frame(&mut sock).unwrap();
            assert_eq!(f_in.opcode, 0x1);
            assert_eq!(String::from_utf8_lossy(&f_in.payload), "Merhaba Anka WS");

            // 2. İstemciye Ping gönder ve Pong yanıtını doğrula:
            sock.write_all(&[0x89, 4, b'P', b'I', b'N', b'G']).unwrap();
            let pong = read_ws_frame(&mut sock).unwrap();
            assert_eq!(pong.opcode, 0xA);
            assert_eq!(pong.payload, b"PING");

            // 3. Parçalı (fragmented) metin mesajı gönder (FIN=0 "Parca1-", FIN=1 "Parca2"):
            sock.write_all(&[0x01, 7, b'P', b'a', b'r', b'c', b'a', b'1', b'-'])
                .unwrap();
            sock.write_all(&[0x80, 6, b'P', b'a', b'r', b'c', b'a', b'2'])
                .unwrap();

            // 4. Close frame (1000, "bitti") gönder:
            let mut cls = vec![0x88, 7];
            cls.extend_from_slice(&1000u16.to_be_bytes());
            cls.extend_from_slice(b"bitti");
            sock.write_all(&cls).unwrap();
            sock.flush().unwrap();
            let _ = read_ws_frame(&mut sock);
        });

        let url = Url::parse(&format!("ws://127.0.0.1:{port}/ws")).unwrap();
        let client = WsClient::connect(&url, Some("http://anka.local"), &[String::from("chat")])
            .expect("WS baglanmali");
        assert_eq!(client.ready_state(), WS_STATE_OPEN);
        assert!(client.send_text("Merhaba Anka WS"));

        let mut collected = Vec::new();
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while std::time::Instant::now() < deadline {
            collected.extend(client.drain_events());
            if collected
                .iter()
                .any(|e| matches!(e, WsEvent::Close { .. }))
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        srv.join().unwrap();
        assert!(collected.iter().any(|e| {
            matches!(e, WsEvent::Open { protocol } if protocol == "chat")
        }));
        assert!(collected.iter().any(|e| {
            matches!(e, WsEvent::Message(m) if m == "Parca1-Parca2")
        }));
        assert!(collected.iter().any(|e| {
            matches!(e, WsEvent::Close { code: 1000, reason } if reason == "bitti")
        }));
    }

    #[test]
    fn test_websocket_permessage_deflate_el_sikisma_ve_parcali_acma() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let long_msg = "Anka Telek permessage-deflate sikistirilmis mesaj testi! ".repeat(6);
        let long_msg_srv = long_msg.clone();

        let srv = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let n = sock.read(&mut buf).unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            assert!(
                req.to_ascii_lowercase().contains("permessage-deflate"),
                "Istemci permessage-deflate teklif etmeli"
            );
            let key = req
                .lines()
                .find_map(|l| {
                    l.split_once(':').and_then(|(k, v)| {
                        k.trim()
                            .eq_ignore_ascii_case("sec-websocket-key")
                            .then(|| v.trim().to_string())
                    })
                })
                .unwrap();
            let accept = ws_accept_key(&key);
            let resp = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\nSec-WebSocket-Extensions: permessage-deflate; server_no_context_takeover; client_no_context_takeover\r\n\r\n"
            );
            sock.write_all(resp.as_bytes()).unwrap();
            sock.flush().unwrap();

            // Istemciden RSV1=1 sikistirilmis metin karesi oku ve ac:
            let f_in = read_ws_frame(&mut sock).unwrap();
            assert_eq!(f_in.opcode, 0x1);
            assert!(f_in.rsv1, "Istemci uzun mesaji RSV1=1 ile sikistirmali");
            let inflated = crate::gzip::inflate_ws_message(&f_in.payload, None).unwrap();
            assert_eq!(String::from_utf8_lossy(&inflated), long_msg_srv);

            // Sunucudan parcali (fragmented) RSV1=1 sikistirilmis yanit gonder:
            let comp_out = crate::gzip::deflate_ws_message(
                b"Sunucu sikistirilmis parcali yanit! Sunucu sikistirilmis parcali yanit!",
            );
            let mid = comp_out.len() / 2;
            let mut f1 = vec![0x41, mid as u8]; // FIN=0, RSV1=1, opcode=1
            f1.extend_from_slice(&comp_out[..mid]);
            let mut f2 = vec![0x80, (comp_out.len() - mid) as u8]; // FIN=1, opcode=0
            f2.extend_from_slice(&comp_out[mid..]);
            sock.write_all(&f1).unwrap();
            sock.write_all(&f2).unwrap();
            sock.write_all(&[0x88, 2, 0x03, 0xE8]).unwrap();
            sock.flush().unwrap();
            let _ = read_ws_frame(&mut sock);
        });

        let url = Url::parse(&format!("ws://127.0.0.1:{port}/deflate")).unwrap();
        let client = WsClient::connect(&url, None, &[]).expect("WS deflate baglanmali");
        assert!(client.is_permessage_deflate_active());
        assert!(client.send_text(&long_msg));

        let mut collected = Vec::new();
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while std::time::Instant::now() < deadline {
            collected.extend(client.drain_events());
            if collected
                .iter()
                .any(|e| matches!(e, WsEvent::Close { .. }))
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        srv.join().unwrap();
        assert!(collected.iter().any(|e| {
            matches!(
                e,
                WsEvent::Message(m)
                    if m == "Sunucu sikistirilmis parcali yanit! Sunucu sikistirilmis parcali yanit!"
            )
        }));
    }
}
