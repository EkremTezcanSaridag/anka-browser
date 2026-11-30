# Anka Browser (`Telek Engine`) — Proje Bağlamı ve Geliştirme Durumu

## Mevcut Sürüm: **`v0.4.1`**

Anka Browser, hiçbir üçüncü parti tarayıcı çekirdeği (Chromium/WebKit/Gecko) veya harici crate bağımlılığı kullanmadan **saf Rust** (`edition = "2024"`) ve sistem düzeyinde dinamik kütüphaneler (`dlopen` GTK3/Cairo/Pango/OpenSSL/gdk-pixbuf Linux'ta; Win32 GDI/WinHTTP/Common Dialogs Windows'ta) ile geliştirilen bağımsız bir tarayıcı motorudur.

### Workspace Mimarisi & Test Sayıları (104 Test — 0 Hata)

- **`anka-url` (`5` test):** WHATWG temel URL ayrıştırıcı (`scheme`, `host`, `port`, `path`, `query`, `fragment`), `file://` yol çözümleme ve göreli URL (`resolve`) desteği.
- **`anka-css` (`4` test):** CSS Tokenizer/Parser, `@media (min-width / max-width)` duyarlı kurallar, yorum ve `@` blokları atlama.
- **`anka-html` (`10` test):** Hata toleranslı HTML5 DOM ayrıştırıcı, HTML entity/boolean öznitelik çözümü, ham `<script>`/`<style>`/`<textarea>`, DOM ekleme/silme (`remove_by_selector`, `query_selector`, `remove_attribute`), harici `<link rel="stylesheet">` & **`<link rel="icon">` favicon çıkarımı** (`extract_favicon_href`).
- **`anka-js` (`9` test):** Sıfırdan JavaScript motoru (`Tokenizer` + ifade/deyim değerlendirici): `let`/`const`/`var`, `function`, `if`/`else`, `while`/`for`/`break`/`continue`, `&&`/`||` kısa devre mantık, diziler (`[...]` `.push`/`.pop`/`.join`/`.length`/indis), nesneler (`{...}` / `.prop`), saf Rust `JSON.parse` & `JSON.stringify`, `document.getElementById`/`querySelector`/`createElement`/`appendChild`/`remove`/`addEventListener`, `localStorage`/`sessionStorage`, asenkron `setTimeout` & `fetch().then(...)`.
- **`anka-net` (`16` test):** HTTP/1.1 TCP istemcisi, Windows WinHTTP + Linux `dlopen` OpenSSL HTTPS/TLS 1.3, 301–308 yönlendirme takibi, `chunked` + saf Rust `gzip`/`deflate`, kalıcı `CookieJar` (`cookies.tsv`), **Anka Kalkan** reklam/izleyici engelleyici, `HttpCache` (`ETag` / `If-None-Match` / `Last-Modified` -> `304 Not Modified`) ve **`std::thread::scope` tabanlı paralel/önbellekli çoklu kaynak indirme** (`fetch_many_cached`).
- **`anka-paint` (`5` test):** `RgbColor` (`#hex`, `rgb()`, `rgba()`, `var()`), `parse_linear_gradient`, saf Rust BMP & PPM P6 çözücü + Linux `gdk-pixbuf` PNG/JPEG/GIF/WebP, satır içi `<svg>` rasterizasyonu (`<rect>`, `<circle>`, `<line>`, **`<path d="...">`** `M/L/H/V/C/Q/Z` düzleştirme & dolgu/kontur, `viewBox`), `z-index` katmanlama ve `opacity` harmanlama.
- **`anka-layout` (`22` birim + `4` gerçek web benchmark testi = `26` test):** CSS Özgüllük Basamağı (`id > class/attr/pseudo > tag`), bileşik seçiciler, `box-sizing: border-box` vs `content-box`, 1/2/3/4 değerli & yönlü `padding`/`margin`/`border-*`, `margin: 0 auto` ortalama, kelime bazlı satır içi akış + `inline-block`, Flexbox, CSS Grid, **`<table>`/`<thead>`/`<tbody>`/`<tfoot>`/`<th>`/`<td>` birleşik sütun hizalama & `colspan`**, **`<input type="checkbox">`, `<input type="radio">`, `<select>` etkileşimli kontrol kutuları**, `position: relative/absolute` + `z-index`, `line-height`, `overflow: hidden`, `opacity`, `@media` yeniden akış ve `<svg>` (`<path>` dahil) düzenleme.
- **`anka-browser` (`29` test):** Çok süreçli sekme izolasyonu (`--renderer-worker` pipe IPC + PID + çökme kurtarma + worker içi **`HttpCache` paralel harici CSS/görsel ön bellekleme**), **`checkbox`/`radio`/`<select>` canlı DOM mutasyonu + yerel açılır menü (`GtkMenu`/`TrackPopupMenu`) + form gönderimi**, **ok tuşları (`Up`/`Down`/`PageUp`/`PageDown`/`Home`/`End`) sayfa kaydırma**, **durum çubuğunda hover link hedef URL önizlemesi**, **sekme favicon rozeti (`tab_favicon_badge`)**, GTK3 CSS + Win32 `WM_DRAWITEM` Chrome arayüzü, `hosgeldiniz` v0.4.1 başlangıç sayfası ve gerçek web fixture tam boru hattı testleri.

### Kodlama & CI Standartları
- Üçüncü parti crate **yasak**, Linux `-dev` paketi **kurulmaz**.
- Her sürümde sıfır hata ve sıfır uyarı hedefi:
  - `cargo check --workspace --all-targets`
  - `cargo test --workspace`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo run -p anka-browser -- --headless http://anka.local/hosgeldiniz`

---

## Sıradaki Hedef Adayları (`v0.4.2`)
1. **CSS Konumlandırma & Seçici Genişletme:** `position: fixed` / `position: sticky` başlık-menü desteği, `:first-child` / `:last-child` / `:nth-child(...)` ve çoklu `background` / `min-height` kuralları.
2. **SVG Genişletme & Canlı JS Form Bağlantısı:** `<svg>` `<polygon>` / `<polyline>` / `<ellipse>`, `anka-js` üzerinden `element.checked` / `.value` dinamik güncelleme ve sayfa içi hata toleransı.
3. **Sekme Yönetimi & Akıllı Kaydırma:** Her sekme üstünde doğrudan kapatma (`×`) alanı, yumuşak kaydırma/görünür odak halkası ve HTTPS güvenlik rozeti detayı.
