// Anka Browser - Ağ Katmanı (HTTP ve TCP İstemcisi)

use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

// Bir önceki modülde yazdığımız Url paketini buraya çağırıyoruz.
// Böylece anka-net, anka-url'in parçaladığı adresleri anlayabilir.
use anka_url::Url;

pub mod cookies;
mod gzip;
pub mod shield;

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
    fetch_request_with_progress(
        url,
        method,
        post_body,
        cookies,
        cookie_override,
        shield_enabled,
        extra_headers,
        None,
    )
}

/// Akış sırasında indirme ilerlemesini (`(indirilen_bayt, Option<Content_Length>)`) raporlayarak HTTP/HTTPS isteği atar.
#[allow(clippy::too_many_arguments)]
pub fn fetch_request_with_progress(
    url: &Url,
    method: &str,
    post_body: Option<&str>,
    mut cookies: Option<&mut CookieJar>,
    cookie_override: Option<&str>,
    shield_enabled: bool,
    extra_headers: &[(&str, &str)],
    on_progress: Option<&dyn Fn(usize, Option<usize>)>,
) -> Result<HttpResponse, NetError> {
    if url.scheme == "file" {
        let resp = fetch_local_file(url)?;
        if let Some(cb) = on_progress {
            cb(resp.raw_body.len(), Some(resp.raw_body.len()));
        }
        return Ok(resp);
    }

    const MAX_REDIRECTS: usize = 5;
    let mut current_url = url.clone();
    let mut current_method = method.to_uppercase();
    let mut current_body = post_body.map(str::to_string);
    // Worker modunda (cookies == None) yönlendirme zincirindeki Set-Cookie'leri kaybetmemek için
    // ara çerezleri geçici kavanozda ve yanıt başlıkları listesinde biriktiririz.
    let mut redirect_jar = cookies.is_none().then(cookies::CookieJar::new);
    let mut redirect_set_cookies: Vec<(String, String)> = Vec::new();

    for _ in 0..=MAX_REDIRECTS {
        if shield_enabled && shield::is_blocked_url(&current_url) {
            return Err(NetError::BlockedByShield(current_url.host));
        }

        let cookie_header = cookies
            .as_deref()
            .and_then(|jar| jar.cookie_header_for(&current_url))
            .or_else(|| {
                let hop_cookies = redirect_jar
                    .as_ref()
                    .and_then(|jar| jar.cookie_header_for(&current_url));
                match (cookie_override, hop_cookies) {
                    (Some(base), Some(hop)) if !base.is_empty() => Some(format!("{base}; {hop}")),
                    (Some(base), _) if !base.is_empty() => Some(base.to_string()),
                    (_, Some(hop)) => Some(hop),
                    _ => None,
                }
            });

        // Protokole göre tek bir HTTP/1.1 veya HTTPS/TLS 1.3 isteği at:
        let mut response = if current_url.scheme == "https" {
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
                return Ok(resp);
            }
            #[cfg(not(windows))]
            {
                linux_tls::request_https_once_with_progress(
                    &current_url,
                    &current_method,
                    cookie_header.as_deref(),
                    current_body.as_deref(),
                    extra_headers,
                    on_progress,
                )?
            }
        } else {
            fetch_once_with_progress(
                &current_url,
                &current_method,
                cookie_header.as_deref(),
                current_body.as_deref(),
                extra_headers,
                on_progress,
            )?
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
        return Ok(response);
    }

    // 5 yönlendirmeyi aştıysak sonsuz döngüye girmemek için dur!
    Err(NetError::TooManyRedirects)
}

/// HTTP/1.1 istek metnine ek başlıklar (`If-None-Match`, `If-Modified-Since`) ekleyerek kurar.
pub(crate) fn build_http_request_with_headers(
    method: &str,
    url: &Url,
    cookie_header: Option<&str>,
    post_body: Option<&str>,
    accept_gzip: bool,
    extra_headers: &[(&str, &str)],
) -> String {
    let request_path = match &url.query {
        Some(q) => format!("{}?{}", url.path, q),
        None => url.path.clone(),
    };
    let mut req = format!(
        "{} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: AnkaBrowser/0.5.0 (TelekEngine)\r\nAccept: text/html,application/xhtml+xml,text/css,image/*,*/*\r\n",
        method, request_path, url.host
    );
    if accept_gzip {
        req.push_str("Accept-Encoding: gzip\r\n");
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
    req.push_str("Connection: close\r\n\r\n");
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

/// Verilen host/port için önce IPv4 adreslerini deneyerek zaman aşımlı TCP soketi açar.
pub(crate) fn connect_tcp_with_timeout(host: &str, port: u16) -> std::io::Result<TcpStream> {
    let mut addrs: Vec<SocketAddr> = (host, port).to_socket_addrs()?.collect();
    if addrs.is_empty() {
        return Err(std::io::Error::new(
            ErrorKind::AddrNotAvailable,
            "DNS sonucu bos dondu",
        ));
    }
    addrs.sort_by_key(|a| u8::from(!a.is_ipv4()));
    let timeout = Duration::from_secs(6);
    let mut last_err = None;
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(stream) => {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(12)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(8)));
                return Ok(stream);
            }
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.unwrap_or_else(|| {
        std::io::Error::new(ErrorKind::TimedOut, "TCP baglanti zaman asimi")
    }))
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

/// Verilen `Url` adresine TCP üzerinden tek bir HTTP/1.1 (`GET`/`POST`) isteği atar
/// ve sunucudan dönen yanıtı `HttpResponse` paketi olarak döndürür.
fn fetch_once_with_progress(
    url: &Url,
    method: &str,
    cookie_header: Option<&str>,
    post_body: Option<&str>,
    extra_headers: &[(&str, &str)],
    on_progress: Option<&dyn Fn(usize, Option<usize>)>,
) -> Result<HttpResponse, NetError> {
    if url.scheme != "http" {
        return Err(NetError::UnsupportedScheme(url.scheme.clone()));
    }

    let port = match url.effective_port() {
        Some(p) => p,
        None => return Err(NetError::MissingPort),
    };

    let mut stream = connect_tcp_with_timeout(url.host.as_str(), port)?;
    let request =
        build_http_request_with_headers(method, url, cookie_header, post_body, false, extra_headers);
    stream.write_all(request.as_bytes())?;

    let mut raw_response = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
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
            Err(e)
                if !raw_response.is_empty()
                    && matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
            {
                break;
            }
            Err(e) => return Err(e.into()),
        }
    }

    parse_http_response_bytes(&raw_response)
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

/// `Cache-Control` başlıklarından `(no_store, fresh_max_age_secs)` bilgisini ayrıştırır.
fn parse_cache_control(resp: &HttpResponse) -> (bool, Option<u64>) {
    let mut no_store = false;
    let mut must_revalidate = false;
    let mut max_age: Option<u64> = None;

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
                        must_revalidate = true;
                    } else {
                        max_age = Some(secs.min(31_536_000));
                    }
                }
            }
        }
    }

    if no_store {
        return (true, None);
    }
    if must_revalidate {
        return (false, None);
    }
    (false, max_age)
}

/// Önbelleğe alınmış bir HTTP yanıtı (`ETag`, `Last-Modified` ve/veya `Cache-Control: max-age` tazelik süresiyle).
#[derive(Debug, Clone)]
pub struct CachedEntry {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub expires_at: Option<std::time::Instant>,
    pub response: HttpResponse,
}

/// Tarayıcı sekmesi/işçisi için bellek içi HTTP önbelleği (`max-age` 0-RTT tazelik + `304 Not Modified`).
#[derive(Debug, Default, Clone)]
pub struct HttpCache {
    entries: std::collections::HashMap<String, CachedEntry>,
    pub hits: u64,
    pub misses: u64,
}

impl HttpCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// URL önbellekteyse ve `Cache-Control: max-age` süresi henüz dolmadıysa ağ isteği atmadan doğrudan kopya döndürür.
    pub fn fresh_entry(&mut self, url: &str) -> Option<HttpResponse> {
        let expired_or_missing = match self.entries.get(url) {
            Some(entry) => match entry.expires_at {
                Some(exp) if std::time::Instant::now() < exp => {
                    self.hits += 1;
                    return Some(entry.response.clone());
                }
                _ => false,
            },
            None => true,
        };
        if !expired_or_missing
            && let Some(entry) = self.entries.get_mut(url)
        {
            entry.expires_at = None;
        }
        None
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
    /// değilse (`2xx` + `ETag`/`Last-Modified` veya `max-age > 0`) önbelleğe alır ve `(response, false)` döndürür.
    pub fn resolve_or_store(
        &mut self,
        url: &str,
        method: &str,
        response: HttpResponse,
    ) -> (HttpResponse, bool) {
        if !method.eq_ignore_ascii_case("GET") {
            return (response, false);
        }

        let (no_store, max_age) = parse_cache_control(&response);

        if response.status_code == 304
            && let Some(cached) = self.entries.get_mut(url)
        {
            if no_store {
                self.entries.remove(url);
                self.misses += 1;
                return (response, false);
            }
            if let Some(new_etag) = response.get_header("etag") {
                cached.etag = Some(new_etag.to_string());
            }
            if let Some(new_lm) = response.get_header("last-modified") {
                cached.last_modified = Some(new_lm.to_string());
            }
            if let Some(secs) = max_age {
                cached.expires_at =
                    Some(std::time::Instant::now() + std::time::Duration::from_secs(secs));
            }
            self.hits += 1;
            return (cached.response.clone(), true);
        }

        self.misses += 1;
        if no_store {
            self.entries.remove(url);
            return (response, false);
        }

        if (200..=299).contains(&response.status_code) {
            let etag = response.get_header("etag").map(str::to_string);
            let last_modified = response.get_header("last-modified").map(str::to_string);
            let expires_at =
                max_age.map(|secs| std::time::Instant::now() + std::time::Duration::from_secs(secs));
            if etag.is_some() || last_modified.is_some() || expires_at.is_some() {
                self.entries.insert(
                    url.to_string(),
                    CachedEntry {
                        etag,
                        last_modified,
                        expires_at,
                        response: response.clone(),
                    },
                );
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

/// `HttpCache` tazelik (`max-age`) + doğrulama (`If-None-Match` -> `304 Not Modified`) desteğiyle HTTP/HTTPS isteği atar.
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
        && let Some(fresh) = cache.fresh_entry(&url_str)
    {
        return Ok((fresh, true));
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
    if urls.is_empty() {
        return Vec::new();
    }

    let mut fresh_hits: Vec<Option<HttpResponse>> = Vec::with_capacity(urls.len());
    type NetFetchJob = (usize, String, Vec<(&'static str, String)>);
    let mut net_jobs: Vec<NetFetchJob> = Vec::new();

    for (idx, u) in urls.iter().enumerate() {
        let key = cache_key(u);
        if let Some(fresh) = cache.fresh_entry(&key) {
            fresh_hits.push(Some(fresh));
        } else {
            let hdrs = cache.conditional_headers(&key);
            fresh_hits.push(None);
            net_jobs.push((idx, key, hdrs));
        }
    }

    let net_results: Vec<Result<HttpResponse, NetError>> = if net_jobs.is_empty() {
        Vec::new()
    } else {
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(net_jobs.len());
            for (idx, _, cond) in &net_jobs {
                let url = &urls[*idx];
                handles.push(scope.spawn(move || {
                    let cond_refs: Vec<(&str, &str)> =
                        cond.iter().map(|(k, v)| (*k, v.as_str())).collect();
                    fetch_request_with_headers(
                        url,
                        "GET",
                        None,
                        None,
                        None,
                        shield_enabled,
                        &cond_refs,
                    )
                }));
            }
            handles
                .into_iter()
                .map(|h| match h.join() {
                    Ok(res) => res,
                    Err(_) => Err(NetError::InvalidResponse),
                })
                .collect()
        })
    };

    let mut out: Vec<Option<Result<(HttpResponse, bool), NetError>>> = fresh_hits
        .into_iter()
        .map(|opt| opt.map(|resp| Ok((resp, true))))
        .collect();

    for ((idx, key, _), res) in net_jobs.into_iter().zip(net_results) {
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

    // 4B. ADIM: Eğer sunucu veriyi `Content-Encoding: gzip` ile sıkıştırıp gönderdiyse
    // saf Rust GZIP/DEFLATE açıcımızla (`gzip::decompress_gzip`) aç!
    let is_gzip = headers.iter().any(|(k, v)| {
        k.eq_ignore_ascii_case("content-encoding") && v.to_lowercase().contains("gzip")
    });
    let final_raw_body = if is_gzip {
        gzip::decompress_gzip(&unchunked_body).unwrap_or(unchunked_body)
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
}
