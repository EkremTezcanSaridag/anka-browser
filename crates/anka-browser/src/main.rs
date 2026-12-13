// Anka Browser - Ana Tarayıcı Uygulaması (7 İstasyonlu Telek Engine + Linux/Windows GUI)

use std::collections::{BTreeMap, HashMap, VecDeque};

use anka_css::{CssRule, KeyframesRule, extract_css_imports, parse_stylesheet};
use anka_html::{
    DomNode, NodeType, ScriptSource, extract_favicon_href, extract_script_sources,
    extract_styles, extract_stylesheet_links, extract_title, parse_html,
};
use anka_js::{JsRuntime, parse_wav_duration_ms};
use anka_layout::{
    LayoutBox, apply_keyframes_at_time, compute_layout, compute_layout_full,
    resolve_body_background_for_viewport,
};
use anka_net::{
    HttpCache, NetError,
    csp::{CspDirective, CspPolicy},
    fetch_many_cached_with_context, fetch_request, fetch_request_with_context, fetch_with_cache,
    parse_http_response, prefetch_dns_hosts,
    shield::{self, ShieldStats},
};
use anka_paint::{DecodedImage, PaintCommand, RgbColor, build_display_list};
use anka_url::Url;

#[cfg(any(windows, target_os = "linux", test))]
mod browser_state;

mod process_ipc;
mod realtime_bridge;
pub mod search_index;

#[cfg(windows)]
mod win32_gui;

#[cfg(target_os = "linux")]
mod linux_gui;

/// Sekme işçisi yaşam döngüsü boyunca tekrar eden `<img>` çözümlerini atlayan sınırlı LRU piksel önbelleği:
#[derive(Clone)]
pub struct DecodedImageLruCache {
    entries: HashMap<(String, u64), DecodedImage>,
    order: VecDeque<(String, u64)>,
    max_entries: usize,
    pub hits: u64,
}

impl Default for DecodedImageLruCache {
    fn default() -> Self {
        Self::new(48)
    }
}

impl DecodedImageLruCache {
    pub fn new(max_entries: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            max_entries: max_entries.max(4),
            hits: 0,
        }
    }

    pub fn hash_bytes(bytes: &[u8]) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x100000001b3);
        }
        h
    }

    pub fn get_cached(&mut self, src: &str, raw_hash: u64) -> Option<DecodedImage> {
        let key = (src.to_string(), raw_hash);
        let img = self.entries.get(&key)?.clone();
        self.order.retain(|k| k != &key);
        self.order.push_back(key);
        self.hits += 1;
        Some(img)
    }

    pub fn insert(&mut self, src: &str, raw_hash: u64, img: DecodedImage) {
        let key = (src.to_string(), raw_hash);
        if self.entries.contains_key(&key) {
            self.order.retain(|k| k != &key);
        } else if self.entries.len() >= self.max_entries
            && let Some(evict_k) = self.order.pop_front()
        {
            self.entries.remove(&evict_k);
        }
        self.entries.insert(key.clone(), img);
        self.order.push_back(key);
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Çok duraklı `linear-gradient` renk durakları arasında doğrusal enterpolasyon yapar.
#[allow(dead_code)]
pub(crate) fn interpolate_gradient_stops(
    stops: &[(u16, RgbColor)],
    fallback: (RgbColor, RgbColor),
    t: f64,
) -> RgbColor {
    let clamped = t.clamp(0.0, 1.0);
    if stops.len() >= 2 {
        let pos = (clamped * 1000.0).round() as u16;
        if pos <= stops[0].0 {
            return stops[0].1;
        }
        for win in stops.windows(2) {
            let (p0, c0) = win[0];
            let (p1, c1) = win[1];
            if pos <= p1 {
                let span = f64::from(p1.saturating_sub(p0).max(1));
                let local_t = f64::from(pos.saturating_sub(p0)) / span;
                return RgbColor {
                    r: (c0.r as f64 + (c1.r as f64 - c0.r as f64) * local_t)
                        .round()
                        .clamp(0.0, 255.0) as u8,
                    g: (c0.g as f64 + (c1.g as f64 - c0.g as f64) * local_t)
                        .round()
                        .clamp(0.0, 255.0) as u8,
                    b: (c0.b as f64 + (c1.b as f64 - c0.b as f64) * local_t)
                        .round()
                        .clamp(0.0, 255.0) as u8,
                };
            }
        }
        return stops[stops.len() - 1].1;
    }
    let (c1, c2) = fallback;
    RgbColor {
        r: (c1.r as f64 + (c2.r as f64 - c1.r as f64) * clamped)
            .round()
            .clamp(0.0, 255.0) as u8,
        g: (c1.g as f64 + (c2.g as f64 - c1.g as f64) * clamped)
            .round()
            .clamp(0.0, 255.0) as u8,
        b: (c1.b as f64 + (c2.b as f64 - c1.b as f64) * clamped)
            .round()
            .clamp(0.0, 255.0) as u8,
    }
}

/// Bir sayfanın 7 istasyondan geçtikten sonraki canlı belgesi (`LoadedPage`):
/// - DOM ağacını, CSS kurallarını, görsel önbelleğini ve canlı JavaScript ortamını saklar!
/// - Böylece kullanıcı bir `<button onclick="...">` butonuna bastığında internetten tekrar
///   indirme yapmadan doğrudan bellekteki DOM'u değiştirip sayfayı anında yeniden çizer!
#[derive(Clone)]
pub struct LoadedPage {
    pub parsed_url: Option<Url>,
    pub dom: Option<DomNode>,
    pub css_rules: Vec<CssRule>,
    pub js_runtime: JsRuntime,
    pub image_cache: HashMap<String, DecodedImage>,
    pub page_title: Option<String>,
    pub page_bg: Option<RgbColor>,
    pub status_message: String,
    pub display_list: Vec<PaintCommand>,
    pub status_code: u16,
    pub body_len: usize,
    pub shield_stats: ShieldStats,
    pub set_cookies: Vec<String>,
    pub shield_enabled: bool,
    pub from_cache: bool,
    pub cache_hits: u64,
    pub favicon_href: Option<String>,
    pub scroll_offsets: HashMap<String, i32>,
    pub anchors: Vec<(String, u32)>,
    pub pending_history_url: Option<String>,
    pub pending_scroll_y: Option<i32>,
    pub csp_policy: CspPolicy,
    pub strict_transport_security: Option<String>,
    pub keyframes: Vec<KeyframesRule>,
    pub anim_elapsed_ms: u64,
    pub has_active_animation: bool,
}

impl LoadedPage {
    /// Hata durumunda boş bir sayfa nesnesi oluşturur.
    fn error(message: String) -> Self {
        Self {
            parsed_url: None,
            dom: None,
            css_rules: Vec::new(),
            js_runtime: JsRuntime::new(),
            image_cache: HashMap::new(),
            page_title: None,
            page_bg: None,
            status_message: message,
            display_list: Vec::new(),
            status_code: 0,
            body_len: 0,
            shield_stats: ShieldStats::default(),
            set_cookies: Vec::new(),
            shield_enabled: true,
            from_cache: false,
            cache_hits: 0,
            favicon_href: None,
            scroll_offsets: HashMap::new(),
            anchors: Vec::new(),
            pending_history_url: None,
            pending_scroll_y: None,
            csp_policy: CspPolicy::empty(),
            strict_transport_security: None,
            keyframes: Vec::new(),
            anim_elapsed_ms: 0,
            has_active_animation: false,
        }
    }

    pub fn collect_js_side_effects(&mut self) {
        if let Some(new_url) = self.js_runtime.pending_history_url.take() {
            if let Ok(parsed) = Url::parse(&new_url) {
                self.parsed_url = Some(parsed);
            }
            self.pending_history_url = Some(new_url);
        }
        if let Some(sy) = self.js_runtime.pending_scroll_y.take() {
            self.pending_scroll_y = Some(sy);
        }
        if let Some(tgt) = self.js_runtime.pending_scroll_target.take() {
            let needle = tgt.strip_prefix("created:").unwrap_or(&tgt);
            if let Some((_, y)) = self.anchors.iter().find(|(k, _)| k == needle) {
                self.pending_scroll_y = Some((*y as i32 - 16).max(0));
            }
        }
    }

    /// İç `overflow: auto | scroll` kapsayıcısını dikey kaydırıp sayfayı yeniden çizer.
    pub fn scroll_box(&mut self, key: &str, delta_y: i32, viewport_width: u32) -> bool {
        let Some(max_scroll) = self
            .display_list
            .iter()
            .find(|c| c.scroll_key.as_deref() == Some(key) && c.scroll_max_y > 0)
            .map(|c| c.scroll_max_y as i32)
        else {
            return false;
        };
        let cur = self.scroll_offsets.get(key).copied().unwrap_or(0);
        let next = (cur + delta_y).clamp(0, max_scroll);
        if next == cur {
            return false;
        }
        self.scroll_offsets.insert(key.to_string(), next);
        self.re_render(viewport_width);
        true
    }

    /// Mevcut canlı DOM ağacı (`self.dom`) değiştiğinde (örneğin bir `onclick` JS kodu çalıştığında)
    /// ağa tekrar gitmeden yalnızca `anka-layout -> anka-paint` aşamasını ışık hızında yeniden çalıştırır!
    pub fn re_render(&mut self, viewport_width: u32) {
        for (src, img) in &self.image_cache {
            self.js_runtime
                .register_image_pixels(src, img.width, img.height, img.rgba.clone());
        }
        if let Some(dom) = self.dom.as_mut() {
            self.js_runtime.ensure_media_ids(dom);
        }
        let Some(dom) = &self.dom else {
            return;
        };

        // `document.title` JS tarafından değiştirildiyse onu öncelikli kullan:
        self.page_title = self
            .js_runtime
            .document_title
            .clone()
            .or_else(|| extract_title(dom));

        let image_sizes: HashMap<String, (u32, u32)> = self
            .image_cache
            .iter()
            .map(|(k, img)| (k.clone(), (img.width, img.height)))
            .collect();
        let (mut yerlesim_kutulari, anchors) = compute_layout_full(
            dom,
            &self.css_rules,
            viewport_width,
            &image_sizes,
            &self.scroll_offsets,
        );
        if !self.keyframes.is_empty() {
            apply_keyframes_at_time(&mut yerlesim_kutulari, &self.keyframes, self.anim_elapsed_ms);
        }
        self.has_active_animation = !self.keyframes.is_empty()
            && yerlesim_kutulari.iter().any(|b| {
                b.anim_name.as_ref().is_some_and(|n| {
                    self.keyframes.iter().any(|k| k.name == *n)
                        && (b.anim_infinite || self.anim_elapsed_ms < u64::from(b.anim_duration_ms))
                })
            });
        self.anchors = anchors;
        self.page_bg = resolve_body_background_for_viewport(dom, &self.css_rules, viewport_width)
            .and_then(|bg| RgbColor::try_from_css(&bg));
        let mut cizim_listesi = build_display_list(&yerlesim_kutulari);

        // Görselleri ve canlı HTML5 `<canvas>` yüzeylerini önbellekten / JS motorundan bağla!
        // (`svg://` görselleri `build_display_list` içinde rasterleştirildiği için `komut.image.is_none()` korunur)
        for komut in &mut cizim_listesi {
            if let Some(src) = &komut.image_src {
                if let Some(cid) = src.strip_prefix("canvas://") {
                    if let Some((cw, ch, rgba)) = self.js_runtime.get_canvas_bitmap(cid) {
                        komut.image = Some(DecodedImage {
                            width: cw,
                            height: ch,
                            rgba,
                        });
                    }
                    continue;
                }
                if let Some(cached) = self.image_cache.get(src) {
                    komut.image = Some(cached.clone());
                } else if komut.image.is_none() && src.contains("anka-logo") {
                    let banner = DecodedImage::generate_anka_banner(komut.width, komut.height);
                    self.image_cache.insert(src.clone(), banner.clone());
                    komut.image = Some(banner);
                }
            }
        }

        self.display_list = cizim_listesi;
        self.collect_js_side_effects();
        self.refresh_status_message();
    }

    /// Mevcut yüklenen sayfanın üst bilgi/önbellek/kalkan/JS durum satırını yeniden hesaplar
    /// (yerleşimi tekrar çalıştırmadan `status_message` alanını günceller).
    pub fn refresh_status_message(&mut self) {
        let protokol_etiketi = match self.parsed_url.as_ref().map(|u| u.scheme.as_str()) {
            Some("https") => "HTTPS/TLS",
            Some("file") => "FILE",
            _ => "HTTP",
        };

        let onbellek_notu = if self.from_cache {
            format!(" | 304 Onbellek (Hits: {})", self.cache_hits)
        } else if self.cache_hits > 0 {
            format!(" | Cache Hits: {}", self.cache_hits)
        } else {
            String::new()
        };

        let js_notu = if let Some(son_log) = self.js_runtime.logs.last() {
            format!(" | JS: {son_log}")
        } else {
            String::new()
        };

        let kalkan_notu = if self.shield_stats.total_blocked() > 0 {
            format!(" | Kalkan: {} engellendi", self.shield_stats.total_blocked())
        } else {
            String::new()
        };

        self.status_message = format!(
            "{} {} | {} bayt | {} kutu | Telek Engine v0.7.0{}{}{}",
            protokol_etiketi,
            self.status_code,
            self.body_len,
            self.display_list.len(),
            onbellek_notu,
            kalkan_notu,
            js_notu
        );
    }

    /// Bekleyen vadesi dolan `setTimeout(...)` zamanlayıcılarını ve onların tetiklediği `fetch(...)`
    /// görevlerini (zincirleme çağrılar dahil, sınırlı döngüyle) yürütür.
    pub fn pump_async_tasks(&mut self, elapsed_ms: u64) -> bool {
        let mut changed = false;
        let mut first_pass = true;
        if self.has_active_animation && elapsed_ms > 0 {
            self.anim_elapsed_ms = self.anim_elapsed_ms.saturating_add(elapsed_ms);
            changed = true;
        }

        for _ in 0..8 {
            let mut step_changed = false;
            let dt = if first_pass { elapsed_ms } else { 0 };
            first_pass = false;

            let prev_canvas_rev = self.js_runtime.canvas_revision_sum();
            if let Some(dom) = self.dom.as_mut()
                && self.js_runtime.tick_timers(dom, dt) > 0
            {
                step_changed = true;
            }
            if self.js_runtime.canvas_revision_sum() != prev_canvas_rev {
                step_changed = true;
            }

            let fetches = std::mem::take(&mut self.js_runtime.pending_fetches);
            for task in fetches {
                if self.js_runtime.is_fetch_aborted(&task) {
                    if let Some(dom) = self.dom.as_mut() {
                        let reason = self.js_runtime.abort_reason_for(&task);
                        self.js_runtime.reject_fetch_task(&task, reason, dom);
                        step_changed = true;
                    }
                    continue;
                }
                let resolved_url = self
                    .parsed_url
                    .as_ref()
                    .and_then(|base| base.resolve(&task.url).ok())
                    .or_else(|| Url::parse(&normalize_address(&task.url)).ok());
                let status_text_for = |st: u16| -> String {
                    match st {
                        200 => "OK",
                        201 => "Created",
                        204 => "No Content",
                        304 => "Not Modified",
                        400 => "Bad Request",
                        401 => "Unauthorized",
                        403 => "Forbidden",
                        404 => "Not Found",
                        500 => "Internal Server Error",
                        _ => "",
                    }
                    .to_string()
                };
                let (yanit_metin, status, status_text, ok) = match resolved_url {
                    Some(u) if u.host == "anka.local" && u.path == "/api-yankila" => {
                        let json_esc = |s: &str| {
                            s.replace('\\', "\\\\")
                                .replace('"', "\\\"")
                                .replace('\n', "\\n")
                                .replace('\r', "\\r")
                        };
                        let hdr_val = task
                            .headers
                            .first()
                            .map(|(k, v)| format!("{k}={v}"))
                            .unwrap_or_default();
                        let echo = format!(
                            "{{\"method\":\"{}\",\"body\":\"{}\",\"header\":\"{}\",\"header_count\":{}}}",
                            json_esc(&task.method),
                            json_esc(task.body.as_deref().unwrap_or("")),
                            json_esc(&hdr_val),
                            task.headers.len()
                        );
                        (echo, 200, status_text_for(200), true)
                    }
                    Some(u) if u.host == "anka.local" => {
                        let raw = dahili_anka_local_http(
                            &u,
                            &task.method,
                            task.body.as_deref(),
                            None,
                        );
                        match parse_http_response(&raw) {
                            Ok(r) => {
                                let st = r.status_code;
                                (r.body, st, status_text_for(st), (200..300).contains(&st))
                            }
                            Err(_) => ("Hata".to_string(), 500, "Error".to_string(), false),
                        }
                    }
                    Some(u) => {
                        let csp_blocked = self.parsed_url.as_ref().is_some_and(|doc_u| {
                            !self.csp_policy.allows_url(CspDirective::ConnectSrc, &u, doc_u)
                        });
                        if csp_blocked {
                            self.js_runtime
                                .logs
                                .push(format!("CSP connect-src engellendi: {}", u.host));
                            (
                                format!("CSP engelledi ({})", u.host),
                                0,
                                "Blocked By CSP".to_string(),
                                false,
                            )
                        } else {
                            let header_refs: Vec<(&str, &str)> = task
                                .headers
                                .iter()
                                .map(|(k, v)| (k.as_str(), v.as_str()))
                                .collect();
                            let ini_host = self.parsed_url.as_ref().map(|p| p.host.as_str());
                            match fetch_request_with_context(
                                &u,
                                &task.method,
                                task.body.as_deref(),
                                None,
                                None,
                                self.shield_enabled,
                                &header_refs,
                                ini_host,
                                false,
                                Some(std::time::Duration::from_secs(6)),
                            ) {
                                Ok(resp) => {
                                    let st = resp.status_code;
                                    (
                                        resp.body,
                                        st,
                                        status_text_for(st),
                                        (200..300).contains(&st),
                                    )
                                }
                                Err(NetError::BlockedByShield(host)) => {
                                    self.shield_stats.record_request(&host);
                                    (
                                        format!("Engellendi ({host})"),
                                        403,
                                        "Blocked By Shield".to_string(),
                                        false,
                                    )
                                }
                                Err(e) => (
                                    format!("Ag hatasi: {e:?}"),
                                    0,
                                    "Network Error".to_string(),
                                    false,
                                ),
                            }
                        }
                    }
                    None => (
                        format!("Gecersiz URL: {}", task.url),
                        0,
                        "Invalid URL".to_string(),
                        false,
                    ),
                };
                if let Some(dom) = self.dom.as_mut() {
                    if status == 0 {
                        let err_val = anka_js::JsValue::Object(std::collections::BTreeMap::from([
                            (
                                "name".to_string(),
                                anka_js::JsValue::Str("TypeError".to_string()),
                            ),
                            ("message".to_string(), anka_js::JsValue::Str(yanit_metin)),
                        ]));
                        self.js_runtime.reject_fetch_task(&task, err_val, dom);
                    } else {
                        self.js_runtime.complete_fetch_task(
                            &task,
                            anka_js::JsValue::FetchResponse {
                                body: yanit_metin,
                                status,
                                status_text,
                                ok,
                            },
                            dom,
                        );
                    }
                    step_changed = true;
                }
            }

            if !step_changed {
                break;
            }
            changed = true;
            if self.js_runtime.pending_fetches.is_empty()
                && !self
                    .js_runtime
                    .pending_timers
                    .iter()
                    .any(|t| t.delay_ms == 0)
            {
                break;
            }
        }
        changed
    }

    /// Kullanıcının tıkladığı bir öğedeki `onclick="..."` JavaScript kodunu canlı çalıştırır
    /// ve değişen DOM'u yeniden çizer!
    pub fn run_inline_js(&mut self, js_code: &str, viewport_width: u32) {
        if let Some(dom) = self.dom.as_mut() {
            self.js_runtime.eval(js_code, dom);
        }
        let _ = self.pump_async_tasks(0);
        self.re_render(viewport_width);
    }

    /// Sayfadaki tüm `<select>` öğelerinin seçenek listesini ve aktif indeksini (`(ord, labels, active)`) döndürür.
    pub fn collect_select_menus(&self) -> Vec<(usize, Vec<String>, usize)> {
        fn walk_selects(node: &DomNode, out: &mut Vec<(usize, Vec<String>, usize)>) {
            if let NodeType::Element(tag) = &node.node_type {
                if matches!(
                    tag.as_str(),
                    "head" | "style" | "script" | "title" | "noscript" | "template" | "datalist"
                ) || node.get_attribute("hidden").is_some()
                {
                    return;
                }
                if tag == "select" {
                    let ord = out.len();
                    let mut opts = Vec::new();
                    let mut active_idx = 0usize;
                    let mut found_selected = false;
                    fn collect_opts(
                        n: &DomNode,
                        opts: &mut Vec<String>,
                        active_idx: &mut usize,
                        found_selected: &mut bool,
                    ) {
                        if let NodeType::Element(t) = &n.node_type
                            && t == "option"
                        {
                            let txt = n.get_text().trim().to_string();
                            if !txt.is_empty() {
                                if !*found_selected && n.get_attribute("selected").is_some() {
                                    *active_idx = opts.len();
                                    *found_selected = true;
                                }
                                opts.push(txt);
                            }
                            return;
                        }
                        for ch in &n.children {
                            collect_opts(ch, opts, active_idx, found_selected);
                        }
                    }
                    collect_opts(node, &mut opts, &mut active_idx, &mut found_selected);
                    out.push((ord, opts, active_idx));
                    return;
                }
            }
            for ch in &node.children {
                walk_selects(ch, out);
            }
        }
        let mut res = Vec::new();
        if let Some(dom) = &self.dom {
            walk_selects(dom, &mut res);
        }
        res
    }

    /// Canlı DOM üzerindeki `<input type="checkbox">`, `<input type="radio">` veya `<select>` kontrolünü günceller.
    pub fn interact_control(
        &mut self,
        viewport_width: u32,
        target_tag: &str,
        ordinal: usize,
        opt_idx: i32,
    ) -> bool {
        fn is_hidden_branch(node: &DomNode, tag: &str) -> bool {
            matches!(
                tag,
                "head" | "style" | "script" | "title" | "noscript" | "template" | "datalist"
            ) || node.get_attribute("hidden").is_some()
        }
        fn collect_option_nodes<'a>(node: &'a mut DomNode, out: &mut Vec<&'a mut DomNode>) {
            let is_opt = matches!(&node.node_type, NodeType::Element(t) if t == "option");
            if is_opt {
                if !node.get_text().trim().is_empty() {
                    out.push(node);
                }
                return;
            }
            for ch in &mut node.children {
                collect_option_nodes(ch, out);
            }
        }

        let Some(dom) = self.dom.as_mut() else {
            return false;
        };

        if target_tag == "media_play" || target_tag == "media_mute" {
            fn nth_media_ref(node: &DomNode, ord: usize, count: &mut usize) -> Option<String> {
                if let NodeType::Element(tag) = &node.node_type
                    && (tag.eq_ignore_ascii_case("audio") || tag.eq_ignore_ascii_case("video"))
                    && node.get_attribute("controls").is_some()
                {
                    if *count == ord {
                        return node
                            .get_attribute("id")
                            .filter(|v| !v.trim().is_empty())
                            .map(str::to_string)
                            .or_else(|| {
                                node.get_attribute("data-anka-ref")
                                    .map(|r| format!("created:{}", r.trim()))
                            })
                            .or_else(|| {
                                node.get_attribute("data-anka-media")
                                    .map(|m| format!("media:{}", m.trim()))
                            });
                    }
                    *count += 1;
                }
                for ch in &node.children {
                    if let Some(found) = nth_media_ref(ch, ord, count) {
                        return Some(found);
                    }
                }
                None
            }
            self.js_runtime.ensure_media_ids(dom);
            let mut cnt = 0usize;
            if let Some(mref) = nth_media_ref(dom, ordinal, &mut cnt) {
                if target_tag == "media_play" {
                    let _ = self.js_runtime.toggle_media_play(dom, &mref);
                } else {
                    let _ = self.js_runtime.toggle_media_mute(dom, &mref);
                }
                let _ = self.pump_async_tasks(0);
                self.re_render(viewport_width);
                return true;
            }
            return false;
        }

        let mut changed_js: Option<String> = None;

        if target_tag == "radio" {
            fn find_radio_name(
                node: &DomNode,
                ord: usize,
                counter: &mut usize,
            ) -> Option<Option<String>> {
                if let NodeType::Element(tag) = &node.node_type {
                    if is_hidden_branch(node, tag) {
                        return None;
                    }
                    if tag == "input"
                        && node
                            .get_attribute("type")
                            .is_some_and(|t| t.trim().eq_ignore_ascii_case("radio"))
                    {
                        if *counter == ord {
                            return Some(
                                node.get_attribute("name")
                                    .map(|s| s.trim().to_string())
                                    .filter(|s| !s.is_empty()),
                            );
                        }
                        *counter += 1;
                    }
                }
                for ch in &node.children {
                    if let Some(found) = find_radio_name(ch, ord, counter) {
                        return Some(found);
                    }
                }
                None
            }
            let mut c = 0usize;
            let Some(radio_group_name) = find_radio_name(dom, ordinal, &mut c) else {
                return false;
            };
            if let Some(ref gname) = radio_group_name {
                fn clear_radio_group(node: &mut DomNode, group: &str) {
                    if let NodeType::Element(tag) = &node.node_type {
                        if is_hidden_branch(node, tag) {
                            return;
                        }
                        if tag == "input"
                            && node
                                .get_attribute("type")
                                .is_some_and(|t| t.trim().eq_ignore_ascii_case("radio"))
                            && node
                                .get_attribute("name")
                                .is_some_and(|n| n.trim() == group)
                        {
                            node.remove_attribute("checked");
                        }
                    }
                    for ch in &mut node.children {
                        clear_radio_group(ch, group);
                    }
                }
                clear_radio_group(dom, gname);
            }
        }

        fn mutate_target(
            node: &mut DomNode,
            target_tag: &str,
            ord: usize,
            opt_idx: i32,
            counter: &mut usize,
            out_js: &mut Option<String>,
        ) -> bool {
            if let NodeType::Element(tag) = &node.node_type {
                if is_hidden_branch(node, tag) {
                    return false;
                }
                let matches_ctrl = match target_tag {
                    "checkbox" => {
                        tag == "input"
                            && node
                                .get_attribute("type")
                                .is_some_and(|t| t.trim().eq_ignore_ascii_case("checkbox"))
                    }
                    "radio" => {
                        tag == "input"
                            && node
                                .get_attribute("type")
                                .is_some_and(|t| t.trim().eq_ignore_ascii_case("radio"))
                    }
                    "select" => tag == "select",
                    "details_summary" => tag == "details",
                    _ => false,
                };
                if matches_ctrl {
                    if *counter == ord {
                        if target_tag == "checkbox" {
                            if node.get_attribute("checked").is_some() {
                                node.remove_attribute("checked");
                            } else {
                                node.set_attribute("checked", "checked");
                            }
                        } else if target_tag == "radio" {
                            node.set_attribute("checked", "checked");
                        } else if target_tag == "details_summary" {
                            if node.get_attribute("open").is_some() {
                                node.remove_attribute("open");
                            } else {
                                node.set_attribute("open", "open");
                            }
                        } else if target_tag == "select" {
                            let mut opts = Vec::new();
                            collect_option_nodes(node, &mut opts);
                            if !opts.is_empty() {
                                let cur_idx = opts
                                    .iter()
                                    .position(|o| o.get_attribute("selected").is_some())
                                    .unwrap_or(0);
                                let next_idx = if opt_idx >= 0 {
                                    (opt_idx as usize).min(opts.len() - 1)
                                } else {
                                    (cur_idx + 1) % opts.len()
                                };
                                for (i, opt) in opts.into_iter().enumerate() {
                                    if i == next_idx {
                                        opt.set_attribute("selected", "selected");
                                    } else {
                                        opt.remove_attribute("selected");
                                    }
                                }
                            }
                        }
                        *out_js = node
                            .get_attribute("ontoggle")
                            .or_else(|| node.get_attribute("onchange"))
                            .or_else(|| node.get_attribute("oninput"))
                            .or_else(|| node.get_attribute("onclick"))
                            .map(str::to_string);
                        return true;
                    }
                    *counter += 1;
                }
            }
            for ch in &mut node.children {
                if mutate_target(ch, target_tag, ord, opt_idx, counter, out_js) {
                    return true;
                }
            }
            false
        }

        let mut counter = 0usize;
        if !mutate_target(dom, target_tag, ordinal, opt_idx, &mut counter, &mut changed_js) {
            return false;
        }
        if let Some(js) = changed_js
            && let Some(dom_mut) = self.dom.as_mut()
        {
            self.js_runtime.eval(&js, dom_mut);
        }
        let _ = self.pump_async_tasks(0);
        self.re_render(viewport_width);
        true
    }

    fn update_dom_field_and_events(
        node: &mut DomNode,
        target_name: &str,
        new_val: Option<&str>,
    ) -> Option<(Option<String>, Option<String>, Option<String>)> {
        if let NodeType::Element(tag) = &node.node_type {
            if tag == "input" {
                let t = node
                    .get_attribute("type")
                    .unwrap_or("text")
                    .trim()
                    .to_ascii_lowercase();
                if !matches!(t.as_str(), "checkbox" | "radio" | "submit" | "button" | "hidden") {
                    let name = node
                        .get_attribute("name")
                        .map(|n| n.trim().to_string())
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| "q".to_string());
                    if name == target_name {
                        if let Some(val) = new_val {
                            node.set_attribute("value", val);
                        }
                        return Some((
                            node.get_attribute("onkeydown").map(str::to_string),
                            node.get_attribute("onkeyup").map(str::to_string),
                            node.get_attribute("oninput").map(str::to_string),
                        ));
                    }
                }
            } else if tag == "textarea" {
                let name = node
                    .get_attribute("name")
                    .map(|n| n.trim().to_string())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| "mesaj".to_string());
                if name == target_name {
                    if let Some(val) = new_val {
                        node.set_text(val);
                    }
                    return Some((
                        node.get_attribute("onkeydown").map(str::to_string),
                        node.get_attribute("onkeyup").map(str::to_string),
                        node.get_attribute("oninput").map(str::to_string),
                    ));
                }
            }
        }
        for ch in &mut node.children {
            if let Some(found) = Self::update_dom_field_and_events(ch, target_name, new_val) {
                return Some(found);
            }
        }
        None
    }

    /// Odaklı metin `<input>` / `<textarea>` değeri değiştiğinde canlı DOM'u günceller ve `oninput` olayını yürütür.
    pub fn dispatch_input_value(
        &mut self,
        input_name: &str,
        new_value: &str,
        viewport_width: u32,
    ) -> bool {
        let Some(dom) = self.dom.as_mut() else {
            return false;
        };
        let Some((_, _, oninput_opt)) =
            Self::update_dom_field_and_events(dom, input_name, Some(new_value))
        else {
            return false;
        };
        if let Some(js) = oninput_opt
            && let Some(dom_mut) = self.dom.as_mut()
        {
            self.js_runtime
                .invoke_event_handler("input", &js, None, Some(new_value), dom_mut);
        }
        let _ = self.pump_async_tasks(0);
        self.re_render(viewport_width);
        true
    }

    /// Klavye tuş olaylarını (`keydown` -> `preventDefault` kontrolü -> değer güncelleme -> `input` -> `keyup`) yürütür.
    /// `event.preventDefault()` çağrıldıysa veya `false` döndüyse `true` döner.
    pub fn dispatch_key_input(
        &mut self,
        input_name: &str,
        key_name: &str,
        candidate_val: &str,
        run_input: bool,
        viewport_width: u32,
    ) -> bool {
        let Some(dom) = self.dom.as_mut() else {
            return false;
        };
        let Some((onkeydown_opt, onkeyup_opt, oninput_opt)) =
            Self::update_dom_field_and_events(dom, input_name, None)
        else {
            return false;
        };
        if let Some(kd) = onkeydown_opt
            && let Some(dom_mut) = self.dom.as_mut()
            && self.js_runtime.invoke_event_handler(
                "keydown",
                &kd,
                Some(key_name),
                Some(candidate_val),
                dom_mut,
            )
        {
            let _ = self.pump_async_tasks(0);
            self.re_render(viewport_width);
            return true;
        }
        if let Some(dom_mut) = self.dom.as_mut() {
            let _ = Self::update_dom_field_and_events(dom_mut, input_name, Some(candidate_val));
        }
        if run_input
            && let Some(oi) = oninput_opt
            && let Some(dom_mut) = self.dom.as_mut()
        {
            self.js_runtime.invoke_event_handler(
                "input",
                &oi,
                Some(key_name),
                Some(candidate_val),
                dom_mut,
            );
        }
        if let Some(ku) = onkeyup_opt
            && let Some(dom_mut) = self.dom.as_mut()
        {
            self.js_runtime.invoke_event_handler(
                "keyup",
                &ku,
                Some(key_name),
                Some(candidate_val),
                dom_mut,
            );
        }
        let _ = self.pump_async_tasks(0);
        self.re_render(viewport_width);
        false
    }

    /// `<form>` içindeki canlı alanları (`<input>`, `<textarea>`) senkronize edip `onsubmit` olayını yürütür.
    /// `event.preventDefault()` veya `return false` verildiyse `true` döner (gezinmeyi durdurur).
    pub fn dispatch_form_submit(
        &mut self,
        action: &str,
        fields: &[(String, String)],
        viewport_width: u32,
    ) -> bool {
        fn sync_form_children(node: &mut DomNode, fields: &[(String, String)]) {
            if let NodeType::Element(tag) = &node.node_type {
                if tag == "input" {
                    let t = node
                        .get_attribute("type")
                        .unwrap_or("text")
                        .trim()
                        .to_ascii_lowercase();
                    if !matches!(t.as_str(), "checkbox" | "radio" | "submit" | "button" | "hidden")
                    {
                        let name = node
                            .get_attribute("name")
                            .map(|n| n.trim().to_string())
                            .filter(|n| !n.is_empty())
                            .unwrap_or_else(|| "q".to_string());
                        if let Some((_, val)) = fields.iter().rfind(|(k, _)| k == &name) {
                            node.set_attribute("value", val);
                        }
                    }
                } else if tag == "textarea" {
                    let name = node
                        .get_attribute("name")
                        .map(|n| n.trim().to_string())
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| "mesaj".to_string());
                    if let Some((_, val)) = fields.iter().rfind(|(k, _)| k == &name) {
                        node.set_text(val);
                    }
                }
            }
            for ch in &mut node.children {
                sync_form_children(ch, fields);
            }
        }

        fn find_form_and_sync(
            node: &mut DomNode,
            target_action: &str,
            fields: &[(String, String)],
        ) -> Option<Option<String>> {
            if let NodeType::Element(tag) = &node.node_type
                && tag == "form"
            {
                let a = node.get_attribute("action").unwrap_or("").trim();
                if target_action.is_empty() || a == target_action {
                    sync_form_children(node, fields);
                    return Some(node.get_attribute("onsubmit").map(str::to_string));
                }
            }
            for ch in &mut node.children {
                if let Some(found) = find_form_and_sync(ch, target_action, fields) {
                    return Some(found);
                }
            }
            None
        }

        let Some(dom) = self.dom.as_mut() else {
            return false;
        };
        let target_action = action.trim();
        let Some(onsubmit_opt) = find_form_and_sync(dom, target_action, fields)
            .or_else(|| (!target_action.is_empty()).then(|| find_form_and_sync(dom, "", fields)).flatten())
        else {
            return false;
        };
        let prevented = if let Some(sub_js) = onsubmit_opt
            && let Some(dom_mut) = self.dom.as_mut()
        {
            self.js_runtime
                .invoke_event_handler("submit", &sub_js, None, None, dom_mut)
        } else {
            false
        };
        let _ = self.pump_async_tasks(0);
        self.re_render(viewport_width);
        prevented
    }
}

/// Akıllı adres çubuğu:
/// - `/home/.../dosya.html` veya `C:\...\dosya.html` gibi yerel dosya yolu girildiyse otomatik `file://` ekler.
/// - Protokol yazılmayan web adreslerinin başına otomatik `https://` ekler.
pub fn normalize_address(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.len() >= 12 && trimmed[..12].eq_ignore_ascii_case("view-source:") {
        let inner = normalize_address(&trimmed[12..]);
        return format!("view-source:{inner}");
    }
    if trimmed.contains("://") {
        return trimmed.to_string();
    }
    if trimmed.starts_with('/') {
        return format!("file://{trimmed}");
    }
    let b = trimmed.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
    {
        let normalized_slashes = trimmed.replace('\\', "/");
        return format!("file:///{normalized_slashes}");
    }
    let authority = trimmed
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let host_only = authority.split(':').next().unwrap_or("");
    if host_only == "anka.local" || host_only == "localhost" || host_only == "127.0.0.1" {
        return format!("http://{trimmed}");
    }
    format!("https://{trimmed}")
}

/// Verilen ham HTML/HTTP yanıtını 7 istasyondan (HTML -> JS -> CSS -> Layout -> Paint) geçirip canlı `LoadedPage` üretir.
pub fn html_motoru_calistir(
    sayfa_url_str: &str,
    ham_http_yaniti: &str,
    viewport_width: u32,
) -> LoadedPage {
    html_motoru_calistir_kalkanli(sayfa_url_str, ham_http_yaniti, viewport_width, true)
}

/// Verilen URL'den `localStorage` / `sessionStorage` izolasyon anahtarını (`origin`) üretir.
pub(crate) fn storage_origin_from_url(url: &Url) -> String {
    if url.scheme == "file" {
        "file://local".to_string()
    } else if let Some(p) = url.port {
        format!("{}://{}:{p}", url.scheme, url.host)
    } else {
        format!("{}://{}", url.scheme, url.host)
    }
}

pub fn html_motoru_calistir_kalkanli(
    sayfa_url_str: &str,
    ham_http_yaniti: &str,
    viewport_width: u32,
    shield_enabled: bool,
) -> LoadedPage {
    html_motoru_calistir_tam(
        sayfa_url_str,
        ham_http_yaniti,
        viewport_width,
        shield_enabled,
        BTreeMap::new(),
        BTreeMap::new(),
    )
}

pub fn html_motoru_calistir_tam(
    sayfa_url_str: &str,
    ham_http_yaniti: &str,
    viewport_width: u32,
    shield_enabled: bool,
    initial_local: BTreeMap<String, String>,
    initial_session: BTreeMap<String, String>,
) -> LoadedPage {
    let Ok(url) = Url::parse(sayfa_url_str) else {
        return LoadedPage::error("Gecersiz dahili URL".to_string());
    };
    let Ok(yanit) = parse_http_response(ham_http_yaniti) else {
        return LoadedPage::error("Dahili HTTP yanit hatasi".to_string());
    };
    yaniti_canli_sayfaya_donustur(
        &url,
        &yanit,
        viewport_width,
        shield_enabled,
        ShieldStats::default(),
        initial_local,
        initial_session,
    )
}

/// DOM ağacı içindeki reklam kutularını, 1x1 gizli izleme piksellerini ve izleyici URL'li
/// `<script>` / `<iframe>` / `<img>` öğelerini Anka Kalkan kurallarına göre temizler.
fn dom_kalkan_temizle(node: &mut DomNode, base_url: &Url, stats: &mut ShieldStats) {
    let mut kept = Vec::with_capacity(node.children.len());
    for mut child in std::mem::take(&mut node.children) {
        if let NodeType::Element(tag_name) = &child.node_type {
            if tag_name == "img" {
                if shield::is_tracking_pixel(
                    child.get_attribute("width"),
                    child.get_attribute("height"),
                ) {
                    stats.blocked_dom_nodes += 1;
                    continue;
                }
                if let Some(src) = child.get_attribute("src")
                    && let Ok(resolved) = base_url.resolve(src)
                    && shield::is_blocked_url(&resolved)
                {
                    stats.record_request(&resolved.host);
                    continue;
                }
            }

            if matches!(tag_name.as_str(), "script" | "iframe")
                && let Some(src) = child.get_attribute("src")
                && let Ok(resolved) = base_url.resolve(src)
                && shield::is_blocked_url(&resolved)
            {
                stats.record_request(&resolved.host);
                continue;
            }

            if shield::is_cosmetic_ad_element(
                child.get_attribute("class"),
                child.get_attribute("id"),
            ) {
                stats.blocked_dom_nodes += 1;
                continue;
            }

            if tag_name == "a"
                && let Some(href) = child.get_attribute("href")
            {
                let (clean_href, stripped) = shield::strip_tracking_params(href);
                if stripped > 0 {
                    stats.stripped_params += stripped;
                    child.set_attribute("href", &clean_href);
                }
            }
        }

        dom_kalkan_temizle(&mut child, base_url, stats);
        kept.push(child);
    }
    node.children = kept;
}

#[allow(clippy::too_many_arguments)]
fn yaniti_canli_sayfaya_donustur(
    url: &Url,
    yanit: &anka_net::HttpResponse,
    viewport_width: u32,
    shield_enabled: bool,
    shield_stats: ShieldStats,
    initial_local: BTreeMap<String, String>,
    initial_session: BTreeMap<String, String>,
) -> LoadedPage {
    yaniti_canli_sayfaya_donustur_onbellekli(
        url,
        yanit,
        viewport_width,
        shield_enabled,
        shield_stats,
        initial_local,
        initial_session,
        None,
    )
}

fn url_key_string(u: &Url) -> String {
    let port_part = u.port.map_or_else(String::new, |p| format!(":{p}"));
    let query_part = u
        .query
        .as_deref()
        .map_or_else(String::new, |q| format!("?{q}"));
    format!(
        "{}://{}{}{}{}",
        u.scheme, u.host, port_part, u.path, query_part
    )
}

fn execute_page_scripts(
    dom: &mut DomNode,
    base_url: &Url,
    cache: &mut HttpCache,
    js_runtime: &mut JsRuntime,
    shield_enabled: bool,
    shield_stats: &mut ShieldStats,
    csp_policy: &CspPolicy,
) {
    let sources = extract_script_sources(dom);
    let mut external_bodies: HashMap<String, String> = HashMap::new();
    if base_url.host != "anka.local" {
        let mut ext_urls: Vec<Url> = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        for src in &sources {
            if let ScriptSource::External(raw) = src
                && let Ok(resolved) = base_url.resolve(raw)
            {
                if !csp_policy.allows_url(CspDirective::ScriptSrc, &resolved, base_url) {
                    js_runtime
                        .logs
                        .push(format!("CSP script-src engellendi: {}", resolved.host));
                    continue;
                }
                let key = url_key_string(&resolved);
                if !seen.contains(&key) {
                    seen.push(key);
                    ext_urls.push(resolved);
                    if ext_urls.len() >= 10 {
                        break;
                    }
                }
            }
        }
        if !ext_urls.is_empty() {
            for (u, res) in ext_urls.iter().zip(fetch_many_cached_with_context(
                cache,
                &ext_urls,
                shield_enabled,
                None,
                Some(base_url.host.as_str()),
                Some(std::time::Duration::from_secs(4)),
            )) {
                match res {
                    Ok((resp, _)) if (200..=299).contains(&resp.status_code) => {
                        external_bodies.insert(url_key_string(u), resp.body);
                    }
                    Err(NetError::BlockedByShield(host)) => shield_stats.record_request(&host),
                    _ => {}
                }
            }
        }
    }

    let allow_inline = csp_policy.allows_inline_script();
    for source in sources {
        match source {
            ScriptSource::Inline(code) => {
                if allow_inline {
                    js_runtime.eval(&code, dom);
                } else {
                    js_runtime
                        .logs
                        .push("CSP: inline <script> engellendi".to_string());
                }
            }
            ScriptSource::External(raw) => {
                if let Ok(resolved) = base_url.resolve(&raw)
                    && let Some(code) = external_bodies.get(&url_key_string(&resolved))
                    && !code.trim().is_empty()
                {
                    js_runtime.eval(code, dom);
                }
            }
        }
    }
}

fn fetch_css_with_imports(
    cache: &mut HttpCache,
    base_url: &Url,
    css_urls: &[Url],
    page_inline_css: &str,
    shield_enabled: bool,
    shield_stats: &mut ShieldStats,
    csp_policy: &CspPolicy,
) -> (Vec<CssRule>, Vec<KeyframesRule>) {
    let mut fetched_bodies: Vec<(Url, String)> = Vec::new();
    let allowed_css: Vec<Url> = css_urls
        .iter()
        .filter(|u| csp_policy.allows_url(CspDirective::StyleSrc, u, base_url))
        .cloned()
        .collect();
    if !allowed_css.is_empty() {
        for (u, res) in allowed_css.iter().zip(fetch_many_cached_with_context(
            cache,
            &allowed_css,
            shield_enabled,
            None,
            Some(base_url.host.as_str()),
            Some(std::time::Duration::from_secs(4)),
        )) {
            match res {
                Ok((css_resp, _)) => fetched_bodies.push((u.clone(), css_resp.body)),
                Err(NetError::BlockedByShield(host)) => shield_stats.record_request(&host),
                Err(_) => {}
            }
        }
    }

    let mut import_urls: Vec<Url> = Vec::new();
    let mut seen_keys: Vec<String> = allowed_css.iter().map(url_key_string).collect();
    if !page_inline_css.trim().is_empty() {
        for imp in extract_css_imports(page_inline_css) {
            if let Ok(resolved) = base_url.resolve(&imp)
                && csp_policy.allows_url(CspDirective::StyleSrc, &resolved, base_url)
            {
                let k = url_key_string(&resolved);
                if !seen_keys.contains(&k) {
                    seen_keys.push(k);
                    import_urls.push(resolved);
                    if import_urls.len() >= 8 {
                        break;
                    }
                }
            }
        }
    }
    if import_urls.len() < 8 {
        for (sheet_url, body) in &fetched_bodies {
            for imp in extract_css_imports(body) {
                if let Ok(resolved) = sheet_url.resolve(&imp)
                    && csp_policy.allows_url(CspDirective::StyleSrc, &resolved, base_url)
                {
                    let k = url_key_string(&resolved);
                    if !seen_keys.contains(&k) {
                        seen_keys.push(k);
                        import_urls.push(resolved);
                        if import_urls.len() >= 8 {
                            break;
                        }
                    }
                }
            }
            if import_urls.len() >= 8 {
                break;
            }
        }
    }

    let mut rules = Vec::new();
    let mut keyframes = Vec::new();
    if !import_urls.is_empty() {
        for res in fetch_many_cached_with_context(
            cache,
            &import_urls,
            shield_enabled,
            None,
            Some(base_url.host.as_str()),
            Some(std::time::Duration::from_secs(4)),
        ) {
            match res {
                Ok((imp_resp, _)) => {
                    let parsed = parse_stylesheet(&imp_resp.body);
                    rules.extend(parsed.rules);
                    keyframes.extend(parsed.keyframes);
                }
                Err(NetError::BlockedByShield(host)) => shield_stats.record_request(&host),
                Err(_) => {}
            }
        }
    }
    for (_, body) in fetched_bodies {
        let parsed = parse_stylesheet(&body);
        rules.extend(parsed.rules);
        keyframes.extend(parsed.keyframes);
    }
    (rules, keyframes)
}

fn extract_dns_prefetch_hosts(dom: &DomNode, base_url: &Url) -> Vec<String> {
    fn walk(
        n: &DomNode,
        base_url: &Url,
        hints: &mut Vec<String>,
        links: &mut Vec<String>,
    ) {
        if let NodeType::Element(tag) = &n.node_type {
            if tag == "link"
                && let Some(rel) = n.get_attribute("rel")
                && let Some(href) = n.get_attribute("href")
            {
                let rel_low = rel.to_ascii_lowercase();
                if (rel_low.contains("dns-prefetch") || rel_low.contains("preconnect"))
                    && let Ok(u) = base_url.resolve(href)
                    && !u.host.is_empty()
                    && u.host != base_url.host
                    && !hints.contains(&u.host)
                {
                    hints.push(u.host);
                }
            } else if tag == "a"
                && links.len() < 6
                && let Some(href) = n.get_attribute("href")
                && (href.starts_with("http://") || href.starts_with("https://"))
                && let Ok(u) = Url::parse(href)
                && !u.host.is_empty()
                && u.host != base_url.host
                && !links.contains(&u.host)
            {
                links.push(u.host);
            }
        }
        for ch in &n.children {
            walk(ch, base_url, hints, links);
        }
    }
    let mut hints = Vec::new();
    let mut links = Vec::new();
    walk(dom, base_url, &mut hints, &mut links);
    for h in links {
        if !hints.contains(&h) && hints.len() < 8 {
            hints.push(h);
        }
    }
    hints
}

fn build_synthetic_wav_bytes(duration_ms: u32) -> Vec<u8> {
    let data_bytes = duration_ms.saturating_mul(8);
    let mut wav = Vec::with_capacity(44);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&36u32.saturating_add(data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&8000u32.to_le_bytes());
    wav.extend_from_slice(&8000u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&8u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    wav
}

fn decode_base64_str(raw: &str) -> Option<Vec<u8>> {
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let clean: Vec<u8> = raw
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if clean.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity((clean.len() * 3) / 4);
    for chunk in clean.chunks(4) {
        if chunk.len() < 2 {
            break;
        }
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        out.push((a << 2) | (b >> 4));
        if chunk.len() >= 3 && chunk[2] != b'=' {
            let c = val(chunk[2])?;
            out.push((b << 4) | (c >> 2));
            if chunk.len() == 4 && chunk[3] != b'=' {
                let d = val(chunk[3])?;
                out.push((c << 6) | d);
            }
        }
    }
    Some(out)
}

fn register_inline_dom_images(
    dom: &DomNode,
    csp_policy: &CspPolicy,
    image_cache: &mut HashMap<String, DecodedImage>,
    js_runtime: &mut JsRuntime,
) {
    fn walk(
        n: &DomNode,
        csp_policy: &CspPolicy,
        image_cache: &mut HashMap<String, DecodedImage>,
        js_runtime: &mut JsRuntime,
    ) {
        if let NodeType::Element(tag) = &n.node_type {
            let attr_src = if tag == "img" {
                n.get_attribute("src")
            } else if tag == "video" {
                n.get_attribute("poster")
            } else {
                None
            };
            if let Some(src) = attr_src
                && !src.trim().is_empty()
                && !image_cache.contains_key(src)
            {
                if src.trim_start().len() >= 5
                    && src.trim_start()[..5].eq_ignore_ascii_case("data:")
                    && csp_policy.allows_data_uri(CspDirective::ImgSrc)
                    && let Some(decoded) = DecodedImage::from_data_uri(src)
                {
                    js_runtime.register_image_pixels(
                        src,
                        decoded.width,
                        decoded.height,
                        decoded.rgba.clone(),
                    );
                    image_cache.insert(src.to_string(), decoded);
                } else if src.contains("anka-logo") {
                    let banner = DecodedImage::generate_anka_banner(380, 110);
                    js_runtime.register_image_pixels(
                        src,
                        banner.width,
                        banner.height,
                        banner.rgba.clone(),
                    );
                    image_cache.insert(src.to_string(), banner);
                }
            }
        }
        for ch in &n.children {
            walk(ch, csp_policy, image_cache, js_runtime);
        }
    }
    walk(dom, csp_policy, image_cache, js_runtime);
}

fn probe_wav_durations(
    dom: &mut DomNode,
    base_url: &Url,
    cache: &mut HttpCache,
    shield_enabled: bool,
    csp_policy: &CspPolicy,
    boxes: &[LayoutBox],
) {
    let mut probed: Vec<String> = Vec::new();
    let mut to_fetch: Vec<(String, Url)> = Vec::new();
    for b in boxes {
        if b.media_kind == 0 || b.media_duration_ms > 0 {
            continue;
        }
        let Some(ref src) = b.media_src else {
            continue;
        };
        if probed.contains(src) {
            continue;
        }
        probed.push(src.clone());
        if let Some((_, b64)) = src
            .trim()
            .split_once("base64,")
            .filter(|(hdr, _)| hdr.to_ascii_lowercase().contains("audio/"))
        {
            if let Some(raw) = decode_base64_str(b64)
                && let Some(dur) = parse_wav_duration_ms(&raw)
            {
                JsRuntime::set_media_duration_by_src(dom, src, dur);
            }
            continue;
        }
        if let Ok(resolved) = base_url.resolve(src) {
            if resolved.host == "anka.local" && resolved.path == "/bip.wav" {
                let wav = build_synthetic_wav_bytes(3000);
                if let Some(dur) = parse_wav_duration_ms(&wav) {
                    JsRuntime::set_media_duration_by_src(dom, src, dur);
                }
            } else if resolved.host != "anka.local"
                && resolved.path.to_ascii_lowercase().ends_with(".wav")
                && to_fetch.len() < 4
                && csp_policy.allows_url(CspDirective::ConnectSrc, &resolved, base_url)
            {
                to_fetch.push((src.clone(), resolved));
            }
        }
    }
    if !to_fetch.is_empty() {
        let urls: Vec<Url> = to_fetch.iter().map(|(_, u)| u.clone()).collect();
        let resps = fetch_many_cached_with_context(
            cache,
            &urls,
            shield_enabled,
            None,
            Some(base_url.host.as_str()),
            Some(std::time::Duration::from_secs(3)),
        );
        for ((src, _), res) in to_fetch.into_iter().zip(resps) {
            if let Ok((resp, _)) = res
                && let Some(dur) = parse_wav_duration_ms(&resp.raw_body)
            {
                JsRuntime::set_media_duration_by_src(dom, &src, dur);
            }
        }
    }
}

fn extract_meta_csp_policies(node: &DomNode, out: &mut Vec<String>) {
    if let NodeType::Element(tag) = &node.node_type
        && tag == "meta"
        && let Some(equiv) = node.get_attribute("http-equiv")
        && equiv.trim().eq_ignore_ascii_case("content-security-policy")
        && let Some(content) = node.get_attribute("content")
        && !content.trim().is_empty()
    {
        out.push(content.to_string());
    }
    for child in &node.children {
        extract_meta_csp_policies(child, out);
    }
}

#[allow(clippy::too_many_arguments)]
fn yaniti_canli_sayfaya_donustur_onbellekli(
    url: &Url,
    yanit: &anka_net::HttpResponse,
    viewport_width: u32,
    shield_enabled: bool,
    shield_stats: ShieldStats,
    initial_local: BTreeMap<String, String>,
    initial_session: BTreeMap<String, String>,
    http_cache: Option<&mut HttpCache>,
) -> LoadedPage {
    yaniti_canli_sayfaya_donustur_tam(
        url,
        yanit,
        viewport_width,
        shield_enabled,
        shield_stats,
        initial_local,
        initial_session,
        http_cache,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn yaniti_canli_sayfaya_donustur_tam(
    url: &Url,
    yanit: &anka_net::HttpResponse,
    viewport_width: u32,
    shield_enabled: bool,
    mut shield_stats: ShieldStats,
    initial_local: BTreeMap<String, String>,
    initial_session: BTreeMap<String, String>,
    http_cache: Option<&mut HttpCache>,
    mut decoded_image_cache: Option<&mut DecodedImageLruCache>,
) -> LoadedPage {
    // İSTASYON 3: anka-html (HTML Metnini DOM Ağacına Çevirme)
    let mut dom_agaci = parse_html(&yanit.body);

    if shield_enabled {
        dom_kalkan_temizle(&mut dom_agaci, url, &mut shield_stats);
    }

    let mut gecici_cache = HttpCache::new();
    let cache_ref: &mut HttpCache = http_cache.unwrap_or(&mut gecici_cache);
    let mut csp_policy = CspPolicy::from_headers(&yanit.headers);
    let mut meta_policies = Vec::new();
    extract_meta_csp_policies(&dom_agaci, &mut meta_policies);
    for meta_pol in meta_policies {
        csp_policy.merge_policy_str(&meta_pol);
    }
    let strict_transport_security = if url.scheme.eq_ignore_ascii_case("https") {
        yanit
            .get_header("strict-transport-security")
            .map(str::to_string)
    } else {
        None
    };

    // İSTASYON 7: anka-js (Satır içi ve harici `<script src="...">` betiklerini DOM sırasıyla çalıştır!)
    let mut js_runtime = JsRuntime::new();
    let frag_part = url
        .fragment
        .as_ref()
        .map(|f| format!("#{f}"))
        .unwrap_or_default();
    js_runtime.page_url = format!("{}{}", url_key_string(url), frag_part);
    js_runtime.local_storage = initial_local;
    js_runtime.session_storage = initial_session;
    js_runtime.document_title = extract_title(&dom_agaci);
    js_runtime.set_realtime_bridge(Box::new(realtime_bridge::AnkaNetRealtimeBridge::new(
        url.clone(),
        csp_policy.clone(),
        shield_enabled,
    )));
    let mut image_cache = HashMap::new();
    register_inline_dom_images(&dom_agaci, &csp_policy, &mut image_cache, &mut js_runtime);
    if url.host != "anka.local" {
        let prefetch_hosts = extract_dns_prefetch_hosts(&dom_agaci, url);
        if !prefetch_hosts.is_empty() {
            prefetch_dns_hosts(prefetch_hosts, shield_enabled);
        }
    }
    execute_page_scripts(
        &mut dom_agaci,
        url,
        cache_ref,
        &mut js_runtime,
        shield_enabled,
        &mut shield_stats,
        &csp_policy,
    );

    // İSTASYON 4: anka-css (Varsayılan Stiller + Paralel/Önbellekli Harici CSS + `@import` + `@keyframes` + `<style>`)
    let varsayilan_css = "
        h1 { color: red; font-size: 30px; }
        h2 { color: blue; font-size: 22px; }
        p  { color: black; font-size: 16px; }
        li { color: black; font-size: 16px; }
        a  { color: blue; font-size: 16px; }
        button { color: #0f172a; background-color: #e2e8f0; border: 1px solid #94a3b8; border-radius: 6px; font-size: 15px; }
    ";
    let base_sheet = parse_stylesheet(varsayilan_css);
    let mut css_kurallari = base_sheet.rules;
    let mut keyframes = base_sheet.keyframes;
    let sayfa_css = extract_styles(&dom_agaci);

    if url.host != "anka.local" {
        let css_urls: Vec<Url> = extract_stylesheet_links(&dom_agaci)
            .into_iter()
            .take(10)
            .filter_map(|href| url.resolve(&href).ok())
            .collect();
        let (ext_rules, ext_kf) = fetch_css_with_imports(
            cache_ref,
            url,
            &css_urls,
            &sayfa_css,
            shield_enabled,
            &mut shield_stats,
            &csp_policy,
        );
        css_kurallari.extend(ext_rules);
        keyframes.extend(ext_kf);
    }

    if !sayfa_css.trim().is_empty() {
        let inline_sheet = parse_stylesheet(&sayfa_css);
        css_kurallari.extend(inline_sheet.rules);
        keyframes.extend(inline_sheet.keyframes);
    }

    // İSTASYON 5 & 6: İlk Layout + Paralel/Önbellekli Görsel & Medya İndirme
    let yerlesim_kutulari = compute_layout(&dom_agaci, &css_kurallari, viewport_width);
    probe_wav_durations(
        &mut dom_agaci,
        url,
        cache_ref,
        shield_enabled,
        &csp_policy,
        &yerlesim_kutulari,
    );
    let mut pending_imgs: Vec<(String, Url)> = Vec::new();

    for kutu in &yerlesim_kutulari {
        if let Some(src) = &kutu.image_src {
            if image_cache.contains_key(src) || src.contains("svg://") {
                continue;
            }
            if src.trim_start().len() >= 5
                && src.trim_start()[..5].eq_ignore_ascii_case("data:")
            {
                if csp_policy.allows_data_uri(CspDirective::ImgSrc)
                    && let Some(decoded) = DecodedImage::from_data_uri(src)
                {
                    image_cache.insert(src.clone(), decoded);
                }
                continue;
            }
            if src.contains("anka-logo") {
                image_cache.insert(
                    src.clone(),
                    DecodedImage::generate_anka_banner(kutu.width, kutu.height),
                );
                continue;
            }
            if pending_imgs.len() < 12
                && url.host != "anka.local"
                && !pending_imgs.iter().any(|(s, _)| s == src)
                && let Ok(img_url) = url.resolve(src)
                && csp_policy.allows_url(CspDirective::ImgSrc, &img_url, url)
            {
                pending_imgs.push((src.clone(), img_url));
            }
        }
    }

    if !pending_imgs.is_empty() {
        let img_urls: Vec<Url> = pending_imgs.iter().map(|(_, u)| u.clone()).collect();
        let fetched = fetch_many_cached_with_context(
            cache_ref,
            &img_urls,
            shield_enabled,
            None,
            Some(url.host.as_str()),
            Some(std::time::Duration::from_secs(4)),
        );
        let mut to_decode: Vec<(String, u64, Vec<u8>)> = Vec::new();
        for ((src, _), res) in pending_imgs.into_iter().zip(fetched) {
            match res {
                Ok((img_resp, _)) => {
                    let raw_hash = DecodedImageLruCache::hash_bytes(&img_resp.raw_body);
                    if let Some(lru) = decoded_image_cache.as_deref_mut()
                        && let Some(cached_img) = lru.get_cached(&src, raw_hash)
                    {
                        image_cache.insert(src, cached_img);
                        continue;
                    }
                    to_decode.push((src, raw_hash, img_resp.raw_body));
                }
                Err(NetError::BlockedByShield(host)) => shield_stats.record_request(&host),
                Err(_) => {}
            }
        }
        if to_decode.len() <= 1 {
            for (src, raw_hash, raw) in to_decode {
                if let Some(decoded) = DecodedImage::decode_bytes(&raw) {
                    if let Some(lru) = decoded_image_cache.as_deref_mut() {
                        lru.insert(&src, raw_hash, decoded.clone());
                    }
                    image_cache.insert(src, decoded);
                }
            }
        } else {
            let decoded_pairs: Vec<(String, u64, Option<DecodedImage>)> =
                std::thread::scope(|scope| {
                    let handles: Vec<_> = to_decode
                        .into_iter()
                        .map(|(src, raw_hash, raw)| {
                            scope.spawn(move || {
                                let img = DecodedImage::decode_bytes(&raw);
                                (src, raw_hash, img)
                            })
                        })
                        .collect();
                    handles
                        .into_iter()
                        .filter_map(|h| h.join().ok())
                        .collect()
                });
            for (src, raw_hash, opt_img) in decoded_pairs {
                if let Some(decoded) = opt_img {
                    if let Some(lru) = decoded_image_cache.as_deref_mut() {
                        lru.insert(&src, raw_hash, decoded.clone());
                    }
                    image_cache.insert(src, decoded);
                }
            }
        }
    }

    let set_cookies: Vec<String> = yanit
        .headers
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie"))
        .map(|(_, v)| v.clone())
        .collect();

    let favicon_href = extract_favicon_href(&dom_agaci)
        .and_then(|href| url.resolve(&href).ok())
        .map(|u| {
            let port_part = u.port.map_or_else(String::new, |p| format!(":{p}"));
            format!("{}://{}{}{}", u.scheme, u.host, port_part, u.path)
        })
        .or_else(|| (url.host == "anka.local").then(|| "anka://rozet".to_string()));

    let mut page = LoadedPage {
        parsed_url: Some(url.clone()),
        dom: Some(dom_agaci),
        css_rules: css_kurallari,
        js_runtime,
        image_cache,
        page_title: None,
        page_bg: None,
        status_message: String::new(),
        display_list: Vec::new(),
        status_code: yanit.status_code,
        body_len: yanit.body.len(),
        shield_stats,
        set_cookies,
        shield_enabled,
        from_cache: false,
        cache_hits: 0,
        favicon_href,
        scroll_offsets: HashMap::new(),
        anchors: Vec::new(),
        pending_history_url: None,
        pending_scroll_y: None,
        csp_policy,
        strict_transport_security,
        keyframes,
        anim_elapsed_ms: 0,
        has_active_animation: false,
    };
    for (src, img) in &page.image_cache {
        page.js_runtime
            .register_image_pixels(src, img.width, img.height, img.rgba.clone());
    }
    let _ = page.pump_async_tasks(0);
    page.re_render(viewport_width);
    page
}

/// 7 İSTASYONLUK MOTORU ATEŞLEYEN ANA FONKSİYON (`Anka Kalkan` varsayılan olarak açık):
/// `anka-url -> anka-net (Shield) -> anka-html -> anka-js -> anka-css -> anka-layout -> anka-paint`
pub fn motoru_calistir(hedef_adres: &str, viewport_width: u32) -> LoadedPage {
    motoru_calistir_kalkanli(hedef_adres, viewport_width, true)
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                if let Ok(byte) = u8::from_str_radix(hex, 16) {
                    out.push(byte);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(crate) fn extract_form_field(body: &str, field_name: &str) -> String {
    for pair in body.split('&') {
        if let Some((raw_k, raw_v)) = pair.split_once('=')
            && percent_decode(raw_k) == field_name
        {
            return percent_decode(raw_v);
        }
    }
    String::new()
}

fn cookie_value(cookie_header: Option<&str>, name: &str) -> Option<String> {
    let hdr = cookie_header?;
    for part in hdr.split(';') {
        let part = part.trim();
        if let Some((k, v)) = part.split_once('=')
            && k.trim() == name
            && !v.trim().is_empty()
        {
            return Some(v.trim().to_string());
        }
    }
    None
}

pub(crate) fn html_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

fn sanitize_cookie_value(input: &str) -> String {
    input
        .chars()
        .filter(|ch| !matches!(ch, ';' | '\r' | '\n' | '\0'))
        .collect::<String>()
        .trim()
        .to_string()
}

fn dahili_oturum_sayfasi(
    method: &str,
    post_body: Option<&str>,
    cookie_header: Option<&str>,
) -> String {
    let mut uyari_mesaji: Option<&str> = None;
    let mut extra_headers = String::new();

    let aktif_kullanici = if method.eq_ignore_ascii_case("POST") {
        let body = post_body.unwrap_or("");
        let ham_kullanici = sanitize_cookie_value(&extract_form_field(body, "kullanici"));
        let sifre = extract_form_field(body, "sifre");
        if ham_kullanici.is_empty() || sifre.is_empty() {
            uyari_mesaji =
                Some("Lutfen hem kullanici adini hem de sifre alanini doldurup tekrar deneyin.");
            cookie_value(cookie_header, "anka_user")
        } else {
            extra_headers = format!(
                "Set-Cookie: anka_user={ham_kullanici}; Path=/; Max-Age=604800\r\nSet-Cookie: anka_role=uye; Path=/; Max-Age=604800\r\n"
            );
            Some(ham_kullanici)
        }
    } else {
        cookie_value(cookie_header, "anka_user")
    };

    let icerik = if let Some(kullanici) = aktif_kullanici {
        let guvenli_ad = html_escape(&kullanici);
        let rol = cookie_value(cookie_header, "anka_role").unwrap_or_else(|| "uye".to_string());
        let guvenli_rol = html_escape(&rol);
        format!(
            "<div class=\"basari\">\
             <h2>Hos geldiniz, {guvenli_ad}!</h2>\
             <p>Oturum cerezi (Cookie: anka_user={guvenli_ad}; anka_role={guvenli_rol}) tarayici kavanozuna kaydedildi.</p>\
             <p>Yeni bir sekme (+ Sekme) acip http://anka.local/oturum adresine giderek farkli sekme sureclerinde oturumun korundugunu dogrulayabilirsiniz!</p>\
             </div>\
             <nav>\
             <a class=\"pill\" href=\"http://anka.local/oturum\">Oturumu Yenile</a>\
             <a class=\"cikis\" href=\"http://anka.local/oturum-cikis\">Oturumu Kapat (Max-Age=0)</a>\
             <a class=\"pill\" href=\"http://anka.local/hosgeldiniz\">Ana Sayfaya Don</a>\
             </nav>"
        )
    } else {
        let uyari_html = match uyari_mesaji {
            Some(msg) => format!("<div class=\"uyari\"><p>{msg}</p></div>"),
            None => String::new(),
        };
        format!(
            "{uyari_html}\
             <div class=\"bilgi\">\
             <p>Bu sayfa Anka Browser v0.3.1 ile gelen HTTP POST form gonderimi, maskeli parola kutusu (&lt;input type=\"password\"&gt;) ve Set-Cookie oturum kavanozunu test eder.</p>\
             <p>Ipucu: Kullanici adi (orn. anka) ve sifrenizi (orn. 1234) yazip Enter'a veya dugmeye basin.</p>\
             </div>\
             <form action=\"http://anka.local/oturum\" method=\"POST\">\
             <p><input type=\"text\" name=\"kullanici\" placeholder=\"Kullanici adiniz (orn. anka)...\"></p>\
             <p><input type=\"password\" name=\"sifre\" placeholder=\"Sifreniz (maskeli gorunur)...\"></p>\
             <input type=\"submit\" value=\"POST ile Giris Yap\">\
             </form>\
             <p><a class=\"pill\" href=\"http://anka.local/hosgeldiniz\">Ana Sayfaya Don</a></p>"
        )
    };

    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n{extra_headers}\r\n\
         <html><head><title>Anka Oturum Testi (POST &amp; Cookie)</title><style>\
         h1 {{ color: #1e3a8a; background-color: #eff6ff; border: 1px solid #bfdbfe; border-radius: 8px; padding: 8px; text-align: center; }}\
         .bilgi {{ color: #1e293b; background-color: #f8fafc; border: 1px solid #cbd5e1; border-radius: 8px; padding: 10px; }}\
         .basari {{ color: #065f46; background-color: #ecfdf5; border: 1px solid #6ee7b7; border-radius: 8px; padding: 12px; }}\
         .uyari {{ color: #991b1b; background-color: #fef2f2; border: 1px solid #ef4444; border-radius: 8px; padding: 10px; }}\
         .pill {{ color: #1e40af; background-color: #dbeafe; border: 1px solid #93c5fd; border-radius: 6px; font-size: 15px; }}\
         .cikis {{ color: #ffffff; background-color: #dc2626; border: 1px solid #b91c1c; border-radius: 6px; font-size: 15px; }}\
         </style></head><body>\
         <h1>Anka Oturum &amp; HTTP POST Form Testi</h1>\
         {icerik}\
         </body></html>"
    )
}

pub fn motoru_calistir_kalkanli(
    hedef_adres: &str,
    viewport_width: u32,
    shield_enabled: bool,
) -> LoadedPage {
    motoru_calistir_istekli(
        hedef_adres,
        "GET",
        None,
        None,
        viewport_width,
        shield_enabled,
    )
}

fn dahili_not_sayfasi(method: &str, post_body: Option<&str>) -> String {
    let body_html = if method.eq_ignore_ascii_case("POST") {
        let body = post_body.unwrap_or("");
        let baslik = extract_form_field(body, "baslik");
        let icerik = extract_form_field(body, "icerik");
        let guvenli_baslik = if baslik.trim().is_empty() {
            "Basliksiz Not".to_string()
        } else {
            html_escape(&baslik)
        };
        let mut satirlar = String::new();
        for line in icerik.split('\n') {
            satirlar.push_str(&format!("<p>{}</p>", html_escape(line)));
        }
        if satirlar.is_empty() {
            satirlar = "<p>(Bos not)</p>".to_string();
        }
        format!(
            "<div class=\"basari\"><h2>{guvenli_baslik}</h2>{satirlar}</div>\
             <p><a class=\"pill\" href=\"http://anka.local/not\">Yeni Not Yaz</a> \
             <a class=\"pill\" href=\"http://anka.local/hosgeldiniz\">Ana Sayfa</a></p>"
        )
    } else {
        "<div class=\"bilgi\"><p>Bu sayfa cok satirli &lt;textarea&gt; form girisini test eder. Enter ile yeni satira gecebilir, Tab ile alanlar arasinda dolasabilirsiniz.</p></div>\
         <form action=\"http://anka.local/not\" method=\"POST\">\
         <p><input type=\"text\" name=\"baslik\" placeholder=\"Not basligi...\"></p>\
         <textarea name=\"icerik\" rows=\"4\" placeholder=\"Cok satirli notunuzu yazin (Enter = yeni satir)...\"></textarea>\
         <input type=\"submit\" value=\"Notu Gonder (POST)\">\
         </form>\
         <p><a class=\"pill\" href=\"http://anka.local/hosgeldiniz\">Ana Sayfa</a></p>"
            .to_string()
    };

    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n\
         <html><head><title>Cok Satirli Not Defteri (&lt;textarea&gt;)</title><style>\
         h1 {{ color: #1e3a8a; background-color: #eff6ff; border: 1px solid #bfdbfe; border-radius: 8px; padding: 8px; text-align: center; }}\
         .bilgi {{ color: #1e293b; background-color: #f8fafc; border: 1px solid #cbd5e1; border-radius: 8px; padding: 10px; }}\
         .basari {{ color: #065f46; background-color: #ecfdf5; border: 1px solid #6ee7b7; border-radius: 8px; padding: 12px; }}\
         .pill {{ color: #1e40af; background-color: #dbeafe; border: 1px solid #93c5fd; border-radius: 6px; font-size: 15px; }}\
         </style></head><body>\
         <h1>Anka Not Defteri (&lt;textarea&gt; + POST)</h1>\
         {body_html}\
         </body></html>"
    )
}

fn dahili_anka_local_http(
    url: &Url,
    method: &str,
    post_body: Option<&str>,
    cookie_header: Option<&str>,
) -> String {
    dahili_anka_local_http_with_headers(url, method, post_body, cookie_header, None)
}

fn dahili_anka_local_http_with_headers(
    url: &Url,
    method: &str,
    post_body: Option<&str>,
    cookie_header: Option<&str>,
    if_none_match: Option<&str>,
) -> String {
    if url.path == "/saat" {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\nAnka Canli API v0.7.0 (Epoch: {secs})"
        )
    } else if url.path == "/durum-json" {
        concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n",
            "{\"motor\":\"Telek v0.7.0\",\"kalkan\":\"aktif\",\"ozellikler\":[\"HTTP/2 Havuz+GOAWAY+permessage-deflate\",\"CSS :has+::selection+rowspan+@keyframes\",\"Canvas ellipse+drawImage+globalAlpha+Audio\",\"DOMParser+TextCodec+crypto+BroadcastChannel+Yerel Arama\"]}"
        )
        .to_string()
    } else if url.path == "/api-yankila" {
        let b = post_body.unwrap_or("");
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{{\"method\":\"{}\",\"body\":\"{}\"}}",
            method,
            b.replace('\\', "\\\\").replace('"', "\\\"")
        )
    } else if url.path == "/onbellek" {
        const ETAG: &str = "\"anka-v041-1\"";
        if if_none_match == Some(ETAG) {
            return format!("HTTP/1.1 304 Not Modified\r\nETag: {ETAG}\r\n\r\n");
        }
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nETag: {ETAG}\r\nLast-Modified: Wed, 29 Nov 2026 12:00:00 GMT\r\n\r\n\
             <html><head><title>ETag 304 Onbellek Testi</title><style>\
             .hero {{ background: linear-gradient(to right, #0f172a, #1e40af); border-radius: 10px; padding: 14px; }}\
             .hero h1, .hero p {{ color: #ffffff; }}\
             .kart {{ background-color: #ecfdf5; border: 1px solid #6ee7b7; border-radius: 8px; padding: 12px; }}\
             a.pill {{ color: #1d4ed8; background-color: #eff6ff; border: 1px solid #93c5fd; border-radius: 6px; padding: 4px; }}\
             a.pill:hover {{ color: #ffffff; background-color: #1d4ed8; }}\
             </style></head><body>\
             <div class=\"hero\"><h1>HTTP ETag &amp; 304 Not Modified Testi</h1>\
             <p>Bu sayfa ETag: &quot;anka-v041-1&quot; basligiyla gonderildi. F5 veya Yenile ile tekrar yuklediginizde durum cubugunda 304 Onbellek Hit gorunur!</p></div>\
             <div class=\"kart\"><p id=\"cache_durum\">Ilk ag yaniti (200 OK) alindi. Yenileyerek 304 test edin!</p>\
             <p><a class=\"pill\" href=\"http://anka.local/onbellek\">Tekrar Yukle (304 Test)</a> \
             <a class=\"pill\" href=\"http://anka.local/hosgeldiniz\">Ana Sayfaya Don</a></p></div>\
             </body></html>"
        )
    } else if url.path == "/kalkan" {
        concat!(
            "HTTP/1.1 200 OK\r\n",
            "Content-Type: text/html\r\n\r\n",
            "<html><head><title>Anka Kalkan Testi</title><style>",
            "h1 { color: #0f766e; background-color: #f0fdfa; border: 1px solid #99f6e4; border-radius: 8px; padding: 8px; text-align: center; }",
            ".advertisement { color: #991b1b; background-color: #fee2e2; border: 1px solid #ef4444; border-radius: 8px; padding: 10px; }",
            ".bilgi { color: #1e293b; background-color: #f8fafc; border: 1px solid #cbd5e1; border-radius: 8px; padding: 10px; }",
            "</style></head><body>",
            "<h1>Anka Kalkan (Reklam &amp; Izleyici Engelleyici) Test Sayfasi</h1>",
            "<div class=\"bilgi\"><p>Asagida gizli 1x1 izleme pikseli, izleyici script ve bir reklam kutusu vardir. Ust cubuktaki Kalkan dugmesine basarak farki aninda gorebilirsiniz!</p>",
            "<p><a href=\"https://example.com/?utm_source=anka&amp;fbclid=izleyici123\">Izleyicisiz Temiz Link Ornegi</a></p></div>",
            "<div class=\"advertisement\"><p>REKLAM ALANI: Kalkan Acikken Bu Kutu Gizlenir!</p></div>",
            "<img src=\"https://google-analytics.com/collect.gif\" alt=\"Gizli Izleyici\" width=\"1\" height=\"1\">",
            "<script src=\"https://doubleclick.net/ads/tracker.js\"></script>",
            "<p><a href=\"http://anka.local/hosgeldiniz\">Ana Sayfaya Don</a></p>",
            "</body></html>"
        )
        .to_string()
    } else if url.path == "/oturum" {
        dahili_oturum_sayfasi(method, post_body, cookie_header)
    } else if url.path == "/not" {
        dahili_not_sayfasi(method, post_body)
    } else if url.path == "/gizli" {
        concat!(
            "HTTP/1.1 200 OK\r\n",
            "Content-Type: text/html\r\n\r\n",
            "<html><head><title>Gizli Sekme</title><style>",
            "body { background-color: #0f172a; color: #e2e8f0; font-family: sans-serif; margin: 0; padding: 20px; }",
            ".shell { box-sizing: border-box; max-width: 760px; margin: 0 auto; }",
            ".hero { background: linear-gradient(135deg, #1e293b, #312e81); border: 1px solid #475569; border-radius: 14px; padding: 20px; margin-bottom: 16px; }",
            ".hero h1 { color: #f8fafc; font-size: 24px; margin: 0 0 8px 0; text-align: center; }",
            ".hero p { color: #cbd5e1; font-size: 14px; margin: 0; text-align: center; }",
            ".kart { background-color: #1e293b; border: 1px solid #334155; border-radius: 12px; padding: 14px 16px; margin-bottom: 14px; }",
            "h2 { color: #93c5fd; font-size: 16px; margin: 0 0 8px 0; }",
            "li { color: #e2e8f0; font-size: 14px; line-height: 22px; }",
            ".pill { display: inline-block; color: #f8fafc; background-color: #334155; border: 1px solid #475569; border-radius: 8px; padding: 6px 12px; font-size: 13px; text-decoration: none; }",
            "</style></head><body><div class=\"shell\">",
            "<div class=\"hero\"><h1>🕵 Gizli Gezinti Modu Aktif</h1>",
            "<p>Anka Browser v0.7.0 | Kisayol: Ctrl+Shift+N / Ctrl+Shift+A</p></div>",
            "<div class=\"kart\"><h2>Bu sekmede neleri kaydetmeyiz?</h2><ul>",
            "<li>Ziyaret gecmisi (history.tsv) ve yerel arama dizini (search_index.tsv) kaydedilmez.</li>",
            "<li>Cerezler (cookies.tsv) ve localStorage diske yazilmaz; son gizli sekme kapaninca bellekten silinir.</li>",
            "<li>Acik/kapali sekme listesi session.tsv ve Ctrl+Shift+T yiginina eklenmez.</li>",
            "</ul></div>",
            "<p><a class=\"pill\" href=\"http://anka.local/hosgeldiniz\">Ana Vitrin (anka.local)</a> ",
            "<a class=\"pill\" href=\"http://anka.local/oturum\">Oturum Testi (Gizli Cerez)</a> ",
            "<a class=\"pill\" href=\"http://anka.local/gelistirici\">DevTools Denetimi</a></p>",
            "</div></body></html>"
        )
        .to_string()
    } else if url.path == "/oturum-cikis" {
        concat!(
            "HTTP/1.1 200 OK\r\n",
            "Content-Type: text/html\r\n",
            "Set-Cookie: anka_user=; Path=/; Max-Age=0\r\n",
            "Set-Cookie: anka_role=; Path=/; Max-Age=0\r\n\r\n",
            "<html><head><title>Oturum Kapatildi</title><style>",
            "h1 { color: #991b1b; background-color: #fef2f2; border: 1px solid #fecaca; border-radius: 8px; padding: 8px; text-align: center; }",
            ".bilgi { color: #1e293b; background-color: #f8fafc; border: 1px solid #cbd5e1; border-radius: 8px; padding: 10px; }",
            ".pill { color: #1e40af; background-color: #dbeafe; border: 1px solid #93c5fd; border-radius: 6px; font-size: 15px; }",
            "</style></head><body>",
            "<h1>Oturum Kapatildi!</h1>",
            "<div class=\"bilgi\"><p>Max-Age=0 talimati ile anka_user cerezi tarayici kavanozundan temizlendi.</p></div>",
            "<p><a class=\"pill\" href=\"http://anka.local/oturum\">Tekrar Giris Yap</a> ",
            "<a class=\"pill\" href=\"http://anka.local/hosgeldiniz\">Ana Sayfaya Don</a></p>",
            "</body></html>"
        )
        .to_string()
    } else {
        concat!(
            "HTTP/1.1 200 OK\r\n",
            "Content-Type: text/html\r\n\r\n",
            "<html><head><title>Yeni Sekme</title><style>",
            ":root { --anka-vurgu: #2563eb; --anka-yuzey: #ffffff; --anka-ipucu: #eff6ff; }",
            "body { background-color: #f1f5f9; font-family: sans-serif; margin: 0; padding: 16px; }",
            ".shell { box-sizing: border-box; max-width: 860px; margin: 0 auto; }",
            ".hero { background: linear-gradient(135deg, #0f172a 0%, #2563eb 52%, #0d9488 100%); border-radius: 14px; box-shadow: 0 2px 6px rgba(15,23,42,0.12), 0 8px 20px rgba(15,23,42,0.16); padding: 18px 20px; margin-bottom: 14px; }",
            ".hero h1 { color: #ffffff; font-size: 24px; font-weight: 800; text-align: center; margin: 0 0 6px 0; }",
            ".hero p { color: #cbd5e1; font-size: 13px; text-align: center; font-family: monospace; margin: 0; }",
            "::selection { background-color: #fde047; color: #0f172a; }",
            "@keyframes ankaV070Pulse { 0% { opacity: 0.72; } 100% { opacity: 1.0; } }",
            ".card { box-sizing: border-box; background-color: var(--anka-yuzey); border: 1px solid #e2e8f0; border-radius: 12px; box-shadow: 0 1px 4px rgba(15,23,42,0.05), 0 6px 14px rgba(15,23,42,0.06); padding: 14px 16px; margin-bottom: 14px; }",
            ".card:has(.v070-badge) { border-color: #60a5fa; }",
            ".v070-anim { transition: opacity 0.3s; }",
            "h2 { color: #0f172a; font-size: 17px; font-weight: 700; margin: 0 0 10px 0; }",
            "p  { color: #334155; font-size: 15px; line-height: 22px; }",
            "li { color: #0f766e; font-size: 15px; }",
            ".pills-flex { display: flex; flex-wrap: wrap; justify-content: flex-start; align-items: center; gap: 6px; }",
            ".pill { display: inline-block; color: #1e293b; background-color: #f8fafc; border: 1px solid #cbd5e1; border-radius: 8px; font-size: 13px; padding: 6px 10px; margin: 2px; text-decoration: none; white-space: nowrap; }",
            ".pill:not(.pasif) { font-weight: 600; }",
            "a.pill:hover { color: #ffffff; background-color: var(--anka-vurgu); border: 1px solid #1d4ed8; }",
            "input[type=\"text\"]:focus { background-color: var(--anka-ipucu); border: 2px solid var(--anka-vurgu); }",
            ".inline-chip { display: inline-flex; flex-wrap: wrap; align-items: center; gap: 10px; background-color: var(--anka-ipucu); border: 1px solid #bfdbfe; border-radius: 8px; padding: 5px 10px; margin-bottom: 8px; font-size: 13px; color: #1e40af; }",
            ".inline-chip span { font-size: 13px; color: #1e40af; white-space: nowrap; }",
            ".inline-chip span:nth-of-type(2) { font-weight: 600; }",
            ".avatar-rozet { display: inline-block; width: 22px; height: 22px; line-height: 22px; text-align: center; background-color: var(--anka-vurgu); color: #ffffff; border-radius: 50%; font-size: 11px; font-weight: 700; vertical-align: middle; }",
            ".eski { color: #94a3b8; font-size: 13px; text-decoration: line-through; }",
            "ol.v055-liste { list-style-type: decimal; margin: 6px 0; padding-left: 20px; }",
            ".v055-onay:checked + label { color: #059669; font-weight: 700; }",
            ".v055-bos:empty { height: 4px; background-color: #dbeafe; border-radius: 4px; margin: 6px 0; }",
            ".v055-kutu { display: inline-block; background-color: #dbeafe; color: #1e40af; border: 1px solid #93c5fd; border-radius: 6px; box-shadow: 2px 3px 8px rgba(37,99,235,0.28); padding: 3px 8px; font-size: 12px; font-weight: 700; text-transform: uppercase; letter-spacing: 1px; transform: rotate(-2deg); }",
            "h2 + p { margin-top: 2px; }",
            "table { border-collapse: collapse; width: 100%; margin-top: 8px; }",
            "thead { position: sticky; top: 0; }",
            "th, td { border: 1px solid #cbd5e1; padding: 6px 10px; text-align: left; vertical-align: middle; }",
            "th { font-weight: 600; background-color: #f1f5f9; }",
            ".hazir { border: 1px solid #86efac; background-color: #f0fdf4; border-radius: 6px; padding: 6px 8px; margin-top: 6px; color: #166534; font-size: 13px; }",
            ".hazir b { font-size: 13px; color: #166534; }",
            ".jsbtn { color: #ffffff; background-color: #16a34a; border: 1px solid #15803d; border-radius: 8px; font-weight: bold; font-size: 13px; padding: 6px 10px; margin-right: 6px; }",
            ".jsbtn:hover { color: #ffffff; background-color: #15803d; }",
            ".jsreset { color: #ffffff; background-color: #dc2626; border: 1px solid #b91c1c; border-radius: 8px; font-weight: bold; font-size: 13px; padding: 6px 10px; }",
            ".satir { display: flex; gap: 14px; margin-bottom: 14px; }",
            ".grid3 { display: grid; grid-template-columns: repeat(3, 1fr); gap: 12px; margin-bottom: 14px; }",
            ".kart { position: relative; flex: 2; color: #065f46; background-color: #ecfdf5; border: 1px solid #6ee7b7; border-radius: 8px; box-shadow: 0 2px 8px rgba(15,23,42,0.06); padding: 12px; font-size: 14px; line-height: 22px; }",
            ".gkart { color: #1e293b; background-color: var(--anka-yuzey); border: 1px solid #cbd5e1; border-radius: 12px; padding: 12px; font-size: 14px; line-height: 20px; }",
            ".gkart-genis { grid-column: span 2; border-color: #93c5fd; background-color: #eff6ff; }",
            ".soluk { opacity: 0.88; background-color: #f5f3ff; border: 1px solid #ddd6fe; color: #4c1d95; }",
            ".kirp { overflow: hidden; max-height: 92px; background-color: #fffbeb; border: 1px solid #fde68a; color: #92400e; }",
            ".kaydirma-kutu { overflow-y: auto; max-height: 76px; background-color: #f8fafc; border: 1px solid #cbd5e1; border-radius: 8px; padding: 8px 10px; margin-top: 6px; }",
            ".sutun-flex { display: flex; flex-direction: column; justify-content: flex-start; align-items: flex-start; gap: 6px; }",
            ".gizli-yer { visibility: hidden; }",
            ".yok-say { display: none; }",
            ".mono { font-family: monospace; color: #0f172a; background-color: #f1f5f9; border-radius: 6px; padding: 6px; font-size: 12px; margin-top: 6px; }",
            "@media (max-width: 720px) { .grid3 { grid-template-columns: 1fr; } .gkart-genis { grid-column: span 1; } .satir { display: block; } }",
            "[data-rol=\"rozet\"] { position: absolute; top: 8px; right: 10px; z-index: 20; color: #ffffff; background-color: var(--anka-vurgu); border-radius: 6px; padding: 3px 7px; font-size: 11px; font-weight: bold; line-height: 16px; }",
            "[data-rol=\"rozet\"] p { color: #ffffff; font-size: 11px; font-weight: bold; line-height: 16px; margin: 0; }",
            "#duyuru { flex: 1; color: #334155; background-color: var(--anka-yuzey); border: 1px solid #cbd5e1; border-left: 4px solid var(--anka-vurgu); border-radius: 8px; box-shadow: 0 2px 8px rgba(15,23,42,0.06); font-style: italic; padding: 12px; font-size: 14px; line-height: 22px; }",
            ".yenilik-etiket::before { content: \"★ \"; color: #2563eb; font-weight: bold; }",
            "tbody tr:nth-child(even) { background-color: #f8fafc; }",
            "</style></head><body>",
            "<div class=\"shell\">",
            "<div class=\"hero\">",
            "<h1>Anka Browser v0.7.0</h1>",
            "<p id=\"json_ozet\">Telek Engine durumu yukleniyor...</p>",
            "</div>",
            "<div class=\"card\">",
            "<h2>Web'de ve Yerel Dizinde Ara</h2>",
            "<form action=\"https://tr.wikipedia.org/w/index.php\">",
            "<input type=\"text\" name=\"search\" placeholder=\"Vikipedi TR'de arayin veya adres cubuguna @wiki / @ddg / @google yazin...\">",
            "<input type=\"submit\" value=\"Vikipedi Ara\">",
            "</form>",
            "</div>",
            "<div class=\"card\">",
            "<h2>Hizli Erisim &amp; Tarayici Araclari</h2>",
            "<div class=\"inline-chip v070-badge\"><span class=\"avatar-rozet\">70</span><span>Motor: Telek v0.7.0</span><span>HTTP/2 Havuz + permessage-deflate + :has + Media + Canvas 2D + CSS Tablo+SVG Path</span><span class=\"eski\">v0.6.0</span></div>",
            "<nav class=\"pills-flex\">",
            "<img src=\"data:image/svg+xml;utf8,%3Csvg%20xmlns%3D%27http://www.w3.org/2000/svg%27%20width%3D%2728%27%20height%3D%2728%27%20viewBox%3D%270%200%2024%2024%27%3E%3Crect%20width%3D%2724%27%20height%3D%2724%27%20rx%3D%276%27%20fill%3D%27%232563eb%27/%3E%3Cpolygon%20points%3D%2712,4%2019,17%205,17%27%20fill%3D%27%23ffffff%27/%3E%3C/svg%3E\" alt=\"Anka DataURI SVG\" id=\"anka_svg_logo\" width=\"28\" height=\"28\">",
            "<svg width=\"36\" height=\"36\" viewBox=\"0 0 36 36\" aria-label=\"Anka SVG Rozet\">",
            "<rect x=\"2\" y=\"2\" width=\"32\" height=\"32\" rx=\"8\" fill=\"#0f172a\" stroke=\"#38bdf8\" stroke-width=\"2\"/>",
            "<circle cx=\"18\" cy=\"18\" r=\"9\" fill=\"#ef4444\"/>",
            "<line x1=\"9\" y1=\"18\" x2=\"27\" y2=\"18\" stroke=\"#ffffff\" stroke-width=\"2\"/>",
            "</svg>",
            "<a class=\"pill\" href=\"https://example.com\">Example.com</a>",
            "<a class=\"pill\" href=\"http://info.cern.ch\">CERN (1991)</a>",
            "<a class=\"pill\" href=\"https://tr.wikipedia.org\">Vikipedi TR</a>",
            "<a class=\"pill\" href=\"http://anka.local/gizli\">🕵 Gizli Sayfa</a>",
            "<a class=\"pill\" href=\"http://anka.local/ara\">Yerel Arama</a>",
            "<a class=\"pill\" href=\"http://anka.local/yer-imleri\">Yer Imleri</a>",
            "<a class=\"pill\" href=\"http://anka.local/gecmis\">Gecmis (Ctrl+H)</a>",
            "<a class=\"pill\" href=\"http://anka.local/indirilenler\">Indirilenler (Ctrl+J)</a>",
            "<a class=\"pill\" href=\"http://anka.local/ayarlar\">Ayarlar</a>",
            "<a class=\"pill\" href=\"#v070-vitrin\">#v0.7.0 Vitrini</a>",
            "<a class=\"pill\" href=\"http://anka.local/onbellek\">ETag 304 Testi</a>",
            "<a class=\"pill\" href=\"http://anka.local/oturum\">Oturum (POST/Cookie)</a>",
            "<a class=\"pill\" href=\"http://anka.local/not\">Not Formu</a>",
            "<a class=\"pill\" href=\"http://anka.local/gelistirici\">Gelistirici Araclari</a>",
            "<a class=\"pill\" href=\"http://anka.local/kalkan\">Kalkan Testi</a>",
            "<a class=\"pill\" href=\"http://anka.local/cokme-testi\">Cokme Testi</a>",
            "</nav>",
            "</div>",
            "<h2>Telek Motoru Laboratuvari</h2>",
            "<div class=\"grid3\">",
            "<div class=\"gkart soluk\"><p id=\"depo_bilgi\">1. Sutun (localStorage)</p><p class=\"mono\">font-family: monospace + margin: 0 auto</p></div>",
            "<div class=\"gkart kirp\"><p>2. Sutun (Overflow Hidden / 92px)</p><p>Yukseklik siniri asan icerik kesilir; tasmalar komsu kutulari bozmaz.</p><p>Bu ucuncu satir maks yukseklik disinda kaldigi icin gizlenir.</p></div>",
            "<div class=\"gkart\"><p id=\"canli_saat\">Asenkron Saat: Yukleniyor...</p><button class=\"jsbtn\" onclick=\"saati_guncelle()\">Saati Yenile (fetch)</button></div>",
            "<div class=\"gkart gkart-genis\"><b>DOMParser + TextEncoder/Decoder + crypto + BroadcastChannel</b><p id=\"try_durum\">try/catch/finally hazir</p><p id=\"v050_api_ozet\">async/await ve class motoru bekleniyor...</p><p id=\"v070_api_ozet\" class=\"mono\">Paket 2 Web API bekleniyor...</p><p>Motor ilerlemesi: <progress value=\"100\" max=\"100\"></progress></p></div>",
            "<div class=\"gkart v070-anim\"><b>HTTP/2 Havuz + Deflate + Medya + Tuval</b><p>GOAWAY/RST_STREAM, permessage-deflate, DNS on-cozumleme, :has/:selection ve @keyframes.</p></div>",
            "</div>",
            "<div id=\"v070-vitrin\" class=\"card\">",
            "<fieldset><legend>v0.7.0 Yenilik Vitrini (Medya Kontrolu, Tuval ellipse/drawImage, :has, @keyframes &amp; Yerel Arama)</legend>",
            "<div class=\"v055-kutu v070-badge\">Telek v0.7.0 Hazir!</div>",
            "<canvas id=\"anka_tuval\" width=\"380\" height=\"88\" aria-label=\"Anka v0.7.0 Canli Tuval\" style=\"display:block; border:1px solid #93c5fd; border-radius:8px; margin:8px 0;\"></canvas>",
            "<audio id=\"v070_ses\" controls src=\"http://anka.local/bip.wav\"></audio>",
            "<p id=\"v060_ws_durum\" class=\"mono\">WebSocket: Baglaniyor...</p>",
            "<p id=\"v060_sse_durum\" class=\"mono\">EventSource: Baglaniyor...</p>",
            "<p class=\"yenilik-etiket\" id=\"v052_ozet\" data-motor=\"Telek\" data-surum=\"0.7.0\">HTTP/2 havuzu, :has(), ::selection, Audio/Canvas ve BroadcastChannel hazirlaniyor...</p>",
            "<input type=\"checkbox\" id=\"v055_chk\" class=\"v055-onay\" checked><label for=\"v055_chk\">CSS :checked + :has(...), ::selection, @keyframes ve HTML5 &lt;canvas&gt;/&lt;audio&gt; aktif</label>",
            "<div class=\"v055-bos\"></div>",
            "<ol class=\"v055-liste\"><li>HTTP/2 Kalici Havuz (GOAWAY/RST_STREAM) + RFC 7692 permessage-deflate + DNS On-Cozumleme</li><li>&lt;canvas&gt; drawImage/ellipse/globalAlpha + Coklu Gradyan + &lt;audio&gt;/&lt;video&gt; + WAV</li><li>CSS :has(), ::selection, rowspan+colspan, @keyframes + DOMParser/TextCodec/crypto/BroadcastChannel/Yerel Arama</li></ol>",
            "</fieldset>",
            "<details><summary>v0.7.0 Ayrintilarini Ac / Kapat (&lt;details&gt;)</summary>",
            "<p style=\"transform: translate(6px, 0px);\">• Ag &amp; Performans: Kalici H2Session havuzu, GOAWAY yeniden deneme, RFC 7692 WS sikistirma, DNS cache isinma ve telemetri.</p>",
            "<p>• Medya, CSS &amp; JS: drawImage(img/canvas), ellipse, globalAlpha, HTMLMediaElement JS API, RIFF/WAVE sure okuyucu, DOMParser, TextEncoder/TextDecoder, crypto.randomUUID(), BroadcastChannel ve anka.local/ara ters indeks.</p>",
            "</details>",
            "</div>",
            "<div class=\"satir\">",
            "<div class=\"kart\">",
            "<div data-rol=\"rozet\"><p>v0.7.0</p></div>",
            "<p id=\"js_sayac\">Yukleniyor...</p>",
            "<button class=\"jsbtn\" onclick=\"artir()\">+1 Artir (JS)</button>",
            "<button class=\"jsbtn\" onclick=\"not_ekle()\">+ DOM Ekle</button>",
            "<button class=\"jsbtn\" onclick=\"yanki_test()\">POST Yanki</button>",
            "<button class=\"jsreset\">Sifirla</button>",
            "<form onsubmit=\"vitrin_gonder()\">",
            "<input type=\"text\" name=\"canli_not\" id=\"canli_not\" placeholder=\"Canli yaz (Shift+Ok/fare surukle ile ::selection sec)...\" oninput=\"canli_yazi()\" onkeydown=\"tus_yakala()\">",
            "<input type=\"submit\" value=\"Olay Test Et\">",
            "</form>",
            "<div id=\"canli_onizleme\"></div>",
            "<div id=\"yanki_sonuc\" class=\"mono\">POST Yanki API Hazir</div>",
            "<ul id=\"dom_liste\"></ul>",
            "</div>",
            "<div id=\"duyuru\" class=\"sutun-flex\"><p>Telek v0.7.0 (Paket 2): HTTP/2 havuzu + permessage-deflate + DNS on-cozumleme, :has + ::selection + @keyframes + rowspan, drawImage/ellipse + &lt;audio&gt;/&lt;video&gt;, DOMParser + TextCodec + crypto + BroadcastChannel + anka.local/ara aktif.</p>",
            "<div class=\"kaydirma-kutu\">",
            "<p>1. Kalici HTTP/2 Pool + GOAWAY/RST_STREAM + WS permessage-deflate</p>",
            "<p>2. DNS On-Cozumleme + Bant Genisligi Sinirlama + Telemetri</p>",
            "<p>3. CSS :has(), ::selection, @keyframes + rowspan/colspan 2D izgara</p>",
            "<p>4. Canvas 2D drawImage/ellipse/globalAlpha + Cok Durakli Gradyan</p>",
            "<p>5. HTML5 &lt;audio&gt;/&lt;video&gt; kontrol cubugu + WAV okuyucu</p>",
            "<p>6. DOMParser, TextEncoder/TextDecoder, crypto, BroadcastChannel &amp; /ara</p>",
            "</div>",
            "<span class=\"gizli-yer\">Alan Koruyan Gizli Metin</span><span class=\"yok-say\">Akistan Cikarilan</span></div>",
            "</div>",
            "<div class=\"card\">",
            "<h2>v0.7.0 Motor Yetenek Tablosu (rowspan + colspan) &amp; SVG Vektor Vitrini</h2>",
            "<svg width=\"48\" height=\"40\" viewBox=\"0 0 48 40\" aria-label=\"Anka Vector Vitrin\">",
            "<ellipse cx=\"24\" cy=\"34\" rx=\"14\" ry=\"4\" fill=\"#cbd5e1\"/>",
            "<polygon points=\"24,4 38,28 10,28\" fill=\"#2563eb\" stroke=\"#0f172a\" stroke-width=\"1.5\"/>",
            "</svg>",
            "<table>",
            "<thead><tr><th>Alt Sistem</th><th>Yetenek</th><th>Durum</th></tr></thead>",
            "<tbody><tr><td rowspan=\"2\">Ag &amp; Performans</td><td>HTTP/2 Kalici Havuz + GOAWAY + RST_STREAM</td><td>Aktif</td></tr>",
            "<tr><td>WS permessage-deflate + DNS On-Cozumleme + Telemetri</td><td>Aktif</td></tr>",
            "<tr><td>Grafik &amp; CSS</td><td>Canvas drawImage/ellipse + :has/::selection/@keyframes + Audio/Video</td><td>Aktif</td></tr>",
            "<tr><td>JS &amp; Arama</td><td colspan=\"2\">DOMParser + TextEncoder/TextDecoder + crypto + BroadcastChannel + anka.local/ara</td></tr></tbody>",
            "</table>",
            "</div>",
            "<div class=\"card\"><img src=\"http://anka.local/anka-logo.bmp\" alt=\"Anka Telek Engine Piksel Amblemi\" width=\"380\" height=\"110\" style=\"object-fit: cover; border-radius: 10px;\"></div>",
            "</div>",
            "<script>",
            "let tiklama = 0;",
            "document.getElementById(\"js_sayac\").innerText = \"Anka JS Hazir! Tiklama Sayisi: 0\";",
            "let onizlemeFrag = document.createDocumentFragment();",
            "let onizlemeB = document.createElement(\"b\");",
            "onizlemeB.innerText = \"Olay + Attribute API:\";",
            "let onizlemeTxt = document.createElement(\"span\");",
            "onizlemeTxt.innerText = \" Hazir\";",
            "onizlemeFrag.appendChild(onizlemeB);",
            "onizlemeFrag.appendChild(onizlemeTxt);",
            "document.getElementById(\"canli_onizleme\").appendChild(onizlemeFrag);",
            "document.getElementById(\"canli_onizleme\").classList.add(\"hazir\");",
            "document.getElementById(\"canli_onizleme\").setAttribute(\"data-durum\", \"hazir\");",
            "console.log(\"Anka JS v0.7.0 baslatildi!\");",
            "const ankaCv = document.getElementById(\"anka_tuval\");",
            "const ankaSvgLogo = document.getElementById(\"anka_svg_logo\");",
            "if (ankaCv) {",
            "  const actx = ankaCv.getContext(\"2d\");",
            "  const grd = actx.createLinearGradient(0, 0, 380, 0);",
            "  grd.addColorStop(0, \"#0f172a\");",
            "  grd.addColorStop(1, \"#0d9488\");",
            "  actx.fillStyle = grd;",
            "  actx.fillRect(0, 0, 380, 88);",
            "  actx.globalAlpha = 0.85;",
            "  actx.fillStyle = \"#f59e0b\";",
            "  actx.beginPath();",
            "  actx.ellipse(42, 44, 24, 15, -0.2, 0, 6.283, false);",
            "  actx.fill();",
            "  actx.globalAlpha = 1.0;",
            "  if (ankaSvgLogo) { actx.drawImage(ankaSvgLogo, 18, 12, 24, 24); }",
            "  actx.font = \"14px sans-serif\";",
            "  actx.fillStyle = \"#f8fafc\";",
            "  actx.fillText(\"Telek v0.7.0 Canvas 2D\", 82, 32);",
            "  actx.font = \"11px sans-serif\";",
            "  actx.fillStyle = \"#99f6e4\";",
            "  actx.fillText(\"ellipse + drawImage + globalAlpha + Audio\", 82, 56);",
            "}",
            "const v070Doc = new DOMParser().parseFromString(\"<div><b>DOMParser OK</b></div>\", \"text/html\");",
            "const v070Bytes = new TextEncoder().encode(\"Anka\");",
            "const v070Back = new TextDecoder().decode(v070Bytes);",
            "const v070Uuid = crypto.randomUUID().slice(0, 8);",
            "const v070BcRx = new BroadcastChannel(\"anka_vitrin\");",
            "const v070BcTx = new BroadcastChannel(\"anka_vitrin\");",
            "let bcMsg = \"-\";",
            "v070BcRx.onmessage = function(ev) { bcMsg = ev.data; };",
            "v070BcTx.postMessage(\"BC-OK\");",
            "document.getElementById(\"v070_api_ozet\").innerText = v070Doc.querySelector(\"b\").innerText + \" | Codec=\" + v070Back + \" | uuid=\" + v070Uuid + \" | \" + bcMsg;",
            "const v060Ws = new WebSocket(\"ws://anka.local/yanki\");",
            "v060Ws.onopen = function() { v060Ws.send(\"Telek 0.7.0\"); };",
            "v060Ws.onmessage = function(ev) { document.getElementById(\"v060_ws_durum\").innerText = \"WebSocket OK: \" + ev.data; v060Ws.close(); };",
            "const v060Es = new EventSource(\"http://anka.local/olay-akisi\");",
            "v060Es.onmessage = function(ev) { document.getElementById(\"v060_sse_durum\").innerText = \"EventSource OK (#\" + ev.lastEventId + \"): \" + ev.data; v060Es.close(); };",
            "const { motor: dsMotor, surum: dsSurum } = document.getElementById(\"v052_ozet\").dataset;",
            "const v055Klon = structuredClone({ motor: dsMotor, surum: dsSurum });",
            "const v055Ozet = document.getElementById(\"v052_ozet\");",
            "const v055Obs = new MutationObserver(function() {});",
            "v055Obs.observe(v055Ozet, { attributes: true, childList: true });",
            "let ozelAd = \"\";",
            "document.getElementById(\"v070-vitrin\").addEventListener(\"anka-hazir\", function(ev) { ozelAd = ev.detail.ozellik; });",
            "v055Ozet.dispatchEvent(new CustomEvent(\"anka-hazir\", { bubbles: true, detail: { ozellik: \"CustomEvent+Bubble\" } }));",
            "v055Ozet.setAttribute(\"data-canli\", \"ok\");",
            "const obsSayi = v055Obs.takeRecords().length;",
            "v055Obs.disconnect();",
            "let stackOk = false;",
            "try { throw new Error(\"iz\"); } catch (e) { stackOk = (\"\" + e.stack).length > 0; }",
            "v055Ozet.innerText = `${v055Klon.motor} v${v055Klon.surum}: ${ozelAd} | observer=${obsSayi} | stack=${stackOk}`;",
            "let piVal = Math.round(Math.PI * 100) / 100;",
            "let etiket = \" anka v0.7.0 \".trim().toUpperCase();",
            "let simdiIso = new Date().toDateString();",
            "Promise.reject(\"TestHatasi\").catch(e => `${etiket} ok (${e} | PI=${piVal} | ${simdiIso})`).then(msg => { document.getElementById(\"try_durum\").innerText = msg; });",
            "let demoUrl = new URL(\"http://anka.local/hosgeldiniz?motor=Telek&surum=0.7.0\");",
            "let reduceToplam = [10, 20, 30].reduce((a, b) => a + b, 0);",
            "class MotorProfili { constructor(ad, surum) { this.ad = ad; this.surum = surum; } etiket() { return `${this.ad} ${this.surum}`; } }",
            "let aktifMotor = new MotorProfili(\"Telek\", \"v0.7.0\");",
            "async function v050_ozet_yukle() {",
            "  try {",
            "    let res = await fetch(\"http://anka.local/durum-json\");",
            "    let veri = res.json();",
            "    document.getElementById(\"v050_api_ozet\").innerText = `class/async: ${aktifMotor.etiket()} | ${demoUrl.searchParams.get(\"motor\")} ${veri.motor} | reduce=${reduceToplam} | keys=${Object.keys(veri).length}`;",
            "  } catch (err) {",
            "    document.getElementById(\"v050_api_ozet\").innerText = \"Hata: \" + err.message;",
            "  }",
            "}",
            "v050_ozet_yukle();",
            "let onceki = localStorage.getItem(\"anka_ziyaret\");",
            "let ziyaret = 1;",
            "if (onceki != null) { ziyaret = (onceki - 0) + 1; }",
            "localStorage.setItem(\"anka_ziyaret\", ziyaret);",
            "sessionStorage.setItem(\"sekme_oturumu\", \"aktif\");",
            "document.getElementById(\"depo_bilgi\").innerText = \"localStorage Ziyaret: \" + ziyaret + \" | sessionStorage: \" + sessionStorage.getItem(\"sekme_oturumu\");",
            "function durum_yukle() {",
            "  fetch(\"http://anka.local/durum-json\").then(function(res) {",
            "    let veri = res.json();",
            "    let satirlar = [];",
            "    veri.ozellikler.forEach(function(item) {",
            "      satirlar.push(item);",
            "    });",
            "    document.getElementById(\"json_ozet\").innerText = veri.motor + \" (HTTP \" + res.status + \") | \" + satirlar.join(\" • \");",
            "  });",
            "}",
            "setTimeout(durum_yukle, 0);",
            "function saati_guncelle() {",
            "  fetch(\"http://anka.local/saat\").then(function(yanit) {",
            "    document.getElementById(\"canli_saat\").innerText = \"Canli: \" + yanit.text();",
            "  });",
            "}",
            "setTimeout(saati_guncelle, 400);",
            "function artir() {",
            "  tiklama++;",
            "  document.getElementById(\"js_sayac\").innerText = \"Tiklama Sayisi: \" + tiklama;",
            "  console.log(\"Butona tiklandi -> \" + tiklama);",
            "  if (tiklama >= 5) {",
            "    document.getElementById(\"js_sayac\").style.color = \"#dc2626\";",
            "  }",
            "}",
            "function not_ekle() {",
            "  tiklama++;",
            "  let liste = document.getElementById(\"dom_liste\");",
            "  let li = document.createElement(\"li\");",
            "  li.innerText = \"Dinamik DOM ogesi #\" + tiklama;",
            "  li.style.color = \"#1d4ed8\";",
            "  liste.insertBefore(li, liste.firstElementChild);",
            "  console.log(\"DOM insertBefore #\" + tiklama);",
            "}",
            "function yanki_test() {",
            "  fetch(\"http://anka.local/api-yankila\", {",
            "    method: \"POST\",",
            "    headers: { \"Content-Type\": \"application/json\" },",
            "    body: \"{\\\"surum\\\":\\\"0.7.0\\\"}\"",
            "  }).then(function(r) {",
            "    let v = r.json();",
            "    document.getElementById(\"yanki_sonuc\").innerText = \"Yanki HTTP \" + r.status + \" -> \" + v.method + \" \" + v.body;",
            "  });",
            "}",
            "function sifirla() {",
            "  tiklama = 0;",
            "  document.getElementById(\"js_sayac\").innerText = \"Sayac Sifirlandi: 0\";",
            "  document.getElementById(\"js_sayac\").style.color = \"#065f46\";",
            "  console.log(\"Sayac sifirlandi\");",
            "}",
            "function canli_yazi() {",
            "  let metin = document.getElementById(\"canli_not\").value;",
            "  document.getElementById(\"canli_onizleme\").innerHTML = \"<b>Canli Yazi:</b> \" + metin;",
            "}",
            "function tus_yakala() {",
            "  document.getElementById(\"canli_onizleme\").setAttribute(\"data-tus\", \"aktif\");",
            "}",
            "function vitrin_gonder() {",
            "  event.preventDefault();",
            "  let deger = document.getElementById(\"canli_not\").value;",
            "  document.getElementById(\"canli_onizleme\").innerHTML = \"<b>Submit Engellendi (DOM):</b> \" + deger;",
            "}",
            "let iptal_t = setTimeout(sifirla, 5000);",
            "clearTimeout(iptal_t);",
            "document.querySelector(\".jsreset\").addEventListener(\"click\", sifirla);",
            "</script>",
            "</body></html>"
        )
        .to_string()
    }
}

fn highlight_source_line(line: &str) -> String {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut out = String::with_capacity(len.saturating_mul(2));
    let mut span_count = 0usize;
    const MAX_SPANS: usize = 48;

    while i < len {
        if (span_count >= MAX_SPANS || i >= 400) && line.is_char_boundary(i) {
            out.push_str("<span class=\"tx\">");
            out.push_str(&html_escape(&line[i..]));
            out.push_str("</span>");
            break;
        }
        if line[i..].starts_with("<!--") {
            let end = line[i + 4..]
                .find("-->")
                .map_or(len, |rel| i + 4 + rel + 3);
            out.push_str("<span class=\"cm\">");
            out.push_str(&html_escape(&line[i..end]));
            out.push_str("</span>");
            i = end;
            span_count += 1;
            continue;
        }
        if bytes[i] == b'<' {
            let gt_opt = line[i..].find('>').map(|rel| i + rel);
            if let Some(gt) = gt_opt {
                let inner = &line[i..=gt];
                if !inner.contains([' ', '\t']) {
                    out.push_str("<span class=\"tg\">");
                    out.push_str(&html_escape(inner));
                    out.push_str("</span>");
                    i = gt + 1;
                    span_count += 1;
                    continue;
                }
            }
            let mut j = i + 1;
            while j < len && !bytes[j].is_ascii_whitespace() && bytes[j] != b'>' {
                j += 1;
            }
            out.push_str("<span class=\"tg\">");
            out.push_str(&html_escape(&line[i..j]));
            out.push_str("</span>");
            i = j;
            span_count += 1;

            while i < len && span_count < MAX_SPANS {
                if bytes[i].is_ascii_whitespace() {
                    let s = i;
                    while i < len && bytes[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    out.push_str(&html_escape(&line[s..i]));
                } else if bytes[i] == b'>' {
                    out.push_str("<span class=\"tg\">&gt;</span>");
                    i += 1;
                    span_count += 1;
                    break;
                } else if line[i..].starts_with("/>") {
                    out.push_str("<span class=\"tg\">/&gt;</span>");
                    i += 2;
                    span_count += 1;
                    break;
                } else if bytes[i] == b'"' || bytes[i] == b'\'' {
                    let q = bytes[i];
                    let s = i;
                    i += 1;
                    while i < len && bytes[i] != q {
                        i += 1;
                    }
                    if i < len {
                        i += 1;
                    }
                    out.push_str("<span class=\"st\">");
                    out.push_str(&html_escape(&line[s..i]));
                    out.push_str("</span>");
                    span_count += 1;
                } else if bytes[i] == b'=' {
                    out.push_str("<span class=\"br\">=</span>");
                    i += 1;
                    span_count += 1;
                } else {
                    let s = i;
                    while i < len
                        && !bytes[i].is_ascii_whitespace()
                        && !matches!(bytes[i], b'=' | b'>' | b'"' | b'\'')
                    {
                        i += 1;
                    }
                    out.push_str("<span class=\"at\">");
                    out.push_str(&html_escape(&line[s..i]));
                    out.push_str("</span>");
                    span_count += 1;
                }
            }
            continue;
        }
        let next_lt = line[i..].find('<').map_or(len, |rel| i + rel);
        out.push_str("<span class=\"tx\">");
        out.push_str(&html_escape(&line[i..next_lt]));
        out.push_str("</span>");
        i = next_lt;
        span_count += 1;
    }
    out
}

fn view_source_sayfasi(
    inner_raw: &str,
    cookie_header: Option<&str>,
    viewport_width: u32,
    shield_enabled: bool,
) -> LoadedPage {
    let mut inner_url_str = normalize_address(inner_raw);
    if shield_enabled {
        let (cleaned, _) = shield::strip_tracking_params(&inner_url_str);
        inner_url_str = cleaned;
    }
    let Ok(inner_url) = Url::parse(&inner_url_str) else {
        return LoadedPage::error(format!("Hata [view-source] Gecersiz adres: {inner_url_str}"));
    };

    let yanit = if inner_url.host == "anka.local" {
        let raw_http = dahili_anka_local_http(&inner_url, "GET", None, cookie_header);
        match parse_http_response(&raw_http) {
            Ok(r) => r,
            Err(e) => return LoadedPage::error(format!("Hata [view-source]: {e:?}")),
        }
    } else {
        match fetch_request(&inner_url, "GET", None, None, cookie_header, shield_enabled) {
            Ok(r) => r,
            Err(e) => return LoadedPage::error(format!("Hata [view-source] Baglanti hatasi: {e:?}")),
        }
    };

    let safe_url = html_escape(&inner_url_str);
    let mut headers_html = String::new();
    for (k, v) in yanit.headers.iter().take(12) {
        headers_html.push_str(&format!(
            "<li>{}: {}</li>",
            html_escape(k),
            html_escape(v)
        ));
    }

    let mut lines_html = String::new();
    let display_body: std::borrow::Cow<'_, str> =
        if yanit.body.lines().count() <= 5 && yanit.body.len() > 400 {
            let capped: String = yanit.body.chars().take(12_000).collect();
            std::borrow::Cow::Owned(capped.replace("><", ">\n<"))
        } else {
            std::borrow::Cow::Borrowed(&yanit.body)
        };
    let total_lines = display_body.lines().count();
    for (idx, line) in display_body.lines().take(200).enumerate() {
        let line_no = idx + 1;
        lines_html.push_str(&format!(
            "<p><span class=\"ln\">{line_no:03} | </span>{}</p>",
            highlight_source_line(line)
        ));
    }
    if total_lines > 200 {
        lines_html.push_str(&format!(
            "<p><span class=\"ln\">... ({} satir daha mevcut)</span></p>",
            total_lines - 200
        ));
    }
    if lines_html.is_empty() {
        lines_html = "<p><span class=\"ln\">(Bos govde)</span></p>".to_string();
    }

    let source_http = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n\
         <html><head><title>Kaynak: {safe_url}</title><style>\
         h1 {{ color: #1e293b; background-color: #f1f5f9; border: 1px solid #cbd5e1; border-radius: 8px; padding: 8px; }}\
         .pill {{ color: #1e40af; background-color: #dbeafe; border: 1px solid #93c5fd; border-radius: 6px; font-size: 14px; }}\
         .kod {{ color: #e2e8f0; background-color: #0f172a; border: 1px solid #334155; border-radius: 8px; padding: 10px; font-size: 13px; }}\
         .baslik {{ color: #0f172a; background-color: #f8fafc; border: 1px solid #cbd5e1; border-radius: 8px; padding: 8px; font-size: 14px; }}\
         .ln {{ color: #64748b; }}\
         .tg {{ color: #38bdf8; }}\
         .at {{ color: #a78bfa; }}\
         .st {{ color: #4ade80; }}\
         .cm {{ color: #94a3b8; font-style: italic; }}\
         .br {{ color: #94a3b8; }}\
         .tx {{ color: #e2e8f0; }}\
         </style></head><body>\
         <h1>Sayfa Kaynagi (view-source)</h1>\
         <nav>\
         <a class=\"pill\" href=\"{safe_url}\">Sayfaya Don</a>\
         <a class=\"pill\" href=\"http://anka.local/gelistirici\">Gelistirici (DevTools)</a>\
         <a class=\"pill\" href=\"http://anka.local/hosgeldiniz\">Ana Sayfa</a>\
         </nav>\
         <div class=\"baslik\"><p>Adres: {safe_url} | HTTP {status} | {len} bayt</p><ul>{headers_html}</ul></div>\
         <div class=\"kod\">{lines_html}</div>\
         </body></html>",
        status = yanit.status_code,
        len = yanit.body.len()
    );

    let view_url = Url::parse("http://anka.local/view-source").unwrap_or(inner_url);
    yaniti_canli_sayfaya_donustur(
        &view_url,
        &parse_http_response(&source_http).unwrap(),
        viewport_width,
        false,
        ShieldStats::default(),
        BTreeMap::new(),
        BTreeMap::new(),
    )
}

/// İndirme yöneticisi için tek seferlik indirme sonucu (`200`/`206` tamamlandı veya kısmi duraklatıldı).
pub(crate) enum RawDownloadFetch {
    Complete {
        url: String,
        bytes: Vec<u8>,
        suggested: String,
        status_code: u16,
    },
    Paused {
        partial_bytes: Vec<u8>,
    },
}

/// Belirtilen URL'deki ham baytları (`Range: bytes=<resume_from>-` ve iptal bayrağı desteğiyle) indirir.
pub(crate) fn fetch_raw_resource_with_resume(
    raw_address: &str,
    cookie_header: Option<&str>,
    shield_enabled: bool,
    resume_from: Option<usize>,
    on_progress: Option<&dyn Fn(usize, Option<usize>)>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<RawDownloadFetch, String> {
    let clean = normalize_address(raw_address);
    let url = Url::parse(&clean).map_err(|e| format!("Gecersiz URL ({clean}): {e:?}"))?;
    let last_seg = url
        .path
        .rsplit('/')
        .next()
        .unwrap_or("")
        .trim();
    let suggested = if last_seg.is_empty() {
        format!("{}.html", url.host.replace('.', "_"))
    } else if last_seg.contains('.') {
        last_seg.to_string()
    } else {
        format!("{last_seg}.html")
    };

    if url.host == "anka.local" {
        if url.path.contains("anka-logo") {
            let banner = DecodedImage::generate_anka_banner(380, 110);
            if let Some(cb) = on_progress {
                cb(banner.rgba.len(), Some(banner.rgba.len()));
            }
            return Ok(RawDownloadFetch::Complete {
                url: clean,
                bytes: banner.rgba,
                suggested: "anka-logo.rgba".to_string(),
                status_code: 200,
            });
        }
        let raw_http = dahili_anka_local_http(&url, "GET", None, cookie_header);
        let resp = parse_http_response(&raw_http)
            .map_err(|e| format!("Dahili yanit hatasi: {e:?}"))?;
        let bytes = resp.body.into_bytes();
        if let Some(cb) = on_progress {
            cb(bytes.len(), Some(bytes.len()));
        }
        return Ok(RawDownloadFetch::Complete {
            url: clean,
            bytes,
            suggested,
            status_code: 200,
        });
    }

    match anka_net::fetch_download_with_resume(
        &url,
        None,
        cookie_header,
        shield_enabled,
        resume_from,
        on_progress,
        cancel,
    )
    .map_err(|e| format!("Indirme hatasi ({clean}): {e:?}"))?
    {
        anka_net::DownloadOutcome::Complete(resp) => Ok(RawDownloadFetch::Complete {
            url: clean,
            bytes: resp.raw_body,
            suggested,
            status_code: resp.status_code,
        }),
        anka_net::DownloadOutcome::Paused { partial_body } => Ok(RawDownloadFetch::Paused {
            partial_bytes: partial_body,
        }),
    }
}

/// Belirtilen URL'deki ham baytları (`Vec<u8>`) ve önerilen dosya adını indirir (İndirme Yöneticisi için).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn fetch_raw_resource_with_progress(
    raw_address: &str,
    cookie_header: Option<&str>,
    shield_enabled: bool,
    on_progress: Option<&dyn Fn(usize, Option<usize>)>,
) -> Result<(String, Vec<u8>, String), String> {
    match fetch_raw_resource_with_resume(
        raw_address,
        cookie_header,
        shield_enabled,
        None,
        on_progress,
        None,
    )? {
        RawDownloadFetch::Complete {
            url,
            bytes,
            suggested,
            ..
        } => Ok((url, bytes, suggested)),
        RawDownloadFetch::Paused { .. } => Err("Indirme duraklatildi".to_string()),
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn fetch_raw_resource(
    raw_address: &str,
    cookie_header: Option<&str>,
    shield_enabled: bool,
) -> Result<(String, Vec<u8>, String), String> {
    fetch_raw_resource_with_progress(raw_address, cookie_header, shield_enabled, None)
}

pub fn motoru_calistir_istekli(
    hedef_adres: &str,
    method: &str,
    post_body: Option<&str>,
    cookie_header: Option<&str>,
    viewport_width: u32,
    shield_enabled: bool,
) -> LoadedPage {
    motoru_calistir_tam(
        hedef_adres,
        method,
        post_body,
        cookie_header,
        viewport_width,
        shield_enabled,
        BTreeMap::new(),
        BTreeMap::new(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn motoru_calistir_tam(
    hedef_adres: &str,
    method: &str,
    post_body: Option<&str>,
    cookie_header: Option<&str>,
    viewport_width: u32,
    shield_enabled: bool,
    initial_local: BTreeMap<String, String>,
    initial_session: BTreeMap<String, String>,
) -> LoadedPage {
    let mut temp_cache = HttpCache::new();
    motoru_calistir_onbellekli(
        hedef_adres,
        method,
        post_body,
        cookie_header,
        viewport_width,
        shield_enabled,
        initial_local,
        initial_session,
        &mut temp_cache,
    )
}

fn classify_network_error(err: &NetError) -> (&'static str, String) {
    match err {
        NetError::UnsupportedScheme(scheme) => (
            "Desteklenmeyen Protokol",
            format!("'{scheme}' protokolu Anka tarafindan desteklenmiyor."),
        ),
        NetError::MissingPort => (
            "Gecersiz Port / Adres",
            "Hedef sunucu icin gecerli port belirlenemedi.".to_string(),
        ),
        NetError::InvalidResponse => (
            "Bozuk veya Gecersiz HTTP Yaniti",
            "Sunucu beklenen HTTP/1.1 biciminde yanit dondurmedi.".to_string(),
        ),
        NetError::TooManyRedirects => (
            "Sonsuz Yonlendirme Dongusu",
            "Sayfa 5'ten fazla ardil yonlendirme (301/302/308) zinciri olusturdu.".to_string(),
        ),
        NetError::BlockedByShield(host) => (
            "Anka Kalkan Engeli",
            format!("{host} bilinen bir reklam/izleyici alani oldugu icin engellendi."),
        ),
        NetError::IoError(io_err) => {
            use std::io::ErrorKind;
            let msg_lc = io_err.to_string().to_ascii_lowercase();
            let title = if msg_lc.contains("tls")
                || msg_lc.contains("ssl")
                || msg_lc.contains("cert")
                || msg_lc.contains("handshake")
            {
                "TLS / Sertifika Baglanti Hatasi"
            } else if msg_lc.contains("dns")
                || msg_lc.contains("resolve")
                || msg_lc.contains("name or service")
                || io_err.kind() == ErrorKind::NotFound
            {
                "DNS Alan Adi Cozumlenemedi"
            } else {
                match io_err.kind() {
                    ErrorKind::TimedOut => "Baglanti Zaman Asimina Ugradi",
                    ErrorKind::ConnectionRefused => "Sunucu Baglantiyi Reddetti",
                    ErrorKind::ConnectionReset | ErrorKind::UnexpectedEof => {
                        "Baglanti Sunucu Tarafindan Kesildi"
                    }
                    _ => "Ag / Soket Baglanti Hatasi",
                }
            };
            (title, io_err.to_string())
        }
    }
}

fn build_network_error_http(target: &str, err: &NetError) -> String {
    let (title, detail) = classify_network_error(err);
    let safe_target = html_escape(target);
    let safe_title = html_escape(title);
    let safe_detail = html_escape(&detail);
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n\
         <html><head><title>{safe_title} — Anka Browser</title>\
         <style>\
         body {{ background-color: #f8fafc; font-family: sans-serif; padding: 20px; }}\
         .hata-kutu {{ max-width: 720px; margin: 18px auto; background-color: #ffffff; border: 1px solid #fecaca; border-left: 5px solid #dc2626; border-radius: 10px; padding: 18px; }}\
         h1 {{ color: #991b1b; font-size: 22px; margin: 0 0 8px 0; }}\
         p {{ color: #334155; font-size: 14px; line-height: 21px; }}\
         .kod {{ font-family: monospace; background-color: #fef2f2; border: 1px solid #fecaca; border-radius: 6px; padding: 8px; color: #7f1d1d; font-size: 13px; }}\
         .pill {{ display: inline-block; color: #ffffff; background-color: #2563eb; border-radius: 6px; padding: 7px 12px; font-size: 14px; text-decoration: none; margin-right: 8px; }}\
         .ikincil {{ display: inline-block; color: #1e293b; background-color: #e2e8f0; border-radius: 6px; padding: 7px 12px; font-size: 14px; text-decoration: none; }}\
         </style></head><body>\
         <div class=\"hata-kutu\">\
         <h1>Sayfa Yuklenemedi — {safe_title}</h1>\
         <p>Hedef adres: <b>{safe_target}</b></p>\
         <p class=\"kod\">Tani: {safe_detail}</p>\
         <p><a class=\"pill\" href=\"{safe_target}\">Yeniden Dene</a>\
         <a class=\"ikincil\" href=\"http://anka.local/hosgeldiniz\">Ana Sayfaya Don</a></p>\
         </div></body></html>"
    )
}

#[allow(clippy::too_many_arguments)]
pub fn motoru_calistir_onbellekli(
    hedef_adres: &str,
    method: &str,
    post_body: Option<&str>,
    cookie_header: Option<&str>,
    viewport_width: u32,
    shield_enabled: bool,
    initial_local: BTreeMap<String, String>,
    initial_session: BTreeMap<String, String>,
    http_cache: &mut HttpCache,
) -> LoadedPage {
    motoru_calistir_tam_onbellekli(
        hedef_adres,
        method,
        post_body,
        cookie_header,
        viewport_width,
        shield_enabled,
        initial_local,
        initial_session,
        http_cache,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn motoru_calistir_tam_onbellekli(
    hedef_adres: &str,
    method: &str,
    post_body: Option<&str>,
    cookie_header: Option<&str>,
    viewport_width: u32,
    shield_enabled: bool,
    initial_local: BTreeMap<String, String>,
    initial_session: BTreeMap<String, String>,
    http_cache: &mut HttpCache,
    decoded_image_cache: Option<&mut DecodedImageLruCache>,
) -> LoadedPage {
    let mut hedef = normalize_address(hedef_adres);
    if let Some(inner_raw) = hedef.strip_prefix("view-source:") {
        return view_source_sayfasi(inner_raw, cookie_header, viewport_width, shield_enabled);
    }
    let mut initial_stats = ShieldStats::default();
    if shield_enabled {
        let (clean_url, removed) = shield::strip_tracking_params(&hedef);
        hedef = clean_url;
        initial_stats.stripped_params += removed;
    }

    // İSTASYON 1: anka-url (Adresi Doğrama)
    let url = match Url::parse(&hedef) {
        Ok(u) => u,
        Err(hata) => {
            return LoadedPage::error(format!("Hata [anka-url] Gecersiz adres ({hedef}): {hata:?}"));
        }
    };

    // İSTASYON 2: anka-net (İnternetten, Yerel Diskten veya Dahili Sayfadan HTML İndirme + ETag 304)
    let (yanit, from_cache) = if url.host == "anka.local" {
        let cache_k = format!("http://{}{}", url.host, url.path);
        let inm = http_cache
            .conditional_headers(&cache_k)
            .into_iter()
            .find(|(k, _)| *k == "If-None-Match")
            .map(|(_, v)| v);
        let dahili_http =
            dahili_anka_local_http_with_headers(&url, method, post_body, cookie_header, inm.as_deref());
        match parse_http_response(&dahili_http) {
            Ok(r) => http_cache.resolve_or_store(&cache_k, method, r),
            Err(e) => {
                return LoadedPage::error(format!("Hata [anka-net] Dahili yanit hatasi: {e:?}"));
            }
        }
    } else {
        match fetch_with_cache(
            http_cache,
            &url,
            method,
            post_body,
            None,
            cookie_header,
            shield_enabled,
        ) {
            Ok((resp, hit)) => (resp, hit),
            Err(NetError::BlockedByShield(host)) => {
                initial_stats.record_request(&host);
                let blok_html = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n\
                     <html><head><title>Anka Kalkan Engelledi</title>\
                     <style>.uyari {{ color: #991b1b; background-color: #fef2f2; border: 1px solid #ef4444; padding: 14px; }}</style>\
                     </head><body><div class=\"uyari\"><h1>Anka Kalkan Bu Siteyi Engelledi</h1>\
                     <p>{host} alan adi bilinen bir reklam veya izleyici agi oldugu icin baglanti acilmadi.</p>\
                     <p><a href=\"http://anka.local/hosgeldiniz\">Ana Sayfaya Don</a></p></div></body></html>"
                );
                return yaniti_canli_sayfaya_donustur(
                    &url,
                    &parse_http_response(&blok_html).unwrap(),
                    viewport_width,
                    shield_enabled,
                    initial_stats,
                    initial_local,
                    initial_session,
                );
            }
            Err(hata) => {
                let err_msg = format!("Hata [anka-net] Baglanti kurulamadi ({hedef}): {hata:?}");
                let err_http = build_network_error_http(&hedef, &hata);
                if let Ok(err_resp) = parse_http_response(&err_http) {
                    let mut err_page = yaniti_canli_sayfaya_donustur(
                        &url,
                        &err_resp,
                        viewport_width,
                        shield_enabled,
                        initial_stats,
                        initial_local,
                        initial_session,
                    );
                    err_page.status_code = 0;
                    err_page.status_message = err_msg;
                    return err_page;
                }
                return LoadedPage::error(err_msg);
            }
        }
    };

    let mut page = yaniti_canli_sayfaya_donustur_tam(
        &url,
        &yanit,
        viewport_width,
        shield_enabled,
        initial_stats,
        initial_local,
        initial_session,
        Some(http_cache),
        decoded_image_cache,
    );
    page.from_cache = from_cache;
    page.cache_hits = http_cache.hits;
    if from_cache || page.cache_hits > 0 {
        page.refresh_status_message();
    }
    page
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--renderer-worker") {
        process_ipc::run_renderer_worker_stdio();
        return;
    }

    let mut headless = false;
    let mut baslangic_adresi: Option<String> = None;
    for arg in args {
        if arg == "--headless" {
            headless = true;
        } else if baslangic_adresi.is_none() {
            baslangic_adresi = Some(arg);
        }
    }
    let baslangic_adresi =
        baslangic_adresi.unwrap_or_else(|| "http://anka.local/hosgeldiniz".to_string());

    if !headless {
        // Windows'ta doğrudan gerçek yerel masaüstü penceresini (Win32 GDI) aç!
        #[cfg(windows)]
        {
            win32_gui::pencereyi_baslat(&baslangic_adresi);
            return;
        }

        // Linux'ta (Milis, Ubuntu, Fedora, Arch vb.) masaüstü ekranı varsa yerel GTK3 + Cairo penceresini aç!
        #[cfg(target_os = "linux")]
        {
            if linux_gui::pencereyi_baslat(&baslangic_adresi) {
                return;
            }
        }
    }

    // Ekransız (Headless / `--headless` / CI) ortamda terminal önizlemesi çalışır
    let sayfa = motoru_calistir(&baslangic_adresi, 860);
    println!(
        "Anka Browser v0.7.0 ({}) [{}] | page_bg={:?} -> {}",
        baslangic_adresi,
        sayfa.page_title.as_deref().unwrap_or("Adsız"),
        sayfa.page_bg,
        sayfa.status_message
    );
    for komut in &sayfa.display_list {
        println!(
            "[x:{:>2}, y:{:>3}, w:{:>3}, h:{:>3} | {:>2}px | fg({:>3},{:>3},{:>3}) bg({:?})] <{}> {}",
            komut.x,
            komut.y,
            komut.width,
            komut.height,
            komut.font_size,
            komut.color.r,
            komut.color.g,
            komut.color.b,
            komut.bg_color,
            komut.tag,
            komut.text
        );
    }
}
