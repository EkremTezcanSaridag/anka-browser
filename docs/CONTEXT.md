# Anka Browser (`Telek Engine`) — Proje Bağlamı ve Geliştirme Durumu

## Mevcut Sürüm: **`v0.3.8`**

Anka Browser, hiçbir üçüncü parti tarayıcı çekirdeği (Chromium/WebKit/Gecko) veya harici crate bağımlılığı kullanmadan **saf Rust** (`edition = "2024"`) ve sistem düzeyinde dinamik kütüphaneler (`dlopen` GTK3/Cairo/Pango/OpenSSL/gdk-pixbuf Linux'ta; Win32 GDI/WinHTTP/Common Dialogs Windows'ta) ile geliştirilen bağımsız bir tarayıcı motorudur.

### Workspace Mimarisi & Test Sayıları (93 Birim Testi — 0 Hata)

- **`anka-url` (`5` test):** WHATWG temel URL ayrıştırıcı (`scheme`, `host`, `port`, `path`, `query`, `fragment`), `file://` yol çözümleme ve göreli URL (`resolve`) desteği.
- **`anka-css` (`4` test):** CSS Tokenizer/Parser, `@media (min-width / max-width)` duyarlı kurallar, yorum ve `@` blokları atlama.
- **`anka-html` (`9` test):** Hata toleranslı HTML5 DOM ayrıştırıcı, HTML entity/boolean öznitelik çözümü, ham `<script>`/`<style>`/`<textarea>`, DOM ekleme/silme (`remove_by_selector`, `query_selector`).
- **`anka-js` (`9` test):** Sıfırdan JavaScript motoru (`Tokenizer` + ifade/deyim değerlendirici): `let`/`const`/`var`, `function`, `if`/`else`, `while`/`for`/`break`/`continue`, `&&`/`||` kısa devre mantık, diziler (`[...]` `.push`/`.pop`/`.join`/`.length`/indis), nesneler (`{...}` / `.prop`), saf Rust `JSON.parse` & `JSON.stringify`, `document.getElementById`/`querySelector`/`createElement`/`appendChild`/`remove`/`addEventListener`, `localStorage`/`sessionStorage`, asenkron `setTimeout` & `fetch().then(...)`.
- **`anka-net` (`15` test):** HTTP/1.1 TCP istemcisi, Windows WinHTTP + Linux `dlopen` OpenSSL HTTPS/TLS 1.3, 301–308 yönlendirme takibi, `chunked` + saf Rust `gzip`/`deflate`, kalıcı `CookieJar` (`cookies.tsv`), **Anka Kalkan** reklam/izleyici engelleyici ve `HttpCache` (`ETag` / `If-None-Match` / `Last-Modified` -> `304 Not Modified`).
- **`anka-paint` (`5` test):** `RgbColor` (`#hex`, `rgb()`, `rgba()`, `var()`), `parse_linear_gradient`, saf Rust BMP & PPM P6 çözücü + Linux `gdk-pixbuf` PNG/JPEG/GIF/WebP, satır içi `<svg>` rasterizasyonu (`<rect>`, `<circle>`, `<line>`, `viewBox`), `z-index` katmanlama ve `opacity` harmanlama.
- **`anka-layout` (`19` test):** Kutu modeli (`margin`, `padding`, `border`, `border-radius`, `box-shadow`, `overflow: hidden`, `opacity`), Flexbox, CSS Grid (`repeat(N, 1fr)`, `px`, `fr`), `position: relative/absolute` + `z-index`, `line-height`, `@media` yeniden akış, öznitelik seçicileri (`[attr]`, `=`, `^=`, `$=`, `*=`), `:hover` renk/arka plan kuralları, `font-family` kalıtımı ve `<svg>` düzenleme.
- **`anka-browser` (`27` test):** Çok süreçli sekme izolasyonu (`--renderer-worker` pipe IPC + PID + çökme kurtarma + worker içi `HttpCache`), `BrowserState`, yer imleri, gezinme geçmişi, indirme yöneticisi, canlı `:hover` imleç/renk takibi (`update_hover`), `linear-gradient` & Pango/GDI `font-family` çizimi, `Ctrl+1..5` / `Ctrl+Tab` / `Ctrl+F` / `Ctrl+O` / `Ctrl+S` / `Ctrl+U` / `Ctrl+H` / `Ctrl+J`.

### Kodlama & CI Standartları
- Üçüncü parti crate **yasak** (`Cargo.lock` yok), Linux `-dev` paketi **kurulmaz**.
- Her sürümde sıfır hata ve sıfır uyarı hedefi:
  - `cargo check --workspace --all-targets`
  - `cargo test --workspace`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo run -p anka-browser -- --headless http://anka.local/hosgeldiniz`

---

## Sıradaki Hedef Adayları (`v0.3.9`)
1. **CSS Gelişmiş Kutu & SVG Yol Çizimi:** `<svg><path d="..."/></svg>` (temel `M`/`L`/`Z`), `border-width` / yönlü kenarlıklar (`border-top`/`border-bottom`), `display: inline-block`.
2. **Sekme & Web Uyumluluğu:** `<iframe>` temel gömme veya `window.location` / URL yönlendirme API'si, `Content-Type: text/css` yerel disk/harici önbellekleme (`HttpCache`).
3. **Erişilebilirlik & Klavye Gezinimi:** Ok tuşlarıyla sayfa kaydırma (`Up`/`Down`/`PageUp`/`PageDown`/`Home`/`End`), odak halkası ve durum çubuğunda hover link hedef URL önizlemesi.
