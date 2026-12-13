// Anka Browser - İşletim Sisteminden Bağımsız Ortak Tarayıcı Durumu (BrowserState)
// Çok Süreçli (Multi-Process) Sekme İzolasyonu, Anka Kalkan, Kalıcı Yer İmleri, Geçmiş & Çerezler,
// DevTools, Sayfa İçi Arama (Ctrl+F), Yakınlaştırma (Zoom) ve Canlı HTML `<form>` / `<textarea>` Yönetimi (v0.3.4)

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{SystemTime, UNIX_EPOCH};

use anka_net::cookies::CookieJar;
use anka_net::hsts::{HstsStore, default_hsts_path};
use anka_net::{download_throttle_kbps, network_telemetry, set_download_throttle_kbps};
use anka_paint::PaintCommand;
use anka_url::Url;

use crate::process_ipc::{
    RenderSnapshot, TabWorkerClient, decode_hex_string, encode_hex,
};
use crate::search_index::LocalSearchIndex;
use crate::{extract_form_field, html_escape, normalize_address, storage_origin_from_url};

/// Sekme yakınlaştırma (`Ctrl+` / `Ctrl-` / `Ctrl+0`) adım tablosu (%)
const ZOOM_LEVELS: &[u32] = &[50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200];

/// Kullanıcının web sayfası tuvaline tıkladığında tetiklenebilecek eylem türleri:
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClickAction {
    /// Bir `<a href="...">` linkine veya GET `<form>` gönder butonuna tıklandı -> yeni adrese git!
    Navigate(String),
    /// Bir `method="POST"` `<form>` gönderildi -> gövdeyle POST isteği at!
    SubmitPost { url: String, body: String },
    /// Bir `<button onclick="...">` butonuna veya `<input>` kutusuna tıklandı -> ekran yeniden çizilmeli!
    Redraw,
    /// Boş bir yere tıklandı
    None,
}

/// Fare imlecinin web tuvali üzerindeki OS imleç görünümü:
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorKind {
    Default,
    Pointer,
    Text,
}

/// Arka planda asenkron yüklenen sayfa görevi (`TabState` sekme kilitlemeden indirir):
struct PendingNavLoad {
    clean_url: String,
    requested_vw: u32,
    rx: Mutex<mpsc::Receiver<(u64, TabWorkerClient, RenderSnapshot)>>,
}

/// Açık sekmeler arasında hızlı arama (`Ctrl+Shift+A`) sonucu:
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabSearchHit {
    pub index: usize,
    pub title: String,
    pub url: String,
    pub is_active: bool,
    pub pinned: bool,
    pub incognito: bool,
}

/// Tek bir tarayıcı sekmesinin (Tab) bağımsız canlı durumunu tutan veri yapısı:
/// Her sekme kendi izole `--renderer-worker` işçi sürecine (`worker`) sahiptir!
pub struct TabState {
    /// Bu sekmede açık olan sayfanın tam adresi
    pub current_url: String,
    /// İzole işçi süreçten gelen son çizim ve durum anlık görüntüsü
    pub page: RenderSnapshot,
    /// Bu sekmeye ait izole OS alt süreci (Renderer Process) istemcisi
    pub worker: TabWorkerClient,
    /// Şu an arka planda yüklenmekte olan hedef adres (`None` ise sekme boşta)
    pub loading_url: Option<String>,
    /// Animasyonlu yüklenme göstergesi adım sayacı
    pub loading_tick: u8,
    /// İptal edilen eski istekleri ayırt eden artan navigasyon kimliği
    nav_seq: u64,
    /// Arka plan sayfa yükleme kanalı
    pending_load: Option<PendingNavLoad>,
    /// Bu sekmenin kendi Geri (`<-`) geçmişi yığını
    pub history: Vec<String>,
    /// Bu sekmenin kendi İleri (`->`) geçmişi yığını
    pub forward_history: Vec<String>,
    /// Bu sekmenin dikey kaydırma miktarı (piksel)
    pub scroll_y: i32,
    /// Şu an klavye odağında (focus) olan `<input name="...">` alanının adı (varsa)
    pub focused_input: Option<String>,
    /// `Tab` / `Shift+Tab` ile sayfa üzerinde odaklanan etkileşimli öğenin `display_list` indeksi
    pub focused_nav_cmd: Option<usize>,
    /// Bu sekmedeki `<input name="...">` kutularına kullanıcının yazdığı metinler
    pub input_values: HashMap<String, String>,
    /// Odaklı `<input>`/`<textarea>` içindeki metin imleci karakter konumu
    pub input_cursor: usize,
    /// Odaklı `<input>`/`<textarea>` kısmi metin seçiminin başlangıç (anchor) karakter konumu
    pub input_sel_anchor: Option<usize>,
    /// Odaklı `<input>`/`<textarea>` metninin tamamı seçili mi (`Ctrl+A`)?
    pub input_selected_all: bool,
    /// Bu sekme sabitlenmiş (pinned) mi?
    pub pinned: bool,
    /// Bu sekme gizli gezinti (`Incognito`) modunda mı açıldı?
    pub incognito: bool,
    /// Sekmeye özel yakınlaştırma oranı (%50 ..= %200, varsayılan %100)
    pub zoom_percent: u32,
    /// `Ctrl+F` sayfa içi arama çubuğu açık mı?
    pub find_open: bool,
    /// `Ctrl+F` arama sorgu metni
    pub find_query: String,
    /// Arama sorgusuyla eşleşen `display_list` komut indisleri
    pub find_matches: Vec<usize>,
    /// Aktif vurgulu eşleşmenin `find_matches` içindeki sırası
    pub find_active: usize,
    /// Fare imlecinin üzerinde bulunduğu `:hover` stilli `PaintCommand` indeksi
    pub hovered_cmd: Option<usize>,
    /// Fare imlecinin üzerinde bulunduğu bağlantı (`<a href="...">`) tam hedef URL'si
    pub hovered_href: Option<String>,
    /// Okuma Modu (`F9`) açıldıysa geri dönülecek orijinal sayfa adresi
    pub reader_original_url: Option<String>,
}

/// Kullanıcının kaydettiği tek bir Yer İmi (Bookmark) kaydı:
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
    pub folder: String,
}

/// Ziyaret edilen tek bir sayfa geçmişi kaydı (`history.tsv`):
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub title: String,
    pub url: String,
    pub visited_epoch: u64,
}

const MAX_HISTORY_ENTRIES: usize = 200;
const MAX_CLOSED_TABS: usize = 20;
const MAX_DOWNLOADS: usize = 50;

/// İndirilen veya dışa aktarılan tek bir dosya kaydı (`downloads.tsv`):
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadEntry {
    pub filename: String,
    pub url: String,
    pub size_bytes: usize,
    pub saved_path: String,
    pub downloaded_epoch: u64,
    pub status: String,
    pub sha256_hex: String,
}

/// Tarayıcının kalıcı kullanıcı ayarları (`settings.tsv`):
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserSettings {
    pub search_engine: String,
    pub home_url: String,
    pub default_shield: bool,
    pub theme: String,
    pub show_bookmarks_bar: bool,
}

impl Default for BrowserSettings {
    fn default() -> Self {
        Self {
            search_engine: "duckduckgo".to_string(),
            home_url: "http://anka.local/hosgeldiniz".to_string(),
            default_shield: true,
            theme: "light".to_string(),
            show_bookmarks_bar: true,
        }
    }
}

/// Kapatılan bir sekmenin (`Ctrl+Shift+T` ile geri açılabilmesi için) saklanan durumu:
#[derive(Debug, Clone)]
struct ClosedTabRecord {
    url: String,
    history: Vec<String>,
    forward_history: Vec<String>,
    scroll_y: i32,
    zoom_percent: u32,
}

/// Tüm açık sekmeleri (`tabs`), aktif sekme indeksini (`active_tab`) ve
/// diskte kalıcı olarak saklanan yer imleri, çerezler ve gezinme geçmişini yöneten ana tarayıcı durumu:
/// İç kaydırma çubuğu (`overflow: auto | scroll`) sürükleme durumu:
#[derive(Debug, Clone)]
struct ScrollbarDragState {
    key: String,
    track_top_ly: f64,
    track_h: f64,
    thumb_h: f64,
    grab_off_ly: f64,
    max_scroll: i32,
}

#[derive(Debug, Clone, Copy)]
pub struct MainScrollbarGeom {
    pub track_x: i32,
    pub track_w: i32,
    pub track_top: f64,
    pub track_h: f64,
    pub thumb_y: f64,
    pub thumb_h: f64,
    pub max_scroll: i32,
}

type RawFetchResult = Result<(String, Vec<u8>, String), String>;

struct PendingDownloadTask {
    entry_idx: usize,
    paused: bool,
    cancel: Arc<AtomicBool>,
    bytes_received: Arc<AtomicUsize>,
    total_bytes: Arc<AtomicUsize>,
    started_at: std::time::Instant,
    rx: Mutex<mpsc::Receiver<RawFetchResult>>,
}

/// Ana tarayıcı penceresinin tüm sekmelerini, aktif sekme indeksini, yer imlerini,
/// indirme yöneticisini ve ayarlarını tutan merkezi durum yapısı (`BrowserState`):
pub struct BrowserState {
    pub tabs: Vec<TabState>,
    pub active_tab: usize,
    pub bookmarks: Vec<Bookmark>,
    pub history_entries: Vec<HistoryEntry>,
    pub downloads: Vec<DownloadEntry>,
    pub viewport_width: u32,
    pub viewport_height: u32,
    /// Anka Kalkan (Reklam & İzleyici Engelleyici) açık mı?
    pub shield_enabled: bool,
    /// Anka Kalkan site bazlı muafiyet listesi (`shield_exceptions.tsv`)
    pub shield_exceptions: HashSet<String>,
    /// Tüm sekmeler arasında paylaşılan oturum ve HTTP çerez kavanozu
    pub cookies: CookieJar,
    /// Gizli sekmelere özgü yalnızca bellek içi çerez kavanozu (`cookies.tsv`'ye yazılmaz)
    pub incognito_cookies: CookieJar,
    /// Origin bazlı kalıcı `localStorage` depoları (`local_storage.tsv`)
    pub local_storage: HashMap<String, BTreeMap<String, String>>,
    /// Gizli sekmelere özgü bellek içi `localStorage` deposu (`local_storage.tsv`'ye yazılmaz)
    pub incognito_local_storage: HashMap<String, BTreeMap<String, String>>,
    /// Kapatılan sekmeler yığını (`Ctrl+Shift+T` ile son kapatılanı geri açmak için)
    closed_tabs: Vec<ClosedTabRecord>,
    /// Yer imlerinin kaydedileceği dosya yolu (`None` ise disk kaydı yapılmaz — test izolasyonu için)
    bookmarks_file: Option<PathBuf>,
    /// Kalıcı çerezlerin kaydedileceği dosya yolu (`None` ise disk kaydı yapılmaz)
    cookies_file: Option<PathBuf>,
    /// Ziyaret geçmişinin kaydedileceği dosya yolu (`None` ise disk kaydı yapılmaz)
    history_file: Option<PathBuf>,
    /// İndirme geçmişinin kaydedileceği TSV dosyası (`None` ise disk kaydı yapılmaz)
    downloads_file: Option<PathBuf>,
    /// İndirilen / dışa aktarılan dosyaların kaydedileceği klasör
    downloads_dir: Option<PathBuf>,
    /// Kalıcı `localStorage` verilerinin kaydedileceği TSV dosyası (`None` ise diske yazılmaz)
    local_storage_file: Option<PathBuf>,
    /// Tarayıcı ayarları (`http://anka.local/ayarlar` -> `settings.tsv`)
    pub settings: BrowserSettings,
    /// Ayarların kaydedileceği TSV dosyası (`None` ise disk kaydı yapılmaz)
    settings_file: Option<PathBuf>,
    /// Site bazlı Anka Kalkan muafiyet dosyası (`shield_exceptions.tsv`)
    shield_exceptions_file: Option<PathBuf>,
    /// RFC 6797 HSTS (`Strict-Transport-Security`) kalıcı HTTPS yükseltme deposu
    pub hsts: HstsStore,
    hsts_file: Option<PathBuf>,
    /// Yerel ters indeks arama veritabanı (`http://anka.local/ara` — gizli sekmeler hariç)
    pub search_index: LocalSearchIndex,
    search_index_file: Option<PathBuf>,
    /// Açık ve kapalı sekmelerin kaydedileceği oturum kurtarma dosyası (`session.tsv`)
    session_file: Option<PathBuf>,
    suppress_session_persist: bool,
    pending_downloads: Vec<PendingDownloadTask>,
    /// Son indirilen dosya bildirimi (kapatılana dek gösterilir)
    pub download_notice: Option<String>,
    /// Adres çubuğu güvenlik rozetine tıklanınca açılan site bilgi özeti çubuğu açık mı?
    pub site_info_open: bool,
    /// Fare ile sürüklenen iç kaydırma çubuğu durumu
    scrollbar_drag: Option<ScrollbarDragState>,
    /// Fare ile sürüklenen ana pencere dikey kaydırma çubuğu durumu `(track_top, track_h, thumb_h, grab_off_cy, max_scroll)`
    main_scrollbar_drag: Option<(f64, f64, f64, f64, i32)>,
    /// Fare ile `<input>` üzerinde sürüklenen metin seçimi başlangıç noktası (`(input_name, layout_x)`)
    input_drag_start_x: Option<(String, i32)>,
}

fn default_config_file(filename: &str) -> Option<PathBuf> {
    if let Ok(appdata) = std::env::var("APPDATA")
        && !appdata.trim().is_empty()
    {
        return Some(PathBuf::from(appdata).join("anka-browser").join(filename));
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return Some(
            PathBuf::from(home)
                .join(".config")
                .join("anka-browser")
                .join(filename),
        );
    }
    None
}

/// İşletim sistemine uygun standart kalıcı yer imleri dosyası yolunu döndürür:
pub fn default_bookmarks_path() -> Option<PathBuf> {
    default_config_file("bookmarks.tsv")
}

/// İşletim sistemine uygun standart kalıcı çerez dosyası yolunu döndürür:
pub fn default_cookies_path() -> Option<PathBuf> {
    default_config_file("cookies.tsv")
}

/// İşletim sistemine uygun standart kalıcı gezinme geçmişi dosyası yolunu döndürür:
pub fn default_history_path() -> Option<PathBuf> {
    default_config_file("history.tsv")
}

/// İşletim sistemine uygun standart indirme geçmişi (`downloads.tsv`) dosya yolunu döndürür:
pub fn default_downloads_path() -> Option<PathBuf> {
    default_config_file("downloads.tsv")
}

/// İndirilen dosyaların kaydedileceği varsayılan klasör yolunu döndürür:
pub fn default_downloads_dir() -> Option<PathBuf> {
    default_config_file("downloads")
}

/// Origin bazlı kalıcı `localStorage` (`local_storage.tsv`) dosya yolunu döndürür:
pub fn default_local_storage_path() -> Option<PathBuf> {
    default_config_file("local_storage.tsv")
}

/// Tarayıcı ayarları (`settings.tsv`) dosya yolunu döndürür:
pub fn default_settings_path() -> Option<PathBuf> {
    default_config_file("settings.tsv")
}

/// Açık ve kapatılmış sekmelerin oturum kurtarma (`session.tsv`) dosya yolunu döndürür:
pub fn default_session_path() -> Option<PathBuf> {
    default_config_file("session.tsv")
}

/// Site bazlı Anka Kalkan muafiyet (`shield_exceptions.tsv`) dosya yolunu döndürür:
pub fn default_shield_exceptions_path() -> Option<PathBuf> {
    default_config_file("shield_exceptions.tsv")
}

/// Yerel HTML arama ters indeksi (`search_index.tsv`) dosya yolunu döndürür:
pub fn default_search_index_path() -> Option<PathBuf> {
    default_config_file("search_index.tsv")
}

fn serialize_shield_exceptions(hosts: &HashSet<String>) -> String {
    let mut sorted: Vec<&str> = hosts.iter().map(String::as_str).collect();
    sorted.sort_unstable();
    let mut out = String::new();
    for h in sorted {
        let clean = h.trim().to_ascii_lowercase();
        if !clean.is_empty() {
            out.push_str(&clean);
            out.push('\n');
        }
    }
    out
}

fn deserialize_shield_exceptions(raw: &str) -> HashSet<String> {
    raw.lines()
        .map(|l| l.trim().to_ascii_lowercase())
        .filter(|h| !h.is_empty() && !h.starts_with('#'))
        .collect()
}

fn shield_host_key(raw_url: &str) -> Option<String> {
    let parsed = Url::parse(raw_url.trim()).ok()?;
    if !matches!(parsed.scheme.as_str(), "http" | "https") {
        return None;
    }
    let host = parsed.host.trim().to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

fn anchor_y_for_url(url: &str, anchors: &[(String, u32)]) -> Option<u32> {
    let (_, raw_frag) = url.split_once('#')?;
    let frag = raw_frag.trim();
    if frag.is_empty() {
        return None;
    }
    anchors
        .iter()
        .find(|(k, _)| k == frag)
        .map(|(_, y)| *y)
}

fn extract_tag_attr_ci(tag_inner: &str, attr_name: &str) -> Option<String> {
    let lower = tag_inner.to_ascii_lowercase();
    let bytes = tag_inner.as_bytes();
    let needle = format!("{attr_name}=");
    let mut idx = 0usize;
    while let Some(rel) = lower[idx..].find(&needle) {
        let pos = idx + rel;
        let prev_ok = pos == 0
            || bytes[pos - 1].is_ascii_whitespace()
            || bytes[pos - 1] == b'<';
        if prev_ok {
            let val_start = pos + needle.len();
            let rest = tag_inner[val_start..].trim_start();
            if let Some(after_q) = rest.strip_prefix('"') {
                if let Some(end_q) = after_q.find('"') {
                    return Some(anka_html::decode_html_entities(&after_q[..end_q]));
                }
            } else if let Some(after_q) = rest.strip_prefix('\'') {
                if let Some(end_q) = after_q.find('\'') {
                    return Some(anka_html::decode_html_entities(&after_q[..end_q]));
                }
            } else {
                let end_u = rest
                    .find(|c: char| c.is_ascii_whitespace() || c == '>')
                    .unwrap_or(rest.len());
                return Some(anka_html::decode_html_entities(&rest[..end_u]));
            }
        }
        idx = pos + 1;
    }
    None
}

/// Chrome/Firefox/Edge/Anka dışa aktarımlarındaki Netscape `bookmarks.html` dosyasını çözümler.
pub fn parse_netscape_bookmarks_html(raw: &str) -> Vec<Bookmark> {
    let mut out = Vec::new();
    let mut folder_stack: Vec<String> = Vec::new();
    let mut pending_folder: Option<String> = None;
    let mut cur_href: Option<String> = None;
    let mut cur_text = String::new();
    let mut in_h3 = false;
    let mut h3_text = String::new();

    let mut pos = 0usize;
    let bytes = raw.as_bytes();
    while pos < raw.len() {
        let Some(lt_rel) = raw[pos..].find('<') else {
            let chunk = &raw[pos..];
            if cur_href.is_some() {
                cur_text.push_str(chunk);
            } else if in_h3 {
                h3_text.push_str(chunk);
            }
            break;
        };
        if lt_rel > 0 {
            let chunk = &raw[pos..pos + lt_rel];
            if cur_href.is_some() {
                cur_text.push_str(chunk);
            } else if in_h3 {
                h3_text.push_str(chunk);
            }
        }
        let tag_start = pos + lt_rel + 1;
        let Some(gt_rel) = raw[tag_start..].find('>') else {
            break;
        };
        let tag_inner = &raw[tag_start..tag_start + gt_rel];
        pos = tag_start + gt_rel + 1;
        // Skip comments if any
        if tag_inner.starts_with("!--") {
            continue;
        }
        let trimmed = tag_inner.trim();
        let name = trimmed
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_end_matches('/')
            .to_ascii_lowercase();

        match name.as_str() {
            "h3" => {
                in_h3 = true;
                h3_text.clear();
            }
            "/h3" => {
                if in_h3 {
                    let clean = anka_html::decode_html_entities(&h3_text).trim().to_string();
                    if !clean.is_empty() {
                        pending_folder = Some(clean);
                    }
                    in_h3 = false;
                    h3_text.clear();
                }
            }
            "dl" => {
                folder_stack.push(pending_folder.take().unwrap_or_default());
            }
            "/dl" => {
                folder_stack.pop();
            }
            "a" => {
                if let Some(href) = extract_tag_attr_ci(tag_inner, "href") {
                    let h = href.trim().to_string();
                    if h.starts_with("http://")
                        || h.starts_with("https://")
                        || h.starts_with("file://")
                    {
                        cur_href = Some(h);
                        cur_text.clear();
                    }
                }
            }
            "/a" => {
                if let Some(href) = cur_href.take() {
                    let title_decoded = anka_html::decode_html_entities(&cur_text)
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ");
                    let folder = folder_stack
                        .iter()
                        .rev()
                        .find(|s| !s.trim().is_empty())
                        .cloned()
                        .unwrap_or_else(|| "Genel".to_string());
                    out.push(Bookmark {
                        title: if title_decoded.is_empty() {
                            href.clone()
                        } else {
                            title_decoded
                        },
                        url: href,
                        folder,
                    });
                    cur_text.clear();
                }
            }
            _ => {
                let _ = bytes;
            }
        }
    }
    out
}

fn serialize_session(
    active_tab: usize,
    tabs: &[TabState],
    closed_tabs: &[ClosedTabRecord],
) -> String {
    let mut mapped_active = 0usize;
    let mut tab_lines = Vec::new();
    let mut kept_idx = 0usize;
    for (idx, t) in tabs.iter().enumerate() {
        if t.incognito {
            continue;
        }
        if idx == active_tab {
            mapped_active = kept_idx;
        }
        let u = if t.current_url.is_empty() {
            t.loading_url.as_deref().unwrap_or("")
        } else {
            t.current_url.as_str()
        };
        let clean = u.replace(['\t', '\r', '\n'], "");
        if !clean.is_empty() {
            tab_lines.push(format!(
                "TAB\t{}\t{}\t{}\n",
                u8::from(t.pinned),
                t.zoom_percent.clamp(50, 200),
                clean
            ));
            kept_idx += 1;
        }
    }
    let mut out = format!("ACTIVE\t{mapped_active}\n");
    for line in tab_lines {
        out.push_str(&line);
    }
    for c in closed_tabs {
        let clean = c.url.replace(['\t', '\r', '\n'], "");
        if !clean.is_empty() {
            out.push_str(&format!(
                "CLOSED\t{}\t{}\n",
                c.zoom_percent.clamp(50, 200),
                clean
            ));
        }
    }
    out
}

fn deserialize_session(raw: &str) -> (usize, Vec<(String, bool, u32)>, Vec<ClosedTabRecord>) {
    let mut active_tab = 0usize;
    let mut tabs = Vec::new();
    let mut closed = Vec::new();
    for line in raw.lines() {
        let parts: Vec<&str> = line.splitn(4, '\t').collect();
        match parts.as_slice() {
            ["ACTIVE", idx_s] => {
                if let Ok(idx) = idx_s.trim().parse::<usize>() {
                    active_tab = idx;
                }
            }
            ["TAB", pin_s, zoom_s, url_s] => {
                let u = url_s.trim();
                if !u.is_empty() && tabs.len() < 5 {
                    let pinned = pin_s.trim() == "1";
                    let zoom = zoom_s.trim().parse::<u32>().unwrap_or(100).clamp(50, 200);
                    tabs.push((u.to_string(), pinned, zoom));
                }
            }
            ["CLOSED", zoom_s, url_s] => {
                let u = url_s.trim();
                if !u.is_empty() && closed.len() < MAX_CLOSED_TABS {
                    let zoom = zoom_s.trim().parse::<u32>().unwrap_or(100).clamp(50, 200);
                    closed.push(ClosedTabRecord {
                        url: u.to_string(),
                        history: Vec::new(),
                        forward_history: Vec::new(),
                        scroll_y: 0,
                        zoom_percent: zoom,
                    });
                }
            }
            _ => {}
        }
    }
    (active_tab, tabs, closed)
}

pub fn serialize_settings(s: &BrowserSettings) -> String {
    format!(
        "search_engine\t{}\nhome_url\t{}\ndefault_shield\t{}\ntheme\t{}\nbookmarks_bar\t{}\n",
        s.search_engine.replace(['\t', '\r', '\n'], ""),
        s.home_url.replace(['\t', '\r', '\n'], ""),
        u8::from(s.default_shield),
        s.theme.replace(['\t', '\r', '\n'], ""),
        u8::from(s.show_bookmarks_bar),
    )
}

pub fn deserialize_settings(raw: &str) -> BrowserSettings {
    let mut s = BrowserSettings::default();
    for line in raw.lines() {
        let Some((k, v)) = line.split_once('\t') else {
            continue;
        };
        let val = v.trim();
        match k.trim() {
            "search_engine"
                if matches!(val, "duckduckgo" | "wikipedia_tr" | "google" | "bing") =>
            {
                s.search_engine = val.to_string();
            }
            "home_url" if !val.is_empty() => {
                s.home_url = normalize_address(val);
            }
            "default_shield" => {
                s.default_shield = val != "0" && !val.eq_ignore_ascii_case("false");
            }
            "theme" if matches!(val, "light" | "dark") => {
                s.theme = val.to_string();
            }
            "bookmarks_bar" => {
                s.show_bookmarks_bar = val != "0" && !val.eq_ignore_ascii_case("false");
            }
            _ => {}
        }
    }
    s
}

pub fn serialize_local_storage(map: &HashMap<String, BTreeMap<String, String>>) -> String {
    let mut out = String::new();
    let mut origins: Vec<&String> = map.keys().collect();
    origins.sort();
    for origin in origins {
        if let Some(kv) = map.get(origin) {
            for (k, v) in kv {
                out.push_str(&format!(
                    "{}\t{}\t{}\n",
                    encode_hex(origin.as_bytes()),
                    encode_hex(k.as_bytes()),
                    encode_hex(v.as_bytes())
                ));
            }
        }
    }
    out
}

pub fn deserialize_local_storage(raw: &str) -> HashMap<String, BTreeMap<String, String>> {
    let mut map: HashMap<String, BTreeMap<String, String>> = HashMap::new();
    for line in raw.lines() {
        let mut it = line.splitn(3, '\t');
        let (Some(oh), Some(kh), Some(vh)) = (it.next(), it.next(), it.next()) else {
            continue;
        };
        if let (Some(orig), Some(k), Some(v)) = (
            decode_hex_string(oh),
            decode_hex_string(kh),
            decode_hex_string(vh),
        ) && !orig.is_empty()
        {
            map.entry(orig).or_default().insert(k, v);
        }
    }
    map
}

fn sanitize_filename(raw: &str) -> String {
    let clean: String = raw
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\t' | '\r' | '\n' => '_',
            _ => c,
        })
        .collect();
    let trimmed = clean.trim().trim_matches('.');
    if trimmed.is_empty() {
        "anka-indirme.html".to_string()
    } else {
        trimmed.chars().take(80).collect()
    }
}

/// Saf Rust ile FIPS 180-4 SHA-256 özeti (küçük harf onaltılık dize) üretir.
pub fn compute_sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for block in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(delta);
        }
    }

    let mut hex = String::with_capacity(64);
    for word in h {
        hex.push_str(&format!("{word:08x}"));
    }
    hex
}

/// Dosya boyutunu insan tarafından okunabilir `B / KB / MB` özetine biçimlendirir.
pub fn format_human_bytes(size: usize) -> String {
    if size < 1024 {
        format!("{size} B")
    } else if size < 1024 * 1024 {
        format!("{:.1} KB", size as f64 / 1024.0)
    } else {
        format!("{:.2} MB", size as f64 / (1024.0 * 1024.0))
    }
}

/// İndirme hızını (`KB/s` veya `MB/s`) ve biliniyorsa tahmini kalan süreyi (`~Xs`) biçimlendirir.
pub fn format_speed_and_eta(bytes_per_sec: usize, eta_secs: Option<u64>) -> String {
    let speed = format!("{}/sn", format_human_bytes(bytes_per_sec));
    match eta_secs {
        Some(secs) if secs >= 60 => format!("{speed} | ~{}dk {}sn", secs / 60, secs % 60),
        Some(secs) => format!("{speed} | ~{secs}sn"),
        None => speed,
    }
}

pub fn serialize_downloads(entries: &[DownloadEntry]) -> String {
    let mut out = String::new();
    for d in entries {
        let fn_c = d.filename.replace(['\t', '\r', '\n'], " ");
        let url_c = d.url.replace(['\t', '\r', '\n'], "");
        let path_c = d.saved_path.replace(['\t', '\r', '\n'], "");
        let st_c = d.status.replace(['\t', '\r', '\n'], " ");
        let sha_c = if d.sha256_hex.trim().is_empty() {
            "-".to_string()
        } else {
            d.sha256_hex.replace(['\t', '\r', '\n'], "")
        };
        out.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            d.downloaded_epoch, d.size_bytes, fn_c, url_c, path_c, st_c, sha_c
        ));
    }
    out
}

pub fn deserialize_downloads(raw: &str) -> Vec<DownloadEntry> {
    let mut list = Vec::new();
    for line in raw.lines() {
        let parts: Vec<&str> = line.splitn(7, '\t').collect();
        if parts.len() < 5 {
            continue;
        }
        let Ok(downloaded_epoch) = parts[0].trim().parse::<u64>() else {
            continue;
        };
        let Ok(size_bytes) = parts[1].trim().parse::<usize>() else {
            continue;
        };
        let filename = parts[2].trim().to_string();
        let url = parts[3].trim().to_string();
        let saved_path = parts[4].trim().to_string();
        let status = parts
            .get(5)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or("Tamamlandi")
            .to_string();
        let sha256_hex = parts
            .get(6)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty() && *s != "-")
            .unwrap_or("")
            .to_string();
        if !filename.is_empty() && !url.is_empty() {
            list.push(DownloadEntry {
                filename,
                url,
                size_bytes,
                saved_path,
                downloaded_epoch,
                status,
                sha256_hex,
            });
        }
    }
    list.truncate(MAX_DOWNLOADS);
    list
}

fn format_epoch_utc(epoch: u64) -> String {
    let days = (epoch / 86_400) as i64;
    let rem = epoch % 86_400;
    let hh = rem / 3_600;
    let mm = (rem % 3_600) / 60;

    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + i64::from(m <= 2);
    format!("{year:04}-{m:02}-{d:02} {hh:02}:{mm:02} UTC")
}

pub fn serialize_history(entries: &[HistoryEntry]) -> String {
    let mut out = String::new();
    for h in entries {
        let clean_title = h.title.replace(['\t', '\r', '\n'], " ");
        let clean_url = h.url.replace(['\t', '\r', '\n'], "");
        out.push_str(&format!("{}\t{}\t{}\n", h.visited_epoch, clean_title, clean_url));
    }
    out
}

pub fn deserialize_history(raw: &str) -> Vec<HistoryEntry> {
    let mut list = Vec::new();
    for line in raw.lines() {
        let mut it = line.splitn(3, '\t');
        let Some(ep_s) = it.next() else { continue };
        let Some(title) = it.next() else { continue };
        let Some(url) = it.next() else { continue };
        let Ok(visited_epoch) = ep_s.trim().parse::<u64>() else {
            continue;
        };
        let u = url.trim();
        if u.is_empty() {
            continue;
        }
        let t = title.trim();
        list.push(HistoryEntry {
            title: if t.is_empty() { u.to_string() } else { t.to_string() },
            url: u.to_string(),
            visited_epoch,
        });
    }
    list.truncate(MAX_HISTORY_ENTRIES);
    list
}

/// Yer imlerini basit, insan tarafından okunabilir TSV (`baslik\turl\tklasor`) metnine dönüştürür.
pub fn serialize_bookmarks(bookmarks: &[Bookmark]) -> String {
    let mut out = String::new();
    for bm in bookmarks {
        let clean_title = bm.title.replace(['\t', '\r', '\n'], " ");
        let clean_url = bm.url.replace(['\t', '\r', '\n'], "");
        let clean_folder_raw = bm.folder.replace(['\t', '\r', '\n'], " ");
        let clean_folder = {
            let trimmed = clean_folder_raw.trim();
            if trimmed.is_empty() {
                "Genel"
            } else {
                trimmed
            }
        };
        out.push_str(&format!("{clean_title}\t{clean_url}\t{clean_folder}\n"));
    }
    out
}

/// Diskten okunan TSV metnini `Vec<Bookmark>` listesine dönüştürür (2 veya 3 sütunu geriye uyumlu destekler).
pub fn deserialize_bookmarks(raw: &str) -> Vec<Bookmark> {
    let mut list = Vec::new();
    for line in raw.lines() {
        let mut parts = line.split('\t');
        let Some(title) = parts.next() else { continue };
        let Some(url) = parts.next() else { continue };
        let folder = parts.next().unwrap_or("Genel").trim();
        let t = title.trim();
        let u = url.trim();
        if !u.is_empty() {
            list.push(Bookmark {
                title: if t.is_empty() { u.to_string() } else { t.to_string() },
                url: u.to_string(),
                folder: if folder.is_empty() {
                    "Genel".to_string()
                } else {
                    folder.to_string()
                },
            });
        }
    }
    list
}

/// Form gönderiminde arama metnindeki boşluk ve özel karakterleri URL güvenli biçime çevirir:
/// Örn: `"anka kusu"` -> `"anka+kusu"`
pub fn percent_encode_query(input: &str) -> String {
    let mut out = String::new();
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

fn default_bookmarks() -> Vec<Bookmark> {
    vec![
        Bookmark {
            title: "Anka Ana Sayfa".to_string(),
            url: "http://anka.local/hosgeldiniz".to_string(),
            folder: "Baslangic".to_string(),
        },
        Bookmark {
            title: "HTTPS Example.com".to_string(),
            url: "https://example.com".to_string(),
            folder: "Web".to_string(),
        },
        Bookmark {
            title: "CERN (1991 İlk Web Sitesi)".to_string(),
            url: "http://info.cern.ch".to_string(),
            folder: "Web".to_string(),
        },
        Bookmark {
            title: "Vikipedi Türkçe".to_string(),
            url: "https://tr.wikipedia.org/wiki/Anasayfa".to_string(),
            folder: "Web".to_string(),
        },
    ]
}

impl BrowserState {
    /// Başlangıç adresi ve pencere genişliği ile ilk sekmeyi ve diskteki kalıcı verileri yükler.
    pub fn new(initial_address: &str, viewport_width: u32) -> Self {
        let (
            bookmarks_path,
            cookies_path,
            history_path,
            downloads_path,
            downloads_dir,
            local_storage_path,
        ) = if cfg!(test) {
            (None, None, None, None, None, None)
        } else {
            (
                default_bookmarks_path(),
                default_cookies_path(),
                default_history_path(),
                default_downloads_path(),
                default_downloads_dir(),
                default_local_storage_path(),
            )
        };
        let mut state = Self::with_complete_storage_paths(
            initial_address,
            viewport_width,
            bookmarks_path,
            cookies_path,
            history_path,
            downloads_path,
            downloads_dir,
            local_storage_path,
        );
        if !cfg!(test)
            && let Some(sp) = default_settings_path()
        {
            state.apply_settings_file_on_startup(sp);
        }
        if !cfg!(test)
            && let Some(sh_p) = default_shield_exceptions_path()
        {
            state.apply_shield_exceptions_file(sh_p);
        }
        if !cfg!(test)
            && let Some(hsts_p) = default_hsts_path()
        {
            state.apply_hsts_file(hsts_p);
        }
        if !cfg!(test)
            && let Some(search_p) = default_search_index_path()
        {
            state.apply_search_index_file(search_p);
        }
        if !cfg!(test)
            && let Some(sess_p) = default_session_path()
        {
            let restore = initial_address == "http://anka.local/hosgeldiniz";
            state.apply_session_file_on_startup(sess_p, restore);
        }
        state
    }

    /// Kalıcı HSTS (`hsts.tsv`) dosyasını bağlar ve kayıtlı politikaları yükler.
    pub fn apply_hsts_file(&mut self, path: PathBuf) {
        self.hsts.attach_disk_path(path.clone());
        self.hsts_file = Some(path);
    }

    /// Site bazlı Anka Kalkan muafiyet dosyasını yükler ve kalıcı kayıt yolunu bağlar.
    pub fn apply_shield_exceptions_file(&mut self, path: PathBuf) {
        if let Ok(raw) = std::fs::read_to_string(&path) {
            self.shield_exceptions = deserialize_shield_exceptions(&raw);
        }
        self.shield_exceptions_file = Some(path);
    }

    /// Tarayıcı ayarlarını (`settings.tsv`) başlangıçta yükler ve `shield_enabled` bayrağına uygular.
    fn apply_settings_file_on_startup(&mut self, path: PathBuf) {
        if let Ok(raw) = std::fs::read_to_string(&path) {
            self.settings = deserialize_settings(&raw);
            self.shield_enabled = self.settings.default_shield;
        }
        self.settings_file = Some(path);
    }

    /// Kayıtlı açık/kapalı sekmeleri (`session.tsv`) başlangıçta geri yükler.
    fn apply_session_file_on_startup(&mut self, path: PathBuf, restore_tabs: bool) {
        self.session_file = Some(path.clone());
        if !restore_tabs {
            return;
        }
        let Ok(raw) = std::fs::read_to_string(&path) else {
            return;
        };
        let (saved_active, saved_tabs, saved_closed) = deserialize_session(&raw);
        if saved_tabs.is_empty() && saved_closed.is_empty() {
            return;
        }
        self.suppress_session_persist = true;
        if !saved_closed.is_empty() {
            self.closed_tabs = saved_closed;
        }
        if !saved_tabs.is_empty() {
            let mut created = Vec::with_capacity(saved_tabs.len());
            for (url, pinned, zoom) in saved_tabs {
                let is_local = url == "http://anka.local"
                    || url.starts_with("http://anka.local/")
                    || url.starts_with("view-source:");
                let idx = if created.is_empty() {
                    if is_local {
                        self.open_request(&url, None, false);
                    } else {
                        let _ = self.start_navigate_async(&url, None, false);
                    }
                    0
                } else if is_local {
                    self.new_tab(&url)
                } else {
                    self.new_tab_async(&url)
                };
                if let Some(tab) = self.tabs.get_mut(idx) {
                    tab.pinned = pinned;
                    tab.zoom_percent = zoom;
                }
                created.push(idx);
            }
            if !created.is_empty() {
                self.active_tab = saved_active.min(self.tabs.len().saturating_sub(1));
            }
        }
        self.suppress_session_persist = false;
        self.persist_session();
    }

    #[cfg(test)]
    pub fn with_session_path(
        initial_address: &str,
        viewport_width: u32,
        session_file: Option<PathBuf>,
        restore_tabs: bool,
    ) -> Self {
        let mut state = Self::new(initial_address, viewport_width);
        if let Some(sp) = session_file {
            state.apply_session_file_on_startup(sp, restore_tabs);
        }
        state
    }

    #[cfg(test)]
    pub fn with_settings_path(
        initial_address: &str,
        viewport_width: u32,
        settings_file: Option<PathBuf>,
    ) -> Self {
        let mut state = Self::new(initial_address, viewport_width);
        if let Some(sp) = settings_file {
            state.apply_settings_file_on_startup(sp);
        }
        state
    }

    /// Belirli bir yer imi dosya yoluyla (gerçek disk veya test geçici dosyası) `BrowserState` başlatır.
    #[cfg(test)]
    pub fn with_bookmarks_path(
        initial_address: &str,
        viewport_width: u32,
        bookmarks_file: Option<PathBuf>,
    ) -> Self {
        Self::with_all_storage_paths(initial_address, viewport_width, bookmarks_file, None, None)
    }

    /// Yer imi ve kalıcı çerez dosya yollarıyla (test uyumluluğu için) `BrowserState` başlatır.
    #[cfg(test)]
    pub fn with_storage_paths(
        initial_address: &str,
        viewport_width: u32,
        bookmarks_file: Option<PathBuf>,
        cookies_file: Option<PathBuf>,
    ) -> Self {
        Self::with_all_storage_paths(
            initial_address,
            viewport_width,
            bookmarks_file,
            cookies_file,
            None,
        )
    }

    /// Yer imi, kalıcı çerez ve geçmiş dosya yollarıyla `BrowserState` başlatır.
    #[allow(dead_code)]
    pub fn with_all_storage_paths(
        initial_address: &str,
        viewport_width: u32,
        bookmarks_file: Option<PathBuf>,
        cookies_file: Option<PathBuf>,
        history_file: Option<PathBuf>,
    ) -> Self {
        Self::with_full_storage_paths(
            initial_address,
            viewport_width,
            bookmarks_file,
            cookies_file,
            history_file,
            None,
            None,
        )
    }

    /// Tüm kalıcı yapılandırma dosyaları ve indirme klasörüyle `BrowserState` başlatır.
    #[allow(clippy::too_many_arguments)]
    pub fn with_full_storage_paths(
        initial_address: &str,
        viewport_width: u32,
        bookmarks_file: Option<PathBuf>,
        cookies_file: Option<PathBuf>,
        history_file: Option<PathBuf>,
        downloads_file: Option<PathBuf>,
        downloads_dir: Option<PathBuf>,
    ) -> Self {
        Self::with_complete_storage_paths(
            initial_address,
            viewport_width,
            bookmarks_file,
            cookies_file,
            history_file,
            downloads_file,
            downloads_dir,
            None,
        )
    }

    /// `local_storage.tsv` dahil tüm kalıcı depolama yollarıyla `BrowserState` başlatır.
    #[allow(clippy::too_many_arguments)]
    pub fn with_complete_storage_paths(
        initial_address: &str,
        viewport_width: u32,
        bookmarks_file: Option<PathBuf>,
        cookies_file: Option<PathBuf>,
        history_file: Option<PathBuf>,
        downloads_file: Option<PathBuf>,
        downloads_dir: Option<PathBuf>,
        local_storage_file: Option<PathBuf>,
    ) -> Self {
        let bookmarks = bookmarks_file
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|raw| deserialize_bookmarks(&raw))
            .filter(|list| !list.is_empty())
            .unwrap_or_else(default_bookmarks);

        let mut cookies = cookies_file
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|raw| CookieJar::deserialize_tsv(&raw))
            .unwrap_or_default();
        cookies.prune_expired();

        let history_entries = history_file
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|raw| deserialize_history(&raw))
            .unwrap_or_default();

        let downloads = downloads_file
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|raw| deserialize_downloads(&raw))
            .unwrap_or_default();

        let local_storage = local_storage_file
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|raw| deserialize_local_storage(&raw))
            .unwrap_or_default();

        let mut state = Self {
            tabs: vec![TabState {
                current_url: String::new(),
                page: RenderSnapshot::empty(),
                worker: TabWorkerClient::new(!cfg!(test)),
                loading_url: None,
                loading_tick: 0,
                nav_seq: 0,
                pending_load: None,
                history: Vec::new(),
                forward_history: Vec::new(),
                scroll_y: 0,
                focused_input: None,
                focused_nav_cmd: None,
                input_values: HashMap::new(),
                input_cursor: 0,
                input_sel_anchor: None,
                input_selected_all: false,
                pinned: false,
                incognito: false,
                zoom_percent: 100,
                find_open: false,
                find_query: String::new(),
                find_matches: Vec::new(),
                find_active: 0,
                hovered_cmd: None,
                hovered_href: None,
                reader_original_url: None,
            }],
            active_tab: 0,
            bookmarks,
            history_entries,
            downloads,
            viewport_width,
            viewport_height: 720,
            shield_enabled: true,
            shield_exceptions: HashSet::new(),
            cookies,
            incognito_cookies: CookieJar::new(),
            local_storage,
            incognito_local_storage: HashMap::new(),
            closed_tabs: Vec::new(),
            bookmarks_file,
            cookies_file,
            history_file,
            downloads_file,
            downloads_dir,
            local_storage_file,
            settings: BrowserSettings::default(),
            settings_file: None,
            shield_exceptions_file: None,
            hsts: HstsStore::new(),
            hsts_file: None,
            search_index: LocalSearchIndex::new(),
            search_index_file: None,
            session_file: None,
            suppress_session_persist: false,
            pending_downloads: Vec::new(),
            download_notice: None,
            site_info_open: false,
            scrollbar_drag: None,
            main_scrollbar_drag: None,
            input_drag_start_x: None,
        };
        state.persist_cookies();
        state.open_request(initial_address, None, false);
        state
    }

    fn write_config_file(path_opt: &Option<PathBuf>, content: &str) {
        if let Some(path) = path_opt {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(path, content);
        }
    }

    /// Güncel açık/kapalı sekmeleri `session.tsv` dosyasına yazar.
    fn persist_session(&self) {
        if self.suppress_session_persist || self.session_file.is_none() {
            return;
        }
        let content = serialize_session(self.active_tab, &self.tabs, &self.closed_tabs);
        Self::write_config_file(&self.session_file, &content);
    }

    /// Güncel yer imlerini diskteki `bookmarks.tsv` dosyasına kalıcı olarak yazar.
    fn persist_bookmarks(&self) {
        let content = serialize_bookmarks(&self.bookmarks);
        Self::write_config_file(&self.bookmarks_file, &content);
    }

    /// Süresi dolmamış kalıcı çerezleri diskteki `cookies.tsv` dosyasına yazar.
    fn persist_cookies(&self) {
        let content = self.cookies.serialize_tsv();
        Self::write_config_file(&self.cookies_file, &content);
    }

    /// Ziyaret geçmişini diskteki `history.tsv` dosyasına kalıcı olarak yazar.
    fn persist_history(&self) {
        let content = serialize_history(&self.history_entries);
        Self::write_config_file(&self.history_file, &content);
    }

    /// İndirme geçmişini diskteki `downloads.tsv` dosyasına kalıcı olarak yazar.
    fn persist_downloads(&self) {
        let content = serialize_downloads(&self.downloads);
        Self::write_config_file(&self.downloads_file, &content);
    }

    /// Kalıcı `localStorage` verilerini diskteki `local_storage.tsv` dosyasına yazar.
    fn persist_local_storage(&self) {
        let content = serialize_local_storage(&self.local_storage);
        Self::write_config_file(&self.local_storage_file, &content);
    }

    /// Tarayıcı ayarlarını diskteki `settings.tsv` dosyasına kalıcı olarak yazar.
    fn persist_settings(&self) {
        let content = serialize_settings(&self.settings);
        Self::write_config_file(&self.settings_file, &content);
    }

    /// Site bazlı Anka Kalkan muafiyetlerini `shield_exceptions.tsv` dosyasına yazar.
    fn persist_shield_exceptions(&self) {
        let content = serialize_shield_exceptions(&self.shield_exceptions);
        Self::write_config_file(&self.shield_exceptions_file, &content);
    }

    #[allow(dead_code)]
    pub fn settings(&self) -> &BrowserSettings {
        &self.settings
    }

    pub fn home_url(&self) -> &str {
        if self.settings.home_url.trim().is_empty() {
            "http://anka.local/hosgeldiniz"
        } else {
            &self.settings.home_url
        }
    }

    pub fn is_dark_theme(&self) -> bool {
        self.settings.theme == "dark"
    }

    fn normalize_theme(theme: &str) -> String {
        if matches!(theme.trim().to_ascii_lowercase().as_str(), "dark" | "koyu") {
            "dark"
        } else {
            "light"
        }
        .to_string()
    }

    pub fn set_theme(&mut self, theme: &str) {
        self.settings.theme = Self::normalize_theme(theme);
        self.persist_settings();
    }

    /// Tarayıcı ayarlarını günceller, Anka Kalkan varsayılanını uygular ve `settings.tsv` dosyasına kaydeder.
    #[cfg(test)]
    pub fn update_settings(&mut self, search_engine: &str, home_url: &str, default_shield: bool) {
        let cur_theme = self.settings.theme.clone();
        self.update_settings_with_theme(search_engine, home_url, default_shield, &cur_theme);
    }

    /// Tarayıcı ayarlarını tema seçimiyle birlikte günceller ve `settings.tsv` dosyasına kaydeder.
    pub fn update_settings_with_theme(
        &mut self,
        search_engine: &str,
        home_url: &str,
        default_shield: bool,
        theme: &str,
    ) {
        let norm_engine = match search_engine.trim().to_ascii_lowercase().as_str() {
            "wikipedia_tr" | "wikipedia" | "vikipedi" => "wikipedia_tr",
            "google" => "google",
            "bing" => "bing",
            _ => "duckduckgo",
        }
        .to_string();
        let trimmed_home = home_url.trim();
        let norm_home = if trimmed_home.is_empty() {
            "http://anka.local/hosgeldiniz".to_string()
        } else {
            normalize_address(trimmed_home)
        };
        let norm_theme = Self::normalize_theme(theme);
        self.settings = BrowserSettings {
            search_engine: norm_engine,
            home_url: norm_home,
            default_shield,
            theme: norm_theme,
            show_bookmarks_bar: self.settings.show_bookmarks_bar,
        };
        self.shield_enabled = default_shield;
        self.persist_settings();
    }

    /// Seçili arama motoruna göre standart arama URL'si üretir.
    pub fn search_url_for_engine(engine: &str, query: &str) -> String {
        let q = percent_encode_query(query.trim());
        match engine {
            "wikipedia_tr" => format!("https://tr.wikipedia.org/w/index.php?search={q}"),
            "google" => format!("https://www.google.com/search?q={q}"),
            "bing" => format!("https://www.bing.com/search?q={q}"),
            _ => format!("https://duckduckgo.com/?q={q}"),
        }
    }

    /// Adres çubuğunda yazılan arama motoru ön ekini (`@wiki rust`, `@ddg test`, `@google anka`, `@bing anka`, `wiki: ...`) ayrıştırır.
    pub fn parse_search_engine_shortcut(raw: &str) -> Option<(&'static str, &str)> {
        let trimmed = raw.trim();
        let (tok, rest) = if let Some(sp) = trimmed.find(char::is_whitespace) {
            (&trimmed[..sp], trimmed[sp..].trim_start())
        } else {
            (trimmed, "")
        };
        let eng = match tok.to_ascii_lowercase().as_str() {
            "@ddg" | "@duckduckgo" | "ddg:" => "duckduckgo",
            "@wiki" | "@wikipedia" | "wiki:" => "wikipedia_tr",
            "@google" | "@g" | "google:" => "google",
            "@bing" | "@b" | "bing:" => "bing",
            _ => return None,
        };
        Some((eng, rest))
    }

    /// Adres çubuğu (omnibox) girdisini gerçek URL'ye veya seçili arama motoru sorgusuna dönüştürür.
    pub fn resolve_omnibox_address(&self, raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        if let Some((eng, query)) = Self::parse_search_engine_shortcut(trimmed) {
            if query.is_empty() {
                return format!("http://anka.local/arama-motoru?sec={eng}");
            }
            return Self::search_url_for_engine(eng, query);
        }
        if let Some(forced_q) = trimmed.strip_prefix('?') {
            let fq = forced_q.trim();
            if fq.is_empty() {
                return "http://anka.local/ayarlar".to_string();
            }
            return Self::search_url_for_engine(&self.settings.search_engine, fq);
        }
        let lower = trimmed.to_ascii_lowercase();
        let b = trimmed.as_bytes();
        let is_win_drive = b.len() >= 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && (b[2] == b'\\' || b[2] == b'/');
        let is_direct_url = lower.starts_with("view-source:")
            || trimmed.contains("://")
            || trimmed.starts_with('/')
            || is_win_drive
            || (!trimmed.contains(char::is_whitespace)
                && (trimmed.contains('.')
                    || lower == "localhost"
                    || lower.starts_with("localhost:")
                    || lower.starts_with("localhost/")));
        if is_direct_url {
            return normalize_address(trimmed);
        }
        Self::search_url_for_engine(&self.settings.search_engine, trimmed)
    }

    /// Adres çubuğu girdisini URL veya seçili arama motoruna yönlendirerek açar.
    #[allow(dead_code)]
    pub fn navigate_omnibox(&mut self, raw: &str, push_history: bool) {
        let target = self.resolve_omnibox_address(raw);
        if !target.is_empty() {
            self.navigate(&target, push_history);
        }
    }

    fn sync_snapshot_storage(&mut self, snap: &RenderSnapshot) {
        self.sync_snapshot_storage_for_tab(self.active_tab, snap);
    }

    fn sync_snapshot_storage_for_tab(&mut self, tab_idx: usize, snap: &RenderSnapshot) {
        if !snap.outgoing_broadcasts.is_empty() {
            self.relay_outgoing_broadcasts(tab_idx, snap);
        }
        if !snap.local_storage_dirty || snap.storage_origin.is_empty() {
            return;
        }
        let mut map = BTreeMap::new();
        for (k, v) in &snap.local_storage {
            map.insert(k.clone(), v.clone());
        }
        let is_incognito = self.tabs.get(tab_idx).is_some_and(|t| t.incognito);
        if is_incognito {
            if map.is_empty() {
                self.incognito_local_storage.remove(&snap.storage_origin);
            } else {
                self.incognito_local_storage
                    .insert(snap.storage_origin.clone(), map);
            }
            return;
        }
        if map.is_empty() {
            self.local_storage.remove(&snap.storage_origin);
        } else {
            self.local_storage.insert(snap.storage_origin.clone(), map);
        }
        self.persist_local_storage();
    }

    /// Kalıcı yerel HTML arama ters indeks (`search_index.tsv`) dosyasını bağlar ve yükler.
    pub fn apply_search_index_file(&mut self, path: PathBuf) {
        self.search_index = LocalSearchIndex::load_from_file(&path);
        self.search_index_file = Some(path);
    }

    /// Yerel arama dizinini ve disk dosyasını temizler.
    pub fn clear_search_index(&mut self) {
        self.search_index.clear();
        if let Some(ref path) = self.search_index_file {
            let _ = self.search_index.save_to_file(path);
        }
    }

    fn index_snapshot_if_eligible(
        &mut self,
        url: &str,
        snap: &RenderSnapshot,
        is_incognito: bool,
    ) {
        if is_incognito || snap.crashed || snap.search_plain_text.is_empty() {
            return;
        }
        let now_s = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let title = snap.page_title.as_deref().unwrap_or("");
        if self
            .search_index
            .index_page(url, title, &snap.search_plain_text, is_incognito, now_s)
            && let Some(ref path) = self.search_index_file
        {
            let _ = self.search_index.save_to_file(path);
        }
    }

    fn relay_outgoing_broadcasts(&mut self, src_tab_idx: usize, snap: &RenderSnapshot) {
        if snap.outgoing_broadcasts.is_empty() || src_tab_idx >= self.tabs.len() {
            return;
        }
        let src_incog = self.tabs[src_tab_idx].incognito;
        let src_origin = if !snap.storage_origin.is_empty() {
            snap.storage_origin.clone()
        } else {
            Url::parse(&normalize_address(&self.tabs[src_tab_idx].current_url))
                .map(|u| storage_origin_from_url(&u))
                .unwrap_or_default()
        };
        if src_origin.is_empty() {
            return;
        }
        let vw = self.viewport_width;
        for (idx, tab) in self.tabs.iter_mut().enumerate() {
            if idx == src_tab_idx || tab.incognito != src_incog {
                continue;
            }
            let target_origin = Url::parse(&normalize_address(&tab.current_url))
                .map(|u| storage_origin_from_url(&u))
                .unwrap_or_default();
            if target_origin != src_origin {
                continue;
            }
            for (ch, payload) in &snap.outgoing_broadcasts {
                let updated = tab
                    .worker
                    .deliver_broadcast(vw, ch, payload, &src_origin);
                tab.page = updated;
            }
        }
    }

    fn storage_entries_for_tab(&self, tab_idx: usize, origin: &str) -> BTreeMap<String, String> {
        let store = if self.tabs.get(tab_idx).is_some_and(|t| t.incognito) {
            &self.incognito_local_storage
        } else {
            &self.local_storage
        };
        store.get(origin).cloned().unwrap_or_default()
    }

    /// Tüm origin'lere ait `localStorage` verilerini temizler.
    pub fn clear_local_storage(&mut self) {
        self.local_storage.clear();
        self.persist_local_storage();
    }

    fn path_to_file_url(path: &str) -> String {
        let norm = path.replace('\\', "/");
        if norm.starts_with('/') {
            format!("file://{norm}")
        } else {
            format!("file:///{norm}")
        }
    }

    fn save_bytes_download_to(
        &mut self,
        suggested_filename: &str,
        source_url: &str,
        bytes: &[u8],
        custom_path: Option<PathBuf>,
    ) -> Result<DownloadEntry, String> {
        let (dest, filename) = if let Some(path) = custom_path {
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                let _ = std::fs::create_dir_all(parent);
            }
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| sanitize_filename(suggested_filename));
            (path, name)
        } else {
            let dir = self
                .downloads_dir
                .clone()
                .unwrap_or_else(|| std::env::temp_dir().join("anka-browser-downloads"));
            std::fs::create_dir_all(&dir).map_err(|e| format!("Klasor olusturulamadi: {e}"))?;
            let fname = sanitize_filename(suggested_filename);
            (dir.join(&fname), fname)
        };
        std::fs::write(&dest, bytes).map_err(|e| format!("Dosya yazilamadi: {e}"))?;

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let entry = DownloadEntry {
            filename,
            url: source_url.to_string(),
            size_bytes: bytes.len(),
            saved_path: dest.to_string_lossy().into_owned(),
            downloaded_epoch: now,
            status: "Tamamlandi".to_string(),
            sha256_hex: compute_sha256_hex(bytes),
        };
        self.downloads.insert(0, entry.clone());
        self.downloads.truncate(MAX_DOWNLOADS);
        self.persist_downloads();
        self.download_notice = Some(format!(
            "✓ Indirildi: {} ({} / {} bayt)",
            entry.filename,
            format_human_bytes(entry.size_bytes),
            entry.size_bytes
        ));
        Ok(entry)
    }

    pub fn download_notice(&self) -> Option<&str> {
        self.download_notice.as_deref()
    }

    pub fn dismiss_download_notice(&mut self) {
        self.download_notice = None;
    }

    fn save_bytes_download(
        &mut self,
        suggested_filename: &str,
        source_url: &str,
        bytes: &[u8],
    ) -> Result<DownloadEntry, String> {
        self.save_bytes_download_to(suggested_filename, source_url, bytes, None)
    }

    #[cfg(test)]
    fn record_failed_download(
        &mut self,
        raw_url: &str,
        custom_path: Option<&PathBuf>,
        err: &str,
    ) {
        let fallback_name = Url::parse(&normalize_address(raw_url))
            .ok()
            .and_then(|u| u.path.rsplit('/').next().map(str::to_string))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "indirme-hatasi".to_string());
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let entry = DownloadEntry {
            filename: sanitize_filename(&fallback_name),
            url: raw_url.to_string(),
            size_bytes: 0,
            saved_path: custom_path
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
            downloaded_epoch: now,
            status: format!("Basarisiz: {err}"),
            sha256_hex: String::new(),
        };
        self.downloads.insert(0, entry);
        self.downloads.truncate(MAX_DOWNLOADS);
        self.persist_downloads();
        self.download_notice = Some(format!("✗ Indirme basarisiz: {err}"));
        self.active_mut().page.status_message = format!("Indirme hatasi: {err}");
    }

    /// Belirtilen URL'yi indirip belirtilen yola veya varsayılan `downloads/` klasörüne kaydeder.
    #[cfg(test)]
    pub fn download_url_to_path(
        &mut self,
        raw_url: &str,
        custom_path: Option<PathBuf>,
    ) -> Result<DownloadEntry, String> {
        let cookie_hdr = self.cookie_header_for_str(raw_url);
        let (final_url, bytes, suggested) =
            match crate::fetch_raw_resource(raw_url, cookie_hdr.as_deref(), self.shield_enabled) {
                Ok(res) => res,
                Err(e) => {
                    self.record_failed_download(raw_url, custom_path.as_ref(), &e);
                    return Err(e);
                }
            };
        let entry = match self.save_bytes_download_to(
            &suggested,
            &final_url,
            &bytes,
            custom_path.clone(),
        ) {
            Ok(entry) => entry,
            Err(e) => {
                self.record_failed_download(raw_url, custom_path.as_ref(), &e);
                return Err(e);
            }
        };
        self.active_mut().page.status_message =
            format!("Indirildi: {} ({} bayt)", entry.filename, entry.size_bytes);
        Ok(entry)
    }

    /// Belirtilen URL'yi indirip `downloads/` klasörüne ve kalıcı `downloads.tsv` listesine kaydeder.
    #[cfg(test)]
    pub fn download_url(&mut self, raw_url: &str) -> Result<DownloadEntry, String> {
        self.download_url_to_path(raw_url, None)
    }

    /// Açık sayfanın içeriğini kullanıcının seçtiği dosya yoluna veya `downloads/` klasörüne arka planda kaydeder.
    pub fn save_current_page_async(&mut self, custom_path: Option<PathBuf>) -> usize {
        let cur = self.current_url().to_string();
        self.start_download_async(&cur, custom_path)
    }

    /// Açık sayfanın içeriğini kullanıcının seçtiği dosya yoluna veya `downloads/` klasörüne kaydeder.
    #[cfg(test)]
    pub fn save_current_page_to(
        &mut self,
        custom_path: Option<PathBuf>,
    ) -> Result<DownloadEntry, String> {
        let cur = self.current_url().to_string();
        self.download_url_to_path(&cur, custom_path)
    }

    /// Çoklu arka plan indirmesi başlatır ve listedeki indeksini (`0`) döndürür.
    /// İndirilen dosya `tick_async()` ile tamamlanana kadar `"Indiriliyor"` durumunda görünür.
    pub fn start_download_async(
        &mut self,
        raw_url: &str,
        custom_path: Option<PathBuf>,
    ) -> usize {
        let fallback_name = Url::parse(&normalize_address(raw_url))
            .ok()
            .and_then(|u| u.path.rsplit('/').next().map(str::to_string))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "anka-indirme.html".to_string());
        let saved_path = custom_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let entry = DownloadEntry {
            filename: sanitize_filename(&fallback_name),
            url: raw_url.to_string(),
            size_bytes: 0,
            saved_path,
            downloaded_epoch: now,
            status: "Indiriliyor".to_string(),
            sha256_hex: String::new(),
        };
        for task in &mut self.pending_downloads {
            task.entry_idx += 1;
        }
        self.downloads.insert(0, entry);
        if self.downloads.len() > MAX_DOWNLOADS {
            self.downloads.truncate(MAX_DOWNLOADS);
            self.pending_downloads
                .retain(|t| t.entry_idx < self.downloads.len());
        }
        self.download_notice = Some(format!("⬇ Indiriliyor: {}", self.downloads[0].filename));
        self.persist_downloads();
        self.spawn_download_thread_at(0);
        0
    }

    fn download_part_path_for(&self, entry: &DownloadEntry) -> PathBuf {
        if !entry.saved_path.is_empty() {
            return PathBuf::from(format!("{}.part", entry.saved_path));
        }
        let dir = self
            .downloads_dir
            .clone()
            .unwrap_or_else(|| std::env::temp_dir().join("anka-browser-downloads"));
        dir.join(format!("{}.part", sanitize_filename(&entry.filename)))
    }

    fn spawn_download_thread_at(&mut self, index: usize) {
        let Some(entry) = self.downloads.get(index) else {
            return;
        };
        let raw_url = entry.url.clone();
        let part_path = self.download_part_path_for(entry);
        let existing_part = std::fs::read(&part_path).unwrap_or_default();
        let existing_len = existing_part.len();
        let cookie_hdr = self.cookie_header_for_str(&raw_url);
        let shield_on = self.shield_enabled;
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_bg = Arc::clone(&cancel);
        let bytes_received = Arc::new(AtomicUsize::new(existing_len));
        let total_bytes = Arc::new(AtomicUsize::new(0));
        let rx_cnt = Arc::clone(&bytes_received);
        let tot_cnt = Arc::clone(&total_bytes);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let progress_cb = move |got: usize, tot_opt: Option<usize>| {
                rx_cnt.store(existing_len + got, Ordering::Relaxed);
                if let Some(t) = tot_opt {
                    tot_cnt.store(existing_len + t, Ordering::Relaxed);
                }
            };
            let res = crate::fetch_raw_resource_with_resume(
                &raw_url,
                cookie_hdr.as_deref(),
                shield_on,
                (existing_len > 0).then_some(existing_len),
                Some(&progress_cb),
                Some(&cancel_bg),
            );
            let final_res = match res {
                Ok(crate::RawDownloadFetch::Complete {
                    url,
                    bytes,
                    suggested,
                    status_code,
                }) => {
                    let combined = if status_code == 206 && existing_len > 0 {
                        let mut merged = existing_part;
                        merged.extend_from_slice(&bytes);
                        merged
                    } else {
                        bytes
                    };
                    let _ = std::fs::remove_file(&part_path);
                    Ok((url, combined, suggested))
                }
                Ok(crate::RawDownloadFetch::Paused { partial_bytes }) => {
                    if !partial_bytes.is_empty() {
                        if let Some(parent) = part_path.parent()
                            && !parent.as_os_str().is_empty()
                        {
                            let _ = std::fs::create_dir_all(parent);
                        }
                        let mut merged = existing_part;
                        merged.extend_from_slice(&partial_bytes);
                        let _ = std::fs::write(&part_path, &merged);
                    }
                    Err("Duraklatildi".to_string())
                }
                Err(e) => Err(e),
            };
            let _ = tx.send(final_res);
        });
        self.pending_downloads.retain(|t| t.entry_idx != index);
        self.pending_downloads.push(PendingDownloadTask {
            entry_idx: index,
            paused: false,
            cancel,
            bytes_received,
            total_bytes,
            started_at: std::time::Instant::now(),
            rx: Mutex::new(rx),
        });
    }

    /// Etkin bir arka plan indirmesi için `(bayt_sn, kalan_saniye_opsiyonel)` hesaplar.
    pub fn download_speed_and_eta(&self, entry_idx: usize) -> Option<(usize, Option<u64>)> {
        let task = self
            .pending_downloads
            .iter()
            .find(|t| t.entry_idx == entry_idx && !t.paused)?;
        let elapsed = task.started_at.elapsed().as_secs_f64().max(0.05);
        let got = task.bytes_received.load(Ordering::Relaxed);
        let tot = task.total_bytes.load(Ordering::Relaxed);
        let speed = (got as f64 / elapsed).round().max(0.0) as usize;
        let eta = (tot > got && speed > 0)
            .then(|| ((tot - got) as f64 / speed as f64).ceil() as u64);
        Some((speed, eta))
    }

    /// Bekleyen veya arka planda çalışan bir indirmeyi duraklatır (`"Duraklatildi"`).
    pub fn pause_download(&mut self, index: usize) -> bool {
        let Some(entry) = self.downloads.get_mut(index) else {
            return false;
        };
        if entry.status != "Indiriliyor" {
            return false;
        }
        entry.status = "Duraklatildi".to_string();
        for t in &mut self.pending_downloads {
            if t.entry_idx == index {
                t.paused = true;
                t.cancel.store(true, Ordering::Relaxed);
                let got = t.bytes_received.load(Ordering::Relaxed);
                if got > entry.size_bytes {
                    entry.size_bytes = got;
                }
            }
        }
        self.pending_downloads.retain(|t| !t.paused);
        self.download_notice = Some(format!("⏸ Duraklatildi: {}", entry.filename));
        self.persist_downloads();
        true
    }

    /// Duraklatılmış veya başarısız olmuş indirmeyi arka planda yeniden başlatır.
    pub fn resume_download_async(&mut self, index: usize) -> bool {
        let Some(entry) = self.downloads.get_mut(index) else {
            return false;
        };
        entry.status = "Indiriliyor".to_string();
        let name = entry.filename.clone();
        self.download_notice = Some(format!("▶ Surduruluyor: {name}"));
        self.persist_downloads();
        self.spawn_download_thread_at(index);
        true
    }

    fn finish_download_entry_at(
        &mut self,
        index: usize,
        suggested_filename: &str,
        source_url: &str,
        bytes: &[u8],
        custom_path: Option<PathBuf>,
    ) -> Result<DownloadEntry, String> {
        let (dest, filename) = if let Some(path) = custom_path {
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                let _ = std::fs::create_dir_all(parent);
            }
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| sanitize_filename(suggested_filename));
            (path, name)
        } else {
            let dir = self
                .downloads_dir
                .clone()
                .unwrap_or_else(|| std::env::temp_dir().join("anka-browser-downloads"));
            std::fs::create_dir_all(&dir).map_err(|e| format!("Klasor olusturulamadi: {e}"))?;
            let fname = sanitize_filename(suggested_filename);
            (dir.join(&fname), fname)
        };
        std::fs::write(&dest, bytes).map_err(|e| format!("Dosya yazilamadi: {e}"))?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let entry = DownloadEntry {
            filename,
            url: source_url.to_string(),
            size_bytes: bytes.len(),
            saved_path: dest.to_string_lossy().into_owned(),
            downloaded_epoch: now,
            status: "Tamamlandi".to_string(),
            sha256_hex: compute_sha256_hex(bytes),
        };
        if index < self.downloads.len() {
            self.downloads[index] = entry.clone();
        } else {
            self.downloads.insert(0, entry.clone());
        }
        self.persist_downloads();
        self.download_notice = Some(format!(
            "✓ Indirildi: {} ({} / {} bayt)",
            entry.filename,
            format_human_bytes(entry.size_bytes),
            entry.size_bytes
        ));
        Ok(entry)
    }

    /// Arka planda süren çoklu indirmelerin tamamlanan sonuçlarını işler (`tick_async`).
    pub fn poll_pending_downloads(&mut self) -> bool {
        if self.pending_downloads.is_empty() {
            return false;
        }
        let mut finished: Vec<(usize, RawFetchResult)> = Vec::new();
        let mut progress_changed = false;
        let mut idx = 0usize;
        while idx < self.pending_downloads.len() {
            let recv_opt = self.pending_downloads[idx]
                .rx
                .lock()
                .ok()
                .and_then(|rx| rx.try_recv().ok());
            if let Some(res) = recv_opt {
                let task = self.pending_downloads.remove(idx);
                if !task.paused {
                    finished.push((task.entry_idx, res));
                }
            } else {
                let entry_idx = self.pending_downloads[idx].entry_idx;
                let got = self.pending_downloads[idx]
                    .bytes_received
                    .load(Ordering::Relaxed);
                let tot = self.pending_downloads[idx]
                    .total_bytes
                    .load(Ordering::Relaxed);
                if got > 0
                    && let Some(d) = self.downloads.get_mut(entry_idx)
                    && d.status == "Indiriliyor"
                    && got > d.size_bytes
                {
                    d.size_bytes = got;
                    let fname = d.filename.clone();
                    if let Some((spd, eta)) = self.download_speed_and_eta(entry_idx) {
                        let se = format_speed_and_eta(spd, eta);
                        if tot > 0 {
                            let pct = ((got as u128 * 100) / (tot as u128)).min(100);
                            self.download_notice = Some(format!("⬇ {fname}: %{pct} ({se})"));
                        } else {
                            self.download_notice = Some(format!(
                                "⬇ {fname}: {} ({se})",
                                format_human_bytes(got)
                            ));
                        }
                    }
                    progress_changed = true;
                }
                idx += 1;
            }
        }
        if finished.is_empty() {
            return progress_changed;
        }
        for (entry_idx, res) in finished {
            if self
                .downloads
                .get(entry_idx)
                .is_none_or(|d| d.status != "Indiriliyor")
            {
                continue;
            }
            let custom_path = self
                .downloads
                .get(entry_idx)
                .filter(|d| !d.saved_path.is_empty())
                .map(|d| PathBuf::from(&d.saved_path));
            match res {
                Ok((final_url, bytes, suggested)) => {
                    if let Err(e) = self.finish_download_entry_at(
                        entry_idx,
                        &suggested,
                        &final_url,
                        &bytes,
                        custom_path,
                    ) && let Some(d) = self.downloads.get_mut(entry_idx)
                    {
                        d.status = format!("Basarisiz: {e}");
                        self.persist_downloads();
                    }
                }
                Err(e) => {
                    if let Some(d) = self.downloads.get_mut(entry_idx) {
                        d.status = format!("Basarisiz: {e}");
                        self.download_notice = Some(format!("✗ Indirme basarisiz: {e}"));
                        self.persist_downloads();
                    }
                }
            }
        }
        true
    }

    /// Açık sayfanın içeriğini indirip kaydeder (`Ctrl+S` / Sağ Tık `"Sayfayi Indir"`).
    #[cfg(test)]
    pub fn save_current_page(&mut self) -> Result<DownloadEntry, String> {
        self.save_current_page_to(None)
    }

    /// Yerel dosya iletişim kutusundan (`Ctrl+O`) seçilen dosyayı `file://` URL'si olarak açar.
    pub fn open_local_file_path(&mut self, path: &std::path::Path) {
        let file_url = Self::path_to_file_url(&path.to_string_lossy());
        self.navigate(&file_url, true);
    }

    /// Kayıtlı yer imlerini Netscape/HTML formatında `downloads/anka-yer-imleri.html` olarak dışa aktarır.
    pub fn export_bookmarks_html(&mut self) -> Result<DownloadEntry, String> {
        let mut items = String::new();
        for bm in &self.bookmarks {
            items.push_str(&format!(
                "<DT><A HREF=\"{}\">{}</A>\n",
                html_escape(&bm.url),
                html_escape(&bm.title)
            ));
        }
        let html = format!(
            "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n\
             <META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n\
             <html><head><title>Anka Yer Imleri</title></head><body>\n\
             <h1>Anka Browser — Yer Imleri</h1>\n\
             <DL><p>\n{items}</DL><p>\n</body></html>\n"
        );
        self.save_bytes_download(
            "anka-yer-imleri.html",
            "http://anka.local/yer-imleri-disa-aktar",
            html.as_bytes(),
        )
    }

    /// Netscape `bookmarks.html` içeriğinden tekil URL'leri (klasörleriyle) kalıcı yer imlerine aktarır.
    pub fn import_bookmarks_html(&mut self, raw: &str) -> usize {
        let parsed = parse_netscape_bookmarks_html(raw);
        let mut added = 0usize;
        for mut bm in parsed {
            let clean_url = bm.url.trim().to_string();
            if clean_url.is_empty() || self.bookmarks.iter().any(|b| b.url == clean_url) {
                continue;
            }
            bm.url = clean_url;
            if bm.folder.trim().is_empty() {
                bm.folder = "Genel".to_string();
            }
            self.bookmarks.push(bm);
            added += 1;
        }
        if added > 0 {
            self.persist_bookmarks();
        }
        added
    }

    /// Diskten Netscape `bookmarks.html` dosyasını okuyup kalıcı yer imlerine aktarır.
    pub fn import_bookmarks_html_file(&mut self, path: &Path) -> Result<usize, String> {
        let raw = std::fs::read_to_string(path)
            .map_err(|e| format!("Yer imi HTML dosyasi okunamadi: {e}"))?;
        Ok(self.import_bookmarks_html(&raw))
    }

    /// Gezinme geçmişini açılabilir HTML raporu olarak `downloads/anka-gecmis.html` dosyasına aktarır.
    pub fn export_history_html(&mut self) -> Result<DownloadEntry, String> {
        let mut rows = String::new();
        for h in &self.history_entries {
            let when = format_epoch_utc(h.visited_epoch);
            rows.push_str(&format!(
                "<li><a href=\"{}\">{}</a> — {}</li>\n",
                html_escape(&h.url),
                html_escape(&h.title),
                html_escape(&when)
            ));
        }
        let html = format!(
            "<!DOCTYPE html><html><head><meta charset=\"UTF-8\"><title>Anka Gezinme Gecmisi</title></head>\n\
             <body><h1>Anka Browser — Gezinme Gecmisi ({})</h1><ul>\n{rows}</ul></body></html>\n",
            self.history_entries.len()
        );
        self.save_bytes_download(
            "anka-gecmis.html",
            "http://anka.local/gecmis-disa-aktar",
            html.as_bytes(),
        )
    }

    /// Tek bir indirme kaydını dizininden siler (aktif görev varsa kaydırır).
    pub fn delete_download(&mut self, index: usize) -> bool {
        if index >= self.downloads.len() {
            return false;
        }
        let removed = self.downloads.remove(index);
        let part_path = self.download_part_path_for(&removed);
        let _ = std::fs::remove_file(part_path);
        self.pending_downloads.retain(|t| {
            if t.entry_idx == index {
                t.cancel.store(true, Ordering::Relaxed);
                false
            } else {
                true
            }
        });
        for t in &mut self.pending_downloads {
            if t.entry_idx > index {
                t.entry_idx -= 1;
            }
        }
        self.persist_downloads();
        true
    }

    /// Yalnızca tamamlanmış (`"Tamamlandi"`) veya hatalı kayıtları temizler, süren/duraklatılmış görevleri korur.
    pub fn clear_completed_downloads(&mut self) -> usize {
        let mut removed = 0usize;
        let mut kept = Vec::with_capacity(self.downloads.len());
        let mut index_map: Vec<Option<usize>> = Vec::with_capacity(self.downloads.len());
        for d in self.downloads.drain(..) {
            if d.status == "Indiriliyor" || d.status == "Duraklatildi" {
                let new_idx = kept.len();
                kept.push(d);
                index_map.push(Some(new_idx));
            } else {
                removed += 1;
                index_map.push(None);
            }
        }
        self.downloads = kept;
        let mut updated_tasks = Vec::new();
        for mut t in self.pending_downloads.drain(..) {
            if let Some(Some(new_idx)) = index_map.get(t.entry_idx).copied() {
                t.entry_idx = new_idx;
                updated_tasks.push(t);
            }
        }
        self.pending_downloads = updated_tasks;
        if removed > 0 {
            self.persist_downloads();
        }
        removed
    }

    /// İndirme geçmişi kaydını sıfırlar.
    pub fn clear_downloads(&mut self) {
        self.pending_downloads.clear();
        self.downloads.clear();
        self.persist_downloads();
    }

    fn record_history_visit(&mut self, url: &str, title: Option<&str>) {
        if url.is_empty()
            || url.starts_with("view-source:")
            || url.starts_with("http://anka.local/okuma-modu")
            || url.starts_with("http://anka.local/gecmis")
            || url.starts_with("http://anka.local/yer-imleri-disa-aktar")
            || url.starts_with("http://anka.local/yer-imleri-ice-aktar")
            || url.starts_with("http://anka.local/kalkan-site-toggle")
            || url.starts_with("http://anka.local/kalkan-muaf-")
            || url.starts_with("http://anka.local/indirilenler")
            || url == "http://anka.local/cerez-temizle"
            || url == "http://anka.local/cokme-testi"
        {
            return;
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let entry_title = title
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .unwrap_or(url)
            .to_string();
        self.history_entries.retain(|h| h.url != url);
        self.history_entries.insert(
            0,
            HistoryEntry {
                title: entry_title,
                url: url.to_string(),
                visited_epoch: now,
            },
        );
        self.history_entries.truncate(MAX_HISTORY_ENTRIES);
        self.persist_history();
    }

    /// Tüm gezinme geçmişini bellekten ve diskten temizler.
    pub fn clear_history(&mut self) {
        self.history_entries.clear();
        self.persist_history();
    }

    /// Tüm çerezleri bellekten ve diskten temizler.
    pub fn clear_cookies(&mut self) {
        self.cookies.clear();
        self.persist_cookies();
    }

    pub fn active(&self) -> &TabState {
        &self.tabs[self.active_tab]
    }

    fn active_mut(&mut self) -> &mut TabState {
        &mut self.tabs[self.active_tab]
    }

    pub fn current_url(&self) -> &str {
        &self.active().current_url
    }

    /// Aktif sekme adresine göre adres çubuğunda gösterilecek güvenlik rozetini ve durum sınıfını döndürür.
    pub fn security_badge(&self) -> (&'static str, &'static str) {
        let url = self.active().current_url.trim().to_ascii_lowercase();
        if url.starts_with("https://") {
            ("🔒 HTTPS", "safe")
        } else if url.is_empty()
            || url.starts_with("http://anka.local")
            || url.starts_with("about:")
        {
            ("⌂ Yerel", "local")
        } else {
            ("⚠ HTTP", "insecure")
        }
    }

    pub fn is_loading(&self) -> bool {
        self.active().loading_url.is_some()
    }

    pub fn loading_tick(&self) -> u8 {
        self.active().loading_tick
    }

    pub fn loading_spinner_frame(&self) -> &'static str {
        match self.active().loading_tick % 2 {
            0 => "⟳",
            _ => "↻",
        }
    }

    pub fn reload_button_label(&self) -> &'static str {
        if self.is_loading() { "✕" } else { "↻" }
    }

    pub fn display_url(&self) -> &str {
        self.active()
            .loading_url
            .as_deref()
            .unwrap_or(self.active().current_url.as_str())
    }

    /// Aktif sekmenin ağ / önbellek / asenkron JS yükleme durumunu kısa rozet ve CSS sınıfıyla döndürür.
    pub fn page_load_badge(&self) -> (String, &'static str) {
        let tab = self.active();
        if tab.loading_url.is_some() {
            let dots = match tab.loading_tick % 4 {
                0 => "",
                1 => ".",
                2 => "..",
                _ => "...",
            };
            return (
                format!("{} Yukleniyor{dots}", self.loading_spinner_frame()),
                "busy",
            );
        }
        let p = &tab.page;
        if p.has_pending_async {
            ("⟳ Isleniyor".to_string(), "busy")
        } else if p.crashed || (p.status_code != 0 && p.status_code >= 400) {
            (format!("! HTTP {}", p.status_code), "err")
        } else if p.status_code == 304 || p.status_message.contains("304 Onbellek") {
            ("⚡ Onbellek 304".to_string(), "cache")
        } else if p.status_code == 0 {
            ("• Hazir".to_string(), "ok")
        } else {
            (format!("✓ {}", p.status_code), "ok")
        }
    }

    pub fn toggle_site_info(&mut self) -> bool {
        self.site_info_open = !self.site_info_open;
        self.site_info_open
    }

    pub fn close_site_info(&mut self) {
        self.site_info_open = false;
    }

    pub fn is_site_info_open(&self) -> bool {
        self.site_info_open
    }

    /// Adres çubuğu güvenlik rozetine tıklandığında gösterilen sayfa/bağlantı/kalkan bilgi özetini üretir.
    pub fn site_info_summary(&self) -> String {
        let (_, kind) = self.security_badge();
        let conn = match kind {
            "safe" => "Baglanti: HTTPS / TLS sifreli",
            "local" => "Baglanti: Anka Dahili / Yerel Sayfa",
            _ => "Baglanti: UYARI — Sifresiz HTTP (SSL yok)",
        };
        let status = self.active().page.status_code;
        let cur_url = self.current_url();
        let shield_txt = if !self.shield_enabled {
            "Kapali".to_string()
        } else if self.is_site_shield_exception(cur_url) {
            "Bu sitede muaf".to_string()
        } else {
            format!("Acik ({} engellendi)", self.active().page.shield_blocked)
        };
        let tema_txt = if self.is_dark_theme() { "Koyu" } else { "Acik" };
        let cookies_n = self.cookies.count();
        format!(
            "{conn} | HTTP {status} | Kalkan: {shield_txt} | Cerezler: {cookies_n} | Tema: {tema_txt}"
        )
    }

    pub fn is_site_shield_exception(&self, raw_url: &str) -> bool {
        shield_host_key(raw_url).is_some_and(|h| self.shield_exceptions.contains(&h))
    }

    pub fn effective_shield_for_url(&self, raw_url: &str) -> bool {
        self.shield_enabled && !self.is_site_shield_exception(raw_url)
    }

    pub fn is_current_site_shield_enabled(&self) -> bool {
        self.effective_shield_for_url(self.current_url())
    }

    pub fn site_shield_button_label(&self) -> String {
        if self.is_site_shield_exception(self.current_url()) {
            "Bu Sitede Kalkan: Ac".to_string()
        } else {
            "Bu Sitede Kalkan: Kapat".to_string()
        }
    }

    /// Aktif sitenin alan adını site bazlı Kalkan muafiyet listesine ekler/çıkarır ve sayfayı yeniler.
    pub fn toggle_site_shield(&mut self) -> bool {
        let Some(host) = shield_host_key(self.current_url()) else {
            return self.is_current_site_shield_enabled();
        };
        if !self.shield_exceptions.remove(&host) {
            self.shield_exceptions.insert(host);
        }
        self.persist_shield_exceptions();
        let _ = self.reload_or_stop_async();
        self.is_current_site_shield_enabled()
    }

    pub fn remove_site_shield_exception(&mut self, host: &str) -> bool {
        let clean = host.trim().to_ascii_lowercase();
        let removed = self.shield_exceptions.remove(&clean);
        if removed {
            self.persist_shield_exceptions();
        }
        removed
    }

    /// Adres çubuğuna yazılan sorgu için arama motoru kısayolları, yer imleri, geçmiş ve dahili sayfalardan otomatik tamamlama önerileri üretir.
    pub fn omnibox_suggestions(
        &self,
        raw_query: &str,
        limit: usize,
    ) -> Vec<(String, String, &'static str)> {
        let q = raw_query.trim().to_lowercase();
        if q.is_empty() || limit == 0 {
            return Vec::new();
        }
        let cur_url = self.current_url();
        let mut results: Vec<(String, String, &'static str)> = Vec::new();

        if q.starts_with('@') {
            for (cmd, label, url_prefix) in [
                ("@ddg", "DuckDuckGo Arama Motorunu Sec (@ddg)", "duckduckgo"),
                ("@wiki", "Vikipedi TR Arama Motorunu Sec (@wiki)", "wikipedia_tr"),
                ("@google", "Google Arama Motorunu Sec (@google)", "google"),
                ("@bing", "Bing Arama Motorunu Sec (@bing)", "bing"),
            ] {
                if results.len() >= limit {
                    break;
                }
                let q_after = q.split_whitespace().skip(1).collect::<Vec<_>>().join(" ");
                let cmd_tok = q.split_whitespace().next().unwrap_or("");
                if cmd.starts_with(cmd_tok) || label.to_lowercase().contains(&q) {
                    let target = if q_after.is_empty() {
                        format!("http://anka.local/arama-motoru?sec={url_prefix}")
                    } else {
                        Self::search_url_for_engine(url_prefix, &q_after)
                    };
                    results.push((target, label.to_string(), "Motor"));
                }
            }
            return results;
        }

        let mut push_if_match = |url: &str, title: &str, kind: &'static str| {
            if results.len() >= limit || url == cur_url {
                return;
            }
            if results.iter().any(|(u, _, _)| u == url) {
                return;
            }
            let ul = url.to_lowercase();
            let tl = title.to_lowercase();
            if ul.contains(&q) || tl.contains(&q) {
                results.push((url.to_string(), title.to_string(), kind));
            }
        };

        for bm in &self.bookmarks {
            push_if_match(&bm.url, &bm.title, "Yer Imi");
        }
        for h in &self.history_entries {
            push_if_match(&h.url, &h.title, "Gecmis");
        }
        for (url, title) in [
            ("http://anka.local/hosgeldiniz", "Anka Ana Sayfa"),
            ("http://anka.local/yer-imleri", "Yer Imleri"),
            ("http://anka.local/gecmis", "Gezinme Gecmisi"),
            ("http://anka.local/indirilenler", "Indirilenler"),
            ("http://anka.local/oturum", "Oturum ve Cerez Testi"),
            ("http://anka.local/not", "Cok Satirli Not Formu"),
            ("http://anka.local/onbellek", "ETag 304 Onbellek Testi"),
            ("http://anka.local/kalkan", "Anka Kalkan Testi"),
            ("http://anka.local/ayarlar", "Anka Ayarlar"),
            ("http://anka.local/gelistirici", "Gelistirici Araclari (DevTools)"),
        ] {
            push_if_match(url, title, "Dahili");
        }

        if results.len() < limit && !raw_query.trim().contains("://") {
            let search_url = self.resolve_omnibox_address(raw_query);
            if !search_url.is_empty() && !results.iter().any(|(u, _, _)| u == &search_url) {
                let engine_name = match self.settings.search_engine.as_str() {
                    "wikipedia_tr" => "Vikipedi TR",
                    "google" => "Google",
                    "bing" => "Bing",
                    _ => "DuckDuckGo",
                };
                results.push((
                    search_url,
                    format!("{engine_name}: {}", raw_query.trim()),
                    "Web Ara",
                ));
            }
        }

        results
    }

    pub fn scroll_y(&self) -> i32 {
        self.active().scroll_y
    }

    pub fn focused_input(&self) -> Option<&str> {
        self.active().focused_input.as_deref()
    }

    pub fn input_cursor(&self) -> usize {
        self.active().input_cursor
    }

    #[cfg(test)]
    pub fn is_input_all_selected(&self) -> bool {
        self.active().input_selected_all
    }

    /// Odaklı `<input>` / `<textarea>` üzerinde aktif metin seçimi varsa `(baslangic_char, bitis_char)` döndürür.
    pub fn input_selection_range(&self) -> Option<(usize, usize)> {
        let tab = self.active();
        let name = tab.focused_input.as_deref()?;
        let len = tab
            .input_values
            .get(name)
            .map_or(0, |v| v.chars().count());
        if len == 0 {
            return None;
        }
        if tab.input_selected_all {
            return Some((0, len));
        }
        let anchor = tab.input_sel_anchor?.min(len);
        let cursor = tab.input_cursor.min(len);
        (anchor != cursor).then(|| (anchor.min(cursor), anchor.max(cursor)))
    }

    /// Odaklı `<input>` / `<textarea>` metninin belirtilen karakter konumuna `|` imlecini yerleştirir.
    pub fn format_focused_with_caret(visible: &str, cursor_chars: usize) -> String {
        let byte_idx = visible
            .char_indices()
            .nth(cursor_chars)
            .map_or(visible.len(), |(idx, _)| idx);
        let mut out = String::with_capacity(visible.len() + 1);
        out.push_str(&visible[..byte_idx]);
        out.push('|');
        out.push_str(&visible[byte_idx..]);
        out
    }

    /// Tek satırlı `<input>` içindeki imleç görünür kalacak şekilde yatay kaydırma (karakter) ofsetini hesaplar.
    pub fn compute_input_horizontal_scroll(
        total_chars: usize,
        cursor_chars: usize,
        visible_cap: usize,
    ) -> usize {
        if total_chars <= visible_cap || visible_cap == 0 {
            return 0;
        }
        let keep = visible_cap.saturating_sub(1).max(1);
        let clamped_cur = cursor_chars.min(total_chars);
        if clamped_cur <= keep {
            0
        } else {
            (clamped_cur - keep).min(total_chars.saturating_sub(keep))
        }
    }

    /// Tek satırlı `<input>` metnini kutu iç genişliğine göre yatay kaydırır ve
    /// `(gorunur_metin, h_scroll_chars, goreli_imlec_konumu)` döndürür.
    pub fn format_focused_window_with_caret(
        visible: &str,
        cursor_chars: usize,
        box_inner_w_px: i32,
        font_size_px: i32,
    ) -> (String, usize, usize) {
        let char_w = ((font_size_px * 56) / 100).max(5);
        let cap = (box_inner_w_px / char_w).max(4) as usize;
        let total = visible.chars().count();
        let h_off = Self::compute_input_horizontal_scroll(total, cursor_chars, cap);
        let window: String = visible.chars().skip(h_off).take(cap).collect();
        let rel_cur = cursor_chars
            .saturating_sub(h_off)
            .min(window.chars().count());
        (window, h_off, rel_cur)
    }

    pub fn focused_is_multiline(&self) -> bool {
        let Some(focused) = self.focused_input() else {
            return false;
        };
        self.active()
            .page
            .display_list
            .iter()
            .any(|k| k.input_name.as_deref() == Some(focused) && k.is_multiline)
    }

    /// Çok satırlı `<textarea>` metnini `\n` ve maksimum satır genişliğine göre satırlara böler.
    pub fn wrap_display_lines(text: &str, max_chars: usize) -> Vec<String> {
        let cap = max_chars.max(8);
        let mut lines = Vec::new();
        for raw_line in text.split('\n') {
            if raw_line.is_empty() {
                lines.push(String::new());
                continue;
            }
            let mut cur = String::new();
            let mut count = 0usize;
            for ch in raw_line.chars() {
                if count >= cap {
                    lines.push(cur);
                    cur = String::new();
                    count = 0;
                }
                cur.push(ch);
                count += 1;
            }
            lines.push(cur);
        }
        lines
    }

    /// Bir `<input>` kutusunun ekranda gösterilecek canlı değerini döndürür.
    pub fn input_value(&self, name: &str) -> Option<&str> {
        self.active().input_values.get(name).map(String::as_str)
    }

    pub fn status_message(&self) -> String {
        let yildiz = if self.is_current_bookmarked() {
            "★ Yer Imi"
        } else {
            "☆"
        };
        let active = self.active();
        let priv_prefix = if active.incognito { "[Gizli] " } else { "" };
        let pid_tag = if active.page.crashed {
            format!("PID:{} (COKTU)", active.page.pid)
        } else {
            format!("PID:{}", active.page.pid)
        };
        let tail = if let Some(ref loading_u) = active.loading_url {
            format!("{} Baglaniyor: {loading_u}", self.loading_spinner_frame())
        } else if let Some(href) = self.hovered_href() {
            format!("Baglanti -> {href}")
        } else {
            active.page.status_message.clone()
        };
        format!(
            "{priv_prefix}[Sekme {}/{} | {} | %{} | {}] {}",
            self.active_tab + 1,
            self.tabs.len(),
            pid_tag,
            active.zoom_percent,
            yildiz,
            tail
        )
    }

    pub fn display_list(&self) -> &[PaintCommand] {
        &self.active().page.display_list
    }

    pub fn page_bg(&self) -> Option<anka_paint::RgbColor> {
        self.active().page.page_bg
    }

    pub fn is_incognito(&self) -> bool {
        self.active().incognito
    }

    pub fn is_bookmarks_bar_open(&self) -> bool {
        self.settings.show_bookmarks_bar
    }

    /// Yer İmleri Çubuğu görünürlüğünü (`Ctrl+Shift+B`) açar/kapatır ve `settings.tsv` üzerine kaydeder.
    pub fn toggle_bookmarks_bar(&mut self) -> bool {
        self.settings.show_bookmarks_bar = !self.settings.show_bookmarks_bar;
        self.persist_settings();
        self.settings.show_bookmarks_bar
    }

    /// Yer İmleri Çubuğunda gösterilecek en fazla `max_items` yer imi `(baslik, url)` çiftini döndürür.
    pub fn bookmarks_bar_items(&self, max_items: usize) -> Vec<(&str, &str)> {
        self.bookmarks
            .iter()
            .take(max_items)
            .map(|b| (b.title.as_str(), b.url.as_str()))
            .collect()
    }

    pub fn resolve_download_folder_target(&self, index: usize) -> Option<PathBuf> {
        let entry = self.downloads.get(index)?;
        let trimmed = entry.saved_path.trim();
        if !trimmed.is_empty() {
            let p = Path::new(trimmed);
            if let Some(parent) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
                return Some(parent.to_path_buf());
            }
            return Some(p.to_path_buf());
        }
        self.downloads_dir.clone()
    }

    /// İndirme kaydının bulunduğu klasörü işletim sistemi dosya yöneticisinde (`xdg-open` / `explorer`) açar.
    pub fn open_download_in_folder(&mut self, index: usize) -> String {
        let Some(folder) = self.resolve_download_folder_target(index) else {
            return "Indirilen dosyanin klasor yolu bulunamadi.".to_string();
        };
        let folder_disp = folder.display().to_string();
        #[cfg(not(test))]
        {
            if let Some(entry) = self.downloads.get(index) {
                let raw_file = entry.saved_path.trim();
                #[cfg(windows)]
                {
                    let mut cmd = std::process::Command::new("explorer.exe");
                    if !raw_file.is_empty() && Path::new(raw_file).exists() {
                        cmd.arg(format!("/select,{raw_file}"));
                    } else {
                        cmd.arg(&folder);
                    }
                    let _ = cmd
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .spawn();
                }
                #[cfg(all(unix, not(target_os = "macos")))]
                {
                    let _ = raw_file;
                    let _ = std::process::Command::new("xdg-open")
                        .arg(&folder)
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .spawn();
                }
                #[cfg(target_os = "macos")]
                {
                    let mut cmd = std::process::Command::new("open");
                    if !raw_file.is_empty() && Path::new(raw_file).exists() {
                        cmd.arg("-R").arg(raw_file);
                    } else {
                        cmd.arg(&folder);
                    }
                    let _ = cmd
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .spawn();
                }
            }
        }
        let msg = format!("Klasor acildi: {folder_disp}");
        self.download_notice = Some(msg.clone());
        msg
    }

    pub fn window_title(&self) -> String {
        let gizli = if self.is_incognito() { " [Gizli]" } else { "" };
        let tab_info = format!("[Sekme {}/{}]{gizli}", self.active_tab + 1, self.tabs.len());
        if self.active().loading_url.is_some() {
            return format!(
                "{} Yukleniyor... {tab_info} — Anka Browser v0.7.0",
                self.loading_spinner_frame()
            );
        }
        match &self.active().page.page_title {
            Some(t) => format!("{t} {tab_info} — Anka Browser v0.7.0"),
            None => format!("Anka Browser v0.7.0 {tab_info} — Telek Engine"),
        }
    }

    pub fn shield_button_label(&self) -> String {
        if !self.shield_enabled {
            return "Kalkan: Kapali".to_string();
        }
        if self.is_site_shield_exception(self.current_url()) {
            return "Kalkan: Site Muaf".to_string();
        }
        let count = self.active().page.shield_blocked;
        if count > 0 {
            format!("🛡 Kalkan ({count})")
        } else {
            "🛡 Kalkan".to_string()
        }
    }

    /// Anka Kalkan korumasını açıp kapatır ve aktif sekmeyi yeni kurala göre yeniden yükler.
    pub fn toggle_shield(&mut self) -> bool {
        self.shield_enabled = !self.shield_enabled;
        let _ = self.reload_or_stop_async();
        self.shield_enabled
    }

    pub fn tab_has_favicon(&self, index: usize) -> bool {
        self.tabs
            .get(index)
            .and_then(|tab| tab.page.favicon_href.as_deref())
            .is_some_and(|h| h != "anka://rozet")
    }

    pub fn tab_favicon_badge(&self, index: usize) -> String {
        if self.tabs.get(index).is_some_and(|t| t.incognito) {
            return "🕵".to_string();
        }
        if self.tab_has_favicon(index) {
            return "◈".to_string();
        }
        let Some(tab) = self.tabs.get(index) else {
            return String::new();
        };
        if let Ok(parsed) = Url::parse(&tab.current_url) {
            if parsed.scheme == "file" {
                return "[F]".to_string();
            }
            if parsed.host == "anka.local" {
                return match parsed.path.as_str() {
                    "/hosgeldiniz" | "/" => "⌂".to_string(),
                    "/gizli" => "🕵".to_string(),
                    "/ayarlar" | "/ayarlar-kaydet" | "/ayarlar-sifirla" => "⚙".to_string(),
                    "/yer-imleri" => "★".to_string(),
                    "/gecmis" => "◷".to_string(),
                    "/indirilenler" => "↓".to_string(),
                    "/okuma-modu" => "📖".to_string(),
                    "/gelistirici" => "⟨⟩".to_string(),
                    _ => "A".to_string(),
                };
            }
            if let Some(ch) = parsed
                .host
                .trim_start_matches("www.")
                .chars()
                .find(|c| c.is_ascii_alphanumeric())
            {
                return format!("[{}]", ch.to_ascii_uppercase());
            }
        }
        "•".to_string()
    }

    pub fn is_tab_pinned(&self, index: usize) -> bool {
        self.tabs.get(index).is_some_and(|t| t.pinned)
    }

    /// Sekmeyi sabitler veya sabitlemeyi kaldırır; sabitlenen sekmeler sekme çubuğunun en solunda kümelenir.
    pub fn toggle_pin_tab(&mut self, index: usize) -> bool {
        if index >= self.tabs.len() {
            return false;
        }
        let next_pinned = !self.tabs[index].pinned;
        self.tabs[index].pinned = next_pinned;
        let pinned_count = self.tabs.iter().filter(|t| t.pinned).count();
        let target_idx = if next_pinned {
            pinned_count.saturating_sub(1)
        } else {
            pinned_count.min(self.tabs.len().saturating_sub(1))
        };
        self.move_tab_raw(index, target_idx);
        self.persist_session();
        true
    }

    pub fn tab_label(&self, index: usize) -> String {
        let Some(tab) = self.tabs.get(index) else {
            return format!("Sekme {}", index + 1);
        };
        if tab.loading_url.is_some() {
            let spin = if tab.loading_tick % 2 == 0 {
                "⟳"
            } else {
                "↻"
            };
            if tab.pinned {
                return format!("📌 {spin}");
            }
            return format!("{spin} Yukleniyor...");
        }
        let badge = self.tab_favicon_badge(index);
        if tab.pinned {
            return format!("📌 {badge}");
        }
        let ham_baslik = tab
            .page
            .page_title
            .as_deref()
            .unwrap_or(tab.current_url.as_str());
        let kisa: String = ham_baslik.chars().take(15).collect();
        if kisa.is_empty() {
            format!("{badge} Sekme {}", index + 1)
        } else {
            format!("{badge} {kisa}")
        }
    }

    fn record_snapshot_cookies_for_tab(
        &mut self,
        tab_idx: usize,
        request_url: &str,
        set_cookies: &[String],
    ) {
        if !set_cookies.is_empty()
            && let Ok(parsed) = Url::parse(request_url)
        {
            let is_incognito = self.tabs.get(tab_idx).is_some_and(|t| t.incognito);
            if is_incognito {
                for line in set_cookies {
                    self.incognito_cookies.store_header_line(&parsed, line);
                }
                return;
            }
            for line in set_cookies {
                self.cookies.store_header_line(&parsed, line);
            }
            self.persist_cookies();
        }
    }

    fn cookie_header_for_str(&self, raw_url: &str) -> Option<String> {
        let norm = normalize_address(raw_url);
        let stripped = norm.strip_prefix("view-source:").unwrap_or(&norm);
        let jar = if self.is_incognito() {
            &self.incognito_cookies
        } else {
            &self.cookies
        };
        Url::parse(stripped)
            .ok()
            .and_then(|u| jar.cookie_header_for(&u))
    }

    fn maybe_wipe_incognito_stores(&mut self) {
        if !self.tabs.iter().any(|t| t.incognito) {
            self.incognito_cookies.clear();
            self.incognito_local_storage.clear();
        }
    }

    fn push_blank_tab(&mut self, incognito: bool) -> usize {
        self.tabs.push(TabState {
            current_url: String::new(),
            page: RenderSnapshot::empty(),
            worker: TabWorkerClient::new(!cfg!(test)),
            loading_url: None,
            loading_tick: 0,
            nav_seq: 0,
            pending_load: None,
            history: Vec::new(),
            forward_history: Vec::new(),
            scroll_y: 0,
            focused_input: None,
            focused_nav_cmd: None,
            input_values: HashMap::new(),
            input_cursor: 0,
            input_sel_anchor: None,
            input_selected_all: false,
            pinned: false,
            incognito,
            zoom_percent: 100,
            find_open: false,
            find_query: String::new(),
            find_matches: Vec::new(),
            find_active: 0,
            hovered_cmd: None,
            hovered_href: None,
            reader_original_url: None,
        });
        self.active_tab = self.tabs.len() - 1;
        self.active_tab
    }

    pub fn new_tab(&mut self, initial_address: &str) -> usize {
        self.push_blank_tab(false);
        self.open_request(initial_address, None, false);
        self.persist_session();
        self.active_tab
    }

    pub fn new_tab_async(&mut self, initial_address: &str) -> usize {
        self.push_blank_tab(false);
        let _ = self.start_navigate_async(initial_address, None, false);
        self.persist_session();
        self.active_tab
    }

    /// Yalıtılmış bellek içi gizli sekme açar (`history.tsv`, `cookies.tsv`, `local_storage.tsv`, `session.tsv` yazmaz).
    pub fn new_incognito_tab(&mut self, initial_address: &str) -> usize {
        self.push_blank_tab(true);
        self.open_request(initial_address, None, false);
        self.persist_session();
        self.active_tab
    }

    /// Varsayılan gizli karşılama sayfasıyla yeni bir gizli sekme açar (`Ctrl+Shift+N`).
    pub fn new_incognito_tab_home(&mut self) -> usize {
        self.new_incognito_tab("http://anka.local/gizli")
    }

    /// Kullanıcının ayarladığı ana sayfa adresinde (`home_url`) yeni bir sekme açar.
    pub fn new_tab_home(&mut self) -> usize {
        let home = self.home_url().to_string();
        self.new_tab(&home)
    }

    fn move_tab_raw(&mut self, from_idx: usize, to_idx: usize) {
        if from_idx >= self.tabs.len() || to_idx >= self.tabs.len() || from_idx == to_idx {
            return;
        }
        let tab = self.tabs.remove(from_idx);
        self.tabs.insert(to_idx, tab);
        if self.active_tab == from_idx {
            self.active_tab = to_idx;
        } else if from_idx < to_idx
            && self.active_tab > from_idx
            && self.active_tab <= to_idx
        {
            self.active_tab -= 1;
        } else if from_idx > to_idx
            && self.active_tab >= to_idx
            && self.active_tab < from_idx
        {
            self.active_tab += 1;
        }
        self.persist_session();
    }

    /// Açık sekmeyi `from_idx` konumundan `to_idx` konumuna sürükle-bırak / menü / kısayolla taşır.
    pub fn move_tab(&mut self, from_idx: usize, to_idx: usize) -> bool {
        if from_idx >= self.tabs.len() || to_idx >= self.tabs.len() || from_idx == to_idx {
            return false;
        }
        if self.tabs[from_idx].pinned != self.tabs[to_idx].pinned {
            return false;
        }
        self.move_tab_raw(from_idx, to_idx);
        true
    }

    /// Açık tüm sekmeler arasında başlık veya URL'ye göre hızlı arama (`Ctrl+Shift+A`) yapar.
    pub fn search_open_tabs(&self, query: &str) -> Vec<TabSearchHit> {
        let q = query.trim().to_lowercase();
        let mut hits = Vec::new();
        for (idx, tab) in self.tabs.iter().enumerate() {
            let raw_title = tab.page.page_title.as_deref().unwrap_or("").trim();
            let title = if raw_title.is_empty() {
                tab.current_url.as_str()
            } else {
                raw_title
            };
            let matches = q.is_empty()
                || title.to_lowercase().contains(&q)
                || tab.current_url.to_lowercase().contains(&q);
            if matches {
                hits.push(TabSearchHit {
                    index: idx,
                    title: title.to_string(),
                    url: tab.current_url.clone(),
                    is_active: idx == self.active_tab,
                    pinned: tab.pinned,
                    incognito: tab.incognito,
                });
            }
        }
        hits
    }

    pub fn switch_tab(&mut self, index: usize) -> bool {
        if index < self.tabs.len() {
            self.active_tab = index;
            self.persist_session();
            true
        } else {
            false
        }
    }

    /// 1'den başlayan sekme numarası (`Ctrl+1..5`) ile doğrudan sekmeye geçer.
    pub fn switch_tab_number(&mut self, one_based: usize) -> bool {
        one_based
            .checked_sub(1)
            .is_some_and(|idx| self.switch_tab(idx))
    }

    /// Sekmeler arasında döngüsel olarak ileri (`Ctrl+Tab`) veya geri (`Ctrl+Shift+Tab`) geçer.
    pub fn cycle_tab(&mut self, reverse: bool) -> bool {
        let len = self.tabs.len();
        if len <= 1 {
            return false;
        }
        self.active_tab = if reverse {
            (self.active_tab + len - 1) % len
        } else {
            (self.active_tab + 1) % len
        };
        self.persist_session();
        true
    }

    pub fn close_active_tab(&mut self) {
        let _ = self.close_tab_at(self.active_tab);
    }

    /// Belirtilen indeksteki sekmeyi kapatır; sabitlenmiş sekme kapatılmaz, tek sekme kaldıysa güvenli başlangıç sayfasına döner.
    pub fn close_tab_at(&mut self, index: usize) -> bool {
        if index >= self.tabs.len() || self.tabs[index].pinned {
            return false;
        }
        let kapatilan = {
            let tab = &self.tabs[index];
            if !tab.incognito
                && !tab.current_url.is_empty()
                && (self.tabs.len() > 1 || tab.current_url != "http://anka.local/hosgeldiniz")
            {
                Some(ClosedTabRecord {
                    url: tab.current_url.clone(),
                    history: tab.history.clone(),
                    forward_history: tab.forward_history.clone(),
                    scroll_y: tab.scroll_y,
                    zoom_percent: tab.zoom_percent,
                })
            } else {
                None
            }
        };
        if let Some(rec) = kapatilan {
            if self.closed_tabs.len() >= MAX_CLOSED_TABS {
                self.closed_tabs.remove(0);
            }
            self.closed_tabs.push(rec);
        }

        if self.tabs.len() <= 1 {
            self.active_mut().incognito = false;
            self.maybe_wipe_incognito_stores();
            self.navigate("http://anka.local/hosgeldiniz", false);
            return true;
        }
        self.tabs.remove(index);
        if self.active_tab == index {
            if self.active_tab >= self.tabs.len() {
                self.active_tab = self.tabs.len() - 1;
            }
        } else if self.active_tab > index {
            self.active_tab -= 1;
        }
        self.maybe_wipe_incognito_stores();
        self.persist_session();
        true
    }

    /// Belirtilen indeksteki sekmeyi çoğaltır (`MAX_TAB_SLOTS` sınırına kadar).
    pub fn duplicate_tab_at(&mut self, index: usize) -> bool {
        if self.tabs.len() >= 5 {
            return false;
        }
        let Some((url, scroll_y, zoom_percent, incognito)) = self
            .tabs
            .get(index)
            .map(|t| (t.current_url.clone(), t.scroll_y, t.zoom_percent, t.incognito))
        else {
            return false;
        };
        let target = if url.is_empty() {
            if incognito {
                "http://anka.local/gizli".to_string()
            } else {
                "http://anka.local/hosgeldiniz".to_string()
            }
        } else {
            url
        };
        if incognito {
            self.new_incognito_tab(&target);
        } else {
            self.new_tab(&target);
        }
        let tab = self.active_mut();
        tab.scroll_y = scroll_y;
        tab.zoom_percent = zoom_percent;
        true
    }

    /// Belirtilen indeks ve sabitlenmiş sekmeler dışındaki diğer açık sekmeleri kapatıp arşive ekler.
    pub fn close_other_tabs(&mut self, keep_index: usize) -> bool {
        if self.tabs.len() <= 1 || keep_index >= self.tabs.len() {
            return false;
        }
        let mut next_tabs = Vec::with_capacity(self.tabs.len());
        let mut closed_any = false;
        let mut new_active = 0usize;
        for (idx, tab) in self.tabs.drain(..).enumerate() {
            if idx == keep_index || tab.pinned {
                if idx == keep_index {
                    new_active = next_tabs.len();
                }
                next_tabs.push(tab);
            } else {
                closed_any = true;
                if !tab.incognito
                    && !tab.current_url.is_empty()
                    && tab.current_url != "http://anka.local/hosgeldiniz"
                {
                    if self.closed_tabs.len() >= MAX_CLOSED_TABS {
                        self.closed_tabs.remove(0);
                    }
                    self.closed_tabs.push(ClosedTabRecord {
                        url: tab.current_url,
                        history: tab.history,
                        forward_history: tab.forward_history,
                        scroll_y: tab.scroll_y,
                        zoom_percent: tab.zoom_percent,
                    });
                }
            }
        }
        self.tabs = next_tabs;
        self.active_tab = new_active.min(self.tabs.len().saturating_sub(1));
        self.maybe_wipe_incognito_stores();
        if closed_any {
            self.persist_session();
        }
        closed_any
    }

    /// Kapatılan son sekmeyi geçmişi, kaydırma konumu ve yakınlaştırma oranıyla geri açar (`Ctrl+Shift+T`).
    pub fn reopen_closed_tab(&mut self) -> bool {
        if self.tabs.len() >= 5 {
            return false;
        }
        let Some(rec) = self.closed_tabs.pop() else {
            return false;
        };
        self.new_tab(&rec.url);
        let tab = self.active_mut();
        tab.history = rec.history;
        tab.forward_history = rec.forward_history;
        tab.scroll_y = rec.scroll_y;
        tab.zoom_percent = rec.zoom_percent;
        self.persist_session();
        true
    }

    pub fn is_current_bookmarked(&self) -> bool {
        let current = self.current_url();
        self.bookmarks.iter().any(|b| b.url == current)
    }

    /// Aktif sayfayı Yer İmlerine ekler/çıkarır ve değişikliği ANINDA diske kaydeder!
    pub fn toggle_bookmark(&mut self) -> bool {
        let current = self.current_url().to_string();
        if current.is_empty() || current.starts_with("http://anka.local/yer-imleri") {
            return false;
        }

        let added = if let Some(pos) = self.bookmarks.iter().position(|b| b.url == current) {
            self.bookmarks.remove(pos);
            false
        } else {
            let title = self
                .active()
                .page
                .page_title
                .clone()
                .unwrap_or_else(|| current.clone());
            self.bookmarks.push(Bookmark {
                title,
                url: current,
                folder: "Genel".to_string(),
            });
            true
        };

        self.persist_bookmarks();
        added
    }

    /// Belirtilen yer iminin başlığını ve klasörünü günceller ve `bookmarks.tsv`'ye yazar.
    pub fn rename_or_move_bookmark(&mut self, idx: usize, new_title: &str, new_folder: &str) -> bool {
        let Some(bm) = self.bookmarks.get_mut(idx) else {
            return false;
        };
        let clean_title = new_title.replace(['\t', '\r', '\n'], " ");
        let t = clean_title.trim();
        if !t.is_empty() {
            bm.title = t.to_string();
        }
        let clean_folder = new_folder.replace(['\t', '\r', '\n'], " ");
        let f = clean_folder.trim();
        bm.folder = if f.is_empty() {
            "Genel".to_string()
        } else {
            f.to_string()
        };
        self.persist_bookmarks();
        true
    }

    /// Belirtilen yer imini listeden kalıcı olarak siler.
    pub fn delete_bookmark(&mut self, idx: usize) -> bool {
        if idx >= self.bookmarks.len() {
            return false;
        }
        self.bookmarks.remove(idx);
        self.persist_bookmarks();
        true
    }

    fn build_bookmarks_http_response(
        &self,
        filter_query: &str,
        kind_filter: &str,
        folder_filter: &str,
        banner: Option<&str>,
    ) -> String {
        let needle = filter_query.trim().to_lowercase();
        let active_folder = folder_filter.trim();
        let mut folders: Vec<(String, usize)> = Vec::new();
        for bm in &self.bookmarks {
            let f_name = if bm.folder.trim().is_empty() {
                "Genel"
            } else {
                bm.folder.trim()
            };
            if let Some((_, cnt)) = folders
                .iter_mut()
                .find(|(existing, _)| existing.eq_ignore_ascii_case(f_name))
            {
                *cnt += 1;
            } else {
                folders.push((f_name.to_string(), 1));
            }
        }
        let mut folder_pills = String::new();
        for (folder, count) in &folders {
            let enc = percent_encode_query(folder);
            let safe_folder = html_escape(folder);
            let cls = if !active_folder.is_empty() && folder.eq_ignore_ascii_case(active_folder) {
                "pill klasor-aktif"
            } else {
                "pill"
            };
            folder_pills.push_str(&format!(
                "<a class=\"{cls}\" href=\"http://anka.local/yer-imleri?klasor={enc}\">{safe_folder} ({count})</a>"
            ));
        }

        let mut html_items = String::new();
        let mut matched_count = 0usize;
        for (orig_idx, bm) in self.bookmarks.iter().enumerate() {
            let is_local = bm.url.starts_with("http://anka.local") || bm.url.starts_with("file://");
            match kind_filter {
                "yerel" if !is_local => continue,
                "web" if is_local => continue,
                _ => {}
            }
            let bm_folder = if bm.folder.trim().is_empty() {
                "Genel"
            } else {
                bm.folder.trim()
            };
            if !active_folder.is_empty() && !bm_folder.eq_ignore_ascii_case(active_folder) {
                continue;
            }
            if !needle.is_empty()
                && !bm.title.to_lowercase().contains(&needle)
                && !bm.url.to_lowercase().contains(&needle)
                && !bm_folder.to_lowercase().contains(&needle)
            {
                continue;
            }
            matched_count += 1;
            let safe_title = html_escape(&bm.title);
            let safe_url = html_escape(&bm.url);
            let safe_folder = html_escape(bm_folder);
            html_items.push_str(&format!(
                "<div class=\"kart\">\
                 <p>{matched_count}. {safe_title} [{safe_folder}]</p>\
                 <a class=\"pill\" href=\"{safe_url}\">{safe_url}</a>\
                 <a class=\"sil-btn\" href=\"http://anka.local/yer-imleri-sil?i={orig_idx}\">Sil</a>\
                 <form action=\"http://anka.local/yer-imleri-duzenle?i={orig_idx}\">\
                 <input type=\"text\" name=\"baslik_{orig_idx}\" value=\"{safe_title}\" placeholder=\"Baslik\">\
                 <input type=\"text\" name=\"klasor_{orig_idx}\" value=\"{safe_folder}\" placeholder=\"Klasor\">\
                 <input type=\"submit\" value=\"Kaydet\">\
                 </form>\
                 </div>",
            ));
        }
        if html_items.is_empty() {
            html_items = if needle.is_empty() && kind_filter.is_empty() && active_folder.is_empty() {
                "<div id=\"duyuru\"><p>Henuz hic yer imi kaydetmediniz. Bir sayfadayken ustteki '* Yer Imi' butonuna basarak ekleyebilirsiniz.</p></div>".to_string()
            } else {
                "<div id=\"duyuru\"><p>Secilen filtreyle eslesen yer imi bulunamadi.</p></div>".to_string()
            };
        }

        let banner_html = banner
            .map(|msg| format!("<div id=\"duyuru\"><p>{}</p></div>", html_escape(msg)))
            .unwrap_or_default();
        let folder_bar = if folder_pills.is_empty() {
            String::new()
        } else {
            format!("<div style=\"margin: 6px 0px;\"><span>Klasorler: </span>{folder_pills}</div>")
        };

        let safe_filter = html_escape(filter_query);
        format!(
            concat!(
                "HTTP/1.1 200 OK\r\n",
                "Content-Type: text/html\r\n\r\n",
                "<html><head><title>Yer Imlerim</title><style>",
                "h1 {{ color: #1e40af; background-color: #eff6ff; border: 1px solid #93c5fd; font-size: 28px; }}",
                "h2 {{ color: #0f766e; font-size: 20px; }}",
                "p  {{ color: #1e293b; font-size: 16px; }}",
                ".pill {{ color: #1d4ed8; background-color: #dbeafe; border: 1px solid #60a5fa; font-size: 15px; }}",
                ".klasor-aktif {{ color: #ffffff; background-color: #2563eb; border: 1px solid #1d4ed8; font-weight: 700; }}",
                ".sil-btn {{ color: #ffffff; background-color: #dc2626; border: 1px solid #b91c1c; border-radius: 6px; font-size: 14px; }}",
                ".kart {{ color: #065f46; background-color: #ecfdf5; border: 1px solid #6ee7b7; padding: 8px; font-size: 16px; }}",
                "#duyuru {{ color: #9a3412; background-color: #ffedd5; border: 1px solid #fdba74; padding: 8px; font-size: 16px; }}",
                "</style></head><body>",
                "<h1>Anka Browser — Kalici Yer Imlerim ({} Kayit)</h1>",
                "<nav>",
                "<a class=\"pill\" href=\"http://anka.local/hosgeldiniz\">Ana Sayfa</a>",
                "<a class=\"pill\" href=\"http://anka.local/yer-imleri\">Tumu ({})</a>",
                "<a class=\"pill\" href=\"http://anka.local/yer-imleri?tur=yerel\">Dahili (anka.local)</a>",
                "<a class=\"pill\" href=\"http://anka.local/yer-imleri?tur=web\">Harici Web</a>",
                "<a class=\"pill\" href=\"http://anka.local/yer-imleri-disa-aktar\">HTML Disa Aktar</a>",
                "<a class=\"pill\" href=\"http://anka.local/yer-imleri-ice-aktar\">HTML Ice Aktar</a>",
                "<a class=\"pill\" href=\"http://anka.local/indirilenler\">Indirilenler (Ctrl+J)</a>",
                "</nav>",
                "{}",
                "{}",
                "<form action=\"http://anka.local/yer-imleri\">",
                "<input type=\"text\" name=\"q\" value=\"{}\" placeholder=\"Yer imlerinde baslik, URL veya klasor ara...\">",
                "<input type=\"submit\" value=\"Yer Imi Filtrele\">",
                "</form>",
                "<hr>",
                "{}",
                "</body></html>"
            ),
            matched_count,
            self.bookmarks.len(),
            folder_bar,
            banner_html,
            safe_filter,
            html_items
        )
    }

    fn build_bookmark_import_http_response(&self, banner: Option<&str>) -> String {
        let banner_html = banner
            .map(|msg| format!("<div id=\"duyuru\"><p>{}</p></div>", html_escape(msg)))
            .unwrap_or_default();
        format!(
            concat!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
                "<html><head><title>Yer Imleri HTML Ice Aktar</title><style>",
                "h1 {{ color: #1e40af; background-color: #eff6ff; border: 1px solid #93c5fd; border-radius: 8px; padding: 8px; font-size: 26px; }}",
                "p {{ color: #1e293b; font-size: 15px; }}",
                ".pill {{ color: #1d4ed8; background-color: #dbeafe; border: 1px solid #60a5fa; border-radius: 6px; font-size: 14px; text-decoration: none; }}",
                ".kart {{ background-color: #ecfdf5; border: 1px solid #6ee7b7; border-radius: 8px; padding: 10px; }}",
                "#duyuru {{ color: #065f46; background-color: #d1fae5; border: 1px solid #34d399; border-radius: 8px; padding: 8px; }}",
                "</style></head><body>",
                "<h1>Netscape bookmarks.html Ice Aktarma</h1>",
                "<nav><a class=\"pill\" href=\"http://anka.local/yer-imleri\">Yer Imlerine Don</a>",
                "<a class=\"pill\" href=\"http://anka.local/hosgeldiniz\">Ana Sayfa</a></nav>",
                "{}",
                "<div class=\"kart\">",
                "<p>Chrome, Firefox, Edge veya Anka Browser'dan disa aktarilan HTML dosyasinin yolunu girin veya HTML icerigini yapistirin (Toplam yer imi: {}):</p>",
                "<form action=\"http://anka.local/yer-imleri-ice-aktar-yukle\" method=\"POST\">",
                "<p>Dosya Yolu (.html):</p>",
                "<input type=\"text\" name=\"dosya\" placeholder=\"/home/.../bookmarks.html\">",
                "<p>Veya Netscape Bookmark HTML Icerigi:</p>",
                "<textarea name=\"html\" placeholder=\"&lt;!DOCTYPE NETSCAPE-Bookmark-file-1&gt;...\"></textarea>",
                "<input type=\"submit\" value=\"Yer Imlerini Ice Aktar\">",
                "</form></div></body></html>"
            ),
            banner_html,
            self.bookmarks.len()
        )
    }

    fn build_history_http_response(&self, filter_query: &str) -> String {
        let needle = filter_query.trim().to_lowercase();
        let mut items_html = String::new();
        let mut matched_count = 0usize;

        for entry in &self.history_entries {
            if !needle.is_empty()
                && !entry.title.to_lowercase().contains(&needle)
                && !entry.url.to_lowercase().contains(&needle)
            {
                continue;
            }
            matched_count += 1;
            let safe_title = html_escape(&entry.title);
            let safe_url = html_escape(&entry.url);
            let when = format_epoch_utc(entry.visited_epoch);
            items_html.push_str(&format!(
                "<div class=\"kart\"><p>{matched_count}. {safe_title} ({when})</p><a class=\"pill\" href=\"{safe_url}\">{safe_url}</a></div>"
            ));
        }

        if items_html.is_empty() {
            items_html = if needle.is_empty() {
                "<div id=\"duyuru\"><p>Henuz hic gezinme gecmisi kaydi yok.</p></div>".to_string()
            } else {
                format!(
                    "<div id=\"duyuru\"><p>\"{}\" aramasiyla eslesen kayit bulunamadi.</p></div>",
                    html_escape(filter_query)
                )
            };
        }

        let safe_filter = html_escape(filter_query);
        format!(
            concat!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
                "<html><head><title>Gezinme Gecmisi</title><style>",
                "h1 {{ color: #1e3a8a; background-color: #eff6ff; border: 1px solid #bfdbfe; border-radius: 8px; padding: 8px; font-size: 26px; }}",
                "p {{ color: #1e293b; font-size: 15px; }}",
                ".pill {{ color: #1e40af; background-color: #dbeafe; border: 1px solid #93c5fd; border-radius: 6px; font-size: 14px; }}",
                ".cikis {{ color: #ffffff; background-color: #dc2626; border: 1px solid #b91c1c; border-radius: 6px; font-size: 14px; }}",
                ".kart {{ color: #065f46; background-color: #ecfdf5; border: 1px solid #6ee7b7; border-radius: 8px; padding: 8px; font-size: 15px; }}",
                "#duyuru {{ color: #9a3412; background-color: #ffedd5; border: 1px solid #fdba74; border-radius: 8px; padding: 8px; font-size: 15px; }}",
                "</style></head><body>",
                "<h1>Anka Tarayici Gecmisi ({} Kayit)</h1>",
                "<nav>",
                "<a class=\"pill\" href=\"http://anka.local/hosgeldiniz\">Ana Sayfa</a>",
                "<a class=\"pill\" href=\"http://anka.local/gecmis\">Tum Gecmis</a>",
                "<a class=\"pill\" href=\"http://anka.local/gecmis-disa-aktar\">HTML Disa Aktar</a>",
                "<a class=\"cikis\" href=\"http://anka.local/gecmis-temizle\">Gecmisi Temizle</a>",
                "</nav>",
                "<form action=\"http://anka.local/gecmis\">",
                "<input type=\"text\" name=\"q\" value=\"{}\" placeholder=\"Gecmiste baslik veya adres ara...\">",
                "<input type=\"submit\" value=\"Gecmiste Ara\">",
                "</form>",
                "{}",
                "</body></html>"
            ),
            matched_count, safe_filter, items_html
        )
    }

    fn build_downloads_http_response(&self, filter_query: &str, status_filter: &str) -> String {
        self.build_downloads_http_response_with_notice(filter_query, status_filter, None)
    }

    fn build_downloads_http_response_with_notice(
        &self,
        filter_query: &str,
        status_filter: &str,
        notice: Option<&str>,
    ) -> String {
        let needle = filter_query.trim().to_lowercase();
        let mut items_html = String::new();
        let mut matched_count = 0usize;
        for (orig_idx, d) in self.downloads.iter().enumerate() {
            let is_ok = d.status.starts_with("Tamamlandi");
            let is_paused = d.status == "Duraklatildi";
            let is_active = d.status == "Indiriliyor";
            match status_filter {
                "ok" if !is_ok => continue,
                "durak" if !(is_paused || is_active) => continue,
                "err" if (is_ok || is_paused || is_active) => continue,
                _ => {}
            }
            if !needle.is_empty()
                && !d.filename.to_lowercase().contains(&needle)
                && !d.url.to_lowercase().contains(&needle)
                && !d.status.to_lowercase().contains(&needle)
            {
                continue;
            }
            matched_count += 1;
            let safe_name = html_escape(&d.filename);
            let safe_url = html_escape(&d.url);
            let safe_path = html_escape(&d.saved_path);
            let safe_status = html_escape(&d.status);
            let when = format_epoch_utc(d.downloaded_epoch);
            let card_cls = if is_ok {
                "kart"
            } else if is_paused || is_active {
                "bekle"
            } else {
                "hata"
            };
            let mut action_btns = String::new();
            if is_ok && !d.saved_path.is_empty() {
                let file_url = html_escape(&Self::path_to_file_url(&d.saved_path));
                action_btns.push_str(&format!(
                    "<a class=\"pill\" href=\"{file_url}\">Dosyayi Tarayicida Ac</a> "
                ));
            }
            if !d.saved_path.is_empty() || self.downloads_dir.is_some() {
                action_btns.push_str(&format!(
                    "<a class=\"pill\" href=\"http://anka.local/indirilenler-klasor?i={orig_idx}\">Klasorde Ac</a> "
                ));
            }
            if is_active {
                action_btns.push_str(&format!(
                    "<a class=\"pill\" href=\"http://anka.local/indirilenler-duraklat?i={orig_idx}\">Duraklat</a>"
                ));
            } else if is_paused {
                action_btns.push_str(&format!(
                    "<a class=\"pill\" href=\"http://anka.local/indirilenler-surdur?i={orig_idx}\">Surdur</a> "
                ));
                action_btns.push_str(&format!(
                    "<a class=\"pill\" href=\"http://anka.local/indirilenler-sil?i={orig_idx}\">Sil</a>"
                ));
            } else {
                let lbl = if is_ok { "Tekrar Indir" } else { "Yeniden Dene" };
                action_btns.push_str(&format!(
                    "<a class=\"pill\" href=\"http://anka.local/indirilenler-surdur?i={orig_idx}\">{lbl}</a> "
                ));
                action_btns.push_str(&format!(
                    "<a class=\"pill\" href=\"http://anka.local/indirilenler-sil?i={orig_idx}\">Sil</a>"
                ));
            }
            let live_progress = if is_active {
                let (got, tot) = self
                    .pending_downloads
                    .iter()
                    .find(|t| t.entry_idx == orig_idx)
                    .map_or((d.size_bytes, 0usize), |t| {
                        (
                            t.bytes_received.load(Ordering::Relaxed).max(d.size_bytes),
                            t.total_bytes.load(Ordering::Relaxed),
                        )
                    });
                let speed_eta = self
                    .download_speed_and_eta(orig_idx)
                    .map(|(spd, eta)| format_speed_and_eta(spd, eta));
                if tot > 0 {
                    let pct = ((got as u128 * 100) / (tot as u128)).min(100) as usize;
                    let spd_suffix = speed_eta
                        .map(|s| format!(" — {s}"))
                        .unwrap_or_default();
                    format!(
                        "<progress value=\"{pct}\" max=\"100\"></progress>\
                         <p>Canli Ilerleme: %{pct} ({} / {}){spd_suffix}</p>",
                        format_human_bytes(got),
                        format_human_bytes(tot)
                    )
                } else {
                    let spd_suffix = speed_eta
                        .map(|s| format!(" — {s}"))
                        .unwrap_or_default();
                    format!(
                        "<progress value=\"45\" max=\"100\"></progress>\
                         <p>Indirilen: {} (boyut akistan okunuyor){spd_suffix}</p>",
                        format_human_bytes(got)
                    )
                }
            } else {
                String::new()
            };
            let path_line = if safe_path.is_empty() {
                String::new()
            } else {
                format!("<p>Konum: {safe_path}</p>")
            };
            let human_size = format_human_bytes(d.size_bytes);
            let integrity_line = if d.sha256_hex.is_empty() {
                String::new()
            } else {
                let verify_tag = if is_ok && !d.saved_path.is_empty() {
                    match std::fs::metadata(&d.saved_path) {
                        Ok(meta) if meta.len() <= 8 * 1024 * 1024 => {
                            match std::fs::read(&d.saved_path) {
                                Ok(disk_bytes) => {
                                    if compute_sha256_hex(&disk_bytes) == d.sha256_hex {
                                        "✓ Disk Dogrulandi"
                                    } else {
                                        "⚠ Hash Uyusmuyor"
                                    }
                                }
                                Err(_) => "⚠ Dosya Okunamadi",
                            }
                        }
                        Ok(_) => "Bilgi Kayitli",
                        Err(_) => "⚠ Diskte Eksik",
                    }
                } else {
                    "Ozet Hazir"
                };
                format!(
                    "<p>SHA-256 ({verify_tag}): {}</p>",
                    html_escape(&d.sha256_hex)
                )
            };
            items_html.push_str(&format!(
                "<div class=\"{card_cls}\">\
                 <p>{matched_count}. [{safe_status}] {safe_name} ({human_size} | {size} bayt | {when})</p>\
                 {live_progress}\
                 <p>Kaynak: {safe_url}</p>\
                 {path_line}\
                 {integrity_line}\
                 <nav>{action_btns}</nav>\
                 </div>",
                size = d.size_bytes,
            ));
        }
        if items_html.is_empty() {
            items_html = if needle.is_empty() && status_filter.is_empty() {
                "<div id=\"duyuru\"><p>Henuz indirilen veya disa aktarilan dosya yok. Ctrl+S, Sag Tik -> Indir veya Yer Imleri/Gecmis -> HTML Disa Aktar ile dosya kaydedebilirsiniz.</p></div>".to_string()
            } else {
                "<div id=\"duyuru\"><p>Secilen filtreyle eslesen indirme kaydi bulunamadi.</p></div>".to_string()
            };
        }

        let notice_html = notice
            .map(|msg| format!("<div id=\"duyuru\"><p>{}</p></div>", html_escape(msg)))
            .unwrap_or_default();
        let safe_filter = html_escape(filter_query);
        format!(
            concat!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
                "<html><head><title>Indirilenler (Ctrl+J)</title><style>",
                "h1 {{ color: #1e3a8a; background-color: #eff6ff; border: 1px solid #bfdbfe; border-radius: 8px; padding: 8px; font-size: 26px; }}",
                "p {{ color: #1e293b; font-size: 15px; }}",
                ".pill {{ color: #1e40af; background-color: #dbeafe; border: 1px solid #93c5fd; border-radius: 6px; font-size: 14px; }}",
                ".cikis {{ color: #ffffff; background-color: #dc2626; border: 1px solid #b91c1c; border-radius: 6px; font-size: 14px; }}",
                ".kart {{ color: #065f46; background-color: #ecfdf5; border: 1px solid #6ee7b7; border-radius: 8px; padding: 8px; font-size: 15px; }}",
                ".bekle {{ color: #92400e; background-color: #fef3c7; border: 1px solid #fcd34d; border-radius: 8px; padding: 8px; font-size: 15px; }}",
                ".hata {{ color: #991b1b; background-color: #fef2f2; border: 1px solid #fca5a5; border-radius: 8px; padding: 8px; font-size: 15px; }}",
                "#duyuru {{ color: #9a3412; background-color: #ffedd5; border: 1px solid #fdba74; border-radius: 8px; padding: 8px; font-size: 15px; }}",
                "</style></head><body>",
                "<h1>Anka Indirme Yoneticisi ({} Dosya)</h1>",
                "<nav>",
                "<a class=\"pill\" href=\"http://anka.local/hosgeldiniz\">Ana Sayfa</a>",
                "<a class=\"pill\" href=\"http://anka.local/indirilenler\">Tumu ({})</a>",
                "<a class=\"pill\" href=\"http://anka.local/indirilenler?durum=ok\">Tamamlananlar</a>",
                "<a class=\"pill\" href=\"http://anka.local/indirilenler?durum=durak\">Bekleyen / Duraklatilan</a>",
                "<a class=\"pill\" href=\"http://anka.local/indirilenler?durum=err\">Hatalar</a>",
                "<a class=\"pill\" href=\"http://anka.local/yer-imleri-disa-aktar\">Yer Imlerini HTML Disa Aktar</a>",
                "<a class=\"pill\" href=\"http://anka.local/gecmis-disa-aktar\">Gecmisi HTML Disa Aktar</a>",
                "<a class=\"pill\" href=\"http://anka.local/indirilenler-tamamlananlari-temizle\">Tamamlananlari Temizle</a>",
                "<a class=\"cikis\" href=\"http://anka.local/indirilenler-temizle\">Listeyi Temizle</a>",
                "</nav>",
                "{}",
                "<form action=\"http://anka.local/indirilenler\">",
                "<input type=\"text\" name=\"q\" value=\"{}\" placeholder=\"Dosya adi, URL veya durum filtrele...\">",
                "<input type=\"submit\" value=\"Indirmelerde Ara\">",
                "</form>",
                "<hr>{}",
                "</body></html>"
            ),
            matched_count,
            self.downloads.len(),
            notice_html,
            safe_filter,
            items_html
        )
    }

    fn build_export_http_response(title: &str, result: Result<DownloadEntry, String>) -> String {
        let body = match result {
            Ok(d) => {
                let f_url = html_escape(&Self::path_to_file_url(&d.saved_path));
                let s_path = html_escape(&d.saved_path);
                let s_name = html_escape(&d.filename);
                format!(
                    "<div class=\"kart\">\
                     <p>{title} basariyla diske aktarildi!</p>\
                     <p>Dosya: {s_name} ({} bayt)</p>\
                     <p>Tam Yol: {s_path}</p>\
                     <nav>\
                     <a class=\"pill\" href=\"{f_url}\">Disa Aktarilan HTML'i Ac</a>\
                     <a class=\"pill\" href=\"http://anka.local/indirilenler\">Indirilenlere Git (Ctrl+J)</a>\
                     <a class=\"pill\" href=\"http://anka.local/hosgeldiniz\">Ana Sayfa</a>\
                     </nav></div>",
                    d.size_bytes
                )
            }
            Err(e) => format!(
                "<div id=\"duyuru\"><p>Disa aktarma hatasi: {}</p>\
                 <a class=\"pill\" href=\"http://anka.local/hosgeldiniz\">Ana Sayfa</a></div>",
                html_escape(&e)
            ),
        };
        format!(
            concat!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
                "<html><head><title>HTML Disa Aktar</title><style>",
                "h1 {{ color: #065f46; background-color: #ecfdf5; border: 1px solid #6ee7b7; border-radius: 8px; padding: 8px; }}",
                "p {{ color: #1e293b; font-size: 15px; }}",
                ".pill {{ color: #1e40af; background-color: #dbeafe; border: 1px solid #93c5fd; border-radius: 6px; font-size: 14px; }}",
                ".kart {{ color: #065f46; background-color: #ecfdf5; border: 1px solid #6ee7b7; border-radius: 8px; padding: 10px; }}",
                "#duyuru {{ color: #9a3412; background-color: #ffedd5; border: 1px solid #fdba74; border-radius: 8px; padding: 10px; }}",
                "</style></head><body><h1>{}</h1>{}</body></html>"
            ),
            html_escape(title),
            body
        )
    }

    fn build_devtools_http_response(&self, inspected_url: &str, snap: &RenderSnapshot) -> String {
        let is_incog = self.is_incognito();
        let active_jar = if is_incog {
            &self.incognito_cookies
        } else {
            &self.cookies
        };
        let mut cookie_html = String::new();
        for c in active_jar.all() {
            let lifetime = if is_incog {
                "Gizli Bellek (Gecici)"
            } else if c.expires_epoch.is_some() {
                "Kalici (Disk)"
            } else {
                "Oturum"
            };
            let mut flags = String::new();
            if c.secure {
                flags.push_str(" Secure");
            }
            if c.http_only {
                flags.push_str(" HttpOnly");
            }
            cookie_html.push_str(&format!(
                "<div class=\"kart\"><p>{} = {}</p><p>Alan: {}{} | Tur: {}{}</p></div>",
                html_escape(&c.name),
                html_escape(&c.value),
                html_escape(&c.domain),
                html_escape(&c.path),
                lifetime,
                flags
            ));
        }
        if cookie_html.is_empty() {
            cookie_html =
                "<div id=\"duyuru\"><p>CookieJar su an bos. Oturum Testi sayfasindan POST ile giris yaparak kalici cerez olusturabilirsiniz.</p></div>"
                    .to_string();
        }

        let mut logs_html = String::new();
        let mut err_count = 0usize;
        for (i, line) in snap.js_logs.iter().enumerate() {
            let color_attr = if line.starts_with("[Hata]") {
                err_count += 1;
                " style=\"color: #f87171;\""
            } else if line.starts_with("[Uyari]") {
                " style=\"color: #fbbf24;\""
            } else {
                ""
            };
            logs_html.push_str(&format!(
                "<li{color_attr}>[{}] {}</li>",
                i + 1,
                html_escape(line)
            ));
        }
        if logs_html.is_empty() {
            logs_html = "<li>(Bu sayfada henuz JS console.log kaydi yok)</li>".to_string();
        }

        let safe_url = html_escape(inspected_url);
        let source_target = if inspected_url.starts_with("view-source:") {
            inspected_url.to_string()
        } else {
            format!("view-source:{inspected_url}")
        };
        let safe_source_url = html_escape(&source_target);

        let inspected_origin = Url::parse(&normalize_address(inspected_url))
            .map(|u| storage_origin_from_url(&u))
            .unwrap_or_else(|_| "http://anka.local".to_string());
        let mut ls_html = String::new();
        let mut ls_count = 0usize;
        let active_ls_store = if is_incog {
            &self.incognito_local_storage
        } else {
            &self.local_storage
        };
        if let Some(entries) = active_ls_store.get(&inspected_origin) {
            ls_count = entries.len();
            for (k, v) in entries {
                ls_html.push_str(&format!(
                    "<div class=\"kart\"><p>{} = {}</p></div>",
                    html_escape(k),
                    html_escape(v)
                ));
            }
        }
        if ls_html.is_empty() {
            ls_html = "<div id=\"duyuru\"><p>Bu origin icin kayitli localStorage anahtari yok.</p></div>".to_string();
        }

        let tel = network_telemetry();
        let throttle_now = download_throttle_kbps();
        let throttle_label = if throttle_now == 0 {
            "Sinirsiz".to_string()
        } else {
            format!("{throttle_now} KB/s")
        };

        format!(
            concat!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
                "<html><head><title>Gelistirici Araclari (DevTools)</title><style>",
                "h1 {{ color: #1e293b; background-color: #f1f5f9; border: 1px solid #cbd5e1; border-radius: 8px; padding: 8px; font-size: 26px; }}",
                "h2 {{ color: #1d4ed8; font-size: 19px; }}",
                "p, li {{ color: #334155; font-size: 15px; }}",
                ".pill {{ color: #1e40af; background-color: #dbeafe; border: 1px solid #93c5fd; border-radius: 6px; font-size: 14px; }}",
                ".cikis {{ color: #ffffff; background-color: #dc2626; border: 1px solid #b91c1c; border-radius: 6px; font-size: 14px; }}",
                ".kart {{ color: #065f46; background-color: #ecfdf5; border: 1px solid #6ee7b7; border-radius: 8px; padding: 8px; font-size: 15px; }}",
                "#duyuru {{ color: #9a3412; background-color: #ffedd5; border: 1px solid #fdba74; border-radius: 8px; padding: 8px; font-size: 15px; }}",
                ".konsol {{ color: #e2e8f0; background-color: #0f172a; border: 1px solid #334155; border-radius: 8px; padding: 10px; font-size: 14px; }}",
                "</style></head><body>",
                "<h1>Anka DevTools — Sekme &amp; Ag Mufettisi</h1>",
                "<nav>",
                "<a class=\"pill\" href=\"http://anka.local/hosgeldiniz\">Ana Sayfa</a>",
                "<a class=\"pill\" href=\"http://anka.local/ara\">Yerel Arama ({} Belge)</a>",
                "<a class=\"pill\" href=\"{}\">Sayfa Kaynagini Gor (Ctrl+U)</a>",
                "<a class=\"cikis\" href=\"http://anka.local/cerez-temizle\">Cerezleri Temizle</a>",
                "<a class=\"cikis\" href=\"http://anka.local/depolama-temizle\">Depolamayi Temizle</a>",
                "</nav>",
                "<div class=\"kart\"><p>Incelenen Adres: {} | Isci PID: {} | Anka Kalkan Engeli: {}</p>",
                "<p>Ag Telemetrisi: DNS Isabet={}, DNS On-Cozumleme={}, H2 Havuz={}, GOAWAY={}, WS-Deflate={}, Toplam={} KB | Indirme Limiti: {}</p>",
                "<p><a class=\"pill\" href=\"http://anka.local/gelistirici?throttle=0\">Hiz: Sinirsiz</a> <a class=\"pill\" href=\"http://anka.local/gelistirici?throttle=256\">Hiz: 256 KB/s</a> <a class=\"pill\" href=\"http://anka.local/gelistirici?throttle=64\">Hiz: 64 KB/s (Yavas Ag)</a></p></div>",
                "<h2>1. JavaScript Konsol Ciktisi ({} Kayit, {} Hata)</h2>",
                "<div class=\"konsol\"><ul>{}</ul></div>",
                "<h2>2. Cookie Jar ({} Aktif Cerez)</h2>",
                "{}",
                "<h2>3. localStorage — {} ({} Anahtar)</h2>",
                "{}",
                "</body></html>"
            ),
            self.search_index.doc_count(),
            safe_source_url,
            safe_url,
            snap.pid,
            snap.shield_blocked,
            tel.dns_cache_hits,
            tel.dns_prefetched,
            tel.h2_pool_hits,
            tel.h2_goaways,
            tel.ws_deflate_connections,
            tel.bytes_received / 1024,
            throttle_label,
            snap.js_logs.len(),
            err_count,
            logs_html,
            self.cookies.count(),
            cookie_html,
            html_escape(&inspected_origin),
            ls_count,
            ls_html
        )
    }

    fn build_search_http_response(&self, query: &str) -> String {
        let trimmed_q = query.trim();
        let hits = if trimmed_q.is_empty() {
            Vec::new()
        } else {
            self.search_index.search(trimmed_q, 25)
        };
        let mut results_html = String::new();
        if trimmed_q.is_empty() {
            results_html = format!(
                "<div class=\"kart\"><p>Yerel ters indekste su an {} belge ve {} farkli terim dizinlenmis durumda. Normal sekmelerde gezindiginiz sayfalar otomatik olarak indekslenir; gizli sekmeler kesinlikle disarida birakilir.</p></div>",
                self.search_index.doc_count(),
                self.search_index.term_count()
            );
        } else if hits.is_empty() {
            results_html = format!(
                "<div id=\"duyuru\"><p>&quot;{}&quot; sorgusu ile eslesen dizinlenmis sayfa bulunamadi.</p></div>",
                html_escape(trimmed_q)
            );
        } else {
            for hit in &hits {
                results_html.push_str(&format!(
                    "<div class=\"kart\"><p><a href=\"{}\"><b>{}</b></a> (Puan: {})</p><p class=\"url\">{}</p><p>{}</p></div>",
                    html_escape(&hit.url),
                    html_escape(&hit.title),
                    hit.score,
                    html_escape(&hit.url),
                    html_escape(&hit.snippet),
                ));
            }
        }
        format!(
            concat!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
                "<html><head><title>Anka Yerel Arama</title><style>",
                "h1 {{ color: #1e3a8a; background-color: #eff6ff; border: 1px solid #bfdbfe; border-radius: 8px; padding: 8px; font-size: 24px; }}",
                "p {{ color: #334155; font-size: 14px; line-height: 20px; }}",
                ".url {{ color: #0f766e; font-family: monospace; font-size: 12px; }}",
                ".pill {{ color: #1e40af; background-color: #dbeafe; border: 1px solid #93c5fd; border-radius: 6px; font-size: 14px; padding: 4px 8px; text-decoration: none; }}",
                ".cikis {{ color: #ffffff; background-color: #dc2626; border: 1px solid #b91c1c; border-radius: 6px; font-size: 14px; padding: 4px 8px; text-decoration: none; }}",
                ".kart {{ background-color: #f8fafc; border: 1px solid #cbd5e1; border-radius: 8px; padding: 10px; margin-bottom: 10px; }}",
                "#duyuru {{ color: #9a3412; background-color: #ffedd5; border: 1px solid #fdba74; border-radius: 8px; padding: 10px; }}",
                "</style></head><body>",
                "<h1>Anka Yerel HTML Arama ({} Belge / {} Terim)</h1>",
                "<nav><a class=\"pill\" href=\"http://anka.local/hosgeldiniz\">Ana Sayfa</a> ",
                "<a class=\"pill\" href=\"http://anka.local/gelistirici\">DevTools</a> ",
                "<a class=\"cikis\" href=\"http://anka.local/ara-temizle\">Dizini Temizle</a></nav>",
                "<form action=\"http://anka.local/ara\">",
                "<input type=\"text\" name=\"q\" value=\"{}\" placeholder=\"Dizinlenmis sayfalarda ara (orn. rust, tablo, canvas)...\">",
                "<input type=\"submit\" value=\"Yerel Dizinde Ara\">",
                "</form><hr>{}</body></html>"
            ),
            self.search_index.doc_count(),
            self.search_index.term_count(),
            html_escape(trimmed_q),
            results_html
        )
    }

    fn build_settings_http_response(&self, banner: Option<&str>) -> String {
        let safe_engine = html_escape(&self.settings.search_engine);
        let safe_home = html_escape(&self.settings.home_url);
        let safe_theme = html_escape(&self.settings.theme);
        let shield_text = if self.settings.default_shield {
            "acik"
        } else {
            "kapali"
        };
        let theme_label = if self.is_dark_theme() {
            "Koyu Tema (Dark)"
        } else {
            "Acik Tema (Light)"
        };
        let settings_path_str = self
            .settings_file
            .as_ref()
            .map(|p| html_escape(&p.to_string_lossy()))
            .unwrap_or_else(|| "(Test Bellegi)".to_string());
        let engine_label = match self.settings.search_engine.as_str() {
            "wikipedia_tr" => "Vikipedi Turkce (tr.wikipedia.org)",
            "google" => "Google Arama (google.com)",
            "bing" => "Microsoft Bing (bing.com)",
            _ => "DuckDuckGo (duckduckgo.com)",
        };
        let banner_html = banner
            .map(|msg| {
                format!(
                    "<div id=\"duyuru\"><p>{}</p></div>",
                    html_escape(msg)
                )
            })
            .unwrap_or_default();
        let (body_bg, txt_col, card_bg, h1_bg, h1_fg) = if self.is_dark_theme() {
            ("#0f172a", "#e2e8f0", "#1e293b", "#1e293b", "#60a5fa")
        } else {
            ("#f8fafc", "#1e293b", "#ecfdf5", "#eff6ff", "#1e40af")
        };

        format!(
            concat!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
                "<html><head><title>Anka Ayarlar</title><style>",
                ":root {{ --ayar-vurgu: {}; --ayar-arka: {}; --sayfa-arka: {}; --yazi: {}; --kart-arka: {}; }}",
                "body {{ background-color: var(--sayfa-arka); color: var(--yazi); font-family: sans-serif; padding: 14px; }}",
                "h1 {{ color: var(--ayar-vurgu); background-color: var(--ayar-arka); border: 1px solid #93c5fd; border-radius: 8px; padding: 8px; font-size: 26px; }}",
                "h2 {{ color: #0d9488; font-size: 19px; }}",
                "p {{ color: var(--yazi); font-size: 15px; }}",
                ".pill {{ color: #1e40af; background-color: #dbeafe; border: 1px solid #93c5fd; border-radius: 6px; font-size: 14px; text-decoration: none; }}",
                ".cikis {{ color: #ffffff; background-color: #dc2626; border: 1px solid #b91c1c; border-radius: 6px; font-size: 14px; text-decoration: none; }}",
                ".kart {{ color: var(--yazi); background-color: var(--kart-arka); border-left: 4px solid #10b981; border-radius: 8px; padding: 8px; font-size: 15px; }}",
                "#duyuru {{ color: #065f46; background-color: #d1fae5; border-left: 4px solid #059669; border-radius: 8px; padding: 8px; font-size: 15px; }}",
                "</style></head><body>",
                "<h1>Anka Browser — Yerlesik Ayarlar</h1>",
                "<nav>",
                "<a class=\"pill\" href=\"http://anka.local/hosgeldiniz\">Ana Sayfa</a>",
                "<a class=\"pill\" href=\"http://anka.local/yer-imleri\">Yer Imleri</a>",
                "<a class=\"pill\" href=\"http://anka.local/indirilenler\">Indirilenler</a>",
                "<a class=\"cikis\" href=\"http://anka.local/oturumu-sifirla\">Oturumu Sifirla</a>",
                "<a class=\"cikis\" href=\"http://anka.local/ayarlar-sifirla\">Varsayilanlara Sifirla</a>",
                "</nav>",
                "{}",
                "<div class=\"kart\">",
                "<p>Aktif Arama Motoru: {} ({})</p>",
                "<p>Ana Sayfa ve Yeni Sekme Adresi: {}</p>",
                "<p>Varsayilan Anka Kalkan: {}</p>",
                "<p>Arayuz Temasi: {} ({})</p>",
                "<p>Kalici Dosya: {}</p>",
                "</div>",
                "<h2>Hizli Tercihler (Arama Motoru, Kalkan &amp; Tema)</h2>",
                "<nav>",
                "<a class=\"pill\" href=\"http://anka.local/ayarlar-kaydet?motor=duckduckgo\">DuckDuckGo</a>",
                "<a class=\"pill\" href=\"http://anka.local/ayarlar-kaydet?motor=wikipedia_tr\">Vikipedi Turkce</a>",
                "<a class=\"pill\" href=\"http://anka.local/ayarlar-kaydet?motor=google\">Google</a>",
                "<a class=\"pill\" href=\"http://anka.local/ayarlar-kaydet?motor=bing\">Bing</a>",
                "<a class=\"pill\" href=\"http://anka.local/ayarlar-kaydet?kalkan=1\">Kalkan: Acik</a>",
                "<a class=\"pill\" href=\"http://anka.local/ayarlar-kaydet?kalkan=0\">Kalkan: Kapali</a>",
                "<a class=\"pill\" href=\"http://anka.local/ayarlar-kaydet?tema=light\">Tema: Acik</a>",
                "<a class=\"pill\" href=\"http://anka.local/ayarlar-kaydet?tema=dark\">Tema: Koyu</a>",
                "</nav>",
                "<h2>Ozel Ayar Formu (Degistir &amp; Kaydet)</h2>",
                "<form action=\"http://anka.local/ayarlar-kaydet\">",
                "<p>Arama Motoru (duckduckgo | wikipedia_tr | google | bing):</p>",
                "<input type=\"text\" name=\"motor\" value=\"{}\" placeholder=\"duckduckgo | wikipedia_tr | google | bing\">",
                "<p>Ana Sayfa / Yeni Sekme URL'si:</p>",
                "<input type=\"text\" name=\"home_url\" value=\"{}\" placeholder=\"http://anka.local/hosgeldiniz\">",
                "<p>Varsayilan Anka Kalkan (acik | kapali):</p>",
                "<input type=\"text\" name=\"kalkan\" value=\"{}\" placeholder=\"acik | kapali\">",
                "<p>Chrome Arayuz Temasi (light | dark):</p>",
                "<input type=\"text\" name=\"tema\" value=\"{}\" placeholder=\"light | dark\">",
                "<input type=\"submit\" value=\"Ayarlari Kaydet\">",
                "</form>",
                "<h2>Site Bazli Anka Kalkan Muafiyetleri ({})</h2>",
                "{}",
                "<form action=\"http://anka.local/kalkan-muaf-ekle\">",
                "<input type=\"text\" name=\"host\" placeholder=\"Muaf tutulacak alan adi (orn: example.com)\">",
                "<input type=\"submit\" value=\"Siteyi Muaf Tut\">",
                "</form>",
                "</body></html>"
            ),
            h1_fg,
            h1_bg,
            body_bg,
            txt_col,
            card_bg,
            banner_html,
            engine_label,
            safe_engine,
            safe_home,
            shield_text,
            theme_label,
            safe_theme,
            settings_path_str,
            safe_engine,
            safe_home,
            shield_text,
            safe_theme,
            self.shield_exceptions.len(),
            {
                let mut ex_list: Vec<&str> = self.shield_exceptions.iter().map(String::as_str).collect();
                ex_list.sort_unstable();
                if ex_list.is_empty() {
                    "<p>Henuz muaf tutulan site yok.</p>".to_string()
                } else {
                    let mut h = String::from("<div class=\"kart\">");
                    for dom_host in ex_list {
                        let safe_h = html_escape(dom_host);
                        let enc_h = percent_encode_query(dom_host);
                        h.push_str(&format!(
                            "<p>{safe_h} <a class=\"cikis\" href=\"http://anka.local/kalkan-muaf-sil?host={enc_h}\">Muafiyeti Kaldir</a></p>"
                        ));
                    }
                    h.push_str("</div>");
                    h
                }
            }
        )
    }

    fn prepare_navigation(&mut self, raw_address: &str, push_history: bool) -> Option<String> {
        let trimmed_raw = raw_address.trim();
        let mut clean_url = if trimmed_raw.starts_with('#') {
            self.resolve_target_url(trimmed_raw)
                .unwrap_or_else(|| normalize_address(trimmed_raw))
        } else {
            normalize_address(trimmed_raw)
        };
        if clean_url.is_empty() {
            return None;
        }
        clean_url = self.hsts.upgrade_url(&clean_url);
        if clean_url == "http://anka.local/okuma-modu-kapat" {
            if let Some(orig) = self.active_mut().reader_original_url.take() {
                return Some(orig);
            }
            return None;
        }
        if self.effective_shield_for_url(&clean_url) {
            let (cleaned, _) = anka_net::shield::strip_tracking_params(&clean_url);
            clean_url = cleaned;
        }

        let current_url_before = self.active().current_url.clone();
        if push_history && !current_url_before.is_empty() && current_url_before != clean_url {
            let tab = self.active_mut();
            tab.history.push(current_url_before);
            tab.forward_history.clear();
        }

        if clean_url == "http://anka.local/cerez-temizle" {
            self.clear_cookies();
        } else if clean_url == "http://anka.local/gecmis-temizle" {
            self.clear_history();
        } else if clean_url == "http://anka.local/indirilenler-tamamlananlari-temizle" {
            let _ = self.clear_completed_downloads();
        } else if clean_url == "http://anka.local/indirilenler-temizle" {
            self.clear_downloads();
        } else if clean_url == "http://anka.local/depolama-temizle" {
            self.clear_local_storage();
        } else if clean_url == "http://anka.local/ara-temizle" {
            self.clear_search_index();
        }
        Some(clean_url)
    }

    fn try_jump_same_document_fragment(&mut self, clean_url: &str) -> bool {
        let current = self.active().current_url.clone();
        if current.is_empty() || !clean_url.contains('#') {
            return false;
        }
        let cur_base = current.split('#').next().unwrap_or("");
        let Some((tgt_base, frag)) = clean_url.split_once('#') else {
            return false;
        };
        if cur_base != tgt_base {
            return false;
        }
        let frag_trimmed = frag.trim();
        let target_y = if frag_trimmed.is_empty() || frag_trimmed == "top" {
            Some(0)
        } else {
            self.active()
                .page
                .anchors
                .iter()
                .find(|(k, _)| k == frag_trimmed)
                .map(|(_, y)| (*y as i32 - 16).max(0))
        };
        let Some(y) = target_y else {
            return false;
        };
        let vh = self.viewport_height as i32;
        {
            let tab = self.active_mut();
            tab.current_url = clean_url.to_string();
            tab.scroll_y = y;
            tab.loading_url = None;
            tab.pending_load = None;
        }
        self.clamp_scroll(vh);
        self.persist_session();
        true
    }

    fn open_request(&mut self, raw_address: &str, post_body: Option<&str>, push_history: bool) {
        let Some(clean_url) = self.prepare_navigation(raw_address, push_history) else {
            return;
        };
        self.open_request_prepared(clean_url, post_body);
    }

    fn open_request_prepared(&mut self, clean_url: String, post_body: Option<&str>) {
        if post_body.is_none() && self.try_jump_same_document_fragment(&clean_url) {
            return;
        }
        let current_url_before = self.active().current_url.clone();

        if let Ok(parsed_orig) = Url::parse(&clean_url) {
            let origin = storage_origin_from_url(&parsed_orig);
            let entries = self.storage_entries_for_tab(self.active_tab, &origin);
            self.active_mut()
                .worker
                .sync_origin_storage(&origin, &entries);
        }

        let viewport_w = self.viewport_width;
        let shield_on = self.effective_shield_for_url(&clean_url);
        let cookie_hdr = self.cookie_header_for_str(&clean_url);
        let loaded = if clean_url == "http://anka.local/yer-imleri-ice-aktar"
            || clean_url.starts_with("http://anka.local/yer-imleri-ice-aktar?")
        {
            let q = clean_url.split_once('?').map(|(_, s)| s).unwrap_or("");
            let imported_n = extract_form_field(q, "eklenen");
            let banner_str = (!imported_n.is_empty()).then(|| {
                format!("{imported_n} yeni yer imi iceri aktarildi ve kalici kaydedildi!")
            });
            let raw_http = self.build_bookmark_import_http_response(banner_str.as_deref());
            self.active_mut()
                .worker
                .load_html(&clean_url, &raw_http, viewport_w, shield_on)
        } else if clean_url == "http://anka.local/yer-imleri-ice-aktar-yukle"
            || clean_url.starts_with("http://anka.local/yer-imleri-ice-aktar-yukle?")
        {
            let form_raw = post_body
                .or_else(|| clean_url.split_once('?').map(|(_, s)| s))
                .unwrap_or("");
            let path_str = extract_form_field(form_raw, "dosya");
            let html_str = extract_form_field(form_raw, "html");
            let outcome_msg = if !path_str.trim().is_empty() {
                match self.import_bookmarks_html_file(Path::new(path_str.trim())) {
                    Ok(n) => format!("{n} yeni yer imi dosyadan iceri aktarildi!"),
                    Err(e) => e,
                }
            } else if !html_str.trim().is_empty() {
                let n = self.import_bookmarks_html(&html_str);
                format!("{n} yeni yer imi HTML iceriginden iceri aktarildi!")
            } else {
                "Lutfen bir dosya yolu veya HTML icerigi girin.".to_string()
            };
            let raw_http = self.build_bookmarks_http_response("", "", "", Some(&outcome_msg));
            self.active_mut()
                .worker
                .load_html("http://anka.local/yer-imleri", &raw_http, viewport_w, shield_on)
        } else if let Some(body) = post_body {
            self.active_mut().worker.post_url(
                &clean_url,
                body,
                viewport_w,
                shield_on,
                cookie_hdr.as_deref(),
            )
        } else if clean_url == "http://anka.local/yer-imleri"
            || clean_url.starts_with("http://anka.local/yer-imleri?")
        {
            let query_str = clean_url.split_once('?').map(|(_, q)| q).unwrap_or("");
            let filter_q = extract_form_field(query_str, "q");
            let kind_f = extract_form_field(query_str, "tur");
            let folder_f = extract_form_field(query_str, "klasor");
            let eklenen_n = extract_form_field(query_str, "eklenen");
            let banner = if !eklenen_n.is_empty() {
                Some(format!(
                    "{eklenen_n} yeni yer imi Netscape HTML dosyasindan iceri aktarildi!"
                ))
            } else {
                None
            };
            let raw_http =
                self.build_bookmarks_http_response(&filter_q, &kind_f, &folder_f, banner.as_deref());
            self.active_mut()
                .worker
                .load_html(&clean_url, &raw_http, viewport_w, shield_on)
        } else if clean_url.starts_with("http://anka.local/yer-imleri-duzenle?") {
            let q = clean_url.split_once('?').map(|(_, s)| s).unwrap_or("");
            let updated = if let Ok(idx) = extract_form_field(q, "i").parse::<usize>() {
                let mut baslik = extract_form_field(q, &format!("baslik_{idx}"));
                if baslik.is_empty() {
                    baslik = extract_form_field(q, "baslik");
                }
                let mut klasor = extract_form_field(q, &format!("klasor_{idx}"));
                if klasor.is_empty() {
                    klasor = extract_form_field(q, "klasor");
                }
                self.rename_or_move_bookmark(idx, &baslik, &klasor)
            } else {
                false
            };
            let banner = if updated {
                Some("Yer imi baslik ve klasor bilgisi guncellendi!")
            } else {
                Some("Yer imi bulunamadi veya guncellenemedi.")
            };
            let raw_http = self.build_bookmarks_http_response("", "", "", banner);
            self.active_mut()
                .worker
                .load_html(&clean_url, &raw_http, viewport_w, shield_on)
        } else if clean_url.starts_with("http://anka.local/yer-imleri-sil?") {
            let q = clean_url.split_once('?').map(|(_, s)| s).unwrap_or("");
            let deleted = extract_form_field(q, "i")
                .parse::<usize>()
                .ok()
                .is_some_and(|idx| self.delete_bookmark(idx));
            let banner = if deleted {
                Some("Yer imi kalici olarak silindi.")
            } else {
                Some("Silinecek yer imi bulunamadi.")
            };
            let raw_http = self.build_bookmarks_http_response("", "", "", banner);
            self.active_mut()
                .worker
                .load_html(&clean_url, &raw_http, viewport_w, shield_on)
        } else if clean_url == "http://anka.local/yer-imleri-disa-aktar" {
            let res = self.export_bookmarks_html();
            let raw_http = Self::build_export_http_response("Yer Imleri HTML Disa Aktarimi", res);
            self.active_mut()
                .worker
                .load_html(&clean_url, &raw_http, viewport_w, shield_on)
        } else if clean_url == "http://anka.local/gecmis-disa-aktar" {
            let res = self.export_history_html();
            let raw_http =
                Self::build_export_http_response("Gezinme Gecmisi HTML Disa Aktarimi", res);
            self.active_mut()
                .worker
                .load_html(&clean_url, &raw_http, viewport_w, shield_on)
        } else if clean_url.starts_with("http://anka.local/indirilenler-duraklat?") {
            let q = clean_url.split_once('?').map(|(_, s)| s).unwrap_or("");
            if let Ok(idx) = extract_form_field(q, "i").parse::<usize>() {
                let _ = self.pause_download(idx);
            }
            let raw_http = self.build_downloads_http_response("", "");
            self.active_mut()
                .worker
                .load_html(&clean_url, &raw_http, viewport_w, shield_on)
        } else if clean_url.starts_with("http://anka.local/indirilenler-surdur?") {
            let q = clean_url.split_once('?').map(|(_, s)| s).unwrap_or("");
            if let Ok(idx) = extract_form_field(q, "i").parse::<usize>() {
                let _ = self.resume_download_async(idx);
            }
            let raw_http = self.build_downloads_http_response("", "");
            self.active_mut()
                .worker
                .load_html(&clean_url, &raw_http, viewport_w, shield_on)
        } else if clean_url.starts_with("http://anka.local/indirilenler-sil?") {
            let q = clean_url.split_once('?').map(|(_, s)| s).unwrap_or("");
            if let Ok(idx) = extract_form_field(q, "i").parse::<usize>() {
                let _ = self.delete_download(idx);
            }
            let raw_http = self.build_downloads_http_response("", "");
            self.active_mut()
                .worker
                .load_html(&clean_url, &raw_http, viewport_w, shield_on)
        } else if clean_url.starts_with("http://anka.local/indirilenler-klasor?") {
            let q = clean_url.split_once('?').map(|(_, s)| s).unwrap_or("");
            let msg = if let Ok(idx) = extract_form_field(q, "i").parse::<usize>() {
                self.open_download_in_folder(idx)
            } else {
                "Gecersiz indirme kaydi indeksi.".to_string()
            };
            let raw_http = self.build_downloads_http_response_with_notice("", "", Some(&msg));
            self.active_mut()
                .worker
                .load_html(&clean_url, &raw_http, viewport_w, shield_on)
        } else if clean_url == "http://anka.local/arama-motoru"
            || clean_url.starts_with("http://anka.local/arama-motoru?")
        {
            let q = clean_url.split_once('?').map(|(_, s)| s).unwrap_or("");
            let sec = extract_form_field(q, "sec");
            let banner = if sec.is_empty() {
                None
            } else {
                let home = self.settings.home_url.clone();
                let kalkan = self.settings.default_shield;
                let tema = self.settings.theme.clone();
                self.update_settings_with_theme(&sec, &home, kalkan, &tema);
                Some("Varsayilan arama motoru adres cubugu kisayoluyla guncellendi!")
            };
            let shield_now = self.shield_enabled;
            let raw_http = self.build_settings_http_response(banner);
            self.active_mut()
                .worker
                .load_html(&clean_url, &raw_http, viewport_w, shield_now)
        } else if clean_url == "http://anka.local/oturumu-sifirla" {
            self.closed_tabs.clear();
            self.persist_session();
            let raw_http = self.build_settings_http_response(Some(
                "Kayitli acik/kapali sekme oturumu (session.tsv) sifirlandi.",
            ));
            self.active_mut()
                .worker
                .load_html(&clean_url, &raw_http, viewport_w, shield_on)
        } else if clean_url == "http://anka.local/indirilenler"
            || clean_url.starts_with("http://anka.local/indirilenler?")
            || clean_url == "http://anka.local/indirilenler-temizle"
            || clean_url == "http://anka.local/indirilenler-tamamlananlari-temizle"
        {
            let query_str = clean_url.split_once('?').map(|(_, q)| q).unwrap_or("");
            let filter_q = extract_form_field(query_str, "q");
            let status_f = extract_form_field(query_str, "durum");
            let raw_http = self.build_downloads_http_response(&filter_q, &status_f);
            self.active_mut()
                .worker
                .load_html(&clean_url, &raw_http, viewport_w, shield_on)
        } else if clean_url == "http://anka.local/gecmis"
            || clean_url.starts_with("http://anka.local/gecmis?")
        {
            let query_str = clean_url.split_once('?').map(|(_, q)| q).unwrap_or("");
            let filter_q = extract_form_field(query_str, "q");
            let raw_http = self.build_history_http_response(&filter_q);
            self.active_mut()
                .worker
                .load_html(&clean_url, &raw_http, viewport_w, shield_on)
        } else if clean_url == "http://anka.local/gecmis-temizle" {
            let raw_http = concat!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
                "<html><head><title>Gecmis Temizlendi</title><style>",
                "h1 { color: #065f46; background-color: #ecfdf5; border: 1px solid #6ee7b7; border-radius: 8px; padding: 8px; }",
                ".pill { color: #1e40af; background-color: #dbeafe; border: 1px solid #93c5fd; border-radius: 6px; font-size: 15px; }",
                "</style></head><body>",
                "<h1>Tum Gezinme Gecmisi Temizlendi!</h1>",
                "<p>history.tsv dosyasi sifirlandi.</p>",
                "<nav><a class=\"pill\" href=\"http://anka.local/gecmis\">Gecmis Sayfasina Don</a>",
                "<a class=\"pill\" href=\"http://anka.local/hosgeldiniz\">Ana Sayfa</a></nav>",
                "</body></html>"
            );
            self.active_mut()
                .worker
                .load_html(&clean_url, raw_http, viewport_w, shield_on)
        } else if clean_url == "http://anka.local/gelistirici"
            || clean_url.starts_with("http://anka.local/gelistirici?")
        {
            if let Some((_, q)) = clean_url.split_once('?') {
                let thr_s = extract_form_field(q, "throttle");
                if let Ok(kbps) = thr_s.trim().parse::<u64>() {
                    set_download_throttle_kbps(kbps.min(u64::from(u32::MAX)) as u32);
                }
            }
            let inspected_url = if current_url_before.is_empty() {
                clean_url.clone()
            } else {
                current_url_before
            };
            let raw_http = self.build_devtools_http_response(&inspected_url, &self.active().page);
            self.active_mut()
                .worker
                .load_html(&clean_url, &raw_http, viewport_w, shield_on)
        } else if clean_url == "http://anka.local/ara"
            || clean_url.starts_with("http://anka.local/ara?")
        {
            let q = clean_url.split_once('?').map(|(_, s)| s).unwrap_or("");
            let query_txt = extract_form_field(q, "q");
            let raw_http = self.build_search_http_response(&query_txt);
            self.active_mut()
                .worker
                .load_html(&clean_url, &raw_http, viewport_w, shield_on)
        } else if clean_url == "http://anka.local/ara-temizle" {
            let raw_http = self.build_search_http_response("");
            self.active_mut()
                .worker
                .load_html("http://anka.local/ara", &raw_http, viewport_w, shield_on)
        } else if clean_url == "http://anka.local/cerez-temizle" {
            let raw_http = concat!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
                "<html><head><title>Cerezler Temizlendi</title><style>",
                "h1 { color: #065f46; background-color: #ecfdf5; border: 1px solid #6ee7b7; border-radius: 8px; padding: 8px; }",
                ".pill { color: #1e40af; background-color: #dbeafe; border: 1px solid #93c5fd; border-radius: 6px; font-size: 15px; }",
                "</style></head><body>",
                "<h1>Tum Cerezler ve Kalici Oturumlar Temizlendi!</h1>",
                "<p>CookieJar ve cookies.tsv sifirlandi.</p>",
                "<nav><a class=\"pill\" href=\"http://anka.local/gelistirici\">Gelistirici Paneline Don</a>",
                "<a class=\"pill\" href=\"http://anka.local/hosgeldiniz\">Ana Sayfa</a></nav>",
                "</body></html>"
            );
            self.active_mut()
                .worker
                .load_html(&clean_url, raw_http, viewport_w, shield_on)
        } else if clean_url == "http://anka.local/depolama-temizle" {
            let raw_http = concat!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
                "<html><head><title>Depolama Temizlendi</title><style>",
                "h1 { color: #065f46; background-color: #ecfdf5; border: 1px solid #6ee7b7; border-radius: 8px; padding: 8px; }",
                ".pill { color: #1e40af; background-color: #dbeafe; border: 1px solid #93c5fd; border-radius: 6px; font-size: 15px; }",
                "</style></head><body>",
                "<h1>Tum localStorage Verileri Temizlendi!</h1>",
                "<p>local_storage.tsv dosyasi sifirlandi.</p>",
                "<nav><a class=\"pill\" href=\"http://anka.local/gelistirici\">Gelistirici Paneline Don</a>",
                "<a class=\"pill\" href=\"http://anka.local/hosgeldiniz\">Ana Sayfa</a></nav>",
                "</body></html>"
            );
            self.active_mut()
                .worker
                .load_html(&clean_url, raw_http, viewport_w, shield_on)
        } else if clean_url == "http://anka.local/ayarlar" {
            let raw_http = self.build_settings_http_response(None);
            self.active_mut()
                .worker
                .load_html(&clean_url, &raw_http, viewport_w, shield_on)
        } else if clean_url == "http://anka.local/ayarlar-kaydet"
            || clean_url.starts_with("http://anka.local/ayarlar-kaydet?")
        {
            let q = clean_url.split_once('?').map(|(_, s)| s).unwrap_or("");
            let has_motor = q
                .split('&')
                .any(|kv| kv.split_once('=').is_some_and(|(k, _)| k == "motor"));
            let has_home = q
                .split('&')
                .any(|kv| kv.split_once('=').is_some_and(|(k, _)| k == "home_url"));
            let has_kalkan = q
                .split('&')
                .any(|kv| kv.split_once('=').is_some_and(|(k, _)| k == "kalkan"));
            let has_tema = q
                .split('&')
                .any(|kv| kv.split_once('=').is_some_and(|(k, _)| k == "tema"));
            let motor = if has_motor {
                extract_form_field(q, "motor")
            } else {
                self.settings.search_engine.clone()
            };
            let home = if has_home {
                extract_form_field(q, "home_url")
            } else {
                self.settings.home_url.clone()
            };
            let kalkan = if has_kalkan {
                let low = extract_form_field(q, "kalkan").trim().to_ascii_lowercase();
                !matches!(low.as_str(), "0" | "false" | "kapali" | "off" | "hayir")
            } else {
                self.settings.default_shield
            };
            if has_tema && !has_motor && !has_home && !has_kalkan {
                self.set_theme(&extract_form_field(q, "tema"));
            } else {
                let tema = if has_tema {
                    extract_form_field(q, "tema")
                } else {
                    self.settings.theme.clone()
                };
                self.update_settings_with_theme(&motor, &home, kalkan, &tema);
            }
            let shield_now = self.shield_enabled;
            let raw_http = self.build_settings_http_response(Some(
                "Ayarlar kaydedildi ve settings.tsv dosyasina islendi!",
            ));
            self.active_mut()
                .worker
                .load_html(&clean_url, &raw_http, viewport_w, shield_now)
        } else if clean_url == "http://anka.local/ayarlar-sifirla" {
            self.update_settings_with_theme(
                "duckduckgo",
                "http://anka.local/hosgeldiniz",
                true,
                "light",
            );
            let shield_now = self.shield_enabled;
            let raw_http = self.build_settings_http_response(Some(
                "Tum tarayici ayarlari varsayilan degerlere sifirlandi.",
            ));
            self.active_mut()
                .worker
                .load_html(&clean_url, &raw_http, viewport_w, shield_now)
        } else if clean_url.starts_with("http://anka.local/kalkan-muaf-ekle?") {
            let q = clean_url.split_once('?').map(|(_, s)| s).unwrap_or("");
            let raw_host = extract_form_field(q, "host").trim().to_ascii_lowercase();
            let clean_host = shield_host_key(&format!("https://{raw_host}")).unwrap_or(raw_host);
            let banner = if !clean_host.is_empty() {
                self.shield_exceptions.insert(clean_host.clone());
                self.persist_shield_exceptions();
                format!("{clean_host} alani Anka Kalkan muafiyet listesine eklendi.")
            } else {
                "Gecerli bir alan adi girilmedi.".to_string()
            };
            let shield_now = self.shield_enabled;
            let raw_http = self.build_settings_http_response(Some(&banner));
            self.active_mut()
                .worker
                .load_html("http://anka.local/ayarlar", &raw_http, viewport_w, shield_now)
        } else if clean_url.starts_with("http://anka.local/kalkan-muaf-sil?") {
            let q = clean_url.split_once('?').map(|(_, s)| s).unwrap_or("");
            let raw_host = extract_form_field(q, "host");
            let removed = self.remove_site_shield_exception(&raw_host);
            let banner = if removed {
                "Site bazli Anka Kalkan muafiyeti kaldirildi."
            } else {
                "Belirtilen site muafiyet listesinde bulunamadi."
            };
            let shield_now = self.shield_enabled;
            let raw_http = self.build_settings_http_response(Some(banner));
            self.active_mut()
                .worker
                .load_html("http://anka.local/ayarlar", &raw_http, viewport_w, shield_now)
        } else {
            self.active_mut().worker.load_url(
                &clean_url,
                viewport_w,
                shield_on,
                cookie_hdr.as_deref(),
            )
        };

        let active_idx = self.active_tab;
        self.apply_loaded_snapshot(active_idx, clean_url, loaded);
    }

    fn apply_loaded_snapshot(
        &mut self,
        tab_idx: usize,
        clean_url: String,
        loaded: RenderSnapshot,
    ) {
        if tab_idx >= self.tabs.len() {
            return;
        }
        let is_incognito = self.tabs[tab_idx].incognito;
        self.record_snapshot_cookies_for_tab(tab_idx, &clean_url, &loaded.set_cookies);
        self.sync_snapshot_storage_for_tab(tab_idx, &loaded);
        let loaded_title = loaded.page_title.clone();
        let loaded_crashed = loaded.crashed;
        let effective_url = loaded
            .js_history_url
            .clone()
            .unwrap_or_else(|| clean_url.clone());
        if !is_incognito
            && let Some(ref hsts_hdr) = loaded.strict_transport_security
            && let Ok(u) = Url::parse(&effective_url)
        {
            self.hsts.record_header(&u, hsts_hdr);
        }
        let initial_scroll_y = if let Some(sy) = loaded.js_scroll_y {
            sy.max(0)
        } else if let Some(anchor_y) = anchor_y_for_url(&effective_url, &loaded.anchors) {
            (anchor_y as i32 - 16).max(0)
        } else {
            0
        };

        if tab_idx == self.active_tab {
            self.site_info_open = false;
            self.scrollbar_drag = None;
            self.main_scrollbar_drag = None;
            self.input_drag_start_x = None;
        }
        {
            let tab = &mut self.tabs[tab_idx];
            tab.current_url = effective_url.clone();
            if effective_url != "http://anka.local/okuma-modu" {
                tab.reader_original_url = None;
            }
            tab.loading_url = None;
            tab.loading_tick = 0;
            tab.pending_load = None;
            tab.page = loaded;
            tab.scroll_y = initial_scroll_y;
            tab.focused_input = None;
            tab.focused_nav_cmd = None;
            tab.input_values.clear();
            tab.input_cursor = 0;
            tab.input_sel_anchor = None;
            tab.input_selected_all = false;
            tab.find_open = false;
            tab.find_query.clear();
            tab.find_matches.clear();
            tab.find_active = 0;
            tab.hovered_cmd = None;
            tab.hovered_href = None;
        }
        if tab_idx == self.active_tab && initial_scroll_y > 0 {
            let vh = self.viewport_height as i32;
            self.clamp_scroll(vh);
        }

        if !loaded_crashed && !is_incognito {
            self.record_history_visit(&effective_url, loaded_title.as_deref());
            let page_ref = self.tabs[tab_idx].page.clone();
            self.index_snapshot_if_eligible(&effective_url, &page_ref, is_incognito);
        }
        self.persist_session();
    }

    /// Ağ/dosya isteklerini GUI iş parçacığını kilitlemeden arka planda başlatır (`anka.local` anlık açılır).
    /// Arka plan indirmesi başladıysa `true`, anlık tamamlandıysa `false` döndürür.
    pub fn start_navigate_async(
        &mut self,
        raw_address: &str,
        post_body: Option<&str>,
        push_history: bool,
    ) -> bool {
        let Some(clean_url) = self.prepare_navigation(raw_address, push_history) else {
            return false;
        };
        if post_body.is_none() && self.try_jump_same_document_fragment(&clean_url) {
            return false;
        }
        if clean_url == "http://anka.local" || clean_url.starts_with("http://anka.local/") {
            self.open_request_prepared(clean_url, post_body);
            return false;
        }

        let viewport_w = self.viewport_width;
        let shield_on = self.effective_shield_for_url(&clean_url);
        let cookie_hdr = self.cookie_header_for_str(&clean_url);
        let orig_storage = Url::parse(&clean_url).ok().map(|parsed_orig| {
            let origin = storage_origin_from_url(&parsed_orig);
            let entries = self.storage_entries_for_tab(self.active_tab, &origin);
            (origin, entries)
        });

        self.site_info_open = false;
        self.scrollbar_drag = None;
        self.main_scrollbar_drag = None;
        self.input_drag_start_x = None;

        let nav_id = {
            let tab = self.active_mut();
            tab.nav_seq = tab.nav_seq.wrapping_add(1);
            tab.loading_url = Some(clean_url.clone());
            tab.loading_tick = 0;
            tab.focused_input = None;
            tab.focused_nav_cmd = None;
            tab.input_sel_anchor = None;
            tab.input_selected_all = false;
            tab.hovered_cmd = None;
            tab.hovered_href = None;
            tab.nav_seq
        };

        let mut worker = if self.active().pending_load.is_some() {
            TabWorkerClient::new(!cfg!(test))
        } else {
            std::mem::replace(&mut self.active_mut().worker, TabWorkerClient::new(false))
        };
        if let Some((origin, entries)) = orig_storage {
            worker.sync_origin_storage(&origin, &entries);
        }

        let body_owned = post_body.map(str::to_string);
        let url_for_thread = clean_url.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let snap = if let Some(body) = body_owned {
                worker.post_url(
                    &url_for_thread,
                    &body,
                    viewport_w,
                    shield_on,
                    cookie_hdr.as_deref(),
                )
            } else {
                worker.load_url(
                    &url_for_thread,
                    viewport_w,
                    shield_on,
                    cookie_hdr.as_deref(),
                )
            };
            let _ = tx.send((nav_id, worker, snap));
        });

        self.active_mut().pending_load = Some(PendingNavLoad {
            clean_url,
            requested_vw: viewport_w,
            rx: Mutex::new(rx),
        });
        true
    }

    pub fn stop_loading(&mut self) -> bool {
        let tab = self.active_mut();
        if tab.loading_url.is_none() && tab.pending_load.is_none() {
            return false;
        }
        tab.nav_seq = tab.nav_seq.wrapping_add(1);
        tab.loading_url = None;
        tab.loading_tick = 0;
        tab.pending_load = None;
        true
    }

    pub fn poll_pending_loads(&mut self) -> bool {
        let mut completed: Vec<(usize, u64, String, u32, TabWorkerClient, RenderSnapshot)> =
            Vec::new();
        let mut active_loading = false;

        for (idx, tab) in self.tabs.iter_mut().enumerate() {
            let received = tab.pending_load.as_ref().and_then(|pending| {
                pending
                    .rx
                    .lock()
                    .ok()
                    .and_then(|rx| rx.try_recv().ok())
                    .map(|(nid, worker, snap)| {
                        (
                            nid,
                            pending.clean_url.clone(),
                            pending.requested_vw,
                            worker,
                            snap,
                        )
                    })
            });
            if let Some((nid, clean_url, req_vw, worker, snap)) = received {
                if nid == tab.nav_seq {
                    completed.push((idx, nid, clean_url, req_vw, worker, snap));
                }
            } else if tab.loading_url.is_some() {
                tab.loading_tick = tab.loading_tick.wrapping_add(1);
                if idx == self.active_tab {
                    active_loading = true;
                }
            }
        }

        let any_finished = !completed.is_empty();
        for (idx, nid, clean_url, req_vw, mut worker, mut snap) in completed {
            if idx >= self.tabs.len() || self.tabs[idx].nav_seq != nid {
                continue;
            }
            if self.viewport_width != req_vw && !snap.crashed {
                snap = worker.resize(self.viewport_width);
            }
            self.tabs[idx].worker = worker;
            self.apply_loaded_snapshot(idx, clean_url, snap);
        }

        any_finished || active_loading
    }

    pub fn navigate(&mut self, raw_address: &str, push_history: bool) {
        self.open_request(raw_address, None, push_history);
    }

    #[allow(dead_code)]
    pub fn submit_post(&mut self, raw_address: &str, body: &str, push_history: bool) {
        self.open_request(raw_address, Some(body), push_history);
    }

    #[allow(dead_code)]
    pub fn go_back(&mut self) -> bool {
        let prev_opt = self.active_mut().history.pop();
        if let Some(prev_url) = prev_opt {
            let current = self.active().current_url.clone();
            self.active_mut().forward_history.push(current);
            self.navigate(&prev_url, false);
            true
        } else {
            false
        }
    }

    #[allow(dead_code)]
    pub fn go_forward(&mut self) -> bool {
        let next_opt = self.active_mut().forward_history.pop();
        if let Some(next_url) = next_opt {
            let current = self.active().current_url.clone();
            self.active_mut().history.push(current);
            self.navigate(&next_url, false);
            true
        } else {
            false
        }
    }

    pub fn go_back_async(&mut self) -> bool {
        let prev_opt = self.active_mut().history.pop();
        if let Some(prev_url) = prev_opt {
            let current = self.active().current_url.clone();
            self.active_mut().forward_history.push(current);
            self.start_navigate_async(&prev_url, None, false);
            true
        } else {
            false
        }
    }

    pub fn go_forward_async(&mut self) -> bool {
        let next_opt = self.active_mut().forward_history.pop();
        if let Some(next_url) = next_opt {
            let current = self.active().current_url.clone();
            self.active_mut().history.push(current);
            self.start_navigate_async(&next_url, None, false);
            true
        } else {
            false
        }
    }

    #[allow(dead_code)]
    pub fn reload(&mut self) {
        let current = self.current_url().to_string();
        self.navigate(&current, false);
    }

    pub fn reload_or_stop_async(&mut self) -> bool {
        if self.is_loading() {
            return self.stop_loading();
        }
        let current = self.current_url().to_string();
        if current.is_empty() {
            return false;
        }
        self.start_navigate_async(&current, None, false);
        true
    }

    /// Pencere genişliği anlamlı ölçüde (`>= 12px`) değiştiğinde aktif sekmeyi
    /// `@media (min-width / max-width)` kurallarıyla yeniden düzenler.
    pub fn set_viewport_width(&mut self, width: u32) -> bool {
        let clamped = width.max(240);
        if clamped.abs_diff(self.viewport_width) < 12 {
            return false;
        }
        self.viewport_width = clamped;
        let tab = self.active_mut();
        if tab.loading_url.is_some() || tab.page.crashed || tab.current_url.is_empty() {
            return false;
        }
        tab.page = tab.worker.resize(clamped);
        if tab.find_open && !tab.find_query.is_empty() {
            self.recompute_find_matches();
        }
        true
    }

    pub fn scroll_by(&mut self, delta_y: i32) {
        let tab = self.active_mut();
        tab.scroll_y = (tab.scroll_y + delta_y).max(0);
    }

    pub fn max_scroll_y(&self, visible_h: i32) -> i32 {
        (self.content_height() - visible_h.max(200)).max(0)
    }

    pub fn clamp_scroll(&mut self, visible_h: i32) {
        let max_y = self.max_scroll_y(visible_h);
        let tab = self.active_mut();
        tab.scroll_y = tab.scroll_y.clamp(0, max_y);
    }

    pub fn scroll_by_clamped(&mut self, delta_y: i32, visible_h: i32) {
        self.scroll_by(delta_y);
        self.clamp_scroll(visible_h);
    }

    /// Fare tekerleğini tuval koordinatında işler: imlecin altında kaydırılabilir
    /// (`overflow: auto | scroll`) iç kapsayıcı varsa ve o yönde hareket alanı kaldıysa önce
    /// kapsayıcıyı kaydırır; aksi halde ana sayfa dikey kaydırmasına düşer.
    fn effective_draw_pos_tab(&self, tab: &TabState, cmd: &PaintCommand) -> (i32, i32) {
        anka_paint::effective_draw_rect(
            cmd,
            0,
            tab.scroll_y,
            self.viewport_width as i32,
            self.viewport_height as i32,
        )
    }

    pub fn scroll_wheel_at(
        &mut self,
        canvas_x: i32,
        canvas_y: i32,
        delta_y: i32,
        raw_visible_h: i32,
    ) -> bool {
        let (lx, ly) = self.canvas_to_layout(canvas_x, canvas_y);
        let hit_box = {
            let tab = self.active();
            tab.page.display_list.iter().rev().find_map(|cmd| {
                if cmd.scroll_max_y == 0 {
                    return None;
                }
                let key = cmd.scroll_key.as_ref()?;
                let (ex, draw_y) = self.effective_draw_pos_tab(tab, cmd);
                let left = ex;
                let right = left + cmd.width as i32;
                let bottom = draw_y + cmd.height as i32;
                if lx >= left && lx <= right && ly >= draw_y && ly <= bottom {
                    Some((key.clone(), cmd.scroll_offset_y as i32, cmd.scroll_max_y as i32))
                } else {
                    None
                }
            })
        };

        if let Some((key, cur_off, max_off)) = hit_box {
            let can_scroll_box =
                (delta_y > 0 && cur_off < max_off) || (delta_y < 0 && cur_off > 0);
            if can_scroll_box {
                let vw = self.viewport_width;
                let snap = {
                    let tab = self.active_mut();
                    let s = tab.worker.scroll_box(vw, &key, delta_y);
                    tab.page = s.clone();
                    s
                };
                self.sync_snapshot_storage(&snap);
                return true;
            }
        }

        let zoom_vh = ((raw_visible_h * 100) / self.zoom_percent().max(50) as i32).max(200);
        let prev = self.scroll_y();
        self.scroll_by_clamped(delta_y, zoom_vh);
        self.scroll_y() != prev
    }

    pub fn is_dragging_scrollbar(&self) -> bool {
        self.scrollbar_drag.is_some() || self.main_scrollbar_drag.is_some()
    }

    /// Ana sayfa görünüm alanı için dikey kaydırma çubuğu (`track` & `thumb`) geometrisini döndürür.
    pub fn main_scrollbar_geometry(
        &self,
        canvas_w: i32,
        visible_h: i32,
    ) -> Option<MainScrollbarGeom> {
        if canvas_w < 40 || visible_h < 28 {
            return None;
        }
        let zoom = self.zoom_percent().max(50) as i32;
        let zoom_vh = ((visible_h * 100) / zoom).max(200);
        let max_scroll = self.max_scroll_y(zoom_vh);
        if max_scroll <= 0 {
            return None;
        }
        let track_w = 10;
        let track_x = canvas_w - track_w - 2;
        let track_top = 4.0;
        let track_h = (visible_h - 8).max(16) as f64;
        let total_h = zoom_vh as f64 + max_scroll as f64;
        let thumb_h = ((zoom_vh as f64 / total_h) * track_h).clamp(24.0, track_h);
        let ratio = (self.scroll_y() as f64 / max_scroll as f64).clamp(0.0, 1.0);
        let thumb_y = track_top + ratio * (track_h - thumb_h);
        Some(MainScrollbarGeom {
            track_x,
            track_w,
            track_top,
            track_h,
            thumb_y,
            thumb_h,
            max_scroll,
        })
    }

    /// Sağ kenardaki ana sayfa dikey kaydırma çubuğundan fare sürüklemesini başlatır.
    pub fn try_start_main_scrollbar_drag(
        &mut self,
        canvas_x: i32,
        canvas_y: i32,
        canvas_w: i32,
        visible_h: i32,
    ) -> bool {
        let Some(geom) = self.main_scrollbar_geometry(canvas_w, visible_h) else {
            return false;
        };
        if canvas_x < geom.track_x - 3 || canvas_x > canvas_w || canvas_y < 0 || canvas_y > visible_h {
            return false;
        }
        let cy_f = canvas_y as f64;
        let in_thumb = cy_f >= geom.thumb_y - 2.0 && cy_f <= geom.thumb_y + geom.thumb_h + 2.0;
        let grab_off = if in_thumb {
            cy_f - geom.thumb_y
        } else {
            geom.thumb_h * 0.5
        };
        self.main_scrollbar_drag = Some((
            geom.track_top,
            geom.track_h,
            geom.thumb_h,
            grab_off,
            geom.max_scroll,
        ));
        if !in_thumb {
            let new_top = cy_f - grab_off;
            let frac = ((new_top - geom.track_top) / (geom.track_h - geom.thumb_h).max(1.0))
                .clamp(0.0, 1.0);
            self.active_mut().scroll_y =
                (frac * geom.max_scroll as f64).round().clamp(0.0, geom.max_scroll as f64) as i32;
        }
        true
    }

    /// Fare tıklaması iç kaydırma çubuğu (`overflow: auto | scroll`) veya ana sayfa sağ kenar
    /// kaydırma çubuğu izine denk geldiyse sürüklemeyi başlatır.
    pub fn try_start_scrollbar_drag(&mut self, canvas_x: i32, canvas_y: i32) -> bool {
        let (lx, ly) = self.canvas_to_layout(canvas_x, canvas_y);
        let hit = {
            let tab = self.active();
            tab.page.display_list.iter().rev().find_map(|cmd| {
                if cmd.scroll_max_y == 0 || cmd.height < 14 || cmd.width < 16 {
                    return None;
                }
                let key = cmd.scroll_key.as_ref()?;
                let (ex, draw_y) = self.effective_draw_pos_tab(tab, cmd);
                let box_left = ex + 4;
                let box_right = box_left + cmd.width as i32;
                let track_left = box_right - 14;
                if lx >= track_left
                    && lx <= box_right + 6
                    && ly >= draw_y
                    && ly <= draw_y + cmd.height as i32
                {
                    let box_h = cmd.height as f64;
                    let track_top = draw_y as f64 + 2.0;
                    let track_h = (box_h - 6.0).max(8.0);
                    let total_h = box_h + cmd.scroll_max_y as f64;
                    let thumb_h = ((box_h / total_h) * track_h).clamp(14.0, track_h);
                    let ratio = (cmd.scroll_offset_y as f64 / cmd.scroll_max_y as f64).clamp(0.0, 1.0);
                    let thumb_top = track_top + ratio * (track_h - thumb_h);
                    Some((
                        key.clone(),
                        track_top,
                        track_h,
                        thumb_h,
                        thumb_top,
                        cmd.scroll_offset_y as i32,
                        cmd.scroll_max_y as i32,
                    ))
                } else {
                    None
                }
            })
        };

        let Some((key, track_top_ly, track_h, thumb_h, thumb_top, cur_off, max_scroll)) = hit else {
            return self.try_start_main_scrollbar_drag(
                canvas_x,
                canvas_y,
                self.viewport_width as i32,
                self.viewport_height as i32,
            );
        };
        let ly_f = ly as f64;
        let in_thumb = ly_f >= thumb_top - 2.0 && ly_f <= thumb_top + thumb_h + 2.0;
        let grab_off_ly = if in_thumb {
            ly_f - thumb_top
        } else {
            thumb_h / 2.0
        };
        self.scrollbar_drag = Some(ScrollbarDragState {
            key: key.clone(),
            track_top_ly,
            track_h,
            thumb_h,
            grab_off_ly,
            max_scroll,
        });
        if !in_thumb {
            let new_top = ly_f - grab_off_ly;
            let frac = ((new_top - track_top_ly) / (track_h - thumb_h).max(1.0)).clamp(0.0, 1.0);
            let target_off = (frac * max_scroll as f64).round() as i32;
            let delta = target_off - cur_off;
            if delta != 0 {
                let vw = self.viewport_width;
                let snap = {
                    let tab = self.active_mut();
                    let s = tab.worker.scroll_box(vw, &key, delta);
                    tab.page = s.clone();
                    s
                };
                self.sync_snapshot_storage(&snap);
            }
        }
        true
    }

    /// Fare hareketi sırasında yakalanan iç veya ana pencere kaydırma çubuğunun ofsetini canlı günceller.
    pub fn drag_scrollbar_to(&mut self, canvas_y: i32) -> bool {
        if let Some((track_top, track_h, thumb_h, grab_off, max_scroll)) = self.main_scrollbar_drag {
            let new_top = canvas_y as f64 - grab_off;
            let frac = ((new_top - track_top) / (track_h - thumb_h).max(1.0)).clamp(0.0, 1.0);
            let target_scroll = (frac * max_scroll as f64).round().clamp(0.0, max_scroll as f64) as i32;
            if target_scroll == self.scroll_y() {
                return false;
            }
            self.active_mut().scroll_y = target_scroll;
            return true;
        }
        let Some(drag) = self.scrollbar_drag.clone() else {
            return false;
        };
        let (_, ly) = self.canvas_to_layout(0, canvas_y);
        let new_top = ly as f64 - drag.grab_off_ly;
        let frac = ((new_top - drag.track_top_ly) / (drag.track_h - drag.thumb_h).max(1.0))
            .clamp(0.0, 1.0);
        let target_off = (frac * drag.max_scroll as f64).round() as i32;
        let cur_off = self
            .active()
            .page
            .display_list
            .iter()
            .find(|c| c.scroll_key.as_deref() == Some(drag.key.as_str()))
            .map_or(0, |c| c.scroll_offset_y as i32);
        let delta = target_off - cur_off;
        if delta == 0 {
            return false;
        }
        let vw = self.viewport_width;
        let snap = {
            let tab = self.active_mut();
            let s = tab.worker.scroll_box(vw, &drag.key, delta);
            tab.page = s.clone();
            s
        };
        self.sync_snapshot_storage(&snap);
        true
    }

    pub fn end_scrollbar_drag(&mut self) -> bool {
        let a = self.scrollbar_drag.take().is_some();
        let b = self.main_scrollbar_drag.take().is_some();
        a || b
    }

    pub fn content_height(&self) -> i32 {
        self.active()
            .page
            .display_list
            .iter()
            .map(|c| c.y.saturating_add(c.height) as i32)
            .max()
            .unwrap_or(0)
            + 24
    }

    pub fn scroll_home(&mut self) {
        self.active_mut().scroll_y = 0;
    }

    pub fn scroll_end(&mut self, visible_h: i32) {
        self.active_mut().scroll_y = self.max_scroll_y(visible_h);
    }

    pub fn scroll_page(&mut self, visible_h: i32, up: bool) {
        let step = ((visible_h.max(200) * 85) / 100).max(160);
        self.scroll_by_clamped(if up { -step } else { step }, visible_h);
    }

    /// Aktif ve arka plan sekmelerindeki asenkron JS zamanlayıcılarını (`setTimeout` / `fetch`)
    /// `elapsed_ms` kadar ilerletir. Aktif sekmede DOM/çizim değiştiyse `true` döndürür.
    pub fn tick_async(&mut self, elapsed_ms: u64) -> bool {
        let mut active_changed = self.poll_pending_loads();
        if self.poll_pending_downloads() {
            if self.current_url().starts_with("http://anka.local/indirilenler") {
                self.open_request("http://anka.local/indirilenler", None, false);
            }
            active_changed = true;
        }
        let vw = self.viewport_width;
        let active_idx = self.active_tab;
        let mut dirty_snaps: Vec<(usize, RenderSnapshot)> = Vec::new();

        for (idx, tab) in self.tabs.iter_mut().enumerate() {
            if tab.loading_url.is_some() || !tab.page.has_pending_async {
                continue;
            }
            let prev_len = tab.page.display_list.len();
            let prev_logs = tab.page.js_logs.len();
            let cmd_image_sig = |c: &anka_paint::PaintCommand| -> u64 {
                c.image.as_ref().map_or(0, |img| {
                    let mut h = ((img.width as u64) << 32) ^ (img.height as u64) ^ (img.rgba.len() as u64);
                    let step = (img.rgba.len() / 24).max(1);
                    for (i, &b) in img.rgba.iter().step_by(step).enumerate() {
                        h = h.rotate_left(7) ^ ((b as u64).wrapping_add(i as u64));
                    }
                    h
                })
            };
            let prev_sig: Vec<_> = tab
                .page
                .display_list
                .iter()
                .map(|c| {
                    (
                        [c.x, c.y, c.width, c.height],
                        [c.color.r, c.color.g, c.color.b],
                        c.bg_color,
                        c.rotate_mdeg,
                        c.progress_pct,
                        c.media_playing,
                        cmd_image_sig(c),
                        c.text.clone(),
                    )
                })
                .collect();
            let new_snap = tab.worker.tick_async(vw, elapsed_ms);
            let changed = new_snap.display_list.len() != prev_len
                || new_snap.js_logs.len() != prev_logs
                || new_snap.js_scroll_y.is_some()
                || new_snap.js_history_url.is_some()
                || new_snap
                    .display_list
                    .iter()
                    .map(|c| {
                        (
                            [c.x, c.y, c.width, c.height],
                            [c.color.r, c.color.g, c.color.b],
                            c.bg_color,
                            c.rotate_mdeg,
                            c.progress_pct,
                            c.media_playing,
                            cmd_image_sig(c),
                            c.text.as_str(),
                        )
                    })
                    .ne(prev_sig.iter().map(|(rect, col, bg, rot, pp, mp, ih, t)| {
                        (*rect, *col, *bg, *rot, *pp, *mp, *ih, t.as_str())
                    }));
            if new_snap.local_storage_dirty || !new_snap.outgoing_broadcasts.is_empty() {
                dirty_snaps.push((idx, new_snap.clone()));
            }
            if let Some(hu) = new_snap.js_history_url.clone() {
                tab.current_url = hu;
            }
            if let Some(sy) = new_snap.js_scroll_y {
                tab.scroll_y = sy.max(0);
            }
            tab.page = new_snap;
            if idx == active_idx && changed {
                active_changed = true;
            }
        }

        for (tab_idx, snap) in &dirty_snaps {
            self.sync_snapshot_storage_for_tab(*tab_idx, snap);
        }

        if active_changed {
            let vh = self.viewport_height as i32;
            self.clamp_scroll(vh);
            if self.active().find_open && !self.active().find_query.is_empty() {
                self.recompute_find_matches();
            }
        }
        active_changed
    }

    /// Göreli veya tam bir bağ/resim hedefini aktif sekmenin URL'sine göre tam URL'ye çözer.
    pub fn resolve_target_url(&self, raw: &str) -> Option<String> {
        let base_url = Url::parse(&self.active().current_url).ok()?;
        let resolved = base_url.resolve(raw).ok()?;
        let port_part = resolved.port.map(|p| format!(":{p}")).unwrap_or_default();
        let query_part = resolved
            .query
            .as_ref()
            .map(|q| format!("?{q}"))
            .unwrap_or_default();
        let frag_part = resolved
            .fragment
            .as_ref()
            .map(|f| format!("#{f}"))
            .unwrap_or_default();
        Some(format!(
            "{}://{}{}{}{}{}",
            resolved.scheme, resolved.host, port_part, resolved.path, query_part, frag_part
        ))
    }

    /// Sağ tık bağlam menüsü için `(canvas_x, canvas_y)` altındaki bağlantı (`href`) ve
    /// görsel (`image_src`) hedeflerini tam URL olarak döndürür.
    #[allow(dead_code)]
    pub fn inspect_at(&self, canvas_x: i32, canvas_y: i32) -> (Option<String>, Option<String>) {
        let (href, img, _) = self.inspect_rich_at(canvas_x, canvas_y);
        (href, img)
    }

    /// Sağ tık bağlam menüsü için bağlantı (`href`), görsel (`image_src`) ve öğe metnini (`clicked_text`) döndürür.
    pub fn inspect_rich_at(
        &self,
        canvas_x: i32,
        canvas_y: i32,
    ) -> (Option<String>, Option<String>, Option<String>) {
        let (lx, ly) = self.canvas_to_layout(canvas_x, canvas_y);
        let tab = self.active();
        let mut hit_href: Option<String> = None;
        let mut hit_img: Option<String> = None;
        let mut hit_text: Option<String> = None;

        for komut in tab.page.display_list.iter().rev() {
            let (ex, draw_y) = self.effective_draw_pos_tab(tab, komut);
            let draw_x = ex + 4;
            let draw_right = draw_x + komut.width as i32;
            let draw_bottom = draw_y + komut.height as i32;

            if lx >= draw_x && lx <= draw_right && ly >= draw_y && ly <= draw_bottom {
                if hit_href.is_none()
                    && let Some(href) = &komut.href
                {
                    hit_href = self.resolve_target_url(href);
                }
                if hit_img.is_none()
                    && let Some(img) = &komut.image_src
                    && !img.starts_with("canvas://")
                {
                    hit_img = self.resolve_target_url(img);
                }
                if hit_text.is_none() {
                    let cand = komut
                        .control_value
                        .as_deref()
                        .unwrap_or(komut.text.as_str())
                        .trim();
                    if !cand.is_empty() && komut.progress_pct.is_none() {
                        hit_text = Some(cand.to_string());
                    }
                }
                if hit_href.is_some() && hit_img.is_some() && hit_text.is_some() {
                    break;
                }
            }
        }

        (hit_href, hit_img, hit_text)
    }

    /// Aktif sekme şu an Okuma Modu (`F9` / `Ctrl+Shift+R`) görünümünde mi?
    pub fn is_reader_mode(&self) -> bool {
        self.active().reader_original_url.is_some()
    }

    /// Aktif sekmeyi dikkat dağıtmayan temiz makale görünümüne (Okuma Modu) geçirir veya orijinal sayfaya döndürür.
    #[allow(dead_code)]
    pub fn toggle_reader_mode(&mut self) -> bool {
        self.toggle_reader_mode_impl(false)
    }

    /// GUI iş parçacığını kilitlemeden Okuma Modunu açar veya orijinal sayfayı arka planda yükler.
    pub fn toggle_reader_mode_async(&mut self) -> bool {
        self.toggle_reader_mode_impl(true)
    }

    fn toggle_reader_mode_impl(&mut self, use_async_restore: bool) -> bool {
        if self.active().loading_url.is_some() {
            return false;
        }
        if let Some(orig_url) = self.active_mut().reader_original_url.take() {
            if use_async_restore {
                let _ = self.start_navigate_async(&orig_url, None, false);
            } else {
                self.open_request(&orig_url, None, false);
            }
            return true;
        }
        let orig_url = self.active().current_url.clone();
        if orig_url.is_empty() || orig_url == "http://anka.local/okuma-modu" {
            return false;
        }
        let raw_http = self.build_reader_http_response(&orig_url);
        let vw = self.viewport_width;
        let active_idx = self.active_tab;
        let loaded = self.active_mut().worker.load_html(
            "http://anka.local/okuma-modu",
            &raw_http,
            vw,
            false,
        );
        self.apply_loaded_snapshot(
            active_idx,
            "http://anka.local/okuma-modu".to_string(),
            loaded,
        );
        self.tabs[active_idx].reader_original_url = Some(orig_url);
        true
    }

    fn build_reader_http_response(&self, orig_url: &str) -> String {
        let tab = self.active();
        let page_title = tab
            .page
            .page_title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Okuma Modu");

        let mut blocks: Vec<(String, String)> = Vec::new();
        let mut cur_para_tag = String::new();
        let mut cur_para_text = String::new();
        let mut prev_bottom = 0u32;

        let flush_para = |tag: &mut String, txt: &mut String, out: &mut Vec<(String, String)>| {
            let trimmed = txt.trim().to_string();
            if !trimmed.is_empty() {
                let emit_tag = if tag == "li" { "li" } else { "p" };
                out.push((emit_tag.to_string(), trimmed));
            }
            tag.clear();
            txt.clear();
        };

        for cmd in &tab.page.display_list {
            if cmd.input_name.is_some()
                || cmd.is_submit
                || cmd.progress_pct.is_some()
                || matches!(
                    cmd.tag.as_str(),
                    "button"
                        | "select"
                        | "input"
                        | "textarea"
                        | "legend"
                        | "details_summary"
                        | "img"
                        | "svg"
                        | "canvas"
                )
            {
                continue;
            }
            let raw = cmd.text.trim();
            if raw.is_empty() {
                continue;
            }
            if cmd.tag == "a"
                && raw.chars().count() < 28
                && (cmd.bg_color.is_some() || cmd.border_color.is_some())
            {
                continue;
            }
            if matches!(cmd.tag.as_str(), "h1" | "h2" | "h3" | "h4") {
                flush_para(&mut cur_para_tag, &mut cur_para_text, &mut blocks);
                let clean_h = raw.split_whitespace().collect::<Vec<_>>().join(" ");
                if clean_h != page_title
                    && !blocks.iter().any(|(_, b)| b == &clean_h)
                {
                    let h_tag = if cmd.tag == "h1" { "h2" } else { cmd.tag.as_str() };
                    blocks.push((h_tag.to_string(), clean_h));
                }
                prev_bottom = cmd.y + cmd.height;
                continue;
            }
            if cmd.tag == "pre" || cmd.tag == "code" {
                flush_para(&mut cur_para_tag, &mut cur_para_text, &mut blocks);
                blocks.push(("pre".to_string(), raw.to_string()));
                prev_bottom = cmd.y + cmd.height;
                continue;
            }
            if cmd.tag == "blockquote" {
                flush_para(&mut cur_para_tag, &mut cur_para_text, &mut blocks);
                blocks.push(("blockquote".to_string(), raw.to_string()));
                prev_bottom = cmd.y + cmd.height;
                continue;
            }
            if cmd.tag == "li" {
                let item_body = raw.strip_prefix("• ").unwrap_or(raw).trim();
                if raw.starts_with("• ") || cur_para_tag != "li" {
                    flush_para(&mut cur_para_tag, &mut cur_para_text, &mut blocks);
                    cur_para_tag = "li".to_string();
                    cur_para_text.push_str(item_body);
                } else {
                    cur_para_text.push(' ');
                    cur_para_text.push_str(item_body);
                }
                prev_bottom = cmd.y + cmd.height;
                continue;
            }

            let is_continuation = cur_para_tag == "p"
                && cmd.y <= prev_bottom.saturating_add(12)
                && cmd.tag == "p";
            if is_continuation {
                cur_para_text.push(' ');
                cur_para_text.push_str(raw);
            } else {
                flush_para(&mut cur_para_tag, &mut cur_para_text, &mut blocks);
                cur_para_tag = "p".to_string();
                cur_para_text.push_str(raw);
            }
            prev_bottom = cmd.y + cmd.height;
        }
        flush_para(&mut cur_para_tag, &mut cur_para_text, &mut blocks);

        let mut word_count = 0usize;
        let mut body_html = String::new();
        for (tag, text) in &blocks {
            word_count += text.split_whitespace().count();
            let esc = html_escape(text);
            match tag.as_str() {
                "h2" | "h3" | "h4" => body_html.push_str(&format!("<{tag}>{esc}</{tag}>")),
                "blockquote" => body_html.push_str(&format!("<blockquote>{esc}</blockquote>")),
                "pre" => body_html.push_str(&format!("<pre>{esc}</pre>")),
                "li" => body_html.push_str(&format!("<p class=\"madde\">• {esc}</p>")),
                _ => body_html.push_str(&format!("<p>{esc}</p>")),
            }
        }
        if body_html.is_empty() {
            body_html = "<p>Bu sayfada okunabilir uzun metin bulunamadi; ustteki dugmeden orijinal gorunume donebilirsiniz.</p>".to_string();
        }
        let read_mins = (word_count / 200).max(1);
        let dark = self.is_dark_theme();
        let (bg, fg, card_bg, border_c, accent) = if dark {
            ("#0f172a", "#e2e8f0", "#1e293b", "#334155", "#60a5fa")
        } else {
            ("#faf7f0", "#1e293b", "#f1ede4", "#d6cfc2", "#1d4ed8")
        };

        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n\
             <html><head><title>Okuma Modu — {safe_title}</title><style>\
             body {{ background-color: {bg}; color: {fg}; font-family: Georgia, serif; margin: 16px auto; max-width: 720px; line-height: 1.65; }}\
             .ust {{ background-color: {card_bg}; border: 1px solid {border_c}; border-radius: 10px; padding: 14px; margin-bottom: 16px; font-family: Sans; }}\
             .ust p {{ margin: 4px 0; font-size: 13px; }}\
             h1 {{ font-size: 30px; margin: 10px 0; }}\
             h2 {{ font-size: 22px; margin-top: 18px; }}\
             h3 {{ font-size: 18px; margin-top: 14px; }}\
             p {{ font-size: 18px; line-height: 1.65; margin: 10px 0; }}\
             .madde {{ padding-left: 14px; }}\
             blockquote {{ border-left: 4px solid {accent}; background-color: {card_bg}; padding: 10px 14px; margin: 12px 0; font-style: italic; }}\
             pre {{ font-family: monospace; background-color: {card_bg}; border: 1px solid {border_c}; padding: 10px; border-radius: 6px; font-size: 14px; }}\
             .pill {{ background-color: {accent}; color: #ffffff; border-radius: 6px; padding: 6px 12px; font-size: 13px; font-weight: 600; font-family: Sans; }}\
             </style></head><body>\
             <div class=\"ust\">\
             <p><strong>Okuma Modu</strong> · ~{read_mins} dk okuma ({word_count} kelime)</p>\
             <p>Kaynak: {safe_orig}</p>\
             <nav><a class=\"pill\" href=\"http://anka.local/okuma-modu-kapat\">Orijinal Sayfaya Don (F9)</a></nav>\
             </div>\
             <h1>{safe_title}</h1>\
             {body_html}\
             </body></html>",
            safe_title = html_escape(page_title),
            safe_orig = html_escape(orig_url),
        )
    }

    /// Aktif sekmenin yakınlaştırma oranını (%) döndürür (`50..=200`).
    pub fn zoom_percent(&self) -> u32 {
        self.active().zoom_percent
    }

    /// Aktif sekmeyi bir kademe yakınlaştırır (`Ctrl+` / `Ctrl+=`).
    pub fn zoom_in(&mut self) -> u32 {
        let z = {
            let tab = self.active_mut();
            if let Some(&next) = ZOOM_LEVELS.iter().find(|&&z| z > tab.zoom_percent) {
                tab.zoom_percent = next;
            }
            tab.zoom_percent
        };
        self.persist_session();
        z
    }

    /// Aktif sekmeyi bir kademe uzaklaştırır (`Ctrl-`).
    pub fn zoom_out(&mut self) -> u32 {
        let z = {
            let tab = self.active_mut();
            if let Some(&prev) = ZOOM_LEVELS.iter().rfind(|&&z| z < tab.zoom_percent) {
                tab.zoom_percent = prev;
            }
            tab.zoom_percent
        };
        self.persist_session();
        z
    }

    /// Aktif sekmenin yakınlaştırmasını `%100` varsayılan değerine sıfırlar (`Ctrl+0`).
    pub fn zoom_reset(&mut self) -> u32 {
        self.active_mut().zoom_percent = 100;
        self.persist_session();
        100
    }

    /// Yakınlaştırılmış/uzaklaştırılmış tuval koordinatını ham sayfa (layout) koordinatına çevirir.
    fn canvas_to_layout(&self, canvas_x: i32, canvas_y: i32) -> (i32, i32) {
        let zoom = self.active().zoom_percent.max(50) as i32;
        ((canvas_x * 100) / zoom, (canvas_y * 100) / zoom)
    }

    /// Sayfa içi arama (`Ctrl+F`) çubuğu açık mı?
    pub fn is_find_open(&self) -> bool {
        self.active().find_open
    }

    /// Sayfa içi arama (`Ctrl+F`) sorgu metnini döndürür.
    pub fn find_query(&self) -> &str {
        &self.active().find_query
    }

    /// Arama çubuğunun sağında gösterilen `1/4` veya `0/0 eslesme` durum metnini üretir.
    pub fn find_status_text(&self) -> String {
        let tab = self.active();
        if tab.find_query.is_empty() {
            "Aramak icin yazin".to_string()
        } else if tab.find_matches.is_empty() {
            "0/0 eslesme".to_string()
        } else {
            format!("{}/{}", tab.find_active + 1, tab.find_matches.len())
        }
    }

    /// Belirtilen `display_list` komutunun aktif arama sonucu (`Some(true)`), diğer eşleşme
    /// (`Some(false)`) veya eşleşmeyen (`None`) olduğunu döndürür.
    pub fn find_match_kind(&self, cmd_idx: usize) -> Option<bool> {
        let tab = self.active();
        if !tab.find_open || tab.find_matches.is_empty() {
            return None;
        }
        if tab.find_matches.get(tab.find_active) == Some(&cmd_idx) {
            Some(true)
        } else if tab.find_matches.contains(&cmd_idx) {
            Some(false)
        } else {
            None
        }
    }

    /// `Ctrl+F` sayfa içi arama çubuğunu açar ve mevcut sorgu varsa eşleşmeleri günceller.
    pub fn open_find(&mut self) {
        self.active_mut().find_open = true;
        if !self.active().find_query.is_empty() {
            self.recompute_find_matches();
        }
    }

    /// Sayfa içi arama çubuğunu (`Esc` / `Kapat`) kapatır ve vurguları temizler.
    pub fn close_find(&mut self) {
        let tab = self.active_mut();
        tab.find_open = false;
        tab.find_matches.clear();
        tab.find_active = 0;
    }

    /// Sayfa içi arama sorgusunu günceller, büyük/küçük harf duyarsız eşleşmeleri hesaplar
    /// ve ilk eşleşmeye otomatik kaydırır.
    pub fn set_find_query(&mut self, query: &str) {
        {
            let tab = self.active_mut();
            tab.find_open = true;
            if tab.find_query == query && (!query.is_empty() && !tab.find_matches.is_empty()) {
                return;
            }
            tab.find_query = query.to_string();
        }
        self.recompute_find_matches();
    }

    /// Sonraki (`reverse = false`, `Enter`) veya önceki (`reverse = true`, `Shift+Enter`)
    /// eşleşmeye atlar ve görünümü o kutuya kaydırır.
    pub fn find_next(&mut self, reverse: bool) -> bool {
        {
            let tab = self.active_mut();
            if tab.find_matches.is_empty() {
                return false;
            }
            let len = tab.find_matches.len();
            tab.find_active = if reverse {
                (tab.find_active + len - 1) % len
            } else {
                (tab.find_active + 1) % len
            };
        }
        self.scroll_to_active_find_match();
        true
    }

    fn recompute_find_matches(&mut self) {
        let needle = self.active().find_query.trim().to_lowercase();
        if needle.is_empty() {
            let tab = self.active_mut();
            tab.find_matches.clear();
            tab.find_active = 0;
            return;
        }
        let matches: Vec<usize> = self
            .active()
            .page
            .display_list
            .iter()
            .enumerate()
            .filter_map(|(idx, cmd)| {
                if !cmd.is_password && cmd.text.to_lowercase().contains(&needle) {
                    Some(idx)
                } else {
                    None
                }
            })
            .collect();
        {
            let tab = self.active_mut();
            tab.find_matches = matches;
            tab.find_active = 0;
        }
        self.scroll_to_active_find_match();
    }

    fn scroll_to_active_find_match(&mut self) {
        let tab = self.active_mut();
        let Some(&cmd_idx) = tab.find_matches.get(tab.find_active) else {
            return;
        };
        let Some(cmd) = tab.page.display_list.get(cmd_idx) else {
            return;
        };
        if !cmd.is_fixed {
            let match_y = cmd.y as i32;
            let visible_h = (480 * 100) / tab.zoom_percent.max(50) as i32;
            if match_y < tab.scroll_y || match_y + 24 > tab.scroll_y + visible_h {
                tab.scroll_y = (match_y - visible_h / 4).max(0);
            }
        }
    }

    fn char_pos_to_byte(s: &str, char_pos: usize) -> usize {
        s.char_indices().nth(char_pos).map_or(s.len(), |(b, _)| b)
    }

    fn dispatch_text_edit_with_events(
        &mut self,
        name: &str,
        key_name: &str,
        candidate_val: String,
        new_cursor: usize,
    ) {
        let (has_onkey, has_oninput) = self
            .active()
            .page
            .display_list
            .iter()
            .find(|k| k.input_name.as_deref() == Some(name))
            .map_or((false, false), |k| (k.has_onkey, k.has_oninput));
        if has_onkey {
            let vw = self.viewport_width;
            let snap = {
                let tab = self.active_mut();
                let s = tab.worker.dispatch_key_event(
                    vw,
                    name,
                    key_name,
                    &candidate_val,
                    has_oninput,
                );
                tab.page = s.clone();
                s
            };
            self.sync_snapshot_storage(&snap);
            if !snap.event_prevented {
                let len = candidate_val.chars().count();
                let tab = self.active_mut();
                tab.input_values.insert(name.to_string(), candidate_val);
                tab.input_cursor = new_cursor.min(len);
                tab.input_sel_anchor = None;
                tab.input_selected_all = false;
            }
            return;
        }
        {
            let len = candidate_val.chars().count();
            let tab = self.active_mut();
            tab.input_values
                .insert(name.to_string(), candidate_val.clone());
            tab.input_cursor = new_cursor.min(len);
            tab.input_sel_anchor = None;
            tab.input_selected_all = false;
        }
        if has_oninput {
            let vw = self.viewport_width;
            let snap = {
                let tab = self.active_mut();
                let s = tab.worker.dispatch_input_value(vw, name, &candidate_val);
                tab.page = s.clone();
                s
            };
            self.sync_snapshot_storage(&snap);
        }
    }

    fn replace_selection_or_insert(&mut self, insert_text: &str, key_name: &str) -> bool {
        let Some(name) = self.active().focused_input.clone() else {
            return false;
        };
        let mut candidate = self
            .active()
            .input_values
            .get(&name)
            .cloned()
            .unwrap_or_default();
        let char_len = candidate.chars().count();
        let (start_c, end_c) = self
            .input_selection_range()
            .unwrap_or_else(|| {
                let c = self.active().input_cursor.min(char_len);
                (c, c)
            });
        let start_b = Self::char_pos_to_byte(&candidate, start_c);
        let end_b = Self::char_pos_to_byte(&candidate, end_c);
        candidate.replace_range(start_b..end_b, insert_text);
        let new_cursor = start_c + insert_text.chars().count();
        self.dispatch_text_edit_with_events(&name, key_name, candidate, new_cursor);
        true
    }

    fn delete_selection_or_char(&mut self, backspace: bool, key_name: &str) -> bool {
        let Some(name) = self.active().focused_input.clone() else {
            return false;
        };
        let mut candidate = self
            .active()
            .input_values
            .get(&name)
            .cloned()
            .unwrap_or_default();
        let char_len = candidate.chars().count();
        let new_cursor = if let Some((s, e)) = self.input_selection_range() {
            let start_b = Self::char_pos_to_byte(&candidate, s);
            let end_b = Self::char_pos_to_byte(&candidate, e);
            candidate.replace_range(start_b..end_b, "");
            s
        } else {
            let pos = self.active().input_cursor.min(char_len);
            if backspace {
                if pos > 0 {
                    let start_b = Self::char_pos_to_byte(&candidate, pos - 1);
                    let end_b = Self::char_pos_to_byte(&candidate, pos);
                    candidate.replace_range(start_b..end_b, "");
                    pos - 1
                } else {
                    0
                }
            } else {
                if pos < char_len {
                    let start_b = Self::char_pos_to_byte(&candidate, pos);
                    let end_b = Self::char_pos_to_byte(&candidate, pos + 1);
                    candidate.replace_range(start_b..end_b, "");
                }
                pos
            }
        };
        self.dispatch_text_edit_with_events(&name, key_name, candidate, new_cursor);
        true
    }

    fn apply_selection_extend(&mut self, next_cursor: usize) -> bool {
        let Some(name) = self.active().focused_input.clone() else {
            return false;
        };
        let len = self
            .active()
            .input_values
            .get(&name)
            .map_or(0, |v| v.chars().count());
        let clamped_next = next_cursor.min(len);
        let tab = self.active_mut();
        let old_cur = tab.input_cursor.min(len);
        let anchor = tab.input_sel_anchor.unwrap_or(old_cur).min(len);
        tab.input_cursor = clamped_next;
        if anchor == clamped_next {
            tab.input_sel_anchor = None;
            tab.input_selected_all = false;
        } else {
            tab.input_sel_anchor = Some(anchor);
            let s = anchor.min(clamped_next);
            let e = anchor.max(clamped_next);
            tab.input_selected_all = len > 0 && s == 0 && e == len;
        }
        true
    }

    pub fn extend_input_selection_left(&mut self) -> bool {
        let cur = self.active().input_cursor;
        self.apply_selection_extend(cur.saturating_sub(1))
    }

    pub fn extend_input_selection_right(&mut self) -> bool {
        let cur = self.active().input_cursor;
        self.apply_selection_extend(cur.saturating_add(1))
    }

    pub fn extend_input_selection_home(&mut self) -> bool {
        self.apply_selection_extend(0)
    }

    pub fn extend_input_selection_end(&mut self) -> bool {
        let len = self
            .active()
            .focused_input
            .as_deref()
            .and_then(|n| self.active().input_values.get(n))
            .map_or(0, |v| v.chars().count());
        self.apply_selection_extend(len)
    }

    /// Fareyle odaklanmış `<input>` kutusu içinde sürüklenerek kısmi metin seçimi yapılıyorsa günceller.
    pub fn drag_input_mouse_to(&mut self, canvas_x: i32) -> bool {
        let Some((name, start_lx)) = self.input_drag_start_x.clone() else {
            return false;
        };
        let (lx, _) = self.canvas_to_layout(canvas_x, 0);
        if (lx - start_lx).abs() < 4 {
            return false;
        }
        let tab = self.active();
        if tab.focused_input.as_deref() != Some(name.as_str()) {
            return false;
        }
        let Some(cmd) = tab
            .page
            .display_list
            .iter()
            .find(|c| c.input_name.as_deref() == Some(name.as_str()))
        else {
            return false;
        };
        let val_len = tab.input_values.get(&name).map_or(0, |v| v.chars().count());
        let text_left = cmd.x as i32 + 8 + cmd.padding as i32;
        let char_px = ((cmd.font_size as i32 * 56) / 100).max(5);
        let inner_w = (cmd.width as i32 - (cmd.padding as i32 * 2) - 10).max(24);
        let visible_cap = (inner_w / char_px).max(4) as usize;
        let h_off = if cmd.is_multiline {
            0
        } else {
            Self::compute_input_horizontal_scroll(val_len, tab.input_cursor, visible_cap)
        };
        let to_pos = |px_x: i32| -> usize {
            let local = ((px_x - text_left) + char_px / 2) / char_px;
            ((local.max(0) as usize) + h_off).min(val_len)
        };
        let anchor_pos = to_pos(start_lx);
        let cur_pos = to_pos(lx);
        let tab_mut = self.active_mut();
        tab_mut.input_sel_anchor = (anchor_pos != cur_pos).then_some(anchor_pos);
        tab_mut.input_cursor = cur_pos;
        tab_mut.input_selected_all =
            val_len > 0 && anchor_pos.min(cur_pos) == 0 && anchor_pos.max(cur_pos) == val_len;
        true
    }

    pub fn end_input_mouse_drag(&mut self) -> bool {
        self.input_drag_start_x.take().is_some()
    }

    /// Odaklı bir `<input>` kutusuna imleç konumundan tek bir karakter ekler.
    pub fn type_char(&mut self, ch: char) -> bool {
        let mut buf = [0u8; 4];
        let s = ch.encode_utf8(&mut buf);
        let key_name = if ch == '\n' {
            "Enter".to_string()
        } else {
            s.to_string()
        };
        self.replace_selection_or_insert(s, &key_name)
    }

    /// Odaklı `<input>` kutusunda imleçten önceki karakteri (veya seçili aralığı) siler (`Backspace`).
    pub fn backspace_input(&mut self) -> bool {
        self.delete_selection_or_char(true, "Backspace")
    }

    /// Odaklı `<input>` kutusunda imleçten sonraki karakteri (veya seçili aralığı) siler (`Delete`).
    pub fn delete_input_char(&mut self) -> bool {
        self.delete_selection_or_char(false, "Delete")
    }

    /// Odaklı `<input>` / `<textarea>` içeriğinin tamamını seçer (`Ctrl+A`).
    pub fn select_all_input(&mut self) -> bool {
        let Some(name) = self.active().focused_input.clone() else {
            return false;
        };
        let len = self
            .active()
            .input_values
            .get(&name)
            .map_or(0, |v| v.chars().count());
        let tab = self.active_mut();
        tab.input_cursor = len;
        tab.input_sel_anchor = (len > 0).then_some(0);
        tab.input_selected_all = len > 0;
        true
    }

    /// Odaklı `<input>` / `<textarea>` seçili (tümü veya kısmi) metnini döndürür (`Ctrl+C`).
    /// Şifre kutuları güvenlik gereği kopyalanmaz.
    pub fn copy_focused_input(&self) -> Option<String> {
        let name = self.active().focused_input.as_deref()?;
        let (s, e) = self.input_selection_range()?;
        let is_pw = self
            .active()
            .page
            .display_list
            .iter()
            .any(|k| k.input_name.as_deref() == Some(name) && k.is_password);
        if is_pw {
            return None;
        }
        let val = self.active().input_values.get(name)?;
        let sb = Self::char_pos_to_byte(val, s);
        let eb = Self::char_pos_to_byte(val, e);
        Some(val[sb..eb].to_string())
    }

    /// Odaklı seçili metni kesip (`Ctrl+X`) kopyalanan metni döndürür.
    pub fn cut_focused_input(&mut self) -> Option<String> {
        let copied = self.copy_focused_input()?;
        self.delete_selection_or_char(true, "Cut");
        Some(copied)
    }

    /// Panodan alınan metni odaklı `<input>` / `<textarea>` imleç konumuna veya seçili aralığın yerine yapıştırır (`Ctrl+V`).
    pub fn paste_into_focused_input(&mut self, text: &str) -> bool {
        if self.active().focused_input.is_none() {
            return false;
        }
        let normalized: String = if self.focused_is_multiline() {
            text.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            text.replace(['\r', '\n'], " ")
        };
        if normalized.is_empty() {
            return false;
        }
        self.replace_selection_or_insert(&normalized, "Paste")
    }

    /// Odaklı `<input>` / `<textarea>` imlecini bir karakter sola taşır (`Left`).
    pub fn move_input_cursor_left(&mut self) -> bool {
        let Some(name) = self.active().focused_input.clone() else {
            return false;
        };
        let sel = self.input_selection_range();
        let len = self
            .active()
            .input_values
            .get(&name)
            .map_or(0, |v| v.chars().count());
        let tab = self.active_mut();
        tab.input_cursor = if let Some((s, _)) = sel {
            s
        } else {
            tab.input_cursor.min(len).saturating_sub(1)
        };
        tab.input_sel_anchor = None;
        tab.input_selected_all = false;
        true
    }

    /// Odaklı `<input>` / `<textarea>` imlecini bir karakter sağa taşır (`Right`).
    pub fn move_input_cursor_right(&mut self) -> bool {
        let Some(name) = self.active().focused_input.clone() else {
            return false;
        };
        let sel = self.input_selection_range();
        let len = self
            .active()
            .input_values
            .get(&name)
            .map_or(0, |v| v.chars().count());
        let tab = self.active_mut();
        tab.input_cursor = if let Some((_, e)) = sel {
            e
        } else {
            (tab.input_cursor.min(len) + 1).min(len)
        };
        tab.input_sel_anchor = None;
        tab.input_selected_all = false;
        true
    }

    /// Odaklı `<input>` / `<textarea>` imlecini başa alır (`Home`).
    pub fn move_input_cursor_home(&mut self) -> bool {
        if self.active().focused_input.is_none() {
            return false;
        }
        let tab = self.active_mut();
        tab.input_cursor = 0;
        tab.input_sel_anchor = None;
        tab.input_selected_all = false;
        true
    }

    /// Odaklı `<input>` / `<textarea>` imlecini sona taşır (`End`).
    pub fn move_input_cursor_end(&mut self) -> bool {
        let Some(name) = self.active().focused_input.clone() else {
            return false;
        };
        let len = self
            .active()
            .input_values
            .get(&name)
            .map_or(0, |v| v.chars().count());
        let tab = self.active_mut();
        tab.input_cursor = len;
        tab.input_sel_anchor = None;
        tab.input_selected_all = false;
        true
    }

    /// Klavyeden `Tab` / `Shift+Tab` basıldığında sayfadaki `<input>` kutuları arasında odak geçişi yapar.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn focus_next_input(&mut self, reverse: bool) -> bool {
        let names: Vec<String> = self
            .active()
            .page
            .display_list
            .iter()
            .filter(|k| matches!(k.tag.as_str(), "input" | "textarea"))
            .filter_map(|k| k.input_name.clone())
            .collect();
        if names.is_empty() {
            return false;
        }

        let next_idx = match self
            .active()
            .focused_input
            .as_deref()
            .and_then(|cur| names.iter().position(|n| n == cur))
        {
            Some(cur_idx) => {
                if reverse {
                    if cur_idx == 0 {
                        names.len() - 1
                    } else {
                        cur_idx - 1
                    }
                } else {
                    (cur_idx + 1) % names.len()
                }
            }
            None => {
                if reverse {
                    names.len() - 1
                } else {
                    0
                }
            }
        };

        let target_name = names[next_idx].clone();
        let len = self
            .active()
            .input_values
            .get(&target_name)
            .map_or(0, |v| v.chars().count());
        let tab = self.active_mut();
        tab.focused_input = Some(target_name);
        tab.focused_nav_cmd = None;
        tab.input_cursor = len;
        tab.input_sel_anchor = None;
        tab.input_selected_all = false;
        true
    }

    /// Odaktaki `<input>` seçimini temizler (`Escape`).
    pub fn blur_input(&mut self) -> bool {
        self.input_drag_start_x = None;
        let tab = self.active_mut();
        tab.input_cursor = 0;
        tab.input_sel_anchor = None;
        tab.input_selected_all = false;
        tab.focused_input.take().is_some()
    }

    /// Bir `PaintCommand` öğesinin klavye/fare ile etkileşime girebilir bir kontrol veya bağ olup olmadığını döner.
    fn is_interactive_cmd(komut: &PaintCommand) -> bool {
        komut.href.is_some()
            || komut.onclick.is_some()
            || komut.input_name.is_some()
            || komut.is_submit
            || matches!(
                komut.tag.as_str(),
                "checkbox" | "radio" | "select" | "details_summary"
            )
    }

    /// Bir `PaintCommand` öğesinin metin girişi (`<input>`/`<textarea>`) olup olmadığını döner.
    fn is_text_input_cmd(komut: &PaintCommand) -> bool {
        komut.input_name.is_some()
            && !komut.is_submit
            && !matches!(
                komut.tag.as_str(),
                "checkbox" | "radio" | "select" | "details_summary"
            )
    }

    /// `display_list` üzerinde klavyeyle gezilebilen etkileşimli öğe indekslerini döndürür.
    fn interactive_cmd_indices(&self) -> Vec<usize> {
        let dl = &self.active().page.display_list;
        let mut indices: Vec<usize> = Vec::new();
        for (idx, komut) in dl.iter().enumerate() {
            if komut.width == 0 || komut.height == 0 || !Self::is_interactive_cmd(komut) {
                continue;
            }
            if let Some(&prev_idx) = indices.last()
                && prev_idx + 1 == idx
            {
                let prev = &dl[prev_idx];
                let same_text_input = Self::is_text_input_cmd(komut)
                    && Self::is_text_input_cmd(prev)
                    && prev.input_name == komut.input_name;
                let same_wrapped_link = komut.href.is_some()
                    && prev.href == komut.href
                    && komut.onclick.is_none()
                    && prev.onclick.is_none()
                    && !komut.is_submit
                    && !prev.is_submit
                    && komut.input_name.is_none()
                    && prev.input_name.is_none();
                if same_text_input || same_wrapped_link {
                    continue;
                }
            }
            indices.push(idx);
        }
        indices
    }

    /// `Tab` / `Shift+Tab` ile odaklanmış bağlantı, buton veya kontrolün `display_list` indeksini döndürür.
    pub fn focused_nav_cmd(&self) -> Option<usize> {
        self.active().focused_nav_cmd
    }

    /// `Tab` / `Shift+Tab` ile sayfadaki bir sonraki etkileşimli öğeye (`<input>`, `<a>`, `<button>`, vb.) odaklanır.
    pub fn focus_next_interactive(&mut self, reverse: bool) -> bool {
        let indices = self.interactive_cmd_indices();
        if indices.is_empty() {
            return false;
        }
        let current_cmd = {
            let tab = self.active();
            tab.focused_nav_cmd.or_else(|| {
                tab.focused_input.as_ref().and_then(|name| {
                    indices.iter().copied().find(|&idx| {
                        tab.page
                            .display_list
                            .get(idx)
                            .and_then(|c| c.input_name.as_deref())
                            == Some(name.as_str())
                    })
                })
            })
        };

        let next_pos = match current_cmd.and_then(|c| indices.iter().position(|&idx| idx == c)) {
            Some(pos) => {
                if reverse {
                    if pos == 0 {
                        indices.len() - 1
                    } else {
                        pos - 1
                    }
                } else {
                    (pos + 1) % indices.len()
                }
            }
            None => {
                if reverse {
                    indices.len() - 1
                } else {
                    0
                }
            }
        };

        let target_idx = indices[next_pos];
        let is_text_input = {
            let komut = &self.active().page.display_list[target_idx];
            if Self::is_text_input_cmd(komut)
                && let Some(name) = &komut.input_name
            {
                Some((name.clone(), komut.control_value.clone()))
            } else {
                None
            }
        };

        self.input_drag_start_x = None;
        if let Some((name, init_val)) = is_text_input {
            let tab = self.active_mut();
            if let Some(init) = init_val {
                tab.input_values.entry(name.clone()).or_insert(init);
            }
            let len = tab
                .input_values
                .get(&name)
                .map_or(0, |v| v.chars().count());
            tab.focused_nav_cmd = None;
            tab.focused_input = Some(name);
            tab.input_cursor = len;
            tab.input_sel_anchor = None;
            tab.input_selected_all = false;
        } else {
            let tab = self.active_mut();
            tab.focused_input = None;
            tab.input_cursor = 0;
            tab.input_sel_anchor = None;
            tab.input_selected_all = false;
            tab.focused_nav_cmd = Some(target_idx);
        }
        true
    }

    /// Hem aktif `<input>` odağını hem `Tab` bağlantı/buton odağını temizler (`Escape`).
    pub fn blur_focus(&mut self) -> bool {
        let had_nav = self.active_mut().focused_nav_cmd.take().is_some();
        let had_input = self.blur_input();
        had_nav || had_input
    }

    /// Klavyeyle odaklanan öğe görünür tuval dışındaysa kaydırma çubuğunu öğeyi gösterecek konuma taşır.
    pub fn ensure_focused_visible(&mut self, viewport_height: i32) {
        let target_idx = {
            let tab = self.active();
            tab.focused_nav_cmd.or_else(|| {
                tab.focused_input.as_ref().and_then(|name| {
                    tab.page.display_list.iter().position(|c| {
                        c.input_name.as_deref() == Some(name.as_str())
                            && Self::is_text_input_cmd(c)
                    })
                })
            })
        };
        let Some(idx) = target_idx else { return };
        let Some(komut) = self.active().page.display_list.get(idx).cloned() else {
            return;
        };
        if komut.is_fixed {
            return;
        }
        let (_, draw_y) = self.effective_draw_pos_tab(self.active(), &komut);
        let top_margin = 24;
        let bottom_margin = 32;
        let vh = viewport_height.max(120);
        if draw_y < top_margin {
            self.scroll_by_clamped(draw_y - top_margin, vh);
        } else if draw_y + komut.height as i32 > vh - bottom_margin {
            self.scroll_by_clamped((draw_y + komut.height as i32) - (vh - bottom_margin), vh);
        }
    }

    fn apply_control_interaction(&mut self, ctrl_tag: &str, ord: usize, opt_idx: i32) {
        let vw = self.viewport_width;
        let snap = {
            let tab = self.active_mut();
            let s = tab.worker.interact_control(vw, ctrl_tag, ord, opt_idx);
            tab.page = s.clone();
            s
        };
        self.sync_snapshot_storage(&snap);
        if self.active().find_open && !self.active().find_query.is_empty() {
            self.recompute_find_matches();
        }
    }

    fn apply_onclick_js(&mut self, js_code: &str) {
        let vw = self.viewport_width;
        let vh = self.viewport_height as i32;
        let eval_snap = {
            let tab = self.active_mut();
            let snap = tab.worker.eval_js(js_code, vw);
            if let Some(hu) = snap.js_history_url.clone() {
                tab.current_url = hu;
            }
            if let Some(sy) = snap.js_scroll_y {
                tab.scroll_y = sy.max(0);
            }
            tab.page = snap.clone();
            snap
        };
        if eval_snap.js_scroll_y.is_some() {
            self.clamp_scroll(vh);
        }
        self.sync_snapshot_storage(&eval_snap);
        if self.active().find_open && !self.active().find_query.is_empty() {
            self.recompute_find_matches();
        }
    }

    /// `focused_nav_cmd` ile odaklanan bağlantı, buton veya kontrolü `Enter`/`Space` ile etkinleştirir.
    pub fn activate_focused_interactive(&mut self) -> ClickAction {
        let Some(idx) = self.active().focused_nav_cmd else {
            return ClickAction::None;
        };
        let Some(komut) = self.active().page.display_list.get(idx).cloned() else {
            self.active_mut().focused_nav_cmd = None;
            return ClickAction::Redraw;
        };

        if matches!(
            komut.tag.as_str(),
            "checkbox" | "radio" | "select" | "details_summary"
        ) {
            let ord = self.active().page.display_list[..idx]
                .iter()
                .filter(|c| c.tag == komut.tag)
                .count();
            self.apply_control_interaction(&komut.tag, ord, -1);
            if idx >= self.active().page.display_list.len() {
                self.active_mut().focused_nav_cmd = None;
            }
            return ClickAction::Redraw;
        }

        if let Some(js_code) = &komut.onclick {
            self.apply_onclick_js(js_code);
            if idx >= self.active().page.display_list.len() {
                self.active_mut().focused_nav_cmd = None;
            }
            return ClickAction::Redraw;
        }

        if komut.is_submit {
            let action = komut.form_action.as_deref().unwrap_or("");
            return self.submit_form_with_events(action, komut.is_post_form, komut.has_onsubmit);
        }

        if let Some(href) = &komut.href {
            return self.follow_href_action(href);
        }

        ClickAction::None
    }

    fn follow_href_action(&mut self, href: &str) -> ClickAction {
        let Some(target) = self.resolve_target_url(href) else {
            return ClickAction::None;
        };
        let prev_url = self.active().current_url.clone();
        if self.try_jump_same_document_fragment(&target) {
            if !prev_url.is_empty() && prev_url != target {
                let tab = self.active_mut();
                tab.history.push(prev_url);
                tab.forward_history.clear();
            }
            return ClickAction::Redraw;
        }
        ClickAction::Navigate(target)
    }

    fn collect_form_field_pairs(&self, action: &str) -> Vec<(String, String)> {
        let tab = self.active();
        let mut fields = Vec::new();
        for komut in &tab.page.display_list {
            if let Some(name) = &komut.input_name
                && komut.form_action.as_deref() == Some(action)
            {
                if matches!(komut.tag.as_str(), "checkbox" | "radio") {
                    if komut.is_checked {
                        let val = komut.control_value.as_deref().unwrap_or("on");
                        fields.push((name.clone(), val.to_string()));
                    }
                    continue;
                }
                if komut.tag == "select" {
                    let val = komut.control_value.as_deref().unwrap_or("");
                    fields.push((name.clone(), val.to_string()));
                    continue;
                }
                let val = tab
                    .input_values
                    .get(name)
                    .map(String::as_str)
                    .or(komut.control_value.as_deref())
                    .unwrap_or("");
                fields.push((name.clone(), val.to_string()));
            }
        }
        fields
    }

    fn collect_form_params(&self, action: &str) -> Vec<String> {
        self.collect_form_field_pairs(action)
            .into_iter()
            .map(|(k, v)| format!("{}={}", percent_encode_query(&k), percent_encode_query(&v)))
            .collect()
    }

    fn resolve_form_target(&self, action: &str) -> Option<Url> {
        let tab = self.active();
        let target_raw = if action.is_empty() {
            tab.current_url.as_str()
        } else {
            action
        };
        let base_url = Url::parse(&tab.current_url).ok()?;
        base_url.resolve(target_raw).ok()
    }

    /// Formu `GET` (`Navigate`) veya `POST` (`SubmitPost`) olarak göndermek için tam eylemi oluşturur.
    pub fn build_form_submit_action(&self, action: &str, is_post: bool) -> Option<ClickAction> {
        let resolved = self.resolve_form_target(action)?;
        let port_part = resolved
            .port
            .map(|p| format!(":{p}"))
            .unwrap_or_default();
        let query_joined = self.collect_form_params(action).join("&");

        if is_post {
            let query_part = resolved
                .query
                .as_ref()
                .map(|q| format!("?{q}"))
                .unwrap_or_default();
            return Some(ClickAction::SubmitPost {
                url: format!(
                    "{}://{}{}{}{}",
                    resolved.scheme, resolved.host, port_part, resolved.path, query_part
                ),
                body: query_joined,
            });
        }

        let full_query = match (&resolved.query, query_joined.is_empty()) {
            (Some(existing), false) => format!("?{existing}&{query_joined}"),
            (Some(existing), true) => format!("?{existing}"),
            (None, false) => format!("?{query_joined}"),
            (None, true) => String::new(),
        };

        Some(ClickAction::Navigate(format!(
            "{}://{}{}{}{}",
            resolved.scheme, resolved.host, port_part, resolved.path, full_query
        )))
    }

    fn submit_form_with_events(&mut self, action: &str, is_post: bool, has_onsubmit: bool) -> ClickAction {
        if has_onsubmit {
            let fields = self.collect_form_field_pairs(action);
            let vw = self.viewport_width;
            let snap = {
                let tab = self.active_mut();
                let s = tab.worker.dispatch_form_submit_event(vw, action, &fields);
                tab.page = s.clone();
                s
            };
            self.sync_snapshot_storage(&snap);
            if snap.event_prevented {
                if self.active().find_open && !self.active().find_query.is_empty() {
                    self.recompute_find_matches();
                }
                return ClickAction::Redraw;
            }
        }
        self.build_form_submit_action(action, is_post)
            .unwrap_or(ClickAction::None)
    }

    /// Odaklı `<input>` kutusunda `Enter` tuşuna basıldığında bağlı olduğu formu (`GET` veya `POST`) gönderir!
    pub fn submit_focused_form(&mut self) -> ClickAction {
        let Some(focused) = self.active().focused_input.clone() else {
            return ClickAction::None;
        };
        let Some((action_opt, is_post, has_onkey, has_onsubmit)) = self
            .active()
            .page
            .display_list
            .iter()
            .find(|k| k.input_name.as_deref() == Some(focused.as_str()))
            .map(|k| (k.form_action.clone(), k.is_post_form, k.has_onkey, k.has_onsubmit))
        else {
            return ClickAction::None;
        };
        if has_onkey {
            let cur_val = self
                .active()
                .input_values
                .get(&focused)
                .cloned()
                .unwrap_or_default();
            let vw = self.viewport_width;
            let snap = {
                let tab = self.active_mut();
                let s = tab
                    .worker
                    .dispatch_key_event(vw, &focused, "Enter", &cur_val, false);
                tab.page = s.clone();
                s
            };
            self.sync_snapshot_storage(&snap);
            if snap.event_prevented {
                return ClickAction::Redraw;
            }
        }
        let Some(action) = action_opt else {
            return ClickAction::None;
        };
        self.submit_form_with_events(&action, is_post, has_onsubmit)
    }

    fn find_top_cmd_at(
        &self,
        canvas_x: i32,
        canvas_y: i32,
        predicate: impl Fn(&PaintCommand) -> bool,
    ) -> Option<usize> {
        let (lx, ly) = self.canvas_to_layout(canvas_x, canvas_y);
        let tab = self.active();
        tab.page.display_list.iter().enumerate().rev().find_map(|(idx, komut)| {
            if !predicate(komut) {
                return None;
            }
            let (ex, draw_y) = self.effective_draw_pos_tab(tab, komut);
            let draw_x = ex + 4;
            let draw_right = draw_x + komut.width as i32;
            let draw_bottom = draw_y + komut.height as i32;
            (lx >= draw_x && lx <= draw_right && ly >= draw_y && ly <= draw_bottom).then_some(idx)
        })
    }

    /// `(canvas_x, canvas_y)` konumundaki en üst öğeye göre kullanılacak fare imleci şeklini döndürür.
    pub fn cursor_kind_at(&self, canvas_x: i32, canvas_y: i32) -> CursorKind {
        let Some(idx) = self.find_top_cmd_at(canvas_x, canvas_y, Self::is_interactive_cmd) else {
            return CursorKind::Default;
        };
        if Self::is_text_input_cmd(&self.active().page.display_list[idx]) {
            CursorKind::Text
        } else {
            CursorKind::Pointer
        }
    }

    /// `(canvas_x, canvas_y)` konumundaki bağlantının (`<a href="...">`) çözülmüş hedef URL'sini döndürür.
    pub fn link_url_at(&self, canvas_x: i32, canvas_y: i32) -> Option<String> {
        self.find_top_cmd_at(canvas_x, canvas_y, |komut| komut.href.is_some())
            .and_then(|idx| self.active().page.display_list[idx].href.as_deref())
            .and_then(|href| self.resolve_target_url(href))
    }

    /// Bağlantıya orta tık / `Ctrl+Sol Tık` yapıldığında hedef URL'yi yeni sekmede açar.
    pub fn open_link_in_new_tab_at(&mut self, canvas_x: i32, canvas_y: i32) -> bool {
        let Some(target) = self.link_url_at(canvas_x, canvas_y) else {
            return false;
        };
        let incognito = self.is_incognito();
        self.push_blank_tab(incognito);
        let _ = self.start_navigate_async(&target, None, false);
        self.persist_session();
        true
    }

    #[allow(dead_code)]
    pub fn is_interactive_at(&self, canvas_x: i32, canvas_y: i32) -> bool {
        self.cursor_kind_at(canvas_x, canvas_y) != CursorKind::Default
    }

    pub fn hovered_href(&self) -> Option<&str> {
        self.active().hovered_href.as_deref()
    }

    /// Fare konumuna (`canvas_x`, `canvas_y`) göre CSS `:hover` eşleşmesini ve bağlantı URL önizlemesini günceller;
    /// vurgulanan kutu veya hedef bağlantı değiştiyse `true` (yeniden çizim / durum çubuğu güncellemesi gerekli) döndürür.
    pub fn update_hover(&mut self, canvas_x: i32, canvas_y: i32) -> bool {
        let next_cmd = self.find_top_cmd_at(canvas_x, canvas_y, |komut| {
            komut.hover_color.is_some() || komut.hover_bg_color.is_some()
        });
        let next_href = self
            .find_top_cmd_at(canvas_x, canvas_y, |komut| komut.href.is_some())
            .and_then(|idx| self.active().page.display_list.get(idx)?.href.clone())
            .and_then(|raw| self.resolve_target_url(&raw));

        let tab = self.active_mut();
        if tab.hovered_cmd != next_cmd || tab.hovered_href != next_href {
            tab.hovered_cmd = next_cmd;
            tab.hovered_href = next_href;
            true
        } else {
            false
        }
    }

    pub fn is_cmd_hovered(&self, idx: usize) -> bool {
        self.active().hovered_cmd == Some(idx)
    }

    #[allow(dead_code)]
    pub fn select_menu_at(&self, canvas_x: i32, canvas_y: i32) -> Option<(usize, Vec<(String, bool)>)> {
        let idx = self.find_top_cmd_at(canvas_x, canvas_y, |k| k.tag == "select")?;
        let ord = self.active().page.display_list[..idx]
            .iter()
            .filter(|k| k.tag == "select")
            .count();
        let (_, opts, active_idx) = self
            .active()
            .page
            .select_menus
            .iter()
            .find(|(o, _, _)| *o == ord)?;
        let items = opts
            .iter()
            .enumerate()
            .map(|(i, label)| (label.clone(), i == *active_idx))
            .collect();
        Some((ord, items))
    }

    #[allow(dead_code)]
    pub fn choose_select_option(&mut self, ord: usize, opt_idx: usize) {
        let vw = self.viewport_width;
        let snap = {
            let tab = self.active_mut();
            let s = tab.worker.interact_control(vw, "select", ord, opt_idx as i32);
            tab.page = s.clone();
            s
        };
        self.sync_snapshot_storage(&snap);
        if self.active().find_open && !self.active().find_query.is_empty() {
            self.recompute_find_matches();
        }
    }

    /// Tuval üzerindeki `(canvas_x, canvas_y)` tıklamasını işler:
    /// 1. `<input type="checkbox|radio">` / `<select>` -> DOM durumunu günceller (`ClickAction::Redraw`).
    /// 2. `<input>` metin kutusu -> Odaklar (`focused_input = Some(name)`) ve `ClickAction::Redraw` döner.
    /// 3. `<input type="submit">` / `<form><button>` -> Formu GET/POST ile gönderir (`ClickAction::Navigate`/`SubmitPost`).
    /// 4. `<button onclick="...">` -> Canlı `anka-js` çalıştırır (`ClickAction::Redraw`).
    /// 5. `<a href="...">` -> Yeni adrese gider (`ClickAction::Navigate`).
    pub fn click_at(&mut self, canvas_x: i32, canvas_y: i32) -> ClickAction {
        let (lx, ly) = self.canvas_to_layout(canvas_x, canvas_y);
        let tab = self.active();
        let mut found_control: Option<(String, usize)> = None;
        let mut found_input: Option<(String, Option<String>)> = None;
        let mut found_submit: Option<(String, bool, bool)> = None;
        let mut found_onclick: Option<String> = None;
        let mut found_href: Option<String> = None;

        for (idx, komut) in tab.page.display_list.iter().enumerate().rev() {
            let (ex, draw_y) = self.effective_draw_pos_tab(tab, komut);
            let draw_x = ex + 4;
            let draw_right = draw_x + komut.width as i32;
            let draw_bottom = draw_y + komut.height as i32;

            if lx >= draw_x && lx <= draw_right && ly >= draw_y && ly <= draw_bottom {
                if komut.media_kind > 0 {
                    let ord = tab.page.display_list[..idx]
                        .iter()
                        .filter(|c| c.media_kind > 0)
                        .count();
                    let action_tag = if lx >= draw_right - 44 {
                        "media_mute"
                    } else {
                        "media_play"
                    };
                    found_control = Some((action_tag.to_string(), ord));
                    break;
                }
                if matches!(
                    komut.tag.as_str(),
                    "checkbox" | "radio" | "select" | "details_summary"
                ) {
                    let ord = tab.page.display_list[..idx]
                        .iter()
                        .filter(|c| c.tag == komut.tag)
                        .count();
                    found_control = Some((komut.tag.clone(), ord));
                    break;
                }
                if let Some(name) = &komut.input_name {
                    found_input = Some((name.clone(), komut.control_value.clone()));
                    break;
                }
                if let Some(js_code) = &komut.onclick {
                    found_onclick = Some(js_code.clone());
                    break;
                }
                if komut.is_submit {
                    found_submit = Some((
                        komut.form_action.clone().unwrap_or_default(),
                        komut.is_post_form,
                        komut.has_onsubmit,
                    ));
                    break;
                }
                if let Some(href) = &komut.href {
                    found_href = Some(href.clone());
                    break;
                }
            }
        }

        if let Some((ctrl_tag, ord)) = found_control {
            {
                let tab = self.active_mut();
                tab.focused_input = None;
                tab.focused_nav_cmd = None;
            }
            self.apply_control_interaction(&ctrl_tag, ord, -1);
            return ClickAction::Redraw;
        }

        self.input_drag_start_x = None;
        if let Some((input_name, initial_val)) = found_input {
            self.input_drag_start_x = Some((input_name.clone(), lx));
            let tab = self.active_mut();
            if let Some(init) = initial_val {
                tab.input_values.entry(input_name.clone()).or_insert(init);
            }
            let len = tab
                .input_values
                .get(&input_name)
                .map_or(0, |v| v.chars().count());
            tab.focused_input = Some(input_name);
            tab.focused_nav_cmd = None;
            tab.input_cursor = len;
            tab.input_sel_anchor = None;
            tab.input_selected_all = false;
            return ClickAction::Redraw;
        }

        // Input dışına tıklandıysa klavye odağını kaldır
        {
            let tab = self.active_mut();
            tab.focused_input = None;
            tab.focused_nav_cmd = None;
            tab.input_cursor = 0;
            tab.input_sel_anchor = None;
            tab.input_selected_all = false;
        }

        if let Some(js_code) = found_onclick {
            self.apply_onclick_js(&js_code);
            return ClickAction::Redraw;
        }

        if let Some((action, is_post, has_onsubmit)) = found_submit {
            return self.submit_form_with_events(&action, is_post, has_onsubmit);
        }

        if let Some(href) = found_href {
            return self.follow_href_action(&href);
        }

        ClickAction::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_gezinme_gecmisi_geri_ve_ileri() {
        let mut state = BrowserState::new("http://anka.local/sayfa1", 860);
        assert_eq!(state.current_url(), "http://anka.local/sayfa1");
        assert!(state.active().history.is_empty());

        state.navigate("http://anka.local/sayfa2", true);
        assert_eq!(state.current_url(), "http://anka.local/sayfa2");
        assert_eq!(
            state.active().history,
            vec!["http://anka.local/sayfa1".to_string()]
        );

        assert!(state.go_back());
        assert_eq!(state.current_url(), "http://anka.local/sayfa1");
        assert_eq!(
            state.active().forward_history,
            vec!["http://anka.local/sayfa2".to_string()]
        );

        assert!(state.go_forward());
        assert_eq!(state.current_url(), "http://anka.local/sayfa2");
    }

    #[test]
    fn test_link_ve_canli_js_button_onclick_tiklama() {
        let mut state = BrowserState::new("http://anka.local/hosgeldiniz", 860);

        assert!(
            state
                .display_list()
                .iter()
                .any(|k| k.text.contains("Anka JS Hazir! Tiklama Sayisi: 0"))
        );

        let js_btn = state
            .display_list()
            .iter()
            .find(|k| k.onclick.as_deref() == Some("artir()"))
            .expect("Ana sayfada artir() JS butonu olmali")
            .clone();

        let action = state.click_at(js_btn.x as i32 + 10, js_btn.y as i32 + 5);
        assert_eq!(action, ClickAction::Redraw);

        assert!(
            state
                .display_list()
                .iter()
                .any(|k| k.text.contains("Tiklama Sayisi: 1"))
        );

        let ilk_link = state
            .display_list()
            .iter()
            .find(|k| k.href.as_deref() == Some("https://example.com"))
            .expect("Ana sayfada example.com linki olmali")
            .clone();
        assert_eq!(
            state.click_at(ilk_link.x as i32 + 10, ilk_link.y as i32 + 5),
            ClickAction::Navigate("https://example.com/".to_string())
        );
    }

    #[test]
    fn test_coklu_sekme_acma_gecis_ve_kapatma() {
        let mut state = BrowserState::new("http://anka.local/sekme1", 860);
        assert_eq!(state.tabs.len(), 1);
        assert_eq!(state.active_tab, 0);

        let yeni_indeks = state.new_tab("http://anka.local/sekme2");
        assert_eq!(yeni_indeks, 1);
        assert_eq!(state.tabs.len(), 2);
        assert_eq!(state.current_url(), "http://anka.local/sekme2");

        assert!(state.switch_tab(0));
        assert_eq!(state.current_url(), "http://anka.local/sekme1");

        state.close_active_tab();
        assert_eq!(state.tabs.len(), 1);
        assert_eq!(state.current_url(), "http://anka.local/sekme2");
    }

    #[test]
    fn test_yer_imleri_ekleme_cikarma_ve_diske_kalicilik() {
        let tmp_file = std::env::temp_dir().join("anka_test_bookmarks_v028.tsv");
        let _ = std::fs::remove_file(&tmp_file);

        {
            let mut state = BrowserState::with_bookmarks_path(
                "http://anka.local/ozel-makale",
                860,
                Some(tmp_file.clone()),
            );
            assert!(!state.is_current_bookmarked());
            assert!(state.toggle_bookmark());
            assert!(state.is_current_bookmarked());
        }

        // Tarayıcı kapatılıp yeniden açıldığında kayıtlı yer imi diskten geri gelmeli!
        let state2 = BrowserState::with_bookmarks_path(
            "http://anka.local/ozel-makale",
            860,
            Some(tmp_file.clone()),
        );
        assert!(state2.is_current_bookmarked());
        let _ = std::fs::remove_file(&tmp_file);
    }

    #[test]
    fn test_html_form_input_yazma_ve_arama_gonderme() {
        let mut state = BrowserState::new("http://anka.local/hosgeldiniz", 860);
        let input_box = state
            .display_list()
            .iter()
            .find(|k| k.input_name.as_deref() == Some("search"))
            .expect("Ana sayfada Vikipedi arama kutusu olmali")
            .clone();

        // 1. Arama kutusuna tıkla (focus al)
        assert_eq!(
            state.click_at(input_box.x as i32 + 10, input_box.y as i32 + 5),
            ClickAction::Redraw
        );
        assert_eq!(state.focused_input(), Some("search"));

        // 2. Klavyeden "Anka kusu" yaz (son harfi silip tekrar ekle)
        for ch in "Anka kusx".chars() {
            assert!(state.type_char(ch));
        }
        assert!(state.backspace_input());
        assert!(state.type_char('u'));
        assert_eq!(state.input_value("search"), Some("Anka kusu"));

        // 3. Formu gönder -> `?search=Anka+kusu` URL'si üretilmeli!
        let submit_action = state.submit_focused_form();
        assert_eq!(
            submit_action,
            ClickAction::Navigate("https://tr.wikipedia.org/w/index.php?search=Anka+kusu".to_string())
        );
    }

    #[test]
    fn test_anka_kalkan_reklam_engelleme_ve_ac_kapat() {
        let mut state = BrowserState::new("http://anka.local/kalkan", 860);
        assert!(state.shield_enabled);

        // Kalkan açıkken reklam kutusu gizlenmiş, 1x1 piksel + script + ?utm_source/?fbclid engellenmiş olmalı!
        assert!(state.active().page.shield_blocked >= 5);
        assert!(
            !state
                .display_list()
                .iter()
                .any(|b| b.text.contains("REKLAM ALANI"))
        );

        // Kalkanı kapat -> sayfa yenilenir ve reklam kutusu artık görünür hale gelir!
        assert!(!state.toggle_shield());
        assert_eq!(state.active().page.shield_blocked, 0);
        assert!(
            state
                .display_list()
                .iter()
                .any(|b| b.text.contains("REKLAM ALANI"))
        );
    }

    #[test]
    fn test_cok_surecli_sekme_cokme_izolasyonu_ve_kurtarma() {
        let mut state = BrowserState::new("http://anka.local/hosgeldiniz", 860);
        state.new_tab("http://anka.local/sayfa2");
        assert_eq!(state.tabs.len(), 2);

        // 2. sekmede çökme testi tetiklenince sadece 2. sekme çökmeli!
        state.navigate("http://anka.local/cokme-testi", true);
        assert!(state.active().page.crashed);
        assert!(
            state
                .display_list()
                .iter()
                .any(|b| b.text.contains("Coktu"))
        );

        // 1. sekmeye geç: Hiç etkilenmemiş ve canlı olmalı!
        assert!(state.switch_tab(0));
        assert!(!state.active().page.crashed);
        assert!(
            state
                .display_list()
                .iter()
                .any(|b| b.text.contains("Anka JS Hazir!"))
        );

        // Tekrar 2. sekmeye dönüp yeni bir adres açınca yeni işçi ile sekme kurtarılmalı!
        assert!(state.switch_tab(1));
        state.navigate("http://anka.local/hosgeldiniz", false);
        assert!(!state.active().page.crashed);
        assert!(state.active().page.pid > 0);
    }

    #[test]
    fn test_oturum_post_ve_sekmeler_arasi_cerez_paylasimi() {
        let mut state = BrowserState::new("http://anka.local/oturum", 860);
        assert_eq!(state.cookies.count(), 0);

        let user_box = state
            .display_list()
            .iter()
            .find(|b| b.input_name.as_deref() == Some("kullanici"))
            .expect("kullanici kutusu")
            .clone();
        let pw_box = state
            .display_list()
            .iter()
            .find(|b| b.input_name.as_deref() == Some("sifre"))
            .expect("sifre kutusu")
            .clone();
        assert!(pw_box.is_password);
        assert!(pw_box.is_post_form);

        assert_eq!(
            state.click_at(user_box.x as i32 + 10, user_box.y as i32 + 5),
            ClickAction::Redraw
        );
        for ch in "ekrem".chars() {
            assert!(state.type_char(ch));
        }

        assert_eq!(
            state.click_at(pw_box.x as i32 + 10, pw_box.y as i32 + 5),
            ClickAction::Redraw
        );
        for ch in "gizli99".chars() {
            assert!(state.type_char(ch));
        }

        let submit_action = state.submit_focused_form();
        assert_eq!(
            submit_action,
            ClickAction::SubmitPost {
                url: "http://anka.local/oturum".to_string(),
                body: "kullanici=ekrem&sifre=gizli99".to_string(),
            }
        );

        if let ClickAction::SubmitPost { url, body } = submit_action {
            state.submit_post(&url, &body, true);
        }

        assert!(
            state
                .display_list()
                .iter()
                .any(|b| b.text.contains("Hos geldiniz, ekrem!"))
        );
        assert!(state.cookies.count() >= 2);

        // Yeni bir sekme acinca Shared CookieJar sayesinde otomatik girisli gorunmeli!
        state.new_tab("http://anka.local/oturum");
        assert!(
            state
                .display_list()
                .iter()
                .any(|b| b.text.contains("Hos geldiniz, ekrem!"))
        );

        // Oturumu kapatinca (Max-Age=0) tekrar form gorunmeli:
        state.navigate("http://anka.local/oturum-cikis", true);
        state.navigate("http://anka.local/oturum", true);
        assert!(
            state
                .display_list()
                .iter()
                .any(|b| b.input_name.as_deref() == Some("kullanici"))
        );
    }

    #[test]
    fn test_kalici_cerez_disk_kaydi_ve_yeniden_acilis() {
        let cookies_path = std::env::temp_dir().join("anka_test_cookies_v032.tsv");
        let _ = std::fs::remove_file(&cookies_path);

        {
            let mut state = BrowserState::with_storage_paths(
                "http://anka.local/oturum",
                860,
                None,
                Some(cookies_path.clone()),
            );
            state.submit_post("http://anka.local/oturum", "kullanici=demir&sifre=pw99", true);
            assert!(
                state
                    .display_list()
                    .iter()
                    .any(|b| b.text.contains("Hos geldiniz, demir!"))
            );
        }

        // Tarayici tamamen kapatilip ayni cookies.tsv ile yeniden acildiginda oturum hatirlanmali!
        let mut reopened = BrowserState::with_storage_paths(
            "http://anka.local/oturum",
            860,
            None,
            Some(cookies_path.clone()),
        );
        assert!(
            reopened
                .display_list()
                .iter()
                .any(|b| b.text.contains("Hos geldiniz, demir!"))
        );

        // Cerezleri temizle rotasi hem bellegi hem diski sifirlamali:
        reopened.navigate("http://anka.local/cerez-temizle", true);
        assert_eq!(reopened.cookies.count(), 0);
        let _ = std::fs::remove_file(&cookies_path);
    }

    #[test]
    fn test_devtools_view_source_ve_tab_odak_gecisi() {
        let mut state = BrowserState::new("http://anka.local/oturum", 860);
        assert_eq!(state.focused_input(), None);

        // Tab -> ilk alan (`kullanici`), tekrar Tab -> ikinci alan (`sifre`), Shift+Tab -> `kullanici`, Esc -> None:
        assert!(state.focus_next_input(false));
        assert_eq!(state.focused_input(), Some("kullanici"));
        assert!(state.focus_next_input(false));
        assert_eq!(state.focused_input(), Some("sifre"));
        assert!(state.focus_next_input(true));
        assert_eq!(state.focused_input(), Some("kullanici"));
        assert!(state.blur_input());
        assert_eq!(state.focused_input(), None);

        // Ana sayfadaki JS konsol loglari DevTools'da gorunmeli:
        state.navigate("http://anka.local/hosgeldiniz", true);
        state.navigate("http://anka.local/gelistirici", true);
        assert!(
            state
                .display_list()
                .iter()
                .any(|b| b.text.contains("Anka JS v0.7.0 baslatildi"))
        );

        // view-source: sayfanin ham HTML kaynağını satır numaralarıyla göstermeli:
        state.navigate("view-source:http://anka.local/hosgeldiniz", true);
        assert!(
            state
                .display_list()
                .iter()
                .any(|b| b.text.contains("Sayfa Kaynagi"))
        );
        assert!(
            state
                .display_list()
                .iter()
                .any(|b| b.text.contains("<html>"))
        );
    }

    #[test]
    fn test_kalici_gecmis_kaydi_arama_ve_temizleme() {
        let history_path = std::env::temp_dir().join("anka_test_history_v033.tsv");
        let _ = std::fs::remove_file(&history_path);

        {
            let mut state = BrowserState::with_all_storage_paths(
                "http://anka.local/hosgeldiniz",
                860,
                None,
                None,
                Some(history_path.clone()),
            );
            state.navigate("http://anka.local/oturum", true);
            state.navigate("http://anka.local/kalkan", true);
            assert!(state.history_entries.len() >= 3);
            assert_eq!(state.history_entries[0].url, "http://anka.local/kalkan");
        }

        let mut reopened = BrowserState::with_all_storage_paths(
            "http://anka.local/gecmis?q=Kalkan",
            860,
            None,
            None,
            Some(history_path.clone()),
        );
        assert!(
            reopened
                .display_list()
                .iter()
                .any(|b| b.text.contains("Anka Kalkan Testi"))
        );
        assert!(
            !reopened
                .display_list()
                .iter()
                .any(|b| b.text.contains("Oturum Testi"))
        );

        reopened.navigate("http://anka.local/gecmis-temizle", true);
        assert!(reopened.history_entries.is_empty());
        let _ = std::fs::remove_file(&history_path);
    }

    #[test]
    fn test_textarea_satir_sonu_ve_addeventlistener() {
        let mut state = BrowserState::new("http://anka.local/hosgeldiniz", 860);

        // Ana sayfadaki `Sifirla` dugmesi querySelector + addEventListener ile baglanmis olmali!
        let artir_btn = state
            .display_list()
            .iter()
            .find(|b| b.onclick.as_deref() == Some("artir()"))
            .unwrap()
            .clone();
        assert_eq!(
            state.click_at(artir_btn.x as i32 + 5, artir_btn.y as i32 + 5),
            ClickAction::Redraw
        );
        assert!(
            state
                .display_list()
                .iter()
                .any(|b| b.text.contains("Tiklama Sayisi: 1"))
        );

        let sifirla_btn = state
            .display_list()
            .iter()
            .find(|b| b.text.contains("Sifirla"))
            .expect("Sifirla dugmesi")
            .clone();
        assert_eq!(sifirla_btn.onclick.as_deref(), Some("sifirla()"));
        assert_eq!(
            state.click_at(sifirla_btn.x as i32 + 5, sifirla_btn.y as i32 + 5),
            ClickAction::Redraw
        );
        assert!(
            state
                .display_list()
                .iter()
                .any(|b| b.text.contains("Sayac Sifirlandi: 0"))
        );

        // Not Defteri (`<textarea>` + POST):
        state.navigate("http://anka.local/not", true);
        let area = state
            .display_list()
            .iter()
            .find(|b| b.tag == "textarea")
            .expect("textarea kutusu")
            .clone();
        assert!(area.is_multiline);
        assert_eq!(
            state.click_at(area.x as i32 + 8, area.y as i32 + 8),
            ClickAction::Redraw
        );
        assert!(state.focused_is_multiline());
        for ch in "Ilk\nIkinci".chars() {
            assert!(state.type_char(ch));
        }

        let lines = BrowserState::wrap_display_lines(state.input_value("icerik").unwrap(), 30);
        assert_eq!(lines, vec!["Ilk".to_string(), "Ikinci".to_string()]);

        let submit_btn = state
            .display_list()
            .iter()
            .find(|b| b.is_submit)
            .expect("Notu Gonder dugmesi")
            .clone();
        let action = state.click_at(submit_btn.x as i32 + 8, submit_btn.y as i32 + 5);
        assert!(matches!(action, ClickAction::SubmitPost { .. }));
        if let ClickAction::SubmitPost { url, body } = action {
            state.submit_post(&url, &body, true);
        }
        assert!(state.display_list().iter().any(|b| b.text == "Ilk"));
        assert!(state.display_list().iter().any(|b| b.text == "Ikinci"));
    }

    #[test]
    fn test_zoom_olcekleme_ve_koordinat_donusumu() {
        let mut state = BrowserState::new("http://anka.local/hosgeldiniz", 860);
        assert_eq!(state.zoom_percent(), 100);
        assert!(state.status_message().contains("%100"));

        assert_eq!(state.zoom_in(), 110);
        assert_eq!(state.zoom_in(), 125);
        assert!(state.status_message().contains("%125"));

        // Her sekme kendi yakınlaştırma seviyesini bağımsız saklamalı:
        state.new_tab("http://anka.local/oturum");
        assert_eq!(state.zoom_percent(), 100);
        assert!(state.switch_tab(0));
        assert_eq!(state.zoom_percent(), 125);

        // %125 büyütülmüş ekranda fare tıklaması layout koordinatına doğru çevrilmeli:
        let oturum_link = state
            .display_list()
            .iter()
            .find(|b| b.href.as_deref() == Some("http://anka.local/oturum"))
            .expect("Oturum Testi linki")
            .clone();
        let lx = oturum_link.x as i32 + 12;
        let ly = oturum_link.y as i32 + 8;
        let scaled_x = (lx * 125) / 100;
        let scaled_y = (ly * 125) / 100;
        assert!(state.is_interactive_at(scaled_x, scaled_y));
        assert_eq!(
            state.click_at(scaled_x, scaled_y),
            ClickAction::Navigate("http://anka.local/oturum".to_string())
        );
        // Sekme içi gezinmede yakınlaştırma korunmalı, Ctrl+0 ile %100'e dönmeli:
        assert_eq!(state.zoom_percent(), 125);
        assert_eq!(state.zoom_reset(), 100);

        for _ in 0..10 {
            state.zoom_out();
        }
        assert_eq!(state.zoom_percent(), 50);
    }

    #[test]
    fn test_ctrl_f_sayfa_ici_arama_ve_vurgulama() {
        let mut state = BrowserState::new("http://anka.local/hosgeldiniz", 860);
        assert!(!state.is_find_open());
        state.open_find();
        assert!(state.is_find_open());
        assert_eq!(state.find_status_text(), "Aramak icin yazin");

        state.set_find_query("anka");
        assert!(state.active().find_matches.len() >= 2);
        let first = state.active().find_matches[0];
        let second = state.active().find_matches[1];
        assert_eq!(state.find_match_kind(first), Some(true));
        assert_eq!(state.find_match_kind(second), Some(false));
        assert!(state.find_status_text().starts_with("1/"));

        assert!(state.find_next(false));
        assert_eq!(state.find_match_kind(first), Some(false));
        assert_eq!(state.find_match_kind(second), Some(true));
        assert!(state.find_status_text().starts_with("2/"));

        assert!(state.find_next(true));
        assert_eq!(state.find_match_kind(first), Some(true));

        // Sayfanın altındaki öğeye otomatik kaydırma kontrolü:
        state.set_find_query("sifirla");
        assert!(!state.active().find_matches.is_empty());
        assert!(state.scroll_y() > 0);

        // Eşleşme yoksa 0/0 raporlanmalı ve Kapat/Esc vurguları temizlemeli:
        state.set_find_query("bulunamayan_kelime_xyz");
        assert_eq!(state.find_status_text(), "0/0 eslesme");
        state.close_find();
        assert!(!state.is_find_open());
        assert_eq!(state.find_match_kind(first), None);
    }

    #[test]
    fn test_kapatilan_sekmeyi_ctrl_shift_t_ile_geri_acma() {
        let mut state = BrowserState::new("http://anka.local/hosgeldiniz", 860);
        assert!(!state.reopen_closed_tab());

        state.new_tab("http://anka.local/oturum");
        state.zoom_in();
        state.zoom_in();
        state.scroll_by(95);
        assert_eq!(state.tabs.len(), 2);

        state.close_active_tab();
        assert_eq!(state.tabs.len(), 1);
        assert_eq!(state.current_url(), "http://anka.local/hosgeldiniz");

        // Ctrl+Shift+T kapatılan sekmeyi URL + Zoom + Kaydırma konumuyla geri getirmeli:
        assert!(state.reopen_closed_tab());
        assert_eq!(state.tabs.len(), 2);
        assert_eq!(state.current_url(), "http://anka.local/oturum");
        assert_eq!(state.zoom_percent(), 125);
        assert_eq!(state.scroll_y(), 95);
        assert!(!state.reopen_closed_tab());
    }

    #[test]
    fn test_z_index_ust_katman_tiklama_onceligi() {
        let mut state = BrowserState::new("http://anka.local/hosgeldiniz", 860);
        let html = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
            "<html><head><title>Z-Index Test</title><style>",
            ".alt { position: relative; z-index: 1; }",
            ".ust { position: absolute; top: 16px; left: 16px; z-index: 30; background-color: #ef4444; color: #ffffff; padding: 6px; }",
            "</style></head><body>",
            "<div class=\"alt\"><a href=\"http://anka.local/gecmis\">Alttaki Link</a></div>",
            "<div class=\"ust\"><a href=\"http://anka.local/oturum\">Ust Katman</a></div>",
            "</body></html>"
        );
        let loaded = state.active_mut().worker.load_html("http://anka.local/ztest", html, 860, true);
        state.active_mut().current_url = "http://anka.local/ztest".to_string();
        state.active_mut().page = loaded;

        let ust = state
            .display_list()
            .iter()
            .find(|b| b.text == "Ust Katman")
            .expect("Ust Katman linki")
            .clone();
        assert_eq!(
            state.click_at(ust.x as i32 + 8, ust.y as i32 + 6),
            ClickAction::Navigate("http://anka.local/oturum".to_string())
        );
    }

    #[test]
    fn test_indirilenler_ve_html_disa_aktar_akisi() {
        let base_dir = std::env::temp_dir().join("anka_test_v036_downloads");
        let _ = std::fs::remove_dir_all(&base_dir);
        std::fs::create_dir_all(&base_dir).unwrap();
        let bm_path = base_dir.join("bookmarks.tsv");
        let ck_path = base_dir.join("cookies.tsv");
        let hs_path = base_dir.join("history.tsv");
        let dl_path = base_dir.join("downloads.tsv");
        let dl_dir = base_dir.join("files");

        {
            let mut state = BrowserState::with_full_storage_paths(
                "http://anka.local/oturum",
                860,
                Some(bm_path.clone()),
                Some(ck_path.clone()),
                Some(hs_path.clone()),
                Some(dl_path.clone()),
                Some(dl_dir.clone()),
            );
            assert!(state.toggle_bookmark());

            // 1. Gorsel URL indir (BMP ikili icerik)
            let dl = state.download_url("http://anka.local/anka-logo.bmp");
            assert!(dl.is_ok());
            assert_eq!(state.downloads.len(), 1);
            assert!(std::path::Path::new(&state.downloads[0].saved_path).exists());

            // 2. Ctrl+S -> mevcut sayfayi HTML olarak kaydet
            assert!(state.save_current_page().is_ok());
            assert_eq!(state.downloads.len(), 2);

            // 3. Yer imleri ve gecmisi HTML olarak disa aktar
            let bm_entry = state.export_bookmarks_html().unwrap();
            let hist_entry = state.export_history_html().unwrap();
            assert_eq!(state.downloads.len(), 4);
            let bm_export = std::fs::read_to_string(&bm_entry.saved_path).unwrap();
            assert!(bm_export.contains("<DT><A HREF=\"http://anka.local/oturum\">"));
            let hist_export = std::fs::read_to_string(&hist_entry.saved_path).unwrap();
            assert!(hist_export.contains("<a href=\"http://anka.local/oturum\">"));

            // 4. Dahili /indirilenler sayfasi indirilenleri listelemeli
            state.navigate("http://anka.local/indirilenler", true);
            assert!(
                state
                    .display_list()
                    .iter()
                    .any(|b| b.text.contains("anka-logo.bmp"))
            );
        }

        // Yeniden acilista downloads.tsv diskten geri yuklenmeli:
        let mut reopened = BrowserState::with_full_storage_paths(
            "http://anka.local/indirilenler",
            860,
            Some(bm_path),
            Some(ck_path),
            Some(hs_path),
            Some(dl_path),
            Some(dl_dir),
        );
        assert_eq!(reopened.downloads.len(), 4);
        reopened.navigate("http://anka.local/indirilenler-temizle", true);
        assert!(reopened.downloads.is_empty());

        let _ = std::fs::remove_dir_all(&base_dir);
    }

    #[test]
    fn test_sag_tik_inspect_ve_asenkron_tick() {
        let mut state = BrowserState::new("http://anka.local/hosgeldiniz", 860);
        let html = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
            "<html><head><title>Async SagTik</title></head><body>",
            "<a href=\"/saat\">Saat Linki</a>",
            "<img src=\"/anka-logo.bmp\" alt=\"Logo\" width=\"120\" height=\"40\">",
            "<p id=\"sonuc\">Bekliyor</p>",
            "<script>",
            "setTimeout(function() {",
            "  fetch(\"http://anka.local/saat\").then(function(yanit) {",
            "    document.getElementById(\"sonuc\").innerText = \"Canli: \" + yanit;",
            "  });",
            "}, 200);",
            "</script></body></html>"
        );
        let loaded = state
            .active_mut()
            .worker
            .load_html("http://anka.local/sagtik-async", html, 860, true);
        state.active_mut().current_url = "http://anka.local/sagtik-async".to_string();
        state.active_mut().page = loaded;

        // 1. Sag tik inspect_at baglanti ve gorsel URL'lerini cozebilmeli
        let link_cmd = state
            .display_list()
            .iter()
            .find(|b| b.text == "Saat Linki")
            .unwrap()
            .clone();
        assert_eq!(
            state.inspect_at(link_cmd.x as i32 + 8, link_cmd.y as i32 + 6),
            (Some("http://anka.local/saat".to_string()), None)
        );

        let img_cmd = state
            .display_list()
            .iter()
            .find(|b| b.image_src.is_some())
            .unwrap()
            .clone();
        assert_eq!(
            state.inspect_at(img_cmd.x as i32 + 12, img_cmd.y as i32 + 12),
            (None, Some("http://anka.local/anka-logo.bmp".to_string()))
        );

        // 2. Asenkron timer + fetch tick_async ile calisip DOM'u guncellemeli
        assert!(state.active().page.has_pending_async);
        assert!(state.tick_async(250));
        assert!(!state.active().page.has_pending_async);
        assert!(
            state
                .display_list()
                .iter()
                .any(|b| b.text.contains("Canli: "))
        );
    }

    #[test]
    fn test_local_ve_session_storage_sekmeler_ve_disk_kalicilik() {
        let base_dir = std::env::temp_dir().join("anka_test_v037_storage");
        let _ = std::fs::remove_dir_all(&base_dir);
        std::fs::create_dir_all(&base_dir).unwrap();
        let ls_path = base_dir.join("local_storage.tsv");

        {
            let mut state = BrowserState::with_complete_storage_paths(
                "http://anka.local/hosgeldiniz",
                860,
                None,
                None,
                None,
                None,
                None,
                Some(ls_path.clone()),
            );
            // Ana sayfa ziyaret edildiginde localStorage["anka_ziyaret"] diske yazilmali:
            assert!(
                state
                    .local_storage
                    .get("http://anka.local")
                    .and_then(|m| m.get("anka_ziyaret"))
                    .is_some()
            );

            // Ikinci sekme ayni sayfayi acinca onceki localStorage kaydini gormeli (`1` -> `11` string ya da artim):
            let prev_val = state.local_storage["http://anka.local"]["anka_ziyaret"].clone();
            state.new_tab("http://anka.local/hosgeldiniz");
            let next_val = state.local_storage["http://anka.local"]["anka_ziyaret"].clone();
            assert_ne!(prev_val, next_val);

            // DevTools `localStorage` anahtarini listeleyebilmeli:
            state.navigate("http://anka.local/gelistirici", true);
            assert!(
                state
                    .display_list()
                    .iter()
                    .any(|b| b.text.contains("anka_ziyaret"))
            );
        }

        // Tarayici yeniden acildiginda local_storage.tsv'den veri geri yuklenmeli:
        let mut reopened = BrowserState::with_complete_storage_paths(
            "http://anka.local/oturum",
            860,
            None,
            None,
            None,
            None,
            None,
            Some(ls_path),
        );
        assert!(reopened.local_storage.contains_key("http://anka.local"));
        reopened.navigate("http://anka.local/depolama-temizle", true);
        assert!(reopened.local_storage.is_empty());

        let _ = std::fs::remove_dir_all(&base_dir);
    }

    #[test]
    fn test_sekme_kisayollari_dosya_ac_kaydet_ve_duyarli_media() {
        let base_dir = std::env::temp_dir().join("anka_test_v037_ux_media");
        let _ = std::fs::remove_dir_all(&base_dir);
        std::fs::create_dir_all(&base_dir).unwrap();
        let saved_html = base_dir.join("ozel-kayit.html");
        let dl_log = base_dir.join("downloads.tsv");

        let mut state = BrowserState::with_complete_storage_paths(
            "http://anka.local/hosgeldiniz",
            900,
            None,
            None,
            None,
            Some(dl_log),
            Some(base_dir.clone()),
            None,
        );

        // 1. Genis ekranda (900px) 3 grid kolonu yatay hizalanmali, 500px daralinca tek sutuna inmeli:
        let c1_g = state
            .display_list()
            .iter()
            .find(|b| b.text.contains("localStorage Ziyaret"))
            .unwrap()
            .clone();
        let c2_g = state
            .display_list()
            .iter()
            .find(|b| b.text.contains("Overflow Hidden"))
            .unwrap()
            .clone();
        assert_eq!(c1_g.y, c2_g.y);

        assert!(state.set_viewport_width(500));
        let c1_d = state
            .display_list()
            .iter()
            .find(|b| b.text.contains("localStorage Ziyaret"))
            .unwrap()
            .clone();
        let c2_d = state
            .display_list()
            .iter()
            .find(|b| b.text.contains("Overflow Hidden"))
            .unwrap()
            .clone();
        assert!(c2_d.y > c1_d.y);

        // 2. Ozel yola kaydet (`Ctrl+S` dosya secici) ve yerelden ac (`Ctrl+O` dosya secici):
        let entry = state.save_current_page_to(Some(saved_html.clone())).unwrap();
        assert_eq!(entry.filename, "ozel-kayit.html");
        assert!(saved_html.exists());

        state.open_local_file_path(&saved_html);
        assert!(state.current_url().starts_with("file://"));

        // 3. Ctrl+1..5 ve Ctrl+Tab / Ctrl+Shift+Tab sekme gecisleri:
        state.new_tab("http://anka.local/oturum");
        state.new_tab("http://anka.local/kalkan");
        assert_eq!(state.tabs.len(), 3);
        assert_eq!(state.active_tab, 2);

        assert!(state.switch_tab_number(1));
        assert_eq!(state.active_tab, 0);
        assert!(!state.switch_tab_number(5));

        assert!(state.cycle_tab(false)); // 0 -> 1
        assert_eq!(state.active_tab, 1);
        assert!(state.cycle_tab(true)); // 1 -> 0
        assert_eq!(state.active_tab, 0);
        assert!(state.cycle_tab(true)); // 0 -> 2 (dongusel geri)
        assert_eq!(state.active_tab, 2);

        let _ = std::fs::remove_dir_all(&base_dir);
    }

    #[test]
    fn test_v041_ozellik_vitrin_ve_svg_hover_kontrol() {
        let mut state = BrowserState::new("http://anka.local/hosgeldiniz", 900);
        assert!(state.window_title().contains("Anka Browser v0.7.0"));

        // `fetch("http://anka.local/durum-json")` + `res.json()` + `forEach` calismis olmali:
        assert!(
            state
                .display_list()
                .iter()
                .any(|c| c.text.contains("Telek v0.7.0 (HTTP 200)"))
        );
        assert!(
            state
                .display_list()
                .iter()
                .any(|c| c.text.contains("BroadcastChannel"))
        );

        // `[data-rol="rozet"]`, gradient, monospace, `<svg>` ve `<canvas>` bulunmali:
        assert!(state.display_list().iter().any(|c| c.text == "v0.7.0"));
        assert!(
            state
                .display_list()
                .iter()
                .any(|c| c.tag == "canvas" && c.image.is_some())
        );
        assert!(state.display_list().iter().any(|c| c.bg_gradient.is_some()));
        assert!(
            state
                .display_list()
                .iter()
                .any(|c| c.font_family.as_deref() == Some("monospace"))
        );
        assert!(
            state
                .display_list()
                .iter()
                .any(|c| c.tag == "svg" && c.image.is_some())
        );

        // `:hover` durumu fare hareketiyle gecis yapmali:
        let (pill_idx, pill_x, pill_y) = state
            .display_list()
            .iter()
            .enumerate()
            .find_map(|(i, c)| {
                (c.tag == "a" && c.hover_bg_color.is_some())
                    .then_some((i, c.x as i32 + 10, c.y as i32 + 5))
            })
            .expect("Hover destekli pill link olmali");
        assert!(state.update_hover(pill_x, pill_y));
        assert!(state.is_cmd_hovered(pill_idx));
        assert!(!state.update_hover(pill_x + 1, pill_y));
        assert!(state.update_hover(2, 2));
        assert!(!state.is_cmd_hovered(pill_idx));
    }

    #[test]
    fn test_gercek_web_fixture_tam_boru_hatti() {
        let fixture_sayfa = |url: &str, html: &str| {
            let raw = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n{html}");
            crate::html_motoru_calistir(url, &raw, 1024)
        };

        let example_html = include_str!("../../../fixtures/example_domain.html");
        let example_page = fixture_sayfa("https://example.com/", example_html);
        assert_eq!(example_page.page_title.as_deref(), Some("Example Domain"));
        let bg = example_page.page_bg.expect("body arka plani olmali");
        assert_eq!((bg.r, bg.g, bg.b), (240, 240, 242));
        let card = example_page
            .display_list
            .iter()
            .find(|c| c.tag == "div" && c.width == 600)
            .expect("600px ortalanmis kart olmali");
        assert_eq!(card.x, 212);
        let summary = example_page
            .display_list
            .iter()
            .find(|c| c.text.contains("illustrative examples"))
            .expect("summary metni olmali");
        assert_eq!((summary.color.r, summary.color.g, summary.color.b), (30, 41, 59));

        let wiki_html = include_str!("../../../fixtures/wikipedia_article.html");
        let wiki_page = fixture_sayfa("https://tr.wikipedia.org/wiki/Anka", wiki_html);
        assert_eq!(wiki_page.page_title.as_deref(), Some("Anka Motoru — Vikipedi"));
        let sidebar = wiki_page
            .display_list
            .iter()
            .find(|c| {
                c.tag == "div"
                    && c.bg_color
                        .is_some_and(|bg| (bg.r, bg.g, bg.b) == (248, 250, 252))
            })
            .expect("mw-sidebar kutusu olmali")
            .clone();
        assert!(sidebar.width >= 170 && sidebar.width <= 200);
        let content = wiki_page
            .display_list
            .iter()
            .find(|c| {
                c.tag == "div"
                    && c.bg_color
                        .is_some_and(|bg| (bg.r, bg.g, bg.b) == (255, 255, 255))
            })
            .expect("yan yana mw-content sutunu olmali");
        assert!(content.x > sidebar.x + sidebar.width);
        assert_eq!(content.y, sidebar.y);
        let lead = wiki_page
            .display_list
            .iter()
            .find(|c| c.text.contains("Telek Engine"))
            .expect("lead metni olmali");
        assert_eq!((lead.color.r, lead.color.g, lead.color.b), (15, 23, 42));

        let modern_html = include_str!("../../../fixtures/modern_cards.html");
        let modern_page = fixture_sayfa("http://anka.local/modern-cards", modern_html);
        assert!(modern_page.display_list.iter().any(|c| c.bg_gradient.is_some()));
        let sub = modern_page
            .display_list
            .iter()
            .find(|c| c.text.contains("Specificity kontrolu"))
            .expect("subtitle olmali");
        assert_eq!((sub.color.r, sub.color.g, sub.color.b), (203, 213, 225));
        assert!(
            modern_page
                .display_list
                .iter()
                .any(|c| c.tag == "a" && c.hover_bg_color.is_some())
        );
    }

    #[test]
    fn test_v041_harici_css_onbellek_tablo_svg_path_form_ve_gezinim() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = std::thread::spawn(move || {
            for _ in 0..4 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.contains("GET /stil.css") {
                    if req.contains("If-None-Match: \"v041-css\"") {
                        let _ = stream.write_all(
                            b"HTTP/1.1 304 Not Modified\r\nETag: \"v041-css\"\r\n\r\n",
                        );
                    } else {
                        let css = "h1.ozel { color: #059669; }";
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/css\r\nETag: \"v041-css\"\r\n\r\n{css}"
                        );
                        let _ = stream.write_all(resp.as_bytes());
                    }
                } else {
                    let html = concat!(
                        "<html><head><title>v0.4.1 Canli Sayfa</title>",
                        "<link rel=\"icon\" href=\"/anka.png\">",
                        "<link rel=\"stylesheet\" href=\"/stil.css\">",
                        "</head><body>",
                        "<h1 class=\"ozel\">Harici CSS Baslik</h1>",
                        "<svg width=\"32\" height=\"32\" viewBox=\"0 0 32 32\"><path d=\"M 4 4 L 28 16 L 4 28 Z\" fill=\"#2563eb\"/></svg>",
                        "<table border=\"1\"><tr><th>Alan</th><th>Deger</th></tr><tr><td>A</td><td>B</td></tr></table>",
                        "<form action=\"/kaydet\">",
                        "<input type=\"checkbox\" name=\"onay\" value=\"evet\">",
                        "<input type=\"radio\" name=\"mod\" value=\"hizli\" checked>",
                        "<input type=\"radio\" name=\"mod\" value=\"guvenli\">",
                        "<select name=\"renk\"><option value=\"mavi\" selected>Mavi</option><option value=\"yesil\">Yesil</option></select>",
                        "<input type=\"submit\" value=\"Kaydet\">",
                        "</form>",
                        "<p><a href=\"/sonraki\">Sonraki Sayfa</a></p>",
                        "</body></html>"
                    );
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n{html}"
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
            }
        });

        let url = format!("http://127.0.0.1:{port}/index.html");
        let mut state = BrowserState::new(&url, 900);

        // 1. Favicon tespiti & rozetli sekme etiketi:
        assert!(state.tab_has_favicon(0));
        assert!(state.tab_label(0).starts_with("◈ "));

        // 2. Harici `<link rel="stylesheet">` uygulanmış olmalı (#059669 -> (5, 150, 105)):
        let h1 = state
            .display_list()
            .iter()
            .find(|c| c.text == "Harici CSS Baslik")
            .unwrap();
        assert_eq!((h1.color.r, h1.color.g, h1.color.b), (5, 150, 105));

        // 3. `<svg><path d="...">` rasterleştirilmiş olmalı:
        assert!(
            state
                .display_list()
                .iter()
                .any(|c| c.tag == "svg" && c.image.is_some())
        );

        // 4. Checkbox, Radio & Select etkileşimi ve Form gönderimi:
        let cb = state
            .display_list()
            .iter()
            .find(|c| c.tag == "checkbox")
            .unwrap()
            .clone();
        assert!(!cb.is_checked);
        assert_eq!(
            state.click_at(cb.x as i32 + 10, cb.y as i32 + 10),
            ClickAction::Redraw
        );
        let cb_after = state
            .display_list()
            .iter()
            .find(|c| c.tag == "checkbox")
            .unwrap();
        assert!(cb_after.is_checked);

        let radios: Vec<_> = state
            .display_list()
            .iter()
            .filter(|c| c.tag == "radio")
            .cloned()
            .collect();
        assert_eq!(
            state.click_at(radios[1].x as i32 + 10, radios[1].y as i32 + 10),
            ClickAction::Redraw
        );
        let radios_after: Vec<_> = state
            .display_list()
            .iter()
            .filter(|c| c.tag == "radio")
            .collect();
        assert!(!radios_after[0].is_checked);
        assert!(radios_after[1].is_checked);

        let sel = state
            .display_list()
            .iter()
            .find(|c| c.tag == "select")
            .unwrap()
            .clone();
        let (sel_ord, sel_opts) = state
            .select_menu_at(sel.x as i32 + 12, sel.y as i32 + 10)
            .expect("Select menusu okunmali");
        assert_eq!(sel_opts.len(), 2);
        assert!(sel_opts[0].1);
        state.choose_select_option(sel_ord, 1);

        let submit_btn = state
            .display_list()
            .iter()
            .find(|c| c.is_submit)
            .unwrap()
            .clone();
        let action = state.click_at(submit_btn.x as i32 + 10, submit_btn.y as i32 + 10);
        match action {
            ClickAction::Navigate(target) => {
                assert!(target.contains("onay=evet"), "target: {target}");
                assert!(target.contains("mod=guvenli"), "target: {target}");
                assert!(target.contains("renk=yesil"), "target: {target}");
                assert!(!target.contains("mod=hizli"), "target: {target}");
            }
            other => panic!("Beklenen Navigate, alinan: {other:?}"),
        }

        // 5. Hover link URL önizlemesi & klavye/sayfa kaydırma yardımcıları:
        let link = state
            .display_list()
            .iter()
            .find(|c| c.href.as_deref() == Some("/sonraki"))
            .unwrap()
            .clone();
        assert!(state.update_hover(link.x as i32 + 10, link.y as i32 + 8));
        assert_eq!(
            state.hovered_href(),
            Some(format!("http://127.0.0.1:{port}/sonraki").as_str())
        );
        assert!(state.status_message().contains("Baglanti -> http://127.0.0.1"));

        state.scroll_page(200, false);
        assert!(state.scroll_y() > 0);
        state.scroll_home();
        assert_eq!(state.scroll_y(), 0);
        state.scroll_end(200);
        assert!(state.scroll_y() >= 0);

        // 6. Tekrar yüklemede harici CSS HttpCache (`304 Not Modified`) vurmalı:
        state.reload();
        assert!(
            state.status_message().contains("Cache Hits: 1"),
            "status: {}",
            state.status_message()
        );

        server.join().unwrap();
    }

    #[test]
    fn test_v042_sekme_kapatma_guvenlik_rozeti_fixed_sticky_ve_js_form() {
        let mut state = BrowserState::new("http://anka.local/hosgeldiniz", 860);
        assert_eq!(state.security_badge(), ("⌂ Yerel", "local"));

        state.new_tab("https://example.com");
        state.new_tab("http://example.com");
        assert_eq!(state.tabs.len(), 3);
        assert_eq!(state.security_badge(), ("⚠ HTTP", "insecure"));

        assert!(state.close_tab_at(0));
        assert_eq!(state.tabs.len(), 2);
        assert_eq!(state.active_tab, 1);
        assert!(state.switch_tab(0));
        assert_eq!(state.security_badge(), ("🔒 HTTPS", "safe"));

        // Sabit başlık (`position: fixed`) kaydırmadan sonra da aynı ekranda tıklanabilir kalmalı + canlı JS `.checked`/`.value`:
        let html = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
            "<html><head><title>v042 Test</title><style>",
            ".sabit { position: fixed; top: 0; left: 400px; z-index: 60; background: #0f172a; padding: 6px; }",
            ".sabit a { color: #ffffff; }",
            ".uzun { min-height: 600px; background: #f8fafc; }",
            "</style></head><body>",
            "<div class=\"uzun\"><p id=\"durum\">Bekliyor</p>",
            "<input id=\"kutu\" type=\"checkbox\" checked>",
            "<select id=\"secim\"><option value=\"a\" selected>A</option><option value=\"b\">B</option></select>",
            "<button onclick=\"guncelle()\">Uygula</button>",
            "</div>",
            "<p>Sayfa Sonu</p>",
            "<div class=\"sabit\"><a href=\"http://anka.local/gecmis\">SabitLink</a></div>",
            "<script>",
            "function guncelle() {",
            "  let k = document.getElementById(\"kutu\");",
            "  let s = document.getElementById(\"secim\");",
            "  k.checked = false;",
            "  s.value = \"b\";",
            "  document.getElementById(\"durum\").innerText = k.checked + \"|\" + s.value;",
            "}",
            "</script></body></html>"
        );
        let loaded = state
            .active_mut()
            .worker
            .load_html("http://anka.local/v042-test", html, 860, true);
        state.active_mut().current_url = "http://anka.local/v042-test".to_string();
        state.active_mut().page = loaded;

        state.scroll_by_clamped(260, 200);
        assert!(state.scroll_y() > 0);
        assert!(state.scroll_y() <= state.max_scroll_y(200));

        let fixed_link = state
            .display_list()
            .iter()
            .find(|c| c.text == "SabitLink")
            .unwrap()
            .clone();
        assert!(fixed_link.is_fixed);
        let draw_y = anka_paint::effective_draw_y(&fixed_link, state.scroll_y());
        match state.click_at(fixed_link.x as i32 + 12, draw_y + 8) {
            ClickAction::Navigate(u) => assert_eq!(u, "http://anka.local/gecmis"),
            other => panic!("Sabit link tiklanmaliydi, alinan: {other:?}"),
        }

        // Geri gelince JS buton tıklaması canlı `.checked`/`.value` güncellemeli:
        let loaded2 = state
            .active_mut()
            .worker
            .load_html("http://anka.local/v042-test", html, 860, true);
        state.active_mut().current_url = "http://anka.local/v042-test".to_string();
        state.active_mut().page = loaded2;
        state.scroll_home();
        let js_btn = state
            .display_list()
            .iter()
            .find(|c| c.onclick.is_some())
            .unwrap()
            .clone();
        assert_eq!(
            state.click_at(js_btn.x as i32 + 10, js_btn.y as i32 + 8),
            ClickAction::Redraw
        );
        assert!(
            state
                .display_list()
                .iter()
                .any(|c| c.text.contains("false|b"))
        );
    }

    #[test]
    fn test_v043_sekme_menusu_autocomp_indirme_bildirimi_ve_canli_oninput() {
        let mut state = BrowserState::new("http://anka.local/hosgeldiniz", 860);
        state.new_tab("http://anka.local/gecmis");
        assert_eq!(state.tabs.len(), 2);

        // Sekme cogaltma ve digerlerini kapatma:
        assert!(state.duplicate_tab_at(1));
        assert_eq!(state.tabs.len(), 3);
        assert_eq!(state.active_tab, 2);
        assert!(state.close_other_tabs(1));
        assert_eq!(state.tabs.len(), 1);
        assert_eq!(state.current_url(), "http://anka.local/gecmis");

        // Omnibox tamamlama onerileri (yerlesik + gecmis, aktif sekme haric):
        let sugg = state.omnibox_suggestions("otur", 4);
        assert!(
            sugg.iter()
                .any(|(url, title, _)| url == "http://anka.local/oturum"
                    && title.contains("Oturum"))
        );

        // Indirme bildirimi ve kapatma:
        let tmp_dir = std::env::temp_dir().join("anka-v043-dl-test");
        let _ = std::fs::remove_dir_all(&tmp_dir);
        let _ = std::fs::create_dir_all(&tmp_dir);
        let target_file = tmp_dir.join("ornek.txt");
        let entry = state
            .save_bytes_download_to(
                "ornek.txt",
                "http://anka.local/ornek.txt",
                b"AnkaTest",
                Some(target_file),
            )
            .unwrap();
        assert_eq!(entry.filename, "ornek.txt");
        assert!(
            state
                .download_notice()
                .is_some_and(|n| n.contains("ornek.txt") && n.contains("8 bayt"))
        );
        state.dismiss_download_notice();
        assert!(state.download_notice().is_none());
        let _ = std::fs::remove_dir_all(&tmp_dir);

        // Odakli input yaziminda anlik `oninput` JS calismasi:
        let html = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
            "<html><body>",
            "<input id=\"kutu\" name=\"arama\" type=\"text\" value=\"\" oninput=\"yansit()\">",
            "<p id=\"sonuc\">Bos</p>",
            "<script>function yansit() { document.getElementById(\"sonuc\").innerText = \"Anlik:\" + document.getElementById(\"kutu\").value; }</script>",
            "</body></html>"
        );
        let loaded = state
            .active_mut()
            .worker
            .load_html("http://anka.local/oninput-test", html, 860, true);
        state.active_mut().current_url = "http://anka.local/oninput-test".to_string();
        state.active_mut().page = loaded;

        let inp = state
            .display_list()
            .iter()
            .find(|c| c.input_name.as_deref() == Some("arama"))
            .unwrap()
            .clone();
        assert_eq!(
            state.click_at(inp.x as i32 + 12, inp.y as i32 + 8),
            ClickAction::Redraw
        );
        state.type_char('A');
        state.type_char('B');
        assert!(state.display_list().iter().any(|c| c.text == "Anlik:AB"));
        state.backspace_input();
        assert!(state.display_list().iter().any(|c| c.text == "Anlik:A"));
    }

    #[test]
    fn test_v044_ayarlar_kalici_sekme_tasima_indirme_durumu_ve_form_olaylari() {
        let test_dir = std::env::temp_dir().join("anka-v044-full-test");
        let _ = std::fs::remove_dir_all(&test_dir);
        let _ = std::fs::create_dir_all(&test_dir);
        let settings_file = test_dir.join("settings.tsv");

        // 1. Kalici Ayarlar Paneli (`http://anka.local/ayarlar` -> `settings.tsv`) ve Omnibox Arama:
        let mut state = BrowserState::with_settings_path(
            "http://anka.local/hosgeldiniz",
            900,
            Some(settings_file.clone()),
        );
        state.navigate("http://anka.local/ayarlar", true);
        assert!(
            state
                .display_list()
                .iter()
                .any(|c| c.text.contains("Yerlesik Ayarlar"))
        );

        state.navigate(
            "http://anka.local/ayarlar-kaydet?motor=wikipedia_tr&home_url=https%3A%2F%2Fexample.com&kalkan=0",
            true,
        );
        assert_eq!(state.settings().search_engine, "wikipedia_tr");
        assert_eq!(state.home_url(), "https://example.com");
        assert!(!state.shield_enabled);
        assert!(settings_file.exists());

        assert_eq!(
            state.resolve_omnibox_address("rust programlama"),
            "https://tr.wikipedia.org/w/index.php?search=rust+programlama"
        );
        assert_eq!(
            state.resolve_omnibox_address("example.com"),
            "https://example.com"
        );

        // Yeniden baslatmada ayarlar `settings.tsv` dosyasindan yuklenmeli:
        let mut reloaded = BrowserState::with_settings_path(
            "http://anka.local/hosgeldiniz",
            900,
            Some(settings_file.clone()),
        );
        assert_eq!(reloaded.settings().search_engine, "wikipedia_tr");
        assert_eq!(reloaded.home_url(), "https://example.com");
        assert!(!reloaded.shield_enabled);

        reloaded.update_settings("google", "http://anka.local/gecmis", true);
        assert_eq!(
            reloaded.resolve_omnibox_address("ankara hava"),
            "https://www.google.com/search?q=ankara+hava"
        );
        assert!(reloaded.shield_enabled);

        // `new_tab_home` ayarlanan `home_url` adresini acmali:
        reloaded.new_tab_home();
        assert_eq!(reloaded.current_url(), "http://anka.local/gecmis");

        // 2. Sekme Siralama (`move_tab`) ve aktif sekme indeks takibi:
        reloaded.new_tab("http://anka.local/yer-imleri");
        assert_eq!(reloaded.tabs.len(), 3);
        reloaded.switch_tab(1); // aktif: gecmis
        assert!(reloaded.move_tab(1, 0));
        assert_eq!(reloaded.active_tab, 0);
        assert_eq!(reloaded.tabs[0].current_url, "http://anka.local/gecmis");
        assert!(reloaded.move_tab(2, 0)); // active_tab 0 -> 1 olmali
        assert_eq!(reloaded.active_tab, 1);
        assert_eq!(reloaded.current_url(), "http://anka.local/gecmis");
        assert!(!reloaded.move_tab(0, 9));

        // 3. Indirme Basari ve Hata Durumu Takibi (`DownloadEntry.status`):
        let ok_target = test_dir.join("saat-yanit.txt");
        let ok_dl = reloaded
            .download_url_to_path("http://anka.local/saat", Some(ok_target))
            .unwrap();
        assert_eq!(ok_dl.status, "Tamamlandi");

        let err_res = reloaded.download_url_to_path("http://127.0.0.1:9/yok.zip", None);
        assert!(err_res.is_err());
        assert!(reloaded.downloads[0].status.starts_with("Basarisiz:"));
        reloaded.navigate("http://anka.local/indirilenler", true);
        assert!(
            reloaded
                .display_list()
                .iter()
                .any(|c| c.text.contains("[Tamamlandi]"))
        );
        assert!(
            reloaded
                .display_list()
                .iter()
                .any(|c| c.text.contains("[Basarisiz:"))
        );

        // 4. Canli `<textarea>` yazimi, `onkeydown` ve `onsubmit` (`event.preventDefault()`):
        let form_html = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
            "<html><body>",
            "<form action=\"http://anka.local/gitmemeli\" onsubmit=\"gonder_kontrol()\">",
            "<input id=\"baslik\" name=\"baslik\" type=\"text\" value=\"Ilk\" onkeydown=\"tus_kontrol()\">",
            "<textarea id=\"notum\" name=\"notum\">Eski</textarea>",
            "<button type=\"submit\">Kaydet</button>",
            "</form>",
            "<p id=\"tus_iz\">Tus:Yok</p>",
            "<p id=\"sonuc\">Bos</p>",
            "<script>",
            "function tus_kontrol() { document.getElementById(\"tus_iz\").innerText = \"Tus:\" + event.key; }",
            "function gonder_kontrol() { event.preventDefault(); document.getElementById(\"sonuc\").innerText = document.getElementById(\"baslik\").value + \"|\" + document.getElementById(\"notum\").value; }",
            "</script>",
            "</body></html>"
        );
        let snap = reloaded.active_mut().worker.load_html(
            "http://anka.local/v044-form",
            form_html,
            900,
            true,
        );
        reloaded.active_mut().current_url = "http://anka.local/v044-form".to_string();
        reloaded.active_mut().page = snap;

        let inp_cmd = reloaded
            .display_list()
            .iter()
            .find(|c| c.input_name.as_deref() == Some("baslik"))
            .unwrap()
            .clone();
        assert_eq!(
            reloaded.click_at(inp_cmd.x as i32 + 10, inp_cmd.y as i32 + 8),
            ClickAction::Redraw
        );
        reloaded.type_char('X');
        assert!(reloaded.display_list().iter().any(|c| c.text == "Tus:X"));

        let ta_cmd = reloaded
            .display_list()
            .iter()
            .find(|c| c.input_name.as_deref() == Some("notum"))
            .unwrap()
            .clone();
        assert_eq!(
            reloaded.click_at(ta_cmd.x as i32 + 10, ta_cmd.y as i32 + 8),
            ClickAction::Redraw
        );
        reloaded.type_char('!');

        let btn_cmd = reloaded
            .display_list()
            .iter()
            .find(|c| c.tag == "button" && c.text == "Kaydet")
            .unwrap()
            .clone();
        assert_eq!(
            reloaded.click_at(btn_cmd.x as i32 + 10, btn_cmd.y as i32 + 8),
            ClickAction::Redraw
        );
        assert_eq!(reloaded.current_url(), "http://anka.local/v044-form");
        assert!(reloaded.display_list().iter().any(|c| c.text == "IlkX|Eski!"));

        // `navigate_omnibox` calismali ve gecmis dosyasi temizlenmeli:
        reloaded.navigate_omnibox("http://anka.local/hosgeldiniz", true);
        assert_eq!(reloaded.current_url(), "http://anka.local/hosgeldiniz");
        let _ = std::fs::remove_dir_all(&test_dir);
    }

    #[test]
    fn test_v045_tema_site_bilgisi_imlec_ok_tuslari_ve_fetch_status() {
        let test_dir = std::env::temp_dir().join("anka-v045-full-test");
        let _ = std::fs::remove_dir_all(&test_dir);
        std::fs::create_dir_all(&test_dir).unwrap();
        let settings_path = test_dir.join("settings.tsv");

        let mut st = BrowserState::with_settings_path(
            "http://anka.local/ayarlar",
            900,
            Some(settings_path.clone()),
        );
        assert!(!st.is_dark_theme());
        assert_eq!(st.tab_favicon_badge(0), "⚙");

        // 1. Koyu tema secimi settings.tsv uzerinde kalici olmali ve varsayilana sifirlanabilmeli:
        st.navigate("http://anka.local/ayarlar-kaydet?tema=dark", true);
        assert!(st.is_dark_theme());
        let st_reloaded = BrowserState::with_settings_path(
            "http://anka.local/hosgeldiniz",
            900,
            Some(settings_path.clone()),
        );
        assert!(st_reloaded.is_dark_theme());
        assert_eq!(st_reloaded.tab_favicon_badge(0), "⌂");
        assert!(st_reloaded.site_info_summary().contains("Tema: Koyu"));
        assert!(st_reloaded.display_list().iter().any(|c| {
            c.text.contains("Telek v0.7.0 (HTTP 200)")
        }));

        st.navigate("http://anka.local/ayarlar-sifirla", true);
        assert!(!st.is_dark_theme());

        // 2. Site bilgi ozeti cubugu acilip kapanmali ve sayfa degisince kapanmali:
        assert!(!st.is_site_info_open());
        assert!(st.toggle_site_info());
        assert!(st.site_info_summary().contains("Anka Dahili / Yerel Sayfa"));
        assert!(st.site_info_summary().contains("Tema: Acik"));
        st.close_site_info();
        assert!(!st.is_site_info_open());
        st.toggle_site_info();
        st.navigate("http://anka.local/yer-imleri", true);
        assert!(!st.is_site_info_open());
        assert_eq!(st.tab_favicon_badge(0), "★");

        // 3. Metin girisi imlec navigasyonu (Left/Right/Home/End/Delete + UTF-8 carets):
        let edit_html = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
            "<html><body><input id=\"kutu\" name=\"kutu\" type=\"text\" value=\"aç\"></body></html>"
        );
        let snap = st.active_mut().worker.load_html(
            "http://anka.local/v045-cursor",
            edit_html,
            900,
            true,
        );
        st.active_mut().current_url = "http://anka.local/v045-cursor".to_string();
        st.active_mut().page = snap;

        let inp = st
            .display_list()
            .iter()
            .find(|c| c.input_name.as_deref() == Some("kutu"))
            .unwrap()
            .clone();
        assert_eq!(
            st.click_at(inp.x as i32 + 10, inp.y as i32 + 8),
            ClickAction::Redraw
        );
        assert_eq!(st.input_cursor(), 2);
        assert!(st.move_input_cursor_left());
        assert_eq!(st.input_cursor(), 1);
        assert!(st.type_char('ğ'));
        assert_eq!(st.input_value("kutu"), Some("ağç"));
        assert_eq!(st.input_cursor(), 2);
        assert!(st.move_input_cursor_right());
        assert_eq!(st.input_cursor(), 3);
        assert_eq!(
            BrowserState::format_focused_with_caret("ağç", 2),
            "ağ|ç"
        );
        assert!(st.move_input_cursor_home());
        assert_eq!(st.input_cursor(), 0);
        assert!(st.delete_input_char());
        assert_eq!(st.input_value("kutu"), Some("ğç"));
        assert!(st.move_input_cursor_end());
        assert!(st.backspace_input());
        assert_eq!(st.input_value("kutu"), Some("ğ"));

        let _ = std::fs::remove_dir_all(&test_dir);
    }

    #[test]
    fn test_v046_pano_secim_scroll_wheel_rozet_ve_post_fetch_yankila() {
        let mut st = BrowserState::new("http://anka.local/hosgeldiniz", 900);

        // 1. Sayfa yukleme rozeti (`page_load_badge`): asenkron saat zamanlayicisi bitince "ok", onceden "busy", 304 ve HTTP hata
        assert_eq!(st.page_load_badge(), ("⟳ Isleniyor".to_string(), "busy"));
        st.tick_async(500);
        assert_eq!(st.page_load_badge(), ("✓ 200".to_string(), "ok"));
        st.navigate("http://anka.local/onbellek", true);
        st.navigate("http://anka.local/onbellek", true);
        let (cache_lbl, cache_kind) = st.page_load_badge();
        assert_eq!(cache_kind, "cache", "ikinci istek 304 cache donmeli: {cache_lbl}");
        st.active_mut().page.status_code = 404;
        assert_eq!(st.page_load_badge(), ("! HTTP 404".to_string(), "err"));
        st.active_mut().page.has_pending_async = true;
        assert_eq!(st.page_load_badge(), ("⟳ Isleniyor".to_string(), "busy"));
        st.active_mut().page.has_pending_async = false;

        // 2. <input> tumunu sec + kes/kopyala/yapistir + sifre alani kopyalama korumasi:
        let form_html = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
            "<html><body>",
            "<input id=\"kullanici_adi\" name=\"kullanici_adi\" type=\"text\" value=\"Selam\">",
            "<input id=\"parola\" name=\"parola\" type=\"password\" value=\"gizli\">",
            "<div id=\"ic\" style=\"overflow-y: auto; max-height: 54px; width: 220px;\">",
            "  <p style=\"height: 22px;\">Satir1</p><p style=\"height: 22px;\">Satir2</p>",
            "  <p style=\"height: 22px;\">Satir3</p><p style=\"height: 22px;\">Satir4</p>",
            "  <p style=\"height: 22px;\">Satir5</p>",
            "</div>",
            "<p id=\"yanki_out\"></p>",
            "<script>",
            "fetch(\"http://anka.local/api-yankila\", {",
            "  method: \"POST\",",
            "  headers: { \"Content-Type\": \"application/json\" },",
            "  body: \"merhaba=46\"",
            "}).then(function(r) {",
            "  let v = r.json();",
            "  document.getElementById(\"yanki_out\").innerText = r.status + \"|\" + v.method + \"|\" + v.body;",
            "});",
            "</script>",
            "</body></html>"
        );
        let snap = st.active_mut().worker.load_html(
            "http://anka.local/v046-test",
            form_html,
            900,
            true,
        );
        st.active_mut().current_url = "http://anka.local/v046-test".to_string();
        st.active_mut().page = snap;

        let _ = st.tick_async(100);
        assert!(
            st.display_list()
                .iter()
                .any(|c| c.text == "200|POST|merhaba=46"),
            "POST fetch yankisi gorunmeli: {:?}",
            st.display_list().iter().map(|c| &c.text).collect::<Vec<_>>()
        );

        let ad_box = st
            .display_list()
            .iter()
            .find(|c| c.input_name.as_deref() == Some("kullanici_adi"))
            .unwrap()
            .clone();
        assert_eq!(
            st.click_at(ad_box.x as i32 + 8, ad_box.y as i32 + 6),
            ClickAction::Redraw
        );
        assert!(st.select_all_input());
        assert!(st.is_input_all_selected());
        assert_eq!(st.copy_focused_input().as_deref(), Some("Selam"));
        assert_eq!(st.cut_focused_input().as_deref(), Some("Selam"));
        assert_eq!(st.input_value("kullanici_adi"), Some(""));
        assert!(st.paste_into_focused_input("Anka\nWeb"));
        assert_eq!(st.input_value("kullanici_adi"), Some("Anka Web"));
        assert!(st.select_all_input());
        assert!(st.type_char('X'));
        assert_eq!(st.input_value("kullanici_adi"), Some("X"));

        let pass_box = st
            .display_list()
            .iter()
            .find(|c| c.input_name.as_deref() == Some("parola"))
            .unwrap()
            .clone();
        assert_eq!(
            st.click_at(pass_box.x as i32 + 8, pass_box.y as i32 + 6),
            ClickAction::Redraw
        );
        assert_eq!(st.copy_focused_input(), None, "parola panoya kopyalanmamali");
        assert_eq!(st.cut_focused_input(), None, "parola kesilmemeli");

        // 3. Fare tekerlegi ile overflow-y: auto ic kapsayiciyi dis sayfayi kaydirmadan kaydirma:
        let sbox = st
            .display_list()
            .iter()
            .find(|c| c.scroll_max_y > 0)
            .expect("ic scroll kapsayici bulunmali")
            .clone();
        assert_eq!(sbox.scroll_offset_y, 0);
        assert_eq!(st.scroll_y(), 0);
        assert!(st.scroll_wheel_at(sbox.x as i32 + 12, sbox.y as i32 + 12, 120, 600));
        assert_eq!(st.scroll_y(), 0, "ic kapsayici kayarken dis sayfa sabit kalmali");
        let after_sbox = st
            .display_list()
            .iter()
            .find(|c| c.scroll_key == sbox.scroll_key)
            .unwrap();
        assert!(after_sbox.scroll_offset_y > 0);
        assert!(st.display_list().iter().any(|c| c.text == "Satir5"));

        assert!(st.scroll_wheel_at(after_sbox.x as i32 + 12, after_sbox.y as i32 + 12, -200, 600));
        let back_sbox = st
            .display_list()
            .iter()
            .find(|c| c.scroll_key == sbox.scroll_key)
            .unwrap();
        assert_eq!(back_sbox.scroll_offset_y, 0);
    }

    #[test]
    fn test_v047_sabit_sekme_suruklenebilir_scrollbar_kismi_secim_ve_filtreler() {
        let mut st = BrowserState::with_bookmarks_path("http://anka.local/hosgeldiniz", 900, None);
        st.new_tab("http://anka.local/ayarlar");
        st.new_tab("http://anka.local/not");
        assert_eq!(st.tabs.len(), 3);

        // 1. Sabit sekme (Pinned tab): sol gruba tasinir, rozet gosterir, kapatmaya karsi korunur:
        assert!(st.toggle_pin_tab(2));
        assert_eq!(st.active_tab, 0);
        assert!(st.is_tab_pinned(0));
        assert!(st.tab_label(0).starts_with("📌 "));
        assert!(!st.close_tab_at(0), "sabit sekme kapatilamamali");
        assert!(st.close_other_tabs(1));
        assert_eq!(st.tabs.len(), 2, "close_other_tabs sabit sekmeyi korumali");
        assert!(st.is_tab_pinned(0));
        assert!(st.toggle_pin_tab(0));
        assert!(!st.is_tab_pinned(0));

        // 2. Kismi metin secimi (Shift+Ok/Home/End + fare surukle) & aralik pano islemleri:
        let page_html = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
            "<html><body>",
            "<input id=\"isim_alani\" name=\"isim_alani\" type=\"text\" value=\"Merhaba\">",
            "<div id=\"kaydir\" style=\"overflow-y: auto; max-height: 54px; width: 240px;\">",
            "  <p style=\"height: 22px;\">Oge1</p><p style=\"height: 22px;\">Oge2</p>",
            "  <p style=\"height: 22px;\">Oge3</p><p style=\"height: 22px;\">Oge4</p>",
            "  <p style=\"height: 22px;\">Oge5</p>",
            "</div>",
            "<script>",
            "console.error(\"KritikTestHata\");",
            "console.warn(\"MinikTestUyari\");",
            "</script>",
            "</body></html>"
        );
        let snap = st
            .active_mut()
            .worker
            .load_html("http://anka.local/v047-test", page_html, 900, true);
        st.active_mut().current_url = "http://anka.local/v047-test".to_string();
        st.active_mut().page = snap;

        let ad_box = st
            .display_list()
            .iter()
            .find(|c| c.input_name.as_deref() == Some("isim_alani"))
            .unwrap()
            .clone();
        assert_eq!(
            st.click_at(ad_box.x as i32 + 100, ad_box.y as i32 + 6),
            ClickAction::Redraw
        );
        assert!(st.extend_input_selection_left());
        assert!(st.extend_input_selection_left());
        assert_eq!(st.input_selection_range(), Some((5, 7)));
        assert_eq!(st.copy_focused_input().as_deref(), Some("ba"));
        assert_eq!(st.cut_focused_input().as_deref(), Some("ba"));
        assert_eq!(st.input_value("isim_alani"), Some("Merha"));
        assert!(st.extend_input_selection_home());
        assert_eq!(st.input_selection_range(), Some((0, 5)));
        assert!(st.paste_into_focused_input("Selam"));
        assert_eq!(st.input_value("isim_alani"), Some("Selam"));

        assert_eq!(
            st.click_at(ad_box.x as i32 + 40, ad_box.y as i32 + 6),
            ClickAction::Redraw
        );
        assert!(st.drag_input_mouse_to(ad_box.x as i32 + 8));
        assert!(st.input_selection_range().is_some());
        assert!(st.end_input_mouse_drag());

        // 3. Suruklenebilir ic kaydirma cubugu (`overflow-y: auto` scrollbar thumb drag):
        let sbox = st
            .display_list()
            .iter()
            .find(|c| c.scroll_max_y > 0)
            .unwrap()
            .clone();
        let track_x = sbox.x as i32 + 4 + sbox.width as i32 - 3;
        let thumb_y = sbox.y as i32 + 6;
        assert!(st.try_start_scrollbar_drag(track_x, thumb_y));
        assert!(st.is_dragging_scrollbar());
        assert!(st.drag_scrollbar_to(thumb_y + 38));
        let moved = st
            .display_list()
            .iter()
            .find(|c| c.scroll_key == sbox.scroll_key)
            .unwrap();
        assert!(moved.scroll_offset_y > 0);
        assert!(st.end_scrollbar_drag());
        assert!(!st.is_dragging_scrollbar());

        // 4. DevTools [Hata] ve [Uyari] renklendirmesi:
        st.navigate("http://anka.local/gelistirici", true);
        assert!(st.display_list().iter().any(|c| {
            c.text.contains("[Hata] KritikTestHata") && c.color.r >= 170
        }));
        assert!(st.display_list().iter().any(|c| {
            c.text.contains("[Uyari] MinikTestUyari") && c.color.r >= 170
        }));

        // 5. Yer Imleri ve Indirilenler hizli arama filtreleri:
        st.navigate("http://anka.local/ayarlar", true);
        if !st.is_current_bookmarked() {
            st.toggle_bookmark();
        }
        st.navigate("http://anka.local/yer-imleri?q=ayar&tur=yerel", true);
        assert!(
            st.display_list()
                .iter()
                .any(|c| c.text.contains("http://anka.local/ayarlar"))
        );
        assert!(
            st.display_list()
                .iter()
                .any(|c| c.text.contains("Dahili (anka.local)"))
        );
        st.navigate("http://anka.local/yer-imleri?q=olmayankayit&tur=web", true);
        assert!(
            st.display_list()
                .iter()
                .any(|c| c.text.contains("Secilen filtreyle eslesen yer imi bulunamadi."))
        );
        st.navigate("http://anka.local/indirilenler?q=olmayan&durum=err", true);
        assert!(
            st.display_list()
                .iter()
                .any(|c| c.text.contains("Secilen filtreyle eslesen indirme kaydi bulunamadi."))
        );
    }

    #[test]
    fn test_v047_asenkron_yukleme_sembolu_ve_yerel_adres_normalizasyonu() {
        use std::io::{Read, Write};
        use std::net::{Shutdown, TcpListener};
        use std::time::Duration;

        assert_eq!(normalize_address("anka.local/ayarlar"), "http://anka.local/ayarlar");
        assert_eq!(normalize_address("localhost:8080/api"), "http://localhost:8080/api");
        assert_eq!(normalize_address("127.0.0.1:3000"), "http://127.0.0.1:3000");
        assert_eq!(normalize_address("example.com"), "https://example.com");

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (gate_tx, gate_rx) = mpsc::channel::<()>();
        let server = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf);
                let _ = gate_rx.recv_timeout(Duration::from_secs(3));
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n\
                      <html><head><title>CanliTest</title></head><body><p>YuklendiTamam</p></body></html>",
                );
                let _ = stream.flush();
                let _ = stream.shutdown(Shutdown::Write);
            }
        });

        let mut st = BrowserState::with_bookmarks_path("http://anka.local/hosgeldiniz", 900, None);
        let raw_input = format!("127.0.0.1:{port}/deneme");
        let resolved = st.resolve_omnibox_address(&raw_input);
        assert_eq!(resolved, format!("http://127.0.0.1:{port}/deneme"));

        assert!(st.start_navigate_async(&resolved, None, true));
        assert!(st.is_loading());
        assert_eq!(st.display_url(), resolved);
        assert_eq!(st.reload_button_label(), "✕");
        assert_eq!(st.page_load_badge(), ("⟳ Yukleniyor".to_string(), "busy"));
        assert!(st.tab_label(0).contains("Yukleniyor"));
        assert!(st.status_message().contains("Baglaniyor: http://127.0.0.1:"));

        // Timer tikinde yuklenme animasyonu ilerlemeli:
        assert!(st.tick_async(100));
        assert!(st.loading_tick() >= 1);
        assert_eq!(st.page_load_badge(), ("↻ Yukleniyor.".to_string(), "busy"));

        // Sunucu yaniti serbest birakilinca sayfa arka plandan oturur:
        gate_tx.send(()).unwrap();
        for _ in 0..40 {
            let _ = st.tick_async(100);
            if !st.is_loading() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = server.join();

        assert!(!st.is_loading());
        assert_eq!(st.reload_button_label(), "↻");
        assert_eq!(st.page_load_badge(), ("✓ 200".to_string(), "ok"));
        assert_eq!(st.current_url(), resolved);
        assert!(st.display_list().iter().any(|c| c.text == "YuklendiTamam"));

        // Yuklemeyi durdurma (`stop_loading`):
        let slow2 = TcpListener::bind("127.0.0.1:0").unwrap();
        let port2 = slow2.local_addr().unwrap().port();
        let target2 = format!("http://127.0.0.1:{port2}/iptal");
        assert!(st.start_navigate_async(&target2, None, true));
        assert!(st.is_loading());
        assert!(st.stop_loading());
        assert!(!st.is_loading());
        assert_eq!(st.reload_button_label(), "↻");
    }

    #[test]
    fn test_v048_input_yatay_kaydirma_penceresi() {
        let uzun = "abcdefghijklmnopqrstuvwxyz0123456789";
        // Kutu 80px, font 14px (char_w=7 -> cap=11, keep=10)
        let (win0, off0, cur0) = BrowserState::format_focused_window_with_caret(uzun, 0, 80, 14);
        assert_eq!(off0, 0);
        assert_eq!(cur0, 0);
        assert!(win0.starts_with("abcdefghijk"));

        // Imlec sona (36) gittiginde metin saga kaymali ve imlec pencere icinde kalmali:
        let (win_end, off_end, cur_end) =
            BrowserState::format_focused_window_with_caret(uzun, uzun.len(), 80, 14);
        assert!(off_end > 20);
        assert_eq!(cur_end, win_end.chars().count());
        assert!(win_end.ends_with("6789"));

        // Geriye dogru sola gelince pencere tekrar baslangica dogru kaymali:
        let (win_mid, off_mid, cur_mid) =
            BrowserState::format_focused_window_with_caret(uzun, 12, 80, 14);
        assert!(off_mid > 0 && off_mid < off_end);
        assert!(cur_mid <= win_mid.chars().count());
    }

    #[test]
    fn test_v048_oturum_kurtarma_arama_kisayolu_ve_indirme_duraklat_surdur() {
        let dir = std::env::temp_dir().join("anka-v048-chrome-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let session_path = dir.join("session.tsv");
        let dl_tsv = dir.join("downloads.tsv");
        let dl_dir = dir.join("downloads");

        // 1. Oturum kurtarma (`session.tsv`): acik sekmeler, pinned, zoom ve aktif sekme geri yuklenmeli:
        {
            let mut st = BrowserState::with_session_path(
                "http://anka.local/hosgeldiniz",
                900,
                Some(session_path.clone()),
                false,
            );
            st.new_tab("http://anka.local/ayarlar");
            st.new_tab("http://anka.local/not");
            assert!(st.toggle_pin_tab(1)); // ayarlar en sola pinned (indeks 0) olur
            assert_eq!(st.tabs.len(), 3);
            assert!(st.switch_tab(2)); // not sekmesini sec
            assert_eq!(st.zoom_in(), 110);
            st.new_tab("http://anka.local/kalkan");
            assert!(st.close_tab_at(3)); // kalkan kapali sekmeye dussun
        }

        let mut restored = BrowserState::with_session_path(
            "http://anka.local/hosgeldiniz",
            900,
            Some(session_path.clone()),
            true,
        );
        assert_eq!(restored.tabs.len(), 3);
        assert!(restored.is_tab_pinned(0));
        assert_eq!(restored.tabs[0].current_url, "http://anka.local/ayarlar");
        assert_eq!(restored.active_tab, 2);
        assert_eq!(restored.current_url(), "http://anka.local/not");
        assert_eq!(restored.zoom_percent(), 110);
        // Kapali sekme kaydi (`CLOSED`) oturumla kurtarilip Ctrl+Shift+T ile geri acilabilmeli:
        assert!(restored.reopen_closed_tab());
        assert_eq!(restored.current_url(), "http://anka.local/kalkan");

        // 2. Adres cubugu arama motoru secici kisayollari (@wiki, @ddg, @google, ?):
        assert_eq!(
            restored.resolve_omnibox_address("@wiki anka"),
            "https://tr.wikipedia.org/w/index.php?search=anka"
        );
        assert_eq!(
            restored.resolve_omnibox_address("@google rust 2024"),
            "https://www.google.com/search?q=rust+2024"
        );
        assert_eq!(
            restored.resolve_omnibox_address("?anka.local"),
            "https://duckduckgo.com/?q=anka.local"
        );
        let at_sugg = restored.omnibox_suggestions("@w", 5);
        assert!(
            at_sugg
                .iter()
                .any(|(u, _, kind)| u == "http://anka.local/arama-motoru?sec=wikipedia_tr"
                    && *kind == "Motor")
        );
        restored.navigate_omnibox("@wiki", false);
        assert_eq!(restored.settings().search_engine, "wikipedia_tr");

        // 3. Coklu indirme baslatma, duraklatma ve surdurme (`downloads.tsv`):
        use std::io::{Read, Write};
        use std::net::{Shutdown, TcpListener};
        use std::sync::mpsc;
        use std::time::Duration;

        let slow_dl = TcpListener::bind("127.0.0.1:0").unwrap();
        let dl_port = slow_dl.local_addr().unwrap().port();
        let (dl_tx, dl_rx) = mpsc::channel::<()>();
        let srv = std::thread::spawn(move || {
            for body_txt in ["DosyaIcerik-A", "DosyaIcerik-B"] {
                if let Ok((mut s, _)) = slow_dl.accept() {
                    let mut buf = [0u8; 512];
                    let _ = s.read(&mut buf);
                    let _ = dl_rx.recv_timeout(Duration::from_secs(3));
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body_txt.len(),
                        body_txt
                    );
                    let _ = s.write_all(resp.as_bytes());
                    let _ = s.flush();
                    let _ = s.shutdown(Shutdown::Write);
                }
            }
        });

        let mut dl_st = BrowserState::with_full_storage_paths(
            "http://anka.local/hosgeldiniz",
            900,
            None,
            None,
            None,
            Some(dl_tsv),
            Some(dl_dir),
        );
        let idx = dl_st.start_download_async(&format!("http://127.0.0.1:{dl_port}/rapor.txt"), None);
        assert_eq!(idx, 0);
        assert_eq!(dl_st.downloads[0].status, "Indiriliyor");

        // Duraklatilinca `"Duraklatildi"` olmali ve duraklat/surdur UI baglantisi cikmali:
        assert!(dl_st.pause_download(0));
        assert_eq!(dl_st.downloads[0].status, "Duraklatildi");
        let _ = dl_tx.send(()); // bekleyen ilk baglanti boşa gitsin

        dl_st.navigate("http://anka.local/indirilenler?durum=durak", false);
        assert!(
            dl_st
                .display_list()
                .iter()
                .any(|c| c.text == "Surdur" && c.href.as_deref() == Some("http://anka.local/indirilenler-surdur?i=0"))
        );

        // Surdur -> ikinci baglanti serbest birakilip dosya arka plandan tamamlanmali:
        dl_st.navigate("http://anka.local/indirilenler-surdur?i=0", false);
        assert_eq!(dl_st.downloads[0].status, "Indiriliyor");
        let _ = dl_tx.send(());
        for _ in 0..40 {
            if dl_st.tick_async(50) && dl_st.downloads[0].status == "Tamamlandi" {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = srv.join();
        assert_eq!(dl_st.downloads[0].status, "Tamamlandi");
        assert!(dl_st.downloads[0].size_bytes > 0);
        assert!(std::path::Path::new(&dl_st.downloads[0].saved_path).exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_v049_details_summary_tiklama_ile_acilip_kapanir() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf);
                let body = "<html><body><details><summary>Ozet Baslik</summary><p>Gizli Detay Metni</p></details></body></html>";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let url = format!("http://{addr}/");
        let mut st = BrowserState::with_session_path(&url, 900, None, false);
        let _ = srv.join();
        assert!(st
            .display_list()
            .iter()
            .all(|c| c.text != "Gizli Detay Metni"));
        let sum_box = st
            .display_list()
            .iter()
            .find(|c| c.tag == "details_summary")
            .unwrap()
            .clone();
        assert_eq!(
            st.click_at(sum_box.x as i32 + 12, sum_box.y as i32 + 6),
            ClickAction::Redraw
        );
        assert!(st
            .display_list()
            .iter()
            .any(|c| c.text == "Gizli Detay Metni"));

        let sum_box2 = st
            .display_list()
            .iter()
            .find(|c| c.tag == "details_summary")
            .unwrap()
            .clone();
        assert_eq!(
            st.click_at(sum_box2.x as i32 + 12, sum_box2.y as i32 + 6),
            ClickAction::Redraw
        );
        assert!(st
            .display_list()
            .iter()
            .all(|c| c.text != "Gizli Detay Metni"));
    }

    #[test]
    fn test_v049_view_source_renklendirme_ve_sha256_indirme() {
        assert_eq!(
            compute_sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            compute_sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(format_human_bytes(512), "512 B");
        assert_eq!(format_human_bytes(2048), "2.0 KB");

        let dir = std::env::temp_dir().join("anka-v049-sha-vs-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dl_tsv = dir.join("downloads.tsv");
        let dl_dir = dir.join("downloads");
        let saved_target = dir.join("kayit.txt");

        {
            let mut st = BrowserState::with_complete_storage_paths(
                "http://anka.local/hosgeldiniz",
                900,
                None,
                None,
                None,
                Some(dl_tsv.clone()),
                Some(dl_dir.clone()),
                None,
            );
            // 1. view-source renklendirme: .tg (sky #38bdf8 = 56,189,248) ve .st (green #4ade80 = 74,222,128)
            st.navigate("view-source:http://anka.local/hosgeldiniz", true);
            assert!(st
                .display_list()
                .iter()
                .any(|c| c.text.contains("<html>") && c.color.r == 56 && c.color.g == 189 && c.color.b == 248));
            assert!(st
                .display_list()
                .iter()
                .any(|c| c.color.r == 74 && c.color.g == 222 && c.color.b == 128));

            // 2. Indirme + SHA-256 + disk dogrulamasi:
            let entry = st
                .download_url_to_path("http://anka.local/saat", Some(saved_target.clone()))
                .unwrap();
            assert_eq!(entry.sha256_hex.len(), 64);
            let disk_bytes = std::fs::read(&saved_target).unwrap();
            assert_eq!(entry.sha256_hex, compute_sha256_hex(&disk_bytes));

            st.navigate("http://anka.local/indirilenler", false);
            assert!(st
                .display_list()
                .iter()
                .any(|c| c.text.contains("✓ Disk Dogrulandi") && c.text.contains(&entry.sha256_hex)));

            // Diskteki dosyayi degistirince uyari gostermeli:
            std::fs::write(&saved_target, b"degismis-icerik").unwrap();
            st.navigate("http://anka.local/indirilenler", false);
            assert!(st
                .display_list()
                .iter()
                .any(|c| c.text.contains("⚠ Hash Uyusmuyor")));
        }

        // downloads.tsv yeniden yuklendiginde SHA-256 korunmali:
        let raw_dl = std::fs::read_to_string(&dl_tsv).unwrap();
        let parsed = deserialize_downloads(&raw_dl);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].sha256_hex.len(), 64);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_v049_gizli_sekme_yalitimi_ve_js_fetch_catch() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let dir = std::env::temp_dir().join("anka-v049-incognito-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ck_path = dir.join("cookies.tsv");
        let hs_path = dir.join("history.tsv");
        let ls_path = dir.join("local_storage.tsv");
        let sess_path = dir.join("session.tsv");

        let drop_l = TcpListener::bind("127.0.0.1:0").unwrap();
        let dead_port = drop_l.local_addr().unwrap().port();
        drop(drop_l);

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let srv_addr = listener.local_addr().unwrap();
        let srv = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf);
                let body = format!(
                    "<html><head><title>Gizli Test</title></head><body>\
                     <p id=\"cres\">Bekleniyor</p>\
                     <script>\
                     localStorage.setItem(\"gizli_k\", \"gizli_v\");\
                     fetch(\"http://127.0.0.1:{dead_port}/yok\").then(() => \"atma\").catch(e => \"Y:\" + e.message).then(v => {{ document.getElementById(\"cres\").innerText = v; }});\
                     </script></body></html>"
                );
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nSet-Cookie: gizli_cerez=1; Path=/; Max-Age=3600\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let mut st = BrowserState::with_complete_storage_paths(
            "http://anka.local/hosgeldiniz",
            900,
            None,
            Some(ck_path.clone()),
            Some(hs_path.clone()),
            None,
            None,
            Some(ls_path.clone()),
        );
        st.apply_session_file_on_startup(sess_path.clone(), false);
        let normal_history_before = st.history_entries.len();

        let incog_idx = st.new_incognito_tab_home();
        assert_eq!(incog_idx, 1);
        assert!(st.is_incognito());
        assert!(st.tab_label(1).starts_with("🕵"));
        assert!(st.window_title().contains("[Gizli]"));
        assert!(st.status_message().starts_with("[Gizli]"));

        let srv_url = format!("http://{srv_addr}/gizli-sayfa");
        st.navigate(&srv_url, true);
        let _ = srv.join();
        for _ in 0..20 {
            st.tick_async(50);
            if st
                .display_list()
                .iter()
                .any(|c| c.text.starts_with("Y:"))
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        assert!(st.display_list().iter().any(|c| c.text.starts_with("Y:")));

        // Gizli cerez/localStorage yalnizca bellek ici gizli havuzda olmali:
        assert_eq!(st.incognito_cookies.count(), 1);
        assert_eq!(st.cookies.count(), 0);
        let ck_disk = std::fs::read_to_string(&ck_path).unwrap_or_default();
        assert!(!ck_disk.contains("gizli_cerez"));

        let srv_origin = format!("http://{srv_addr}");
        assert!(st.incognito_local_storage.contains_key(&srv_origin));
        assert!(!st.local_storage.contains_key(&srv_origin));
        let ls_disk = std::fs::read_to_string(&ls_path).unwrap_or_default();
        assert!(!ls_disk.contains("gizli_k"));

        // Gecmis ve oturum dosyalarina yazilmamali:
        assert_eq!(st.history_entries.len(), normal_history_before);
        let hs_disk = std::fs::read_to_string(&hs_path).unwrap_or_default();
        assert!(!hs_disk.contains("gizli-sayfa"));
        let sess_disk = std::fs::read_to_string(&sess_path).unwrap_or_default();
        assert!(!sess_disk.contains("gizli-sayfa"));

        // Gizli sekme kapatilinca bellek temizlenmeli ve Ctrl+Shift+T yiginina girmemeli:
        assert!(st.close_tab_at(1));
        assert!(!st.is_incognito());
        assert_eq!(st.incognito_cookies.count(), 0);
        assert!(st.incognito_local_storage.is_empty());
        assert!(!st.reopen_closed_tab());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_v050_okuma_modu_scrollbar_pano_ve_indirme_yonetimi() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let dir = std::env::temp_dir().join(format!(
            "anka_v050_ux_test_{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let dl_dir = dir.join("downloads");
        let _ = std::fs::create_dir_all(&dl_dir);

        // 1. Reader Mode (Okuma Modu), Main Viewport Scrollbar & inspect_rich_at testleri
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let body_paras: String = (1..=16)
            .map(|i| {
                format!(
                    "<p>Makale paragrafi {i}: Anka Tarayici Telek Motoru ile hizli ve temiz web deneyimi sunar.</p>"
                )
            })
            .collect();
        let big_bin = vec![b'A'; 16_384];
        let srv = std::thread::spawn(move || {
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.contains("/dosya.bin") {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\r\n",
                        big_bin.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(&big_bin[..8192]);
                    std::thread::sleep(std::time::Duration::from_millis(60));
                    let _ = stream.write_all(&big_bin[8192..]);
                } else {
                    let html = format!(
                        "<html><head><title>Derin Teknik Makale</title></head><body>\
                         <nav><a href=\"/kisa\">Kisa</a></nav>\
                         <h1>Ana Baslik</h1>{body_paras}\
                         <p><a href=\"/hedef\">Detay Baglantisi</a></p>\
                         </body></html>"
                    );
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{html}",
                        html.len()
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
            }
        });

        let mut st = BrowserState::with_full_storage_paths(
            "http://anka.local/hosgeldiniz",
            900,
            None,
            None,
            None,
            None,
            Some(dl_dir.clone()),
        );

        let article_url = format!("http://127.0.0.1:{port}/makale");
        st.navigate(&article_url, true);

        // Uzun sayfada ana dikey scrollbar geometrisi üretilmeli ve sürüklenebilmeli
        let sb = st.main_scrollbar_geometry(900, 300).unwrap();
        assert!(sb.max_scroll > 0);
        let drag_x = sb.track_x + 2;
        assert!(st.try_start_main_scrollbar_drag(drag_x, 260, 900, 300));
        assert!(st.is_dragging_scrollbar());
        assert!(st.scroll_y() > 0);
        assert!(st.end_scrollbar_drag());
        st.scroll_home();

        // Sağ tık zengin inceleme bağlantı + metin döndürmeli
        let link_cmd = st
            .display_list()
            .iter()
            .find(|c| c.text.contains("Detay Baglantisi"))
            .unwrap()
            .clone();
        let (href_hit, _, txt_hit) = st.inspect_rich_at(
            link_cmd.x as i32 + 12,
            link_cmd.y as i32 + 6,
        );
        assert_eq!(href_hit.as_deref(), Some(format!("http://127.0.0.1:{port}/hedef").as_str()));
        assert!(txt_hit.as_deref().is_some_and(|t| t.contains("Detay")));

        // Okuma Modu açıldığında makale görünümüne geçmeli, kapatılınca orijinal adrese dönmeli
        assert!(!st.is_reader_mode());
        assert!(st.toggle_reader_mode());
        assert!(st.is_reader_mode());
        assert_eq!(st.current_url(), "http://anka.local/okuma-modu");
        assert!(
            st.display_list()
                .iter()
                .any(|c| c.text.contains("Okuma Modu"))
        );
        assert!(
            st.display_list()
                .iter()
                .any(|c| c.text.contains("Makale paragrafi 1"))
        );
        assert!(st.toggle_reader_mode());
        assert!(!st.is_reader_mode());
        assert_eq!(st.current_url(), article_url);

        // 2. İndirme canlı Content-Length ilerlemesi + tekli sil + tamamlananları temizle
        let dl_url = format!("http://127.0.0.1:{port}/dosya.bin");
        st.start_download_async(&dl_url, None);
        st.navigate("http://anka.local/indirilenler", false);
        let mut saw_live_progress = false;
        for _ in 0..30 {
            if st.poll_pending_downloads() {
                if st.downloads[0].status == "Indiriliyor" && st.downloads[0].size_bytes > 0 {
                    st.navigate("http://anka.local/indirilenler", false);
                    if st.display_list().iter().any(|c| c.progress_pct.is_some()) {
                        saw_live_progress = true;
                    }
                }
                if st.downloads[0].status == "Tamamlandi" {
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        assert!(saw_live_progress, "Indirme sirasinda canli ilerleme cubugu gorulmeliydi");
        assert_eq!(st.downloads[0].status, "Tamamlandi");
        assert_eq!(st.downloads[0].size_bytes, 16_384);

        // İkinci örnek kayıt ekleyip duraklatılmış vs tamamlanmış filtreli temizlik testi yap
        st.start_download_async("http://127.0.0.1:1/bekleyen.zip", None);
        assert!(st.pause_download(0));
        assert_eq!(st.downloads.len(), 2); // 0 = Duraklatildi, 1 = Tamamlandi
        st.navigate("http://anka.local/indirilenler-tamamlananlari-temizle", false);
        assert_eq!(st.downloads.len(), 1);
        assert_eq!(st.downloads[0].status, "Duraklatildi");

        st.navigate("http://anka.local/indirilenler-sil?i=0", false);
        assert!(st.downloads.is_empty());

        let _ = srv.join();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_v051_range_indirme_duraklat_ve_kaldigi_yerden_surdur() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::time::Duration;

        let dir = std::env::temp_dir().join(format!(
            "anka-v051-range-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let dl_dir = dir.join("downloads");
        std::fs::create_dir_all(&dl_dir).unwrap();

        let full_payload = b"ANKA-PART1-ANKA-PART2!!"; // 23 bayt
        let split_at = 11usize; // "ANKA-PART1-"
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (phase1_tx, phase1_rx) = mpsc::channel::<()>();

        let srv = std::thread::spawn(move || {
            for step in 0..2 {
                let (mut s, _) = listener.accept().unwrap();
                let mut buf = [0u8; 2048];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                if step == 0 {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        full_payload.len()
                    );
                    let _ = s.write_all(hdr.as_bytes());
                    let _ = s.write_all(&full_payload[..split_at]);
                    let _ = s.flush();
                    let _ = phase1_rx.recv_timeout(Duration::from_secs(3));
                } else {
                    assert!(
                        req.contains("Range: bytes=11-"),
                        "Ikinci istek Range: bytes=11- icermeli, gelen:\n{req}"
                    );
                    let rest = &full_payload[split_at..];
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        split_at,
                        full_payload.len() - 1,
                        full_payload.len(),
                        rest.len()
                    );
                    let _ = s.write_all(hdr.as_bytes());
                    let _ = s.write_all(rest);
                    let _ = s.flush();
                }
            }
        });

        let mut st = BrowserState::with_full_storage_paths(
            "http://anka.local/hosgeldiniz",
            900,
            None,
            None,
            None,
            None,
            Some(dl_dir.clone()),
        );
        let url = format!("http://127.0.0.1:{port}/paket.bin");
        st.start_download_async(&url, None);

        // İlk parça (11 bayt) inene kadar bekle
        let mut got_part1 = false;
        for _ in 0..60 {
            let _ = st.poll_pending_downloads();
            if st.downloads[0].size_bytes >= split_at {
                got_part1 = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(got_part1, "Ilk indirme parcasi inemedi");

        assert!(st.pause_download(0));
        assert_eq!(st.downloads[0].status, "Duraklatildi");
        let part_file = dl_dir.join("paket.bin.part");
        // Arka plan iptal yakalayıp .part dosyasını diske yazana kadar kısa bekle (sunucunun 2. yarıyı göndermeden durması)
        for _ in 0..60 {
            if part_file.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = phase1_tx.send(());
        assert_eq!(std::fs::read(&part_file).unwrap(), &full_payload[..split_at]);

        assert!(st.resume_download_async(0));
        for _ in 0..60 {
            if st.poll_pending_downloads() && st.downloads[0].status == "Tamamlandi" {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(st.downloads[0].status, "Tamamlandi");
        assert_eq!(st.downloads[0].size_bytes, full_payload.len());
        assert!(!part_file.exists(), "Tamamlanan .part dosyasi silinmeli");
        let saved = std::fs::read(dl_dir.join("paket.bin")).unwrap();
        assert_eq!(saved, full_payload);

        let _ = srv.join();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_v051_imlec_yeni_sekme_tab_odak_ve_yer_imleri() {
        let mut state = BrowserState::with_bookmarks_path(
            "http://anka.local/hosgeldiniz",
            900,
            None,
        );

        // 1. Akıllı imleç tespiti (Text / Pointer / Default)
        let search_cmd = state
            .display_list()
            .iter()
            .find(|c| c.input_name.as_deref() == Some("search"))
            .expect("Arama input'u olmali")
            .clone();
        let js_btn = state
            .display_list()
            .iter()
            .find(|c| c.onclick.as_deref() == Some("artir()"))
            .expect("JS artir() butonu olmali")
            .clone();
        let link_cmd = state
            .display_list()
            .iter()
            .find(|c| c.href.as_deref() == Some("http://anka.local/yer-imleri"))
            .expect("Yer imleri baglantisi olmali")
            .clone();

        assert_eq!(
            state.cursor_kind_at(search_cmd.x as i32 + 12, search_cmd.y as i32 + 8),
            CursorKind::Text
        );
        assert_eq!(
            state.cursor_kind_at(js_btn.x as i32 + 8, js_btn.y as i32 + 6),
            CursorKind::Pointer
        );
        assert_eq!(
            state.cursor_kind_at(link_cmd.x as i32 + 8, link_cmd.y as i32 + 6),
            CursorKind::Pointer
        );
        assert_eq!(state.cursor_kind_at(2, 2), CursorKind::Default);

        // 2. Orta tık / Ctrl+Tık yeni sekmede açma + gizli sekme kalıtımı
        assert_eq!(
            state
                .link_url_at(link_cmd.x as i32 + 8, link_cmd.y as i32 + 6)
                .as_deref(),
            Some("http://anka.local/yer-imleri")
        );
        assert!(state.open_link_in_new_tab_at(link_cmd.x as i32 + 8, link_cmd.y as i32 + 6));
        assert_eq!(state.tabs.len(), 2);
        assert_eq!(state.current_url(), "http://anka.local/yer-imleri");
        assert!(!state.is_incognito());

        state.new_incognito_tab("http://anka.local/gizli");
        let gizli_link = state
            .display_list()
            .iter()
            .find(|c| c.href.as_deref() == Some("http://anka.local/hosgeldiniz"))
            .expect("Gizli sekmede Ana Sayfa baglantisi olmali")
            .clone();
        assert!(state.open_link_in_new_tab_at(gizli_link.x as i32 + 8, gizli_link.y as i32 + 6));
        assert!(state.is_incognito());

        // 3. Klavye Tab odak gezintisi ve Enter/Space aktivasyonu
        assert!(state.switch_tab(0));
        let mut saw_search = false;
        let mut activated_btn = false;
        let mut saw_nav = false;
        let total = state.display_list().len().max(1);
        for _ in 0..=total {
            assert!(state.focus_next_interactive(false));
            if state.focused_input() == Some("search") {
                saw_search = true;
            }
            if let Some(idx) = state.focused_nav_cmd() {
                let cmd = state.display_list()[idx].clone();
                if cmd.onclick.as_deref() == Some("artir()") {
                    state.ensure_focused_visible(300);
                    assert_eq!(state.activate_focused_interactive(), ClickAction::Redraw);
                    assert!(
                        state
                            .display_list()
                            .iter()
                            .any(|c| c.text.contains("Tiklama Sayisi: 1"))
                    );
                    activated_btn = true;
                } else if cmd.href.as_deref() == Some("http://anka.local/yer-imleri") {
                    assert_eq!(
                        state.activate_focused_interactive(),
                        ClickAction::Navigate("http://anka.local/yer-imleri".to_string())
                    );
                    saw_nav = true;
                }
            }
            if saw_search && activated_btn && saw_nav {
                break;
            }
        }
        assert!(saw_search && activated_btn && saw_nav);
        assert!(state.blur_focus());
        assert_eq!(state.focused_nav_cmd(), None);
        assert_eq!(state.focused_input(), None);

        // 4. Yer imi klasörleri, geriye uyumlu 2-sütun TSV ve düzenleme/silme yolları
        let parsed = deserialize_bookmarks(
            "Eski Kayit\thttp://anka.local/eski\nYeni Kayit\thttp://anka.local/yeni\tBelgeler\n",
        );
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].folder, "Genel");
        assert_eq!(parsed[1].folder, "Belgeler");

        let bm_path = std::env::temp_dir().join("anka_test_bookmarks_v051.tsv");
        let _ = std::fs::remove_file(&bm_path);
        {
            let mut bm_state = BrowserState::with_bookmarks_path(
                "http://anka.local/hosgeldiniz",
                900,
                Some(bm_path.clone()),
            );
            assert!(bm_state.rename_or_move_bookmark(0, "Anka Vitrin", "Favoriler"));
            bm_state.navigate("http://anka.local/yer-imleri?klasor=Favoriler", true);
            assert!(
                bm_state
                    .display_list()
                    .iter()
                    .any(|c| c.text.contains("Anka Vitrin"))
            );
            assert!(
                bm_state
                    .display_list()
                    .iter()
                    .any(|c| c.text.contains("Favoriler"))
            );

            bm_state.navigate(
                "http://anka.local/yer-imleri-duzenle?i=0&baslik_0=Guncel+Baslik&klasor_0=Arsiv",
                true,
            );
            assert_eq!(bm_state.bookmarks[0].title, "Guncel Baslik");
            assert_eq!(bm_state.bookmarks[0].folder, "Arsiv");
        }
        let mut reopened = BrowserState::with_bookmarks_path(
            "http://anka.local/yer-imleri",
            900,
            Some(bm_path.clone()),
        );
        assert_eq!(reopened.bookmarks[0].title, "Guncel Baslik");
        assert_eq!(reopened.bookmarks[0].folder, "Arsiv");
        let before_len = reopened.bookmarks.len();
        reopened.navigate("http://anka.local/yer-imleri-sil?i=0", true);
        assert_eq!(reopened.bookmarks.len(), before_len - 1);
        let _ = std::fs::remove_file(&bm_path);
    }

    #[test]
    fn test_v052_harici_script_ve_css_import() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv = std::thread::spawn(move || {
            for _ in 0..4 {
                let (mut s, _) = listener.accept().unwrap();
                let mut buf = [0u8; 2048];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let (ct, body) = if first_line.contains(" /theme.css ") {
                    (
                        "text/css",
                        "@import url('/base.css');\n#mesaj { font-size: 20px; }",
                    )
                } else if first_line.contains(" /base.css ") {
                    ("text/css", "#mesaj { color: #dc2626; }")
                } else if first_line.contains(" /app.js ") {
                    (
                        "application/javascript",
                        "document.getElementById('mesaj').innerText = 'Harici JS Calisti';",
                    )
                } else {
                    (
                        "text/html",
                        "<html><head><link rel=\"stylesheet\" href=\"/theme.css\"></head><body><p id=\"mesaj\">Ilk</p><script src=\"/app.js\"></script></body></html>",
                    )
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });

        let state = BrowserState::new(&format!("http://127.0.0.1:{port}/index.html"), 900);
        let msg_cmd = state
            .display_list()
            .iter()
            .find(|c| c.text.contains("Harici JS Calisti"))
            .expect("Harici <script src> DOM guncellemesi olmali");
        assert_eq!(msg_cmd.color.r, 220);
        assert_eq!(msg_cmd.font_size, 20);
        srv.join().unwrap();
    }

    #[test]
    fn test_v052_fragment_atlama_site_kalkan_ve_yer_imi_ice_aktar() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicUsize, Ordering};

        // 1. Sayfa ici #fragment atlama + ilk yuklemede #fragment + JS pushState/scrollIntoView
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let req_count = std::sync::Arc::new(AtomicUsize::new(0));
        let req_count_srv = std::sync::Arc::clone(&req_count);
        let srv = std::thread::spawn(move || {
            for stream in listener.incoming().take(2) {
                let mut s = stream.unwrap();
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf);
                req_count_srv.fetch_add(1, Ordering::SeqCst);
                let body = concat!(
                    "<html><head><title>Anchor Test</title></head><body>",
                    "<h1 id=\"ust\">En Ust</h1>",
                    "<a href=\"#bolum2\">Bolum 2'ye Git</a>",
                    "<button onclick=\"history.pushState({}, '', '/sayfa#js-yol'); document.getElementById('hedef').scrollIntoView();\">JS Kaydir</button>",
                    "<div style=\"height: 600px;\"><p>Ara bosluk 1</p></div>",
                    "<section id=\"bolum2\"><h2>Ikinci Bolum</h2></section>",
                    "<div style=\"height: 600px;\"><p>Ara bosluk 2</p></div>",
                    "<section id=\"hedef\"><h2>JS Hedef</h2></section>",
                    "<div style=\"height: 800px; background-color: #f8fafc;\"><p>Alt bosluk</p></div>",
                    "<p>Sayfa Sonu</p>",
                    "</body></html>"
                );
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });

        let base_page_url = format!("http://127.0.0.1:{port}/sayfa");
        let mut st = BrowserState::new(&base_page_url, 900);
        assert_eq!(st.active().scroll_y, 0);
        assert_eq!(req_count.load(Ordering::SeqCst), 1);

        // Ayni belgede #bolum2 atlamasi ag istegi atmamali:
        assert_eq!(
            st.resolve_target_url("#bolum2").as_deref(),
            Some(format!("{base_page_url}#bolum2").as_str())
        );
        st.navigate("#bolum2", true);
        assert_eq!(req_count.load(Ordering::SeqCst), 1);
        assert_eq!(st.current_url(), format!("{base_page_url}#bolum2"));
        assert!(st.active().scroll_y > 400);

        // Geri #ust baglantisina atlama da yukari donmeli ve ag istegi atmamali:
        st.navigate("#ust", true);
        assert_eq!(req_count.load(Ordering::SeqCst), 1);
        assert!(st.active().scroll_y < 50);

        // JS pushState + scrollIntoView butonu:
        let js_btn = st
            .display_list()
            .iter()
            .find(|c| c.text.contains("JS Kaydir") && c.onclick.is_some())
            .cloned()
            .expect("JS Kaydir butonu bulunmali");
        let draw_y = js_btn.y as i32 - st.active().scroll_y;
        let act = st.click_at(js_btn.x as i32 + 10, draw_y + 5);
        assert_eq!(act, ClickAction::Redraw);
        assert!(st.active().scroll_y > 800);
        assert_eq!(st.current_url(), format!("{base_page_url}#js-yol"));

        // Dogrudan #bolum2 ile acilan adres de otomatik kaydirmali:
        let st_frag = BrowserState::new(&format!("{base_page_url}#bolum2"), 900);
        assert_eq!(req_count.load(Ordering::SeqCst), 2);
        assert!(st_frag.active().scroll_y > 400);
        srv.join().unwrap();

        // 2. Site bazli Anka Kalkan muafiyeti ve disk kaliciligi
        let shield_tmp = std::env::temp_dir().join("anka_test_shield_ex_v052.tsv");
        let _ = std::fs::remove_file(&shield_tmp);
        {
            let mut sh_state = BrowserState::new("http://anka.local/kalkan", 900);
            sh_state.apply_shield_exceptions_file(shield_tmp.clone());
            assert!(sh_state.is_current_site_shield_enabled());
            assert!(sh_state.active().page.shield_blocked >= 5);

            assert!(!sh_state.toggle_site_shield());
            assert!(!sh_state.is_current_site_shield_enabled());
            assert_eq!(sh_state.shield_button_label(), "Kalkan: Site Muaf");
            assert_eq!(sh_state.active().page.shield_blocked, 0);
            assert!(sh_state.effective_shield_for_url("https://example.com"));
            assert!(!sh_state.effective_shield_for_url("http://anka.local/kalkan"));
        }
        {
            let mut reloaded = BrowserState::new("http://anka.local/kalkan", 900);
            reloaded.apply_shield_exceptions_file(shield_tmp.clone());
            assert!(reloaded.is_site_shield_exception("http://anka.local/kalkan"));
            assert!(!reloaded.is_current_site_shield_enabled());
            assert!(reloaded.remove_site_shield_exception("anka.local"));
            assert!(reloaded.effective_shield_for_url("http://anka.local/kalkan"));
        }
        let _ = std::fs::remove_file(&shield_tmp);

        // 3. Netscape bookmarks.html ayrıştırma ve yinelenmeyen kalıcı içe aktarma
        let bm_tmp = std::env::temp_dir().join("anka_test_bm_import_v052.tsv");
        let _ = std::fs::remove_file(&bm_tmp);
        let mut bm_state = BrowserState::with_bookmarks_path(
            "http://anka.local/yer-imleri-ice-aktar",
            900,
            Some(bm_tmp.clone()),
        );
        let before_count = bm_state.bookmarks.len();
        let netscape_html = r#"<!DOCTYPE NETSCAPE-Bookmark-file-1>
        <DL><p>
            <DT><H3 ADD_DATE="1">Gelisme</H3>
            <DL><p>
                <DT><A HREF="https://rust-lang.org">Rust &amp; Sistem</A>
                <DT><A HREF="https://example.com">Yinelenen</A>
                <DT><A HREF="javascript:void(0)">Gecersiz</A>
            </DL><p>
            <DT><A HREF="https://mozilla.org">Mozilla</A>
        </DL><p>"#;
        let added = bm_state.import_bookmarks_html(netscape_html);
        assert_eq!(added, 2);
        assert_eq!(bm_state.bookmarks.len(), before_count + 2);
        let rust_bm = bm_state
            .bookmarks
            .iter()
            .find(|b| b.url == "https://rust-lang.org")
            .unwrap();
        assert_eq!(rust_bm.title, "Rust & Sistem");
        assert_eq!(rust_bm.folder, "Gelisme");
        assert_eq!(bm_state.import_bookmarks_html(netscape_html), 0);
        let _ = std::fs::remove_file(&bm_tmp);
    }

    #[test]
    fn test_v053_dogrudan_fragment_tiklama_ve_indirme_hiz_eta() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicUsize, Ordering};

        // 1. `#v053-vitrin` bağlantısına tıklama `click_at` içinden ağ isteksiz `ClickAction::Redraw` dönmeli:
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let req_count = std::sync::Arc::new(AtomicUsize::new(0));
        let req_srv = std::sync::Arc::clone(&req_count);
        let srv = std::thread::spawn(move || {
            if let Ok((mut s, _)) = listener.accept() {
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf);
                req_srv.fetch_add(1, Ordering::SeqCst);
                let body = concat!(
                    "<html><head><title>Tikla Anchor</title></head><body>",
                    "<a href=\"#hedef-kart\">Hedefe Atla</a>",
                    "<div style=\"height: 750px;\"><p>Bosluk</p></div>",
                    "<section id=\"hedef-kart\"><h2>Varis Bolumu</h2></section>",
                    "<div style=\"height: 950px; background-color: #f8fafc;\"><p>Alt</p></div>",
                    "</body></html>"
                );
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });

        let url = format!("http://127.0.0.1:{port}/uzun");
        let mut st = BrowserState::new(&url, 900);
        assert_eq!(req_count.load(Ordering::SeqCst), 1);
        let anchor_link = st
            .display_list()
            .iter()
            .find(|c| c.href.as_deref() == Some("#hedef-kart"))
            .cloned()
            .expect("#hedef-kart linki bulunmali");

        let act = st.click_at(anchor_link.x as i32 + 12, anchor_link.y as i32 + 6);
        assert_eq!(act, ClickAction::Redraw);
        assert_eq!(req_count.load(Ordering::SeqCst), 1, "ag istegi atilmamali");
        assert!(
            st.active().scroll_y > 500,
            "scroll_y={} content_h={} anchors={:?}",
            st.active().scroll_y,
            st.content_height(),
            st.active().page.anchors
        );
        assert_eq!(st.current_url(), format!("{url}#hedef-kart"));
        assert_eq!(st.active().history, vec![url.clone()]);
        srv.join().unwrap();

        // 2. İndirme hızı ve ETA biçimlendirici doğrulama:
        assert_eq!(format_speed_and_eta(2048, Some(12)), "2.0 KB/sn | ~12sn");
        assert_eq!(
            format_speed_and_eta(2 * 1024 * 1024, Some(95)),
            "2.00 MB/sn | ~1dk 35sn"
        );
        assert_eq!(format_speed_and_eta(512, None), "512 B/sn");
    }

    #[test]
    fn test_v054_csp_enforcement() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::sync::Arc;

        let blocked_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let blocked_port = blocked_listener.local_addr().unwrap().port();
        let blocked_hits = Arc::new(AtomicUsize::new(0));
        let stop_blocked = Arc::new(AtomicBool::new(false));
        let _ = blocked_listener.set_nonblocking(true);
        let bh_srv = Arc::clone(&blocked_hits);
        let sb_srv = Arc::clone(&stop_blocked);
        let blocked_srv = std::thread::spawn(move || {
            while !sb_srv.load(Ordering::SeqCst) {
                if let Ok((mut s, _)) = blocked_listener.accept() {
                    let mut buf = [0u8; 512];
                    let _ = s.read(&mut buf);
                    bh_srv.fetch_add(1, Ordering::SeqCst);
                    let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        });

        let main_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = main_listener.local_addr().unwrap().port();
        let main_hits = Arc::new(AtomicUsize::new(0));
        let mh_srv = Arc::clone(&main_hits);
        let main_srv = std::thread::spawn(move || {
            for stream in main_listener.incoming().take(3) {
                let Ok(mut s) = stream else {
                    continue;
                };
                let mut buf = [0u8; 2048];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                mh_srv.fetch_add(1, Ordering::SeqCst);

                let (ctype, headers_extra, body) = if first_line.starts_with("GET /ok.js") {
                    let js = format!(
                        "document.getElementById('self-out').innerText = 'self-js-ok';\n\
                         fetch('http://127.0.0.1:{blocked_port}/api');\n\
                         fetch('/api').then(function(r) {{\n\
                           document.getElementById('api-out').innerText = 'api:' + r.text();\n\
                         }});\n"
                    );
                    ("application/javascript", "", js)
                } else if first_line.starts_with("GET /api") {
                    ("text/plain", "", "csp-same-origin".to_string())
                } else {
                    let html = format!(
                        "<html><head><title>CSP Test</title></head><body>\
                         <p id=\"inline-out\">inline-intact</p>\
                         <p id=\"self-out\">self-pending</p>\
                         <p id=\"api-out\">api-pending</p>\
                         <script>document.getElementById('inline-out').innerText = 'pwned';</script>\
                         <script src=\"http://127.0.0.1:{blocked_port}/evil.js\"></script>\
                         <script src=\"/ok.js\"></script>\
                         </body></html>"
                    );
                    (
                        "text/html",
                        "Content-Security-Policy: default-src 'self'; script-src 'self'; connect-src 'self'\r\n",
                        html,
                    )
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\n{headers_extra}Content-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });

        let url = format!("http://127.0.0.1:{port}/");
        let mut st = BrowserState::new(&url, 900);
        let _ = st.tick_async(100);

        let texts: Vec<&str> = st.display_list().iter().map(|c| c.text.as_str()).collect();
        assert!(texts.iter().any(|t| t.contains("inline-intact")));
        assert!(!texts.iter().any(|t| t.contains("pwned")));
        assert!(texts.iter().any(|t| t.contains("self-js-ok")));
        assert!(texts.iter().any(|t| t.contains("api:csp-same-origin")));
        assert_eq!(blocked_hits.load(Ordering::SeqCst), 0);
        assert_eq!(main_hits.load(Ordering::SeqCst), 3);

        stop_blocked.store(true, Ordering::SeqCst);
        main_srv.join().unwrap();
        blocked_srv.join().unwrap();
    }

    #[test]
    fn test_v054_yer_imi_cubugu_ve_indirme_klasorde_ac() {
        let base_dir = std::env::temp_dir().join("anka_test_v054_ux");
        let _ = std::fs::remove_dir_all(&base_dir);
        std::fs::create_dir_all(&base_dir).unwrap();
        let settings_path = base_dir.join("settings.tsv");
        let saved_file = base_dir.join("rapor.txt");
        std::fs::write(&saved_file, "test").unwrap();

        let mut st = BrowserState::with_settings_path(
            "http://anka.local/hosgeldiniz",
            900,
            Some(settings_path.clone()),
        );
        assert!(st.is_bookmarks_bar_open());
        assert!(!st.bookmarks_bar_items(8).is_empty());

        // Ctrl+Shift+B toggle durumu settings.tsv uzerine kalici olmali:
        assert!(!st.toggle_bookmarks_bar());
        assert!(!st.is_bookmarks_bar_open());

        let reopened = BrowserState::with_settings_path(
            "http://anka.local/hosgeldiniz",
            900,
            Some(settings_path.clone()),
        );
        assert!(!reopened.is_bookmarks_bar_open());

        // Indirme yoneticisinde Klasorde Ac dugmesi ve rotasi calismali:
        st.save_bytes_download_to(
            "rapor.txt",
            "https://example.com/rapor.txt",
            b"test",
            Some(saved_file.clone()),
        )
        .expect("ornek indirme kaydedilebilmeli");
        st.navigate("http://anka.local/indirilenler", false);
        assert!(st.display_list().iter().any(|c| {
            c.text == "Klasorde Ac"
                && c.href.as_deref() == Some("http://anka.local/indirilenler-klasor?i=0")
        }));
        st.navigate("http://anka.local/indirilenler-klasor?i=0", false);
        assert!(
            st.display_list()
                .iter()
                .any(|c| c.text.contains("Klasor acildi:"))
        );
        assert_eq!(st.resolve_download_folder_target(0), Some(base_dir.clone()));

        let _ = std::fs::remove_dir_all(&base_dir);
    }

    #[test]
    fn test_v055_hsts_meta_csp_ag_tanisi_ve_gorsel_lru_onbellek() {
        use std::net::TcpListener;

        let base_dir = std::env::temp_dir().join(format!(
            "anka_v055_net_test_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&base_dir);
        let hsts_path = base_dir.join("hsts.tsv");

        // 1. HSTS kaydi & otomatik http -> https yukseltme:
        let mut st = BrowserState::new("http://anka.local/hosgeldiniz", 900);
        st.apply_hsts_file(hsts_path.clone());
        let https_site = Url::parse("https://secure.example.com/anasayfa").unwrap();
        assert!(
            st.hsts
                .record_header(&https_site, "max-age=7200; includeSubDomains")
        );
        assert_eq!(
            st.hsts.upgrade_url("http://app.secure.example.com/panel?x=1"),
            "https://app.secure.example.com/panel?x=1"
        );
        let mut st_reopened = BrowserState::new("http://anka.local/hosgeldiniz", 900);
        st_reopened.apply_hsts_file(hsts_path.clone());
        assert!(st_reopened.hsts.is_hsts_host("app.secure.example.com"));

        // 2. <meta http-equiv="Content-Security-Policy"> inline JS ve img engeli:
        let meta_http = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
            "<html><head><title>Meta CSP</title>",
            "<meta http-equiv=\"Content-Security-Policy\" content=\"script-src 'none'; img-src 'none'\">",
            "</head><body>",
            "<p id=\"out\">baslangic</p>",
            "<img src=\"data:image/svg+xml;utf8,%3Csvg%3E%3C/svg%3E\" alt=\"Engelli\" width=\"24\" height=\"24\">",
            "<script>document.getElementById(\"out\").innerText = \"degisti\";</script>",
            "</body></html>"
        );
        let page = crate::html_motoru_calistir("https://example.com/meta", meta_http, 860);
        assert!(
            page.display_list.iter().any(|c| c.text == "baslangic")
                && !page.display_list.iter().any(|c| c.text == "degisti")
        );
        assert!(
            page.image_cache.is_empty(),
            "meta img-src 'none' data URI gorselini engellemeli"
        );

        // 3. Ag baglanti hatasinda tanilayici hata sayfasi + Tekrar Dene baglantisi uretilmeli:
        let probe = TcpListener::bind("127.0.0.1:0").unwrap();
        let closed_port = probe.local_addr().unwrap().port();
        drop(probe);
        let closed_url = format!("http://127.0.0.1:{closed_port}/kapali");
        st.navigate(&closed_url, false);
        assert!(st.active().page.status_message.contains("Baglanti kurulamadi"));
        assert!(
            st.display_list()
                .iter()
                .any(|c| c.text.contains("Sayfa Yuklenemedi"))
        );
        assert!(
            st.display_list()
                .iter()
                .any(|c| c.text == "Yeniden Dene" && c.href.as_deref() == Some(&closed_url))
        );

        // 4. DecodedImageLruCache ayni baytlarda yeniden decode yapmadan hit dondurmeli:
        let svg_bytes = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"12\" height=\"12\"><rect width=\"12\" height=\"12\" fill=\"#2563eb\"/></svg>";
        let h = crate::DecodedImageLruCache::hash_bytes(svg_bytes);
        let img = anka_paint::DecodedImage::decode_bytes(svg_bytes).expect("svg cozulebilmeli");
        let mut lru = crate::DecodedImageLruCache::new(8);
        assert!(lru.get_cached("https://cdn.example/icon.svg", h).is_none());
        lru.insert("https://cdn.example/icon.svg", h, img);
        assert!(lru.get_cached("https://cdn.example/icon.svg", h).is_some());
        assert_eq!(lru.hits, 1);

        let _ = std::fs::remove_dir_all(&base_dir);
    }

    #[test]
    fn test_v055_tab_arama_ve_bing_motoru() {
        let base_dir = std::env::temp_dir().join("anka_test_v055_ux");
        let _ = std::fs::remove_dir_all(&base_dir);
        std::fs::create_dir_all(&base_dir).unwrap();
        let settings_path = base_dir.join("settings.tsv");
        let mut st = BrowserState::with_settings_path(
            "http://anka.local/hosgeldiniz",
            880,
            Some(settings_path),
        );
        // 1. @bing kisayolu ve ayarlar uzerinden Bing arama motoru secimi:
        assert_eq!(
            st.resolve_omnibox_address("@bing anka tarayici"),
            "https://www.bing.com/search?q=anka+tarayici"
        );
        assert_eq!(
            st.resolve_omnibox_address("@b rust"),
            "https://www.bing.com/search?q=rust"
        );
        st.navigate("http://anka.local/ayarlar-kaydet?motor=bing", false);
        assert_eq!(st.settings().search_engine, "bing");
        assert_eq!(
            st.resolve_omnibox_address("hava durumu"),
            "https://www.bing.com/search?q=hava+durumu"
        );
        let hints = st.omnibox_suggestions("@bing", 4);
        assert!(
            hints
                .iter()
                .any(|(u, _, kind)| u == "http://anka.local/arama-motoru?sec=bing" && *kind == "Motor")
        );

        // 2. Acik sekmelerde hizli arama (`search_open_tabs`) ve sekme gecisi:
        st.navigate("http://anka.local/hosgeldiniz", false);
        st.new_tab("http://anka.local/ayarlar");
        st.new_tab("http://anka.local/yer-imleri");
        let _ = st.toggle_pin_tab(1);
        st.new_incognito_tab("http://anka.local/gecmis");
        let all_tabs = st.search_open_tabs("");
        assert_eq!(all_tabs.len(), 4);
        assert!(all_tabs.iter().any(|h| h.pinned && !h.is_active));
        assert!(all_tabs.iter().any(|h| h.incognito && h.url.contains("gecmis")));
        let yerim_hits = st.search_open_tabs("yer-im");
        assert_eq!(yerim_hits.len(), 1);
        assert!(!yerim_hits[0].title.is_empty());
        assert_eq!(yerim_hits[0].url, "http://anka.local/yer-imleri");
        assert!(st.switch_tab(yerim_hits[0].index));
        assert_eq!(st.current_url(), "http://anka.local/yer-imleri");
        let _ = std::fs::remove_dir_all(&base_dir);
    }

    #[test]
    fn test_v060_canvas_websocket_sse_ve_http2_boru_hatti() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        // 1. Canli yerel WebSocket yanki sunucusu (RFC 6455):
        let ws_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ws_port = ws_listener.local_addr().unwrap().port();
        let ws_srv = std::thread::spawn(move || {
            let (mut sock, _) = ws_listener.accept().unwrap();
            let mut req_buf = [0u8; 2048];
            let n = sock.read(&mut req_buf).unwrap();
            let req = String::from_utf8_lossy(&req_buf[..n]);
            let key = req
                .lines()
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.trim()
                        .eq_ignore_ascii_case("sec-websocket-key")
                        .then(|| v.trim().to_string())
                })
                .unwrap();
            let accept = anka_net::websocket::ws_accept_key(&key);
            let resp = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            );
            sock.write_all(resp.as_bytes()).unwrap();
            sock.flush().unwrap();

            let mut hdr = [0u8; 2];
            if sock.read_exact(&mut hdr).is_ok() {
                let len = (hdr[1] & 0x7f) as usize;
                let mut mask = [0u8; 4];
                sock.read_exact(&mut mask).unwrap();
                let mut payload = vec![0u8; len];
                sock.read_exact(&mut payload).unwrap();
                for (i, b) in payload.iter_mut().enumerate() {
                    *b ^= mask[i % 4];
                }
                let text = String::from_utf8_lossy(&payload).into_owned();
                let reply = format!("TCP-WS:{text}");
                let rb = reply.as_bytes();
                let mut frame = vec![0x81u8, rb.len() as u8];
                frame.extend_from_slice(rb);
                sock.write_all(&frame).unwrap();
                sock.flush().unwrap();
            }
            std::thread::sleep(std::time::Duration::from_millis(80));
        });

        // 2. Canli yerel Server-Sent Events (SSE) sunucusu:
        let sse_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let sse_port = sse_listener.local_addr().unwrap().port();
        let sse_srv = std::thread::spawn(move || {
            let (mut sock, _) = sse_listener.accept().unwrap();
            let mut req_buf = [0u8; 1024];
            let _ = sock.read(&mut req_buf);
            sock.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\nid: 7\ndata: canli-sse-verisi\n\n",
            )
            .unwrap();
            sock.flush().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(120));
        });

        // 3. Ana HTTP sayfasi (`deflate` sıkıştırmalı + <canvas> + WebSocket + EventSource + tick ile canvas animasyonu):
        let html_doc = format!(
            concat!(
                "<html><body>",
                "<canvas id=\"cv\" width=\"120\" height=\"40\"></canvas>",
                "<p id=\"ws_msg\">bekliyor</p>",
                "<p id=\"sse_msg\">bekliyor</p>",
                "<script>",
                "var ctx = document.getElementById('cv').getContext('2d');",
                "ctx.fillStyle = '#2563eb'; ctx.fillRect(0, 0, 120, 40);",
                "ctx.fillStyle = '#f59e0b'; ctx.arc(60, 20, 10, 0, 6.283); ctx.fill();",
                "setTimeout(function() {{ ctx.fillStyle = '#10b981'; ctx.fillRect(0, 0, 20, 20); }}, 25);",
                "var ws = new WebSocket('ws://127.0.0.1:{ws_port}/canli');",
                "ws.onopen = function() {{ ws.send('merhaba'); }};",
                "ws.onmessage = function(e) {{ document.getElementById('ws_msg').textContent = e.data; ws.close(); }};",
                "var es = new EventSource('http://127.0.0.1:{sse_port}/akis');",
                "es.onmessage = function(e) {{ document.getElementById('sse_msg').textContent = e.data; es.close(); }};",
                "</script>",
                "</body></html>"
            ),
            ws_port = ws_port,
            sse_port = sse_port,
        );
        let http_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let http_port = http_listener.local_addr().unwrap().port();
        let http_srv = std::thread::spawn(move || {
            let (mut sock, _) = http_listener.accept().unwrap();
            let mut req_buf = [0u8; 1024];
            let _ = sock.read(&mut req_buf);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\r\n{}",
                html_doc.len(),
                html_doc
            );
            sock.write_all(resp.as_bytes()).unwrap();
        });

        let mut st = BrowserState::new("http://anka.local/hosgeldiniz", 860);
        st.navigate(&format!("http://127.0.0.1:{http_port}/"), false);
        // İlk tuval piksel rengini (#2563eb) doğrula:
        let init_img = st
            .display_list()
            .iter()
            .find(|c| c.tag == "canvas")
            .and_then(|c| c.image.as_ref())
            .expect("ilk canvas bitmap olusturulmali");
        assert_eq!(&init_img.rgba[0..4], &[37, 99, 235, 255]);

        // Async ag + zamanlayici olaylari tamamlana kadar tick_async calistir:
        let mut ws_ok = false;
        let mut sse_ok = false;
        let mut canvas_changed = false;
        for _ in 0..35 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            let changed = st.tick_async(30);
            let dl = st.display_list();
            if dl.iter().any(|c| c.text == "TCP-WS:merhaba") {
                ws_ok = true;
            }
            if dl.iter().any(|c| c.text == "canli-sse-verisi") {
                sse_ok = true;
            }
            if let Some(img) = dl.iter().find(|c| c.tag == "canvas").and_then(|c| c.image.as_ref())
                && img.rgba[0..4] == [16, 185, 129, 255]
                && changed
            {
                canvas_changed = true;
            }
            if ws_ok && sse_ok && canvas_changed {
                break;
            }
        }
        assert!(ws_ok, "canli WebSocket yaniti DOM'a yansimali");
        assert!(sse_ok, "canli EventSource yaniti DOM'a yansimali");
        assert!(canvas_changed, "setTimeout ile tuval guncellemesi tick_async'i tetiklemeli");

        let _ = http_srv.join();
        let _ = ws_srv.join();
        let _ = sse_srv.join();

        // 4. CSP `connect-src 'none'` WebSocket baglantisini engellemeli:
        let csp_raw = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n",
            "Content-Security-Policy: connect-src 'none'\r\n\r\n",
            "<html><body><p id=\"c\">durum</p><script>",
            "var blockedWs = new WebSocket('ws://127.0.0.1:1/x');",
            "document.getElementById('c').textContent = 'WS_STATE:' + blockedWs.readyState;",
            "</script></body></html>"
        );
        let csp_page = crate::html_motoru_calistir("http://example.com/csp", csp_raw, 800);
        assert!(
            csp_page
                .display_list
                .iter()
                .any(|c| c.text == "WS_STATE:3")
        );
        assert!(
            csp_page
                .js_runtime
                .logs
                .iter()
                .any(|l| l.contains("CSP connect-src"))
        );
    }

    #[test]
    fn test_v070_yerel_arama_ve_cross_tab_broadcast_ve_medya_tiklama() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let dir = std::env::temp_dir().join("anka_v070_browser_state_test");
        let _ = std::fs::remove_dir_all(&dir);
        let search_path = dir.join("search_index.tsv");

        // Yerel HTTP test sunucusu (iki ayri sayfa + gizli sayfa):
        let srv = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = srv.local_addr().unwrap().port();
        let srv_handle = std::thread::spawn(move || {
            for _ in 0..3 {
                let Ok((mut sock, _)) = srv.accept() else {
                    break;
                };
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                let body = match path {
                    "/alici" => concat!(
                        "<html><head><title>Sekme B</title></head><body>",
                        "<p id=\"bc_msg\">bekliyor</p>",
                        "<script>",
                        "const ch = new BroadcastChannel('paket2');",
                        "ch.onmessage = function(e) { document.getElementById('bc_msg').textContent = 'MESAJ:' + e.data; };",
                        "</script></body></html>"
                    ),
                    "/gonderici" => concat!(
                        "<html><head><title>Sekme A</title></head><body>",
                        "<p>Rust yerel arama dizini icin ozel rehber metni.</p>",
                        "<button id=\"yayin\" onclick=\"new BroadcastChannel('paket2').postMessage('merhaba-sekme')\">Yayinla</button>",
                        "</body></html>"
                    ),
                    _ => concat!(
                        "<html><head><title>Gizli Bolum</title></head><body>",
                        "<p>Gizli gizlikod burada.</p>",
                        "<p id=\"inc_msg\">yok</p>",
                        "<script>",
                        "const ch = new BroadcastChannel('paket2');",
                        "ch.onmessage = function(e) { document.getElementById('inc_msg').textContent = e.data; };",
                        "</script></body></html>"
                    ),
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes());
            }
        });

        let mut st = BrowserState::new("http://anka.local/hosgeldiniz", 860);
        st.apply_search_index_file(search_path.clone());

        // 1) Sekme 0: alici sayfasi, Sekme 1: gizli sekme (izolasyon), Sekme 2: gonderici
        let base = format!("http://127.0.0.1:{port}");
        st.navigate(&format!("{base}/alici"), true);
        st.new_incognito_tab(&format!("{base}/gizli-bolum"));
        st.new_tab(&format!("{base}/gonderici"));
        let gonderici_idx = st.active_tab;

        // BroadcastChannel yayinla butonu -> Sekme 0 almali, gizli Sekme 1 almamali!
        let yayin_btn = st
            .display_list()
            .iter()
            .find(|c| c.text == "Yayinla")
            .unwrap()
            .clone();
        assert_eq!(
            st.click_at((yayin_btn.x + 8) as i32, (yayin_btn.y + 8) as i32),
            ClickAction::Redraw
        );
        assert!(
            st.tabs[0]
                .page
                .display_list
                .iter()
                .any(|c| c.text == "MESAJ:merhaba-sekme")
        );
        assert!(
            st.tabs[1]
                .page
                .display_list
                .iter()
                .any(|c| c.text == "yok")
        );

        // 2) Yerel HTML arama: gizli sekme dizinlenmemis olmali, normal /gonderici bulunmali!
        st.switch_tab(gonderici_idx);
        st.navigate("http://anka.local/ara?q=ozel+rehber", true);
        assert!(
            st.display_list()
                .iter()
                .any(|c| c.text.contains("Sekme A"))
        );
        st.navigate("http://anka.local/ara?q=gizlikod", true);
        assert!(
            !st.display_list()
                .iter()
                .any(|c| c.text.contains("Gizli Bolum"))
        );
        assert!(search_path.exists());

        // 3) `/hosgeldiniz` vitrinindeki `<audio controls>` tiklaninca oynatma/sessiz degismeli:
        st.navigate("http://anka.local/hosgeldiniz", true);
        let au_cmd = st
            .display_list()
            .iter()
            .find(|c| c.media_kind == 1)
            .expect("vitrin audio kontrol kutusu bulunmali")
            .clone();
        assert!(!au_cmd.media_playing);
        assert_eq!(au_cmd.media_duration_ms, 3000);
        assert_eq!(
            st.click_at((au_cmd.x + 10) as i32, (au_cmd.y + 10) as i32),
            ClickAction::Redraw
        );
        let au_after_play = st
            .display_list()
            .iter()
            .find(|c| c.media_kind == 1)
            .unwrap()
            .clone();
        assert!(au_after_play.media_playing);
        // Sağdaki ses dugmesine tikla -> muted acilsin:
        assert_eq!(
            st.click_at(
                (au_after_play.x + au_after_play.width - 10) as i32,
                (au_after_play.y + 10) as i32
            ),
            ClickAction::Redraw
        );
        assert!(
            st.display_list()
                .iter()
                .find(|c| c.media_kind == 1)
                .unwrap()
                .media_muted
        );

        let _ = srv_handle.join();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
