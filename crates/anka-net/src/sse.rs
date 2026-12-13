// Anka Browser - Sıfır Bağımlılıklı Saf Rust Server-Sent Events (SSE / EventSource) Akışı
// WHATWG `text/event-stream` satır ayrıştırıcısı ve canlı `http://` / `https://` akış istemcisi.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anka_url::Url;

use crate::NetError;

pub const SSE_CONNECTING: u16 = 0;
pub const SSE_OPEN: u16 = 1;
pub const SSE_CLOSED: u16 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseMessage {
    pub event_type: String,
    pub data: String,
    pub last_event_id: String,
    pub retry_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SseClientEvent {
    Open,
    Message(SseMessage),
    Error(String),
}

/// Akış halinde gelen `text/event-stream` parçalarını satır satır WHATWG standardına göre ayrıştırır.
#[derive(Debug, Default)]
pub struct SseParser {
    line_buf: Vec<u8>,
    event_type: String,
    data_buf: String,
    last_event_id: String,
    retry_ms: Option<u64>,
    saw_bom: bool,
    last_cr: bool,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    fn dispatch_event(&mut self, out: &mut Vec<SseMessage>) {
        if self.data_buf.is_empty() {
            self.event_type.clear();
            return;
        }
        if self.data_buf.ends_with('\n') {
            self.data_buf.pop();
        }
        let ev_type = if self.event_type.is_empty() {
            "message".to_string()
        } else {
            std::mem::take(&mut self.event_type)
        };
        let data = std::mem::take(&mut self.data_buf);
        out.push(SseMessage {
            event_type: ev_type,
            data,
            last_event_id: self.last_event_id.clone(),
            retry_ms: self.retry_ms,
        });
    }

    fn process_line(&mut self, line: &str, out: &mut Vec<SseMessage>) {
        if line.is_empty() {
            self.dispatch_event(out);
            return;
        }
        if line.starts_with(':') {
            return;
        }
        let (field, val) = if let Some((f, v)) = line.split_once(':') {
            (f, v.strip_prefix(' ').unwrap_or(v))
        } else {
            (line, "")
        };
        match field {
            "event" => self.event_type = val.to_string(),
            "data" => {
                self.data_buf.push_str(val);
                self.data_buf.push('\n');
            }
            "id" if !val.contains('\0') => {
                self.last_event_id = val.to_string();
            }
            "retry" if !val.is_empty() && val.bytes().all(|b| b.is_ascii_digit()) => {
                if let Ok(ms) = val.parse::<u64>() {
                    self.retry_ms = Some(ms);
                }
            }
            _ => {}
        }
    }

    pub fn feed(&mut self, mut chunk: &[u8]) -> Vec<SseMessage> {
        let mut out = Vec::new();
        if !self.saw_bom {
            self.saw_bom = true;
            if chunk.starts_with(b"\xEF\xBB\xBF") {
                chunk = &chunk[3..];
            }
        }

        for &b in chunk {
            if self.last_cr && b == b'\n' {
                self.last_cr = false;
                continue;
            }
            self.last_cr = false;
            if b == b'\r' || b == b'\n' {
                if b == b'\r' {
                    self.last_cr = true;
                }
                let bytes = std::mem::take(&mut self.line_buf);
                let line = String::from_utf8_lossy(&bytes).into_owned();
                self.process_line(&line, &mut out);
            } else {
                self.line_buf.push(b);
            }
        }
        out
    }
}

/// Chunked transfer encoding'i akış halinde çözen yardımcı okuyucu:
struct StreamChunkDecoder {
    is_chunked: bool,
    buf: Vec<u8>,
    cur_chunk_rem: Option<usize>,
    done: bool,
}

impl StreamChunkDecoder {
    fn new(is_chunked: bool) -> Self {
        Self {
            is_chunked,
            buf: Vec::new(),
            cur_chunk_rem: None,
            done: false,
        }
    }

    fn push(&mut self, incoming: &[u8]) -> Vec<u8> {
        if !self.is_chunked {
            return incoming.to_vec();
        }
        self.buf.extend_from_slice(incoming);
        let mut out = Vec::new();
        while !self.done {
            if let Some(rem) = self.cur_chunk_rem {
                if rem == 0 {
                    if self.buf.len() >= 2 && &self.buf[..2] == b"\r\n" {
                        self.buf.drain(..2);
                        self.cur_chunk_rem = None;
                        continue;
                    }
                    break;
                }
                let take = rem.min(self.buf.len());
                if take == 0 {
                    break;
                }
                out.extend_from_slice(&self.buf[..take]);
                self.buf.drain(..take);
                self.cur_chunk_rem = Some(rem - take);
            } else if let Some(pos) = self.buf.windows(2).position(|w| w == b"\r\n") {
                let sz_line = String::from_utf8_lossy(&self.buf[..pos]).into_owned();
                let hex_part = sz_line.split(';').next().unwrap_or("").trim();
                self.buf.drain(..pos + 2);
                if let Ok(sz) = usize::from_str_radix(hex_part, 16) {
                    if sz == 0 {
                        self.done = true;
                        break;
                    }
                    self.cur_chunk_rem = Some(sz);
                } else {
                    self.done = true;
                    break;
                }
            } else {
                break;
            }
        }
        out
    }
}

pub struct SseClient {
    ready_state: Arc<AtomicU16>,
    stop_flag: Arc<AtomicBool>,
    events: Arc<Mutex<VecDeque<SseClientEvent>>>,
}

impl SseClient {
    pub fn connect(url: &Url, last_event_id: Option<&str>) -> Result<Self, NetError> {
        if !matches!(url.scheme.as_str(), "http" | "https") {
            return Err(NetError::UnsupportedScheme(url.scheme.clone()));
        }
        let port = url.effective_port().ok_or(NetError::MissingPort)?;
        let req = crate::build_http_request_with_conn(
            "GET",
            url,
            None,
            None,
            false,
            &{
                let mut h = vec![
                    ("Accept", "text/event-stream"),
                    ("Cache-Control", "no-cache"),
                ];
                if let Some(id) = last_event_id
                    && !id.is_empty()
                {
                    h.push(("Last-Event-ID", id));
                }
                h
            },
            false,
        );

        let ready_state = Arc::new(AtomicU16::new(SSE_CONNECTING));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let events = Arc::new(Mutex::new(VecDeque::new()));

        let mut io: Box<dyn Read + Send> = match url.scheme.as_str() {
            "http" => {
                let mut s = crate::connect_tcp_with_timeouts(
                    url.host.as_str(),
                    port,
                    Duration::from_secs(5),
                    Duration::from_millis(80),
                )?;
                s.write_all(req.as_bytes())?;
                s.flush()?;
                Box::new(s)
            }
            "https" => {
                #[cfg(not(windows))]
                {
                    let mut tls = crate::linux_tls::open_tls_stream_http11(
                        url.host.as_str(),
                        port,
                        Some(Duration::from_secs(6)),
                    )?;
                    tls.write_all(req.as_bytes())?;
                    tls.flush()?;
                    Box::new(tls)
                }
                #[cfg(windows)]
                {
                    return Err(NetError::UnsupportedScheme(url.scheme.clone()));
                }
            }
            _ => return Err(NetError::UnsupportedScheme(url.scheme.clone())),
        };

        let rs_c = Arc::clone(&ready_state);
        let sf_c = Arc::clone(&stop_flag);
        let ev_c = Arc::clone(&events);

        std::thread::spawn(move || {
            let push_ev = |ev: SseClientEvent| {
                if let Ok(mut g) = ev_c.lock() {
                    g.push_back(ev);
                }
            };

            let mut raw = Vec::new();
            let mut buf = [0u8; 2048];
            let deadline = std::time::Instant::now() + Duration::from_secs(6);
            let split_pos = loop {
                if sf_c.load(Ordering::Relaxed) {
                    rs_c.store(SSE_CLOSED, Ordering::Relaxed);
                    return;
                }
                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos;
                }
                if raw.len() > 16_384 || std::time::Instant::now() > deadline {
                    push_ev(SseClientEvent::Error("SSE header timeout".to_string()));
                    rs_c.store(SSE_CLOSED, Ordering::Relaxed);
                    return;
                }
                match io.read(&mut buf) {
                    Ok(0) => {
                        push_ev(SseClientEvent::Error("SSE EOF".to_string()));
                        rs_c.store(SSE_CLOSED, Ordering::Relaxed);
                        return;
                    }
                    Ok(n) => raw.extend_from_slice(&buf[..n]),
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
                        push_ev(SseClientEvent::Error(e.to_string()));
                        rs_c.store(SSE_CLOSED, Ordering::Relaxed);
                        return;
                    }
                }
            };

            let hdr_text = String::from_utf8_lossy(&raw[..split_pos]).into_owned();
            let body_init = raw[split_pos + 4..].to_vec();
            let status_ok = hdr_text
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|s| s.parse::<u16>().ok())
                == Some(200);
            if !status_ok {
                push_ev(SseClientEvent::Error("SSE non-200 status".to_string()));
                rs_c.store(SSE_CLOSED, Ordering::Relaxed);
                return;
            }
            let is_chunked = hdr_text.lines().any(|l| {
                l.split_once(':').is_some_and(|(k, v)| {
                    k.trim().eq_ignore_ascii_case("transfer-encoding")
                        && v.to_ascii_lowercase().contains("chunked")
                })
            });

            rs_c.store(SSE_OPEN, Ordering::Relaxed);
            push_ev(SseClientEvent::Open);

            let mut decoder = StreamChunkDecoder::new(is_chunked);
            let mut parser = SseParser::new();
            if !body_init.is_empty() {
                let unchunked = decoder.push(&body_init);
                for msg in parser.feed(&unchunked) {
                    push_ev(SseClientEvent::Message(msg));
                }
            }

            while !sf_c.load(Ordering::Relaxed) && !decoder.done {
                match io.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let unchunked = decoder.push(&buf[..n]);
                        for msg in parser.feed(&unchunked) {
                            push_ev(SseClientEvent::Message(msg));
                        }
                    }
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::WouldBlock
                                | std::io::ErrorKind::TimedOut
                                | std::io::ErrorKind::Interrupted
                        ) =>
                    {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(e) => {
                        push_ev(SseClientEvent::Error(e.to_string()));
                        break;
                    }
                }
            }

            rs_c.store(SSE_CLOSED, Ordering::Relaxed);
        });

        Ok(Self {
            ready_state,
            stop_flag,
            events,
        })
    }

    pub fn ready_state(&self) -> u16 {
        self.ready_state.load(Ordering::Relaxed)
    }

    pub fn close(&self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        self.ready_state.store(SSE_CLOSED, Ordering::Relaxed);
    }

    pub fn drain_events(&self) -> Vec<SseClientEvent> {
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
    fn test_sse_parser_cok_satirli_ve_ozel_event() {
        let mut p = SseParser::new();
        let evs = p.feed(
            b": yorum satiri\nevent: guncelleme\nid: 42\nretry: 1500\ndata: satir1\ndata: satir2\n\n",
        );
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].event_type, "guncelleme");
        assert_eq!(evs[0].data, "satir1\nsatir2");
        assert_eq!(evs[0].last_event_id, "42");
        assert_eq!(evs[0].retry_ms, Some(1500));
    }

    #[test]
    fn test_sse_canli_tcp_chunked_akisi() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let srv = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut req_buf = [0u8; 1024];
            let _ = sock.read(&mut req_buf).unwrap();
            sock.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n",
            )
            .unwrap();
            let ev1 = b"data: ilk mesaj\n\n";
            sock.write_all(format!("{:x}\r\n", ev1.len()).as_bytes())
                .unwrap();
            sock.write_all(ev1).unwrap();
            sock.write_all(b"\r\n").unwrap();
            sock.flush().unwrap();

            std::thread::sleep(Duration::from_millis(40));
            let ev2 = b"event: anka\ndata: ikinci\n\n";
            sock.write_all(format!("{:x}\r\n", ev2.len()).as_bytes())
                .unwrap();
            sock.write_all(ev2).unwrap();
            sock.write_all(b"\r\n0\r\n\r\n").unwrap();
            sock.flush().unwrap();
        });

        let url = Url::parse(&format!("http://127.0.0.1:{port}/olaylar")).unwrap();
        let sse = SseClient::connect(&url, None).unwrap();
        let mut events = Vec::new();
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while std::time::Instant::now() < deadline {
            events.extend(sse.drain_events());
            if events.iter().filter(|e| matches!(e, SseClientEvent::Message(_))).count() >= 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        sse.close();
        srv.join().unwrap();

        assert!(events.iter().any(|e| matches!(e, SseClientEvent::Open)));
        assert!(events.iter().any(|e| matches!(
            e,
            SseClientEvent::Message(m) if m.event_type == "message" && m.data == "ilk mesaj"
        )));
        assert!(events.iter().any(|e| matches!(
            e,
            SseClientEvent::Message(m) if m.event_type == "anka" && m.data == "ikinci"
        )));
    }
}
