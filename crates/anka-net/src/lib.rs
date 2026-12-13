// Anka Browser - Ağ Katmanı (HTTP ve TCP İstemcisi)

use std::collections::{HashMap, HashSet};
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// Bir önceki modülde yazdığımız Url paketini buraya çağırıyoruz.
// Böylece anka-net, anka-url'in parçaladığı adresleri anlayabilir.
use anka_url::Url;

pub mod brotli;
pub mod cookies;
pub mod csp;
mod gzip;
pub mod hsts;
pub mod http2;
pub mod shield;
pub mod sse;
pub mod websocket;

use cookies::CookieJar;

#[cfg(windows)]
mod winhttp_tls;

#[cfg(not(windows))]
mod linux_tls;

/// Tarayıcımız internete bağlanırken veya veri indirirken
/// karşılaşabileceği tüm olası hata durumlarının listesi:
#[derive(Debug)]
pub enum NetError {
    // 1. İşletim sistemi veya soket hatası:
    // İnternet kesilirse, sunucu kapalıysa veya kablo koparsa
    // Windows'un bize fırlattığı ham sistem hatasını (std::io::Error) burada saklarız.
    IoError(std::io::Error),

    // 2. Desteklenmeyen protokol hatası:
    // Kullanıcı "ftp://..." gibi henüz desteklemediğimiz
    // bir protokolle gelirse bu hatayı fırlatırız.
    UnsupportedScheme(String),

    // 3. Port numarası bulunamadı hatası:
    // Adreste port yazmıyorsa ve varsayılan bir port da tespit edilemediyse.
    MissingPort,

    // 4. Geçersiz web yanıtı hatası:
    // Sunucuya bağlandık ama sunucu bize HTTP standardına uymayan
    // anlamsız/bozuk baytlar gönderdiyse bu hatayı veririz.
    InvalidResponse,

    // 5. Sonsuz yönlendirme döngüsü koruması (5'ten fazla 301/302 gelirse dur!)
    TooManyRedirects,

    // 6. Anka Kalkan tarafından reklam veya izleyici olarak engellendi!
    BlockedByShield(String),
}



/// OTOMATİK TERCÜMAN (Type Conversion):
/// Windows işletim sistemi hata verdiğinde bize "std::io::Error" döner.
/// Bu küçük blok sayesinde Rust, işletim sisteminden gelen o hatayı
/// hiç bizi uğraştırmadan otomatik olarak bizim "NetError::IoError" kutumuza dönüştürür.
impl From<std::io::Error> for NetError {
    fn from(err: std::io::Error) -> Self {
        NetError::IoError(err)
    }
}

/// Sunucudan bize dönen HTTP yanıtını tutan veri paketi
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    // HTTP yanıtının durum kodu (örn: 200, 404, 500)
    pub status_code: u16,
    // Sunucunun gönderdiği başlıklar (örn: Content-Type, Content-Length)
    pub headers: Vec<(String, String)>,
    // Sunucunun gönderdiği HTML/CSS metni (UTF-8 görünümü)
    pub body: String,
    // Sunucunun gönderdiği bozulmamış ham baytlar (BMP, PNG, JPEG gibi görseller için!)
    pub raw_body: Vec<u8>,
}

impl HttpResponse {
    /// Zarfın (`self.headers`) içinde aradığımız başlığı (örn: "location") bulur.
    /// - `&self`: Bu `HttpResponse` paketinin kendi verilerine sadece okuma amaçlı bakar.
    /// - `name: &str`: Aradığımız başlığın adı (örn: `"location"`).
    /// - `-> Option<&str>`: Başlığı bulursa `Some("http://...")`, bulamazsa `None` (boş) döner.
    pub fn get_header(&self, name: &str) -> Option<&str> {
        // Zarfın içindeki her (Anahtar, Değer) çiftini sırayla tek tek gez:
        // Örn: 1. tur -> key = "Content-Type", value = "text/html"
        //      2. tur -> key = "Location",     value = "http://www.google.com/"
        for (key, value) in &self.headers {
            // `eq_ignore_ascii_case`: Büyük/küçük harf farkını yoksayarak karşılaştırır!
            // Yani "Location" == "location" veya "LOCATION" == "location" -> DOĞRU (true) verir.
            if key.eq_ignore_ascii_case(name) {
                // Aradığımız başlığı bulduk! Değerini (`Some(value)`) hemen döndür ve döngüden çık.
                return Some(value);
            }
        }
        // Tüm başlıkları gezdik ama aradığımız başlık zarfta yokmuş -> Boş (`None`) dön.
        None
    }
}

/// Verilen `Url` adresine bağlanır (`http`, `https` veya yerel `file://`) ve sunucu `301 / 302 / 303 / 307 / 308`
/// yönlendirme yanıtı dönerse `Location:` başlığını otomatik takip eder (en fazla 5 kez).
pub fn fetch(url: &Url) -> Result<HttpResponse, NetError> {
    fetch_request(url, "GET", None, None, None, false)
}

/// Anka Kalkan korumasıyla ağ isteği atar: `shield_enabled` açıksa bilinen reklam/izleyici
/// alan adlarına soket dahi açmadan `Err(NetError::BlockedByShield)` döndürür.
pub fn fetch_with_shield(url: &Url, shield_enabled: bool) -> Result<HttpResponse, NetError> {
    fetch_request(url, "GET", None, None, None, shield_enabled)
}

/// Tam donanımlı HTTP/HTTPS isteği (`GET` veya `POST`, `Cookie:` başlığı, `Set-Cookie` kaydetme
/// ve `Anka Kalkan` koruması dahil).
pub fn fetch_request(
    url: &Url,
    method: &str,
    post_body: Option<&str>,
    cookies: Option<&mut CookieJar>,
    cookie_override: Option<&str>,
    shield_enabled: bool,
) -> Result<HttpResponse, NetError> {
    fetch_request_with_headers(url, method, post_body, cookies, cookie_override, shield_enabled, &[])
}

/// Ek HTTP başlıkları (`If-None-Match`, `If-Modified-Since` vb.) ekleyerek HTTP/HTTPS isteği atar.
pub fn fetch_request_with_headers(
    url: &Url,
    method: &str,
    post_body: Option<&str>,
    cookies: Option<&mut CookieJar>,
    cookie_override: Option<&str>,
    shield_enabled: bool,
    extra_headers: &[(&str, &str)],
) -> Result<HttpResponse, NetError> {
    fetch_request_with_context(
        url,
        method,
        post_body,
        cookies,
        cookie_override,
        shield_enabled,
        extra_headers,
        None,
        true,
        None,
    )
}

/// Başlatıcı host (`SameSite`), gezinme/alt-kaynak bağlamı ve özel okuma zaman aşımıyla HTTP/HTTPS isteği atar.
#[allow(clippy::too_many_arguments)]
pub fn fetch_request_with_context(
    url: &Url,
    method: &str,
    post_body: Option<&str>,
    cookies: Option<&mut CookieJar>,
    cookie_override: Option<&str>,
    shield_enabled: bool,
    extra_headers: &[(&str, &str)],
    initiator_host: Option<&str>,
    is_top_level_nav: bool,
    read_timeout: Option<Duration>,
) -> Result<HttpResponse, NetError> {
    match fetch_request_with_control(
        url,
        method,
        post_body,
        cookies,
        cookie_override,
        shield_enabled,
        extra_headers,
        None,
        None,
        initiator_host,
        is_top_level_nav,
        read_timeout,
    )? {
        DownloadOutcome::Complete(resp) => Ok(resp),
        DownloadOutcome::Paused { .. } => Err(NetError::InvalidResponse),
    }
}

/// İndirme / kontrol destekli HTTP yanıt sonucu (`200`/`206` tamamlandı veya kullanıcı tarafından duraklatıldı).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadOutcome {
    Complete(HttpResponse),
    Paused { partial_body: Vec<u8> },
}

/// Akış sırasında indirme ilerlemesini (`(indirilen_bayt, Option<Content_Length>)`) raporlayarak HTTP/HTTPS isteği atar.
#[allow(clippy::too_many_arguments)]
pub fn fetch_request_with_progress(
    url: &Url,
    method: &str,
    post_body: Option<&str>,
    cookies: Option<&mut CookieJar>,
    cookie_override: Option<&str>,
    shield_enabled: bool,
    extra_headers: &[(&str, &str)],
    on_progress: Option<&dyn Fn(usize, Option<usize>)>,
) -> Result<HttpResponse, NetError> {
    match fetch_request_with_control(
        url,
        method,
        post_body,
        cookies,
        cookie_override,
        shield_enabled,
        extra_headers,
        on_progress,
        None,
        None,
        true,
        None,
    )? {
        DownloadOutcome::Complete(resp) => Ok(resp),
        DownloadOutcome::Paused { .. } => Err(NetError::InvalidResponse),
    }
}

/// Akış sırasında `Range: bytes=<resume_from>-` kaldığı yerden devam ettirme ve iptal/duraklatma bayrağı destekler.
#[allow(clippy::too_many_arguments)]
pub fn fetch_download_with_resume(
    url: &Url,
    cookies: Option<&mut CookieJar>,
    cookie_override: Option<&str>,
    shield_enabled: bool,
    resume_from: Option<usize>,
    on_progress: Option<&dyn Fn(usize, Option<usize>)>,
    cancel: Option<&AtomicBool>,
) -> Result<DownloadOutcome, NetError> {
    let range_val = resume_from.filter(|&off| off > 0).map(|off| format!("bytes={off}-"));
    let extra_headers: Vec<(&str, &str)> = match &range_val {
        Some(v) => vec![("Range", v.as_str())],
        None => Vec::new(),
    };
    fetch_request_with_control(
        url,
        "GET",
        None,
        cookies,
        cookie_override,
        shield_enabled,
        &extra_headers,
        on_progress,
        cancel,
        None,
        true,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn fetch_request_with_control(
    url: &Url,
    method: &str,
    post_body: Option<&str>,
    mut cookies: Option<&mut CookieJar>,
    cookie_override: Option<&str>,
    shield_enabled: bool,
    extra_headers: &[(&str, &str)],
    on_progress: Option<&dyn Fn(usize, Option<usize>)>,
    cancel: Option<&AtomicBool>,
    caller_initiator_host: Option<&str>,
    is_top_level_nav: bool,
    read_timeout: Option<Duration>,
) -> Result<DownloadOutcome, NetError> {
    if url.scheme == "file" {
        let resp = fetch_local_file(url)?;
        if let Some(cb) = on_progress {
            cb(resp.raw_body.len(), Some(resp.raw_body.len()));
        }
        return Ok(DownloadOutcome::Complete(resp));
    }

    const MAX_REDIRECTS: usize = 5;
    let mut current_url = url.clone();
    let mut current_method = method.to_uppercase();
    let mut current_body = post_body.map(str::to_string);
    // Worker modunda (cookies == None) yönlendirme zincirindeki Set-Cookie'leri kaybetmemek için
    // ara çerezleri geçici kavanozda ve yanıt başlıkları listesinde biriktiririz.
    let mut redirect_jar = cookies.is_none().then(cookies::CookieJar::new);
    let mut redirect_set_cookies: Vec<(String, String)> = Vec::new();

    let initial_site = url.host.clone();
    for hop_idx in 0..=MAX_REDIRECTS {
        if shield_enabled && shield::is_blocked_url(&current_url) {
            return Err(NetError::BlockedByShield(current_url.host));
        }

        let eff_initiator = if let Some(ci) = caller_initiator_host {
            if !cookies::is_same_site(&current_url.host, ci) {
                Some(ci)
            } else if hop_idx > 0 && !cookies::is_same_site(&current_url.host, &initial_site) {
                Some(initial_site.as_str())
            } else {
                None
            }
        } else if hop_idx > 0 && !cookies::is_same_site(&current_url.host, &initial_site) {
            Some(initial_site.as_str())
        } else {
            None
        };
        let cookie_header = cookies
            .as_deref()
            .and_then(|jar| {
                jar.cookie_header_for_context(
                    &current_url,
                    eff_initiator,
                    is_top_level_nav,
                    &current_method,
                )
            })
            .or_else(|| {
                let hop_cookies = redirect_jar.as_ref().and_then(|jar| {
                    jar.cookie_header_for_context(
                        &current_url,
                        eff_initiator,
                        is_top_level_nav,
                        &current_method,
                    )
                });
                match (cookie_override, hop_cookies) {
                    (Some(base), Some(hop)) if !base.is_empty() => Some(format!("{base}; {hop}")),
                    (Some(base), _) if !base.is_empty() => Some(base.to_string()),
                    (_, Some(hop)) => Some(hop),
                    _ => None,
                }
            });

        // Protokole göre tek bir HTTP/1.1 veya HTTPS/TLS 1.3 isteği at:
        let outcome = if current_url.scheme == "https" {
            #[cfg(windows)]
            {
                let resp = winhttp_tls::request_https_with_headers(
                    &current_url,
                    &current_method,
                    cookie_header.as_deref(),
                    current_body.as_deref(),
                    extra_headers,
                )?;
                if let Some(cb) = on_progress {
                    cb(resp.raw_body.len(), Some(resp.raw_body.len()));
                }
                if let Some(jar) = cookies.as_deref_mut() {
                    jar.store_from_headers(&current_url, &resp.headers);
                }
                return Ok(DownloadOutcome::Complete(resp));
            }
            #[cfg(not(windows))]
            {
                linux_tls::request_https_once_with_timeout(
                    &current_url,
                    &current_method,
                    cookie_header.as_deref(),
                    current_body.as_deref(),
                    extra_headers,
                    on_progress,
                    cancel,
                    read_timeout,
                )?
            }
        } else {
            fetch_once_with_control(
                &current_url,
                &current_method,
                cookie_header.as_deref(),
                current_body.as_deref(),
                extra_headers,
                on_progress,
                cancel,
                read_timeout,
            )?
        };

        let mut response = match outcome {
            DownloadOutcome::Complete(resp) => resp,
            paused @ DownloadOutcome::Paused { .. } => return Ok(paused),
        };

        if let Some(jar) = cookies.as_deref_mut() {
            jar.store_from_headers(&current_url, &response.headers);
        } else if let Some(jar) = redirect_jar.as_mut() {
            jar.store_from_headers(&current_url, &response.headers);
        }

        // Sunucu "Bu sayfa taşındı (301/302/303/307/308)" dediyse ve zarfta "Location" varsa:
        let is_redirect = matches!(response.status_code, 301 | 302 | 303 | 307 | 308);
        if is_redirect && let Some(location) = response.get_header("location") {
            for (k, v) in &response.headers {
                if k.eq_ignore_ascii_case("set-cookie") {
                    redirect_set_cookies.push((k.clone(), v.clone()));
                }
            }
            if matches!(response.status_code, 301..=303) && current_method == "POST" {
                current_method = "GET".to_string();
                current_body = None;
            }
            // Yeni adresi (kısa/bağıl bile olsa) `anka-url::Url::resolve` ile tam adrese çevir
            current_url = current_url
                .resolve(location)
                .map_err(|_| NetError::InvalidResponse)?;
            // Döngünün başına dönüp yeni adrese bağlan!
            continue;
        }

        if !redirect_set_cookies.is_empty() {
            redirect_set_cookies.extend(response.headers);
            response.headers = redirect_set_cookies;
        }

        // Yönlendirme yoksa (örn: 200 OK veya 404), cevabı doğrudan teslim et!
        return Ok(DownloadOutcome::Complete(response));
    }

    // 5 yönlendirmeyi aştıysak sonsuz döngüye girmemek için dur!
    Err(NetError::TooManyRedirects)
}

/// HTTP/1.1 istek metnine ek başlıklar (`If-None-Match`, `Range` vb.) ekleyerek kurar.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn build_http_request_with_headers(
    method: &str,
    url: &Url,
    cookie_header: Option<&str>,
    post_body: Option<&str>,
    accept_gzip: bool,
    extra_headers: &[(&str, &str)],
) -> String {
    build_http_request_with_conn(
        method,
        url,
        cookie_header,
        post_body,
        accept_gzip,
        extra_headers,
        false,
    )
}

pub(crate) fn build_http_request_with_conn(
    method: &str,
    url: &Url,
    cookie_header: Option<&str>,
    post_body: Option<&str>,
    accept_gzip: bool,
    extra_headers: &[(&str, &str)],
    keep_alive: bool,
) -> String {
    let request_path = match &url.query {
        Some(q) => format!("{}?{}", url.path, q),
        None => url.path.clone(),
    };
    let mut req = format!(
        "{} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: AnkaBrowser/0.7.0 (TelekEngine)\r\nAccept: text/html,application/xhtml+xml,text/css,image/*,*/*\r\n",
        method, request_path, url.host
    );
    if accept_gzip {
        if brotli::is_brotli_supported() {
            req.push_str("Accept-Encoding: gzip, deflate, br\r\n");
        } else {
            req.push_str("Accept-Encoding: gzip, deflate\r\n");
        }
    }
    if let Some(cookie) = cookie_header
        && !cookie.is_empty()
    {
        req.push_str(&format!("Cookie: {cookie}\r\n"));
    }
    for (k, v) in extra_headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if let Some(body) = post_body {
        if !extra_headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("content-type"))
        {
            req.push_str("Content-Type: application/x-www-form-urlencoded\r\n");
        }
        req.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    if keep_alive {
        req.push_str("Connection: keep-alive\r\n\r\n");
    } else {
        req.push_str("Connection: close\r\n\r\n");
    }
    if let Some(body) = post_body {
        req.push_str(body);
    }
    req
}

/// Yerel diskteki bir dosyayı (`file:///...`) okuyarak standart bir `HttpResponse` (200 OK)
/// paketine çevirir. Windows sürücü yollarını (`/C:/...` -> `C:/...`) da otomatik düzeltir.
fn fetch_local_file(url: &Url) -> Result<HttpResponse, NetError> {
    let mut path_str = url.path.replace("%20", " ");
    // Windows'ta `file:///C:/Users/...` -> başındaki tek `/` kaldırılır (`C:/Users/...`)
    let bytes_path = path_str.as_bytes();
    if bytes_path.len() >= 3
        && bytes_path[0] == b'/'
        && bytes_path[1].is_ascii_alphabetic()
        && bytes_path[2] == b':'
    {
        path_str.remove(0);
    }

    let raw_body = std::fs::read(&path_str)?;
    let body = String::from_utf8_lossy(&raw_body).into_owned();
    Ok(HttpResponse {
        status_code: 200,
        headers: vec![("X-Anka-Transport".to_string(), "FILE".to_string())],
        body,
        raw_body,
    })
}

const DNS_TTL: Duration = Duration::from_secs(60);
const POOL_IDLE_TTL: Duration = Duration::from_secs(20);

type DnsCacheMap = HashMap<(String, u16), (Instant, Vec<SocketAddr>)>;
type HttpPoolMap = HashMap<(String, u16), Vec<(Instant, TcpStream)>>;

static DNS_CACHE: OnceLock<Mutex<DnsCacheMap>> = OnceLock::new();
static HTTP_POOL: OnceLock<Mutex<HttpPoolMap>> = OnceLock::new();

static DOWNLOAD_THROTTLE_KBPS: AtomicU32 = AtomicU32::new(0);
static TEL_DNS_HITS: AtomicU64 = AtomicU64::new(0);
static TEL_DNS_MISSES: AtomicU64 = AtomicU64::new(0);
static TEL_DNS_PREFETCHED: AtomicU64 = AtomicU64::new(0);
static TEL_H2_POOL_HITS: AtomicU64 = AtomicU64::new(0);
static TEL_H2_GOAWAYS: AtomicU64 = AtomicU64::new(0);
static TEL_H2_RST_STREAMS: AtomicU64 = AtomicU64::new(0);
static TEL_WS_DEFLATE_CONNS: AtomicU64 = AtomicU64::new(0);
static TEL_BYTES_RECEIVED: AtomicU64 = AtomicU64::new(0);

/// Ağ katmanı canlı telemetri sayaçları (HTTP/2 havuzu, DNS önbelleği, WebSocket sıkıştırma).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NetworkTelemetry {
    pub dns_cache_hits: u64,
    pub dns_cache_misses: u64,
    pub dns_prefetched: u64,
    pub h2_pool_hits: u64,
    pub h2_goaways: u64,
    pub h2_rst_streams: u64,
    pub ws_deflate_connections: u64,
    pub bytes_received: u64,
    pub throttle_kbps: u32,
}

pub fn network_telemetry() -> NetworkTelemetry {
    NetworkTelemetry {
        dns_cache_hits: TEL_DNS_HITS.load(Ordering::Relaxed),
        dns_cache_misses: TEL_DNS_MISSES.load(Ordering::Relaxed),
        dns_prefetched: TEL_DNS_PREFETCHED.load(Ordering::Relaxed),
        h2_pool_hits: TEL_H2_POOL_HITS.load(Ordering::Relaxed),
        h2_goaways: TEL_H2_GOAWAYS.load(Ordering::Relaxed),
        h2_rst_streams: TEL_H2_RST_STREAMS.load(Ordering::Relaxed),
        ws_deflate_connections: TEL_WS_DEFLATE_CONNS.load(Ordering::Relaxed),
        bytes_received: TEL_BYTES_RECEIVED.load(Ordering::Relaxed),
        throttle_kbps: DOWNLOAD_THROTTLE_KBPS.load(Ordering::Relaxed),
    }
}

/// İndirme / akış hız sınırını KB/sn olarak ayarlar (`0` = sınırsız).
pub fn set_download_throttle_kbps(kbps: u32) {
    DOWNLOAD_THROTTLE_KBPS.store(kbps, Ordering::Relaxed);
}

pub fn download_throttle_kbps() -> u32 {
    DOWNLOAD_THROTTLE_KBPS.load(Ordering::Relaxed)
}

pub(crate) fn record_bytes_and_throttle(bytes: usize) {
    if bytes == 0 {
        return;
    }
    TEL_BYTES_RECEIVED.fetch_add(bytes as u64, Ordering::Relaxed);
    let kbps = DOWNLOAD_THROTTLE_KBPS.load(Ordering::Relaxed);
    if kbps > 0 {
        let bytes_per_sec = (kbps as u64).saturating_mul(1024).max(1024);
        let delay_ms = ((bytes as u64) * 1000 / bytes_per_sec).clamp(1, 250);
        std::thread::sleep(Duration::from_millis(delay_ms));
    }
}

#[allow(dead_code)]
pub(crate) fn record_h2_pool_hit() {
    TEL_H2_POOL_HITS.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn record_h2_goaway() {
    TEL_H2_GOAWAYS.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn record_h2_rst_stream() {
    TEL_H2_RST_STREAMS.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn record_ws_deflate_connection() {
    TEL_WS_DEFLATE_CONNS.fetch_add(1, Ordering::Relaxed);
}

fn is_dns_cached_fresh(host: &str, port: u16) -> bool {
    let cache = DNS_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some((ts, _)) = guard.get(&(host.to_string(), port))
    {
        return ts.elapsed() <= DNS_TTL;
    }
    false
}

/// Sayfadaki `<link rel="dns-prefetch">`, `preconnect` ve bağlantılar için
/// arka planda engellenmemiş host adlarını önceden çözer (`DNS_CACHE` ısıtması).
pub fn prefetch_dns_hosts(hosts: Vec<String>, shield_enabled: bool) {
    let mut targets: Vec<(String, u16)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for raw in hosts {
        let clean = raw.trim().trim_start_matches("//").to_ascii_lowercase();
        let host_only = clean
            .split('/')
            .next()
            .unwrap_or("")
            .split(':')
            .next()
            .unwrap_or("")
            .trim();
        if host_only.is_empty()
            || host_only == "anka.local"
            || host_only == "localhost"
            || !host_only.contains('.')
        {
            continue;
        }
        if shield_enabled
            && let Ok(probe_u) = Url::parse(&format!("https://{host_only}/"))
            && shield::is_blocked_url(&probe_u)
        {
            continue;
        }
        if seen.insert(host_only.to_string()) && !is_dns_cached_fresh(host_only, 443) {
            targets.push((host_only.to_string(), 443));
            if targets.len() >= 12 {
                break;
            }
        }
    }
    if targets.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        for (host, port) in targets {
            if resolve_addrs_cached(&host, port, false).is_ok() {
                TEL_DNS_PREFETCHED.fetch_add(1, Ordering::Relaxed);
            }
        }
    });
}

fn resolve_addrs_cached(host: &str, port: u16, bypass_cache: bool) -> std::io::Result<Vec<SocketAddr>> {
    let cache = DNS_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if !bypass_cache
        && let Ok(guard) = cache.lock()
        && let Some((ts, addrs)) = guard.get(&(host.to_string(), port))
        && ts.elapsed() <= DNS_TTL
    {
        TEL_DNS_HITS.fetch_add(1, Ordering::Relaxed);
        return Ok(addrs.clone());
    }
    TEL_DNS_MISSES.fetch_add(1, Ordering::Relaxed);
    let mut addrs: Vec<SocketAddr> = (host, port).to_socket_addrs()?.collect();
    if addrs.is_empty() {
        return Err(std::io::Error::new(
            ErrorKind::AddrNotAvailable,
            "DNS sonucu bos dondu",
        ));
    }
    addrs.sort_by_key(|a| u8::from(!a.is_ipv4()));
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= 128 {
            guard.clear();
        }
        guard.insert((host.to_string(), port), (Instant::now(), addrs.clone()));
    }
    Ok(addrs)
}

pub(crate) fn connect_tcp_with_timeouts(
    host: &str,
    port: u16,
    connect_timeout: Duration,
    read_timeout: Duration,
) -> std::io::Result<TcpStream> {
    for bypass in [false, true] {
        let addrs = resolve_addrs_cached(host, port, bypass)?;
        let mut last_err = None;
        for addr in addrs {
            match TcpStream::connect_timeout(&addr, connect_timeout) {
                Ok(stream) => {
                    let _ = stream.set_read_timeout(Some(read_timeout));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(8)));
                    return Ok(stream);
                }
                Err(e) => last_err = Some(e),
            }
        }
        if bypass {
            return Err(last_err.unwrap_or_else(|| {
                std::io::Error::new(ErrorKind::TimedOut, "TCP baglanti zaman asimi")
            }));
        }
    }
    Err(std::io::Error::new(
        ErrorKind::TimedOut,
        "TCP baglanti zaman asimi",
    ))
}

pub(crate) fn is_tcp_alive(stream: &TcpStream) -> bool {
    if stream.set_nonblocking(true).is_err() {
        return false;
    }
    let mut probe = [0u8; 1];
    let alive = matches!(stream.peek(&mut probe), Err(e) if e.kind() == ErrorKind::WouldBlock);
    let _ = stream.set_nonblocking(false);
    alive
}

fn take_pooled_http(host: &str, port: u16) -> Option<TcpStream> {
    let pool = HTTP_POOL.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = pool.lock().ok()?;
    let now = Instant::now();
    let list = guard.get_mut(&(host.to_string(), port))?;
    while let Some((ts, stream)) = list.pop() {
        if now.duration_since(ts) <= POOL_IDLE_TTL && is_tcp_alive(&stream) {
            return Some(stream);
        }
    }
    None
}

fn put_pooled_http(host: &str, port: u16, stream: TcpStream) {
    let pool = HTTP_POOL.get_or_init(|| Mutex::new(HashMap::new()));
    let Ok(mut guard) = pool.lock() else {
        return;
    };
    let now = Instant::now();
    guard.retain(|_, v| {
        v.retain(|(ts, _)| now.duration_since(*ts) <= POOL_IDLE_TTL);
        !v.is_empty()
    });
    if guard.len() >= 24 {
        return;
    }
    let list = guard.entry((host.to_string(), port)).or_default();
    if list.len() < 4 {
        list.push((now, stream));
    }
}

pub(crate) fn should_keep_alive(raw: &[u8]) -> bool {
    let Some(split_pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
        return false;
    };
    let header_section = String::from_utf8_lossy(&raw[..split_pos]);
    let mut lines = header_section.lines();
    let Some(status_line) = lines.next() else {
        return false;
    };
    let Some(status_code) = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
    else {
        return false;
    };

    let mut is_chunked = false;
    let mut content_length: Option<usize> = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim();
            let val = v.trim();
            if key.eq_ignore_ascii_case("connection") && val.to_ascii_lowercase().contains("close")
            {
                return false;
            }
            if key.eq_ignore_ascii_case("transfer-encoding")
                && val.to_ascii_lowercase().contains("chunked")
            {
                is_chunked = true;
            } else if key.eq_ignore_ascii_case("content-length")
                && let Ok(len) = val.parse::<usize>()
            {
                content_length = Some(len);
            }
        }
    }

    let body = &raw[split_pos + 4..];
    if status_code == 204 || status_code == 304 {
        return body.is_empty();
    }
    if is_chunked {
        return body.ends_with(b"0\r\n\r\n") && is_chunked_body_complete(body);
    }
    if let Some(len) = content_length {
        return body.len() == len;
    }
    false
}

pub(crate) fn extract_partial_body(raw: &[u8]) -> Vec<u8> {
    let Some(split_pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Vec::new();
    };
    let header_section = String::from_utf8_lossy(&raw[..split_pos]).to_ascii_lowercase();
    if header_section.contains("transfer-encoding:") && header_section.contains("chunked") {
        return Vec::new();
    }
    if header_section.contains("content-encoding:") && header_section.contains("gzip") {
        return Vec::new();
    }
    raw[split_pos + 4..].to_vec()
}

pub(crate) fn extract_body_progress(raw: &[u8]) -> (usize, Option<usize>) {
    let Some(split_pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
        return (0, None);
    };
    let header_end = split_pos + 4;
    let got = raw.len().saturating_sub(header_end);
    let header_section = String::from_utf8_lossy(&raw[..split_pos]);
    let mut content_len = None;
    for line in header_section.lines().skip(1) {
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
            && let Ok(n) = v.trim().parse::<usize>()
        {
            content_len = Some(n);
            break;
        }
    }
    (got, content_len)
}

fn exchange_http_once(
    stream: &mut TcpStream,
    req_bytes: &[u8],
    on_progress: Option<&dyn Fn(usize, Option<usize>)>,
    cancel: Option<&AtomicBool>,
    read_timeout: Option<Duration>,
) -> std::io::Result<(Vec<u8>, bool)> {
    let effective_rt = read_timeout.unwrap_or_else(|| Duration::from_secs(10));
    if cancel.is_some() {
        let _ = stream.set_read_timeout(Some(Duration::from_millis(40)));
    } else if read_timeout.is_some() {
        let _ = stream.set_read_timeout(Some(effective_rt));
    }
    stream.write_all(req_bytes)?;
    let mut raw_response = Vec::new();
    let mut buf = [0u8; 8192];
    let mut last_activity = Instant::now();
    loop {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Ok((raw_response, true));
        }
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                last_activity = Instant::now();
                record_bytes_and_throttle(n);
                raw_response.extend_from_slice(&buf[..n]);
                if let Some(cb) = on_progress {
                    let (got, tot) = extract_body_progress(&raw_response);
                    if got > 0 || tot.is_some() {
                        cb(got, tot);
                    }
                }
                if is_http_response_complete(&raw_response) {
                    break;
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                    return Ok((raw_response, true));
                }
                if cancel.is_some() && last_activity.elapsed() < effective_rt {
                    continue;
                }
                if !raw_response.is_empty() {
                    break;
                }
                return Err(e);
            }
            Err(e) => return Err(e),
        }
    }
    Ok((raw_response, false))
}

/// Verilen `Url` adresine TCP/Keep-Alive üzerinden HTTP/1.1 isteği atar ve `DownloadOutcome` döndürür.
#[allow(clippy::too_many_arguments)]
fn fetch_once_with_control(
    url: &Url,
    method: &str,
    cookie_header: Option<&str>,
    post_body: Option<&str>,
    extra_headers: &[(&str, &str)],
    on_progress: Option<&dyn Fn(usize, Option<usize>)>,
    cancel: Option<&AtomicBool>,
    read_timeout: Option<Duration>,
) -> Result<DownloadOutcome, NetError> {
    if url.scheme != "http" {
        return Err(NetError::UnsupportedScheme(url.scheme.clone()));
    }

    let port = match url.effective_port() {
        Some(p) => p,
        None => return Err(NetError::MissingPort),
    };

    let allow_keep_alive = method.eq_ignore_ascii_case("GET") && cancel.is_none();
    let request = build_http_request_with_conn(
        method,
        url,
        cookie_header,
        post_body,
        false,
        extra_headers,
        allow_keep_alive,
    );

    if allow_keep_alive
        && let Some(mut pooled) = take_pooled_http(url.host.as_str(), port)
        && let Ok((raw, cancelled)) =
            exchange_http_once(&mut pooled, request.as_bytes(), on_progress, cancel, read_timeout)
    {
        if cancelled {
            return Ok(DownloadOutcome::Paused {
                partial_body: extract_partial_body(&raw),
            });
        }
        if !raw.is_empty() && let Ok(resp) = parse_http_response_bytes(&raw) {
            if should_keep_alive(&raw) {
                let _ = pooled.set_read_timeout(Some(Duration::from_secs(10)));
                put_pooled_http(url.host.as_str(), port, pooled);
            }
            return Ok(DownloadOutcome::Complete(resp));
        }
    }

    let rt = read_timeout.unwrap_or_else(|| Duration::from_secs(10));
    let ct = Duration::from_secs(if read_timeout.is_some() { 3 } else { 5 });
    let mut stream = connect_tcp_with_timeouts(url.host.as_str(), port, ct, rt)?;
    let (raw_response, cancelled) =
        exchange_http_once(&mut stream, request.as_bytes(), on_progress, cancel, read_timeout)?;
    if cancelled {
        return Ok(DownloadOutcome::Paused {
            partial_body: extract_partial_body(&raw_response),
        });
    }
    let resp = parse_http_response_bytes(&raw_response)?;
    if allow_keep_alive && should_keep_alive(&raw_response) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        put_pooled_http(url.host.as_str(), port, stream);
    }
    Ok(DownloadOutcome::Complete(resp))
}

/// Sunucu `Connection: keep-alive` soketini kapatmayı bekletse bile `Content-Length` veya
/// `Transfer-Encoding: chunked` sonuna ulaşıldıysa okuma döngüsünü anında sonlandırabilmek için denetler.
pub(crate) fn is_http_response_complete(raw: &[u8]) -> bool {
    let Some(split_pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
        return false;
    };
    let header_section = String::from_utf8_lossy(&raw[..split_pos]);
    let mut lines = header_section.lines();
    let Some(status_line) = lines.next() else {
        return false;
    };
    let Some(status_code) = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
    else {
        return false;
    };
    if status_code == 204 || status_code == 304 || (100..200).contains(&status_code) {
        return true;
    }

    let body_bytes = &raw[split_pos + 4..];
    let mut is_chunked = false;
    let mut content_length: Option<usize> = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim();
            let val = v.trim();
            if key.eq_ignore_ascii_case("transfer-encoding")
                && val.to_ascii_lowercase().contains("chunked")
            {
                is_chunked = true;
            } else if key.eq_ignore_ascii_case("content-length")
                && let Ok(len) = val.parse::<usize>()
            {
                content_length = Some(len);
            }
        }
    }

    if is_chunked {
        return is_chunked_body_complete(body_bytes);
    }
    if let Some(len) = content_length {
        return body_bytes.len() >= len;
    }
    false
}

/// `Cache-Control` başlıklarından `(no_store, fresh_max_age_secs, stale_while_revalidate_secs)` bilgisini ayrıştırır.
fn parse_cache_control(resp: &HttpResponse) -> (bool, Option<u64>, Option<u64>) {
    let mut no_store = false;
    let mut must_revalidate = false;
    let mut max_age: Option<u64> = None;
    let mut zero_max_age = false;
    let mut swr: Option<u64> = None;

    for (k, v) in &resp.headers {
        if !k.eq_ignore_ascii_case("cache-control") {
            continue;
        }
        for part in v.split(',') {
            let d = part.trim().to_ascii_lowercase();
            if d == "no-store" {
                no_store = true;
            } else if d == "no-cache" {
                must_revalidate = true;
            } else if let Some(val) = d.strip_prefix("max-age=") {
                let cleaned = val.trim().trim_matches('"').trim_matches('\'');
                if let Ok(secs) = cleaned.parse::<u64>() {
                    if secs == 0 {
                        zero_max_age = true;
                    } else {
                        max_age = Some(secs.min(31_536_000));
                    }
                }
            } else if let Some(val) = d.strip_prefix("stale-while-revalidate=") {
                let cleaned = val.trim().trim_matches('"').trim_matches('\'');
                if let Ok(secs) = cleaned.parse::<u64>()
                    && secs > 0
                {
                    swr = Some(secs.min(31_536_000));
                }
            }
        }
    }

    if no_store {
        return (true, None, None);
    }
    if must_revalidate || (zero_max_age && swr.is_none()) {
        return (false, None, None);
    }
    if zero_max_age && swr.is_some() {
        return (false, Some(0), swr);
    }
    (false, max_age, swr)
}

/// Önbelleğe alınmış bir HTTP yanıtı (`ETag`, `Last-Modified`, `max-age` ve `stale-while-revalidate`).
#[derive(Debug, Clone)]
pub struct CachedEntry {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub expires_at: Option<std::time::Instant>,
    pub stale_until: Option<std::time::Instant>,
    pub last_accessed: u64,
    pub response: HttpResponse,
}

const MAX_MEMORY_CACHE_ENTRIES: usize = 128;
const MAX_DISK_CACHE_ENTRIES: usize = 64;
const MAX_DISK_BODY_BYTES: usize = 512 * 1024;

fn hex_encode_net(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn hex_decode_net(raw: &str) -> Option<Vec<u8>> {
    if !raw.len().is_multiple_of(2) {
        return None;
    }
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let hi = match pair[0] {
            b'0'..=b'9' => pair[0] - b'0',
            b'a'..=b'f' => pair[0] - b'a' + 10,
            b'A'..=b'F' => pair[0] - b'A' + 10,
            _ => return None,
        };
        let lo = match pair[1] {
            b'0'..=b'9' => pair[1] - b'0',
            b'a'..=b'f' => pair[1] - b'a' + 10,
            b'A'..=b'F' => pair[1] - b'A' + 10,
            _ => return None,
        };
        out.push((hi << 4) | lo);
    }
    Some(out)
}

fn epoch_secs_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// İşletim sistemine göre kalıcı disk HTTP önbellek dosyasının (`http_cache.tsv`) yolunu döndürür.
pub fn default_http_cache_path() -> Option<PathBuf> {
    if let Ok(appdata) = std::env::var("APPDATA")
        && !appdata.trim().is_empty()
    {
        return Some(PathBuf::from(appdata).join("anka-browser").join("http_cache.tsv"));
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return Some(
            PathBuf::from(home)
                .join(".config")
                .join("anka-browser")
                .join("http_cache.tsv"),
        );
    }
    None
}

/// Tarayıcı sekmesi/işçisi için bellek içi + opsiyonel kalıcı disk HTTP önbelleği (`max-age` + `stale-while-revalidate` + `304` + LRU).
#[derive(Debug, Clone)]
pub struct HttpCache {
    entries: std::collections::HashMap<String, CachedEntry>,
    swr_updates: Arc<Mutex<HashMap<String, CachedEntry>>>,
    swr_inflight: Arc<Mutex<HashSet<String>>>,
    disk_path: Option<PathBuf>,
    max_memory_entries: usize,
    max_disk_entries: usize,
    access_seq: u64,
    pub hits: u64,
    pub misses: u64,
}

impl Default for HttpCache {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpCache {
    pub fn new() -> Self {
        Self {
            entries: std::collections::HashMap::new(),
            swr_updates: Arc::new(Mutex::new(HashMap::new())),
            swr_inflight: Arc::new(Mutex::new(HashSet::new())),
            disk_path: None,
            max_memory_entries: MAX_MEMORY_CACHE_ENTRIES,
            max_disk_entries: MAX_DISK_CACHE_ENTRIES,
            access_seq: 0,
            hits: 0,
            misses: 0,
        }
    }

    /// Disk tabanlı kalıcı HTTP önbelleği (`http_cache.tsv`) yükler veya oluşturur.
    pub fn with_disk_path(path: PathBuf) -> Self {
        let mut cache = Self {
            disk_path: Some(path),
            ..Self::new()
        };
        cache.load_from_disk();
        cache
    }

    /// Bellek ve disk önbelleği kapasite sınırlarını yapılandırır ve aşan eski kayıtları tahliye eder.
    pub fn set_limits(&mut self, max_memory: usize, max_disk: usize) {
        self.max_memory_entries = max_memory.max(1);
        self.max_disk_entries = max_disk;
        if self.evict_lru_if_needed() > 0 {
            self.persist_to_disk();
        }
    }

    fn next_access_seq(&mut self) -> u64 {
        self.access_seq = self.access_seq.saturating_add(1);
        self.access_seq
    }

    fn is_dead_entry(entry: &CachedEntry, now: Instant) -> bool {
        let has_validator = entry.etag.is_some() || entry.last_modified.is_some();
        if has_validator {
            return false;
        }
        let fresh = entry.expires_at.is_some_and(|exp| now < exp);
        let stale = entry.stale_until.is_some_and(|st| now < st);
        !fresh && !stale
    }

    /// Süresi tamamen dolmuş ve `ETag` / `Last-Modified` doğrulayıcısı taşımayan ölü kayıtları temizler.
    pub fn prune_expired(&mut self) -> usize {
        let before = self.entries.len();
        let now = Instant::now();
        self.entries
            .retain(|_, entry| !Self::is_dead_entry(entry, now));
        let removed = before.saturating_sub(self.entries.len());
        if removed > 0 {
            self.persist_to_disk();
        }
        removed
    }

    fn evict_lru_if_needed(&mut self) -> usize {
        let now = Instant::now();
        let before = self.entries.len();
        self.entries
            .retain(|_, entry| !Self::is_dead_entry(entry, now));
        while self.entries.len() > self.max_memory_entries {
            let Some(victim_key) = self
                .entries
                .iter()
                .min_by_key(|(k, e)| (e.last_accessed, k.as_str()))
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            self.entries.remove(&victim_key);
        }
        before.saturating_sub(self.entries.len())
    }

    fn load_from_disk(&mut self) {
        let Some(path) = &self.disk_path else { return };
        let Ok(raw) = std::fs::read_to_string(path) else {
            return;
        };
        let now_inst = Instant::now();
        let now_epoch = epoch_secs_now();
        let mut loaded_lines: Vec<(String, CachedEntry)> = Vec::new();
        let cap = self.max_disk_entries.min(self.max_memory_entries);
        for line in raw.lines() {
            if loaded_lines.len() >= cap {
                break;
            }
            let cols: Vec<&str> = line.split('\t').collect();
            if cols.len() < 8 {
                continue;
            }
            let url = cols[0].trim();
            if url.is_empty() || url.contains('\t') {
                continue;
            }
            let Ok(status_code) = cols[1].parse::<u16>() else {
                continue;
            };
            let exp_epoch = cols[2].parse::<u64>().unwrap_or(0);
            let stale_epoch = cols[3].parse::<u64>().unwrap_or(0);
            let etag = hex_decode_net(cols[4])
                .and_then(|b| String::from_utf8(b).ok())
                .filter(|s| !s.is_empty());
            let last_modified = hex_decode_net(cols[5])
                .and_then(|b| String::from_utf8(b).ok())
                .filter(|s| !s.is_empty());
            let hdr_raw = hex_decode_net(cols[6])
                .and_then(|b| String::from_utf8(b).ok())
                .unwrap_or_default();
            let Some(raw_body) = hex_decode_net(cols[7]) else {
                continue;
            };
            let mut headers = Vec::new();
            for hline in hdr_raw.lines() {
                if let Some((kh, vh)) = hline.split_once(':') {
                    headers.push((kh.trim().to_string(), vh.trim().to_string()));
                }
            }
            let expires_at = (exp_epoch > now_epoch)
                .then(|| now_inst + Duration::from_secs(exp_epoch - now_epoch));
            let stale_until = (stale_epoch > now_epoch)
                .then(|| now_inst + Duration::from_secs(stale_epoch - now_epoch));
            let body = String::from_utf8_lossy(&raw_body).into_owned();
            let entry = CachedEntry {
                etag,
                last_modified,
                expires_at,
                stale_until,
                last_accessed: 0,
                response: HttpResponse {
                    status_code,
                    headers,
                    body,
                    raw_body,
                },
            };
            if Self::is_dead_entry(&entry, now_inst) {
                continue;
            }
            loaded_lines.push((url.to_string(), entry));
        }
        // `http_cache.tsv` en güncel erişimden eskiye sıralı olduğu için sıra numarasını tersinden ver:
        for (url, mut entry) in loaded_lines.into_iter().rev() {
            entry.last_accessed = self.next_access_seq();
            self.entries.insert(url, entry);
        }
    }

    fn persist_to_disk(&self) {
        let Some(path) = &self.disk_path else { return };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let now_inst = Instant::now();
        let now_epoch = epoch_secs_now();
        let mut sorted: Vec<(&String, &CachedEntry)> = self
            .entries
            .iter()
            .filter(|(_, e)| {
                e.response.raw_body.len() <= MAX_DISK_BODY_BYTES && !Self::is_dead_entry(e, now_inst)
            })
            .collect();
        sorted.sort_by_key(|a| std::cmp::Reverse(a.1.last_accessed));
        let mut out = String::new();
        for (url, entry) in sorted.into_iter().take(self.max_disk_entries) {
            let exp_epoch = entry
                .expires_at
                .and_then(|e| e.checked_duration_since(now_inst))
                .map_or(0, |d| now_epoch + d.as_secs());
            let stale_epoch = entry
                .stale_until
                .and_then(|s| s.checked_duration_since(now_inst))
                .map_or(0, |d| now_epoch + d.as_secs());
            let etag_hex = hex_encode_net(entry.etag.as_deref().unwrap_or("").as_bytes());
            let lm_hex = hex_encode_net(entry.last_modified.as_deref().unwrap_or("").as_bytes());
            let mut hdr_buf = String::new();
            for (k, v) in &entry.response.headers {
                if !k.contains('\n') && !v.contains('\n') {
                    hdr_buf.push_str(&format!("{k}: {v}\n"));
                }
            }
            let hdr_hex = hex_encode_net(hdr_buf.as_bytes());
            let body_hex = hex_encode_net(&entry.response.raw_body);
            let clean_url = url.replace(['\t', '\r', '\n'], "");
            out.push_str(&format!(
                "{clean_url}\t{}\t{exp_epoch}\t{stale_epoch}\t{etag_hex}\t{lm_hex}\t{hdr_hex}\t{body_hex}\n",
                entry.response.status_code
            ));
        }
        let _ = std::fs::write(path, out);
    }

    fn drain_swr_updates(&mut self) {
        let pending: Vec<(String, CachedEntry)> = {
            let Ok(mut guard) = self.swr_updates.lock() else {
                return;
            };
            guard.drain().collect()
        };
        let mut changed = false;
        for (k, mut entry) in pending {
            entry.last_accessed = self.next_access_seq();
            self.entries.insert(k, entry);
            changed = true;
        }
        if changed {
            self.evict_lru_if_needed();
            self.persist_to_disk();
        }
    }

    fn build_cached_entry(
        etag: Option<String>,
        last_modified: Option<String>,
        max_age: Option<u64>,
        swr: Option<u64>,
        response: HttpResponse,
    ) -> CachedEntry {
        let now = std::time::Instant::now();
        let expires_at = max_age.map(|secs| now + std::time::Duration::from_secs(secs));
        let stale_until = match (expires_at, swr) {
            (Some(exp), Some(s)) => Some(exp + std::time::Duration::from_secs(s)),
            (None, Some(s)) => Some(now + std::time::Duration::from_secs(s)),
            _ => None,
        };
        CachedEntry {
            etag,
            last_modified,
            expires_at,
            stale_until,
            last_accessed: 0,
            response,
        }
    }

    /// URL önbellekteyse ve taze (`max-age`) ya da `stale-while-revalidate` penceresindeyse yanıt döndürür;
    /// dönen ikinci bool değeri arka planda tazeleme gerektiğini belirtir.
    fn fresh_or_stale_entry(&mut self, url: &str) -> Option<(HttpResponse, bool)> {
        self.drain_swr_updates();
        let now = std::time::Instant::now();
        let seq = self.next_access_seq();
        let state = match self.entries.get_mut(url) {
            Some(entry) => {
                if entry.expires_at.is_some_and(|exp| now < exp) {
                    entry.last_accessed = seq;
                    let resp = entry.response.clone();
                    self.hits += 1;
                    return Some((resp, false));
                }
                if entry.stale_until.is_some_and(|stale| now < stale) {
                    entry.last_accessed = seq;
                    let resp = entry.response.clone();
                    self.hits += 1;
                    return Some((resp, true));
                }
                false
            }
            None => true,
        };
        if !state
            && let Some(entry) = self.entries.get_mut(url)
        {
            entry.expires_at = None;
            entry.stale_until = None;
        }
        None
    }

    /// URL önbellekteyse ve `Cache-Control: max-age` süresi henüz dolmadıysa ağ isteği atmadan doğrudan kopya döndürür.
    pub fn fresh_entry(&mut self, url: &str) -> Option<HttpResponse> {
        self.fresh_or_stale_entry(url).map(|(resp, _)| resp)
    }

    fn spawn_swr_revalidate(&self, url: &Url, key: &str, cookie_override: Option<&str>, shield_enabled: bool) {
        if let Ok(mut inflight) = self.swr_inflight.lock()
            && !inflight.insert(key.to_string())
        {
            return;
        }
        let cond = self.conditional_headers(key);
        let url_owned = url.clone();
        let key_owned = key.to_string();
        let cookie_owned = cookie_override.map(str::to_string);
        let updates = Arc::clone(&self.swr_updates);
        let inflight = Arc::clone(&self.swr_inflight);
        let existing_entry = self.entries.get(key).cloned();

        std::thread::spawn(move || {
            let cond_refs: Vec<(&str, &str)> = cond.iter().map(|(k, v)| (*k, v.as_str())).collect();
            if let Ok(resp) = fetch_request_with_headers(
                &url_owned,
                "GET",
                None,
                None,
                cookie_owned.as_deref(),
                shield_enabled,
                &cond_refs,
            ) {
                let (no_store, max_age, swr) = parse_cache_control(&resp);
                if !no_store {
                    let entry = if resp.status_code == 304 {
                        existing_entry.map(|mut prev| {
                            let fresh_tmp = Self::build_cached_entry(
                                resp.get_header("etag").map(str::to_string).or(prev.etag.clone()),
                                resp.get_header("last-modified").map(str::to_string).or(prev.last_modified.clone()),
                                max_age,
                                swr,
                                prev.response.clone(),
                            );
                            prev.etag = fresh_tmp.etag;
                            prev.last_modified = fresh_tmp.last_modified;
                            prev.expires_at = fresh_tmp.expires_at;
                            prev.stale_until = fresh_tmp.stale_until;
                            prev
                        })
                    } else if (200..=299).contains(&resp.status_code) {
                        Some(Self::build_cached_entry(
                            resp.get_header("etag").map(str::to_string),
                            resp.get_header("last-modified").map(str::to_string),
                            max_age,
                            swr,
                            resp,
                        ))
                    } else {
                        None
                    };
                    if let Some(new_entry) = entry
                        && let Ok(mut u) = updates.lock()
                    {
                        u.insert(key_owned.clone(), new_entry);
                    }
                }
            }
            if let Ok(mut inf) = inflight.lock() {
                inf.remove(&key_owned);
            }
        });
    }

    /// URL önbellekteyse sunucuya gönderilecek doğrulama başlıklarını (`If-None-Match`, `If-Modified-Since`) döndürür.
    pub fn conditional_headers(&self, url: &str) -> Vec<(&'static str, String)> {
        let mut hdrs = Vec::new();
        if let Some(entry) = self.entries.get(url) {
            if let Some(etag) = &entry.etag {
                hdrs.push(("If-None-Match", etag.clone()));
            }
            if let Some(lm) = &entry.last_modified {
                hdrs.push(("If-Modified-Since", lm.clone()));
            }
        }
        hdrs
    }

    /// Gelen HTTP yanıtı `304 Not Modified` ise önbellekteki gövdeyi `(response, true)` olarak iade eder;
    /// değilse (`2xx` + `ETag`/`Last-Modified`/`max-age`/`stale-while-revalidate`) önbelleğe alır.
    pub fn resolve_or_store(
        &mut self,
        url: &str,
        method: &str,
        response: HttpResponse,
    ) -> (HttpResponse, bool) {
        if !method.eq_ignore_ascii_case("GET") {
            return (response, false);
        }

        let (no_store, max_age, swr) = parse_cache_control(&response);

        if response.status_code == 304
            && let Some(cached_existing) = self.entries.get(url).cloned()
        {
            if no_store {
                self.entries.remove(url);
                self.misses += 1;
                self.persist_to_disk();
                return (response, false);
            }
            let mut updated = Self::build_cached_entry(
                response
                    .get_header("etag")
                    .map(str::to_string)
                    .or(cached_existing.etag),
                response
                    .get_header("last-modified")
                    .map(str::to_string)
                    .or(cached_existing.last_modified),
                max_age,
                swr,
                cached_existing.response,
            );
            updated.last_accessed = self.next_access_seq();
            let resp_out = updated.response.clone();
            self.entries.insert(url.to_string(), updated);
            self.hits += 1;
            self.persist_to_disk();
            return (resp_out, true);
        }

        self.misses += 1;
        if no_store {
            if self.entries.remove(url).is_some() {
                self.persist_to_disk();
            }
            return (response, false);
        }

        if (200..=299).contains(&response.status_code) {
            let etag = response.get_header("etag").map(str::to_string);
            let last_modified = response.get_header("last-modified").map(str::to_string);
            let mut entry =
                Self::build_cached_entry(etag, last_modified, max_age, swr, response.clone());
            if entry.etag.is_some()
                || entry.last_modified.is_some()
                || entry.expires_at.is_some()
                || entry.stale_until.is_some()
            {
                entry.last_accessed = self.next_access_seq();
                self.entries.insert(url.to_string(), entry);
                self.evict_lru_if_needed();
                self.persist_to_disk();
            }
        }
        (response, false)
    }

    pub fn get(&self, url: &str) -> Option<&CachedEntry> {
        self.entries.get(url)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        if let Ok(mut guard) = self.swr_updates.lock() {
            guard.clear();
        }
        self.persist_to_disk();
    }
}

fn cache_key(url: &Url) -> String {
    let port_part = url.port.map_or_else(String::new, |p| format!(":{p}"));
    let query_part = url
        .query
        .as_deref()
        .map_or_else(String::new, |q| format!("?{q}"));
    format!(
        "{}://{}{}{}{}",
        url.scheme, url.host, port_part, url.path, query_part
    )
}

/// `HttpCache` tazelik (`max-age`, `stale-while-revalidate`) + doğrulama (`If-None-Match` -> `304`) desteğiyle istek atar.
/// Dönüş değeri: `(HttpResponse, from_cache_bool)`.
pub fn fetch_with_cache(
    cache: &mut HttpCache,
    url: &Url,
    method: &str,
    post_body: Option<&str>,
    cookies: Option<&mut CookieJar>,
    cookie_override: Option<&str>,
    shield_enabled: bool,
) -> Result<(HttpResponse, bool), NetError> {
    let url_str = cache_key(url);
    if method.eq_ignore_ascii_case("GET")
        && let Some((cached_resp, needs_revalidate)) = cache.fresh_or_stale_entry(&url_str)
    {
        if needs_revalidate {
            cache.spawn_swr_revalidate(url, &url_str, cookie_override, shield_enabled);
        }
        return Ok((cached_resp, true));
    }
    let cond_owned = if method.eq_ignore_ascii_case("GET") {
        cache.conditional_headers(&url_str)
    } else {
        Vec::new()
    };
    let cond_refs: Vec<(&str, &str)> = cond_owned.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let resp = fetch_request_with_headers(
        url,
        method,
        post_body,
        cookies,
        cookie_override,
        shield_enabled,
        &cond_refs,
    )?;
    Ok(cache.resolve_or_store(&url_str, method, resp))
}

/// Birden fazla URL'yi `std::thread::scope` ile paralel indirir (taze `max-age` kayıtlarını sıfır ağ isteğiyle atlar)
/// ve her yanıtı sıra bozulmadan `HttpCache` üzerinden çözer.
pub fn fetch_many_cached(
    cache: &mut HttpCache,
    urls: &[Url],
    shield_enabled: bool,
) -> Vec<Result<(HttpResponse, bool), NetError>> {
    fetch_many_cached_with_context(cache, urls, shield_enabled, None, None, None)
}

/// Alt kaynakları (`<script src>`, `<link>`, `<img>`) başlatıcı host (`SameSite`),
/// çerez ve opsiyonel okuma zaman aşımıyla paralel indirir.
pub fn fetch_many_cached_with_context(
    cache: &mut HttpCache,
    urls: &[Url],
    shield_enabled: bool,
    cookies: Option<&CookieJar>,
    initiator_host: Option<&str>,
    read_timeout: Option<Duration>,
) -> Vec<Result<(HttpResponse, bool), NetError>> {
    if urls.is_empty() {
        return Vec::new();
    }

    let mut fresh_hits: Vec<Option<HttpResponse>> = Vec::with_capacity(urls.len());
    type NetFetchJob = (usize, String, Vec<(&'static str, String)>, Option<String>);
    let mut net_jobs: Vec<NetFetchJob> = Vec::new();

    for (idx, u) in urls.iter().enumerate() {
        let key = cache_key(u);
        if let Some(fresh) = cache.fresh_entry(&key) {
            fresh_hits.push(Some(fresh));
        } else {
            let hdrs = cache.conditional_headers(&key);
            let sub_cookie = cookies
                .and_then(|jar| jar.cookie_header_for_context(u, initiator_host, false, "GET"));
            fresh_hits.push(None);
            net_jobs.push((idx, key, hdrs, sub_cookie));
        }
    }

    let net_results: Vec<Result<HttpResponse, NetError>> = if net_jobs.is_empty() {
        Vec::new()
    } else {
        #[allow(unused_mut)]
        let mut batch_slots: Vec<Option<Result<HttpResponse, NetError>>> =
            (0..net_jobs.len()).map(|_| None).collect();

        #[cfg(not(windows))]
        {
            // Aynı `(https, host, port)` hedefine giden engellenmemiş alt kaynakları
            // tek TLS bağlantısı üzerinde HTTP/2 multiplexing ile indirmeyi dene!
            let mut h2_groups: HashMap<(String, u16), Vec<usize>> = HashMap::new();
            for (job_idx, (url_idx, _, _, _)) in net_jobs.iter().enumerate() {
                let u = &urls[*url_idx];
                if u.scheme == "https"
                    && !(shield_enabled && shield::is_blocked_url(u))
                    && let Some(port) = u.effective_port()
                {
                    h2_groups.entry((u.host.clone(), port)).or_default().push(job_idx);
                }
            }
            for ((host, port), indices) in h2_groups {
                if indices.len() < 2 {
                    continue;
                }
                let cond_slices: Vec<Vec<(&str, &str)>> = indices
                    .iter()
                    .map(|&ji| {
                        net_jobs[ji]
                            .2
                            .iter()
                            .map(|(k, v)| (*k, v.as_str()))
                            .collect()
                    })
                    .collect();
                let batch_args: Vec<linux_tls::H2BatchItem<'_>> = indices
                    .iter()
                    .enumerate()
                    .map(|(bi, &ji)| {
                        let (url_idx, _, _, ref sub_cookie) = net_jobs[ji];
                        (&urls[url_idx], sub_cookie.as_deref(), cond_slices[bi].as_slice())
                    })
                    .collect();
                if let Some(res_vec) =
                    linux_tls::try_fetch_same_origin_h2_batch(&host, port, &batch_args, read_timeout)
                {
                    for (bi, res) in res_vec.into_iter().enumerate() {
                        // Yönlendirme gerekiyorsa tam yönlendirme çözücüye bırak:
                        let needs_redirect = matches!(
                            &res,
                            Ok(r) if matches!(r.status_code, 301 | 302 | 303 | 307 | 308)
                        );
                        if !needs_redirect && res.is_ok() {
                            batch_slots[indices[bi]] = Some(res);
                        }
                    }
                }
            }
        }

        let rem_results: Vec<Option<Result<HttpResponse, NetError>>> = std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(net_jobs.len());
            for (job_idx, (idx, _, cond, sub_cookie)) in net_jobs.iter().enumerate() {
                if batch_slots[job_idx].is_some() {
                    handles.push(None);
                    continue;
                }
                let url = &urls[*idx];
                let cookie_ref = sub_cookie.as_deref();
                handles.push(Some(scope.spawn(move || {
                    let cond_refs: Vec<(&str, &str)> =
                        cond.iter().map(|(k, v)| (*k, v.as_str())).collect();
                    fetch_request_with_context(
                        url,
                        "GET",
                        None,
                        None,
                        cookie_ref,
                        shield_enabled,
                        &cond_refs,
                        initiator_host,
                        false,
                        read_timeout,
                    )
                })));
            }
            handles
                .into_iter()
                .map(|opt_h| {
                    opt_h.map(|h| match h.join() {
                        Ok(res) => res,
                        Err(_) => Err(NetError::InvalidResponse),
                    })
                })
                .collect()
        });
        batch_slots
            .into_iter()
            .zip(rem_results)
            .map(|(pre, rem)| pre.or(rem).unwrap_or(Err(NetError::InvalidResponse)))
            .collect()
    };

    let mut out: Vec<Option<Result<(HttpResponse, bool), NetError>>> = fresh_hits
        .into_iter()
        .map(|opt| opt.map(|resp| Ok((resp, true))))
        .collect();

    for ((idx, key, _, _), res) in net_jobs.into_iter().zip(net_results) {
        out[idx] = Some(res.map(|resp| cache.resolve_or_store(&key, "GET", resp)));
    }

    out.into_iter()
        .map(|item| item.unwrap_or(Err(NetError::InvalidResponse)))
        .collect()
}

/// Sunucudan gelen ham HTTP metnini doğrayarak `HttpResponse` paketine çevirir.
/// Örnek girdi:
/// "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<html>Merhaba</html>"
pub fn parse_http_response(raw: &str) -> Result<HttpResponse, NetError> {
    parse_http_response_bytes(raw.as_bytes())
}

/// Sunucudan gelen ham HTTP baytlarını (`&[u8]`) başlıklar ve ikili gövde (`raw_body`)
/// olarak ayırır. HTML/CSS metinleri yanında ikili resim dosyalarını (BMP, PNG, JPEG)
/// tek bir baytını bile bozmadan saklar.
pub fn parse_http_response_bytes(raw: &[u8]) -> Result<HttpResponse, NetError> {
    // 1. ADIM: Yanıtı boş satırdan (`\r\n\r\n`) ikiye kes:
    // Üst kısım = Durum satırı ve başlıklar (ASCII metin)
    // Alt kısım = Ham gövde baytları (HTML veya ikili resim dosyası)
    let split_pos = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or(NetError::InvalidResponse)?;

    let header_bytes = &raw[..split_pos];
    let body_bytes = &raw[split_pos + 4..];

    let header_section = String::from_utf8_lossy(header_bytes);
    let mut lines = header_section.lines();

    // 2. ADIM: İlk satırı oku (Örn: "HTTP/1.1 200 OK")
    let status_line = lines.next().ok_or(NetError::InvalidResponse)?;

    let mut parts = status_line.split_whitespace();
    let _http_version = parts.next().ok_or(NetError::InvalidResponse)?;
    let status_code_str = parts.next().ok_or(NetError::InvalidResponse)?;
    let status_code = status_code_str
        .parse::<u16>()
        .map_err(|_| NetError::InvalidResponse)?;

    // 3. ADIM: Kalan satırlardaki başlıkları ("Content-Type: image/png") tek tek ayır
    let mut headers = Vec::new();
    for line in lines {
        if let Some((key, value)) = line.split_once(':') {
            headers.push((key.trim().to_string(), value.trim().to_string()));
        }
    }

    // 4. ADIM: Eğer sunucu veriyi parça parça (`Transfer-Encoding: chunked`) gönderdiyse bayt düzeyinde birleştir!
    let is_chunked = headers.iter().any(|(k, v)| {
        k.eq_ignore_ascii_case("transfer-encoding") && v.to_lowercase().contains("chunked")
    });
    let unchunked_body = if is_chunked {
        decode_chunked_bytes(body_bytes)?
    } else {
        body_bytes.to_vec()
    };

    // 4B. ADIM: Eğer sunucu veriyi `Content-Encoding: br | gzip | deflate` ile sıkıştırıp
    // gönderdiyse ilgili çözücüyle aç!
    let ce = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-encoding"))
        .map(|(_, v)| v.to_ascii_lowercase())
        .unwrap_or_default();
    let final_raw_body = if ce.contains("br") {
        brotli::decompress_brotli(&unchunked_body).unwrap_or(unchunked_body)
    } else if ce.contains("gzip") {
        gzip::decompress_gzip(&unchunked_body).unwrap_or(unchunked_body)
    } else if ce.contains("deflate") {
        gzip::decompress_deflate(&unchunked_body).unwrap_or(unchunked_body)
    } else {
        unchunked_body
    };

    let body = String::from_utf8_lossy(&final_raw_body).into_owned();

    // 5. ADIM: Hazırladığımız HttpResponse kutusunu döndür!
    Ok(HttpResponse {
        status_code,
        headers,
        body,
        raw_body: final_raw_body,
    })
}

/// `Transfer-Encoding: chunked` formatında gelen HTTP gövdesini metin olarak birleştirir.
/// Örnek: `"7\r\nMerhaba\r\n5\r\n Anka\r\n0\r\n\r\n"` -> `"Merhaba Anka"`
pub fn decode_chunked(raw_body: &str) -> Result<String, NetError> {
    let bytes = decode_chunked_bytes(raw_body.as_bytes())?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// `Transfer-Encoding: chunked` gövdesinin tüm parçalarının ve son `0\r\n...\r\n` kapanışının
/// sıfır bellek ayırmayla gelip gelmediğini kontrol eder.
fn is_chunked_body_complete(raw_body: &[u8]) -> bool {
    if !raw_body.ends_with(b"\r\n") {
        return false;
    }
    let mut kalan = raw_body;
    loop {
        let Some(crlf_pos) = kalan.windows(2).position(|w| w == b"\r\n") else {
            return false;
        };
        let line = &kalan[..crlf_pos];
        let size_bytes = line.split(|&b| b == b';').next().unwrap_or(b"");
        let Ok(size_str) = std::str::from_utf8(size_bytes) else {
            return false;
        };
        let Ok(chunk_size) = usize::from_str_radix(size_str.trim(), 16) else {
            return false;
        };
        let rest = &kalan[crlf_pos + 2..];
        if chunk_size == 0 {
            return rest.starts_with(b"\r\n")
                || rest.windows(4).any(|w| w == b"\r\n\r\n");
        }
        if rest.len() < chunk_size + 2 {
            return false;
        }
        kalan = &rest[chunk_size + 2..];
    }
}

/// `Transfer-Encoding: chunked` formatında gelen ham baytları (HTML veya ikili resim) birleştirir.
pub fn decode_chunked_bytes(raw_body: &[u8]) -> Result<Vec<u8>, NetError> {
    let mut result = Vec::new();
    let mut kalan = raw_body;

    loop {
        let Some(crlf_pos) = kalan.windows(2).position(|w| w == b"\r\n") else {
            return Err(NetError::InvalidResponse);
        };
        let size_line = String::from_utf8_lossy(&kalan[..crlf_pos]);
        let rest = &kalan[crlf_pos + 2..];

        let size_hex = size_line.split(';').next().unwrap_or("").trim();
        let chunk_size =
            usize::from_str_radix(size_hex, 16).map_err(|_| NetError::InvalidResponse)?;

        // 0 uzunluğundaki parça verinin bittiğini gösterir
        if chunk_size == 0 {
            break;
        }

        if rest.len() < chunk_size {
            return Err(NetError::InvalidResponse);
        }

        result.extend_from_slice(&rest[..chunk_size]);
        let after_chunk = &rest[chunk_size..];
        kalan = after_chunk.strip_prefix(b"\r\n").unwrap_or(after_chunk);
    }

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_http_yanit_dograma() {
        let sahte_sunucu_yaniti = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nServer: AnkaTest\r\n\r\n<html><body><h1>Merhaba Anka!</h1></body></html>";

        let yanit = parse_http_response(sahte_sunucu_yaniti).unwrap();

        assert_eq!(yanit.status_code, 200);
        assert_eq!(yanit.headers.len(), 2);
        assert_eq!(
            yanit.headers[0],
            ("Content-Type".to_string(), "text/html".to_string())
        );
        assert_eq!(
            yanit.body,
            "<html><body><h1>Merhaba Anka!</h1></body></html>"
        );
        assert!(is_http_response_complete(
            b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n12345"
        ));
        assert!(!is_http_response_complete(
            b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n123"
        ));
        assert!(is_http_response_complete(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nTest\r\n0\r\n\r\n"
        ));
        assert!(!is_http_response_complete(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nTest\r\n"
        ));
        assert!(is_http_response_complete(
            b"HTTP/1.1 304 Not Modified\r\nETag: \"a\"\r\n\r\n"
        ));
        assert!(!is_http_response_complete(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nTest\r\n0\r\n"
        ));
        assert!(!is_http_response_complete(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nTe"
        ));
        assert!(is_http_response_complete(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nTest\r\n0\r\nX-Trailer: ok\r\n\r\n"
        ));
    }

    #[test]
    fn test_desteklenmeyen_protokol_yakalama() {
        let ftp_url = Url::parse("ftp://ornek.com/dosya.zip").unwrap();
        let sonuc = fetch(&ftp_url);

        assert!(matches!(sonuc, Err(NetError::UnsupportedScheme(_))));
    }

    #[test]
    fn test_location_basligi_okuma() {
        let yonlendirme_yaniti = "HTTP/1.1 301 Moved Permanently\r\nLOCATION: http://www.google.com/\r\n\r\nMoved";
        let yanit = parse_http_response(yonlendirme_yaniti).unwrap();

        assert_eq!(yanit.status_code, 301);
        assert_eq!(
            yanit.get_header("location"),
            Some("http://www.google.com/")
        );
    }

    #[test]
    fn test_chunked_yanit_birlestirme() {
        let chunked_yanit = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n7\r\nMerhaba\r\n5\r\n Anka\r\n0\r\n\r\n";
        let yanit = parse_http_response(chunked_yanit).unwrap();

        assert_eq!(yanit.status_code, 200);
        assert_eq!(yanit.body, "Merhaba Anka");
    }

    #[test]
    fn test_ikili_resim_baytlari_koruma() {
        // PNG dosyalarının standart başlangıç imzası (UTF-8 olmayan ikili baytlar içerir: 0x89, 0xFF)
        let mut ham_paket = b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\n\r\n".to_vec();
        let png_baytlari = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0xFF, 0x00];
        ham_paket.extend_from_slice(&png_baytlari);

        let yanit = parse_http_response_bytes(&ham_paket).unwrap();
        assert_eq!(yanit.status_code, 200);
        assert_eq!(yanit.raw_body, png_baytlari);
    }

    #[test]
    fn test_gzip_sikistirilmis_http_yaniti_acma() {
        let mut ham_paket =
            b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Encoding: gzip\r\n\r\n"
                .to_vec();
        let gzip_body: [u8; 74] = [
            31, 139, 8, 0, 222, 92, 7, 107, 2, 255, 179, 201, 40, 201, 205, 177, 179, 73, 202, 79,
            169, 180, 179, 201, 48, 180, 243, 77, 45, 202, 72, 76, 74, 84, 112, 204, 203, 78, 84,
            112, 143, 242, 12, 80, 8, 73, 45, 46, 201, 84, 84, 192, 37, 97, 163, 15, 212, 101, 163,
            15, 49, 64, 31, 108, 26, 0, 212, 92, 3, 193, 84, 0, 0, 0,
        ];
        ham_paket.extend_from_slice(&gzip_body);

        let yanit = parse_http_response_bytes(&ham_paket).unwrap();
        assert_eq!(yanit.status_code, 200);
        assert_eq!(
            yanit.body,
            "<html><body><h1>Merhaba Anka GZIP Testi! Merhaba Anka GZIP Testi!</h1></body></html>"
        );
    }

    #[test]
    fn test_kalkan_ag_istegini_soket_acmadan_engeller() {
        let tracker = Url::parse("https://www.googletagmanager.com/gtag/js?id=G-123").unwrap();
        let sonuc = fetch_with_shield(&tracker, true);
        assert!(matches!(sonuc, Err(NetError::BlockedByShield(_))));
    }

    #[test]
    fn test_post_ve_cookie_istek_olusturma() {
        let url = Url::parse("https://example.com/giris").unwrap();
        let req = build_http_request_with_headers(
            "POST",
            &url,
            Some("anka_user=Ekrem"),
            Some("kullanici=Ekrem&sifre=1234"),
            true,
            &[],
        );
        assert!(req.starts_with("POST /giris HTTP/1.1\r\n"));
        assert!(req.contains("Cookie: anka_user=Ekrem\r\n"));
        assert!(req.contains("Content-Type: application/x-www-form-urlencoded\r\n"));
        assert!(req.contains("Content-Length: 26\r\n"));
        assert!(req.ends_with("kullanici=Ekrem&sifre=1234"));
    }

    #[test]
    fn test_http_etag_onbellek_ve_304_not_modified() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("TCP port baglanamadi");
        let port = listener.local_addr().unwrap().port();

        let server = std::thread::spawn(move || {
            // 1. İstek: ETag ile 200 OK döndür
            // 2. İstek: If-None-Match: "anka-1" görürse 304 Not Modified döndür
            for step in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req_text = String::from_utf8_lossy(&buf[..n]);
                if step == 0 {
                    let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nETag: \"anka-1\"\r\nLast-Modified: Wed, 29 Nov 2026 12:00:00 GMT\r\n\r\n<h1>Onbellekli Icerik</h1>";
                    let _ = stream.write_all(resp.as_bytes());
                } else if req_text.contains("If-None-Match: \"anka-1\"") {
                    let resp = "HTTP/1.1 304 Not Modified\r\nETag: \"anka-1\"\r\n\r\n";
                    let _ = stream.write_all(resp.as_bytes());
                } else {
                    let resp = "HTTP/1.1 200 OK\r\n\r\n<h1>Tekrar Indirildi</h1>";
                    let _ = stream.write_all(resp.as_bytes());
                }
            }
        });

        let url = Url::parse(&format!("http://127.0.0.1:{port}/deneme")).unwrap();
        let mut cache = HttpCache::new();

        let (r1, hit1) = fetch_with_cache(&mut cache, &url, "GET", None, None, None, false).unwrap();
        assert!(!hit1);
        assert_eq!(r1.body, "<h1>Onbellekli Icerik</h1>");
        assert_eq!(cache.misses, 1);
        assert_eq!(cache.hits, 0);

        let (r2, hit2) = fetch_with_cache(&mut cache, &url, "GET", None, None, None, false).unwrap();
        assert!(hit2);
        assert_eq!(r2.body, "<h1>Onbellekli Icerik</h1>");
        assert_eq!(cache.hits, 1);
        assert_eq!(cache.misses, 1);

        server.join().unwrap();
    }

    #[test]
    fn test_paralel_coklu_kaynak_onbellekleme() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = std::thread::spawn(move || {
            for _ in 0..4 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let is_second = req.contains("/b.css");
                let etag = if is_second { "\"css-b1\"" } else { "\"css-a1\"" };
                let body = if is_second { "p { color: #0f172a; }" } else { "h1 { color: #1d4ed8; }" };
                if req.contains(&format!("If-None-Match: {etag}")) {
                    let resp = format!("HTTP/1.1 304 Not Modified\r\nETag: {etag}\r\n\r\n");
                    let _ = stream.write_all(resp.as_bytes());
                } else {
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/css\r\nETag: {etag}\r\n\r\n{body}"
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
            }
        });

        let urls = vec![
            Url::parse(&format!("http://127.0.0.1:{port}/a.css")).unwrap(),
            Url::parse(&format!("http://127.0.0.1:{port}/b.css")).unwrap(),
        ];
        let mut cache = HttpCache::new();

        let first = fetch_many_cached(&mut cache, &urls, false);
        assert_eq!(first.len(), 2);
        assert!(!first[0].as_ref().unwrap().1);
        assert!(first[0].as_ref().unwrap().0.body.contains("#1d4ed8"));
        assert!(first[1].as_ref().unwrap().0.body.contains("#0f172a"));

        let second = fetch_many_cached(&mut cache, &urls, false);
        assert!(second[0].as_ref().unwrap().1);
        assert!(second[1].as_ref().unwrap().1);
        assert_eq!(cache.hits, 2);

        server.join().unwrap();
    }

    #[test]
    fn test_v050_cache_control_max_age_sifir_ag_istegi() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = Arc::clone(&hits);

        let server = std::thread::spawn(move || {
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                hits_srv.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.contains("/gizli") {
                    let resp = "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nETag: \"x\"\r\n\r\n<h1>NoStore</h1>";
                    let _ = stream.write_all(resp.as_bytes());
                } else {
                    let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/css\r\nCache-Control: public, max-age=120\r\n\r\nbody { color: #1e293b; }";
                    let _ = stream.write_all(resp.as_bytes());
                }
            }
        });

        let fresh_url = Url::parse(&format!("http://127.0.0.1:{port}/stil.css")).unwrap();
        let nostore_url = Url::parse(&format!("http://127.0.0.1:{port}/gizli")).unwrap();
        let mut cache = HttpCache::new();

        // 1. İlk GET ağa gider ve `max-age=120` nedeniyle önbelleğe yazılır
        let (r1, h1) = fetch_with_cache(&mut cache, &fresh_url, "GET", None, None, None, false).unwrap();
        assert!(!h1);
        assert!(r1.body.contains("#1e293b"));
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        // 2. İkinci GET (ve `fetch_many_cached`) sunucuya HİÇ bağlanmadan 0-RTT önbellekten döner
        let (r2, h2) = fetch_with_cache(&mut cache, &fresh_url, "GET", None, None, None, false).unwrap();
        assert!(h2);
        assert!(r2.body.contains("#1e293b"));
        let many = fetch_many_cached(&mut cache, std::slice::from_ref(&fresh_url), false);
        assert!(many[0].as_ref().unwrap().1);
        assert_eq!(hits.load(Ordering::SeqCst), 1, "Taze max-age istegi sunucuya tekrar gitmemeli");
        assert_eq!(cache.hits, 2);

        // 3. `Cache-Control: no-store` hiçbir zaman önbelleğe alınmaz (iki kez sunucuya gider)
        let (_, nh1) = fetch_with_cache(&mut cache, &nostore_url, "GET", None, None, None, false).unwrap();
        let (_, nh2) = fetch_with_cache(&mut cache, &nostore_url, "GET", None, None, None, false).unwrap();
        assert!(!nh1);
        assert!(!nh2);
        assert!(cache.get(&cache_key(&nostore_url)).is_none());
        assert_eq!(hits.load(Ordering::SeqCst), 3);

        server.join().unwrap();
    }

    #[test]
    fn test_v051_keep_alive_swr_ve_range_indirme() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        // 1. Tek TCP soketi üzerinden 3 ardışık HTTP/1.1 Keep-Alive GET isteği
        let ka_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ka_port = ka_listener.local_addr().unwrap().port();
        let accept_count = Arc::new(AtomicUsize::new(0));
        let accept_srv = Arc::clone(&accept_count);
        let ka_srv = std::thread::spawn(move || {
            let (mut stream, _) = ka_listener.accept().unwrap();
            accept_srv.fetch_add(1, Ordering::SeqCst);
            let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
            for idx in 1..=3 {
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    break;
                }
                let body = format!("Yanit-{idx}");
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nConnection: keep-alive\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(resp.as_bytes()).unwrap();
                stream.flush().unwrap();
            }
        });

        for idx in 1..=3 {
            let u = Url::parse(&format!("http://127.0.0.1:{ka_port}/p{idx}")).unwrap();
            let r = fetch(&u).unwrap();
            assert_eq!(r.body, format!("Yanit-{idx}"));
        }
        assert_eq!(
            accept_count.load(Ordering::SeqCst),
            1,
            "Uc ardisik GET tek keep-alive soketini yeniden kullanmaliydi"
        );
        ka_srv.join().unwrap();

        // 2. Cache-Control: max-age=0, stale-while-revalidate=30 -> 0-RTT bayat yanıt + arka plan yenileme
        let swr_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let swr_port = swr_listener.local_addr().unwrap().port();
        let swr_srv = std::thread::spawn(move || {
            for step in 0..2 {
                let (mut s, _) = swr_listener.accept().unwrap();
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf);
                let body = if step == 0 { "SwrV1" } else { "SwrV2" };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nCache-Control: max-age=0, stale-while-revalidate=30\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });
        let swr_url = Url::parse(&format!("http://127.0.0.1:{swr_port}/swr")).unwrap();
        let mut cache = HttpCache::new();
        let (s1, h1) = fetch_with_cache(&mut cache, &swr_url, "GET", None, None, None, false).unwrap();
        assert!(!h1);
        assert_eq!(s1.body, "SwrV1");
        let (s2, h2) = fetch_with_cache(&mut cache, &swr_url, "GET", None, None, None, false).unwrap();
        assert!(h2, "SWR penceresinde ikinci istek aninda 0-RTT donmeli");
        assert_eq!(s2.body, "SwrV1");
        let mut updated = false;
        for _ in 0..30 {
            if let Some((s3, _)) = cache.fresh_or_stale_entry(&cache_key(&swr_url))
                && s3.body == "SwrV2"
            {
                updated = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        assert!(updated, "Arka plan SWR tazelemesi SwrV2'yi yazmaliydi");
        swr_srv.join().unwrap();

        // 3. HTTP Range: bytes=5- (206 Partial Content) + cancel bayrağı ile kısmi duraklatma
        let rng_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let rng_port = rng_listener.local_addr().unwrap().port();
        let rng_srv = std::thread::spawn(move || {
            for step in 0..2 {
                let (mut s, _) = rng_listener.accept().unwrap();
                let mut buf = [0u8; 2048];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                if step == 0 {
                    assert!(req.contains("Range: bytes=5-"));
                    let resp = "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 5-9/10\r\nContent-Length: 5\r\nConnection: close\r\n\r\n56789";
                    let _ = s.write_all(resp.as_bytes());
                } else {
                    let hdr = "HTTP/1.1 200 OK\r\nContent-Length: 20\r\nConnection: close\r\n\r\nABCD";
                    let _ = s.write_all(hdr.as_bytes());
                    let _ = s.flush();
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
        });
        let rng_url = Url::parse(&format!("http://127.0.0.1:{rng_port}/part.bin")).unwrap();
        let res_206 = fetch_download_with_resume(&rng_url, None, None, false, Some(5), None, None).unwrap();
        match res_206 {
            DownloadOutcome::Complete(resp) => {
                assert_eq!(resp.status_code, 206);
                assert_eq!(resp.raw_body, b"56789");
            }
            _ => panic!("206 tamamlamaliydi"),
        }

        let cancel = AtomicBool::new(false);
        let cancel_trigger = &cancel;
        let on_prog = |got: usize, _: Option<usize>| {
            if got >= 4 {
                cancel_trigger.store(true, Ordering::Relaxed);
            }
        };
        let paused = fetch_download_with_resume(
            &rng_url,
            None,
            None,
            false,
            None,
            Some(&on_prog),
            Some(&cancel),
        )
        .unwrap();
        match paused {
            DownloadOutcome::Paused { partial_body } => {
                assert_eq!(partial_body, b"ABCD");
            }
            _ => panic!("Cancel bayragi ile Paused donmeliydi"),
        }
        rng_srv.join().unwrap();
    }

    #[test]
    fn test_v052_kalici_disk_http_onbellek() {
        use std::net::TcpListener;
        let dir = std::env::temp_dir().join(format!("anka_disk_cache_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache_file = dir.join("http_cache.tsv");

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hits_srv = std::sync::Arc::clone(&hits);
        let srv = std::thread::spawn(move || {
            for step in 0..2 {
                let (mut s, _) = listener.accept().unwrap();
                let mut buf = [0u8; 1024];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                hits_srv.fetch_add(1, Ordering::SeqCst);
                if step == 0 {
                    let body = "body { color: #2563eb; }";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nETag: \"css-v1\"\r\nCache-Control: max-age=120\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = s.write_all(resp.as_bytes());
                } else {
                    assert!(req.contains("If-None-Match: \"etag-only\""));
                    let resp = "HTTP/1.1 304 Not Modified\r\nETag: \"etag-only\"\r\nConnection: close\r\n\r\n";
                    let _ = s.write_all(resp.as_bytes());
                }
            }
        });

        let fresh_url = Url::parse(&format!("http://127.0.0.1:{port}/style.css")).unwrap();
        let etag_url = format!("http://127.0.0.1:{port}/etag.txt");
        {
            let mut c1 = HttpCache::with_disk_path(cache_file.clone());
            let (r1, hit1) =
                fetch_with_cache(&mut c1, &fresh_url, "GET", None, None, None, false).unwrap();
            assert!(!hit1);
            assert!(r1.body.contains("#2563eb"));

            c1.resolve_or_store(
                &etag_url,
                "GET",
                HttpResponse {
                    status_code: 200,
                    headers: vec![("ETag".to_string(), "\"etag-only\"".to_string())],
                    body: "EtagGovde".to_string(),
                    raw_body: b"EtagGovde".to_vec(),
                },
            );
        }

        // Yeniden açılan HttpCache hem 0-RTT max-age kaydını hem ETag kaydını diskten okumalı:
        let mut c2 = HttpCache::with_disk_path(cache_file.clone());
        let (r2, hit2) =
            fetch_with_cache(&mut c2, &fresh_url, "GET", None, None, None, false).unwrap();
        assert!(hit2, "max-age kaydi diskten 0-RTT donmeli");
        assert!(r2.body.contains("#2563eb"));
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        let etag_parsed = Url::parse(&etag_url).unwrap();
        let (r3, hit3) =
            fetch_with_cache(&mut c2, &etag_parsed, "GET", None, None, None, false).unwrap();
        assert!(hit3, "304 Not Modified diskteki govdeyi donmeli");
        assert_eq!(r3.body, "EtagGovde");

        srv.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_http_cache_if_modified_since_ve_lru_tahliye() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let lm = "Wed, 01 Dec 2026 10:00:00 GMT";
        let srv = std::thread::spawn(move || {
            for step in 0..2 {
                let (mut s, _) = listener.accept().unwrap();
                let mut buf = [0u8; 1024];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                if step == 0 {
                    let body = "LastModifiedGovde";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nLast-Modified: {lm}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = s.write_all(resp.as_bytes());
                } else {
                    assert!(
                        req.contains(&format!("If-Modified-Since: {lm}")),
                        "If-Modified-Since bekleniyordu: {req}"
                    );
                    let resp = "HTTP/1.1 304 Not Modified\r\nConnection: close\r\n\r\n";
                    let _ = s.write_all(resp.as_bytes());
                }
            }
        });

        let dir = std::env::temp_dir().join(format!("anka_lru_cache_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache_file = dir.join("http_cache.tsv");

        let mut cache = HttpCache::with_disk_path(cache_file.clone());
        let lm_url = Url::parse(&format!("http://127.0.0.1:{port}/ims.txt")).unwrap();
        let (r1, hit1) = fetch_with_cache(&mut cache, &lm_url, "GET", None, None, None, false).unwrap();
        assert!(!hit1);
        assert_eq!(r1.body, "LastModifiedGovde");

        let (r2, hit2) = fetch_with_cache(&mut cache, &lm_url, "GET", None, None, None, false).unwrap();
        assert!(hit2);
        assert_eq!(r2.body, "LastModifiedGovde");
        srv.join().unwrap();

        // LRU sınırını 2'ye çek ve 3 kayıt ekle; ilk erişilip dokunulan kayıt kalmalı, ikinci tahliye edilmeli:
        cache.clear();
        cache.set_limits(2, 2);
        for (idx, ep) in ["a", "b"].iter().enumerate() {
            let u = format!("http://127.0.0.1:{port}/{ep}");
            cache.resolve_or_store(
                &u,
                "GET",
                HttpResponse {
                    status_code: 200,
                    headers: vec![("Cache-Control".to_string(), "max-age=300".to_string())],
                    body: format!("body-{idx}"),
                    raw_body: format!("body-{idx}").into_bytes(),
                },
            );
        }
        // `a`'ya yeniden dokun ki MRU olsun; `b` LRU kalsın:
        assert!(cache.fresh_entry(&format!("http://127.0.0.1:{port}/a")).is_some());
        cache.resolve_or_store(
            &format!("http://127.0.0.1:{port}/c"),
            "GET",
            HttpResponse {
                status_code: 200,
                headers: vec![("Cache-Control".to_string(), "max-age=300".to_string())],
                body: "body-c".to_string(),
                raw_body: b"body-c".to_vec(),
            },
        );
        assert_eq!(cache.len(), 2);
        assert!(cache.get(&format!("http://127.0.0.1:{port}/a")).is_some());
        assert!(cache.get(&format!("http://127.0.0.1:{port}/b")).is_none());
        assert!(cache.get(&format!("http://127.0.0.1:{port}/c")).is_some());

        // Disk dosyasından yüklenen örnekte `a` ve `c` korunmuş olmalı:
        let reloaded = HttpCache::with_disk_path(cache_file);
        assert_eq!(reloaded.len(), 2);
        assert!(reloaded.get(&format!("http://127.0.0.1:{port}/a")).is_some());
        assert!(reloaded.get(&format!("http://127.0.0.1:{port}/c")).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_v054_samesite_alt_kaynak_ve_kisa_timeout() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        // 1. Alt kaynak SameSite bağlamı (siteler arası vs aynı site)
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let reqs_seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let reqs_srv = Arc::clone(&reqs_seen);
        let srv = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut s, _) = listener.accept().unwrap();
                let mut buf = [0u8; 1024];
                let n = s.read(&mut buf).unwrap_or(0);
                reqs_srv
                    .lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&buf[..n]).into_owned());
                let resp = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK";
                let _ = s.write_all(resp.as_bytes());
            }
        });

        let mut jar = CookieJar::new();
        let res_url = Url::parse(&format!("http://127.0.0.1:{port}/cdn.js")).unwrap();
        jar.store_header_line(&res_url, "lax_k=L; Path=/; SameSite=Lax");
        jar.store_header_line(&res_url, "strict_k=S; Path=/; SameSite=Strict");

        let mut cache = HttpCache::new();
        // Üçüncü taraf sayfa (`evil.org`) alt kaynak isteğinde Lax & Strict göndermez:
        let res1 = fetch_many_cached_with_context(
            &mut cache,
            std::slice::from_ref(&res_url),
            false,
            Some(&jar),
            Some("evil.org"),
            Some(Duration::from_secs(2)),
        );
        assert!(res1[0].is_ok());

        // Aynı site (`127.0.0.1`) cache'i atlayacak ikinci yoldan hem Lax hem Strict gönderir:
        let res_url2 = Url::parse(&format!("http://127.0.0.1:{port}/style.css")).unwrap();
        let res2 = fetch_many_cached_with_context(
            &mut cache,
            &[res_url2],
            false,
            Some(&jar),
            Some("127.0.0.1"),
            Some(Duration::from_secs(2)),
        );
        assert!(res2[0].is_ok());
        srv.join().unwrap();

        let captured = reqs_seen.lock().unwrap();
        assert!(!captured[0].contains("Cookie:"));
        assert!(captured[1].contains("Cookie: lax_k=L; strict_k=S"));

        // 2. Yanıt vermeyen yavaş soket kısa read_timeout ile çabucak kesilmeli:
        let slow_l = TcpListener::bind("127.0.0.1:0").unwrap();
        let slow_port = slow_l.local_addr().unwrap().port();
        let slow_srv = std::thread::spawn(move || {
            let (_s, _) = slow_l.accept().unwrap();
            std::thread::sleep(Duration::from_millis(600));
        });
        let slow_url = Url::parse(&format!("http://127.0.0.1:{slow_port}/yavas")).unwrap();
        let started = Instant::now();
        let slow_res = fetch_request_with_context(
            &slow_url,
            "GET",
            None,
            None,
            None,
            false,
            &[],
            None,
            false,
            Some(Duration::from_millis(180)),
        );
        assert!(slow_res.is_err());
        assert!(started.elapsed() < Duration::from_millis(550));
        slow_srv.join().unwrap();
    }

    #[test]
    fn test_v060_http_brotli_ve_deflate_yanit_acma() {
        // 1. Content-Encoding: br uncompressed RFC 7932 meta-block HTTP yaniti:
        let br_body: [u8; 9] = [0x40, 0x00, 0x10, b'H', b'E', b'L', b'L', b'O', 0x03];
        let mut raw_br = b"HTTP/1.1 200 OK\r\nContent-Encoding: br\r\n\r\n".to_vec();
        raw_br.extend_from_slice(&br_body);
        let resp_br = parse_http_response_bytes(&raw_br).unwrap();
        assert_eq!(resp_br.body, "HELLO");

        // 2. Content-Encoding: deflate (zlib sarmalayıcılı RFC 1950 stored block "OK"):
        let zlib_ok: [u8; 13] = [
            0x78, 0x9c, // zlib CMF/FLG (cmf=0x78, flg=0x9c -> mod 31 == 0)
            0x01, // bfinal=1, btype=00 (stored)
            0x02, 0x00, 0xfd, 0xff, // len=2, nlen=0xfffd
            b'O', b'K', // payload
            0x01, 0x2c, 0x00, 0x9b, // adler32 (yoksayılır)
        ];
        let mut raw_def = b"HTTP/1.1 200 OK\r\nContent-Encoding: deflate\r\n\r\n".to_vec();
        raw_def.extend_from_slice(&zlib_ok);
        let resp_def = parse_http_response_bytes(&raw_def).unwrap();
        assert_eq!(resp_def.body, "OK");
    }

    #[test]
    fn test_v070_dns_on_cozumleme_telemetri_ve_hiz_siniri() {
        // 1. Kalkan engelli alan adi DNS on-cozumlemeden elenmeli, yerel loopback IP cozulmeli:
        prefetch_dns_hosts(
            vec![
                "doubleclick.net".to_string(),
                "127.0.0.1".to_string(),
            ],
            true,
        );
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if is_dns_cached_fresh("127.0.0.1", 443) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(is_dns_cached_fresh("127.0.0.1", 443));
        assert!(!is_dns_cached_fresh("doubleclick.net", 443));

        // 2. Telemetri ve hiz siniri bayraklari tutarli calismali:
        let tel_before = network_telemetry();
        let _ = resolve_addrs_cached("127.0.0.1", 443, false).unwrap();
        let tel_after = network_telemetry();
        assert!(tel_after.dns_cache_hits > tel_before.dns_cache_hits);

        set_download_throttle_kbps(512);
        assert_eq!(download_throttle_kbps(), 512);
        set_download_throttle_kbps(0);
        assert_eq!(download_throttle_kbps(), 0);
    }
}
