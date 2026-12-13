// Anka Browser - Çok Süreçli (Multi-Process) Sekme İzolasyonu ve Sıfır-Crate IPC (v0.3.2)
// Her tarayıcı sekmesi, tarayıcı ana penceresinden (`Browser Process`) ayrı bir
// `--renderer-worker` işletim sistemi alt sürecinde (`Renderer Process`) çalışır.
// Bir sekme çökerse diğer sekmeler ve tarayıcı penceresi hayatta kalır!

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use anka_net::HttpCache;
use anka_paint::{DecodedImage, PaintCommand, RgbColor};
use anka_url::Url;

use crate::{
    DecodedImageLruCache, LoadedPage, html_motoru_calistir_kalkanli, html_motoru_calistir_tam,
    motoru_calistir_tam_onbellekli, normalize_address, storage_origin_from_url,
};

/// Bir sekmenin izole işçi sürecinden (`--renderer-worker`) ana arayüz sürecine
/// gönderdiği eksiksiz çizim anlık görüntüsü (Snapshot):
#[derive(Clone)]
pub struct RenderSnapshot {
    pub pid: u32,
    pub crashed: bool,
    pub page_title: Option<String>,
    pub page_bg: Option<RgbColor>,
    pub status_message: String,
    pub display_list: Vec<PaintCommand>,
    pub status_code: u16,
    pub body_len: usize,
    pub shield_blocked: usize,
    pub set_cookies: Vec<String>,
    pub js_logs: Vec<String>,
    pub has_pending_async: bool,
    pub storage_origin: String,
    pub local_storage: Vec<(String, String)>,
    pub local_storage_dirty: bool,
    pub favicon_href: Option<String>,
    pub select_menus: Vec<(usize, Vec<String>, usize)>,
    pub event_prevented: bool,
    pub anchors: Vec<(String, u32)>,
    pub js_scroll_y: Option<i32>,
    pub js_history_url: Option<String>,
    pub strict_transport_security: Option<String>,
    pub outgoing_broadcasts: Vec<(String, String)>,
    pub search_plain_text: String,
}

impl RenderSnapshot {
    pub fn empty() -> Self {
        Self {
            pid: 0,
            crashed: false,
            page_title: None,
            page_bg: None,
            status_message: String::new(),
            display_list: Vec::new(),
            status_code: 0,
            body_len: 0,
            shield_blocked: 0,
            set_cookies: Vec::new(),
            js_logs: Vec::new(),
            has_pending_async: false,
            storage_origin: String::new(),
            local_storage: Vec::new(),
            local_storage_dirty: false,
            favicon_href: None,
            select_menus: Vec::new(),
            event_prevented: false,
            anchors: Vec::new(),
            js_scroll_y: None,
            js_history_url: None,
            strict_transport_security: None,
            outgoing_broadcasts: Vec::new(),
            search_plain_text: String::new(),
        }
    }

    pub fn from_loaded_page(page: &LoadedPage, pid: u32) -> Self {
        let storage_origin = page
            .parsed_url
            .as_ref()
            .map(storage_origin_from_url)
            .unwrap_or_default();
        let dirty = page.js_runtime.local_storage_dirty;
        let local_storage = if dirty {
            page.js_runtime
                .local_storage
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        } else {
            Vec::new()
        };
        let search_plain_text = page
            .dom
            .as_ref()
            .map_or_else(String::new, |d| crate::search_index::extract_dom_plain_text(d, 3500));
        Self {
            pid,
            crashed: false,
            page_title: page.page_title.clone(),
            page_bg: page.page_bg,
            status_message: page.status_message.clone(),
            display_list: page.display_list.clone(),
            status_code: page.status_code,
            body_len: page.body_len,
            shield_blocked: page.shield_stats.total_blocked(),
            set_cookies: page.set_cookies.clone(),
            js_logs: page.js_runtime.logs.clone(),
            has_pending_async: page.js_runtime.has_pending_async() || page.has_active_animation,
            storage_origin,
            local_storage,
            local_storage_dirty: dirty,
            favicon_href: page.favicon_href.clone(),
            select_menus: page.collect_select_menus(),
            event_prevented: false,
            anchors: page.anchors.clone(),
            js_scroll_y: page.pending_scroll_y,
            js_history_url: page.pending_history_url.clone(),
            strict_transport_security: page.strict_transport_security.clone(),
            outgoing_broadcasts: Vec::new(),
            search_plain_text,
        }
    }

    /// Bir sekme işçi süreci (`PID`) beklenmedik şekilde çöktüğünde, tarayıcının
    /// diğer sekmelerini korumak için üretilen güvenli kurtarma sayfası:
    pub fn crashed_page(pid: u32, reason: &str) -> Self {
        let html = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n\
             <html><head><title>Sekme Coktu — Anka Kurtarma</title>\
             <style>\
             .kurtarma {{ color: #991b1b; background-color: #fef2f2; border: 2px solid #ef4444; padding: 14px; }}\
             h1 {{ color: #b91c1c; font-size: 24px; }}\
             p {{ color: #334155; font-size: 15px; }}\
             .pill {{ color: #1e40af; background-color: #dbeafe; border: 1px solid #93c5fd; font-size: 15px; }}\
             </style></head><body>\
             <div class=\"kurtarma\">\
             <h1>Bu Sekmenin Islem Sureci Coktu (PID: {pid})</h1>\
             <p>Cok surecli sekme izolasyonu sayesinde tarayici pencereniz ve diger acik sekmeleriniz hic etkilenmeden calismaya devam ediyor.</p>\
             <p>Detay: {reason}</p>\
             <a class=\"pill\" href=\"http://anka.local/hosgeldiniz\">Yeni Surecle Ana Sayfaya Don</a>\
             </div></body></html>"
        );
        let page = html_motoru_calistir_kalkanli("http://anka.local/cokme-kurtarma", &html, 860, true);
        let mut snap = Self::from_loaded_page(&page, pid);
        snap.crashed = true;
        snap.status_message = format!("Sekme Sureci Coktu (PID: {pid}) — Kurtarma Hazir");
        snap
    }
}

pub fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    let bytes = hex.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let val = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let (pairs, _) = bytes.as_chunks::<2>();
    for &[c_hi, c_lo] in pairs {
        let hi = val(c_hi)?;
        let lo = val(c_lo)?;
        out.push((hi << 4) | lo);
    }
    Some(out)
}

pub fn decode_hex_string(hex: &str) -> Option<String> {
    let raw = decode_hex(hex)?;
    Some(String::from_utf8_lossy(&raw).into_owned())
}

fn encode_opt_str_hex(opt: Option<&str>) -> String {
    match opt {
        Some(s) => format!("1:{}", encode_hex(s.as_bytes())),
        None => "0".to_string(),
    }
}

fn decode_opt_str_hex(raw: &str) -> Option<String> {
    if raw == "0" {
        return None;
    }
    let hex = raw.strip_prefix("1:")?;
    decode_hex_string(hex)
}

fn encode_rgb(c: RgbColor) -> String {
    format!("{},{},{}", c.r, c.g, c.b)
}

fn decode_rgb(s: &str) -> Option<RgbColor> {
    let mut it = s.split(',');
    let r = it.next()?.parse::<u8>().ok()?;
    let g = it.next()?.parse::<u8>().ok()?;
    let b = it.next()?.parse::<u8>().ok()?;
    Some(RgbColor { r, g, b })
}

fn encode_opt_rgb(opt: Option<RgbColor>) -> String {
    match opt {
        Some(c) => encode_rgb(c),
        None => "-".to_string(),
    }
}

fn decode_opt_rgb(s: &str) -> Option<RgbColor> {
    if s == "-" { None } else { decode_rgb(s) }
}

fn encode_opt_grad(opt: Option<(RgbColor, RgbColor, bool)>) -> String {
    match opt {
        Some((c1, c2, vert)) => format!("1:{};{};{}", encode_rgb(c1), encode_rgb(c2), u8::from(vert)),
        None => "0".to_string(),
    }
}

fn decode_opt_grad(s: &str) -> Option<(RgbColor, RgbColor, bool)> {
    let body = s.strip_prefix("1:")?;
    let mut parts = body.split(';');
    let c1 = decode_rgb(parts.next()?)?;
    let c2 = decode_rgb(parts.next()?)?;
    let vert = parts.next()? == "1";
    Some((c1, c2, vert))
}

fn encode_grad_stops(stops: &[(u16, RgbColor)]) -> String {
    if stops.is_empty() {
        return "-".to_string();
    }
    stops
        .iter()
        .map(|(pos, c)| format!("{pos}@{}", encode_rgb(*c)))
        .collect::<Vec<_>>()
        .join(";")
}

fn decode_grad_stops(s: &str) -> Vec<(u16, RgbColor)> {
    if s == "-" || s.is_empty() {
        return Vec::new();
    }
    s.split(';')
        .filter_map(|item| {
            let (p_s, rgb_s) = item.split_once('@')?;
            let pos = p_s.parse::<u16>().ok()?;
            let c = decode_rgb(rgb_s)?;
            Some((pos, c))
        })
        .collect()
}

/// Bir `RenderSnapshot` paketini pipe (`stdout -> stdin`) üzerinden tek parça halinde gönderilebilir metne çevirir.
pub fn serialize_snapshot(snap: &RenderSnapshot) -> String {
    let mut out = String::new();
    let title_enc = encode_opt_str_hex(snap.page_title.as_deref());
    let status_enc = encode_hex(snap.status_message.as_bytes());
    out.push_str(&format!(
        "META\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
        snap.pid,
        u8::from(snap.crashed),
        snap.status_code,
        snap.body_len,
        snap.shield_blocked,
        encode_opt_rgb(snap.page_bg),
        title_enc,
        status_enc,
        snap.display_list.len(),
        snap.set_cookies.len(),
        snap.js_logs.len()
    ));

    for cmd in &snap.display_list {
        let (img_meta, img_hex) = if let Some(img) = &cmd.image {
            (
                format!("1,{},{}", img.width, img.height),
                encode_hex(&img.rgba),
            )
        } else {
            ("0".to_string(), String::new())
        };
        out.push_str(&format!(
            "CMD\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            cmd.x,
            cmd.y,
            cmd.width,
            cmd.height,
            cmd.font_size,
            cmd.padding,
            encode_hex(cmd.text_align.as_bytes()),
            encode_rgb(cmd.color),
            encode_opt_rgb(cmd.bg_color),
            encode_opt_rgb(cmd.border_color),
            img_meta,
            img_hex,
            encode_hex(cmd.tag.as_bytes()),
            encode_hex(cmd.text.as_bytes()),
            encode_opt_str_hex(cmd.href.as_deref()),
            encode_opt_str_hex(cmd.image_src.as_deref()),
            encode_opt_str_hex(cmd.onclick.as_deref()),
            encode_opt_str_hex(cmd.input_name.as_deref()),
            encode_opt_str_hex(cmd.form_action.as_deref()),
            u8::from(cmd.is_submit),
            u8::from(cmd.is_password),
            u8::from(cmd.is_post_form),
            cmd.border_radius,
            u8::from(cmd.is_multiline),
            u8::from(cmd.has_shadow),
            u8::from(cmd.is_bold),
            u8::from(cmd.is_italic),
            encode_opt_str_hex(cmd.font_family.as_deref()),
            encode_opt_rgb(cmd.hover_color),
            encode_opt_rgb(cmd.hover_bg_color),
            encode_opt_grad(cmd.bg_gradient),
            u8::from(cmd.is_checked),
            encode_opt_str_hex(cmd.control_value.as_deref()),
            u8::from(cmd.is_fixed),
            cmd.sticky_top.map_or_else(|| "-".to_string(), |s| s.to_string()),
            cmd.shadow_layers,
            encode_opt_rgb(cmd.focus_border_color),
            encode_opt_rgb(cmd.focus_bg_color),
            u8::from(cmd.has_oninput),
            cmd.text_decoration,
            cmd.border_sides,
            u8::from(cmd.has_onkey),
            u8::from(cmd.has_onsubmit),
            cmd.font_weight,
            encode_opt_str_hex(cmd.scroll_key.as_deref()),
            cmd.scroll_max_y,
            cmd.scroll_offset_y,
            cmd.sticky_bottom.map_or_else(|| "-".to_string(), |s| s.to_string()),
            cmd.sticky_left.map_or_else(|| "-".to_string(), |s| s.to_string()),
            cmd.sticky_right.map_or_else(|| "-".to_string(), |s| s.to_string()),
            cmd.sticky_bounds.map_or_else(
                || "-".to_string(),
                |(x0, y0, x1, y1)| format!("{x0},{y0},{x1},{y1}")
            ),
            cmd.object_fit,
            cmd.progress_pct
                .map_or_else(|| "-".to_string(), |v| v.to_string()),
            cmd.clip_rect.map_or_else(
                || "-".to_string(),
                |(x0, y0, x1, y1)| format!("{x0},{y0},{x1},{y1}")
            ),
            cmd.rotate_mdeg,
            cmd.letter_spacing,
            cmd.clip_radius,
            cmd.shadow_dx,
            cmd.shadow_dy,
            cmd.shadow_blur,
            cmd.shadow_alpha,
            encode_opt_rgb(cmd.shadow_color),
            encode_grad_stops(&cmd.bg_gradient_stops),
            encode_opt_rgb(cmd.selection_bg),
            encode_opt_rgb(cmd.selection_color),
            cmd.media_kind,
            u8::from(cmd.media_playing),
            u8::from(cmd.media_muted),
            cmd.media_duration_ms,
            cmd.media_current_ms,
            encode_opt_str_hex(cmd.media_src.as_deref()),
        ));
    }
    for cookie in &snap.set_cookies {
        out.push_str(&format!("COOKIE\t{}\n", encode_hex(cookie.as_bytes())));
    }
    for log_line in &snap.js_logs {
        out.push_str(&format!("LOG\t{}\n", encode_hex(log_line.as_bytes())));
    }
    out.push_str(&format!("ASYNC\t{}\n", u8::from(snap.has_pending_async)));
    if let Some(fav) = &snap.favicon_href {
        out.push_str(&format!("FAV\t{}\n", encode_hex(fav.as_bytes())));
    }
    for (ord, opts, active) in &snap.select_menus {
        let joined: String = opts
            .iter()
            .map(|o| encode_hex(o.as_bytes()))
            .collect::<Vec<_>>()
            .join(",");
        out.push_str(&format!("SELMENU\t{ord}\t{active}\t{joined}\n"));
    }
    if snap.event_prevented {
        out.push_str("EVPREV\t1\n");
    }
    for (anchor_id, anchor_y) in snap.anchors.iter().take(512) {
        out.push_str(&format!(
            "ANCHOR\t{}\t{anchor_y}\n",
            encode_hex(anchor_id.as_bytes())
        ));
    }
    if let Some(sy) = snap.js_scroll_y {
        out.push_str(&format!("SCROLLY\t{sy}\n"));
    }
    if let Some(hu) = &snap.js_history_url {
        out.push_str(&format!("HISTURL\t{}\n", encode_hex(hu.as_bytes())));
    }
    if let Some(hsts) = &snap.strict_transport_security {
        out.push_str(&format!("HSTS\t{}\n", encode_hex(hsts.as_bytes())));
    }
    if !snap.search_plain_text.is_empty() {
        out.push_str(&format!(
            "STEXT\t{}\n",
            encode_hex(snap.search_plain_text.as_bytes())
        ));
    }
    for (ch, json_payload) in &snap.outgoing_broadcasts {
        out.push_str(&format!(
            "BCAST\t{}\t{}\n",
            encode_hex(ch.as_bytes()),
            encode_hex(json_payload.as_bytes())
        ));
    }
    if snap.local_storage_dirty {
        out.push_str(&format!(
            "LSYNC\t{}\t{}\n",
            encode_hex(snap.storage_origin.as_bytes()),
            snap.local_storage.len()
        ));
        for (k, v) in &snap.local_storage {
            out.push_str(&format!(
                "KV\t{}\t{}\n",
                encode_hex(k.as_bytes()),
                encode_hex(v.as_bytes())
            ));
        }
    }
    out.push_str("END\n");
    out
}

/// Pipe üzerinden gelen IPC satırlarını çözüp `RenderSnapshot` oluşturur.
/// Worker beklenmedik şekilde kapandıysa (`EOF`) hata döndürerek çökme kurtarmasını tetikler!
pub fn deserialize_snapshot<R: BufRead>(reader: &mut R) -> Result<RenderSnapshot, String> {
    let mut header = String::new();
    let n = reader
        .read_line(&mut header)
        .map_err(|e| format!("IPC okuma hatasi: {e}"))?;
    if n == 0 {
        return Err("Alt surec yanit vermeden kapandi (EOF)".to_string());
    }

    let meta_parts: Vec<&str> = header.trim_end_matches(['\r', '\n']).split('\t').collect();
    if meta_parts.len() != 12 || meta_parts[0] != "META" {
        return Err("Gecersiz IPC META basligi".to_string());
    }

    let pid = meta_parts[1].parse::<u32>().unwrap_or(0);
    let crashed = meta_parts[2] == "1";
    let status_code = meta_parts[3].parse::<u16>().unwrap_or(0);
    let body_len = meta_parts[4].parse::<usize>().unwrap_or(0);
    let shield_blocked = meta_parts[5].parse::<usize>().unwrap_or(0);
    let page_bg = decode_opt_rgb(meta_parts[6]);
    let page_title = decode_opt_str_hex(meta_parts[7]);
    let status_message = decode_hex_string(meta_parts[8]).unwrap_or_default();
    let cmd_count = meta_parts[9].parse::<usize>().unwrap_or(0);
    let cookie_count = meta_parts[10].parse::<usize>().unwrap_or(0);
    let log_count = meta_parts[11].parse::<usize>().unwrap_or(0);

    let mut display_list = Vec::with_capacity(cmd_count);
    for _ in 0..cmd_count {
        let mut line = String::new();
        let read_n = reader
            .read_line(&mut line)
            .map_err(|e| format!("IPC CMD okuma hatasi: {e}"))?;
        if read_n == 0 {
            return Err("Alt surec veri aktarimi sirasinda sonlandi".to_string());
        }
        let p: Vec<&str> = line.trim_end_matches(['\r', '\n']).split('\t').collect();
        if p.len() < 28 || p[0] != "CMD" {
            return Err("Bozuk IPC CMD satiri".to_string());
        }

        let image = if let Some(dims) = p[11].strip_prefix("1,") {
            let mut it = dims.split(',');
            let w = it.next().and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
            let h = it.next().and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
            let rgba = decode_hex(p[12]).unwrap_or_default();
            if w > 0 && h > 0 && rgba.len() == (w * h * 4) as usize {
                Some(DecodedImage {
                    width: w,
                    height: h,
                    rgba,
                })
            } else {
                None
            }
        } else {
            None
        };

        display_list.push(PaintCommand {
            tag: decode_hex_string(p[13]).unwrap_or_default(),
            text: decode_hex_string(p[14]).unwrap_or_default(),
            x: p[1].parse().unwrap_or(0),
            y: p[2].parse().unwrap_or(0),
            width: p[3].parse().unwrap_or(0),
            height: p[4].parse().unwrap_or(0),
            font_size: p[5].parse().unwrap_or(16),
            padding: p[6].parse().unwrap_or(0),
            text_align: decode_hex_string(p[7]).unwrap_or_else(|| "left".to_string()),
            color: decode_rgb(p[8]).unwrap_or(RgbColor { r: 0, g: 0, b: 0 }),
            bg_color: decode_opt_rgb(p[9]),
            border_color: decode_opt_rgb(p[10]),
            href: decode_opt_str_hex(p[15]),
            image_src: decode_opt_str_hex(p[16]),
            image,
            onclick: decode_opt_str_hex(p[17]),
            input_name: decode_opt_str_hex(p[18]),
            form_action: decode_opt_str_hex(p[19]),
            is_submit: p[20] == "1",
            is_password: p[21] == "1",
            is_post_form: p[22] == "1",
            border_radius: p[23].parse().unwrap_or(0),
            is_multiline: p[24] == "1",
            has_shadow: p[25] == "1",
            is_bold: p[26] == "1",
            font_weight: p
                .get(44)
                .and_then(|s| s.parse::<u16>().ok())
                .map(|w| w.clamp(100, 900))
                .unwrap_or_else(|| if p[26] == "1" { 700 } else { 400 }),
            is_italic: p[27] == "1",
            font_family: p.get(28).and_then(|s| decode_opt_str_hex(s)),
            hover_color: p.get(29).and_then(|s| decode_opt_rgb(s)),
            hover_bg_color: p.get(30).and_then(|s| decode_opt_rgb(s)),
            bg_gradient: p.get(31).and_then(|s| decode_opt_grad(s)),
            is_checked: p.get(32).is_some_and(|s| *s == "1"),
            control_value: p.get(33).and_then(|s| decode_opt_str_hex(s)),
            is_fixed: p.get(34).is_some_and(|s| *s == "1"),
            sticky_top: p.get(35).and_then(|s| (*s != "-").then(|| s.parse::<i32>().ok()).flatten()),
            shadow_layers: p
                .get(36)
                .and_then(|s| s.parse::<u8>().ok())
                .unwrap_or(u8::from(p[25] == "1")),
            focus_border_color: p.get(37).and_then(|s| decode_opt_rgb(s)),
            focus_bg_color: p.get(38).and_then(|s| decode_opt_rgb(s)),
            has_oninput: p.get(39).is_some_and(|s| *s == "1"),
            text_decoration: p.get(40).and_then(|s| s.parse::<u8>().ok()).unwrap_or(0),
            border_sides: p
                .get(41)
                .and_then(|s| s.parse::<u8>().ok())
                .unwrap_or_else(|| if decode_opt_rgb(p[10]).is_some() { 15 } else { 0 }),
            has_onkey: p.get(42).is_some_and(|s| *s == "1"),
            has_onsubmit: p.get(43).is_some_and(|s| *s == "1"),
            scroll_key: p.get(45).and_then(|s| decode_opt_str_hex(s)),
            scroll_max_y: p.get(46).and_then(|s| s.parse::<u32>().ok()).unwrap_or(0),
            scroll_offset_y: p.get(47).and_then(|s| s.parse::<u32>().ok()).unwrap_or(0),
            sticky_bottom: p
                .get(48)
                .and_then(|s| (*s != "-").then(|| s.parse::<i32>().ok()).flatten()),
            sticky_left: p
                .get(49)
                .and_then(|s| (*s != "-").then(|| s.parse::<i32>().ok()).flatten()),
            sticky_right: p
                .get(50)
                .and_then(|s| (*s != "-").then(|| s.parse::<i32>().ok()).flatten()),
            sticky_bounds: p.get(51).and_then(|s| {
                if *s == "-" {
                    return None;
                }
                let mut parts = s.split(',').filter_map(|v| v.parse::<i32>().ok());
                Some((parts.next()?, parts.next()?, parts.next()?, parts.next()?))
            }),
            object_fit: p.get(52).and_then(|s| s.parse::<u8>().ok()).unwrap_or(0),
            progress_pct: p
                .get(53)
                .and_then(|s| (*s != "-").then(|| s.parse::<u8>().ok()).flatten()),
            clip_rect: p.get(54).and_then(|s| {
                if *s == "-" {
                    return None;
                }
                let mut parts = s.split(',').filter_map(|v| v.parse::<i32>().ok());
                Some((parts.next()?, parts.next()?, parts.next()?, parts.next()?))
            }),
            rotate_mdeg: p.get(55).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0),
            letter_spacing: p.get(56).and_then(|s| s.parse::<i16>().ok()).unwrap_or(0),
            clip_radius: p.get(57).and_then(|s| s.parse::<u32>().ok()).unwrap_or(0),
            shadow_dx: p.get(58).and_then(|s| s.parse::<i16>().ok()).unwrap_or(0),
            shadow_dy: p.get(59).and_then(|s| s.parse::<i16>().ok()).unwrap_or(0),
            shadow_blur: p.get(60).and_then(|s| s.parse::<u16>().ok()).unwrap_or(0),
            shadow_alpha: p.get(61).and_then(|s| s.parse::<u8>().ok()).unwrap_or(0),
            shadow_color: p.get(62).and_then(|s| decode_opt_rgb(s)),
            bg_gradient_stops: p
                .get(63)
                .map(|s| decode_grad_stops(s))
                .unwrap_or_default(),
            selection_bg: p.get(64).and_then(|s| decode_opt_rgb(s)),
            selection_color: p.get(65).and_then(|s| decode_opt_rgb(s)),
            media_kind: p.get(66).and_then(|s| s.parse::<u8>().ok()).unwrap_or(0),
            media_playing: p.get(67).is_some_and(|s| *s == "1"),
            media_muted: p.get(68).is_some_and(|s| *s == "1"),
            media_duration_ms: p.get(69).and_then(|s| s.parse::<u32>().ok()).unwrap_or(0),
            media_current_ms: p.get(70).and_then(|s| s.parse::<u32>().ok()).unwrap_or(0),
            media_src: p.get(71).and_then(|s| decode_opt_str_hex(s)),
        });
    }

    let mut set_cookies = Vec::with_capacity(cookie_count);
    for _ in 0..cookie_count {
        let mut line = String::new();
        let read_n = reader
            .read_line(&mut line)
            .map_err(|e| format!("IPC COOKIE okuma hatasi: {e}"))?;
        if read_n == 0 {
            return Err("Alt surec cerez aktarimi sirasinda sonlandi".to_string());
        }
        let hex = line
            .trim_end_matches(['\r', '\n'])
            .strip_prefix("COOKIE\t")
            .ok_or_else(|| "Bozuk IPC COOKIE satiri".to_string())?;
        if let Some(cookie_line) = decode_hex_string(hex) {
            set_cookies.push(cookie_line);
        }
    }

    let mut js_logs = Vec::with_capacity(log_count);
    for _ in 0..log_count {
        let mut line = String::new();
        let read_n = reader
            .read_line(&mut line)
            .map_err(|e| format!("IPC LOG okuma hatasi: {e}"))?;
        if read_n == 0 {
            return Err("Alt surec log aktarimi sirasinda sonlandi".to_string());
        }
        let hex = line
            .trim_end_matches(['\r', '\n'])
            .strip_prefix("LOG\t")
            .ok_or_else(|| "Bozuk IPC LOG satiri".to_string())?;
        if let Some(log_msg) = decode_hex_string(hex) {
            js_logs.push(log_msg);
        }
    }

    let mut has_pending_async = false;
    let mut storage_origin = String::new();
    let mut local_storage = Vec::new();
    let mut local_storage_dirty = false;
    let mut favicon_href = None;
    let mut select_menus = Vec::new();
    let mut event_prevented = false;
    let mut anchors = Vec::new();
    let mut js_scroll_y = None;
    let mut js_history_url = None;
    let mut strict_transport_security = None;
    let mut outgoing_broadcasts = Vec::new();
    let mut search_plain_text = String::new();

    loop {
        let mut line = String::new();
        let n_read = reader
            .read_line(&mut line)
            .map_err(|e| format!("IPC END okuma hatasi: {e}"))?;
        if n_read == 0 {
            return Err("IPC END isaretcisi eksik".to_string());
        }
        let tr = line.trim_end_matches(['\r', '\n']);
        if tr == "END" {
            break;
        }
        if let Some(async_flag) = tr.strip_prefix("ASYNC\t") {
            has_pending_async = async_flag == "1";
        } else if let Some(evp_flag) = tr.strip_prefix("EVPREV\t") {
            event_prevented = evp_flag == "1";
        } else if let Some(anchor_rest) = tr.strip_prefix("ANCHOR\t") {
            if let Some((a_hex, y_s)) = anchor_rest.split_once('\t')
                && let (Some(a_id), Ok(y_val)) = (decode_hex_string(a_hex), y_s.parse::<u32>())
            {
                anchors.push((a_id, y_val));
            }
        } else if let Some(sy_s) = tr.strip_prefix("SCROLLY\t") {
            js_scroll_y = sy_s.parse::<i32>().ok();
        } else if let Some(hu_hex) = tr.strip_prefix("HISTURL\t") {
            js_history_url = decode_hex_string(hu_hex);
        } else if let Some(hsts_hex) = tr.strip_prefix("HSTS\t") {
            strict_transport_security = decode_hex_string(hsts_hex);
        } else if let Some(st_hex) = tr.strip_prefix("STEXT\t") {
            if let Some(txt) = decode_hex_string(st_hex) {
                search_plain_text = txt;
            }
        } else if let Some(bc_rest) = tr.strip_prefix("BCAST\t") {
            if let Some((ch_hex, pl_hex)) = bc_rest.split_once('\t')
                && let (Some(ch), Some(pl)) =
                    (decode_hex_string(ch_hex), decode_hex_string(pl_hex))
            {
                outgoing_broadcasts.push((ch, pl));
            }
        } else if let Some(fav_hex) = tr.strip_prefix("FAV\t") {
            favicon_href = decode_hex_string(fav_hex);
        } else if let Some(sel_rest) = tr.strip_prefix("SELMENU\t") {
            let mut it = sel_rest.split('\t');
            let ord = it.next().and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
            let active = it.next().and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
            let opts: Vec<String> = it
                .next()
                .unwrap_or("")
                .split(',')
                .filter(|s| !s.is_empty())
                .filter_map(decode_hex_string)
                .collect();
            select_menus.push((ord, opts, active));
        } else if let Some(lsync_rest) = tr.strip_prefix("LSYNC\t") {
            let mut it = lsync_rest.split('\t');
            let orig_hex = it.next().unwrap_or("");
            let kv_count = it
                .next()
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            storage_origin = decode_hex_string(orig_hex).unwrap_or_default();
            local_storage_dirty = true;
            for _ in 0..kv_count {
                let mut kv_line = String::new();
                let kn = reader
                    .read_line(&mut kv_line)
                    .map_err(|e| format!("IPC KV okuma hatasi: {e}"))?;
                if kn == 0 {
                    return Err("IPC KV aktarimi yarim kaldi".to_string());
                }
                if let Some(kv_rest) = kv_line.trim_end_matches(['\r', '\n']).strip_prefix("KV\t")
                    && let Some((k_hex, v_hex)) = kv_rest.split_once('\t')
                    && let (Some(k), Some(v)) =
                        (decode_hex_string(k_hex), decode_hex_string(v_hex))
                {
                    local_storage.push((k, v));
                }
            }
        } else {
            return Err("IPC END isaretcisi eksik".to_string());
        }
    }

    Ok(RenderSnapshot {
        pid,
        crashed,
        page_title,
        page_bg,
        status_message,
        display_list,
        status_code,
        body_len,
        shield_blocked,
        set_cookies,
        js_logs,
        has_pending_async,
        storage_origin,
        local_storage,
        local_storage_dirty,
        favicon_href,
        select_menus,
        event_prevented,
        anchors,
        js_scroll_y,
        js_history_url,
        strict_transport_security,
        outgoing_broadcasts,
        search_plain_text,
    })
}

/// İzole işçi sürecinin içinde yaşayan sekme motoru durumu:
pub struct WorkerState {
    current_page: Option<LoadedPage>,
    local_storage_by_origin: HashMap<String, BTreeMap<String, String>>,
    session_storage_by_origin: HashMap<String, BTreeMap<String, String>>,
    http_cache: HttpCache,
    decoded_image_cache: DecodedImageLruCache,
}

impl WorkerState {
    pub fn new() -> Self {
        let http_cache = if !cfg!(test)
            && let Some(path) = anka_net::default_http_cache_path()
        {
            HttpCache::with_disk_path(path)
        } else {
            HttpCache::new()
        };
        Self {
            current_page: None,
            local_storage_by_origin: HashMap::new(),
            session_storage_by_origin: HashMap::new(),
            http_cache,
            decoded_image_cache: DecodedImageLruCache::default(),
        }
    }

    fn origin_for_address(addr: &str) -> String {
        Url::parse(&normalize_address(addr))
            .map(|u| storage_origin_from_url(&u))
            .unwrap_or_default()
    }

    fn initial_storages(&self, addr: &str) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
        let orig = Self::origin_for_address(addr);
        let loc = self
            .local_storage_by_origin
            .get(&orig)
            .cloned()
            .unwrap_or_default();
        let ses = self
            .session_storage_by_origin
            .get(&orig)
            .cloned()
            .unwrap_or_default();
        (loc, ses)
    }

    fn sync_and_snapshot(page: &mut LoadedPage, local_by_orig: &mut HashMap<String, BTreeMap<String, String>>, session_by_orig: &mut HashMap<String, BTreeMap<String, String>>, pid: u32) -> RenderSnapshot {
        if let Some(url) = page.parsed_url.as_ref() {
            let origin = storage_origin_from_url(url);
            if page.js_runtime.local_storage_dirty {
                local_by_orig.insert(origin.clone(), page.js_runtime.local_storage.clone());
            }
            if page.js_runtime.session_storage_dirty {
                session_by_orig.insert(origin, page.js_runtime.session_storage.clone());
            }
        }
        let mut snap = RenderSnapshot::from_loaded_page(page, pid);
        snap.outgoing_broadcasts = page.js_runtime.drain_outgoing_broadcasts();
        page.js_runtime.local_storage_dirty = false;
        page.js_runtime.session_storage_dirty = false;
        page.pending_scroll_y = None;
        page.pending_history_url = None;
        snap
    }

    pub fn process_request_line(&mut self, line: &str) -> Option<RenderSnapshot> {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        let parts: Vec<&str> = trimmed.split('\t').collect();
        let pid = std::process::id();

        match parts.as_slice() {
            ["SET_STORAGE", orig_hex, tsv_hex] => {
                let orig = decode_hex_string(orig_hex).unwrap_or_default();
                let tsv = decode_hex_string(tsv_hex).unwrap_or_default();
                let mut map = BTreeMap::new();
                for kv_line in tsv.lines() {
                    if let Some((kh, vh)) = kv_line.split_once('\t')
                        && let (Some(k), Some(v)) = (decode_hex_string(kh), decode_hex_string(vh))
                    {
                        map.insert(k, v);
                    }
                }
                self.local_storage_by_origin.insert(orig, map);
                Some(RenderSnapshot::empty())
            }
            ["LOAD", vw_s, sh_s, addr_hex] => {
                let vw = vw_s.parse::<u32>().unwrap_or(860);
                let shield_on = *sh_s != "0";
                let addr = decode_hex_string(addr_hex).unwrap_or_default();
                let (loc, ses) = self.initial_storages(&addr);
                let mut page = motoru_calistir_tam_onbellekli(
                    &addr,
                    "GET",
                    None,
                    None,
                    vw,
                    shield_on,
                    loc,
                    ses,
                    &mut self.http_cache,
                    Some(&mut self.decoded_image_cache),
                );
                let snap = Self::sync_and_snapshot(
                    &mut page,
                    &mut self.local_storage_by_origin,
                    &mut self.session_storage_by_origin,
                    pid,
                );
                self.current_page = Some(page);
                Some(snap)
            }
            ["LOAD", vw_s, sh_s, addr_hex, cookie_hex] => {
                let vw = vw_s.parse::<u32>().unwrap_or(860);
                let shield_on = *sh_s != "0";
                let addr = decode_hex_string(addr_hex).unwrap_or_default();
                let cookie_opt = decode_opt_str_hex(cookie_hex);
                let (loc, ses) = self.initial_storages(&addr);
                let mut page = motoru_calistir_tam_onbellekli(
                    &addr,
                    "GET",
                    None,
                    cookie_opt.as_deref(),
                    vw,
                    shield_on,
                    loc,
                    ses,
                    &mut self.http_cache,
                    Some(&mut self.decoded_image_cache),
                );
                let snap = Self::sync_and_snapshot(
                    &mut page,
                    &mut self.local_storage_by_origin,
                    &mut self.session_storage_by_origin,
                    pid,
                );
                self.current_page = Some(page);
                Some(snap)
            }
            ["POST", vw_s, sh_s, addr_hex, body_hex, cookie_hex] => {
                let vw = vw_s.parse::<u32>().unwrap_or(860);
                let shield_on = *sh_s != "0";
                let addr = decode_hex_string(addr_hex).unwrap_or_default();
                let body = decode_hex_string(body_hex).unwrap_or_default();
                let cookie_opt = decode_opt_str_hex(cookie_hex);
                let (loc, ses) = self.initial_storages(&addr);
                let mut page = motoru_calistir_tam_onbellekli(
                    &addr,
                    "POST",
                    Some(&body),
                    cookie_opt.as_deref(),
                    vw,
                    shield_on,
                    loc,
                    ses,
                    &mut self.http_cache,
                    Some(&mut self.decoded_image_cache),
                );
                let snap = Self::sync_and_snapshot(
                    &mut page,
                    &mut self.local_storage_by_origin,
                    &mut self.session_storage_by_origin,
                    pid,
                );
                self.current_page = Some(page);
                Some(snap)
            }
            ["LOAD_HTML", vw_s, sh_s, url_hex, html_hex] => {
                let vw = vw_s.parse::<u32>().unwrap_or(860);
                let shield_on = *sh_s != "0";
                let url_s = decode_hex_string(url_hex).unwrap_or_default();
                let raw_html = decode_hex_string(html_hex).unwrap_or_default();
                let (loc, ses) = self.initial_storages(&url_s);
                let mut page =
                    html_motoru_calistir_tam(&url_s, &raw_html, vw, shield_on, loc, ses);
                let snap = Self::sync_and_snapshot(
                    &mut page,
                    &mut self.local_storage_by_origin,
                    &mut self.session_storage_by_origin,
                    pid,
                );
                self.current_page = Some(page);
                Some(snap)
            }
            ["EVAL_JS", vw_s, js_hex] => {
                let vw = vw_s.parse::<u32>().unwrap_or(860);
                let js_code = decode_hex_string(js_hex).unwrap_or_default();
                let page = self.current_page.as_mut()?;
                page.run_inline_js(&js_code, vw);
                Some(Self::sync_and_snapshot(
                    page,
                    &mut self.local_storage_by_origin,
                    &mut self.session_storage_by_origin,
                    pid,
                ))
            }
            ["CTL", vw_s, tag_hex, ord_s, opt_s] => {
                let vw = vw_s.parse::<u32>().unwrap_or(860);
                let tag = decode_hex_string(tag_hex).unwrap_or_default();
                let ord = ord_s.parse::<usize>().unwrap_or(0);
                let opt_idx = opt_s.parse::<i32>().unwrap_or(-1);
                let page = self.current_page.as_mut()?;
                let _ = page.interact_control(vw, &tag, ord, opt_idx);
                Some(Self::sync_and_snapshot(
                    page,
                    &mut self.local_storage_by_origin,
                    &mut self.session_storage_by_origin,
                    pid,
                ))
            }
            ["INP", vw_s, name_hex, val_hex] => {
                let vw = vw_s.parse::<u32>().unwrap_or(860);
                let name = decode_hex_string(name_hex).unwrap_or_default();
                let val = decode_hex_string(val_hex).unwrap_or_default();
                let page = self.current_page.as_mut()?;
                let _ = page.dispatch_input_value(&name, &val, vw);
                Some(Self::sync_and_snapshot(
                    page,
                    &mut self.local_storage_by_origin,
                    &mut self.session_storage_by_origin,
                    pid,
                ))
            }
            ["KEY", vw_s, name_hex, key_hex, val_hex, run_inp_s] => {
                let vw = vw_s.parse::<u32>().unwrap_or(860);
                let name = decode_hex_string(name_hex).unwrap_or_default();
                let key_name = decode_hex_string(key_hex).unwrap_or_default();
                let val = decode_hex_string(val_hex).unwrap_or_default();
                let run_inp = *run_inp_s == "1";
                let page = self.current_page.as_mut()?;
                let prevented = page.dispatch_key_input(&name, &key_name, &val, run_inp, vw);
                let mut snap = Self::sync_and_snapshot(
                    page,
                    &mut self.local_storage_by_origin,
                    &mut self.session_storage_by_origin,
                    pid,
                );
                snap.event_prevented = prevented;
                Some(snap)
            }
            ["SUB", vw_s, action_hex, fields_raw] => {
                let vw = vw_s.parse::<u32>().unwrap_or(860);
                let action = decode_hex_string(action_hex).unwrap_or_default();
                let mut fields = Vec::new();
                for pair in fields_raw.split('&') {
                    if let Some((kh, vh)) = pair.split_once('=')
                        && let (Some(k), Some(v)) =
                            (decode_hex_string(kh), decode_hex_string(vh))
                    {
                        fields.push((k, v));
                    }
                }
                let page = self.current_page.as_mut()?;
                let prevented = page.dispatch_form_submit(&action, &fields, vw);
                let mut snap = Self::sync_and_snapshot(
                    page,
                    &mut self.local_storage_by_origin,
                    &mut self.session_storage_by_origin,
                    pid,
                );
                snap.event_prevented = prevented;
                Some(snap)
            }
            ["TICK", vw_s, ms_s] => {
                let vw = vw_s.parse::<u32>().unwrap_or(860);
                let elapsed_ms = ms_s.parse::<u64>().unwrap_or(0);
                let page = self.current_page.as_mut()?;
                if page.pump_async_tasks(elapsed_ms) {
                    page.re_render(vw);
                }
                Some(Self::sync_and_snapshot(
                    page,
                    &mut self.local_storage_by_origin,
                    &mut self.session_storage_by_origin,
                    pid,
                ))
            }
            ["SCROLL_BOX", vw_s, key_hex, delta_s] => {
                let vw = vw_s.parse::<u32>().unwrap_or(860);
                let key = decode_hex_string(key_hex).unwrap_or_default();
                let delta = delta_s.parse::<i32>().unwrap_or(0);
                let page = self.current_page.as_mut()?;
                let _ = page.scroll_box(&key, delta, vw);
                Some(RenderSnapshot::from_loaded_page(page, pid))
            }
            ["RESIZE", vw_s] => {
                let vw = vw_s.parse::<u32>().unwrap_or(860);
                let page = self.current_page.as_mut()?;
                page.re_render(vw);
                Some(RenderSnapshot::from_loaded_page(page, pid))
            }
            ["BCAST_DELIVER", vw_s, ch_hex, json_hex, orig_hex] => {
                let vw = vw_s.parse::<u32>().unwrap_or(860);
                let ch = decode_hex_string(ch_hex).unwrap_or_default();
                let payload = decode_hex_string(json_hex).unwrap_or_default();
                let origin = decode_hex_string(orig_hex).unwrap_or_default();
                let page = self.current_page.as_mut()?;
                let delivered = if let Some(dom) = page.dom.as_mut() {
                    page.js_runtime.deliver_broadcast(&ch, &payload, &origin, dom)
                } else {
                    0
                };
                if delivered > 0 {
                    let _ = page.pump_async_tasks(0);
                    page.re_render(vw);
                }
                Some(Self::sync_and_snapshot(
                    page,
                    &mut self.local_storage_by_origin,
                    &mut self.session_storage_by_origin,
                    pid,
                ))
            }
            _ => None,
        }
    }
}

/// `--renderer-worker` olarak başlatılan izole OS alt sürecinin ana IPC döngüsü:
pub fn run_renderer_worker_stdio() {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = BufWriter::new(stdout.lock());
    let mut state = WorkerState::new();

    for line_res in stdin.lock().lines() {
        let Ok(line) = line_res else {
            break;
        };
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed == "QUIT" {
            break;
        }
        if trimmed == "CRASH" {
            std::process::exit(101);
        }
        if let Some(rest) = trimmed.strip_prefix("LOAD\t")
            && let Some(addr_hex) = rest.split('\t').nth(2)
            && let Some(addr) = decode_hex_string(addr_hex)
            && addr.contains("anka.local/cokme-testi")
        {
            // Çok süreçli izolasyonu doğrulamak için yalnızca bu sekme sürecini sonlandır!
            std::process::exit(101);
        }

        let snap = state.process_request_line(trimmed).unwrap_or_else(|| {
            RenderSnapshot::from_loaded_page(
                &LoadedPage::error("IPC Worker: Gecersiz istek".to_string()),
                std::process::id(),
            )
        });
        let wire = serialize_snapshot(&snap);
        if out.write_all(wire.as_bytes()).is_err() || out.flush().is_err() {
            break;
        }
    }
}

enum WorkerBackend {
    Subprocess {
        child: Child,
        stdin: BufWriter<ChildStdin>,
        stdout: BufReader<ChildStdout>,
        pid: u32,
        dead: bool,
    },
    InProcess {
        worker: Box<WorkerState>,
        crashed: bool,
        virtual_pid: u32,
    },
}

/// Tarayıcı UI sürecinin her bir sekme için yönettiği izole işçi istemcisi:
pub struct TabWorkerClient {
    backend: WorkerBackend,
    allow_subprocess: bool,
}

impl TabWorkerClient {
    pub fn new(allow_subprocess: bool) -> Self {
        let backend = Self::create_backend(allow_subprocess);
        Self {
            backend,
            allow_subprocess,
        }
    }

    fn try_spawn_subprocess() -> Option<WorkerBackend> {
        let exe = std::env::current_exe().ok()?;
        let mut child = Command::new(exe)
            .arg("--renderer-worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let stdin = child.stdin.take()?;
        let stdout = child.stdout.take()?;
        let pid = child.id();
        Some(WorkerBackend::Subprocess {
            child,
            stdin: BufWriter::new(stdin),
            stdout: BufReader::new(stdout),
            pid,
            dead: false,
        })
    }

    fn create_backend(allow_subprocess: bool) -> WorkerBackend {
        if allow_subprocess && let Some(sub) = Self::try_spawn_subprocess() {
            return sub;
        }
        WorkerBackend::InProcess {
            worker: Box::new(WorkerState::new()),
            crashed: false,
            virtual_pid: std::process::id(),
        }
    }

    fn ensure_alive(&mut self) {
        let need_respawn = match &mut self.backend {
            WorkerBackend::Subprocess { child, dead, .. } => {
                *dead || !matches!(child.try_wait(), Ok(None))
            }
            WorkerBackend::InProcess { crashed, .. } => *crashed,
        };
        if need_respawn {
            self.shutdown_backend();
            self.backend = Self::create_backend(self.allow_subprocess);
        }
    }

    fn shutdown_backend(&mut self) {
        if let WorkerBackend::Subprocess {
            child,
            stdin,
            dead,
            ..
        } = &mut self.backend
        {
            if !*dead {
                let _ = stdin.write_all(b"QUIT\n");
                let _ = stdin.flush();
                if matches!(child.try_wait(), Ok(None)) {
                    let _ = child.kill();
                }
            }
            let _ = child.wait();
            *dead = true;
        }
    }

    fn send_command_line(&mut self, line: &str, respawn_if_dead: bool) -> RenderSnapshot {
        if respawn_if_dead {
            self.ensure_alive();
        }

        match &mut self.backend {
            WorkerBackend::Subprocess {
                child,
                stdin,
                stdout,
                pid,
                dead,
            } => {
                let worker_pid = *pid;
                if *dead || stdin.write_all(line.as_bytes()).is_err() || stdin.flush().is_err() {
                    *dead = true;
                    let _ = child.wait();
                    return RenderSnapshot::crashed_page(
                        worker_pid,
                        "Islem kanali kapandi (Broken pipe)",
                    );
                }
                match deserialize_snapshot(stdout) {
                    Ok(snap) => snap,
                    Err(reason) => {
                        *dead = true;
                        let exit_info = match child.wait() {
                            Ok(st) => format!("{reason} ({st})"),
                            Err(_) => reason,
                        };
                        RenderSnapshot::crashed_page(worker_pid, &exit_info)
                    }
                }
            }
            WorkerBackend::InProcess {
                worker,
                crashed,
                virtual_pid,
            } => {
                let trimmed = line.trim_end_matches(['\r', '\n']);
                if trimmed == "CRASH"
                    || trimmed
                        .strip_prefix("LOAD\t")
                        .and_then(|rest| rest.split('\t').nth(2))
                        .and_then(decode_hex_string)
                        .is_some_and(|a| a.contains("anka.local/cokme-testi"))
                {
                    *crashed = true;
                    return RenderSnapshot::crashed_page(
                        *virtual_pid,
                        "Simule edilmis isci surec cokmesi (exit status: 101)",
                    );
                }

                worker.process_request_line(trimmed).unwrap_or_else(|| {
                    RenderSnapshot::from_loaded_page(
                        &LoadedPage::error("InProcess Worker hatasi".to_string()),
                        *virtual_pid,
                    )
                })
            }
        }
    }

    pub fn load_url(
        &mut self,
        address: &str,
        viewport_width: u32,
        shield_enabled: bool,
        cookie_header: Option<&str>,
    ) -> RenderSnapshot {
        let cmd = format!(
            "LOAD\t{}\t{}\t{}\t{}\n",
            viewport_width,
            u8::from(shield_enabled),
            encode_hex(address.as_bytes()),
            encode_opt_str_hex(cookie_header)
        );
        self.send_command_line(&cmd, true)
    }

    pub fn post_url(
        &mut self,
        address: &str,
        body: &str,
        viewport_width: u32,
        shield_enabled: bool,
        cookie_header: Option<&str>,
    ) -> RenderSnapshot {
        let cmd = format!(
            "POST\t{}\t{}\t{}\t{}\t{}\n",
            viewport_width,
            u8::from(shield_enabled),
            encode_hex(address.as_bytes()),
            encode_hex(body.as_bytes()),
            encode_opt_str_hex(cookie_header)
        );
        self.send_command_line(&cmd, true)
    }

    pub fn load_html(
        &mut self,
        url: &str,
        raw_http: &str,
        viewport_width: u32,
        shield_enabled: bool,
    ) -> RenderSnapshot {
        let cmd = format!(
            "LOAD_HTML\t{}\t{}\t{}\t{}\n",
            viewport_width,
            u8::from(shield_enabled),
            encode_hex(url.as_bytes()),
            encode_hex(raw_http.as_bytes())
        );
        self.send_command_line(&cmd, true)
    }

    pub fn eval_js(&mut self, js_code: &str, viewport_width: u32) -> RenderSnapshot {
        let cmd = format!(
            "EVAL_JS\t{}\t{}\n",
            viewport_width,
            encode_hex(js_code.as_bytes())
        );
        self.send_command_line(&cmd, false)
    }

    pub fn sync_origin_storage(&mut self, origin: &str, entries: &BTreeMap<String, String>) {
        if origin.is_empty() {
            return;
        }
        let mut tsv = String::new();
        for (k, v) in entries {
            tsv.push_str(&format!(
                "{}\t{}\n",
                encode_hex(k.as_bytes()),
                encode_hex(v.as_bytes())
            ));
        }
        let cmd = format!(
            "SET_STORAGE\t{}\t{}\n",
            encode_hex(origin.as_bytes()),
            encode_hex(tsv.as_bytes())
        );
        let _ = self.send_command_line(&cmd, true);
    }

    pub fn resize(&mut self, viewport_width: u32) -> RenderSnapshot {
        let cmd = format!("RESIZE\t{viewport_width}\n");
        self.send_command_line(&cmd, false)
    }

    pub fn scroll_box(
        &mut self,
        viewport_width: u32,
        key: &str,
        delta_y: i32,
    ) -> RenderSnapshot {
        let cmd = format!(
            "SCROLL_BOX\t{}\t{}\t{}\n",
            viewport_width,
            encode_hex(key.as_bytes()),
            delta_y
        );
        self.send_command_line(&cmd, false)
    }

    pub fn tick_async(&mut self, viewport_width: u32, elapsed_ms: u64) -> RenderSnapshot {
        let cmd = format!("TICK\t{viewport_width}\t{elapsed_ms}\n");
        self.send_command_line(&cmd, false)
    }

    pub fn interact_control(
        &mut self,
        viewport_width: u32,
        tag: &str,
        ord: usize,
        opt_idx: i32,
    ) -> RenderSnapshot {
        let cmd = format!(
            "CTL\t{}\t{}\t{}\t{}\n",
            viewport_width,
            encode_hex(tag.as_bytes()),
            ord,
            opt_idx
        );
        self.send_command_line(&cmd, false)
    }

    pub fn dispatch_input_value(
        &mut self,
        viewport_width: u32,
        name: &str,
        value: &str,
    ) -> RenderSnapshot {
        let cmd = format!(
            "INP\t{}\t{}\t{}\n",
            viewport_width,
            encode_hex(name.as_bytes()),
            encode_hex(value.as_bytes())
        );
        self.send_command_line(&cmd, false)
    }

    pub fn dispatch_key_event(
        &mut self,
        viewport_width: u32,
        name: &str,
        key_name: &str,
        candidate_value: &str,
        run_input: bool,
    ) -> RenderSnapshot {
        let cmd = format!(
            "KEY\t{}\t{}\t{}\t{}\t{}\n",
            viewport_width,
            encode_hex(name.as_bytes()),
            encode_hex(key_name.as_bytes()),
            encode_hex(candidate_value.as_bytes()),
            u8::from(run_input)
        );
        self.send_command_line(&cmd, false)
    }

    pub fn dispatch_form_submit_event(
        &mut self,
        viewport_width: u32,
        action: &str,
        fields: &[(String, String)],
    ) -> RenderSnapshot {
        let encoded_fields = if fields.is_empty() {
            "-".to_string()
        } else {
            fields
                .iter()
                .map(|(k, v)| {
                    format!(
                        "{}={}",
                        encode_hex(k.as_bytes()),
                        encode_hex(v.as_bytes())
                    )
                })
                .collect::<Vec<_>>()
                .join("&")
        };
        let cmd = format!(
            "SUB\t{}\t{}\t{}\n",
            viewport_width,
            encode_hex(action.as_bytes()),
            encoded_fields
        );
        self.send_command_line(&cmd, false)
    }

    pub fn deliver_broadcast(
        &mut self,
        viewport_width: u32,
        channel: &str,
        json_payload: &str,
        origin: &str,
    ) -> RenderSnapshot {
        let cmd = format!(
            "BCAST_DELIVER\t{}\t{}\t{}\t{}\n",
            viewport_width,
            encode_hex(channel.as_bytes()),
            encode_hex(json_payload.as_bytes()),
            encode_hex(origin.as_bytes())
        );
        self.send_command_line(&cmd, false)
    }
}

impl Drop for TabWorkerClient {
    fn drop(&mut self) {
        self.shutdown_backend();
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use crate::motoru_calistir_kalkanli;

    use super::*;

    #[test]
    fn test_ipc_snapshot_serileme_ve_cozme() {
        let page = motoru_calistir_kalkanli("http://anka.local/hosgeldiniz", 860, true);
        let original = RenderSnapshot::from_loaded_page(&page, 4242);

        let wire = serialize_snapshot(&original);
        let mut cursor = Cursor::new(wire.into_bytes());
        let decoded = deserialize_snapshot(&mut cursor).expect("IPC snapshot cozulmeli");

        assert_eq!(decoded.pid, 4242);
        assert_eq!(decoded.page_title, original.page_title);
        assert_eq!(decoded.status_message, original.status_message);
        assert_eq!(decoded.display_list.len(), original.display_list.len());
        assert_eq!(decoded.js_logs, original.js_logs);
        assert!(!decoded.js_logs.is_empty());
        assert!(
            decoded
                .display_list
                .iter()
                .any(|c| c.border_radius == 8 && c.has_shadow)
        );
        assert!(
            decoded
                .display_list
                .iter()
                .any(|c| c.tag == "a" && c.is_bold)
        );
        assert!(
            decoded
                .display_list
                .iter()
                .any(|c| c.is_italic)
        );

        // Gömülü bitmap görsel pikselleri de bozulmadan taşınmış olmalı!
        let orig_img = original
            .display_list
            .iter()
            .find(|c| c.image.is_some())
            .and_then(|c| c.image.as_ref())
            .expect("Anka amblemi bulunmali");
        let dec_img = decoded
            .display_list
            .iter()
            .find(|c| c.image.is_some())
            .and_then(|c| c.image.as_ref())
            .expect("Cozulen amblem bulunmali");
        assert_eq!(dec_img.width, orig_img.width);
        assert_eq!(dec_img.height, orig_img.height);
        assert_eq!(dec_img.rgba, orig_img.rgba);
    }

    #[test]
    fn test_ipc_eof_durumunda_hata_doner() {
        let mut empty = Cursor::new(Vec::<u8>::new());
        let res = deserialize_snapshot(&mut empty);
        assert!(res.is_err());
    }

    #[test]
    fn test_ipc_post_ve_set_cookie_tasima() {
        let mut worker = WorkerState::new();
        let req = format!(
            "POST\t860\t1\t{}\t{}\t0\n",
            encode_hex(b"http://anka.local/oturum"),
            encode_hex(b"kullanici=ekrem&sifre=1234")
        );
        let snap = worker
            .process_request_line(&req)
            .expect("POST istegi snapshot donmeli");
        assert!(
            snap.set_cookies
                .iter()
                .any(|c| c.contains("anka_user=ekrem"))
        );

        let wire = serialize_snapshot(&snap);
        let mut cursor = Cursor::new(wire.into_bytes());
        let decoded = deserialize_snapshot(&mut cursor).expect("POST snapshot cozulmeli");
        assert_eq!(decoded.set_cookies, snap.set_cookies);
        assert!(
            decoded
                .display_list
                .iter()
                .any(|b| b.text.contains("Hos geldiniz, ekrem!"))
        );

        // Parola kutusu ve POST form bayraklari GET /oturum icin de IPC uzerinden korunmali:
        let get_req = format!(
            "LOAD\t860\t1\t{}\t0\n",
            encode_hex(b"http://anka.local/oturum")
        );
        let form_snap = worker.process_request_line(&get_req).unwrap();
        let form_wire = serialize_snapshot(&form_snap);
        let mut form_cursor = Cursor::new(form_wire.into_bytes());
        let form_dec = deserialize_snapshot(&mut form_cursor).unwrap();
        let pw_cmd = form_dec
            .display_list
            .iter()
            .find(|c| c.input_name.as_deref() == Some("sifre"))
            .expect("sifre kutusu olmali");
        assert!(pw_cmd.is_password);
        assert!(pw_cmd.is_post_form);
    }

    #[test]
    fn test_ipc_async_tick_ve_has_pending_async() {
        let mut worker = WorkerState::new();
        let html = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
            "<html><body><p id=\"msg\">Baslangic</p>",
            "<script>setTimeout(function() { document.getElementById(\"msg\").innerText = \"Timer Tamam\"; }, 300);</script>",
            "</body></html>"
        );
        let load_req = format!(
            "LOAD_HTML\t860\t1\t{}\t{}\n",
            encode_hex(b"http://anka.local/async-test"),
            encode_hex(html.as_bytes())
        );
        let snap1 = worker.process_request_line(&load_req).unwrap();
        assert!(snap1.has_pending_async);
        let wire1 = serialize_snapshot(&snap1);
        let dec1 = deserialize_snapshot(&mut Cursor::new(wire1.into_bytes())).unwrap();
        assert!(dec1.has_pending_async);

        let snap2 = worker.process_request_line("TICK\t860\t350\n").unwrap();
        assert!(!snap2.has_pending_async);
        assert!(
            snap2
                .display_list
                .iter()
                .any(|c| c.text.contains("Timer Tamam"))
        );
    }

    #[test]
    fn test_ipc_storage_senkronizasyonu_ve_resize_yeniden_yerlesim() {
        let mut worker = WorkerState::new();
        let html = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
            "<html><head><style>",
            ".izg { display: grid; grid-template-columns: repeat(2, 1fr); gap: 8px; }",
            "@media (max-width: 600px) { .izg { grid-template-columns: 1fr; } }",
            "</style></head><body>",
            "<div class=\"izg\"><div><p>Kolon 1</p></div><div><p>Kolon 2</p></div></div>",
            "<script>localStorage.setItem(\"tercih\", \"gece\");</script>",
            "</body></html>"
        );
        let load_req = format!(
            "LOAD_HTML\t860\t1\t{}\t{}\n",
            encode_hex(b"http://anka.local/depo-resize"),
            encode_hex(html.as_bytes())
        );
        let snap1 = worker.process_request_line(&load_req).unwrap();
        assert!(snap1.local_storage_dirty);
        assert_eq!(snap1.storage_origin, "http://anka.local");
        let wire1 = serialize_snapshot(&snap1);
        let dec1 = deserialize_snapshot(&mut Cursor::new(wire1.into_bytes())).unwrap();
        assert!(dec1.local_storage_dirty);
        assert_eq!(
            dec1.local_storage,
            vec![("tercih".to_string(), "gece".to_string())]
        );

        let k1_g = dec1.display_list.iter().find(|c| c.text == "Kolon 1").unwrap();
        let k2_g = dec1.display_list.iter().find(|c| c.text == "Kolon 2").unwrap();
        assert_eq!(k1_g.y, k2_g.y);

        // Pencere 500px daraltilinca RESIZE komutu @media tek sutun kuralini devreye almali:
        let snap2 = worker.process_request_line("RESIZE\t500\n").unwrap();
        let k1_d = snap2.display_list.iter().find(|c| c.text == "Kolon 1").unwrap();
        let k2_d = snap2.display_list.iter().find(|c| c.text == "Kolon 2").unwrap();
        assert_eq!(k1_d.x, k2_d.x);
        assert!(k2_d.y > k1_d.y);
    }

    #[test]
    fn test_ipc_etag_304_onbellek_ve_font_hover_gradient_svg_tasima() {
        let mut worker = WorkerState::new();
        let cache_req = format!("LOAD\t860\t1\t{}\t0\n", encode_hex(b"http://anka.local/onbellek"));

        let snap1 = worker.process_request_line(&cache_req).unwrap();
        assert_eq!(snap1.status_code, 200);
        assert!(!snap1.status_message.contains("304 Onbellek"));

        // İkinci yüklemede Worker ETag ("anka-v038-1") gönderip 304 hit almalı:
        let snap2 = worker.process_request_line(&cache_req).unwrap();
        assert!(snap2.status_message.contains("304 Onbellek (Hits: 1)"));
        assert!(
            snap2
                .display_list
                .iter()
                .any(|c| c.text.contains("HTTP ETag"))
        );

        // Ana sayfadaki zengin JS + JSON.parse + Gradient + font-family + :hover + SVG IPC'den geçmeli:
        let home_req = format!(
            "LOAD\t900\t1\t{}\t0\n",
            encode_hex(b"http://anka.local/hosgeldiniz")
        );
        let home_snap = worker.process_request_line(&home_req).unwrap();
        let wire = serialize_snapshot(&home_snap);
        let dec = deserialize_snapshot(&mut Cursor::new(wire.into_bytes())).unwrap();

        assert!(
            dec.display_list
                .iter()
                .any(|c| c.text.contains("Telek v0.7.0 (HTTP 200)"))
        );
        assert!(
            dec.display_list
                .iter()
                .any(|c| c.text.contains("BroadcastChannel"))
        );
        assert!(dec.display_list.iter().any(|c| c.bg_gradient.is_some()));
        assert!(
            dec.display_list
                .iter()
                .any(|c| c.tag == "a" && c.hover_bg_color.is_some() && c.hover_color.is_some())
        );
        assert!(
            dec.display_list
                .iter()
                .any(|c| c.font_family.as_deref() == Some("monospace"))
        );
        let svg_cmd = dec
            .display_list
            .iter()
            .find(|c| c.tag == "svg")
            .expect("IPC uzerinden SVG komutu gelmeli");
        let svg_img = svg_cmd.image.as_ref().expect("SVG pikselleri tasinmali");
        assert_eq!(svg_img.width, 36);
        assert_eq!(svg_img.height, 36);
    }

    #[test]
    fn test_v042_ipc_fixed_ve_sticky_tasima() {
        let mut worker = WorkerState::new();
        let html = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
            "<html><head><style>",
            ".sabit { position: fixed; top: 0; left: 8px; }",
            ".yapiskan { position: sticky; top: 14px; }",
            "</style></head><body>",
            "<div class=\"sabit\"><p>SabitIPC</p></div>",
            "<div class=\"yapiskan\"><p>YapiskanIPC</p></div>",
            "</body></html>"
        );
        let load_req = format!(
            "LOAD_HTML\t860\t1\t{}\t{}\n",
            encode_hex(b"http://anka.local/ipc-v042"),
            encode_hex(html.as_bytes())
        );
        let snap = worker.process_request_line(&load_req).unwrap();
        let wire = serialize_snapshot(&snap);
        let dec = deserialize_snapshot(&mut Cursor::new(wire.into_bytes())).unwrap();

        let fixed = dec.display_list.iter().find(|c| c.text == "SabitIPC").unwrap();
        assert!(fixed.is_fixed);
        let sticky = dec
            .display_list
            .iter()
            .find(|c| c.text == "YapiskanIPC")
            .unwrap();
        assert_eq!(sticky.sticky_top, Some(14));
    }

    #[test]
    fn test_v043_ipc_focus_shadow_ve_oninput_tasima() {
        let mut worker = WorkerState::new();
        let html = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
            "<html><head><style>",
            ".kart { box-shadow: 0 1px 2px rgba(0,0,0,0.08), 0 6px 14px rgba(0,0,0,0.12); padding: 8px; }",
            "input:focus { border: 2px solid #2563eb; background-color: #eff6ff; }",
            "</style></head><body>",
            "<div class=\"kart\"><p id=\"onizleme\">Bos</p>",
            "<input id=\"alan\" name=\"alan\" type=\"text\" value=\"\" oninput=\"yansit()\">",
            "</div>",
            "<script>function yansit() { document.getElementById(\"onizleme\").innerText = \"Yazilan:\" + document.getElementById(\"alan\").value; }</script>",
            "</body></html>"
        );
        let load_req = format!(
            "LOAD_HTML\t860\t1\t{}\t{}\n",
            encode_hex(b"http://anka.local/ipc-v043"),
            encode_hex(html.as_bytes())
        );
        let snap = worker.process_request_line(&load_req).unwrap();
        let wire = serialize_snapshot(&snap);
        let dec = deserialize_snapshot(&mut Cursor::new(wire.into_bytes())).unwrap();

        assert!(dec.display_list.iter().any(|c| c.shadow_layers >= 2));
        let inp = dec
            .display_list
            .iter()
            .find(|c| c.input_name.as_deref() == Some("alan"))
            .unwrap();
        assert!(inp.has_oninput);
        assert!(inp.focus_border_color.is_some());
        assert!(inp.focus_bg_color.is_some());

        let inp_req = format!(
            "INP\t860\t{}\t{}\n",
            encode_hex(b"alan"),
            encode_hex(b"SelamAnka")
        );
        let after_snap = worker.process_request_line(&inp_req).unwrap();
        let after_wire = serialize_snapshot(&after_snap);
        let after_dec = deserialize_snapshot(&mut Cursor::new(after_wire.into_bytes())).unwrap();
        assert!(
            after_dec
                .display_list
                .iter()
                .any(|c| c.text == "Yazilan:SelamAnka")
        );
    }

    #[test]
    fn test_v044_ipc_text_decoration_borders_key_ve_submit_olaylari() {
        let mut worker = WorkerState::new();
        let html = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
            "<html><head><style>",
            ":root { --vu: #2563eb; }",
            ".sol { border-left: 3px solid var(--vu); padding: 6px; }",
            "a.duz { text-decoration: none; }",
            ".ust { text-decoration: line-through; }",
            "</style></head><body>",
            "<div class=\"sol\"><p id=\"durum\">Bekliyor</p></div>",
            "<a class=\"duz\" href=\"http://anka.local/hosgeldiniz\">DuzLink</a>",
            "<span class=\"ust\">Cizili</span>",
            "<form action=\"http://anka.local/gitme\" onsubmit=\"sub_yakala()\">",
            "  <input id=\"isim\" name=\"isim\" type=\"text\" value=\"Ilk\" onkeydown=\"key_yakala()\">",
            "  <textarea id=\"govde\" name=\"govde\">Metin</textarea>",
            "  <button type=\"submit\">Yolla</button>",
            "</form>",
            "<script>",
            "function key_yakala() {",
            "  document.getElementById(\"durum\").innerText = \"KEY:\" + event.key;",
            "  if (event.key == \"!\") { event.preventDefault(); }",
            "}",
            "function sub_yakala() {",
            "  event.preventDefault();",
            "  document.getElementById(\"durum\").innerText = \"SUB:\" + document.getElementById(\"isim\").value + \"|\" + document.getElementById(\"govde\").value;",
            "}",
            "</script>",
            "</body></html>"
        );
        let load_req = format!(
            "LOAD_HTML\t860\t1\t{}\t{}\n",
            encode_hex(b"http://anka.local/ipc-v044"),
            encode_hex(html.as_bytes())
        );
        let snap = worker.process_request_line(&load_req).unwrap();
        let wire = serialize_snapshot(&snap);
        let dec = deserialize_snapshot(&mut Cursor::new(wire.into_bytes())).unwrap();

        assert!(dec.display_list.iter().any(|c| c.border_sides == 8));
        let duz = dec.display_list.iter().find(|c| c.text == "DuzLink").unwrap();
        assert_eq!(duz.text_decoration, 1);
        let ust = dec.display_list.iter().find(|c| c.text == "Cizili").unwrap();
        assert_eq!(ust.text_decoration, 4);

        let inp = dec
            .display_list
            .iter()
            .find(|c| c.input_name.as_deref() == Some("isim"))
            .unwrap();
        assert!(inp.has_onkey);
        assert!(inp.has_onsubmit);

        // `KEY` eventi: `!` tusu `event.preventDefault()` tetiklemeli ve IPC'den tasinmali:
        let key_req = format!(
            "KEY\t860\t{}\t{}\t{}\t1\n",
            encode_hex(b"isim"),
            encode_hex(b"!"),
            encode_hex(b"Ilk!")
        );
        let key_snap = worker.process_request_line(&key_req).unwrap();
        let key_wire = serialize_snapshot(&key_snap);
        let key_dec = deserialize_snapshot(&mut Cursor::new(key_wire.into_bytes())).unwrap();
        assert!(key_dec.event_prevented);
        assert!(key_dec.display_list.iter().any(|c| c.text == "KEY:!"));

        // `SUB` eventi: form alanlari guncellenip `onsubmit` calismali ve `event_prevented == true` donmeli:
        let sub_req = format!(
            "SUB\t860\t{}\t{}={}&{}={}\n",
            encode_hex(b"http://anka.local/gitme"),
            encode_hex(b"isim"),
            encode_hex(b"Ali"),
            encode_hex(b"govde"),
            encode_hex(b"Not2")
        );
        let sub_snap = worker.process_request_line(&sub_req).unwrap();
        let sub_wire = serialize_snapshot(&sub_snap);
        let sub_dec = deserialize_snapshot(&mut Cursor::new(sub_wire.into_bytes())).unwrap();
        assert!(sub_dec.event_prevented);
        assert!(sub_dec.display_list.iter().any(|c| c.text == "SUB:Ali|Not2"));
    }

    #[test]
    fn test_v045_ipc_font_weight_tasima_ve_flex_tablo_komutlari() {
        let mut worker = WorkerState::new();
        let html = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
            "<html><head><style>",
            ".ince { font-weight: 300; }",
            ".kalin { font-weight: 800; }",
            ".satir { display: flex; flex-wrap: wrap; justify-content: space-between; width: 220px; }",
            ".oge { width: 100px; }",
            "table { border-collapse: collapse; }",
            "td { border: 1px solid #64748b; width: 50px; }",
            "</style></head><body>",
            "<p class=\"ince\">Hafif300</p>",
            "<p class=\"kalin\">Agir800</p>",
            "<div class=\"satir\"><div class=\"oge k\">K1</div><div class=\"oge k\">K2</div><div class=\"oge k\">K3</div></div>",
            "<table><tr><td>C1</td><td>C2</td></tr></table>",
            "<script>",
            "document.querySelectorAll(\".k\").forEach(function(el) { el.innerText = el.innerText + \"*\"; });",
            "</script>",
            "</body></html>"
        );
        let load_req = format!(
            "LOAD_HTML\t860\t1\t{}\t{}\n",
            encode_hex(b"http://anka.local/ipc-v045"),
            encode_hex(html.as_bytes())
        );
        let snap = worker.process_request_line(&load_req).unwrap();
        let wire = serialize_snapshot(&snap);
        let dec = deserialize_snapshot(&mut Cursor::new(wire.into_bytes())).unwrap();

        let p300 = dec.display_list.iter().find(|c| c.text == "Hafif300").unwrap();
        assert_eq!(p300.font_weight, 300);
        let p800 = dec.display_list.iter().find(|c| c.text == "Agir800").unwrap();
        assert_eq!(p800.font_weight, 800);
        assert!(p800.is_bold);

        assert!(dec.display_list.iter().any(|c| c.text == "K1*"));
        assert!(dec.display_list.iter().any(|c| c.text == "K3*"));

        let cells: Vec<_> = dec
            .display_list
            .iter()
            .filter(|c| c.tag == "td" && c.text.is_empty())
            .collect();
        assert_eq!(cells.len(), 2);
        assert_eq!(cells[1].x, cells[0].x + cells[0].width);
    }

    #[test]
    fn test_v046_ipc_scroll_box_ve_kaydirma_verisi_tasima() {
        let mut worker = WorkerState::new();
        let html = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
            "<html><head><style>",
            "#kutu { overflow-y: auto; max-height: 54px; width: 220px; }",
            "#kutu p { margin: 4px 0; height: 22px; }",
            "</style></head><body>",
            "<div id=\"kutu\"><p>S1</p><p>S2</p><p>S3</p><p>S4</p><p>S5</p></div>",
            "</body></html>"
        );
        let load_req = format!(
            "LOAD_HTML\t860\t1\t{}\t{}\n",
            encode_hex(b"http://anka.local/ipc-scroll-v046"),
            encode_hex(html.as_bytes())
        );
        let snap = worker.process_request_line(&load_req).unwrap();
        let wire = serialize_snapshot(&snap);
        let dec = deserialize_snapshot(&mut Cursor::new(wire.into_bytes())).unwrap();

        let scroll_cmd = dec
            .display_list
            .iter()
            .find(|c| c.scroll_max_y > 0)
            .expect("IPC yaniti scroll_max_y > 0 tasimali");
        assert_eq!(scroll_cmd.scroll_offset_y, 0);
        let skey = scroll_cmd.scroll_key.clone().expect("scroll_key mevcut olmali");
        let max_y = scroll_cmd.scroll_max_y;
        assert!(dec.display_list.iter().any(|c| c.text == "S1"));
        assert!(!dec.display_list.iter().any(|c| c.text == "S5"));

        let scroll_req = format!(
            "SCROLL_BOX\t860\t{}\t{}\n",
            encode_hex(skey.as_bytes()),
            max_y
        );
        let snap2 = worker.process_request_line(&scroll_req).unwrap();
        let wire2 = serialize_snapshot(&snap2);
        let dec2 = deserialize_snapshot(&mut Cursor::new(wire2.into_bytes())).unwrap();

        let scroll_cmd2 = dec2
            .display_list
            .iter()
            .find(|c| c.scroll_key.as_deref() == Some(skey.as_str()))
            .unwrap();
        assert_eq!(scroll_cmd2.scroll_offset_y, max_y);
        assert!(!dec2.display_list.iter().any(|c| c.text == "S1"));
        assert!(dec2.display_list.iter().any(|c| c.text == "S5"));
    }

    #[test]
    fn test_v049_ipc_object_fit_progress_ve_details_tasima() {
        let mut worker = WorkerState::new();
        let html = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
            "<html><body>",
            "<img src=\"x.png\" style=\"width:100px; height:60px; object-fit:cover;\" />",
            "<progress value=\"40\" max=\"100\"></progress>",
            "<details><summary>Ozet</summary><p>Acilan Detay</p></details>",
            "</body></html>"
        );
        let load_req = format!(
            "LOAD_HTML\t900\t1\t{}\t{}\n",
            encode_hex(b"http://test.local/"),
            encode_hex(html.as_bytes()),
        );
        let snap1 = worker.process_request_line(&load_req).unwrap();
        let wire1 = serialize_snapshot(&snap1);
        let dec1 = deserialize_snapshot(&mut Cursor::new(wire1.into_bytes())).unwrap();

        assert!(dec1.display_list.iter().any(|c| c.tag == "img" && c.object_fit == 2));
        assert!(dec1.display_list.iter().any(|c| c.tag == "progress" && c.progress_pct == Some(40)));
        assert!(!dec1.display_list.iter().any(|c| c.text == "Acilan Detay"));

        let ctl_req = format!(
            "CTL\t900\t{}\t0\t-1\n",
            encode_hex(b"details_summary")
        );
        let snap2 = worker.process_request_line(&ctl_req).unwrap();
        assert!(snap2.display_list.iter().any(|c| c.text == "Acilan Detay"));

        let clip_html = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<html><head><style>.k{overflow:hidden;max-height:40px;}.rot{transform:rotate(-15deg);}.ls{letter-spacing:2px;}</style></head><body><div class=\"k\"><p>KlipMetin</p></div><div class=\"rot\">Donen</div><p class=\"ls\">Aralikli</p></body></html>";
        let clip_req = format!(
            "LOAD_HTML\t900\t1\t{}\t{}\n",
            encode_hex(b"http://test.local/clip"),
            encode_hex(clip_html.as_bytes()),
        );
        let snap3 = worker.process_request_line(&clip_req).unwrap();
        let dec3 = deserialize_snapshot(&mut Cursor::new(serialize_snapshot(&snap3).into_bytes())).unwrap();
        assert!(
            dec3.display_list
                .iter()
                .any(|c| c.text == "KlipMetin" && c.clip_rect.is_some())
        );
        assert!(
            dec3.display_list
                .iter()
                .any(|c| c.text == "Donen" && c.rotate_mdeg == -15_000)
        );
        assert!(
            dec3.display_list
                .iter()
                .any(|c| c.text == "Aralikli" && c.letter_spacing == 2)
        );
    }

    #[test]
    fn test_v060_canvas_ve_realtime_ipc_boru_hatti() {
        let mut worker = WorkerState::new();
        let html = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
            "<html><body>",
            "<canvas id=\"cv\" width=\"160\" height=\"50\"></canvas>",
            "<p id=\"ws_durum\">bekleniyor</p>",
            "<p id=\"sse_durum\">bekleniyor</p>",
            "<script>",
            "var c = document.getElementById('cv');",
            "var ctx = c.getContext('2d');",
            "ctx.fillStyle = '#0ea5e9';",
            "ctx.fillRect(0, 0, 160, 50);",
            "ctx.fillStyle = '#ffffff';",
            "ctx.fillText('ANKA', 12, 16);",
            "var ws = new WebSocket('ws://anka.local/yanki');",
            "ws.onopen = function() { ws.send('selam'); };",
            "ws.onmessage = function(e) { document.getElementById('ws_durum').textContent = e.data; };",
            "var es = new EventSource('http://anka.local/olay-akisi');",
            "es.onmessage = function(e) { document.getElementById('sse_durum').textContent = e.data; };",
            "</script>",
            "</body></html>",
        );
        let load_req = format!(
            "LOAD_HTML\t860\t1\t{}\t{}\n",
            encode_hex(b"http://anka.local/tuval-demo"),
            encode_hex(html.as_bytes()),
        );
        let snap = worker.process_request_line(&load_req).unwrap();
        let wire = serialize_snapshot(&snap);
        let dec = deserialize_snapshot(&mut Cursor::new(wire.into_bytes())).unwrap();

        let cv_cmd = dec
            .display_list
            .iter()
            .find(|c| c.tag == "canvas")
            .expect("canvas PaintCommand uretilmeli");
        assert_eq!(cv_cmd.width, 160);
        assert_eq!(cv_cmd.height, 50);
        let img = cv_cmd.image.as_ref().expect("canvas bitmap IPC'den gecmeli");
        assert_eq!((img.width, img.height), (160, 50));
        // #0ea5e9 = (14, 165, 233, 255) piksel dogrulamasi:
        assert_eq!(&img.rgba[0..4], &[14, 165, 233, 255]);
        assert!(dec.display_list.iter().any(|c| c.text == "Yankı: selam"));
        assert!(dec.display_list.iter().any(|c| c.text == "Telek SSE akisi canli"));
    }

    #[test]
    fn test_v070_medya_coklu_gradyan_selection_ve_broadcast_ipc() {
        let mut worker = WorkerState::new();
        let html = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
            "<html><head><title>Paket 2 IPC</title><style>",
            "::selection { background-color: #fde047; color: #0f172a; }",
            ".hero { background: linear-gradient(to right, #0f172a 0%, #2563eb 50%, #0d9488 100%); }",
            "</style></head><body>",
            "<div class=\"hero\"><p id=\"bilgi\">Anka Medya Baslik</p></div>",
            "<audio id=\"aud\" controls src=\"http://anka.local/bip.wav\"></audio>",
            "<script>",
            "var ch = new BroadcastChannel('sekme_sync');",
            "ch.postMessage('hazir-ipc');",
            "</script></body></html>",
        );
        let load_req = format!(
            "LOAD_HTML\t860\t1\t{}\t{}\n",
            encode_hex(b"http://anka.local/p2-ipc"),
            encode_hex(html.as_bytes()),
        );
        let snap = worker.process_request_line(&load_req).unwrap();
        let wire = serialize_snapshot(&snap);
        let dec = deserialize_snapshot(&mut Cursor::new(wire.into_bytes())).unwrap();

        let hero = dec
            .display_list
            .iter()
            .find(|c| c.bg_gradient_stops.len() == 3)
            .expect("3 durakli linear-gradient IPC'den gecmeli");
        assert_eq!(hero.bg_gradient_stops[1].0, 500);
        assert_eq!(hero.selection_bg, Some(RgbColor { r: 253, g: 224, b: 71 }));

        let au = dec
            .display_list
            .iter()
            .find(|c| c.tag == "audio")
            .expect("audio controls IPC'den gecmeli");
        assert_eq!(au.media_kind, 1);
        assert_eq!(au.media_duration_ms, 3000);
        assert!(dec.search_plain_text.contains("Anka Medya Baslik"));
        assert_eq!(
            dec.outgoing_broadcasts,
            vec![("sekme_sync".to_string(), "\"hazir-ipc\"".to_string())]
        );

        // BCAST_DELIVER komutu başka bir sekme worker'ına mesajı ulaştırmalı:
        let mut worker2 = WorkerState::new();
        let rx_html = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
            "<html><body><p id=\"alici\">bekliyor</p><script>",
            "var rx = new BroadcastChannel('sekme_sync');",
            "rx.onmessage = function(ev) { document.getElementById('alici').textContent = 'ALINDI:' + ev.data; };",
            "</script></body></html>",
        );
        let load2 = format!(
            "LOAD_HTML\t860\t1\t{}\t{}\n",
            encode_hex(b"http://anka.local/p2-alici"),
            encode_hex(rx_html.as_bytes()),
        );
        let _ = worker2.process_request_line(&load2).unwrap();
        let deliver_req = format!(
            "BCAST_DELIVER\t860\t{}\t{}\t{}\n",
            encode_hex(b"sekme_sync"),
            encode_hex(b"\"hazir-ipc\""),
            encode_hex(b"http://anka.local"),
        );
        let snap2 = worker2.process_request_line(&deliver_req).unwrap();
        let wire2 = serialize_snapshot(&snap2);
        let dec2 = deserialize_snapshot(&mut Cursor::new(wire2.into_bytes())).unwrap();
        assert!(dec2.display_list.iter().any(|c| c.text == "ALINDI:hazir-ipc"));
    }
}
