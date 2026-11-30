# Anka Browser (`Telek Engine`) — Proje Bağlamı ve Geliştirme Durumu

## Mevcut Sürüm: **`v0.4.2`**

Anka Browser, hiçbir üçüncü parti tarayıcı çekirdeği (Chromium/WebKit/Gecko) veya harici crate bağımlılığı kullanmadan **saf Rust** (`edition = "2024"`) ve sistem düzeyinde dinamik kütüphaneler (`dlopen` GTK3/Cairo/Pango/OpenSSL/gdk-pixbuf Linux'ta; Win32 GDI/WinHTTP/Common Dialogs Windows'ta) ile geliştirilen bağımsız bir tarayıcı motorudur.

### Workspace Mimarisi & Test Sayıları (109 Test — 0 Hata)

- **`anka-url` (`5` test):** WHATWG temel URL ayrıştırıcı (`scheme`, `host`, `port`, `path`, `query`, `fragment`), `file://` yol çözümleme ve göreli URL (`resolve`) desteği.
- **`anka-css` (`4` test):** CSS Tokenizer/Parser, `@media (min-width / max-width)` duyarlı kurallar, yorum ve `@` blokları atlama.
- **`anka-html` (`10` test):** Hata toleranslı HTML5 DOM ayrıştırıcı, HTML entity/boolean öznitelik çözümü, ham `<script>`/`<style>`/`<textarea>`, DOM ekleme/silme (`remove_by_selector`, `query_selector`, `remove_attribute`), harici `<link rel="stylesheet">` & `<link rel="icon">` favicon çıkarımı (`extract_favicon_href`).
- **`anka-js` (`10` test):** Sıfırdan JavaScript motoru (`Tokenizer` + ifade/deyim değerlendirici): `let`/`const`/`var`, `function`, `if`/`else`, `while`/`for`/`break`/`continue`, `&&`/`||` kısa devre mantık, diziler (`[...]` `.push`/`.pop`/`.join`/`.length`/indis), nesneler (`{...}` / `.prop`), saf Rust `JSON.parse` & `JSON.stringify`, `document.getElementById`/`querySelector`/`createElement`/`appendChild`/`remove`/`addEventListener`, **canlı `.checked` (checkbox/radio okuma/yazma) & `<select>`/`.value` senkronizasyonu**, `localStorage`/`sessionStorage`, asenkron `setTimeout` & `fetch().then(...)`.
- **`anka-net` (`16` test):** HTTP/1.1 TCP istemcisi, Windows WinHTTP + Linux `dlopen` OpenSSL HTTPS/TLS 1.3, 301–308 yönlendirme takibi, `chunked` + saf Rust `gzip`/`deflate`, kalıcı `CookieJar` (`cookies.tsv`), Anka Kalkan reklam/izleyici engelleyici, `HttpCache` (`ETag` / `If-None-Match` / `Last-Modified` -> `304 Not Modified`) ve `std::thread::scope` tabanlı paralel/önbellekli çoklu kaynak indirme (`fetch_many_cached`).
- **`anka-paint` (`6` test):** `RgbColor` (`#hex`, `rgb()`, `rgba()`, `var()`), `parse_linear_gradient`, saf Rust BMP & PPM P6 çözücü + Linux `gdk-pixbuf` PNG/JPEG/GIF/WebP, satır içi `<svg>` rasterizasyonu (`<rect>`, `<circle>`, **`<ellipse>`**, `<line>`, **`<polygon>`**, **`<polyline>`**, `<path d="...">` `M/L/H/V/C/Q/Z`), `z-index` katmanlama, **`effective_draw_y` (sabit `fixed` & yapışkan `sticky` çizim koordinatı)** ve `opacity` harmanlama.
- **`anka-layout` (`23` birim + `4` gerçek web benchmark testi = `27` test):** CSS Özgüllük Basamağı (`id > class/attr/pseudo > tag`), bileşik seçiciler, **yapısal sözde sınıflar (`:first-child`, `:last-child`, `:nth-child(odd|even|an+b)`)**, **`position: fixed` / `position: sticky` (sabit/yapışkan konumlandırma)**, **`min-height`** ve kısaltılmış `background:` renk ayrıştırma, `box-sizing: border-box` vs `content-box`, 1/2/3/4 değerli & yönlü `padding`/`margin`/`border-*`, `margin: 0 auto` ortalama, kelime bazlı satır içi akış + `inline-block`, Flexbox, CSS Grid, `<table>`/`<thead>`/`<tbody>`/`<tfoot>`/`<th>`/`<td>` sütun hizalama & `colspan`, etkileşimli `<input type="checkbox|radio">` & `<select>`, `position: relative/absolute` + `z-index`, `line-height`, `overflow: hidden`, `opacity`, `@media` yeniden akış ve `<svg>` (`<ellipse>`/`<polygon>`/`<polyline>`/`<path>` dahil) düzenleme.
- **`anka-browser` (`31` test):** Çok süreçli sekme izolasyonu (`--renderer-worker` pipe IPC `is_fixed`/`sticky_top` taşıması + PID + çökme kurtarma + worker içi `HttpCache` paralel harici CSS/görsel ön bellekleme), **`close_tab_at` ile her sekmede doğrudan kapatma (`×`) & orta tıkla kapatma**, **Omnibox HTTPS/Yerel/HTTP güvenlik rozeti (`🔒 HTTPS`, `⌂ Yerel`, `⚠ HTTP`)**, **`effective_draw_y` tabanlı sabit/yapışkan çizim ve tıklama isabeti**, **odaklı `<input>`/`<textarea>` çift katmanlı mavi odak halkası & sınırlandırılmış yumuşak sayfa kaydırma (`clamp_scroll`)**, `checkbox`/`radio`/`<select>` canlı DOM mutasyonu + yerel açılır menü, ok tuşlarıyla kaydırma, durum çubuğunda hover URL önizlemesi, GTK3 CSS + Win32 `WM_DRAWITEM` arayüzü ve `hosgeldiniz` v0.4.2 başlangıç sayfası.

### Kodlama & CI Standartları
- Üçüncü parti crate **yasak**, Linux `-dev` paketi **kurulmaz**.
- Her sürümde sıfır hata ve sıfır uyarı hedefi:
  - `cargo check --workspace --all-targets`
  - `cargo test --workspace`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo run -p anka-browser -- --headless http://anka.local/hosgeldiniz`

---

## Sıradaki Hedef Adayları (`v0.4.3`)
1. **CSS Gelişmiş Seçiciler & Kutular:** `:not(...)` / `:focus` sözde sınıfları, çoklu gölge (`box-shadow`), `display: inline-flex` ve iç içe karmaşık tablo/grid sınırlandırmaları.
2. **DOM & Web API Genişletmesi:** `addEventListener("change" | "input", ...)`, `classList.add/remove/toggle`, `innerHTML` güvenli temel güncelleme ve zamanlayıcı `clearTimeout`.
3. **Tarayıcı Arayüzü & Yerleşik Ayarlar:** Sekme başına sağ tık menüsü ("Diğerlerini Kapat", "Sekmeyi Çoğalt"), adres çubuğu geçmiş/yer imi otomatik tamamlama önerileri ve basit indirme ilerleme bildirimi.
