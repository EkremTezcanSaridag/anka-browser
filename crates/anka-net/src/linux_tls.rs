// Anka Browser - Sıfır Bağımlılıklı Yerel Linux HTTPS / TLS 1.3 İstemcisi (OpenSSL + dlopen)
// Derleme sırasında `libssl-dev` paketi gerektirmez! Çalışma zamanında sistemde zaten yüklü
// bulunan `libssl.so.3` (veya `libssl.so.1.1` / `libssl.so`) kütüphanesini `dlopen` + `dlsym`
// ile dinamik olarak yükler. Tüm Linux dağıtımlarında ve GitHub Actions CI'da sıfır sorunla çalışır.

#![cfg(not(windows))]

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_long, c_uint, c_void};
use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::os::fd::AsRawFd;
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anka_url::Url;

use crate::{DownloadOutcome, HttpResponse, NetError, parse_http_response_bytes};

// OpenSSL'in C dilindeki opak işaretçi tipleri:
type SslMethod = c_void;
type SslCtx = c_void;
type Ssl = c_void;

// OpenSSL SNI (Server Name Indication) sabitleri:
const SSL_CTRL_SET_TLSEXT_HOSTNAME: c_int = 55;
const TLSEXT_NAMETYPE_HOST_NAME: c_long = 0;

// OpenSSL SSL_get_error sabitleri:
const SSL_ERROR_WANT_READ: c_int = 2;
const SSL_ERROR_WANT_WRITE: c_int = 3;
const SSL_ERROR_ZERO_RETURN: c_int = 6;

// POSIX dinamik kütüphane yükleme sabitleri (`dlfcn.h`):
const RTLD_NOW: c_int = 2;

// Linux/Unix'in standart dinamik bağlayıcı (`libc` / `libdl`) fonksiyonları — her sistemde yerleşiktir!
unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

/// Çalışma zamanında `libssl.so` içinden yüklenen OpenSSL C fonksiyon işaretçileri tablosu:
pub(crate) struct OpenSslApi {
    tls_client_method: unsafe extern "C" fn() -> *const SslMethod,
    ssl_ctx_new: unsafe extern "C" fn(*const SslMethod) -> *mut SslCtx,
    ssl_ctx_free: unsafe extern "C" fn(*mut SslCtx),
    ssl_new: unsafe extern "C" fn(*mut SslCtx) -> *mut Ssl,
    ssl_free: unsafe extern "C" fn(*mut Ssl),
    ssl_set_fd: unsafe extern "C" fn(*mut Ssl, c_int) -> c_int,
    ssl_ctrl: unsafe extern "C" fn(*mut Ssl, c_int, c_long, *mut c_void) -> c_long,
    ssl_connect: unsafe extern "C" fn(*mut Ssl) -> c_int,
    ssl_write: unsafe extern "C" fn(*mut Ssl, *const c_void, c_int) -> c_int,
    ssl_read: unsafe extern "C" fn(*mut Ssl, *mut c_void, c_int) -> c_int,
    ssl_shutdown: unsafe extern "C" fn(*mut Ssl) -> c_int,
    ssl_get_error: Option<unsafe extern "C" fn(*const Ssl, c_int) -> c_int>,
    ssl_ctx_set_alpn_protos: Option<unsafe extern "C" fn(*mut SslCtx, *const u8, c_uint) -> c_int>,
    ssl_get0_alpn_selected: Option<unsafe extern "C" fn(*const Ssl, *mut *const u8, *mut c_uint)>,
}

unsafe impl Send for OpenSslApi {}
unsafe impl Sync for OpenSslApi {}

static OPENSSL_API: OnceLock<Option<OpenSslApi>> = OnceLock::new();

unsafe fn load_sym<T>(handle: *mut c_void, name: &CStr) -> Option<T> {
    let ptr = unsafe { dlsym(handle, name.as_ptr()) };
    if ptr.is_null() {
        None
    } else {
        Some(unsafe { std::mem::transmute_copy(&ptr) })
    }
}

fn openssl_api() -> Option<&'static OpenSslApi> {
    OPENSSL_API
        .get_or_init(|| unsafe {
            // Farklı Linux dağıtımlarındaki OpenSSL sürüm adlarını sırayla dene:
            let candidates: &[&CStr] = &[c"libssl.so.3", c"libssl.so.1.1", c"libssl.so"];
            let mut handle = std::ptr::null_mut();
            for name in candidates {
                handle = dlopen(name.as_ptr(), RTLD_NOW);
                if !handle.is_null() {
                    break;
                }
            }
            if handle.is_null() {
                return None;
            }

            Some(OpenSslApi {
                tls_client_method: load_sym(handle, c"TLS_client_method")?,
                ssl_ctx_new: load_sym(handle, c"SSL_CTX_new")?,
                ssl_ctx_free: load_sym(handle, c"SSL_CTX_free")?,
                ssl_new: load_sym(handle, c"SSL_new")?,
                ssl_free: load_sym(handle, c"SSL_free")?,
                ssl_set_fd: load_sym(handle, c"SSL_set_fd")?,
                ssl_ctrl: load_sym(handle, c"SSL_ctrl")?,
                ssl_connect: load_sym(handle, c"SSL_connect")?,
                ssl_write: load_sym(handle, c"SSL_write")?,
                ssl_read: load_sym(handle, c"SSL_read")?,
                ssl_shutdown: load_sym(handle, c"SSL_shutdown")?,
                ssl_get_error: load_sym(handle, c"SSL_get_error"),
                ssl_ctx_set_alpn_protos: load_sym(handle, c"SSL_CTX_set_alpn_protos"),
                ssl_get0_alpn_selected: load_sym(handle, c"SSL_get0_alpn_selected"),
            })
        })
        .as_ref()
}

/// BELLEK GÜVENLİĞİ (RAII Guard):
/// OpenSSL `SSL`, `SSL_CTX` ve bunlara bağlı `TcpStream`'i yaşam süresi boyunca güvenle tutar;
/// `Connection: keep-alive` havuzunda, HTTP/2 akışlarında veya WebSocket/SSE'de yeniden kullanılır.
pub(crate) struct TlsIoStream {
    api: &'static OpenSslApi,
    stream: TcpStream,
    ssl: *mut Ssl,
    ctx: *mut SslCtx,
    negotiated_h2: bool,
}

// SAFETY: `TlsIoStream` yalnızca tek bir iş parçacığının elinde veya `Mutex` altında taşınır;
// OpenSSL `SSL` ve `SSL_CTX` asla eşzamanlı iki iş parçacığında kullanılmaz.
unsafe impl Send for TlsIoStream {}

impl TlsIoStream {
    pub(crate) fn read_nonblocking_slice(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let n = unsafe {
            (self.api.ssl_read)(
                self.ssl,
                buf.as_mut_ptr().cast::<c_void>(),
                buf.len().min(c_int::MAX as usize) as c_int,
            )
        };
        if n > 0 {
            return Ok(n as usize);
        }
        let err_code = self
            .api
            .ssl_get_error
            .map(|f| unsafe { f(self.ssl, n) })
            .unwrap_or(0);
        if err_code == SSL_ERROR_ZERO_RETURN {
            return Ok(0);
        }
        if matches!(err_code, SSL_ERROR_WANT_READ | SSL_ERROR_WANT_WRITE) {
            return Err(std::io::Error::new(
                ErrorKind::WouldBlock,
                "OpenSSL want read/write",
            ));
        }
        let os_err = std::io::Error::last_os_error();
        if matches!(
            os_err.kind(),
            ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
        ) {
            return Err(os_err);
        }
        if n == 0 {
            Ok(0)
        } else {
            Err(std::io::Error::new(ErrorKind::UnexpectedEof, "TLS closed"))
        }
    }
}

impl Read for TlsIoStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.read_nonblocking_slice(buf)
    }
}

impl Write for TlsIoStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let n = unsafe {
            (self.api.ssl_write)(
                self.ssl,
                buf.as_ptr().cast::<c_void>(),
                buf.len().min(c_int::MAX as usize) as c_int,
            )
        };
        if n > 0 {
            Ok(n as usize)
        } else {
            Err(std::io::Error::new(
                ErrorKind::BrokenPipe,
                "OpenSSL write failed",
            ))
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.stream.flush()
    }
}

impl Drop for TlsIoStream {
    fn drop(&mut self) {
        unsafe {
            if !self.ssl.is_null() {
                (self.api.ssl_shutdown)(self.ssl);
                (self.api.ssl_free)(self.ssl);
            }
            if !self.ctx.is_null() {
                (self.api.ssl_ctx_free)(self.ctx);
            }
        }
    }
}

const TLS_POOL_TTL: Duration = Duration::from_secs(20);
type TlsPoolMap = HashMap<(String, u16), Vec<(Instant, TlsIoStream)>>;
type H2PoolMap = HashMap<(String, u16), Vec<(Instant, crate::http2::H2Session<TlsIoStream>)>>;
static TLS_POOL: OnceLock<Mutex<TlsPoolMap>> = OnceLock::new();
static H2_POOL: OnceLock<Mutex<H2PoolMap>> = OnceLock::new();

fn take_pooled_h2(host: &str, port: u16) -> Option<crate::http2::H2Session<TlsIoStream>> {
    let pool = H2_POOL.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = pool.lock().ok()?;
    let now = Instant::now();
    let list = guard.get_mut(&(host.to_string(), port))?;
    while let Some((ts, session)) = list.pop() {
        if now.duration_since(ts) <= TLS_POOL_TTL
            && session.is_usable()
            && crate::is_tcp_alive(&session.stream_ref().stream)
        {
            crate::record_h2_pool_hit();
            return Some(session);
        }
    }
    None
}

fn put_pooled_h2(host: &str, port: u16, session: crate::http2::H2Session<TlsIoStream>) {
    if !session.is_usable() {
        return;
    }
    let pool = H2_POOL.get_or_init(|| Mutex::new(HashMap::new()));
    let Ok(mut guard) = pool.lock() else {
        return;
    };
    let now = Instant::now();
    guard.retain(|_, v| {
        v.retain(|(ts, s)| now.duration_since(*ts) <= TLS_POOL_TTL && s.is_usable());
        !v.is_empty()
    });
    if guard.len() >= 16 {
        return;
    }
    let list = guard.entry((host.to_string(), port)).or_default();
    if list.len() < 2 {
        list.push((now, session));
    }
}

fn take_pooled_tls(host: &str, port: u16) -> Option<TlsIoStream> {
    let pool = TLS_POOL.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = pool.lock().ok()?;
    let now = Instant::now();
    let list = guard.get_mut(&(host.to_string(), port))?;
    while let Some((ts, conn)) = list.pop() {
        if now.duration_since(ts) <= TLS_POOL_TTL && crate::is_tcp_alive(&conn.stream) {
            return Some(conn);
        }
    }
    None
}

fn put_pooled_tls(host: &str, port: u16, conn: TlsIoStream) {
    if conn.negotiated_h2 {
        return;
    }
    let pool = TLS_POOL.get_or_init(|| Mutex::new(HashMap::new()));
    let Ok(mut guard) = pool.lock() else {
        return;
    };
    let now = Instant::now();
    guard.retain(|_, v| {
        v.retain(|(ts, _)| now.duration_since(*ts) <= TLS_POOL_TTL);
        !v.is_empty()
    });
    if guard.len() >= 16 {
        return;
    }
    let list = guard.entry((host.to_string(), port)).or_default();
    if list.len() < 4 {
        list.push((now, conn));
    }
}

fn open_fresh_tls_with_alpn(
    host: &str,
    port: u16,
    read_timeout: Option<Duration>,
    offer_h2: bool,
) -> Result<TlsIoStream, NetError> {
    let api = openssl_api().ok_or(NetError::InvalidResponse)?;
    let rt = read_timeout.unwrap_or_else(|| Duration::from_secs(10));
    let ct = Duration::from_secs(if read_timeout.is_some() { 3 } else { 5 });
    let stream = crate::connect_tcp_with_timeouts(host, port, ct, rt)?;
    let c_host = CString::new(host).map_err(|_| NetError::InvalidResponse)?;

    unsafe {
        let tls_method = (api.tls_client_method)();
        if tls_method.is_null() {
            return Err(NetError::InvalidResponse);
        }
        let ctx = (api.ssl_ctx_new)(tls_method);
        if ctx.is_null() {
            return Err(NetError::InvalidResponse);
        }
        if let Some(set_alpn) = api.ssl_ctx_set_alpn_protos {
            let protos: &[u8] = if offer_h2 {
                b"\x02h2\x08http/1.1"
            } else {
                b"\x08http/1.1"
            };
            let _ = set_alpn(ctx, protos.as_ptr(), protos.len() as c_uint);
        }
        let ssl = (api.ssl_new)(ctx);
        if ssl.is_null() {
            (api.ssl_ctx_free)(ctx);
            return Err(NetError::InvalidResponse);
        }
        let mut conn = TlsIoStream {
            api,
            stream,
            ssl,
            ctx,
            negotiated_h2: false,
        };
        if (api.ssl_set_fd)(conn.ssl, conn.stream.as_raw_fd()) != 1 {
            return Err(NetError::InvalidResponse);
        }
        let sni_ok = (api.ssl_ctrl)(
            conn.ssl,
            SSL_CTRL_SET_TLSEXT_HOSTNAME,
            TLSEXT_NAMETYPE_HOST_NAME,
            c_host.as_ptr() as *mut c_char as *mut c_void,
        );
        if sni_ok == 0 || (api.ssl_connect)(conn.ssl) != 1 {
            return Err(NetError::InvalidResponse);
        }
        if let Some(get_alpn) = api.ssl_get0_alpn_selected {
            let mut sel_ptr: *const u8 = std::ptr::null();
            let mut sel_len: c_uint = 0;
            get_alpn(conn.ssl, &mut sel_ptr, &mut sel_len);
            if !sel_ptr.is_null() && sel_len > 0 {
                let sel = std::slice::from_raw_parts(sel_ptr, sel_len as usize);
                if sel == b"h2" {
                    conn.negotiated_h2 = true;
                }
            }
        }
        Ok(conn)
    }
}

pub(crate) fn open_tls_stream_http11(
    host: &str,
    port: u16,
    connect_read_timeout: Option<Duration>,
) -> Result<TlsIoStream, NetError> {
    let conn = open_fresh_tls_with_alpn(host, port, connect_read_timeout, false)?;
    let _ = conn.stream.set_read_timeout(Some(Duration::from_millis(80)));
    Ok(conn)
}

fn exchange_tls_once(
    conn: &TlsIoStream,
    req_bytes: &[u8],
    on_progress: Option<&dyn Fn(usize, Option<usize>)>,
    cancel: Option<&AtomicBool>,
    read_timeout: Option<Duration>,
) -> Result<(Vec<u8>, bool), NetError> {
    let effective_rt = read_timeout.unwrap_or_else(|| Duration::from_secs(10));
    if cancel.is_some() {
        let _ = conn.stream.set_read_timeout(Some(Duration::from_millis(40)));
    } else if read_timeout.is_some() {
        let _ = conn.stream.set_read_timeout(Some(effective_rt));
    }
    unsafe {
        let mut total_written = 0;
        while total_written < req_bytes.len() {
            let remaining = &req_bytes[total_written..];
            let written = (conn.api.ssl_write)(
                conn.ssl,
                remaining.as_ptr().cast::<c_void>(),
                remaining.len() as c_int,
            );
            if written <= 0 {
                return Err(NetError::InvalidResponse);
            }
            total_written += written as usize;
        }

        let mut raw_bytes = Vec::new();
        let mut buf = [0u8; 8192];
        let mut last_activity = Instant::now();
        loop {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Ok((raw_bytes, true));
            }
            let n = (conn.api.ssl_read)(
                conn.ssl,
                buf.as_mut_ptr().cast::<c_void>(),
                buf.len() as c_int,
            );
            if n <= 0 {
                if cancel.is_some()
                    && matches!(
                        std::io::Error::last_os_error().kind(),
                        std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::Interrupted
                    )
                    && last_activity.elapsed() < effective_rt
                {
                    continue;
                }
                break;
            }
            last_activity = Instant::now();
            crate::record_bytes_and_throttle(n as usize);
            raw_bytes.extend_from_slice(&buf[..n as usize]);
            if let Some(cb) = on_progress {
                let (got, tot) = crate::extract_body_progress(&raw_bytes);
                if got > 0 || tot.is_some() {
                    cb(got, tot);
                }
            }
            if crate::is_http_response_complete(&raw_bytes) {
                break;
            }
        }
        Ok((raw_bytes, false))
    }
}

pub fn request_https_once_with_control(
    url: &Url,
    method: &str,
    cookie_header: Option<&str>,
    post_body: Option<&str>,
    extra_headers: &[(&str, &str)],
    on_progress: Option<&dyn Fn(usize, Option<usize>)>,
    cancel: Option<&AtomicBool>,
) -> Result<DownloadOutcome, NetError> {
    request_https_once_with_timeout(
        url,
        method,
        cookie_header,
        post_body,
        extra_headers,
        on_progress,
        cancel,
        None,
    )
}

fn to_h2_request(
    url: &Url,
    method: &str,
    cookie_header: Option<&str>,
    post_body: Option<&str>,
    extra_headers: &[(&str, &str)],
) -> crate::http2::H2Request {
    let path = match &url.query {
        Some(q) => format!("{}?{}", url.path, q),
        None => url.path.clone(),
    };
    let authority = match url.port {
        Some(p) if p != 443 => format!("{}:{p}", url.host),
        _ => url.host.clone(),
    };
    let mut hdrs: Vec<(String, String)> = Vec::new();
    hdrs.push((
        "accept".to_string(),
        "text/html,application/xhtml+xml,text/css,image/*,*/*".to_string(),
    ));
    if let Some(c) = cookie_header
        && !c.is_empty()
    {
        hdrs.push(("cookie".to_string(), c.to_string()));
    }
    for (k, v) in extra_headers {
        hdrs.push((k.to_ascii_lowercase(), (*v).to_string()));
    }
    if post_body.is_some()
        && !extra_headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("content-type"))
    {
        hdrs.push((
            "content-type".to_string(),
            "application/x-www-form-urlencoded".to_string(),
        ));
    }
    crate::http2::H2Request {
        method: method.to_ascii_uppercase(),
        scheme: "https".to_string(),
        authority,
        path,
        headers: hdrs,
        body: post_body.map(|s| s.as_bytes().to_vec()),
    }
}

pub(crate) type H2BatchItem<'a> = (&'a Url, Option<&'a str>, &'a [(&'a str, &'a str)]);

/// Aynı `https://host:port` hedefine giden birden fazla `GET` alt kaynağını ALPN `h2`
/// seçilirse tek TLS bağlantısı üzerinde HTTP/2 multiplexing ile indirir; `None` dönerse
/// standart HTTP/1.1 paralel yola düşülür.
pub(crate) fn try_fetch_same_origin_h2_batch(
    host: &str,
    port: u16,
    items: &[H2BatchItem<'_>],
    read_timeout: Option<Duration>,
) -> Option<Vec<Result<HttpResponse, NetError>>> {
    if items.len() < 2 {
        return None;
    }
    let h2_reqs: Vec<crate::http2::H2Request> = items
        .iter()
        .map(|(u, cookie, extra)| to_h2_request(u, "GET", *cookie, None, extra))
        .collect();

    if let Some(mut pooled_h2) = take_pooled_h2(host, port)
        && let Ok(outcomes) = pooled_h2.send_requests_detailed(&h2_reqs, None)
    {
        let has_retryable = outcomes
            .iter()
            .any(|o| matches!(o, crate::http2::H2StreamOutcome::RetryableGoaway));
        if pooled_h2.is_usable() {
            put_pooled_h2(host, port, pooled_h2);
        }
        if !has_retryable {
            return Some(
                outcomes
                    .into_iter()
                    .map(|o| match o {
                        crate::http2::H2StreamOutcome::Response(r) => Ok(r),
                        _ => Err(NetError::InvalidResponse),
                    })
                    .collect(),
            );
        }
    }

    let conn = open_fresh_tls_with_alpn(host, port, read_timeout, true).ok()?;
    if !conn.negotiated_h2 {
        put_pooled_tls(host, port, conn);
        return None;
    }
    let mut session = crate::http2::H2Session::new(conn).ok()?;
    let outcomes = session.send_requests_detailed(&h2_reqs, None).ok()?;
    if session.is_usable() {
        put_pooled_h2(host, port, session);
    }
    Some(
        outcomes
            .into_iter()
            .map(|o| match o {
                crate::http2::H2StreamOutcome::Response(r) => Ok(r),
                _ => Err(NetError::InvalidResponse),
            })
            .collect(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn request_https_once_with_timeout(
    url: &Url,
    method: &str,
    cookie_header: Option<&str>,
    post_body: Option<&str>,
    extra_headers: &[(&str, &str)],
    on_progress: Option<&dyn Fn(usize, Option<usize>)>,
    cancel: Option<&AtomicBool>,
    read_timeout: Option<Duration>,
) -> Result<DownloadOutcome, NetError> {
    let port = url.effective_port().ok_or(NetError::MissingPort)?;
    let allow_keep_alive = method.eq_ignore_ascii_case("GET") && cancel.is_none();

    if cancel.is_none()
        && let Some(mut pooled_h2) = take_pooled_h2(url.host.as_str(), port)
    {
        let h2_req = to_h2_request(url, method, cookie_header, post_body, extra_headers);
        if let Ok(mut outcomes) = pooled_h2.send_requests_detailed(&[h2_req], on_progress) {
            if pooled_h2.is_usable() {
                put_pooled_h2(url.host.as_str(), port, pooled_h2);
            }
            if let Some(crate::http2::H2StreamOutcome::Response(resp)) = outcomes.pop() {
                return Ok(DownloadOutcome::Complete(resp));
            }
        }
    }

    let req = crate::build_http_request_with_conn(
        method,
        url,
        cookie_header,
        post_body,
        true,
        extra_headers,
        allow_keep_alive,
    );

    if allow_keep_alive
        && let Some(conn) = take_pooled_tls(url.host.as_str(), port)
        && let Ok((raw_bytes, cancelled)) =
            exchange_tls_once(&conn, req.as_bytes(), on_progress, cancel, read_timeout)
    {
        if cancelled {
            return Ok(DownloadOutcome::Paused {
                partial_body: crate::extract_partial_body(&raw_bytes),
            });
        }
        if !raw_bytes.is_empty() && let Ok(resp) = parse_http_response_bytes(&raw_bytes) {
            if crate::should_keep_alive(&raw_bytes) {
                let _ = conn.stream.set_read_timeout(Some(Duration::from_secs(10)));
                put_pooled_tls(url.host.as_str(), port, conn);
            }
            return Ok(DownloadOutcome::Complete(resp));
        }
    }

    let conn = open_fresh_tls_with_alpn(url.host.as_str(), port, read_timeout, cancel.is_none())?;
    if conn.negotiated_h2 && cancel.is_none() {
        let h2_req = to_h2_request(url, method, cookie_header, post_body, extra_headers);
        let mut session = crate::http2::H2Session::new(conn)?;
        let mut outcomes = session.send_requests_detailed(&[h2_req], on_progress)?;
        if session.is_usable() {
            put_pooled_h2(url.host.as_str(), port, session);
        }
        return match outcomes.pop() {
            Some(crate::http2::H2StreamOutcome::Response(resp)) => Ok(DownloadOutcome::Complete(resp)),
            _ => Err(NetError::InvalidResponse),
        };
    }

    let (raw_bytes, cancelled) =
        exchange_tls_once(&conn, req.as_bytes(), on_progress, cancel, read_timeout)?;
    if cancelled {
        return Ok(DownloadOutcome::Paused {
            partial_body: crate::extract_partial_body(&raw_bytes),
        });
    }
    let resp = parse_http_response_bytes(&raw_bytes)?;
    if allow_keep_alive && crate::should_keep_alive(&raw_bytes) {
        let _ = conn.stream.set_read_timeout(Some(Duration::from_secs(10)));
        put_pooled_tls(url.host.as_str(), port, conn);
    }
    Ok(DownloadOutcome::Complete(resp))
}

/// Verilen `https://` adresine Linux'un yerleşik OpenSSL (`libssl.so`) motoru üzerinden
/// güvenli HTTP/1.1 `GET` veya `POST` isteği atar ve yanıtı `HttpResponse` olarak döndürür.
#[allow(dead_code)]
pub fn request_https_once_with_headers(
    url: &Url,
    method: &str,
    cookie_header: Option<&str>,
    post_body: Option<&str>,
    extra_headers: &[(&str, &str)],
) -> Result<HttpResponse, NetError> {
    request_https_once_with_progress(
        url,
        method,
        cookie_header,
        post_body,
        extra_headers,
        None,
    )
}

pub fn request_https_once_with_progress(
    url: &Url,
    method: &str,
    cookie_header: Option<&str>,
    post_body: Option<&str>,
    extra_headers: &[(&str, &str)],
    on_progress: Option<&dyn Fn(usize, Option<usize>)>,
) -> Result<HttpResponse, NetError> {
    match request_https_once_with_control(
        url,
        method,
        cookie_header,
        post_body,
        extra_headers,
        on_progress,
        None,
    )? {
        DownloadOutcome::Complete(resp) => Ok(resp),
        DownloadOutcome::Paused { .. } => Err(NetError::InvalidResponse),
    }
}
