# Anka Browser (`Telek Engine`) — Proje Bağlamı ve Geliştirme Durumu

## Mevcut Sürüm: **`v0.4.4`**

Anka Browser, hiçbir üçüncü parti tarayıcı çekirdeği (Chromium/WebKit/Gecko) veya harici crate bağımlılığı kullanmadan **saf Rust** (`edition = "2024"`) ve sistem düzeyinde dinamik kütüphaneler (`dlopen` GTK3/Cairo/Pango/OpenSSL/gdk-pixbuf Linux'ta; Win32 GDI/WinHTTP/Common Dialogs Windows'ta) ile geliştirilen bağımsız bir tarayıcı motorudur.

### Workspace Mimarisi & Test Sayıları (118 Test — 0 Hata)

- **`anka-url` (`5` test):** WHATWG temel URL ayrıştırıcı (`scheme`, `host`, `port`, `path`, `query`, `fragment`), `file://` yol çözümleme ve göreli URL (`resolve`) desteği.
- **`anka-css` (`4` test):** CSS Tokenizer/Parser, `@media (min-width / max-width)` duyarlı kurallar, `:root` & özel özellik bildirimleri (`--*`), yorum ve `@` blokları atlama.
- **`anka-html` (`11` test):** Hata toleranslı HTML5 DOM ayrıştırıcı, HTML entity/boolean öznitelik çözümü, ham `<script>`/`<style>`/`<textarea>`, DOM ekleme/silme (`remove_by_selector`, `query_selector`, `remove_attribute`), `innerHTML` güvenli parça ayrıştırma ve seri hale getirme (`set_inner_html`, `get_inner_html`; `<script>` filtrelemeli), harici `<link rel="stylesheet">` & `<link rel="icon">` favicon çıkarımı (`extract_favicon_href`).
- **`anka-js` (`12` test):** Sıfırdan JavaScript motoru (`Tokenizer` + ifade/deyim değerlendirici): `let`/`const`/`var`, `function`, `if`/`else`, `while`/`for`/`break`/`continue`, `&&`/`||` kısa devre mantık, diziler (`[...]` `.push`/`.pop`/`.join`/`.length`/indis), nesneler (`{...}` / `.prop`), saf Rust `JSON.parse` & `JSON.stringify`, `document.getElementById`/`querySelector`/`createElement`/`appendChild`/`remove`/`addEventListener("click" | "change" | "input" | "keydown" | "keyup" | "submit", ...)`, **DOM öznitelik API'si (`getAttribute`, `setAttribute`, `removeAttribute`, `hasAttribute`)**, **`keydown`/`keyup`/`submit` olayları & `event.preventDefault()`**, `<textarea>` `.value` okuma/yazma, `classList` & `.className`, canlı `.innerHTML`, `.checked` & `<select>`/`.value`, `localStorage`/`sessionStorage`, asenkron `setTimeout`/`clearTimeout`/`clearInterval` & `fetch().then(...)`.
- **`anka-net` (`16` test):** HTTP/1.1 TCP istemcisi, Windows WinHTTP + Linux `dlopen` OpenSSL HTTPS/TLS 1.3, 301–308 yönlendirme takibi, `chunked` + saf Rust `gzip`/`deflate`, kalıcı `CookieJar` (`cookies.tsv`), Anka Kalkan reklam/izleyici engelleyici, `HttpCache` (`ETag` / `If-None-Match` / `Last-Modified` -> `304 Not Modified`) ve `std::thread::scope` tabanlı paralel/önbellekli çoklu kaynak indirme (`fetch_many_cached`).
- **`anka-paint` (`6` test):** `RgbColor` (`#hex`, `rgb()`, `rgba()`, `var()`), `parse_linear_gradient`, saf Rust BMP & PPM P6 çözücü + Linux `gdk-pixbuf` PNG/JPEG/GIF/WebP, satır içi `<svg>` rasterizasyonu (`<rect>`, `<circle>`, `<ellipse>`, `<line>`, `<polygon>`, `<polyline>`, `<path d="...">`), `z-index` katmanlama, **`text_decoration` (`none` / `underline` / `line-through`), `border_sides` kısmi kenarlık bitmaskesi, `has_onkey` / `has_onsubmit` bayrakları**, `shadow_layers` / `:focus` renk alanları, `has_oninput`, `effective_draw_y` (`fixed` & `sticky`) ve `opacity` harmanlama.
- **`anka-layout` (`25` birim + `4` gerçek web benchmark testi = `29` test):** CSS Özgüllük Basamağı (`id > class/attr/pseudo > tag`), **CSS Custom Properties (`:root` / yerel `--*` kapsam devralma & `var(--ad, yedek)`)**, **kısmi kenarlıklar (`border-top`/`right`/`bottom`/`left`)**, **`text-decoration` (`underline`, `line-through`, `none` devralma/bastırma)**, **`white-space: nowrap | pre | pre-wrap | normal`**, bileşik seçiciler, `:not(...)` & `:focus` / `:focus-visible`, `:first-child` / `:last-child` / `:nth-child(...)`, çok katmanlı `box-shadow`, `display: inline-flex`, iç içe tablo/grid ve `<input>`/`<textarea>`/`<button>` olay bayrağı (`has_onkey`, `has_onsubmit`, `control_value`) propagasyonu, `position: fixed` / `sticky`, `min-height`, `box-sizing`, Flexbox, CSS Grid, `<table>`, `<select>`, `overflow: hidden`, `opacity`, `@media` ve `<svg>` düzenleme.
- **`anka-browser` (`35` test):** Çok süreçli sekme izolasyonu (`--renderer-worker` pipe IPC `text_decoration`/`border_sides`/`has_onkey`/`has_onsubmit` taşıması + `KEY`/`SUB` olay komutları + `EVPREV`), **kalıcı `http://anka.local/ayarlar` paneli (`settings.tsv`: arama motoru `duckduckgo`/`wikipedia_tr`/`google`, özel `home_url`, varsayılan Kalkan) + Omnibox doğrudan URL/arama yönlendirmesi**, **sekme yeniden sıralama (`move_tab`: GTK sürükle-bırak + sağ tık `Sola/Saga Tasi` + `Ctrl+Shift+PageUp/PageDown`)**, **indirme başarı/hata durum takibi (`DownloadEntry.status` -> `downloads.tsv` & `http://anka.local/indirilenler`)**, **canlı `<textarea>` & çoklu `<form>` alan senkronizasyonu (`onsubmit` / `onkeydown` `preventDefault`)**, `close_tab_at` + sekme sağ tık bağlam menüsü, Omnibox önerileri, kapatılabilir indirme bildirimi, güvenlik rozeti, GTK3 CSS (Pango/Cairo `text_decoration` & kısmi `border_sides`) + Win32 GDI/Common Dialogs arayüzü ve `hosgeldiniz` v0.4.4 başlangıç sayfası.

### Kodlama & CI Standartları
- Üçüncü parti crate **yasak**, Linux `-dev` paketi **kurulmaz**.
- Her sürümde sıfır hata ve sıfır uyarı hedefi:
  - `cargo check --workspace --all-targets`
  - `cargo test --workspace`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo run -p anka-browser -- --headless http://anka.local/hosgeldiniz`

---

## Sıradaki Hedef Adayları (`v0.4.5`)
1. **Modern Tasarım & Chrome Cilası:** GTK3/Win32 arayüzü için koyu/açık tema anahtarı (Ayarlar paneline bağlı), aktif sekme vurgusu/ikon iyileştirmesi ve adres çubuğu sayfa/sertifika bilgi özeti.
2. **Gerçek Web CSS Düzeni:** Flexbox `flex-wrap`, `justify-content`, `align-items`, tablo `border-collapse` ve sayısal `font-weight` (`500..900`) desteği.
3. **JS DOM & Etkileşim Genişletme:** `querySelectorAll(...)` koleksiyon döngüleri, `<input>`/`<textarea>` satır/imleç seçimi ve `fetch` yanıt nesnesinde `status` / `ok` alanları.
