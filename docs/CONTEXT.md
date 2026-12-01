# Anka Browser (`Telek Engine`) — Proje Bağlamı ve Geliştirme Durumu

## Mevcut Sürüm: **`v0.4.5`**

Anka Browser, hiçbir üçüncü parti tarayıcı çekirdeği (Chromium/WebKit/Gecko) veya harici crate bağımlılığı kullanmadan **saf Rust** (`edition = "2024"`) ve sistem düzeyinde dinamik kütüphaneler (`dlopen` GTK3/Cairo/Pango/OpenSSL/gdk-pixbuf Linux'ta; Win32 GDI/WinHTTP/Common Dialogs Windows'ta) ile geliştirilen bağımsız bir tarayıcı motorudur.

### Workspace Mimarisi & Test Sayıları (122 Test — 0 Hata)

- **`anka-url` (`5` test):** WHATWG temel URL ayrıştırıcı (`scheme`, `host`, `port`, `path`, `query`, `fragment`), `file://` yol çözümleme ve göreli URL (`resolve`) desteği.
- **`anka-css` (`4` test):** CSS Tokenizer/Parser, `@media (min-width / max-width)` duyarlı kurallar, `:root` & özel özellik bildirimleri (`--*`), yorum ve `@` blokları atlama.
- **`anka-html` (`11` test):** Hata toleranslı HTML5 DOM ayrıştırıcı, HTML entity/boolean öznitelik çözümü, ham `<script>`/`<style>`/`<textarea>`, DOM ekleme/silme (`remove_by_selector`, `query_selector`, `collect_selector_refs` / `data-anka-qsa`, `remove_attribute`), `innerHTML` güvenli parça ayrıştırma ve seri hale getirme (`set_inner_html`, `get_inner_html`; `<script>` filtrelemeli), harici `<link rel="stylesheet">` & `<link rel="icon">` favicon çıkarımı (`extract_favicon_href`).
- **`anka-js` (`13` test):** Sıfırdan JavaScript motoru (`Tokenizer` + ifade/deyim değerlendirici): `let`/`const`/`var`, `function`, `if`/`else`, `while`/`for`/`break`/`continue`, `&&`/`||` kısa devre mantık, diziler (`[...]` `.push`/`.pop`/`.join`/`.forEach`/`.length`/indis), nesneler (`{...}` / `.prop`), saf Rust `JSON.parse` & `JSON.stringify`, `document.getElementById`/`querySelector`/`querySelectorAll` (`ElementRef[]`, `.length`, `arr[i]` mutasyon & `.forEach`), `createElement`/`appendChild`/`remove`/`addEventListener("click" | "change" | "input" | "keydown" | "keyup" | "submit", ...)`, **DOM öznitelik API'si (`getAttribute`, `setAttribute`, `removeAttribute`, `hasAttribute`)**, **`keydown`/`keyup`/`submit` olayları & `event.preventDefault()`**, `<textarea>` `.value`, `classList` & `.className`, canlı `.innerHTML`, `.checked` & `<select>`/`.value`, `localStorage`/`sessionStorage`, asenkron `setTimeout`/`clearTimeout`/`clearInterval` ve **`fetch(...).then(...)` (`status`, `ok`, `statusText`, `body`, `text()`, `json()`)**.
- **`anka-net` (`16` test):** HTTP/1.1 TCP istemcisi, Windows WinHTTP + Linux `dlopen` OpenSSL HTTPS/TLS 1.3, 301–308 yönlendirme takibi, `chunked` + saf Rust `gzip`/`deflate`, kalıcı `CookieJar` (`cookies.tsv`), Anka Kalkan reklam/izleyici engelleyici, `HttpCache` (`ETag` / `If-None-Match` / `Last-Modified` -> `304 Not Modified`) ve `std::thread::scope` tabanlı paralel/önbellekli çoklu kaynak indirme (`fetch_many_cached`).
- **`anka-paint` (`6` test):** `RgbColor` (`#hex`, `rgb()`, `rgba()`, `var()`), `parse_linear_gradient`, saf Rust BMP & PPM P6 çözücü + Linux `gdk-pixbuf` PNG/JPEG/GIF/WebP, satır içi `<svg>` rasterizasyonu (`<rect>`, `<circle>`, `<ellipse>`, `<line>`, `<polygon>`, `<polyline>`, `<path d="...">`), `z-index` katmanlama, **sayısal `font_weight: u16` (`100..=900`)**, `text_decoration` (`none` / `underline` / `line-through`), `border_sides` kısmi kenarlık bitmaskesi, `has_onkey` / `has_onsubmit` bayrakları, `shadow_layers` / `:focus` renk alanları, `has_oninput`, `effective_draw_y` (`fixed` & `sticky`) ve `opacity` harmanlama.
- **`anka-layout` (`26` birim + `4` gerçek web benchmark testi = `30` test):** CSS Özgüllük Basamağı (`id > class/attr/pseudo > tag`), CSS Custom Properties (`:root` / yerel `--*` & `var(--ad, yedek)`), **Flexbox (`flex-wrap: wrap | nowrap`, `justify-content`, `align-items`)**, **tablo `border-collapse: collapse`**, **sayısal `font-weight` (`100..=900` ve kalıtım)**, kısmi kenarlıklar, `text-decoration`, `white-space: nowrap | pre | pre-wrap | normal`, bileşik seçiciler, `:not(...)` & `:focus` / `:focus-visible`, `:first-child` / `:last-child` / `:nth-child(...)`, çok katmanlı `box-shadow`, `display: inline-flex`, iç içe tablo/grid ve form olay bayrağı propagasyonu, `position: fixed` / `sticky`, `min-height`, `box-sizing`, CSS Grid, `<table>`, `<select>`, `overflow: hidden`, `opacity`, `@media` ve `<svg>` düzenleme.
- **`anka-browser` (`37` test):** Çok süreçli sekme izolasyonu (`--renderer-worker` pipe IPC `font_weight` + `KEY`/`SUB` olay komutları), **kalıcı Koyu/Açık arayüz teması (`settings.tsv` `theme: light|dark`, `http://anka.local/ayarlar` anlık GTK3 `GtkCssProvider` / Win32 GDI palet değişimi)**, **tıklanabilir güvenlik rozetinden açılan Site Bilgisi özeti (`site_info_open`, `site_info_summary`)**, **gelişmiş `<input>`/`<textarea>` metin imleci (`input_cursor`, `Left`/`Right`/`Home`/`End`/`Delete`, `format_focused_with_caret`)**, **`anka.local` dahili sekme favicon rozetleri (`⌂`, `⚙`, `★`, `◷`, `↓`, `⟨⟩`)**, `fetch().status`/`ok`/`json()` köprüsü, kalıcı yer imi/geçmiş/indirme/çerez yönetimi, sekme sürükle-bırak/taşıma ve `hosgeldiniz` v0.4.5 başlangıç sayfası.

### Kodlama & CI Standartları
- Üçüncü parti crate **yasak**, Linux `-dev` paketi **kurulmaz**.
- Her sürümde sıfır hata ve sıfır uyarı hedefi:
  - `cargo check --workspace --all-targets`
  - `cargo test --workspace`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo run -p anka-browser -- --headless http://anka.local/hosgeldiniz`

---

## Sıradaki Hedef Adayları (`v0.4.6`)
1. **Gerçek Web Yerleşimi & Font Cilası:** `flex-direction: column`, `overflow-y: auto` iç kapsayıcı kaydırma ve `<input>`/`<textarea>` için `Ctrl+A` / `Ctrl+C` / `Ctrl+V` pano desteği.
2. **Ağ & DOM Genişletme:** `fetch(url, { method, headers, body })` seçenek nesnesi desteği, DOM `insertBefore` / `replaceChild` ve CSS `display: none` / `visibility: hidden` görünürlük geçişleri.
3. **Tarayıcı Chrome & Kullanıcı Deneyimi:** Koyu temada native metin girişi (`url_edit`/`find_edit`) renk uyumu, sayfa yükleme durum göstergesi ve yeni sekme hızlı kısayolları.
