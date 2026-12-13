# 🦅 Anka Browser

[![CI](https://github.com/EkremTezcanSaridag/anka-browser/actions/workflows/ci.yml/badge.svg)](https://github.com/EkremTezcanSaridag/anka-browser/actions/workflows/ci.yml)
[![License: MPL 2.0](https://img.shields.io/badge/License-MPL_2.0-brightgreen.svg)](https://opensource.org/licenses/MPL-2.0)

**Anka**, sıfırdan kendi web motoruyla (*Telek Engine*) geliştirilen, bağımsız ve açık kaynak kodlu bir web tarayıcısı projesidir.

Modern web dünyası bugün yalnızca birkaç dev motorun (Blink/Chromium, WebKit ve Gecko) tekeline sıkışmış durumdadır. **Anka**, bir web sayfasının ağ üzerinden indirilmesinden ekranda piksellere dönüştürülmesine kadar geçen tüm süreci bağımsız, modüler ve anlaşılır bir mimariyle sıfırdan inşa etmeyi hedefler.

---

## 🎯 Anka Nedir, Ne Değildir?

### ✅ Anka Nedir?
- **Sıfırdan Yazılan Bağımsız Bir Motordur:** HTML ayrıştırma (parsing), DOM ağacı, CSS stil hesaplama, sayfa yerleşimi (layout) ve ekrana çizim (painting) katmanlarını kendi bünyesinde sıfırdan geliştirir.
- **Modüler Bir Açık Kaynak Projesidir:** Her alt bileşen (`url`, `net`, `html`, `css`, `layout`, `paint`, `js`) birbirinden bağımsız test edilebilir kütüphaneler olarak tasarlanmıştır. Bu sayede topluluktan her seviyede geliştirici tek bir modüle odaklanarak kolayca katkıda bulunabilir.
- **Standart Odaklıdır:** WHATWG (HTML, URL, DOM), W3C (CSS) ve IETF (HTTP, TLS) spesifikasyonlarını doğrudan referans alır.
- **Gizlilik ve Performans Önceliklidir:** Gereksiz şişkinlikten (bloatware) uzak, telemetri içermeyen, hızlı ve hafif bir mimari hedefler.

### ❌ Anka Ne Değildir?
- **Bir Chromium, Firefox (Gecko) veya WebKit Fork'u Değildir:** Mevcut dev tarayıcıların kaynak kodunu kopyalayıp sadece logosunu veya arayüzünü değiştiren bir proje (re-skin / wrapper) **değildir**.
- **WebView / Electron Kabuğu Değildir:** İşletim sisteminin hazır tarayıcı bileşenini (`WebView2`, `CEF`, `WebKitGTK`) çağırıp sayfayı ona çizdirmez; kendi render boru hattını (rendering pipeline) kurar.
- **Kısa Vadeli Bir Oyuncak Değildir:** İlk günden tüm modern web'i kusursuz açması beklenemez; ancak adım adım büyüyen, uzun soluklu ve gerçek web standartlarını hedefleyen ciddi bir mühendislik yolculuğudur.

---

## 🏗️ Mimari ve Modül Yapısı

Anka'nın çekirdek motoru bir web sayfasını aşağıdaki boru hattı (pipeline) üzerinden işler:

```text
[URL] ──► (anka-url) ──► (anka-net: HTTP/TLS)
                               │
                               ▼
                         [Ham HTML & CSS]
                        ╱                ╲
                       ▼                  ▼
                 (anka-html)         (anka-css)
                  [DOM Ağacı]         [CSSOM]
                        ╲                ╱
                         ▼              ▼
                      [Stil Ağacı (Styled Tree)]
                               │
                               ▼
                         (anka-layout)
                      [Kutu Modeli & Dizilim]
                               │
                               ▼
                         (anka-paint)
                      [2D/GPU Piksel Çizimi]
                               │
                               ▼
                        (anka-browser)
                      [Pencere & Sekme UI]
```

| Modül | Görevi ve Kapsamı |
| :--- | :--- |
| **`anka-url`** | WHATWG standartlarına uygun URL ayrıştırıcı (`scheme://host:port/path?query#fragment`), bağıl URL çözümleme ve Punycode/IDNA desteği. |
| **`anka-net`** | TCP soket yönetimi, TLS 1.3 güvenli bağlantı, HTTP/1.1 & HTTP/2 ayrıştırıcı, bağlantı havuzu (`keep-alive`), `gzip`/`brotli` açma, Önbellek ve Çerez (Cookie Jar) yönetimi. |
| **`anka-html`** | Durum makinesi (State Machine) tabanlı HTML5 Tokenizer ve hata toleranslı DOM (Document Object Model) ağacı üreticisi. |
| **`anka-css`** | CSS Tokenizer, seçici eşleştirme (Selector Matching), özgüllük (Specificity) ve Cascade kuralları. |
| **`anka-layout`** | Kutu modeli (Margin, Border, Padding, Content), Block/Inline akışı, Flexbox ve metin ölçümleme. |
| **`anka-paint`** | Yerleşim ağacını çizim komutlarına (Display List) dönüştürme ve 2D/GPU rasterizasyon. |
| **`anka-js`** | JavaScript çalışma zamanı, Event Loop ve DOM API (`document.querySelector`, `addEventListener`) bağlamaları. |
| **`anka-browser`** | Çoklu sekme (tab) yönetimi, adres çubuğu, yer imleri, geçmiş ve kullanıcı arayüzü. |

---

## 🗺️ Yol Haritası (Roadmap)

- [x] **Faz 0 — Temel İskelet ve Monorepo Kurulumu**
  - [x] Proje vizyonunun ve mimarisinin belirlenmesi (`README.md`)
  - [x] Rust Cargo çalışma alanı (Workspace) kurulumu
  - [x] CI/CD (GitHub Actions), `CONTRIBUTING.md` ve açık kaynak lisansının (`MPL-2.0`) eklenmesi
- [x] **Faz 1 — `anka-url` ve `anka-net` (Temel Ağ Katmanı)**
  - [x] WHATWG uyumlu URL ayrıştırıcı, varsayılan port çözümleyici, `file://` protokolü ve birim testleri (`crates/anka-url`)
  - [x] HTTP/1.1 TCP istemcisi (`GET`, Headers, yanıt ayrıştırıcı) ve birim testleri (`crates/anka-net`)
  - [x] İleri ağ özellikleri (Windows WinHTTP + Linux `dlopen` OpenSSL TLS/HTTPS, Yönlendirme takibi, Chunked Transfer, Saf Rust `Gzip/Deflate` açıcı)
- [x] **Faz 2 — `anka-html` ve `anka-css` (Ayrıştırma Katmanı)**
  - [x] HTML5 Tokenizer ve hata toleranslı DOM ağacı oluşturucu (`crates/anka-html`)
  - [x] CSS kural ayrıştırıcı ve stil bildirimleri (`crates/anka-css`)
- [x] **Faz 3 — `anka-layout` ve `anka-paint` ("Merhaba Web")**
  - [x] Block & Inline kutu modeli yerleşimi ve CSS stil eşleştirme (`crates/anka-layout`)
  - [x] RGB çizim komutları listesi (`crates/anka-paint`) ve 6 modülü birleştiren ana uygulama (`crates/anka-browser`)
- [x] **Faz 4 — Tarayıcı Arayüzü ve Etkileşim**
  - [x] Sıfır bağımlılıklı yerel masaüstü grafik penceresi (Windows Win32 GDI & Linux `dlopen` GTK3/Cairo 2D GUI), adres çubuğu ve durum çubuğu (`crates/anka-browser`)
  - [x] Tıklanabilir bağlantılar (`<a href>`), ileri/geri geçmişi (`<-` / `->`) ve fare tekerleği ile kaydırma (scroll)
  - [x] Çoklu sekme (`Multi-Tab`: `+ Sekme`, `x Kapat`, sekme geçişi) ve Yer İmleri (`Bookmarks`: `★ Yer İmi` ve `anka.local/yer-imleri`)
  - [x] `<img src="..." alt="...">` görsel kutu yerleşimi, saf Rust BMP/PPM + Linux `dlopen` `gdk-pixbuf` PNG/JPEG/WebP piksel çözümü ve Cairo/GDI çizimi
  - [x] Yerel dosya protokolü (`file://`), CSS Kutu Modeli (`padding`, `margin`, `text-align`), birleşik kart çerçeveleri ve CSS Flexbox (`display: flex`, `gap`)
  - [x] Gerçek web uyumluluğu (`v0.2.9`–`v0.2.10`): HTML yorum/entity/boolean/ham `<style>`, CSS yorum/at-kural atlama ve soy-çocuk seçiciler (`.menu a`, `div > p`), `var()`/`rgb()`/`rgba()`/saydam renkler, `<body>` arka planı, `display: none`, `<br>`, `<table>`/`<tr>`, `<select>`, Pango çok dilli font & gerçek piksel ölçümü ve orantılı `<img>` çizimi
- [x] **Faz 5 — JavaScript, Süreç İzolasyonu ve Güvenlik**
  - [x] Sıfırdan JavaScript motoru (`crates/anka-js`), canlı DOM API (`document.getElementById(...).innerText`, `style.*`, `document.title`) ve `<button onclick="...">` etkileşimi
  - [x] Yerleşik reklam ve izleyici engelleyici (**Anka Kalkan** `v0.2.11`: reklam/analitik alan adı engelleme, `utm_*`/`fbclid` izleme parametresi temizleme, 1x1 takip pikseli & kozmetik reklam temizliği ve aç/kapat sayacı)
  - [x] Çok süreçli (Multi-process) sekme izolasyonu (`v0.3.0`: her sekme ayrı `--renderer-worker` OS sürecinde çalışır; `stdin/stdout` pipe IPC, PID takibi ve çökme kurtarma)
  - [x] Çerez kavanozu (`CookieJar`: `Set-Cookie`/`Cookie:`, `Domain`/`Path`/`Secure`/`Max-Age=0`), HTTP `POST` form gönderimi, maskeli `<input type="password">` (`•`) ve dahili `http://anka.local/oturum` oturum testi (`v0.3.1`)
  - [x] Kalıcı çerezler (`cookies.tsv` & `Expires` HTTP tarih ayrıştırıcı), CSS `border-radius` yuvarlatılmış köşeler (Cairo & Win32 GDI), `Tab`/`Shift+Tab`/`Ctrl+T/W/L/R/U/F5` kısayolları, `view-source:` kaynak görüntüleyici ve `http://anka.local/gelistirici` DevTools müfettişi (`v0.3.2`)
  - [x] Kalıcı gezinme geçmişi (`history.tsv`, `http://anka.local/gecmis` arama/temizleme & `Ctrl+H`), çok satırlı `<textarea>` form düzenleme (`http://anka.local/not`) ve `anka-js` `document.querySelector` + `addEventListener("click", ...)` (`v0.3.3`)
  - [x] CSS `box-shadow`, `font-weight` & `font-style` kalıtımı, sekme bazlı Yakınlaştırma (`Ctrl+` / `Ctrl-` / `Ctrl+0`, `%50..%200`, ölçekli tıklama) ve `Ctrl+F` Sayfa İçi Arama (canlı eşleşme sayacı, turuncu/sarı kutu vurgusu ve otomatik kaydırma — Linux GTK3/Cairo & Win32 GDI) (`v0.3.4`)
  - [x] Araç çubuğu yakınlaştırma düğmeleri (`- / %100 / +`), `Ctrl + Fare Tekerleği`, `Ctrl+Shift+T` kapatılan sekmeyi geri açma, `anka-js` dinamik DOM (`createElement`, `appendChild`, `remove`, `.value`, `setTimeout`) ve CSS `position: relative/absolute` + `z-index` katmanları + `line-height` (`v0.3.5`)
  - [x] CSS Grid (`display: grid`, `grid-template-columns`), `overflow: hidden`, `opacity`, asenkron JS `fetch(url).then(...)` & canlı GUI zamanlayıcı döngüsü (`gdk_threads_add_timeout` / `WM_TIMER`), İndirme Yöneticisi (`downloads.tsv`, `Ctrl+J`, `Ctrl+S`), HTML yer imi/geçmiş dışa aktarma ve sağ tık bağlam menüsü (`v0.3.6`)
  - [x] `localStorage` & `sessionStorage` API (`local_storage.tsv` kalıcılığı + DevTools denetimi), duyarlı `@media (min-width / max-width)` kuralları & canlı pencere yeniden yerleşimi, `Ctrl+1..5` / `Ctrl+Tab` / `Ctrl+Shift+Tab` sekme kısayolları ve yerel "Dosya Aç (`Ctrl+O`) / Farklı Kaydet (`Ctrl+S`)" iletişim kutuları (`GtkFileChooserDialog` / Win32 `GetSaveFileNameW`) (`v0.3.7`)
  - [x] Zengin JavaScript (`&&`/`||` kısa devre, diziler `[...]`, nesneler `{...}`, `for`/`while` + `break`/`continue`, saf Rust `JSON.parse` & `JSON.stringify`), `ETag` / `If-None-Match` `304 Not Modified` HTTP önbelleği (`http://anka.local/onbellek`), CSS `font-family` kalıtımı (Pango & Win32 GDI), öznitelik seçicileri (`[attr=val]`, `^=`, `$=`, `*=`), canlı `:hover` stilleri, `linear-gradient(...)` arka planlar ve satır içi `<svg>` rasterizasyonu (`<rect>`, `<circle>`, `<line>`) (`v0.3.8`)
  - [x] **Faz 6 — Gerçek Web Düzen Motoru & Modern Arayüz (`v0.4.0`):** Çevrimdışı gerçek web HTML/CSS kıyaslama paketleri (`fixtures/` + entegrasyon testleri), **CSS Özgüllük Basamağı (Specificity Cascade)** ve bileşik seçiciler, `box-sizing: border-box` vs `content-box`, çok değerli/yönlü `padding`/`margin`/`border-*`, `margin: 0 auto` ortalama, gerçek satır içi akış (inline flow + kelime sarma + `inline-block`), modern GTK3 CSS / Win32 `WM_DRAWITEM` tarayıcı chrome arayüzü, `☰` menüsü ve yenilenen `http://anka.local/hosgeldiniz` başlangıç sayfası
  - [x] **Harici CSS, Gerçek Tablo, SVG Path & Tam Form Etkileşimi (`v0.4.1`):** `<link rel="stylesheet">` & görseller için `std::thread::scope` + `HttpCache` (`304`) paralel boru hattı, çok satırlı `<table>`/`<thead>`/`<tbody>`/`<th>`/`<td>` sütun hizalama ve `colspan`, `<svg><path d="..."/></svg>` (`M`/`L`/`H`/`V`/`C`/`Q`/`Z`) vektör rasterizasyonu, etkileşimli `<input type="checkbox">`, `<input type="radio">` & `<select>` (GTK/Win32 açılır seçim menüsü + form gönderimi), ok tuşlarıyla sayfa kaydırma (`Up`/`Down`/`PageUp`/`PageDown`/`Home`/`End`), durum çubuğunda hover link hedef URL önizlemesi ve `<link rel="icon">` favicon sekme rozeti
  - [x] **Fixed/Sticky Konumlandırma, `:nth-child`, SVG Vektörleri, Canlı JS Form & Sekme/HTTPS Cilası (`v0.4.2`):** `position: fixed` / `position: sticky` başlık-menü konumlandırma ve hiyerarşik alt ofset, `:first-child` / `:last-child` / `:nth-child(odd|even|an+b)` yapısal seçiciler (ve `<tbody>`/`<thead>` tablo satır zebra desteği), `min-height` & `background:` kısaltması, `<svg>` `<ellipse>` / `<polygon>` / `<polyline>` rasterizasyonu, `anka-js` canlı `.checked` & `<select>` `.value` okuma/yazma, her sekmede doğrudan kapatma (`×`) + orta tıkla kapatma, Omnibox HTTPS/Yerel/HTTP güvenlik rozeti (`🔒 HTTPS`, `⌂ Yerel`, `⚠ HTTP`), çift katmanlı odak halkası ve sınırlandırılmış kaydırma (`109` test — `0` hata)
  - [x] **Gelişmiş CSS Seçiciler, `classList`/`innerHTML`/`oninput` ve Sekme/Omnibox/İndirme Arayüzü (`v0.4.3`):** `:not(...)` olumsuzlama & `:focus` / `:focus-visible` sözde sınıfları, çok katmanlı `box-shadow`, `display: inline-flex` ve iç içe tablo/grid genişlik sınırlandırmaları; güvenli `innerHTML` (`<script>` filtrelemeli), `classList.add/remove/toggle/contains` & `className`, `clearTimeout(id)` ve `INP` IPC üzerinden canlı `oninput`/`change` olayları; sekme sağ tık bağlam menüsü (`Sekmeyi Çoğalt`, `Diğer Sekmeleri Kapat`, `Sekmeyi Kapat`), Omnibox geçmiş/yer imi otomatik tamamlama önerileri ve kapatılabilir indirme bildirimi (`114` test — `0` hata)
  - [x] **CSS Değişkenleri, DOM Olayları (`keydown`/`submit`), Ayarlar Paneli & Sekme Taşıma (`v0.4.4`):** `:root` / yerel `--*` CSS değişkenleri & `var(--ad, yedek)`, `text-decoration` (`underline`/`line-through`/`none`), `white-space: nowrap | pre`, ve kısmi kenarlık (`border-top/right/bottom/left`); `anka-js` `getAttribute`/`setAttribute`/`removeAttribute`/`hasAttribute`, `<textarea>` `.value`, `keydown`/`keyup`/`submit` & `event.preventDefault()`, canlı çoklu `<form>` / `<textarea>` senkronizasyonu (`KEY`/`SUB` IPC); kalıcı `http://anka.local/ayarlar` paneli (`settings.tsv` & Omnibox arama yönlendirmesi), sekme sürükle-bırak/menü/`Ctrl+Shift+PageUp/PageDown` yeniden sıralama ve indirme durum/hata takibi (`DownloadEntry.status`) (`118` test — `0` hata)
  - [x] **Flexbox Düzeni, `querySelectorAll`/`fetch` Yanıtı, Koyu/Açık Tema & Site Bilgisi (`v0.4.5`):** Flexbox `flex-wrap`, `justify-content`, `align-items`, tablo `border-collapse: collapse` ve sayısal `font-weight` (`100..=900` + Pango/Win32 GDI); `document.querySelectorAll(...)` (`ElementRef[]`, `.length`, `arr[i]`, `.forEach`), `fetch().then(res => ...)` (`res.status`, `res.ok`, `res.statusText`, `res.text()`, `res.json()`) ve `<input>`/`<textarea>` imleç navigasyonu (`Left`/`Right`/`Home`/`End`/`Delete`); kalıcı Koyu/Açık tarayıcı chrome teması (`settings.tsv` + GTK3 `GtkCssProvider`/Win32 GDI anlık geçiş), tıklanabilir güvenlik rozeti Site Bilgisi çubuğu ve `anka.local` sekme ikon rozetleri (`122` test — `0` hata)
- [x] **Sütun Flexbox, Taşmalı Kaydırma, Pano & `fetch(opts)` (`v0.4.6`):** CSS `flex-direction: column`, `overflow-y: auto` tekerlekle kaydırılabilir iç kapsayıcılar (GTK Cairo & Win32 GDI kaydırma çubuğu + `SCROLL_BOX` IPC), `visibility: hidden`/`visible` boşluk koruma ve flex/grid/tablo içi `display: none` atlama; `<input>`/`<textarea>` için `Ctrl+A`/`Ctrl+C`/`Ctrl+X`/`Ctrl+V` seçim ve native OS panosu (Linux `GtkClipboard` & Win32 `CF_UNICODETEXT`); `fetch(url, { method, headers, body })` (`http://anka.local/api-yankila`), DOM `insertBefore`/`replaceChild`/`.firstElementChild`/`.lastElementChild` & camelCase `.style.*`; koyu temalı arama çubuğu (`#anka-find-entry` / `WM_CTLCOLOREDIT`), durum çubuğu yükleme rozeti ve hızlı kısayollar (`Ctrl+L`, `Alt+Sol`/`Sağ`, `F12`, `Ctrl+,`) (`126` test — `0` hata)
- [x] **Flex Grow/Shrink, Grid Span, Yığınlama & Sabit Sekme (`v0.4.7`):** CSS `flex-grow`/`flex-shrink`/`flex-basis` ve `flex:` kısaltması, CSS Grid `grid-column`/`grid-row` yayılma (`span k`, `start / end`) ve 2B yerleşim, iç içe `z-index` yığınlama bağlamı (`z_ctx`); `<input>`/`<textarea>` `Shift+Ok/Home/End` & fare sürüklemeyle kısmi metin seçimi/kes/kopyala/yapıştır ve Cairo/Win32 vurgusu, DOM `removeChild`/`cloneNode(deep)`/kardeş-ebeveyn gezintisi, JS `try/catch/finally`/`throw` (`new Error`), `console.warn/error` & `setInterval` + DevTools hata renklendirme; sağ tıkla sabit sekmeler (`📌`, kapatma korumalı), sürüklenebilir iç kaydırma çubuğu, Yer İmleri / İndirilenler hızlı filtreleme ve arka plan asenkron yükleme + animasyonlu yüklenme göstergesi (`131` test — `0` hata)
- [x] **`calc()`, Sticky Sınırlar, `Promise.all` & Oturum Kurtarma (`v0.4.8`):** CSS `calc(...)` aritmetik boyutlandırma (`+`/`-`/`*`/`/`/`em`/`rem`/`vw`/`vh`/`%`) & `min-width`, `position: sticky` yatay/alt kenar ve ebeveyn kapsayıcı (`sticky_bounds`) sınırları, taşan `<input>`/`<button>` için yatay metin kaydırma penceresi & kırpma; `anka-js` `switch`/`case`/`default`, ok fonksiyonları (`x => ...`), `Array.map`/`filter`/`find`/`some`/`every`/`includes`, `Promise.resolve`/`Promise.all` & ardışık `.then(...).then(...)` zincirleme ve DOM `matches(...)`/`closest(...)`; kalıcı `session.tsv` sekme kurtarma (`Ctrl+Shift+T` devamlılığı dahil), `@ddg`/`@wiki`/`@google`/`?` omnibox arama motoru seçici kısayolları ve İndirme Yöneticisi duraklatma/sürdürme (`137` test — `0` hata)
- [x] **`transform`, `object-fit`, `.catch()`/`Date`/`Math`/`String`, Gizli Sekme & SHA-256 (`v0.4.9`):** CSS `transform: translate(...)/scale(...)`, `object-fit: cover | contain | fill` görsel kırpma/ölçekleme (GTK3 Cairo & Win32 GDI) ve yerleşik `<progress>` / tıklanabilir `<details><summary>` kontrolleri; `anka-js` `Promise.reject`/`.catch(...)`/`.finally(...)` + ağ hata reddi, `Date`/`Math` yerleşik API'leri ve `String.prototype` metodları; `view-source:` sözdizimi satır renklendirme, bellek içi yalıtımlı Gizli (Incognito) sekme modu (`Ctrl+Shift+N`) ve İndirme Yöneticisi saf Rust SHA-256 + boyut bütünlük doğrulaması (`147` test — `0` hata)
- [x] **Hassas Metin & Kırpma, `max-age` 0-RTT, `rotate`/`bg-image`, `async/await` & Okuma Modu (`v0.5.0`):** Glife duyarlı `measure_text_px`/`wrap_text_styled` metin ölçümü, çakışmasız flex pill/kapsayıcılar ve `clip_rect` piksel kırpma (`SCROLL_BOX` + `CLIP_RECT` IPC dahil); `Cache-Control: max-age=...` 0-RTT önbellek kısa devresi + paralel görsel çözme (`std::thread::scope`), `transform: rotate(...)`, `background-image: url(...)` (`cover`/`contain`) ve `<fieldset>`/`<legend>`; `anka-js` CPS `async`/`await` + `try`/`catch`/`finally`, `URL`/`URLSearchParams`, `Object.keys`/`values`/`entries`, `Array.isArray`/`from`/`reduce`/`slice`/`splice`/`concat`/`reverse` ve global dönüştürücüler (`parseInt`/`encodeURIComponent`); sürüklenebilir ana dikey kaydırma çubuğu, **Okuma Modu (`F9` / `Ctrl+Shift+R`)**, sağ tık bağlantı/resim/metin kopyalama ve İndirme Yöneticisi canlı bayt ilerleme yüzdesi + tekli silme (`152` test — `0` hata)
- [x] **Keep-Alive & Range İndirme, `data:image` SVG, `class`/`AbortController` & Akıllı Chrome UX (`v0.5.1`):** DNS önbelleği, HTTP/1.1 & OpenSSL TLS Keep-Alive bağlantı havuzu, `Cache-Control: stale-while-revalidate` arka plan yenileme ve `.part` + `Range: bytes=<offset>-` / `206 Partial Content` devam ettirilebilir indirmeler; `data:image/*` + saf Rust SVG Data URI çözümü, CSS `text-transform` (`uppercase|lowercase|capitalize|none`), `letter-spacing` ve `%` konum (`top`/`left`/`right`/`bottom`) ofsetleri; `anka-js` şablon dizgiler (`` `...${expr}` ``), `class`/`extends`/`super`/`new`/`this` ve `AbortController` / `AbortSignal` (`fetch(url, { signal })`); bağlama duyarlı akıllı OS imleci (`Default`/`Pointer`/`Text`), orta tık & `Ctrl+Tık` yeni sekmede açma, tam sayfa `Tab`/`Shift+Tab` + `Enter`/`Space`/`Escape` odak gezintisi ve yer imi klasörleri + satır içi başlık/klasör düzenleme/silme (`158` test — `0` hata)
- [x] **Harici Script/`@import`/Disk Önbelleği, `::before`/`::after`/Otomatik Grid/`aspect-ratio`, `Set`/`Map`/`FormData` & `#fragment`/Site Kalkanı (`v0.5.2`):** Paralel indirilip DOM sırasıyla çalışan `<script src>` (`application/ld+json` vb. veri bloklarını atlayarak), CSS `@import url(...)` zinciri ve işçiler arası kalıcı `http_cache.tsv` disk HTTP önbelleği; `::before` & `::after` sözde öğeleri (`content: "..."`), `text-overflow: ellipsis`, `repeat(auto-fit|auto-fill, minmax(...))` dinamik Grid ve CSS `aspect-ratio`; `anka-js` `for..of`/`for..in`, parçalama (destructuring), `...spread`, `el.dataset.*`, `Set`/`Map`/`FormData`/`Headers`/`Request`/`Response`, `history.pushState`/`location`/`window.scrollTo`/`scrollIntoView`; `anka-url` göreli `#fragment`/`?query` çözümleme & ağ isteksiz sayfa içi `#fragment` atlama, kalıcı site bazlı Anka Kalkan muafiyeti (`shield_exceptions.tsv`) ve Netscape `bookmarks.html` içe aktarma (`165` test — `0` hata)
- [x] **`SameSite`/LRU Önbellek, CSS `clamp()`/`grid-template-rows`/Yuvarlak Kırpma, `RegExp`/`Promise.race`/`sort`/`rAF` & Hızlı UX (`v0.5.3`):** `anka-net` `SameSite=Strict|Lax|None` (`Secure` kuralı + siteler arası yönlendirme bağlamı + 7/8 sütun geriye dönük `cookies.tsv`), `If-Modified-Since` `304` doğrulama ve `HttpCache` bellek/disk MRU→LRU + süresi dolan ölü kayıt tahliyesi; CSS `clamp()`/`min()`/`max()`, `grid-template-rows` (`px`/`fr`/`minmax`/`repeat`), `overflow-wrap: break-word` / `word-break: break-all` ve `border-radius` + `overflow: hidden` yuvarlak köşe kırpması (`clip_radius`, GTK Cairo & Win32 `CreateRoundRectRgn`); `anka-js` öz-Rust `RegExp` (`/desen/bayrak` literal + `new RegExp` + `.test`/`.exec`/`match`/`search`/`replace`/`split`), `Promise.race` & `Promise.allSettled`, `Array.sort(cmp)`/`flat`/`flatMap`, `? :` üçlü operatör + `??`, `requestAnimationFrame`/`cancelAnimationFrame` & `performance.now()`; tek tıkla ağ isteksiz `#fragment` atlama, indirme yöneticisinde canlı hız (`KB/sn`) & tahmini kalan süre (`ETA`) ve `Ctrl+G`/`F3` sonraki/önceki eşleşme kısayolları (`170` test — `0` hata)
- [x] **CSP + `SameSite` Alt Kaynak, `%` `border-radius` / `:nth-of-type` / Yapışkan Tablo, Leksikal Closure / `DocumentFragment` & Yer İmi Çubuğu (`v0.5.4`):** `anka-net` `Content-Security-Policy` (`CspPolicy`) ayrıştırma/zorunluluk (`script-src`/`style-src`/`img-src`/`connect-src`/`default-src`), alt kaynak isteklerinde `SameSite` başlatıcı host (`initiator_host`) aktarımı ve sıkılaştırılmış TCP/TLS zaman aşımları; CSS yüzdesel `border-radius` (`50%` daire/hap), `:nth-of-type`/`:first-of-type`/`:last-of-type` & kardeş seçiciler (`+` / `~`), yapışkan tablo başlığı (`<thead>`/`<tr>`/`<th>` `position: sticky`) & `vertical-align: middle`/`bottom`; `anka-js` IIFE & iş parçacığı güvenli (`Arc<Mutex<ClosureFrame>>`) leksikal kapanım (closure) kapsam zinciri, `document.createDocumentFragment()`, `Object.assign()` & `Array.prototype.findIndex()`; açılıp kapanabilir Yer İmi Çubuğu (`Ctrl+Shift+B`, `settings.tsv` kalıcılığı), İndirme Yöneticisinde `"Klasorde Ac"` (`xdg-open` / `explorer.exe /select,`) ve etkin yakınlaştırma rozeti vurgusu (`177` test — `0` hata)
- [x] **HSTS & `<meta>` CSP, `list-style`/`:checked`/Bulanık `box-shadow`, `CustomEvent`/`MutationObserver`/`structuredClone` & Sekme Arama (`v0.5.5`):** `anka-net` `Strict-Transport-Security` (`HstsStore` + `hsts.tsv` kalıcı HTTPS yükseltmesi), HTML `<meta http-equiv="Content-Security-Policy">` birleştirme (`CspPolicy::merge_policy_str`), kategorize ağ/TLS tanısal hata sayfası (`build_network_error_http`) ve işçi içi `DecodedImageLruCache`; CSS `list-style`/`list-style-type` (`none`/`disc`/`circle`/`square`/`decimal`), `:checked`/`:disabled`/`:enabled`/`:empty` sözde sınıfları ve ayrıştırılmış ofset/blur/RGBA renkli yumuşatılmış `box-shadow` (GTK Cairo çok halkalı hale & Win32 karma gölge); `anka-js` `Event`/`CustomEvent` + DOM ebeveyn zinciri kabarcıklanması (`dispatchEvent`/`removeEventListener`/`stopPropagation`), `MutationObserver` (`observe`/`disconnect`/`takeRecords`), `structuredClone()`, `Error.stack` ve derin nesne/dizi ataması (`obj.a.b = v`, `obj.a.arr.push(x)`); Hızlı Sekme Arama (`Ctrl+Shift+A` + `☰` menü, `search_open_tabs`), sağ tık `"Resmi Yeni Sekmede Ac"` ve `@bing` / `Bing` arama motoru desteği (`184` test — `0` hata)
- [x] **HTTP/2 ALPN + HPACK, Brotli/Deflate, WebSocket + EventSource & HTML5 `<canvas>` 2D (`v0.6.0`):** `anka-net` sıfır bağımlılıklı HTTP/2 frame & RFC 7541 HPACK motoru (61 statik + dinamik tablo + Huffman + `SETTINGS`/`WINDOW_UPDATE`/`PING`), OpenSSL `dlopen` ALPN (`h2`/`http/1.1`) el sıkışması ve aynı köken paralel akış çoklaması, Brotli (`Content-Encoding: br` — `libbrotlidec.so.1` `dlopen` + saf Rust RFC 7932 sıkıştırılmamış blok yedeği) & `deflate` (`zlib`/raw) açma, RFC 6455 non-blocking `WebSocket` (`ws://`/`wss://`, SHA-1 el sıkışma, maskeli frame, parçalı birleştirme, `Ping→Pong`) & WHATWG `EventSource` (`sse.rs`, çok satırlı olay + chunked akış); `anka-js` `new WebSocket(...)` / `new EventSource(...)` + `JsRealtimeBridge` köprüsü (`AnkaNetRealtimeBridge` + `connect-src` CSP / Anka Kalkan denetimi + `anka.local/yanki` & `olay-akisi` canlı demoları) ve HTML5 `<canvas>` 2D (`CanvasSurface`, `fillRect`/`strokeRect`/`clearRect`, `arc`/`quadraticCurveTo`/`beginPath`/`fill`/`stroke`, `createLinearGradient`, `save`/`restore`/`translate`/`scale`/`rotate`/`setTransform`, 5x7 piksel `fillText`/`strokeText`, `toDataURL` 32-bit BMP); `anka-layout` + `anka-browser` + GTK Cairo / Win32 `StretchDIBits` / IPC canlı `<canvas>` çizim boru hattı (`198` test — `0` hata)
- [x] **Paket 2 — Medya, Kalıcı HTTP/2 Havuzu, CSS `:has`/`@keyframes` & Yerel Arama (`v0.7.0`):** Kalıcı `H2Session` havuzu + `GOAWAY`/`RST_STREAM`, RFC 7692 `permessage-deflate`, DNS ön-çözümleme + ağ telemetrisi; `:has(...)`, `::selection`, `rowspan`+`colspan` 2D tablo, `@keyframes` + `transition`; `<canvas>` `drawImage`/`ellipse`/`globalAlpha`, çok duraklı `linear-gradient(...)`, `<audio>`/`<video>` kontrol çubuğu + WAV süre ayrıştırıcı; `DOMParser`, `TextEncoder`/`TextDecoder`, `crypto`, `BroadcastChannel` (IPC) ve `http://anka.local/ara` yerel HTML ters indeks arama motoru.

---

## 🛠️ Derleme ve Test (Quick Start)

Projeyi yerel ortamınızda derlemek ve tüm modüllerin birim testlerini çalıştırmak için **Rust (`cargo`)** kurulu olması yeterlidir:

```bash
# Depoyu klonlayın
git clone https://github.com/EkremTezcanSaridag/anka-browser.git
cd anka-browser

# Tüm çalışma alanını kontrol edin
cargo check

# Tüm modüllerin birim testlerini çalıştırın (anka-url, anka-net, anka-html, anka-css, anka-layout, anka-paint, anka-js, anka-browser)
cargo test --workspace

# Dahili karşılama sayfasıyla motoru çalıştırın
cargo run

# Gerçek bir web sitesine (örn: CERN - Dünyanın ilk web sitesi) bağlanıp 6 istasyondan geçirerek çizin
cargo run -- http://info.cern.ch
```

---

## 🤝 Katkıda Bulunma (Contributing)

**Anka**, açık kaynak topluluğunun gücüyle büyümek üzere tasarlanmıştır! Sıfırdan bir tarayıcı motoru yazmak yüzlerce küçük ve bağımsız parçadan oluşur:
- Yeni bir CSS özelliğinin eklenmesi,
- HTML ayrıştırıcıdaki bir uç durumun (edge-case) çözülmesi,
- Birim testlerinin (unit tests) yazılması veya dokümantasyonun geliştirilmesi.

Projeye katkıda bulunmak için **Issues** sekmesindeki `good first issue` etiketli görevlere göz atabilir, tartışmalara katılabilir ve Pull Request gönderebilirsiniz.

---

## 📄 Lisans

Bu proje açık kaynaklıdır. Lisans detayları repo içerisinde yer almaktadır.
