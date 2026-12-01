# Anka Browser (`Telek Engine`) — Proje Bağlamı ve Geliştirme Durumu

## Mevcut Sürüm: **`v0.4.3`**

Anka Browser, hiçbir üçüncü parti tarayıcı çekirdeği (Chromium/WebKit/Gecko) veya harici crate bağımlılığı kullanmadan **saf Rust** (`edition = "2024"`) ve sistem düzeyinde dinamik kütüphaneler (`dlopen` GTK3/Cairo/Pango/OpenSSL/gdk-pixbuf Linux'ta; Win32 GDI/WinHTTP/Common Dialogs Windows'ta) ile geliştirilen bağımsız bir tarayıcı motorudur.

### Workspace Mimarisi & Test Sayıları (114 Test — 0 Hata)

- **`anka-url` (`5` test):** WHATWG temel URL ayrıştırıcı (`scheme`, `host`, `port`, `path`, `query`, `fragment`), `file://` yol çözümleme ve göreli URL (`resolve`) desteği.
- **`anka-css` (`4` test):** CSS Tokenizer/Parser, `@media (min-width / max-width)` duyarlı kurallar, yorum ve `@` blokları atlama.
- **`anka-html` (`11` test):** Hata toleranslı HTML5 DOM ayrıştırıcı, HTML entity/boolean öznitelik çözümü, ham `<script>`/`<style>`/`<textarea>`, DOM ekleme/silme (`remove_by_selector`, `query_selector`, `remove_attribute`), **`innerHTML` güvenli parça ayrıştırma ve seri hale getirme (`set_inner_html`, `get_inner_html`; `<script>` filtrelemeli)**, harici `<link rel="stylesheet">` & `<link rel="icon">` favicon çıkarımı (`extract_favicon_href`).
- **`anka-js` (`11` test):** Sıfırdan JavaScript motoru (`Tokenizer` + ifade/deyim değerlendirici): `let`/`const`/`var`, `function`, `if`/`else`, `while`/`for`/`break`/`continue`, `&&`/`||` kısa devre mantık, diziler (`[...]` `.push`/`.pop`/`.join`/`.length`/indis), nesneler (`{...}` / `.prop`), saf Rust `JSON.parse` & `JSON.stringify`, `document.getElementById`/`querySelector`/`createElement`/`appendChild`/`remove`/`addEventListener("click" | "change" | "input", ...)`, **`classList` (`.add`, `.remove`, `.toggle`, `.contains`, `.length`, `.value`) & `.className`**, **canlı `.innerHTML`**, canlı `.checked` & `<select>`/`.value` senkronizasyonu, `localStorage`/`sessionStorage`, asenkron `setTimeout`/`clearTimeout`/`clearInterval` (`JsTimer.id`) & `fetch().then(...)`.
- **`anka-net` (`16` test):** HTTP/1.1 TCP istemcisi, Windows WinHTTP + Linux `dlopen` OpenSSL HTTPS/TLS 1.3, 301–308 yönlendirme takibi, `chunked` + saf Rust `gzip`/`deflate`, kalıcı `CookieJar` (`cookies.tsv`), Anka Kalkan reklam/izleyici engelleyici, `HttpCache` (`ETag` / `If-None-Match` / `Last-Modified` -> `304 Not Modified`) ve `std::thread::scope` tabanlı paralel/önbellekli çoklu kaynak indirme (`fetch_many_cached`).
- **`anka-paint` (`6` test):** `RgbColor` (`#hex`, `rgb()`, `rgba()`, `var()`), `parse_linear_gradient`, saf Rust BMP & PPM P6 çözücü + Linux `gdk-pixbuf` PNG/JPEG/GIF/WebP, satır içi `<svg>` rasterizasyonu (`<rect>`, `<circle>`, `<ellipse>`, `<line>`, `<polygon>`, `<polyline>`, `<path d="...">` `M/L/H/V/C/Q/Z`), `z-index` katmanlama, **`shadow_layers` / `:focus` renk alanları (`focus_border_color`, `focus_bg_color`)**, `has_oninput`, `effective_draw_y` (`fixed` & `sticky`) ve `opacity` harmanlama.
- **`anka-layout` (`24` birim + `4` gerçek web benchmark testi = `28` test):** CSS Özgüllük Basamağı (`id > class/attr/pseudo > tag`), bileşik seçiciler, **`:not(...)` olumsuzlama & `:focus` / `:focus-visible` sözde sınıfları**, yapısal sözde sınıflar (`:first-child`, `:last-child`, `:nth-child(odd|even|an+b)`), **çok katmanlı `box-shadow` (`shadow_layers`)**, **`display: inline-flex`**, **iç içe karmaşık tablo/grid ve `<input>` genişlik sınırlandırmaları**, `position: fixed` / `position: sticky`, `min-height`, `background:` kısaltması, `box-sizing`, çok yönlü `padding`/`margin`/`border-*`, `margin: 0 auto`, satır içi akış + `inline-block`, Flexbox, CSS Grid, `<table>` sütun hizalama & `colspan`, etkileşimli `<input>`/`<select>`, `overflow: hidden`, `opacity`, `@media` ve `<svg>` düzenleme.
- **`anka-browser` (`33` test):** Çok süreçli sekme izolasyonu (`--renderer-worker` pipe IPC `shadow_layers`/`focus_*`/`has_oninput` taşıması + `INP` canlı `oninput` IPC komutu), `close_tab_at` + **sekme sağ tık bağlam menüsü (`Sekmeyi Cogalt`, `Diger Sekmeleri Kapat`, `Sekmeyi Kapat`)**, **Omnibox geçmiş/yer imi/dahili sayfa otomatik tamamlama önerileri (`omnibox_suggestions`)**, **kapatılabilir indirme bildirimi (`download_notice` / `dismiss_download_notice`)**, HTTPS/Yerel/HTTP güvenlik rozeti, çok katmanlı gölge + CSS `:focus` arka plan/kenarlık çizimi, GTK3 CSS + Win32 `WM_DRAWITEM` / `WM_CONTEXTMENU` arayüzü ve `hosgeldiniz` v0.4.3 başlangıç sayfası.

### Kodlama & CI Standartları
- Üçüncü parti crate **yasak**, Linux `-dev` paketi **kurulmaz**.
- Her sürümde sıfır hata ve sıfır uyarı hedefi:
  - `cargo check --workspace --all-targets`
  - `cargo test --workspace`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo run -p anka-browser -- --headless http://anka.local/hosgeldiniz`

---

## Sıradaki Hedef Adayları (`v0.4.4`)
1. **Gelişmiş CSS & Metin Düzeni:** CSS Custom Properties (`--var`) kapsam/devralma, `text-decoration` (çizgi/kalınlık/renk), `white-space: nowrap | pre`, ve `border-top/right/bottom/left` kısmi kenarlık çizimi.
2. **Etkileşimli DOM & Web Olayları:** DOM düğümlerinde `setAttribute`/`getAttribute`/`removeAttribute`, klavye `keydown`/`keyup` & `submit` JS olayları ve canlı `<textarea>` / çoklu `<form>` alan senkronizasyonu.
3. **Tarayıcı Chrome & Yerleşik Ayarlar:** Kalıcı `http://anka.local/ayarlar` paneli (varsayılan arama motoru, Kalkan ve ana sayfa tercihi), sekme sürükleme/yeniden sıralama ve indirme ilerleme/durum kaydı.
