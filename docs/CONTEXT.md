# 🦅 Anka Browser (Telek Engine) — Proje Hafızası ve Devir-Teslim Özeti (`CONTEXT.md`)

Bu doküman, geliştirme ortamı **Windows'tan Milis Linux'a** taşınırken Antigravity asistanının projeyi, mimari kararları ve çalışma disiplinini kaldığı yerden eksiksiz sürdürebilmesi için hazırlanmıştır.

---

## 1. Proje Kimliği ve Vizyonu
- **Proje Adı:** Anka Browser
- **Motor Adı:** Telek Engine (*Anka kuşunun uçmasını sağlayan ana kanat tüyü*)
- **GitHub Deposu:** `https://github.com/EkremTezcanSaridag/anka-browser`
- **Dil & Yapı:** Rust (`edition = "2024"`, Cargo Workspace / Monorepo, Lisans: `MPL-2.0`)
- **Mevcut Son Sürüm:** `v0.3.6` (80/80 birim testi başarılı, sıfır `clippy` uyarısı, sıfır üçüncü parti crate ve sıfır Linux `-dev` paketi bağımlılığı)
- **Temel Felsefe:** Hazır bir Chromium/WebKit/Gecko fork'u veya WebView kabuğu **değildir**. URL ayrıştırmadan ağ katmanına, HTML/DOM ağacından CSS, Layout ve Paint aşamasına kadar tüm boru hattı (pipeline) sıfırdan, eğitici ve anlaşılır Türkçe yorum satırlarıyla yazılmaktadır.

---

## 2. Kullanıcı İle Çalışma Kuralları (Çok Önemli!)
1. **Öğreterek ve Açıklayarak İlerleme:** Kullanıcı projenin her satırına hakim olmak istemektedir. Yazılan her yeni fonksiyon veya kavram, ne işe yaradığı sade ve anlaşılır bir dille (ve kod içinde Türkçe yorum satırlarıyla) açıklanmalıdır.
2. **Sıfır Hata & Sıfır Uyarı Prensibi:** GitHub'a gönderilen her kod mutlaka şu 3 kontrolden hatasız geçmelidir:
   - `cargo check --workspace --all-targets`
   - `cargo test --workspace`
   - `cargo clippy --workspace --all-targets -- -D warnings`
3. **Git, PR ve Dal (Branch) Temizliği Disiplini:**
   - Yeni özellikler veya sürüm paketleri ayrı bir dalda (`feat/...`) geliştirilir ve GitHub'a PR olarak gönderilir.
   - Kullanıcı PR'ı inceleyip Merge ettikten sonra **işi biten dal hem yerelden (`git branch -D`) hem de GitHub'dan (`git push origin --delete`) mutlaka silinir**; repoda sadece temiz `main` dalı bırakılır.
   - Sürüm numaralandırmasında her küçük değişiklikte `0.3`, `0.4` diye atlanmaz; ara iyileştirmeler `v0.2.x` (`v0.2.3` vb.) olarak gider, yalnızca büyük dönüm noktaları (örn. Çoklu Sekme + Görseller + Linux GUI) tamamlandığında `v0.3.0` etiketi basılır.

---

## 3. Mevcut 7 İstasyonlu Mimari (`crates/`)

| Modül | Mevcut Yetenekler (`v0.3.6` İtibarıyla) | Test Sayısı |
| :--- | :--- | :---: |
| **`crates/anka-url`** | `Url::parse` (scheme, host, port, path, query, fragment), `effective_port` (`http -> 80`, `https -> 443`), `file://` yerel dosya URL'leri ve `Url::resolve` (bağıl URL çözümleme). | 5 ✅ |
| **`crates/anka-net`** | `HTTP/1.1` TCP istemcisi, `fetch_request` (`GET` + `POST` `application/x-www-form-urlencoded`, **`CookieJar`** ile `Set-Cookie`/`Cookie:`, `Domain`/`Path`/`Secure`/`Expires` HTTP tarih ayrıştırıcı/`Max-Age`/kalıcı TSV disk serileme), `fetch_with_shield` + **`shield` (Anka Kalkan)**, yerel `file://`, saf Rust `GZIP / DEFLATE`, `301-308` yönlendirme (`POST->GET` + redirect çerez aktarımı), Windows WinHTTP (`WINHTTP_QUERY_SET_COOKIE`) + Linux `dlopen` TLS 1.3. | 14 ✅ |
| **`crates/anka-html`** | Hata toleranslı HTML5 Tokenizer ve DOM ağacı (`DomNode`), `find_by_selector_mut`, **`find_by_attr_mut`**, **`remove_by_selector`/`remove_by_attr`**, entity çözümü, boolean özellikler (`hidden`, `disabled`), çok satırlı yorumlar, ham `<style>`/`<script>`/`<textarea>`, `extract_title`, `extract_styles`, `extract_stylesheet_links`. | 9 ✅ |
| **`crates/anka-css`** | `parse_css`: `/* ... */` CSS yorumlarını temizleyen, parantez derinliği takipli `@media`/`@keyframes`/`@font-face` bloklarını ve `@import`/`@charset` kurallarını güvenle atlayan seçici ve `Declaration` ayrıştırıcı. | 3 ✅ |
| **`crates/anka-layout`** | `compute_layout_with_images` & `resolve_body_background`: soy/çocuk seçiciler, `:link`/`:visited`, `width`/`max-width`, `height`/`max-height`, `border-radius`, `box-shadow`, `font-weight`/`font-style`, **`line-height`**, **`position: relative/absolute` (`top`/`left`/`right`/`bottom`)**, **`z-index`**, **`display: grid` (`grid-template-columns`: `repeat(N, ...)` / `px`/`fr`/`%`)**, **`overflow: hidden` kırpma**, **`opacity` mirası**, `display: none`/hidden, `<table>`/`<select>`, orantılı `<img>`, flexbox, `<form method="post">`, `<input type="password">`, `<textarea>`. | 17 ✅ |
| **`crates/anka-paint`** | `build_display_list` (**`z-index` kararlı katman sıralaması** + **`opacity` renk harmanlaması**) & `RgbColor::try_from_css`: saydamlık, `var(--..., fallback)`, `!important`, `rgb()`/`rgba()`, Hex/renk adı, `border_radius`/`has_shadow`/`is_bold`/`is_italic`/`is_multiline`/`is_password`/`is_post_form`; saf Rust BMP & PPM P6 + Linux `dlopen` `gdk-pixbuf` PNG/JPEG/GIF/WebP. | 4 ✅ |
| **`crates/anka-js`** | **7. İstasyon (Sıfırdan JS Motoru):** `let/const/var`, aritmetik/metin birleştirme, `if/else`, parametreli `function(arg)` + anonim callback, `console.log`, `document.title`, `getElementById`/`querySelector`, **`document.createElement`**, **`appendChild`**, **`remove`**, **`.value` okuma/yazma**, **`setTimeout` + `tick_timers`**, **`fetch(url).then(cb)` / `fetch(url, cb)`**, `addEventListener("click", ...)`, `setAttribute`, `innerText` ve `style.*`. | 6 ✅ |
| **`crates/anka-browser`** | **Çok Süreçli (Multi-Process) Mimari** (`process_ipc.rs`: IPC `TICK` & `ASYNC` bayrağı, Linux `gdk_threads_add_timeout` & Win32 `WM_TIMER` arkaplan döngüsü), kalıcı **`history.tsv`** (`Ctrl+H`), **`cookies.tsv`** ve **`downloads.tsv`** (**İndirme Yöneticisi** `Ctrl+J` / `Ctrl+S` sayfa kaydetme + HTML yer imi/geçmiş dışa aktarma), **yerel sağ tık bağlam menüsü** (`GtkMenu` / Win32 `TrackPopupMenu`), `POST` formlar & `<textarea>`, **DevTools**, `view-source:` (`Ctrl+U`), sekme bazlı **Yakınlaştırma**, **`Ctrl+Shift+T`**, **`Ctrl+F`**, **`z-index`**, **`border_radius` & `box-shadow`**. | 22 ✅ |

---

## 4. Sıradaki İsteğe Bağlı Geliştirme Alanları (`v0.3.6+`)

**CSS Grid + `overflow: hidden` + `opacity`**, **Asenkron JS `fetch().then(...)` + GUI Timer Döngüsü** ve **İndirme Yöneticisi + HTML Dışa Aktarma + Sağ Tık Bağlam Menüsü** tek sürümde (`v0.3.6`) tamamlanmıştır! Sıradaki doğal adımlar:

1. **💾 İstemci Depolama (`localStorage` / `sessionStorage`):** `anka-js` için sekme/alan adı bazlı kalıcı istemci depolama API'si.
2. **📱 Duyarlı Tasarım (`@media` Sütunları & `min-width`):** Viewport genişliğine göre değişen CSS `@media (max-width: ...)` kurallarının canlı hesaplanması.
3. **⚡ Sekme & Dosya Konforu:** `Ctrl+1..5` / `Ctrl+Tab` sekme geçiş kısayolları ve yer imi/sayfa kaydetme için yerel dosya iletişim kutusu desteği.
