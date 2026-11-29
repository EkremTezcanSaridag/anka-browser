# Anka Browser (`Telek Engine`) — Proje Bağlamı ve Geliştirme Durumu

## Mevcut Sürüm: **`v0.4.0`**

Anka Browser, hiçbir üçüncü parti tarayıcı çekirdeği (Chromium/WebKit/Gecko) veya harici crate bağımlılığı kullanmadan **saf Rust** (`edition = "2024"`) ve sistem düzeyinde dinamik kütüphaneler (`dlopen` GTK3/Cairo/Pango/OpenSSL/gdk-pixbuf Linux'ta; Win32 GDI/WinHTTP/Common Dialogs Windows'ta) ile geliştirilen bağımsız bir tarayıcı motorudur.

### Workspace Mimarisi & Test Sayıları (99 Test — 0 Hata)

- **`anka-url` (`5` test):** WHATWG temel URL ayrıştırıcı (`scheme`, `host`, `port`, `path`, `query`, `fragment`), `file://` yol çözümleme ve göreli URL (`resolve`) desteği.
- **`anka-css` (`4` test):** CSS Tokenizer/Parser, `@media (min-width / max-width)` duyarlı kurallar, yorum ve `@` blokları atlama.
- **`anka-html` (`9` test):** Hata toleranslı HTML5 DOM ayrıştırıcı, HTML entity/boolean öznitelik çözümü, ham `<script>`/`<style>`/`<textarea>`, DOM ekleme/silme (`remove_by_selector`, `query_selector`).
- **`anka-js` (`9` test):** Sıfırdan JavaScript motoru (`Tokenizer` + ifade/deyim değerlendirici): `let`/`const`/`var`, `function`, `if`/`else`, `while`/`for`/`break`/`continue`, `&&`/`||` kısa devre mantık, diziler (`[...]` `.push`/`.pop`/`.join`/`.length`/indis), nesneler (`{...}` / `.prop`), saf Rust `JSON.parse` & `JSON.stringify`, `document.getElementById`/`querySelector`/`createElement`/`appendChild`/`remove`/`addEventListener`, `localStorage`/`sessionStorage`, asenkron `setTimeout` & `fetch().then(...)`.
- **`anka-net` (`15` test):** HTTP/1.1 TCP istemcisi, Windows WinHTTP + Linux `dlopen` OpenSSL HTTPS/TLS 1.3, 301–308 yönlendirme takibi, `chunked` + saf Rust `gzip`/`deflate`, kalıcı `CookieJar` (`cookies.tsv`), **Anka Kalkan** reklam/izleyici engelleyici ve `HttpCache` (`ETag` / `If-None-Match` / `Last-Modified` -> `304 Not Modified`).
- **`anka-paint` (`5` test):** `RgbColor` (`#hex`, `rgb()`, `rgba()`, `var()`), `parse_linear_gradient`, saf Rust BMP & PPM P6 çözücü + Linux `gdk-pixbuf` PNG/JPEG/GIF/WebP, satır içi `<svg>` rasterizasyonu (`<rect>`, `<circle>`, `<line>`, `viewBox`), `z-index` katmanlama ve `opacity` harmanlama.
- **`anka-layout` (`20` birim + `4` gerçek web benchmark testi = `24` test):** **CSS Özgüllük Basamağı (Specificity Cascade)** (`id > class/attr/pseudo > tag`), bileşik seçiciler (`div.card p.summary`), **`box-sizing: border-box` vs `content-box`**, 1/2/3/4 değerli & yönlü `padding`/`margin`/`border-*`, **`margin: 0 auto` yatay ortalama**, varsayılan satır içi (`inline`) akış ve kelime bazlı gerçek satır kaydırma, `inline-block`, karışık sabit+esnek Flexbox sütunları, CSS Grid (`repeat(N, 1fr)`, `px`, `fr`), `position: relative/absolute` + `z-index`, `line-height`, `overflow: hidden`, `opacity`, `@media` yeniden akış, öznitelik seçicileri, `:hover` renk/arka plan kuralları, `font-family` kalıtımı ve `<svg>` düzenleme.
- **`anka-browser` (`28` test):** Çok süreçli sekme izolasyonu (`--renderer-worker` pipe IPC + PID + çökme kurtarma + worker içi `HttpCache`), `BrowserState`, **yenilenen modern tarayıcı arayüzü (GTK3 CSS tema + Win32 `WM_DRAWITEM` düz sekmeler, pill adres çubuğu, kompakt simgeli araç çubuğu, `☰` menüsü ve ortalanmış modern `hosgeldiniz` başlangıç sayfası)**, gerçek web HTML/CSS fixture tam boru hattı testleri, yer imleri, gezinme geçmişi, indirme yöneticisi, canlı `:hover` imleç/renk takibi (`update_hover`), `linear-gradient` & Pango/GDI `font-family` çizimi, `Ctrl+1..5` / `Ctrl+Tab` / `Ctrl+F` / `Ctrl+O` / `Ctrl+S` / `Ctrl+U` / `Ctrl+H` / `Ctrl+J`.

### Kodlama & CI Standartları
- Üçüncü parti crate **yasak** (`Cargo.lock` yok), Linux `-dev` paketi **kurulmaz**.
- Her sürümde sıfır hata ve sıfır uyarı hedefi:
  - `cargo check --workspace --all-targets`
  - `cargo test --workspace`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo run -p anka-browser -- --headless http://anka.local/hosgeldiniz`

---

## Sıradaki Hedef Adayları (`v0.4.1`)
1. **Harici Stil ve Görsel Alt Kaynak Boru Hattı:** `<link rel="stylesheet" href="...">` dış CSS dosyalarını paralel/önbellekli (`HttpCache`) yükleyip sayfa düzenine uygulama + `<table>`/`<tr>`/`<td>` gerçek sütun hizalama.
2. **SVG Yol Çizimi & Zengin Form Denetimleri:** `<svg><path d="..."/></svg>` (temel `M`/`L`/`C`/`Z`), `<select>` açılır seçim penceresi ve `<input type="checkbox">` / `<input type="radio">` etkileşimi.
3. **Erişilebilirlik, Klavye & Akıllı Başlık Kapatma:** Ok tuşlarıyla sayfa kaydırma (`Up`/`Down`/`PageUp`/`PageDown`/`Home`/`End`), sekme ikonu (`favicon` özet rozeti) ve durum çubuğunda hover link hedef URL önizlemesi.
