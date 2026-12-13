// Anka Browser - Sıfır Bağımlılıklı Saf Rust HTTP/2 (RFC 9113) & HPACK (RFC 7541) Motoru
// - Tam HPACK statik tablo (61 giriş), dinamik tablo ve RFC 7541 Appendix B Huffman
// - HTTP/2 ikili çerçeve (DATA, HEADERS, CONTINUATION, SETTINGS, PING, WINDOW_UPDATE, RST_STREAM, GOAWAY)
// - Tek TCP/TLS bağlantısı üzerinden çoklu eşzamanlı akış çoğullama (Multiplexing)

use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Write};

use crate::{HttpResponse, NetError};

pub const H2_PREFACE: &[u8; 24] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";

pub const FRAME_DATA: u8 = 0x0;
pub const FRAME_HEADERS: u8 = 0x1;
pub const FRAME_PRIORITY: u8 = 0x2;
pub const FRAME_RST_STREAM: u8 = 0x3;
pub const FRAME_SETTINGS: u8 = 0x4;
pub const FRAME_PUSH_PROMISE: u8 = 0x5;
pub const FRAME_PING: u8 = 0x6;
pub const FRAME_GOAWAY: u8 = 0x7;
pub const FRAME_WINDOW_UPDATE: u8 = 0x8;
pub const FRAME_CONTINUATION: u8 = 0x9;

pub const FLAG_END_STREAM: u8 = 0x1;
pub const FLAG_ACK: u8 = 0x1;
pub const FLAG_END_HEADERS: u8 = 0x4;
pub const FLAG_PADDED: u8 = 0x8;
pub const FLAG_PRIORITY: u8 = 0x20;

const MAX_H2_FRAME_SIZE: usize = 16_384;
const MAX_H2_BODY_BYTES: usize = 32 * 1024 * 1024;
const DEFAULT_HPACK_TABLE_SIZE: usize = 4096;

/// Tek bir HTTP/2 çerçevesi (9 bayt başlık + yük):
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct H2Frame {
    pub frame_type: u8,
    pub flags: u8,
    pub stream_id: u32,
    pub payload: Vec<u8>,
}

impl H2Frame {
    pub fn encode(&self) -> Vec<u8> {
        let len = self.payload.len();
        let mut out = Vec::with_capacity(9 + len);
        out.push(((len >> 16) & 0xff) as u8);
        out.push(((len >> 8) & 0xff) as u8);
        out.push((len & 0xff) as u8);
        out.push(self.frame_type);
        out.push(self.flags);
        let sid = self.stream_id & 0x7fff_ffff;
        out.extend_from_slice(&sid.to_be_bytes());
        out.extend_from_slice(&self.payload);
        out
    }

    pub fn read_from<R: Read>(reader: &mut R) -> Result<Self, NetError> {
        let mut hdr = [0u8; 9];
        reader.read_exact(&mut hdr)?;
        let len = ((hdr[0] as usize) << 16) | ((hdr[1] as usize) << 8) | (hdr[2] as usize);
        if len > 16 * 1024 * 1024 {
            return Err(NetError::InvalidResponse);
        }
        let frame_type = hdr[3];
        let flags = hdr[4];
        let stream_id = u32::from_be_bytes([hdr[5] & 0x7f, hdr[6], hdr[7], hdr[8]]);
        let mut payload = vec![0u8; len];
        if len > 0 {
            reader.read_exact(&mut payload)?;
        }
        Ok(Self {
            frame_type,
            flags,
            stream_id,
            payload,
        })
    }

    pub fn settings_client_initial() -> Self {
        // SETTINGS_ENABLE_PUSH (2) = 0, SETTINGS_INITIAL_WINDOW_SIZE (4) = 4_194_304
        let mut p = Vec::with_capacity(12);
        p.extend_from_slice(&2u16.to_be_bytes());
        p.extend_from_slice(&0u32.to_be_bytes());
        p.extend_from_slice(&4u16.to_be_bytes());
        p.extend_from_slice(&4_194_304u32.to_be_bytes());
        Self {
            frame_type: FRAME_SETTINGS,
            flags: 0,
            stream_id: 0,
            payload: p,
        }
    }

    pub fn settings_ack() -> Self {
        Self {
            frame_type: FRAME_SETTINGS,
            flags: FLAG_ACK,
            stream_id: 0,
            payload: Vec::new(),
        }
    }

    pub fn window_update(stream_id: u32, increment: u32) -> Self {
        Self {
            frame_type: FRAME_WINDOW_UPDATE,
            flags: 0,
            stream_id,
            payload: (increment & 0x7fff_ffff).to_be_bytes().to_vec(),
        }
    }

    pub fn ping_ack(opaque8: &[u8]) -> Self {
        let mut payload = [0u8; 8];
        let n = opaque8.len().min(8);
        payload[..n].copy_from_slice(&opaque8[..n]);
        Self {
            frame_type: FRAME_PING,
            flags: FLAG_ACK,
            stream_id: 0,
            payload: payload.to_vec(),
        }
    }
}

/// RFC 7541 Ek A Statik Başlık Tablosu (1..=61 indeksleri, burada 0..60 sıfır tabanlı):
const STATIC_TABLE: [(&str, &str); 61] = [
    (":authority", ""),
    (":method", "GET"),
    (":method", "POST"),
    (":path", "/"),
    (":path", "/index.html"),
    (":scheme", "http"),
    (":scheme", "https"),
    (":status", "200"),
    (":status", "204"),
    (":status", "206"),
    (":status", "304"),
    (":status", "400"),
    (":status", "404"),
    (":status", "500"),
    ("accept-charset", ""),
    ("accept-encoding", "gzip, deflate"),
    ("accept-language", ""),
    ("accept-ranges", ""),
    ("accept", ""),
    ("access-control-allow-origin", ""),
    ("age", ""),
    ("allow", ""),
    ("authorization", ""),
    ("cache-control", ""),
    ("content-disposition", ""),
    ("content-encoding", ""),
    ("content-language", ""),
    ("content-length", ""),
    ("content-location", ""),
    ("content-range", ""),
    ("content-type", ""),
    ("cookie", ""),
    ("date", ""),
    ("etag", ""),
    ("expect", ""),
    ("expires", ""),
    ("from", ""),
    ("host", ""),
    ("if-match", ""),
    ("if-modified-since", ""),
    ("if-none-match", ""),
    ("if-range", ""),
    ("if-unmodified-since", ""),
    ("last-modified", ""),
    ("link", ""),
    ("location", ""),
    ("max-forwards", ""),
    ("proxy-authenticate", ""),
    ("proxy-authorization", ""),
    ("range", ""),
    ("referer", ""),
    ("refresh", ""),
    ("retry-after", ""),
    ("server", ""),
    ("set-cookie", ""),
    ("strict-transport-security", ""),
    ("transfer-encoding", ""),
    ("user-agent", ""),
    ("vary", ""),
    ("via", ""),
    ("www-authenticate", ""),
];

/// RFC 7541 Ek B Huffman Kod Uzunlukları (Sembol 0..=256, 256 = EOS):
const HPACK_HUFFMAN_LENS: [u8; 257] = [
    13, 23, 28, 28, 28, 28, 28, 28, 28, 24, 30, 28, 28, 30, 28, 28,
    28, 28, 28, 28, 28, 28, 30, 28, 28, 28, 28, 28, 28, 28, 28, 28,
    6,  10, 10, 12, 13,  6,  8, 11, 10, 10,  8, 11,  8,  6,  6,  6,
    5,   5,  5,  6,  6,  6,  6,  6,  6,  6,  7,  8, 15,  6, 12, 10,
    13,  6,  7,  7,  7,  7,  7,  7,  7,  7,  7,  7,  7,  7,  7,  7,
    7,   7,  7,  7,  7,  7,  7,  7,  8,  7,  8, 13, 19, 13, 14,  6,
    15,  5,  6,  5,  6,  5,  6,  6,  6,  5,  7,  7,  6,  6,  6,  5,
    6,   7,  6,  5,  5,  6,  7,  7,  7,  7,  7, 15, 11, 14, 13, 28,
    20, 22, 20, 20, 22, 22, 22, 23, 22, 23, 23, 23, 23, 23, 24, 23,
    24, 24, 22, 23, 24, 23, 23, 23, 23, 21, 22, 23, 22, 23, 23, 24,
    22, 21, 20, 22, 22, 23, 21, 23, 22, 22, 24, 21, 22, 23, 23, 21,
    21, 22, 21, 23, 22, 23, 23, 20, 22, 22, 22, 23, 22, 22, 23, 26,
    26, 20, 19, 22, 23, 22, 25, 26, 26, 26, 27, 27, 26, 24, 25, 19,
    21, 26, 27, 27, 26, 27, 24, 21, 21, 26, 26, 28, 27, 27, 27, 20,
    24, 20, 21, 22, 21, 21, 23, 22, 22, 25, 25, 24, 24, 26, 23, 26,
    27, 26, 26, 27, 27, 27, 27, 27, 28, 27, 27, 27, 27, 27, 26, 27,
    30,
];

struct HuffmanNode {
    sym: Option<u16>,
    left: Option<usize>,
    right: Option<usize>,
}

struct HpackHuffmanTables {
    codes: [(u32, u8); 257],
    trie: Vec<HuffmanNode>,
}

fn hpack_huffman() -> &'static HpackHuffmanTables {
    static TABLES: std::sync::OnceLock<HpackHuffmanTables> = std::sync::OnceLock::new();
    TABLES.get_or_init(|| {
        let mut codes = [(0u32, 0u8); 257];
        let mut next_code = 0u64;
        for bits in 1..=30u8 {
            for (sym, &len) in HPACK_HUFFMAN_LENS.iter().enumerate() {
                if len == bits {
                    codes[sym] = (next_code as u32, len);
                    next_code += 1;
                }
            }
            next_code <<= 1;
        }
        let mut trie = vec![HuffmanNode {
            sym: None,
            left: None,
            right: None,
        }];
        for (sym, &(code, len)) in codes.iter().enumerate() {
            let mut cur = 0usize;
            for b_idx in (0..len).rev() {
                let bit = ((code >> b_idx) & 1) != 0;
                let child = if bit {
                    if let Some(n) = trie[cur].right {
                        n
                    } else {
                        let idx = trie.len();
                        trie.push(HuffmanNode {
                            sym: None,
                            left: None,
                            right: None,
                        });
                        trie[cur].right = Some(idx);
                        idx
                    }
                } else if let Some(n) = trie[cur].left {
                    n
                } else {
                    let idx = trie.len();
                    trie.push(HuffmanNode {
                        sym: None,
                        left: None,
                        right: None,
                    });
                    trie[cur].left = Some(idx);
                    idx
                };
                cur = child;
            }
            trie[cur].sym = Some(sym as u16);
        }
        HpackHuffmanTables { codes, trie }
    })
}

pub fn hpack_huffman_decode(data: &[u8]) -> Option<Vec<u8>> {
    let tables = hpack_huffman();
    let mut out = Vec::with_capacity(data.len() * 2);
    let mut cur = 0usize;
    let mut bits_since_sym = 0u8;
    let mut trailing_ones = true;

    for &byte in data {
        for bit_idx in (0..8).rev() {
            let bit = ((byte >> bit_idx) & 1) != 0;
            bits_since_sym += 1;
            if !bit {
                trailing_ones = false;
            }
            cur = if bit {
                tables.trie[cur].right?
            } else {
                tables.trie[cur].left?
            };
            if let Some(sym) = tables.trie[cur].sym {
                if sym == 256 {
                    // EOS bit akışında erken gelmemeli (RFC 7541 §5.2)
                    return None;
                }
                out.push(sym as u8);
                cur = 0;
                bits_since_sym = 0;
                trailing_ones = true;
            }
        }
    }
    if cur != 0 && (bits_since_sym > 7 || !trailing_ones) {
        return None;
    }
    Some(out)
}

pub fn hpack_huffman_encode(data: &[u8]) -> Vec<u8> {
    let tables = hpack_huffman();
    let mut out = Vec::with_capacity(data.len());
    let mut bit_buf = 0u64;
    let mut bit_len = 0u8;
    for &b in data {
        let (code, len) = tables.codes[b as usize];
        bit_buf = (bit_buf << len) | (code as u64);
        bit_len += len;
        while bit_len >= 8 {
            bit_len -= 8;
            out.push(((bit_buf >> bit_len) & 0xff) as u8);
        }
    }
    if bit_len > 0 {
        let pad = 8 - bit_len;
        let last = ((bit_buf << pad) | ((1u64 << pad) - 1)) & 0xff;
        out.push(last as u8);
    }
    out
}

fn encode_int(val: usize, prefix_bits: u8, prefix_mask: u8, out: &mut Vec<u8>) {
    let max_prefix = (1usize << prefix_bits) - 1;
    if val < max_prefix {
        out.push(prefix_mask | (val as u8));
        return;
    }
    out.push(prefix_mask | (max_prefix as u8));
    let mut rem = val - max_prefix;
    while rem >= 128 {
        out.push(((rem & 0x7f) as u8) | 0x80);
        rem >>= 7;
    }
    out.push(rem as u8);
}

fn decode_int(data: &[u8], pos: &mut usize, prefix_bits: u8) -> Option<usize> {
    if *pos >= data.len() {
        return None;
    }
    let mask = ((1u16 << prefix_bits) - 1) as u8;
    let mut val = (data[*pos] & mask) as usize;
    *pos += 1;
    if val < mask as usize {
        return Some(val);
    }
    let mut m = 0usize;
    loop {
        if *pos >= data.len() || m > 28 {
            return None;
        }
        let b = data[*pos];
        *pos += 1;
        val = val.checked_add(((b & 0x7f) as usize) << m)?;
        if (b & 0x80) == 0 {
            return Some(val);
        }
        m += 7;
    }
}

fn encode_str(s: &str, out: &mut Vec<u8>) {
    let huf = hpack_huffman_encode(s.as_bytes());
    if huf.len() < s.len() {
        encode_int(huf.len(), 7, 0x80, out);
        out.extend_from_slice(&huf);
    } else {
        encode_int(s.len(), 7, 0x00, out);
        out.extend_from_slice(s.as_bytes());
    }
}

fn decode_str(data: &[u8], pos: &mut usize) -> Option<String> {
    if *pos >= data.len() {
        return None;
    }
    let huffman = (data[*pos] & 0x80) != 0;
    let len = decode_int(data, pos, 7)?;
    let end = pos.checked_add(len)?;
    if end > data.len() {
        return None;
    }
    let raw = &data[*pos..end];
    *pos = end;
    let bytes = if huffman {
        hpack_huffman_decode(raw)?
    } else {
        raw.to_vec()
    };
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

#[derive(Debug, Clone)]
pub struct HpackTable {
    dynamic: VecDeque<(String, String)>,
    current_size: usize,
    max_size: usize,
    protocol_max_size: usize,
}

impl Default for HpackTable {
    fn default() -> Self {
        Self::new(DEFAULT_HPACK_TABLE_SIZE)
    }
}

impl HpackTable {
    pub fn new(max_size: usize) -> Self {
        Self {
            dynamic: VecDeque::new(),
            current_size: 0,
            max_size,
            protocol_max_size: max_size,
        }
    }

    fn entry_size(name: &str, value: &str) -> usize {
        name.len() + value.len() + 32
    }

    pub fn set_max_size(&mut self, new_max: usize) -> Option<()> {
        if new_max > self.protocol_max_size {
            return None;
        }
        self.max_size = new_max;
        self.evict_to_fit();
        Some(())
    }

    fn evict_to_fit(&mut self) {
        while self.current_size > self.max_size {
            if let Some((n, v)) = self.dynamic.pop_back() {
                self.current_size = self.current_size.saturating_sub(Self::entry_size(&n, &v));
            } else {
                break;
            }
        }
    }

    pub fn insert(&mut self, name: String, value: String) {
        let es = Self::entry_size(&name, &value);
        if es > self.max_size {
            self.dynamic.clear();
            self.current_size = 0;
            return;
        }
        while self.current_size + es > self.max_size {
            if let Some((n, v)) = self.dynamic.pop_back() {
                self.current_size = self.current_size.saturating_sub(Self::entry_size(&n, &v));
            } else {
                break;
            }
        }
        self.current_size += es;
        self.dynamic.push_front((name, value));
    }

    pub fn get(&self, index_1based: usize) -> Option<(&str, &str)> {
        if index_1based == 0 {
            return None;
        }
        if index_1based <= STATIC_TABLE.len() {
            return Some(STATIC_TABLE[index_1based - 1]);
        }
        let dyn_idx = index_1based - STATIC_TABLE.len() - 1;
        self.dynamic
            .get(dyn_idx)
            .map(|(n, v)| (n.as_str(), v.as_str()))
    }

    fn find_match(&self, name: &str, value: &str) -> (Option<usize>, Option<usize>) {
        let mut name_only = None;
        for (i, &(sn, sv)) in STATIC_TABLE.iter().enumerate() {
            if sn == name {
                if sv == value {
                    return (Some(i + 1), Some(i + 1));
                }
                if name_only.is_none() {
                    name_only = Some(i + 1);
                }
            }
        }
        for (i, (dn, dv)) in self.dynamic.iter().enumerate() {
            let idx = STATIC_TABLE.len() + 1 + i;
            if dn == name {
                if dv == value {
                    return (Some(idx), Some(idx));
                }
                if name_only.is_none() {
                    name_only = Some(idx);
                }
            }
        }
        (None, name_only)
    }

    pub fn encode_headers(&mut self, headers: &[(&str, &str)]) -> Vec<u8> {
        let mut out = Vec::new();
        for &(raw_n, v) in headers {
            let n = raw_n.to_ascii_lowercase();
            let (exact, name_match) = self.find_match(&n, v);
            if let Some(idx) = exact {
                encode_int(idx, 7, 0x80, &mut out);
                continue;
            }
            if let Some(n_idx) = name_match {
                encode_int(n_idx, 6, 0x40, &mut out);
            } else {
                out.push(0x40);
                encode_str(&n, &mut out);
            }
            encode_str(v, &mut out);
            self.insert(n, v.to_string());
        }
        out
    }

    pub fn decode_headers(&mut self, block: &[u8]) -> Result<Vec<(String, String)>, NetError> {
        let mut pos = 0usize;
        let mut headers = Vec::new();
        let mut saw_header = false;

        while pos < block.len() {
            let b = block[pos];
            if (b & 0x80) != 0 {
                saw_header = true;
                let idx = decode_int(block, &mut pos, 7).ok_or(NetError::InvalidResponse)?;
                let (n, v) = self.get(idx).ok_or(NetError::InvalidResponse)?;
                headers.push((n.to_string(), v.to_string()));
            } else if (b & 0x40) != 0 {
                saw_header = true;
                let idx = decode_int(block, &mut pos, 6).ok_or(NetError::InvalidResponse)?;
                let name = if idx > 0 {
                    self.get(idx).ok_or(NetError::InvalidResponse)?.0.to_string()
                } else {
                    decode_str(block, &mut pos).ok_or(NetError::InvalidResponse)?
                };
                let value = decode_str(block, &mut pos).ok_or(NetError::InvalidResponse)?;
                self.insert(name.clone(), value.clone());
                headers.push((name, value));
            } else if (b & 0x20) != 0 {
                if saw_header {
                    return Err(NetError::InvalidResponse);
                }
                let new_sz = decode_int(block, &mut pos, 5).ok_or(NetError::InvalidResponse)?;
                self.set_max_size(new_sz).ok_or(NetError::InvalidResponse)?;
            } else {
                saw_header = true;
                let idx = decode_int(block, &mut pos, 4).ok_or(NetError::InvalidResponse)?;
                let name = if idx > 0 {
                    self.get(idx).ok_or(NetError::InvalidResponse)?.0.to_string()
                } else {
                    decode_str(block, &mut pos).ok_or(NetError::InvalidResponse)?
                };
                let value = decode_str(block, &mut pos).ok_or(NetError::InvalidResponse)?;
                headers.push((name, value));
            }
        }
        Ok(headers)
    }
}

/// HTTP/2 üzerinden çoğullanarak gönderilecek tek bir istek:
#[derive(Debug, Clone)]
pub struct H2Request {
    pub method: String,
    pub scheme: String,
    pub authority: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
}

struct StreamAcc {
    header_block: Vec<u8>,
    end_headers: bool,
    headers_decoded: Vec<(String, String)>,
    status_code: Option<u16>,
    body: Vec<u8>,
    finished: bool,
    reset: bool,
}

impl StreamAcc {
    fn new() -> Self {
        Self {
            header_block: Vec::new(),
            end_headers: false,
            headers_decoded: Vec::new(),
            status_code: None,
            body: Vec::new(),
            finished: false,
            reset: false,
        }
    }
}

fn strip_header_padding(frame: &H2Frame) -> Result<&[u8], NetError> {
    let mut slice = frame.payload.as_slice();
    let mut pad_len = 0usize;
    if (frame.flags & FLAG_PADDED) != 0 {
        if slice.is_empty() {
            return Err(NetError::InvalidResponse);
        }
        pad_len = slice[0] as usize;
        slice = &slice[1..];
    }
    if (frame.flags & FLAG_PRIORITY) != 0 {
        if slice.len() < 5 {
            return Err(NetError::InvalidResponse);
        }
        slice = &slice[5..];
    }
    if pad_len > slice.len() {
        return Err(NetError::InvalidResponse);
    }
    Ok(&slice[..slice.len() - pad_len])
}

fn strip_data_padding(frame: &H2Frame) -> Result<&[u8], NetError> {
    let mut slice = frame.payload.as_slice();
    let mut pad_len = 0usize;
    if (frame.flags & FLAG_PADDED) != 0 {
        if slice.is_empty() {
            return Err(NetError::InvalidResponse);
        }
        pad_len = slice[0] as usize;
        slice = &slice[1..];
    }
    if pad_len > slice.len() {
        return Err(NetError::InvalidResponse);
    }
    Ok(&slice[..slice.len() - pad_len])
}

fn finish_stream_response(acc: StreamAcc) -> Result<HttpResponse, NetError> {
    if acc.reset {
        return Err(NetError::InvalidResponse);
    }
    let status_code = acc.status_code.ok_or(NetError::InvalidResponse)?;
    let mut headers = vec![("X-Anka-Transport".to_string(), "HTTP/2".to_string())];
    let mut content_enc = String::new();
    for (k, v) in acc.headers_decoded {
        if k.starts_with(':') {
            continue;
        }
        if k.eq_ignore_ascii_case("content-encoding") {
            content_enc = v.to_ascii_lowercase();
        }
        headers.push((k, v));
    }

    let raw_body = if content_enc.contains("br") {
        crate::brotli::decompress_brotli(&acc.body).unwrap_or(acc.body)
    } else if content_enc.contains("gzip") {
        crate::gzip::decompress_gzip(&acc.body).unwrap_or(acc.body)
    } else if content_enc.contains("deflate") {
        crate::gzip::decompress_deflate(&acc.body).unwrap_or(acc.body)
    } else {
        acc.body
    };
    let body = String::from_utf8_lossy(&raw_body).into_owned();
    Ok(HttpResponse {
        status_code,
        headers,
        body,
        raw_body,
    })
}

/// Verilen açık I/O akışı (TLS ALPN `h2` veya `h2c` TCP) üzerinden 1 veya daha fazla
/// HTTP/2 isteğini farklı akış kimlikleriyle (`1, 3, 5...`) eşzamanlı çoğullar.
pub fn send_h2_requests<S: Read + Write>(
    stream: &mut S,
    requests: &[H2Request],
    on_progress: Option<&dyn Fn(usize, Option<usize>)>,
) -> Result<Vec<Result<HttpResponse, NetError>>, NetError> {
    if requests.is_empty() {
        return Ok(Vec::new());
    }

    // 1. H2 Bağlantı Önsözü + SETTINGS + Connection WINDOW_UPDATE (4 MB)
    stream.write_all(H2_PREFACE)?;
    stream.write_all(&H2Frame::settings_client_initial().encode())?;
    stream.write_all(&H2Frame::window_update(0, 4_128_768).encode())?;

    let mut enc = HpackTable::default();
    let mut streams: BTreeMap<u32, StreamAcc> = BTreeMap::new();
    let mut order = Vec::with_capacity(requests.len());

    for (idx, req) in requests.iter().enumerate() {
        let sid = (idx as u32) * 2 + 1;
        order.push(sid);
        streams.insert(sid, StreamAcc::new());

        let mut hdr_pairs: Vec<(&str, &str)> = Vec::with_capacity(6 + req.headers.len());
        hdr_pairs.push((":method", req.method.as_str()));
        hdr_pairs.push((":scheme", req.scheme.as_str()));
        hdr_pairs.push((":authority", req.authority.as_str()));
        hdr_pairs.push((":path", req.path.as_str()));
        let mut has_ua = false;
        let mut has_ae = false;
        for (k, v) in &req.headers {
            if k.eq_ignore_ascii_case("connection") || k.eq_ignore_ascii_case("host") {
                continue;
            }
            if k.eq_ignore_ascii_case("user-agent") {
                has_ua = true;
            } else if k.eq_ignore_ascii_case("accept-encoding") {
                has_ae = true;
            }
            hdr_pairs.push((k.as_str(), v.as_str()));
        }
        if !has_ua {
            hdr_pairs.push(("user-agent", "AnkaBrowser/0.6.0 (TelekEngine)"));
        }
        let ae_val = if crate::brotli::is_brotli_supported() {
            "gzip, deflate, br"
        } else {
            "gzip, deflate"
        };
        if !has_ae {
            hdr_pairs.push(("accept-encoding", ae_val));
        }

        let block = enc.encode_headers(&hdr_pairs);
        let has_body = req.body.as_ref().is_some_and(|b| !b.is_empty());
        let first_end_hdr = if block.len() <= MAX_H2_FRAME_SIZE {
            FLAG_END_HEADERS
        } else {
            0
        };
        let end_stream_flag = if has_body { 0 } else { FLAG_END_STREAM };
        let split = block.len().min(MAX_H2_FRAME_SIZE);
        let first_frame = H2Frame {
            frame_type: FRAME_HEADERS,
            flags: first_end_hdr | end_stream_flag,
            stream_id: sid,
            payload: block[..split].to_vec(),
        };
        stream.write_all(&first_frame.encode())?;

        let mut pos = split;
        while pos < block.len() {
            let next_end = (pos + MAX_H2_FRAME_SIZE).min(block.len());
            let is_last = next_end == block.len();
            let cont = H2Frame {
                frame_type: FRAME_CONTINUATION,
                flags: if is_last { FLAG_END_HEADERS } else { 0 },
                stream_id: sid,
                payload: block[pos..next_end].to_vec(),
            };
            stream.write_all(&cont.encode())?;
            pos = next_end;
        }

        if let Some(body) = &req.body
            && !body.is_empty()
        {
            let mut bpos = 0usize;
            while bpos < body.len() {
                let bend = (bpos + MAX_H2_FRAME_SIZE).min(body.len());
                let is_last = bend == body.len();
                let df = H2Frame {
                    frame_type: FRAME_DATA,
                    flags: if is_last { FLAG_END_STREAM } else { 0 },
                    stream_id: sid,
                    payload: body[bpos..bend].to_vec(),
                };
                stream.write_all(&df.encode())?;
                bpos = bend;
            }
        }
    }
    stream.flush()?;

    // 2. Yanıt çerçevelerini oku ve stream_id'ye göre birleştir
    let mut dec = HpackTable::default();
    let mut expected_cont_stream: Option<u32> = None;
    let mut total_body_progress = 0usize;

    loop {
        if streams.values().all(|s| s.finished || s.reset) {
            break;
        }
        let frame = match H2Frame::read_from(stream) {
            Ok(f) => f,
            Err(e) => {
                // Bağlantı kapandıysa mevcut tamamlanmamış akışları kontrol et
                if streams.values().all(|s| s.status_code.is_some() || s.reset) {
                    break;
                }
                return Err(e);
            }
        };

        if let Some(exp_sid) = expected_cont_stream
            && (frame.frame_type != FRAME_CONTINUATION || frame.stream_id != exp_sid)
        {
            return Err(NetError::InvalidResponse);
        }

        match frame.frame_type {
            FRAME_SETTINGS => {
                if (frame.flags & FLAG_ACK) == 0 {
                    // Sunucu SETTINGS içinden MAX_HEADER_LIST veya HEADER_TABLE_SIZE okuyabiliriz
                    for chunk in frame.payload.as_chunks::<6>().0 {
                        let id = u16::from_be_bytes([chunk[0], chunk[1]]);
                        let val = u32::from_be_bytes([chunk[2], chunk[3], chunk[4], chunk[5]]);
                        if id == 1 {
                            let _ = enc.set_max_size((val as usize).min(DEFAULT_HPACK_TABLE_SIZE));
                        }
                    }
                    stream.write_all(&H2Frame::settings_ack().encode())?;
                    stream.flush()?;
                }
            }
            FRAME_PING => {
                if (frame.flags & FLAG_ACK) == 0 {
                    stream.write_all(&H2Frame::ping_ack(&frame.payload).encode())?;
                    stream.flush()?;
                }
            }
            FRAME_WINDOW_UPDATE | FRAME_PRIORITY | FRAME_PUSH_PROMISE => {}
            FRAME_GOAWAY => {
                let last_sid = if frame.payload.len() >= 4 {
                    u32::from_be_bytes([
                        frame.payload[0] & 0x7f,
                        frame.payload[1],
                        frame.payload[2],
                        frame.payload[3],
                    ])
                } else {
                    0
                };
                for (&sid, acc) in &mut streams {
                    if sid > last_sid && !acc.finished {
                        acc.reset = true;
                    }
                }
                if streams.values().all(|s| s.finished || s.reset) {
                    break;
                }
            }
            FRAME_RST_STREAM => {
                if let Some(acc) = streams.get_mut(&frame.stream_id) {
                    acc.reset = true;
                    acc.finished = true;
                }
            }
            FRAME_HEADERS => {
                let end_hdr = (frame.flags & FLAG_END_HEADERS) != 0;
                let end_stream = (frame.flags & FLAG_END_STREAM) != 0;
                let block = strip_header_padding(&frame)?;
                if let Some(acc) = streams.get_mut(&frame.stream_id) {
                    acc.header_block.extend_from_slice(block);
                    if end_hdr {
                        acc.end_headers = true;
                        expected_cont_stream = None;
                        let parsed = dec.decode_headers(&acc.header_block)?;
                        acc.header_block.clear();
                        let mut status = None;
                        for (k, v) in &parsed {
                            if k == ":status" {
                                status = v.parse::<u16>().ok();
                            }
                        }
                        if let Some(st) = status
                            && (100..200).contains(&st)
                        {
                            // 1xx bilgilendirme başlıklarını yut, gerçek yanıt başlığını bekle
                            acc.headers_decoded.clear();
                        } else {
                            acc.status_code = status;
                            acc.headers_decoded.extend(parsed);
                            if end_stream {
                                acc.finished = true;
                            }
                        }
                    } else {
                        expected_cont_stream = Some(frame.stream_id);
                    }
                }
            }
            FRAME_CONTINUATION => {
                let end_hdr = (frame.flags & FLAG_END_HEADERS) != 0;
                if let Some(acc) = streams.get_mut(&frame.stream_id) {
                    acc.header_block.extend_from_slice(&frame.payload);
                    if end_hdr {
                        acc.end_headers = true;
                        expected_cont_stream = None;
                        let parsed = dec.decode_headers(&acc.header_block)?;
                        acc.header_block.clear();
                        for (k, v) in &parsed {
                            if k == ":status" {
                                acc.status_code = v.parse::<u16>().ok();
                            }
                        }
                        acc.headers_decoded.extend(parsed);
                    }
                }
            }
            FRAME_DATA => {
                let end_stream = (frame.flags & FLAG_END_STREAM) != 0;
                let data = strip_data_padding(&frame)?;
                let data_len = data.len() as u32;
                if let Some(acc) = streams.get_mut(&frame.stream_id) {
                    if acc.body.len() + data.len() > MAX_H2_BODY_BYTES {
                        return Err(NetError::InvalidResponse);
                    }
                    acc.body.extend_from_slice(data);
                    if end_stream {
                        acc.finished = true;
                    }
                }
                if data_len > 0 && !streams.values().all(|s| s.finished || s.reset) {
                    total_body_progress += data_len as usize;
                    if let Some(cb) = on_progress {
                        cb(total_body_progress, None);
                    }
                    stream.write_all(&H2Frame::window_update(0, data_len).encode())?;
                    if !end_stream {
                        stream.write_all(&H2Frame::window_update(frame.stream_id, data_len).encode())?;
                    }
                    stream.flush()?;
                } else if data_len > 0
                    && let Some(cb) = on_progress
                {
                    total_body_progress += data_len as usize;
                    cb(total_body_progress, None);
                }
            }
            _ => {}
        }
    }

    let mut out = Vec::with_capacity(order.len());
    for sid in order {
        if let Some(acc) = streams.remove(&sid) {
            out.push(finish_stream_response(acc));
        } else {
            out.push(Err(NetError::InvalidResponse));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn test_hpack_huffman_kraft_ve_rfc7541_ornekleri() {
        // 1. Prefix-free Kraft eşitsizliği korunmalı ve ASCII sembolleri 0..=127 tam doğrulanmalı:
        let kraft: u64 = HPACK_HUFFMAN_LENS
            .iter()
            .map(|&len| 1u64 << (30 - len as u64))
            .sum();
        assert!(kraft <= (1u64 << 30));

        // 2. Tüm 256 bayt değeri (0..=255) kayıpsız Huffman encode -> decode turunu geçmeli:
        let all_bytes: Vec<u8> = (0u8..=255).collect();
        let all_enc = hpack_huffman_encode(&all_bytes);
        assert_eq!(hpack_huffman_decode(&all_enc).unwrap(), all_bytes);

        // 3. RFC 7541 Ek C.4.1 / C.4.2 resmi test vektörleri:
        // "www.example.com" -> f1 e3 c2 e5 f2 3a 6b a0 ab 90 f4 ff
        let enc_host = hpack_huffman_encode(b"www.example.com");
        assert_eq!(
            enc_host,
            vec![0xf1, 0xe3, 0xc2, 0xe5, 0xf2, 0x3a, 0x6b, 0xa0, 0xab, 0x90, 0xf4, 0xff]
        );
        assert_eq!(
            hpack_huffman_decode(&enc_host).unwrap(),
            b"www.example.com"
        );

        // "no-cache" -> a8 eb 10 64 9c bf
        let enc_nc = hpack_huffman_encode(b"no-cache");
        assert_eq!(enc_nc, vec![0xa8, 0xeb, 0x10, 0x64, 0x9c, 0xbf]);
        assert_eq!(hpack_huffman_decode(&enc_nc).unwrap(), b"no-cache");

        // "custom-key" -> 25 a8 49 e9 5b a9 7d 7f
        let enc_ck = hpack_huffman_encode(b"custom-key");
        assert_eq!(
            enc_ck,
            vec![0x25, 0xa8, 0x49, 0xe9, 0x5b, 0xa9, 0x7d, 0x7f]
        );
        assert_eq!(hpack_huffman_decode(&enc_ck).unwrap(), b"custom-key");

        // "custom-value" -> 25 a8 49 e9 5b b8 e8 b4 bf
        let enc_cv = hpack_huffman_encode(b"custom-value");
        assert_eq!(
            enc_cv,
            vec![0x25, 0xa8, 0x49, 0xe9, 0x5b, 0xb8, 0xe8, 0xb4, 0xbf]
        );
        assert_eq!(hpack_huffman_decode(&enc_cv).unwrap(), b"custom-value");
    }

    #[test]
    fn test_hpack_dinamik_tablo_ve_encode_decode_roundtrip() {
        let mut enc = HpackTable::default();
        let mut dec = HpackTable::default();

        let blk1 = enc.encode_headers(&[
            (":method", "GET"),
            (":path", "/index.html"),
            (":scheme", "https"),
            (":authority", "anka.local"),
            ("custom-header", "merhaba-h2"),
        ]);
        let h1 = dec.decode_headers(&blk1).unwrap();
        assert!(h1.contains(&(String::from(":authority"), String::from("anka.local"))));
        assert!(h1.contains(&(String::from("custom-header"), String::from("merhaba-h2"))));

        // İkinci blokta `:authority` ve `custom-header` artık dinamik tablodan Indexed (tek bayt!) gelmeli:
        let blk2 = enc.encode_headers(&[
            (":method", "GET"),
            (":path", "/app.js"),
            (":scheme", "https"),
            (":authority", "anka.local"),
            ("custom-header", "merhaba-h2"),
        ]);
        assert!(blk2.len() < blk1.len());
        let h2 = dec.decode_headers(&blk2).unwrap();
        assert_eq!(h2[3], (":authority".to_string(), "anka.local".to_string()));
        assert_eq!(h2[4], ("custom-header".to_string(), "merhaba-h2".to_string()));
    }

    #[test]
    fn test_http2_coklu_akis_multiplexing_ve_ping_ack() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let srv = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut preface = [0u8; 24];
            sock.read_exact(&mut preface).unwrap();
            assert_eq!(&preface, H2_PREFACE);

            // Sunucu SETTINGS + PING gönderir
            sock.write_all(&H2Frame::settings_client_initial().encode())
                .unwrap();
            let ping = H2Frame {
                frame_type: FRAME_PING,
                flags: 0,
                stream_id: 0,
                payload: b"ANKAPING".to_vec(),
            };
            sock.write_all(&ping.encode()).unwrap();

            let mut srv_dec = HpackTable::default();
            let mut srv_enc = HpackTable::default();
            let mut saw_paths: Vec<(u32, String)> = Vec::new();
            let mut saw_ping_ack = false;

            while saw_paths.len() < 2 || !saw_ping_ack {
                let f = H2Frame::read_from(&mut sock).unwrap();
                match f.frame_type {
                    FRAME_SETTINGS if (f.flags & FLAG_ACK) == 0 => {
                        sock.write_all(&H2Frame::settings_ack().encode()).unwrap();
                    }
                    FRAME_PING if (f.flags & FLAG_ACK) != 0 => {
                        assert_eq!(&f.payload, b"ANKAPING");
                        saw_ping_ack = true;
                    }
                    FRAME_HEADERS => {
                        let hs = srv_dec.decode_headers(&f.payload).unwrap();
                        let path = hs
                            .iter()
                            .find(|(k, _)| k == ":path")
                            .map(|(_, v)| v.clone())
                            .unwrap();
                        saw_paths.push((f.stream_id, path));
                        if saw_paths.len() == 2 {
                            // Ters sırada (stream 3 DATA önce, sonra stream 1) interleaved yanıt dön!
                            let h3 = srv_enc.encode_headers(&[
                                (":status", "200"),
                                ("content-type", "text/css"),
                            ]);
                            let h1 = srv_enc.encode_headers(&[
                                (":status", "200"),
                                ("content-type", "text/html"),
                            ]);
                            sock.write_all(
                                &H2Frame {
                                    frame_type: FRAME_HEADERS,
                                    flags: FLAG_END_HEADERS,
                                    stream_id: 3,
                                    payload: h3,
                                }
                                .encode(),
                            )
                            .unwrap();
                            sock.write_all(
                                &H2Frame {
                                    frame_type: FRAME_HEADERS,
                                    flags: FLAG_END_HEADERS,
                                    stream_id: 1,
                                    payload: h1,
                                }
                                .encode(),
                            )
                            .unwrap();
                            sock.write_all(
                                &H2Frame {
                                    frame_type: FRAME_DATA,
                                    flags: FLAG_END_STREAM,
                                    stream_id: 3,
                                    payload: b"body{color:blue}".to_vec(),
                                }
                                .encode(),
                            )
                            .unwrap();
                            sock.write_all(
                                &H2Frame {
                                    frame_type: FRAME_DATA,
                                    flags: FLAG_END_STREAM,
                                    stream_id: 1,
                                    payload: b"<h1>Anka H2</h1>".to_vec(),
                                }
                                .encode(),
                            )
                            .unwrap();
                            sock.flush().unwrap();
                        }
                    }
                    _ => {}
                }
            }
        });

        let mut client_sock = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let reqs = vec![
            H2Request {
                method: "GET".to_string(),
                scheme: "http".to_string(),
                authority: format!("127.0.0.1:{port}"),
                path: "/".to_string(),
                headers: Vec::new(),
                body: None,
            },
            H2Request {
                method: "GET".to_string(),
                scheme: "http".to_string(),
                authority: format!("127.0.0.1:{port}"),
                path: "/stil.css".to_string(),
                headers: Vec::new(),
                body: None,
            },
        ];
        let res = send_h2_requests(&mut client_sock, &reqs, None).unwrap();
        assert_eq!(res.len(), 2);
        let r0 = res[0].as_ref().unwrap();
        let r1 = res[1].as_ref().unwrap();
        assert_eq!(r0.status_code, 200);
        assert_eq!(r0.body, "<h1>Anka H2</h1>");
        assert_eq!(r0.get_header("X-Anka-Transport"), Some("HTTP/2"));
        assert_eq!(r1.body, "body{color:blue}");
        assert_eq!(r1.get_header("content-type"), Some("text/css"));
        srv.join().unwrap();
    }
}
