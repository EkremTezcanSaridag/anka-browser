// Anka Browser - Sayfa Yerleşimi, CSS Kutu Modeli ve Flexbox Motoru (İstasyon 5 - v0.2.6)
// Desteklenen özellikler:
// - Seçici eşleştirme (`tag`, `.class`, `#id`, `tag.class`, `h1, h2`) ve satır içi `style="..."`
// - CSS Kutu Modeli: `padding`, `margin`, `text-align` (`left` | `center` | `right`), `background-color`, `border`
// - Çok satırlı kart / paragraf birleştirme (satırlar ayrı çerçevelere bölünmez, tek kart içinde toplanır!)
// - CSS Flexbox (`display: flex` ve `gap`): Çocuk kutuları (kartlar, sütunlar) yatayda eşit genişlikle yan yana dizer!
// - Otomatik satır kaydırma (`wrap_text`), `<li>`, `<hr>`, `<img src alt width height>` ve inline `<a>`/`<span>`

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use anka_css::{CssRule, Declaration, KeyframesRule, parse_inline_declarations};
use anka_html::{DomNode, NodeType};

/// Ekrana çizilecek tek bir kutunun koordinatlarını, boyutunu ve stilini tutan paket:
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LayoutBox {
    // Hangi HTML etiketi? (örn: "h1", "p", "li", "hr", "img", "box")
    pub tag: String,

    // Kutunun içindeki yazı (örn: "Merhaba Anka!") — arka plan kapsayıcı kutularda boş olabilir
    pub text: String,

    // Ekranın sol kenarından uzaklığı (piksel)
    pub x: u32,

    // Ekranın üst kenarından uzaklığı (piksel)
    pub y: u32,

    // Kutunun genişliği (piksel)
    pub width: u32,

    // Kutunun yüksekliği (piksel)
    pub height: u32,

    // Yazının rengi (örn: "red", "black", "#ff5733")
    pub color: String,

    // Kutunun arka plan rengi (varsa, örn: "#f1f5f9")
    pub bg_color: Option<String>,

    // Kutunun çerçeve (border) rengi (varsa, örn: "#cbd5e1")
    pub border_color: Option<String>,

    // Yazının boyutu (piksel, örn: 32, 16)
    pub font_size: u32,

    // CSS `padding` (kutu iç boşluğu, piksel)
    pub padding: u32,

    // CSS `text-align` ("left", "center", "right")
    pub text_align: String,

    // Eğer bu kutu bir link (<a>) ise hedef adresi
    pub href: Option<String>,

    // Eğer bu kutu bir görsel (<img>) ise kaynak adresi (`src="..."`)
    pub image_src: Option<String>,

    // Eğer bu kutuda JavaScript tıklama olayı (`onclick="..."`) varsa çalıştırılacak JS kodu
    pub onclick: Option<String>,

    // HTML `<form action="..." method="GET|POST">` içindeki metin/şifre kutusu (`<input>`) ve gönderme bilgileri:
    pub input_name: Option<String>,
    pub form_action: Option<String>,
    pub is_submit: bool,
    pub is_password: bool,
    pub is_post_form: bool,
    pub is_multiline: bool,
    pub is_checked: bool,
    pub control_value: Option<String>,
    pub border_radius: u32,
    pub has_shadow: bool,
    pub shadow_layers: u8,
    pub shadow_dx: i16,
    pub shadow_dy: i16,
    pub shadow_blur: u16,
    pub shadow_alpha: u8,
    pub shadow_color: Option<String>,
    pub is_bold: bool,
    pub font_weight: u16,
    pub is_italic: bool,
    pub z_index: i32,
    pub opacity_pct: u8,
    pub font_family: Option<String>,
    pub hover_color: Option<String>,
    pub hover_bg_color: Option<String>,
    pub focus_border_color: Option<String>,
    pub focus_bg_color: Option<String>,
    pub is_fixed: bool,
    pub sticky_top: Option<i32>,
    pub sticky_bottom: Option<i32>,
    pub sticky_left: Option<i32>,
    pub sticky_right: Option<i32>,
    pub sticky_bounds: Option<(i32, i32, i32, i32)>,
    pub has_oninput: bool,
    pub text_decoration: u8,
    pub border_sides: u8,
    pub has_onkey: bool,
    pub has_onsubmit: bool,
    pub scroll_key: Option<String>,
    pub scroll_max_y: u32,
    pub scroll_offset_y: u32,
    pub object_fit: u8,
    pub progress_pct: Option<u8>,
    pub clip_rect: Option<(i32, i32, i32, i32)>,
    pub clip_radius: u32,
    pub rotate_mdeg: i32,
    pub letter_spacing: i16,
    pub selection_bg: Option<String>,
    pub selection_color: Option<String>,
    pub anim_name: Option<String>,
    pub anim_duration_ms: u32,
    pub anim_infinite: bool,
    pub transition_ms: u32,
    pub media_kind: u8,
    pub media_playing: bool,
    pub media_muted: bool,
    pub media_duration_ms: u32,
    pub media_current_ms: u32,
    pub media_src: Option<String>,
    #[doc(hidden)]
    pub hidden_by_visibility: bool,
    #[doc(hidden)]
    pub z_ctx: Option<(i32, i32)>,
    #[doc(hidden)]
    pub sticky_rel_insets: (i32, i32, i32, i32),
}

/// CSS `line-height` ölçüsü (`px` veya yazı boyutuna göre çarpan x100):
#[derive(Clone, Copy)]
enum LineHeightSpec {
    Px(u32),
    FactorX100(u32),
}

impl LineHeightSpec {
    fn parse(val: &str) -> Option<Self> {
        let temiz = val
            .split_whitespace()
            .next()?
            .trim()
            .strip_suffix("!important")
            .unwrap_or(val.split_whitespace().next()?.trim())
            .trim()
            .to_lowercase();
        if let Some(px) = temiz.strip_suffix("px") {
            return px.trim().parse::<u32>().ok().map(|v| Self::Px(v.clamp(10, 96)));
        }
        if let Ok(factor) = temiz.parse::<f32>()
            && factor > 0.0
        {
            return Some(Self::FactorX100(((factor * 100.0).round() as u32).clamp(80, 400)));
        }
        None
    }

    fn resolve(self, font_size: u32) -> u32 {
        match self {
            Self::Px(px) => px.max(font_size + 2),
            Self::FactorX100(fx) => ((font_size * fx) / 100).max(font_size + 2),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct LinearSpec {
    pct_milli: i32,
    px_milli: i32,
}

impl LinearSpec {
    fn from_pct_px(pct: f64, px: f64) -> Self {
        Self {
            pct_milli: (pct * 1000.0).round() as i32,
            px_milli: (px * 1000.0).round() as i32,
        }
    }

    fn resolve_i32(self, parent_width: u32) -> i32 {
        let total = (parent_width as i64 * self.pct_milli as i64) / 100_000
            + (self.px_milli as i64 / 1000);
        total.max(0) as i32
    }
}

/// CSS genişlik / yükseklik / esnek taban ölçüsü (`px`, `%`, `calc(...)`, `clamp(...)`, `min/max(...)`):
#[derive(Clone, Copy, PartialEq, Eq)]
enum SizeSpec {
    Px(u32),
    Percent(u32),
    Calc { pct_milli: i32, px_milli: i32 },
    Clamp {
        min: LinearSpec,
        pref: LinearSpec,
        max: LinearSpec,
    },
    Min(LinearSpec, LinearSpec),
    Max(LinearSpec, LinearSpec),
}

#[derive(Clone, Copy)]
struct CalcVal {
    pct: f64,
    px: f64,
    unitless: bool,
}

struct CalcParser<'a> {
    bytes: &'a [u8],
    pos: usize,
    font_size: f64,
    viewport_w: f64,
    viewport_h: f64,
}

impl<'a> CalcParser<'a> {
    fn new(src: &'a str, font_size: u32, viewport_w: u32, viewport_h: u32) -> Self {
        Self {
            bytes: src.as_bytes(),
            pos: 0,
            font_size: font_size.max(8) as f64,
            viewport_w: viewport_w.max(120) as f64,
            viewport_h: viewport_h.max(120) as f64,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.bytes.get(self.pos).copied()
    }

    fn starts_with_ci(&mut self, kw: &str) -> bool {
        self.skip_ws();
        let rem = &self.bytes[self.pos..];
        rem.get(..kw.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(kw.as_bytes()))
    }

    fn parse_expr(&mut self) -> Option<CalcVal> {
        let mut left = self.parse_term()?;
        while let Some(op) = self.peek() {
            match op {
                b'+' => {
                    self.pos += 1;
                    let right = self.parse_term()?;
                    left = CalcVal {
                        pct: left.pct + right.pct,
                        px: left.px + right.px,
                        unitless: left.unitless && right.unitless,
                    };
                }
                b'-' => {
                    self.pos += 1;
                    let right = self.parse_term()?;
                    left = CalcVal {
                        pct: left.pct - right.pct,
                        px: left.px - right.px,
                        unitless: left.unitless && right.unitless,
                    };
                }
                _ => break,
            }
        }
        Some(left)
    }

    fn parse_term(&mut self) -> Option<CalcVal> {
        let mut left = self.parse_factor()?;
        while let Some(op) = self.peek() {
            match op {
                b'*' => {
                    self.pos += 1;
                    let right = self.parse_factor()?;
                    left = if right.unitless {
                        CalcVal {
                            pct: left.pct * right.px,
                            px: left.px * right.px,
                            unitless: left.unitless,
                        }
                    } else if left.unitless {
                        CalcVal {
                            pct: right.pct * left.px,
                            px: right.px * left.px,
                            unitless: false,
                        }
                    } else {
                        return None;
                    };
                }
                b'/' => {
                    self.pos += 1;
                    let right = self.parse_factor()?;
                    if !right.unitless || right.px.abs() < 1e-9 {
                        return None;
                    }
                    left = CalcVal {
                        pct: left.pct / right.px,
                        px: left.px / right.px,
                        unitless: left.unitless,
                    };
                }
                _ => break,
            }
        }
        Some(left)
    }

    fn parse_comma_args(&mut self) -> Option<Vec<CalcVal>> {
        let mut args = Vec::new();
        loop {
            args.push(self.parse_expr()?);
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b')') => {
                    self.pos += 1;
                    return Some(args);
                }
                _ => return None,
            }
        }
    }

    fn parse_factor(&mut self) -> Option<CalcVal> {
        let ch = self.peek()?;
        if ch == b'+' {
            self.pos += 1;
            return self.parse_factor();
        }
        if ch == b'-' {
            self.pos += 1;
            let v = self.parse_factor()?;
            return Some(CalcVal {
                pct: -v.pct,
                px: -v.px,
                unitless: v.unitless,
            });
        }
        if self.starts_with_ci("calc(") {
            self.pos += 5;
            let inner = self.parse_expr()?;
            if self.peek() == Some(b')') {
                self.pos += 1;
                return Some(inner);
            }
            return None;
        }
        if self.starts_with_ci("clamp(") {
            self.pos += 6;
            let args = self.parse_comma_args()?;
            if args.len() == 3 && args.iter().all(|v| v.pct.abs() < 1e-6) {
                let lo = args[0].px.min(args[2].px);
                let hi = args[0].px.max(args[2].px);
                return Some(CalcVal {
                    pct: 0.0,
                    px: args[1].px.clamp(lo, hi),
                    unitless: args.iter().all(|v| v.unitless),
                });
            }
            return None;
        }
        if self.starts_with_ci("min(") {
            self.pos += 4;
            let args = self.parse_comma_args()?;
            if !args.is_empty() && args.iter().all(|v| v.pct.abs() < 1e-6) {
                let mut best = args[0].px;
                for v in &args[1..] {
                    best = best.min(v.px);
                }
                return Some(CalcVal {
                    pct: 0.0,
                    px: best,
                    unitless: args.iter().all(|v| v.unitless),
                });
            }
            return None;
        }
        if self.starts_with_ci("max(") {
            self.pos += 4;
            let args = self.parse_comma_args()?;
            if !args.is_empty() && args.iter().all(|v| v.pct.abs() < 1e-6) {
                let mut best = args[0].px;
                for v in &args[1..] {
                    best = best.max(v.px);
                }
                return Some(CalcVal {
                    pct: 0.0,
                    px: best,
                    unitless: args.iter().all(|v| v.unitless),
                });
            }
            return None;
        }
        if ch == b'(' {
            self.pos += 1;
            let inner = self.parse_expr()?;
            if self.peek() == Some(b')') {
                self.pos += 1;
                return Some(inner);
            }
            return None;
        }
        let start = self.pos;
        let mut saw_digit = false;
        let mut saw_dot = false;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b.is_ascii_digit() {
                saw_digit = true;
                self.pos += 1;
            } else if b == b'.' && !saw_dot {
                saw_dot = true;
                self.pos += 1;
            } else {
                break;
            }
        }
        if !saw_digit {
            return None;
        }
        let num_str = std::str::from_utf8(&self.bytes[start..self.pos]).ok()?;
        let num: f64 = num_str.parse().ok()?;
        let u_start = self.pos;
        while self.pos < self.bytes.len()
            && (self.bytes[self.pos].is_ascii_alphabetic() || self.bytes[self.pos] == b'%')
        {
            self.pos += 1;
        }
        let unit = std::str::from_utf8(&self.bytes[u_start..self.pos])
            .ok()?
            .to_ascii_lowercase();
        match unit.as_str() {
            "" => Some(CalcVal {
                pct: 0.0,
                px: num,
                unitless: num.abs() >= 1e-9,
            }),
            "px" => Some(CalcVal {
                pct: 0.0,
                px: num,
                unitless: false,
            }),
            "%" => Some(CalcVal {
                pct: num,
                px: 0.0,
                unitless: false,
            }),
            "em" => Some(CalcVal {
                pct: 0.0,
                px: num * self.font_size,
                unitless: false,
            }),
            "rem" => Some(CalcVal {
                pct: 0.0,
                px: num * 16.0,
                unitless: false,
            }),
            "vw" => Some(CalcVal {
                pct: 0.0,
                px: num * self.viewport_w / 100.0,
                unitless: false,
            }),
            "vh" => Some(CalcVal {
                pct: 0.0,
                px: num * self.viewport_h / 100.0,
                unitless: false,
            }),
            _ => None,
        }
    }
}

fn eval_css_calc_expr(
    val: &str,
    font_size: u32,
    viewport_w: u32,
    viewport_h: u32,
) -> Option<(f64, f64)> {
    let clean = val
        .trim()
        .strip_suffix("!important")
        .unwrap_or(val.trim())
        .trim();
    if clean.is_empty() {
        return None;
    }
    let mut parser = CalcParser::new(clean, font_size, viewport_w, viewport_h);
    let res = parser.parse_expr()?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return None;
    }
    Some((res.pct, res.px))
}

impl SizeSpec {
    fn parse_with_ctx(val: &str, font_size: u32, viewport_w: u32) -> Option<Self> {
        let trimmed = val
            .trim()
            .strip_suffix("!important")
            .unwrap_or(val.trim())
            .trim()
            .to_lowercase();
        if let Some(inner) = trimmed.strip_prefix("clamp(").and_then(|s| s.strip_suffix(')')) {
            let parts = split_top_level(inner, ',');
            if parts.len() == 3
                && let (Some((p0, x0)), Some((p1, x1)), Some((p2, x2))) = (
                    eval_css_calc_expr(parts[0], font_size, viewport_w, 600),
                    eval_css_calc_expr(parts[1], font_size, viewport_w, 600),
                    eval_css_calc_expr(parts[2], font_size, viewport_w, 600),
                )
            {
                return Some(SizeSpec::Clamp {
                    min: LinearSpec::from_pct_px(p0, x0),
                    pref: LinearSpec::from_pct_px(p1, x1),
                    max: LinearSpec::from_pct_px(p2, x2),
                });
            }
        }
        if let Some(inner) = trimmed.strip_prefix("min(").and_then(|s| s.strip_suffix(')')) {
            let parts = split_top_level(inner, ',');
            if parts.len() == 2
                && let (Some((p0, x0)), Some((p1, x1))) = (
                    eval_css_calc_expr(parts[0], font_size, viewport_w, 600),
                    eval_css_calc_expr(parts[1], font_size, viewport_w, 600),
                )
            {
                return Some(SizeSpec::Min(
                    LinearSpec::from_pct_px(p0, x0),
                    LinearSpec::from_pct_px(p1, x1),
                ));
            }
        }
        if let Some(inner) = trimmed.strip_prefix("max(").and_then(|s| s.strip_suffix(')')) {
            let parts = split_top_level(inner, ',');
            if parts.len() == 2
                && let (Some((p0, x0)), Some((p1, x1))) = (
                    eval_css_calc_expr(parts[0], font_size, viewport_w, 600),
                    eval_css_calc_expr(parts[1], font_size, viewport_w, 600),
                )
            {
                return Some(SizeSpec::Max(
                    LinearSpec::from_pct_px(p0, x0),
                    LinearSpec::from_pct_px(p1, x1),
                ));
            }
        }
        if trimmed.starts_with("calc(")
            || trimmed.contains("clamp(")
            || trimmed.contains("min(")
            || trimmed.contains("max(")
            || trimmed.contains("em")
            || trimmed.contains("vw")
            || trimmed.contains("vh")
        {
            let (pct, px) = eval_css_calc_expr(&trimmed, font_size, viewport_w, 600)?;
            if pct.abs() < 1e-6 && px >= 0.0 {
                return Some(SizeSpec::Px(px.round() as u32));
            }
            return Some(SizeSpec::Calc {
                pct_milli: (pct * 1000.0).round() as i32,
                px_milli: (px * 1000.0).round() as i32,
            });
        }
        let temiz = trimmed.split_whitespace().next()?.trim();
        if let Some(p) = temiz.strip_suffix('%') {
            return p.trim().parse::<u32>().ok().map(SizeSpec::Percent);
        }
        if let Some(px) = temiz.strip_suffix("px") {
            return px.trim().parse::<u32>().ok().map(SizeSpec::Px);
        }
        temiz.parse::<u32>().ok().map(SizeSpec::Px)
    }

    fn resolve(self, parent_width: u32) -> u32 {
        match self {
            SizeSpec::Px(px) => px,
            SizeSpec::Percent(pct) => (parent_width * pct.min(100)) / 100,
            SizeSpec::Calc {
                pct_milli,
                px_milli,
            } => {
                let total = (parent_width as i64 * pct_milli as i64) / 100_000
                    + (px_milli as i64 / 1000);
                total.max(0) as u32
            }
            SizeSpec::Clamp { min, pref, max } => {
                let a = min.resolve_i32(parent_width).max(0) as u32;
                let b = max.resolve_i32(parent_width).max(0) as u32;
                let val = pref.resolve_i32(parent_width).max(0) as u32;
                val.clamp(a.min(b), a.max(b))
            }
            SizeSpec::Min(a, b) => {
                (a.resolve_i32(parent_width).max(0) as u32)
                    .min(b.resolve_i32(parent_width).max(0) as u32)
            }
            SizeSpec::Max(a, b) => {
                (a.resolve_i32(parent_width).max(0) as u32)
                    .max(b.resolve_i32(parent_width).max(0) as u32)
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum OverflowMode {
    #[default]
    Visible,
    Hidden,
    Scroll,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum WordBreakMode {
    #[default]
    Normal,
    BreakWord,
    BreakAll,
}

/// İşaretli CSS konum ofseti (`px`, `%` veya `calc(...)`):
#[derive(Clone, Copy, PartialEq, Eq)]
struct OffsetSpec {
    pct_milli: i32,
    px_milli: i32,
}

impl OffsetSpec {
    fn resolve(self, basis: i32) -> i32 {
        let pct_part = (basis as f64) * (self.pct_milli as f64 / 100_000.0);
        let px_part = self.px_milli as f64 / 1000.0;
        (pct_part + px_part).round() as i32
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ListStyleType {
    Disc,
    Circle,
    Square,
    Decimal,
    None,
}

/// Bir HTML düğümüne uygulanmış CSS özelliklerinin çözümlenmiş paketi:
#[derive(Clone)]
struct ResolvedStyle {
    color: String,
    bg_color: Option<String>,
    border_color: Option<String>,
    border_sides: u8,
    border_radius: u32,
    border_radius_pct: Option<u32>,
    has_shadow: bool,
    shadow_layers: u8,
    shadow_dx: i16,
    shadow_dy: i16,
    shadow_blur: u16,
    shadow_alpha: u8,
    shadow_color: Option<String>,
    list_style_type: Option<ListStyleType>,
    font_bold: Option<bool>,
    font_weight: Option<u16>,
    font_italic: Option<bool>,
    font_family: Option<String>,
    font_size: u32,
    text_decoration: u8,
    text_transform: Option<u8>,
    letter_spacing: Option<i16>,
    white_space: Option<String>,
    word_break: Option<WordBreakMode>,
    text_overflow_ellipsis: bool,
    aspect_ratio_milli: Option<u32>,
    content: Option<String>,
    css_vars: Rc<HashMap<String, String>>,
    hover_color: Option<String>,
    hover_bg_color: Option<String>,
    focus_border_color: Option<String>,
    focus_bg_color: Option<String>,
    line_height: Option<LineHeightSpec>,
    box_sizing_border_box: bool,
    padding: u32,
    padding_top: u32,
    padding_right: u32,
    padding_bottom: u32,
    padding_left: u32,
    has_explicit_padding: bool,
    margin: u32,
    margin_top: u32,
    margin_bottom: u32,
    margin_auto_x: bool,
    gap: u32,
    width: Option<SizeSpec>,
    min_width: Option<SizeSpec>,
    max_width: Option<SizeSpec>,
    height: Option<SizeSpec>,
    min_height: Option<SizeSpec>,
    max_height: Option<SizeSpec>,
    viewport_w: u32,
    display: String,
    flex_direction: Option<String>,
    flex_wrap: Option<String>,
    flex_grow: f32,
    flex_shrink: f32,
    flex_basis: Option<SizeSpec>,
    justify_content: Option<String>,
    align_items: Option<String>,
    border_collapse: bool,
    grid_template_columns: Option<String>,
    grid_template_rows: Option<String>,
    grid_column: Option<String>,
    grid_row: Option<String>,
    overflow: OverflowMode,
    visibility: Option<String>,
    opacity_pct: Option<u8>,
    text_align: String,
    vertical_align: Option<String>,
    position: String,
    top: Option<OffsetSpec>,
    left: Option<OffsetSpec>,
    right: Option<OffsetSpec>,
    bottom: Option<OffsetSpec>,
    z_index: i32,
    object_fit: u8,
    bg_image: Option<String>,
    bg_size: u8,
    transform_dx: Option<(f64, f64)>,
    transform_dy: Option<(f64, f64)>,
    transform_scale_x_milli: i32,
    transform_scale_y_milli: i32,
    transform_rotate_mdeg: i32,
    anim_name: Option<String>,
    anim_duration_ms: u32,
    anim_infinite: bool,
    transition_ms: u32,
}

impl Default for ResolvedStyle {
    fn default() -> Self {
        Self {
            color: "black".to_string(),
            bg_color: None,
            border_color: None,
            border_sides: 0,
            border_radius: 0,
            border_radius_pct: None,
            has_shadow: false,
            shadow_layers: 0,
            shadow_dx: 0,
            shadow_dy: 0,
            shadow_blur: 0,
            shadow_alpha: 0,
            shadow_color: None,
            list_style_type: None,
            font_bold: None,
            font_weight: None,
            font_italic: None,
            font_family: None,
            font_size: 16,
            text_decoration: 0,
            text_transform: None,
            letter_spacing: None,
            white_space: None,
            word_break: None,
            text_overflow_ellipsis: false,
            aspect_ratio_milli: None,
            content: None,
            css_vars: Rc::default(),
            hover_color: None,
            hover_bg_color: None,
            focus_border_color: None,
            focus_bg_color: None,
            line_height: None,
            box_sizing_border_box: false,
            padding: 0,
            padding_top: 0,
            padding_right: 0,
            padding_bottom: 0,
            padding_left: 0,
            has_explicit_padding: false,
            margin: 0,
            margin_top: 0,
            margin_bottom: 0,
            margin_auto_x: false,
            gap: 12,
            width: None,
            min_width: None,
            max_width: None,
            height: None,
            min_height: None,
            max_height: None,
            viewport_w: 1024,
            display: "block".to_string(),
            flex_direction: None,
            flex_wrap: None,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: None,
            justify_content: None,
            align_items: None,
            border_collapse: false,
            grid_template_columns: None,
            grid_template_rows: None,
            grid_column: None,
            grid_row: None,
            overflow: OverflowMode::Visible,
            visibility: None,
            opacity_pct: None,
            text_align: "left".to_string(),
            vertical_align: None,
            position: "static".to_string(),
            top: None,
            left: None,
            right: None,
            bottom: None,
            z_index: 0,
            object_fit: 0,
            bg_image: None,
            bg_size: 0,
            transform_dx: None,
            transform_dy: None,
            transform_scale_x_milli: 1000,
            transform_scale_y_milli: 1000,
            transform_rotate_mdeg: 0,
            anim_name: None,
            anim_duration_ms: 0,
            anim_infinite: false,
            transition_ms: 0,
        }
    }
}

fn parse_shadow_px(tok: &str) -> Option<i16> {
    let clean = tok.trim().to_ascii_lowercase();
    let num_s = clean.strip_suffix("px").unwrap_or(&clean);
    if !clean.ends_with("px") && num_s != "0" {
        return None;
    }
    let val = num_s.parse::<f32>().ok()?;
    Some(val.round().clamp(-128.0, 128.0) as i16)
}

fn extract_rgba_alpha_u8(color_tok: &str) -> u8 {
    let lc = color_tok.trim().to_ascii_lowercase();
    if let Some(inner) = lc
        .strip_prefix("rgba(")
        .or_else(|| lc.strip_prefix("rgb("))
        .and_then(|s| s.strip_suffix(')'))
    {
        let parts: Vec<&str> = inner
            .split([',', ' ', '/'])
            .filter(|p| !p.is_empty())
            .collect();
        if let Some(raw_a) = parts.get(3) {
            let trimmed = raw_a.trim();
            if let Some(pct_s) = trimmed.strip_suffix('%')
                && let Ok(p) = pct_s.parse::<f32>()
            {
                return (p.clamp(0.0, 100.0) * 2.55).round() as u8;
            }
            if let Ok(a) = trimmed.parse::<f32>() {
                return (a.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    }
    40
}

fn parse_box_shadow_into(raw_val: &str, style: &mut ResolvedStyle) {
    let mut layer_count = 0usize;
    let mut best_score = 0u32;
    let mut best_dx: i16 = 0;
    let mut best_dy: i16 = 0;
    let mut best_blur: u16 = 0;
    let mut best_alpha: u8 = 0;
    let mut best_color: Option<String> = None;

    for part in split_top_level(raw_val, ',') {
        let trimmed = part.trim();
        let lc = trimmed.to_ascii_lowercase();
        if lc.is_empty() || matches!(lc.as_str(), "none" | "initial" | "unset") {
            continue;
        }
        let toks = split_css_ws_top_level(trimmed);
        let is_inset = toks.iter().any(|t| t.eq_ignore_ascii_case("inset"));
        if is_inset {
            continue;
        }
        layer_count += 1;
        let mut nums: Vec<i16> = Vec::new();
        let mut color_tok: Option<String> = None;
        for tok in toks {
            if let Some(px) = parse_shadow_px(&tok) {
                nums.push(px);
            } else if color_tok.is_none() {
                color_tok = Some(tok);
            }
        }
        let dx = nums.first().copied().unwrap_or(0);
        let dy = nums.get(1).copied().unwrap_or(0);
        let blur = nums.get(2).copied().unwrap_or(0).max(0) as u16;
        let alpha = color_tok.as_deref().map_or(36, extract_rgba_alpha_u8);
        let score = u32::from(blur)
            + u32::from(dy.unsigned_abs())
            + u32::from(dx.unsigned_abs())
            + 1;
        if score >= best_score {
            best_score = score;
            best_dx = dx;
            best_dy = dy;
            best_blur = blur;
            best_alpha = alpha;
            best_color = color_tok;
        }
    }

    if layer_count == 0 {
        style.shadow_layers = 0;
        style.has_shadow = false;
        style.shadow_dx = 0;
        style.shadow_dy = 0;
        style.shadow_blur = 0;
        style.shadow_alpha = 0;
        style.shadow_color = None;
    } else {
        style.shadow_layers = layer_count.min(3) as u8;
        style.has_shadow = true;
        style.shadow_dx = best_dx;
        style.shadow_dy = best_dy;
        style.shadow_blur = best_blur;
        style.shadow_alpha = best_alpha;
        style.shadow_color = best_color;
    }
}

fn parse_list_style_type(raw_val: &str) -> Option<ListStyleType> {
    for tok in raw_val.split_whitespace() {
        let clean = tok.trim().trim_end_matches("!important").to_ascii_lowercase();
        match clean.as_str() {
            "none" => return Some(ListStyleType::None),
            "disc" => return Some(ListStyleType::Disc),
            "circle" => return Some(ListStyleType::Circle),
            "square" => return Some(ListStyleType::Square),
            "decimal" => return Some(ListStyleType::Decimal),
            _ => {}
        }
    }
    None
}

fn node_is_empty(node: &DomNode) -> bool {
    node.children.iter().all(|ch| match &ch.node_type {
        NodeType::Element(_) => false,
        NodeType::Text(t) => t.trim().is_empty(),
    })
}

fn resolve_border_radius(style: &ResolvedStyle, w: u32, h: u32) -> u32 {
    if let Some(pct) = style.border_radius_pct {
        let dim = w.min(h);
        let px = (dim.saturating_mul(pct.min(50))) / 100;
        return if pct > 0 && dim >= 2 { px.max(1) } else { px };
    }
    style.border_radius
}

#[derive(Clone, Copy)]
struct SiblingPos {
    child_pos: usize,
    sibling_count: usize,
    type_pos: usize,
    type_count: usize,
}

impl Default for SiblingPos {
    fn default() -> Self {
        Self {
            child_pos: 1,
            sibling_count: 1,
            type_pos: 1,
            type_count: 1,
        }
    }
}

#[derive(Clone)]
struct SiblingInfo {
    tag: String,
    id: Option<String>,
    classes: Vec<String>,
    attrs: Vec<(String, String)>,
    is_empty: bool,
    child_pos: usize,
    sibling_count: usize,
    type_pos: usize,
    type_count: usize,
    children: Rc<Vec<SiblingInfo>>,
}

impl SiblingInfo {
    fn sibling_pos(&self) -> SiblingPos {
        SiblingPos {
            child_pos: self.child_pos.max(1),
            sibling_count: self.sibling_count.max(1),
            type_pos: self.type_pos.max(1),
            type_count: self.type_count.max(1),
        }
    }
}

/// Birleştirici (combinator: `.menu a`, `div > p`, `h2 + p`, `div ~ p`) eşleştirme için ata ve kardeş kimliği:
#[derive(Clone)]
struct AncestorInfo {
    info: SiblingInfo,
    siblings: Rc<Vec<SiblingInfo>>,
    sibling_idx: usize,
}

/// Ağaçta yukarıdan aşağıya inerken ebeveyn etiketlerden miras alınan bağlam bilgisi:
#[derive(Clone, Default)]
struct NodeContext {
    tag: String,
    href: Option<String>,
    onclick: Option<String>,
    form_action: Option<String>,
    form_method_post: bool,
    form_has_onsubmit: bool,
    text_align: Option<String>,
    inherited_color: Option<String>,
    inherited_bold: Option<bool>,
    inherited_font_weight: Option<u16>,
    inherited_italic: Option<bool>,
    inherited_font_family: Option<String>,
    inherited_line_height: Option<LineHeightSpec>,
    inherited_opacity_pct: Option<u8>,
    inherited_z_index: i32,
    stack_root_z: Option<i32>,
    stack_local_z: i32,
    inherited_text_decoration: u8,
    inherited_text_transform: Option<u8>,
    inherited_letter_spacing: Option<i16>,
    inherited_white_space: Option<String>,
    inherited_word_break: Option<WordBreakMode>,
    inherited_list_style: Option<ListStyleType>,
    inherited_css_vars: Rc<HashMap<String, String>>,
    inherited_selection_bg: Option<String>,
    inherited_selection_color: Option<String>,
    /// En yakın `position: relative` / `absolute` kapsayıcının `(x, y, width, height)` alanı
    containing_block: Option<(u32, u32, u32, u32)>,
    viewport_width: u32,
    current_style: Rc<ResolvedStyle>,
    ancestors: Vec<Rc<AncestorInfo>>,
    /// Ebeveyn elementin doğrudan çocukları arasında 1-tabanlı öğe konumu ve toplam kardeş sayısı
    current_child_pos: usize,
    current_sibling_count: usize,
    current_type_pos: usize,
    current_type_count: usize,
    parent_siblings: Rc<Vec<SiblingInfo>>,
    current_elem_idx: usize,
    /// Üst kapsayıcı (örn: `.kart` veya `#duyuru`) zaten arka plan/çerçeve çizdiyse çocuk metinler tekrar çerçeve çizmez!
    container_painted_bg: bool,
    /// Ebeveyn düğümün doğrudan çocukları arasında inline HTML öğesi (`<a>`, `<b>`, `<span>`...) var mı?
    parent_has_inline_children: bool,
    /// CSS `visibility: hidden | collapse` devralındıysa kutular yer kaplar ancak çizim dışı bırakılır
    visibility_hidden: bool,
    /// Sayfadaki `overflow: auto | scroll` iç kapsayıcılarının dikey kaydırma ofsetleri
    scroll_offsets: Rc<HashMap<String, i32>>,
    /// `#fragment` atlama ve `scrollIntoView()` için kaydedilen DOM öğe kutu aralıkları
    anchor_spans: Option<Rc<RefCell<Vec<AnchorSpan>>>>,
}

impl NodeContext {
    fn sibling_pos(&self) -> SiblingPos {
        SiblingPos {
            child_pos: self.current_child_pos.max(1),
            sibling_count: self.current_sibling_count.max(1),
            type_pos: self.current_type_pos.max(1),
            type_count: self.current_type_count.max(1),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Combinator {
    Descendant,
    Child,
    AdjacentSibling,
    GeneralSibling,
}

#[derive(Clone)]
struct AnchorSpan {
    key: String,
    start: usize,
    end: usize,
    fallback_y: u32,
}

fn is_inline_html_tag(tag: &str) -> bool {
    matches!(
        tag,
        "a" | "span" | "button" | "strong" | "b" | "em" | "i" | "code" | "small"
    )
}

/// Bir bileşik basit seçiciyi (`div.card#main`) etiket, id ve class parçalarına ayırır.
fn parse_compound_base(base: &str) -> (Option<&str>, Vec<&str>, Vec<&str>) {
    let mut tag_part = None;
    let mut ids = Vec::new();
    let mut classes = Vec::new();
    let mut start = 0usize;
    let mut mode = 0u8; // 0 = tag, 1 = #, 2 = .

    for (idx, ch) in base.char_indices() {
        if ch == '#' || ch == '.' {
            let slice = &base[start..idx];
            if !slice.is_empty() {
                match mode {
                    0 => tag_part = Some(slice),
                    1 => ids.push(slice),
                    _ => classes.push(slice),
                }
            }
            mode = if ch == '#' { 1 } else { 2 };
            start = idx + 1;
        }
    }
    let tail = &base[start..];
    if !tail.is_empty() {
        match mode {
            0 => tag_part = Some(tail),
            1 => ids.push(tail),
            _ => classes.push(tail),
        }
    }
    (tag_part, ids, classes)
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum PseudoElement {
    #[default]
    None,
    Before,
    After,
    Selection,
}

#[derive(Clone, Copy, Default)]
struct PseudoFlags {
    hover: bool,
    focus: bool,
    is_empty: bool,
    pseudo_elem: PseudoElement,
}

fn is_elem_checked(tag: &str, attrs: &[(String, String)]) -> bool {
    matches!(tag, "input" | "option")
        && attrs
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("checked") || k.eq_ignore_ascii_case("selected"))
}

fn is_elem_disabled(tag: &str, attrs: &[(String, String)]) -> bool {
    matches!(tag, "input" | "button" | "select" | "textarea" | "fieldset")
        && attrs.iter().any(|(k, _)| k.eq_ignore_ascii_case("disabled"))
}

fn is_elem_enabled(tag: &str, attrs: &[(String, String)]) -> bool {
    matches!(tag, "input" | "button" | "select" | "textarea") && !is_elem_disabled(tag, attrs)
}

fn split_top_level(s: &str, delim: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut pdepth = 0usize;
    let mut bdepth = 0usize;
    let mut quote: Option<char> = None;

    for (idx, ch) in s.char_indices() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' => pdepth += 1,
            ')' => pdepth = pdepth.saturating_sub(1),
            '[' => bdepth += 1,
            ']' => bdepth = bdepth.saturating_sub(1),
            c if c == delim && pdepth == 0 && bdepth == 0 => {
                parts.push(&s[start..idx]);
                start = idx + c.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&s[start..]);
    parts
}

fn split_combinator_tokens(part: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut pdepth = 0usize;
    let mut bdepth = 0usize;
    let mut quote: Option<char> = None;

    for ch in part.chars() {
        if let Some(q) = quote {
            cur.push(ch);
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                cur.push(ch);
            }
            '(' => {
                pdepth += 1;
                cur.push(ch);
            }
            ')' => {
                pdepth = pdepth.saturating_sub(1);
                cur.push(ch);
            }
            '[' => {
                bdepth += 1;
                cur.push(ch);
            }
            ']' => {
                bdepth = bdepth.saturating_sub(1);
                cur.push(ch);
            }
            '>' | '+' | '~' if pdepth == 0 && bdepth == 0 => {
                if !cur.trim().is_empty() {
                    tokens.push(cur.trim().to_string());
                }
                cur.clear();
                tokens.push(ch.to_string());
            }
            c if c.is_ascii_whitespace() && pdepth == 0 && bdepth == 0 => {
                if !cur.trim().is_empty() {
                    tokens.push(cur.trim().to_string());
                }
                cur.clear();
            }
            _ => cur.push(ch),
        }
    }
    if !cur.trim().is_empty() {
        tokens.push(cur.trim().to_string());
    }
    tokens
}

fn split_top_level_attr_clauses(token: &str) -> (String, Vec<&str>) {
    let mut base_buf = String::with_capacity(token.len());
    let mut attrs = Vec::new();
    let mut pdepth = 0usize;
    let mut bstart: Option<usize> = None;
    let mut bdepth = 0usize;
    let mut copy_from = 0usize;

    for (idx, ch) in token.char_indices() {
        if let Some(st) = bstart {
            match ch {
                '[' => bdepth += 1,
                ']' => {
                    bdepth = bdepth.saturating_sub(1);
                    if bdepth == 0 {
                        attrs.push(&token[st + 1..idx]);
                        bstart = None;
                        copy_from = idx + 1;
                    }
                }
                _ => {}
            }
            continue;
        }
        match ch {
            '(' => pdepth += 1,
            ')' => pdepth = pdepth.saturating_sub(1),
            '[' if pdepth == 0 => {
                base_buf.push_str(&token[copy_from..idx]);
                bstart = Some(idx);
                bdepth = 1;
            }
            _ => {}
        }
    }
    if bstart.is_none() {
        base_buf.push_str(&token[copy_from..]);
    }
    (base_buf, attrs)
}

fn split_top_level_pseudos(s: &str) -> (&str, Vec<&str>) {
    let mut pdepth = 0usize;
    let mut bdepth = 0usize;
    let mut colons = Vec::new();
    let mut prev_colon = false;

    for (idx, ch) in s.char_indices() {
        match ch {
            '(' => pdepth += 1,
            ')' => pdepth = pdepth.saturating_sub(1),
            '[' => bdepth += 1,
            ']' => bdepth = bdepth.saturating_sub(1),
            ':' if pdepth == 0 && bdepth == 0 => {
                if !prev_colon {
                    colons.push(idx);
                }
                prev_colon = true;
                continue;
            }
            _ => {}
        }
        prev_colon = false;
    }
    if colons.is_empty() {
        return (s, Vec::new());
    }
    let base = &s[..colons[0]];
    let mut pseudos = Vec::with_capacity(colons.len());
    for i in 0..colons.len() {
        let start = colons[i] + 1;
        let end = colons.get(i + 1).copied().unwrap_or(s.len());
        let p = s[start..end].trim_start_matches(':');
        if !p.is_empty() {
            pseudos.push(p);
        }
    }
    (base, pseudos)
}

/// Bir CSS seçici parçasının `(id_sayisi, class_attr_pseudo_sayisi, tag_sayisi)` özgüllüğünü hesaplar.
pub fn selector_part_specificity(part: &str) -> (u16, u16, u16) {
    fn spec_inner(part: &str, depth: u8) -> (u16, u16, u16) {
        if depth > 4 {
            return (0, 0, 0);
        }
        let mut id_cnt = 0u16;
        let mut cls_cnt = 0u16;
        let mut tag_cnt = 0u16;

        for tok in split_combinator_tokens(part) {
            if matches!(tok.as_str(), ">" | "+" | "~" | "*") {
                continue;
            }
            let (base_buf, attrs) = split_top_level_attr_clauses(&tok);
            cls_cnt = cls_cnt.saturating_add(attrs.len() as u16);

            let (base, pseudos) = split_top_level_pseudos(&base_buf);
            for p in pseudos {
                if let Some(inner) = p
                    .strip_prefix("not(")
                    .or_else(|| p.strip_prefix("has("))
                    .and_then(|s| s.strip_suffix(')'))
                {
                    let mut best = (0u16, 0u16, 0u16);
                    for sub in split_top_level(inner, ',') {
                        let cleaned = sub
                            .trim()
                            .trim_start_matches(['>', '+', '~'])
                            .trim();
                        let s = spec_inner(cleaned, depth + 1);
                        if s > best {
                            best = s;
                        }
                    }
                    id_cnt = id_cnt.saturating_add(best.0);
                    cls_cnt = cls_cnt.saturating_add(best.1);
                    tag_cnt = tag_cnt.saturating_add(best.2);
                } else {
                    cls_cnt = cls_cnt.saturating_add(1);
                }
            }

            let (tag_opt, ids, classes) = parse_compound_base(base);
            if let Some(t) = tag_opt
                && t != "*"
            {
                tag_cnt = tag_cnt.saturating_add(1);
            }
            id_cnt = id_cnt.saturating_add(ids.len() as u16);
            cls_cnt = cls_cnt.saturating_add(classes.len() as u16);
        }

        (id_cnt, cls_cnt, tag_cnt)
    }

    spec_inner(part, 0)
}

fn nth_child_matches(spec: &str, pos: usize) -> bool {
    let s = spec.trim().to_lowercase();
    if s == "odd" {
        return pos % 2 == 1;
    }
    if s == "even" {
        return pos.is_multiple_of(2);
    }
    if let Ok(exact) = s.parse::<usize>() {
        return exact > 0 && pos == exact;
    }
    let clean: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    if let Some((a_str, b_str)) = clean.split_once('n') {
        let a: i32 = match a_str {
            "" | "+" => 1,
            "-" => -1,
            v => match v.parse() {
                Ok(n) => n,
                Err(_) => return false,
            },
        };
        let b: i32 = if b_str.is_empty() {
            0
        } else {
            match b_str.parse() {
                Ok(n) => n,
                Err(_) => return false,
            }
        };
        let diff = pos as i32 - b;
        if a == 0 {
            return diff == 0;
        }
        return diff % a == 0 && diff / a >= 0;
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn single_selector_matches_opts(
    token: &str,
    tag: &str,
    id: Option<&str>,
    classes: &[String],
    attrs: &[(String, String)],
    sibling_pos: SiblingPos,
    flags: PseudoFlags,
) -> bool {
    fn inner_match(
        token: &str,
        tag: &str,
        id: Option<&str>,
        classes: &[String],
        attrs: &[(String, String)],
        sibling_pos: SiblingPos,
        flags: PseudoFlags,
        depth: u8,
    ) -> bool {
        if depth > 4 {
            return false;
        }
        // 1. Öznitelik seçicilerini (`[attr]`, `[attr="val"]`, `^=`, `$=`, `*=`) ayır (`:not(...)` dışı):
        let (base_buf, attr_clauses) = split_top_level_attr_clauses(token);
        if token.contains('[') && attr_clauses.is_empty() && !base_buf.contains(':') {
            return false;
        }

        // 2. Sözde sınıflar (`:link`, `:visited`, `:hover`, `:focus`, `:first-child`, `:last-child`, `:nth-child(...)`, `:nth-of-type(...)`, `:not(...)`):
        let (base, pseudos) = split_top_level_pseudos(&base_buf);
        for pseudo in pseudos {
            let ok = match pseudo {
                "root" => tag == "html",
                "link" | "visited" => true,
                "hover" => flags.hover,
                "focus" | "focus-visible" => flags.focus,
                "first-child" => sibling_pos.child_pos == 1,
                "last-child" => {
                    sibling_pos.sibling_count > 0
                        && sibling_pos.child_pos == sibling_pos.sibling_count
                }
                "first-of-type" => sibling_pos.type_pos == 1,
                "last-of-type" => {
                    sibling_pos.type_count > 0 && sibling_pos.type_pos == sibling_pos.type_count
                }
                "checked" => is_elem_checked(tag, attrs),
                "disabled" => is_elem_disabled(tag, attrs),
                "enabled" => is_elem_enabled(tag, attrs),
                "empty" => flags.is_empty,
                "before" => flags.pseudo_elem == PseudoElement::Before,
                "after" => flags.pseudo_elem == PseudoElement::After,
                p if p.starts_with("nth-child(") && p.ends_with(')') => {
                    nth_child_matches(&p["nth-child(".len()..p.len() - 1], sibling_pos.child_pos)
                }
                p if p.starts_with("nth-of-type(") && p.ends_with(')') => nth_child_matches(
                    &p["nth-of-type(".len()..p.len() - 1],
                    sibling_pos.type_pos,
                ),
                p if p.starts_with("not(") && p.ends_with(')') => {
                    let inner_list = &p["not(".len()..p.len() - 1];
                    !split_top_level(inner_list, ',')
                        .into_iter()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .any(|neg| {
                            inner_match(neg, tag, id, classes, attrs, sibling_pos, flags, depth + 1)
                        })
                }
                _ => false,
            };
            if !ok {
                return false;
            }
        }

        if base.is_empty() && attr_clauses.is_empty() && token.trim() == base_buf.trim() {
            return false;
        }

        // 3. Bileşik seçici (`*`, `tag`, `.cls`, `#id`, `div.card.soluk`, `#main.kart`) kontrolü:
        let (tag_opt, req_ids, req_classes) = parse_compound_base(base);
        if let Some(t) = tag_opt
            && t != "*"
            && t != tag
        {
            return false;
        }
        if req_ids.iter().any(|rid| id != Some(*rid)) {
            return false;
        }
        if req_classes
            .iter()
            .any(|rcls| !classes.iter().any(|c| c == rcls))
        {
            return false;
        }

        // 4. Öznitelik koşullarının tamamını doğrula:
        attr_clauses
            .into_iter()
            .all(|clause| attr_clause_matches(clause, attrs))
    }

    inner_match(token, tag, id, classes, attrs, sibling_pos, flags, 0)
}

fn attr_clause_matches(clause: &str, attrs: &[(String, String)]) -> bool {
    let trimmed = clause.trim();
    if trimmed.is_empty() {
        return false;
    }
    for (op, kind) in [("*=", 3u8), ("^=", 1u8), ("$=", 2u8), ("=", 0u8)] {
        if let Some((raw_key, raw_val)) = trimmed.split_once(op) {
            let key = raw_key.trim().to_lowercase();
            let val = raw_val.trim().trim_matches('"').trim_matches('\'');
            return attrs.iter().any(|(k, v)| {
                k == &key
                    && match kind {
                        1 => v.starts_with(val),
                        2 => v.ends_with(val),
                        3 => v.contains(val),
                        _ => v == val,
                    }
            });
        }
    }
    let key = trimmed.to_lowercase();
    attrs.iter().any(|(k, _)| k == &key)
}

#[allow(clippy::too_many_arguments)]
fn selector_part_matches_with_attrs(
    part: &str,
    tag: &str,
    id: Option<&str>,
    classes: &[String],
    attrs: &[(String, String)],
    sibling_pos: SiblingPos,
    siblings: &[SiblingInfo],
    elem_idx: usize,
    ancestors: &[Rc<AncestorInfo>],
    flags: PseudoFlags,
) -> bool {
    let tokens = split_combinator_tokens(part);
    let Some(last) = tokens.last() else {
        return false;
    };
    if matches!(last.as_str(), ">" | "+" | "~")
        || !single_selector_matches_opts(last, tag, id, classes, attrs, sibling_pos, flags)
    {
        return false;
    }

    let anc_flags = PseudoFlags {
        pseudo_elem: PseudoElement::None,
        ..flags
    };
    let mut t_idx = tokens.len() - 1;
    let mut a_idx = ancestors.len();
    let mut cur_sibs = siblings;
    let mut cur_sib_idx = elem_idx;

    while t_idx > 0 {
        t_idx -= 1;
        let comb = match tokens[t_idx].as_str() {
            ">" => Combinator::Child,
            "+" => Combinator::AdjacentSibling,
            "~" => Combinator::GeneralSibling,
            _ => Combinator::Descendant,
        };
        if comb != Combinator::Descendant {
            if t_idx == 0 {
                return false;
            }
            t_idx -= 1;
        }
        match comb {
            Combinator::Child => {
                if a_idx == 0 {
                    return false;
                }
                a_idx -= 1;
                let parent = &ancestors[a_idx];
                let step_flags = PseudoFlags {
                    is_empty: parent.info.is_empty,
                    ..anc_flags
                };
                if !single_selector_matches_opts(
                    &tokens[t_idx],
                    &parent.info.tag,
                    parent.info.id.as_deref(),
                    &parent.info.classes,
                    &parent.info.attrs,
                    parent.info.sibling_pos(),
                    step_flags,
                ) {
                    return false;
                }
                cur_sibs = parent.siblings.as_slice();
                cur_sib_idx = parent.sibling_idx;
            }
            Combinator::Descendant => {
                let mut matched = false;
                while a_idx > 0 {
                    a_idx -= 1;
                    let anc = &ancestors[a_idx];
                    let step_flags = PseudoFlags {
                        is_empty: anc.info.is_empty,
                        ..anc_flags
                    };
                    if single_selector_matches_opts(
                        &tokens[t_idx],
                        &anc.info.tag,
                        anc.info.id.as_deref(),
                        &anc.info.classes,
                        &anc.info.attrs,
                        anc.info.sibling_pos(),
                        step_flags,
                    ) {
                        cur_sibs = anc.siblings.as_slice();
                        cur_sib_idx = anc.sibling_idx;
                        matched = true;
                        break;
                    }
                }
                if !matched {
                    return false;
                }
            }
            Combinator::AdjacentSibling => {
                if cur_sib_idx == 0 || cur_sib_idx > cur_sibs.len() {
                    return false;
                }
                cur_sib_idx -= 1;
                let prev = &cur_sibs[cur_sib_idx];
                let step_flags = PseudoFlags {
                    is_empty: prev.is_empty,
                    ..anc_flags
                };
                if !single_selector_matches_opts(
                    &tokens[t_idx],
                    &prev.tag,
                    prev.id.as_deref(),
                    &prev.classes,
                    &prev.attrs,
                    prev.sibling_pos(),
                    step_flags,
                ) {
                    return false;
                }
            }
            Combinator::GeneralSibling => {
                let mut matched = false;
                cur_sib_idx = cur_sib_idx.min(cur_sibs.len());
                while cur_sib_idx > 0 {
                    cur_sib_idx -= 1;
                    let prev = &cur_sibs[cur_sib_idx];
                    let step_flags = PseudoFlags {
                        is_empty: prev.is_empty,
                        ..anc_flags
                    };
                    if single_selector_matches_opts(
                        &tokens[t_idx],
                        &prev.tag,
                        prev.id.as_deref(),
                        &prev.classes,
                        &prev.attrs,
                        prev.sibling_pos(),
                        step_flags,
                    ) {
                        matched = true;
                        break;
                    }
                }
                if !matched {
                    return false;
                }
            }
        }
    }

    true
}

fn selector_matches_with_ancestors(
    selector: &str,
    tag: &str,
    id: Option<&str>,
    classes: &[String],
    ancestors: &[Rc<AncestorInfo>],
) -> bool {
    split_top_level(selector, ',')
        .into_iter()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .any(|part| {
            selector_part_matches_with_attrs(
                part,
                tag,
                id,
                classes,
                &[],
                SiblingPos::default(),
                &[],
                0,
                ancestors,
                PseudoFlags::default(),
            )
        })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AttrMatchOp {
    Exists,
    Equals,
    StartsWith,
    EndsWith,
    Contains,
}

struct CompiledAttr {
    key: String,
    op: AttrMatchOp,
    val: String,
}

impl CompiledAttr {
    fn parse(clause: &str) -> Option<Self> {
        let trimmed = clause.trim();
        if trimmed.is_empty() {
            return None;
        }
        for (sep, op) in [
            ("*=", AttrMatchOp::Contains),
            ("^=", AttrMatchOp::StartsWith),
            ("$=", AttrMatchOp::EndsWith),
            ("=", AttrMatchOp::Equals),
        ] {
            if let Some((raw_key, raw_val)) = trimmed.split_once(sep) {
                let key = raw_key.trim().to_lowercase();
                let val = raw_val.trim().trim_matches('"').trim_matches('\'').to_string();
                return Some(Self { key, op, val });
            }
        }
        Some(Self {
            key: trimmed.to_lowercase(),
            op: AttrMatchOp::Exists,
            val: String::new(),
        })
    }

    fn matches(&self, attrs: &[(String, String)]) -> bool {
        attrs.iter().any(|(k, v)| {
            k == &self.key
                && match self.op {
                    AttrMatchOp::Exists => true,
                    AttrMatchOp::Equals => v == &self.val,
                    AttrMatchOp::StartsWith => v.starts_with(&self.val),
                    AttrMatchOp::EndsWith => v.ends_with(&self.val),
                    AttrMatchOp::Contains => v.contains(&self.val),
                }
        })
    }
}

enum CompiledNth {
    Odd,
    Even,
    Exact(usize),
    Linear { a: i32, b: i32 },
}

impl CompiledNth {
    fn parse(spec: &str) -> Option<Self> {
        let s = spec.trim().to_lowercase();
        if s == "odd" {
            return Some(Self::Odd);
        }
        if s == "even" {
            return Some(Self::Even);
        }
        if let Ok(exact) = s.parse::<usize>() {
            return (exact > 0).then_some(Self::Exact(exact));
        }
        let clean: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        let (a_str, b_str) = clean.split_once('n')?;
        let a: i32 = match a_str {
            "" | "+" => 1,
            "-" => -1,
            v => v.parse().ok()?,
        };
        let b: i32 = if b_str.is_empty() {
            0
        } else {
            b_str.parse().ok()?
        };
        if a == 0 {
            (b > 0).then_some(Self::Exact(b as usize))
        } else {
            Some(Self::Linear { a, b })
        }
    }

    fn matches(&self, pos: usize) -> bool {
        match *self {
            Self::Odd => pos % 2 == 1,
            Self::Even => pos.is_multiple_of(2),
            Self::Exact(exact) => pos == exact,
            Self::Linear { a, b } => {
                let diff = pos as i32 - b;
                diff % a == 0 && diff / a >= 0
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HasLead {
    Descendant,
    Child,
    AdjacentSibling,
    GeneralSibling,
}

#[derive(Clone, Copy)]
struct HasMatchCtx<'a> {
    siblings: &'a [SiblingInfo],
    elem_idx: usize,
    children: Option<&'a [SiblingInfo]>,
}

struct CompiledHasClause {
    lead: HasLead,
    subject: CompiledSimple,
    steps: Vec<(Combinator, CompiledSimple)>,
}

impl CompiledHasClause {
    fn parse(raw: &str, depth: u8) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || depth > 4 {
            return None;
        }
        let (lead, rest) = if let Some(r) = trimmed.strip_prefix('>') {
            (HasLead::Child, r.trim())
        } else if let Some(r) = trimmed.strip_prefix('+') {
            (HasLead::AdjacentSibling, r.trim())
        } else if let Some(r) = trimmed.strip_prefix('~') {
            (HasLead::GeneralSibling, r.trim())
        } else {
            (HasLead::Descendant, trimmed)
        };
        let tokens = split_combinator_tokens(rest);
        let last_tok = tokens.last()?;
        let subject = CompiledSimple::compile(last_tok, depth + 1)?;
        let mut steps = Vec::new();
        let mut t_idx = tokens.len() - 1;
        while t_idx > 0 {
            t_idx -= 1;
            let comb = match tokens[t_idx].as_str() {
                ">" => Combinator::Child,
                "+" => Combinator::AdjacentSibling,
                "~" => Combinator::GeneralSibling,
                _ => Combinator::Descendant,
            };
            if comb != Combinator::Descendant {
                if t_idx == 0 {
                    return None;
                }
                t_idx -= 1;
            }
            let anc_sel = CompiledSimple::compile(&tokens[t_idx], depth + 1)?;
            steps.push((comb, anc_sel));
        }
        Some(Self {
            lead,
            subject,
            steps,
        })
    }

    fn matches_steps_in_subtree(
        &self,
        cand: &SiblingInfo,
        cand_sibs: &[SiblingInfo],
        cand_idx: usize,
        ancestors: &[(&SiblingInfo, &[SiblingInfo], usize)],
        require_exact_root: bool,
    ) -> bool {
        let flags = PseudoFlags {
            is_empty: cand.is_empty,
            ..Default::default()
        };
        let cand_ctx = Some(HasMatchCtx {
            siblings: cand_sibs,
            elem_idx: cand_idx,
            children: Some(cand.children.as_slice()),
        });
        if !self.subject.matches_with_has(
            &cand.tag,
            cand.id.as_deref(),
            &cand.classes,
            &cand.attrs,
            cand.sibling_pos(),
            flags,
            cand_ctx,
        ) {
            return false;
        }
        if self.steps.is_empty() {
            return !require_exact_root || ancestors.is_empty();
        }

        let mut a_idx = ancestors.len();
        let mut cur_sibs = cand_sibs;
        let mut cur_sib_idx = cand_idx;
        for (comb, step_sel) in &self.steps {
            match comb {
                Combinator::Child => {
                    if a_idx == 0 {
                        return false;
                    }
                    a_idx -= 1;
                    let (p_info, p_sibs, p_idx) = ancestors[a_idx];
                    let sf = PseudoFlags {
                        is_empty: p_info.is_empty,
                        ..Default::default()
                    };
                    let p_ctx = Some(HasMatchCtx {
                        siblings: p_sibs,
                        elem_idx: p_idx,
                        children: Some(p_info.children.as_slice()),
                    });
                    if !step_sel.matches_with_has(
                        &p_info.tag,
                        p_info.id.as_deref(),
                        &p_info.classes,
                        &p_info.attrs,
                        p_info.sibling_pos(),
                        sf,
                        p_ctx,
                    ) {
                        return false;
                    }
                    cur_sibs = p_sibs;
                    cur_sib_idx = p_idx;
                }
                Combinator::Descendant => {
                    let mut found = false;
                    while a_idx > 0 {
                        a_idx -= 1;
                        let (a_info, a_sibs, a_idx_in_sibs) = ancestors[a_idx];
                        let sf = PseudoFlags {
                            is_empty: a_info.is_empty,
                            ..Default::default()
                        };
                        let a_ctx = Some(HasMatchCtx {
                            siblings: a_sibs,
                            elem_idx: a_idx_in_sibs,
                            children: Some(a_info.children.as_slice()),
                        });
                        if step_sel.matches_with_has(
                            &a_info.tag,
                            a_info.id.as_deref(),
                            &a_info.classes,
                            &a_info.attrs,
                            a_info.sibling_pos(),
                            sf,
                            a_ctx,
                        ) {
                            cur_sibs = a_sibs;
                            cur_sib_idx = a_idx_in_sibs;
                            found = true;
                            break;
                        }
                    }
                    if !found {
                        return false;
                    }
                }
                Combinator::AdjacentSibling => {
                    if cur_sib_idx == 0 || cur_sib_idx > cur_sibs.len() {
                        return false;
                    }
                    cur_sib_idx -= 1;
                    let prev = &cur_sibs[cur_sib_idx];
                    let sf = PseudoFlags {
                        is_empty: prev.is_empty,
                        ..Default::default()
                    };
                    let prev_ctx = Some(HasMatchCtx {
                        siblings: cur_sibs,
                        elem_idx: cur_sib_idx,
                        children: Some(prev.children.as_slice()),
                    });
                    if !step_sel.matches_with_has(
                        &prev.tag,
                        prev.id.as_deref(),
                        &prev.classes,
                        &prev.attrs,
                        prev.sibling_pos(),
                        sf,
                        prev_ctx,
                    ) {
                        return false;
                    }
                }
                Combinator::GeneralSibling => {
                    let mut found = false;
                    cur_sib_idx = cur_sib_idx.min(cur_sibs.len());
                    while cur_sib_idx > 0 {
                        cur_sib_idx -= 1;
                        let prev = &cur_sibs[cur_sib_idx];
                        let sf = PseudoFlags {
                            is_empty: prev.is_empty,
                            ..Default::default()
                        };
                        let prev_ctx = Some(HasMatchCtx {
                            siblings: cur_sibs,
                            elem_idx: cur_sib_idx,
                            children: Some(prev.children.as_slice()),
                        });
                        if step_sel.matches_with_has(
                            &prev.tag,
                            prev.id.as_deref(),
                            &prev.classes,
                            &prev.attrs,
                            prev.sibling_pos(),
                            sf,
                            prev_ctx,
                        ) {
                            found = true;
                            break;
                        }
                    }
                    if !found {
                        return false;
                    }
                }
            }
        }
        !require_exact_root || a_idx == 0
    }

    fn walk_children<'a>(
        &self,
        sibs: &'a [SiblingInfo],
        ancestors: &mut Vec<(&'a SiblingInfo, &'a [SiblingInfo], usize)>,
        require_exact_root: bool,
    ) -> bool {
        for (idx, ch) in sibs.iter().enumerate() {
            if self.matches_steps_in_subtree(ch, sibs, idx, ancestors, require_exact_root) {
                return true;
            }
            if !ch.children.is_empty() {
                ancestors.push((ch, sibs, idx));
                let hit = self.walk_children(ch.children.as_slice(), ancestors, require_exact_root);
                ancestors.pop();
                if hit {
                    return true;
                }
            }
        }
        false
    }

    fn matches(&self, ctx: HasMatchCtx<'_>) -> bool {
        match self.lead {
            HasLead::Child => {
                let Some(children) = ctx.children else {
                    return false;
                };
                let mut ancs = Vec::new();
                self.walk_children(children, &mut ancs, true)
            }
            HasLead::Descendant => {
                let Some(children) = ctx.children else {
                    return false;
                };
                let mut ancs = Vec::new();
                self.walk_children(children, &mut ancs, false)
            }
            HasLead::AdjacentSibling => {
                let Some(next_sib) = ctx.siblings.get(ctx.elem_idx + 1) else {
                    return false;
                };
                if self.steps.is_empty() {
                    return self.matches_steps_in_subtree(
                        next_sib,
                        ctx.siblings,
                        ctx.elem_idx + 1,
                        &[],
                        true,
                    );
                }
                let mut ancs = vec![(next_sib, ctx.siblings, ctx.elem_idx + 1)];
                self.walk_children(next_sib.children.as_slice(), &mut ancs, true)
            }
            HasLead::GeneralSibling => {
                for j in (ctx.elem_idx + 1)..ctx.siblings.len() {
                    let sib = &ctx.siblings[j];
                    if self.steps.is_empty() {
                        if self.matches_steps_in_subtree(sib, ctx.siblings, j, &[], true) {
                            return true;
                        }
                    } else {
                        let mut ancs = vec![(sib, ctx.siblings, j)];
                        if self.walk_children(sib.children.as_slice(), &mut ancs, true) {
                            return true;
                        }
                    }
                }
                false
            }
        }
    }
}

enum CompiledPseudo {
    Root,
    LinkOrVisited,
    Hover,
    Focus,
    FirstChild,
    LastChild,
    FirstOfType,
    LastOfType,
    Checked,
    Disabled,
    Enabled,
    Empty,
    PseudoElem(PseudoElement),
    NthChild(CompiledNth),
    NthOfType(CompiledNth),
    Not(Vec<CompiledSimple>),
    Has(Vec<CompiledHasClause>),
}

struct CompiledSimple {
    tag: Option<String>,
    ids: Vec<String>,
    classes: Vec<String>,
    attrs: Vec<CompiledAttr>,
    pseudos: Vec<CompiledPseudo>,
}

impl CompiledSimple {
    fn compile(token: &str, depth: u8) -> Option<Self> {
        if depth > 4 || matches!(token, ">" | "+" | "~") {
            return None;
        }
        let (base_buf, raw_attrs) = split_top_level_attr_clauses(token);
        if token.contains('[') && raw_attrs.is_empty() && !base_buf.contains(':') {
            return None;
        }
        let (base, raw_pseudos) = split_top_level_pseudos(&base_buf);
        let mut pseudos = Vec::with_capacity(raw_pseudos.len());
        for pseudo in raw_pseudos {
            let compiled = match pseudo {
                "root" => CompiledPseudo::Root,
                "link" | "visited" => CompiledPseudo::LinkOrVisited,
                "hover" => CompiledPseudo::Hover,
                "focus" | "focus-visible" => CompiledPseudo::Focus,
                "first-child" => CompiledPseudo::FirstChild,
                "last-child" => CompiledPseudo::LastChild,
                "first-of-type" => CompiledPseudo::FirstOfType,
                "last-of-type" => CompiledPseudo::LastOfType,
                "checked" => CompiledPseudo::Checked,
                "disabled" => CompiledPseudo::Disabled,
                "enabled" => CompiledPseudo::Enabled,
                "empty" => CompiledPseudo::Empty,
                "before" => CompiledPseudo::PseudoElem(PseudoElement::Before),
                "after" => CompiledPseudo::PseudoElem(PseudoElement::After),
                "selection" => CompiledPseudo::PseudoElem(PseudoElement::Selection),
                p if p.starts_with("nth-child(") && p.ends_with(')') => {
                    CompiledPseudo::NthChild(CompiledNth::parse(&p["nth-child(".len()..p.len() - 1])?)
                }
                p if p.starts_with("nth-of-type(") && p.ends_with(')') => CompiledPseudo::NthOfType(
                    CompiledNth::parse(&p["nth-of-type(".len()..p.len() - 1])?,
                ),
                p if p.starts_with("not(") && p.ends_with(')') => {
                    let inner_list = &p["not(".len()..p.len() - 1];
                    let negs = split_top_level(inner_list, ',')
                        .into_iter()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .filter_map(|neg| Self::compile(neg, depth + 1))
                        .collect();
                    CompiledPseudo::Not(negs)
                }
                p if p.starts_with("has(") && p.ends_with(')') => {
                    let inner_list = &p["has(".len()..p.len() - 1];
                    let clauses: Vec<CompiledHasClause> = split_top_level(inner_list, ',')
                        .into_iter()
                        .filter_map(|sub| CompiledHasClause::parse(sub, depth + 1))
                        .collect();
                    if clauses.is_empty() {
                        return None;
                    }
                    CompiledPseudo::Has(clauses)
                }
                _ => return None,
            };
            pseudos.push(compiled);
        }

        if base.is_empty()
            && raw_attrs.is_empty()
            && pseudos.is_empty()
            && token.trim() == base_buf.trim()
        {
            return None;
        }

        let (tag_opt, req_ids, req_classes) = parse_compound_base(base);
        let mut attrs = Vec::with_capacity(raw_attrs.len());
        for clause in raw_attrs {
            attrs.push(CompiledAttr::parse(clause)?);
        }
        Some(Self {
            tag: tag_opt.filter(|&t| t != "*").map(str::to_string),
            ids: req_ids.into_iter().map(str::to_string).collect(),
            classes: req_classes.into_iter().map(str::to_string).collect(),
            attrs,
            pseudos,
        })
    }

    fn contains_has(&self) -> bool {
        self.pseudos.iter().any(|p| match p {
            CompiledPseudo::Has(_) => true,
            CompiledPseudo::Not(negs) => negs.iter().any(Self::contains_has),
            _ => false,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn matches_with_has(
        &self,
        tag: &str,
        id: Option<&str>,
        classes: &[String],
        attrs: &[(String, String)],
        sibling_pos: SiblingPos,
        flags: PseudoFlags,
        has_ctx: Option<HasMatchCtx<'_>>,
    ) -> bool {
        if let Some(t) = &self.tag
            && t != tag
        {
            return false;
        }
        if !self.ids.is_empty() && self.ids.iter().any(|rid| id != Some(rid.as_str())) {
            return false;
        }
        if !self.classes.is_empty()
            && self
                .classes
                .iter()
                .any(|rcls| !classes.iter().any(|c| c == rcls))
        {
            return false;
        }
        for pseudo in &self.pseudos {
            let ok = match pseudo {
                CompiledPseudo::Root => tag == "html",
                CompiledPseudo::LinkOrVisited => true,
                CompiledPseudo::Hover => flags.hover,
                CompiledPseudo::Focus => flags.focus,
                CompiledPseudo::FirstChild => sibling_pos.child_pos == 1,
                CompiledPseudo::LastChild => {
                    sibling_pos.sibling_count > 0
                        && sibling_pos.child_pos == sibling_pos.sibling_count
                }
                CompiledPseudo::FirstOfType => sibling_pos.type_pos == 1,
                CompiledPseudo::LastOfType => {
                    sibling_pos.type_count > 0 && sibling_pos.type_pos == sibling_pos.type_count
                }
                CompiledPseudo::Checked => is_elem_checked(tag, attrs),
                CompiledPseudo::Disabled => is_elem_disabled(tag, attrs),
                CompiledPseudo::Enabled => is_elem_enabled(tag, attrs),
                CompiledPseudo::Empty => flags.is_empty,
                CompiledPseudo::PseudoElem(pe) => flags.pseudo_elem == *pe,
                CompiledPseudo::NthChild(nth) => nth.matches(sibling_pos.child_pos),
                CompiledPseudo::NthOfType(nth) => nth.matches(sibling_pos.type_pos),
                CompiledPseudo::Not(negs) => !negs.iter().any(|neg| {
                    neg.matches_with_has(tag, id, classes, attrs, sibling_pos, flags, has_ctx)
                }),
                CompiledPseudo::Has(clauses) => has_ctx.is_some_and(|hc| {
                    clauses.iter().any(|c| c.matches(hc))
                }),
            };
            if !ok {
                return false;
            }
        }
        self.attrs.iter().all(|clause| clause.matches(attrs))
    }
}

#[derive(Clone, Copy)]
enum MatchKind {
    Normal,
    Hover,
    Focus { also_hover: bool },
}

struct CompiledPart {
    rule_idx: usize,
    specificity: (u16, u16, u16),
    kind: MatchKind,
    pseudo: PseudoElement,
    subject: CompiledSimple,
    steps: Vec<(Combinator, CompiledSimple)>,
}

impl CompiledPart {
    #[allow(clippy::too_many_arguments)]
    fn matches(
        &self,
        tag: &str,
        id: Option<&str>,
        classes: &[String],
        attrs: &[(String, String)],
        sibling_pos: SiblingPos,
        siblings: &[SiblingInfo],
        elem_idx: usize,
        ancestors: &[Rc<AncestorInfo>],
        target_pseudo: PseudoElement,
    ) -> bool {
        if self.pseudo != target_pseudo {
            return false;
        }
        let subj_empty = siblings.get(elem_idx).is_some_and(|s| s.is_empty);
        let flags = match self.kind {
            MatchKind::Normal => PseudoFlags {
                hover: false,
                focus: false,
                is_empty: subj_empty,
                pseudo_elem: target_pseudo,
            },
            MatchKind::Hover => PseudoFlags {
                hover: true,
                focus: false,
                is_empty: subj_empty,
                pseudo_elem: target_pseudo,
            },
            MatchKind::Focus { also_hover } => PseudoFlags {
                hover: also_hover,
                focus: true,
                is_empty: subj_empty,
                pseudo_elem: target_pseudo,
            },
        };
        let subj_has = Some(HasMatchCtx {
            siblings,
            elem_idx,
            children: siblings.get(elem_idx).map(|s| s.children.as_slice()),
        });
        if !self
            .subject
            .matches_with_has(tag, id, classes, attrs, sibling_pos, flags, subj_has)
        {
            return false;
        }
        if self.steps.is_empty() {
            return true;
        }

        let anc_flags = PseudoFlags {
            pseudo_elem: PseudoElement::None,
            ..flags
        };
        let mut a_idx = ancestors.len();
        let mut cur_sibs = siblings;
        let mut cur_sib_idx = elem_idx;
        for (comb, step_sel) in &self.steps {
            match comb {
                Combinator::Child => {
                    if a_idx == 0 {
                        return false;
                    }
                    a_idx -= 1;
                    let parent = &ancestors[a_idx];
                    let step_flags = PseudoFlags {
                        is_empty: parent.info.is_empty,
                        ..anc_flags
                    };
                    let step_has = Some(HasMatchCtx {
                        siblings: parent.siblings.as_slice(),
                        elem_idx: parent.sibling_idx,
                        children: Some(parent.info.children.as_slice()),
                    });
                    if !step_sel.matches_with_has(
                        &parent.info.tag,
                        parent.info.id.as_deref(),
                        &parent.info.classes,
                        &parent.info.attrs,
                        parent.info.sibling_pos(),
                        step_flags,
                        step_has,
                    ) {
                        return false;
                    }
                    cur_sibs = parent.siblings.as_slice();
                    cur_sib_idx = parent.sibling_idx;
                }
                Combinator::Descendant => {
                    let mut matched = false;
                    while a_idx > 0 {
                        a_idx -= 1;
                        let anc = &ancestors[a_idx];
                        let step_flags = PseudoFlags {
                            is_empty: anc.info.is_empty,
                            ..anc_flags
                        };
                        let step_has = Some(HasMatchCtx {
                            siblings: anc.siblings.as_slice(),
                            elem_idx: anc.sibling_idx,
                            children: Some(anc.info.children.as_slice()),
                        });
                        if step_sel.matches_with_has(
                            &anc.info.tag,
                            anc.info.id.as_deref(),
                            &anc.info.classes,
                            &anc.info.attrs,
                            anc.info.sibling_pos(),
                            step_flags,
                            step_has,
                        ) {
                            cur_sibs = anc.siblings.as_slice();
                            cur_sib_idx = anc.sibling_idx;
                            matched = true;
                            break;
                        }
                    }
                    if !matched {
                        return false;
                    }
                }
                Combinator::AdjacentSibling => {
                    if cur_sib_idx == 0 || cur_sib_idx > cur_sibs.len() {
                        return false;
                    }
                    cur_sib_idx -= 1;
                    let prev = &cur_sibs[cur_sib_idx];
                    let step_flags = PseudoFlags {
                        is_empty: prev.is_empty,
                        ..anc_flags
                    };
                    let step_has = Some(HasMatchCtx {
                        siblings: cur_sibs,
                        elem_idx: cur_sib_idx,
                        children: Some(prev.children.as_slice()),
                    });
                    if !step_sel.matches_with_has(
                        &prev.tag,
                        prev.id.as_deref(),
                        &prev.classes,
                        &prev.attrs,
                        prev.sibling_pos(),
                        step_flags,
                        step_has,
                    ) {
                        return false;
                    }
                }
                Combinator::GeneralSibling => {
                    let mut matched = false;
                    cur_sib_idx = cur_sib_idx.min(cur_sibs.len());
                    while cur_sib_idx > 0 {
                        cur_sib_idx -= 1;
                        let prev = &cur_sibs[cur_sib_idx];
                        let step_flags = PseudoFlags {
                            is_empty: prev.is_empty,
                            ..anc_flags
                        };
                        let step_has = Some(HasMatchCtx {
                            siblings: cur_sibs,
                            elem_idx: cur_sib_idx,
                            children: Some(prev.children.as_slice()),
                        });
                        if step_sel.matches_with_has(
                            &prev.tag,
                            prev.id.as_deref(),
                            &prev.classes,
                            &prev.attrs,
                            prev.sibling_pos(),
                            step_flags,
                            step_has,
                        ) {
                            matched = true;
                            break;
                        }
                    }
                    if !matched {
                        return false;
                    }
                }
            }
        }
        true
    }
}

struct CompiledStyleSheet<'a> {
    rules: &'a [CssRule],
    parts: Vec<CompiledPart>,
    by_id: HashMap<String, Vec<usize>>,
    by_class: HashMap<String, Vec<usize>>,
    by_tag: HashMap<String, Vec<usize>>,
    universal: Vec<usize>,
    has_before: bool,
    has_after: bool,
    has_selection: bool,
    has_has: bool,
}

impl<'a> CompiledStyleSheet<'a> {
    fn compile(rules: &'a [CssRule], viewport_width: u32) -> Self {
        let mut sheet = Self {
            rules,
            parts: Vec::with_capacity(rules.len()),
            by_id: HashMap::new(),
            by_class: HashMap::new(),
            by_tag: HashMap::new(),
            universal: Vec::new(),
            has_before: false,
            has_after: false,
            has_selection: false,
            has_has: false,
        };

        for (rule_idx, rule) in rules.iter().enumerate() {
            if rule.declarations.is_empty() || !rule.matches_viewport(viewport_width) {
                continue;
            }
            let has_content_decl = rule.declarations.iter().any(|d| d.property == "content");
            for raw_part in split_top_level(&rule.selector, ',') {
                let part = raw_part.trim();
                if part.is_empty() {
                    continue;
                }
                let kind = if part.contains(":focus") {
                    MatchKind::Focus {
                        also_hover: part.contains(":hover"),
                    }
                } else if part.contains(":hover") {
                    MatchKind::Hover
                } else {
                    MatchKind::Normal
                };
                let tokens = split_combinator_tokens(part);
                let Some(last_tok) = tokens.last() else {
                    continue;
                };
                let Some(subject) = CompiledSimple::compile(last_tok, 0) else {
                    continue;
                };
                let pseudo = subject
                    .pseudos
                    .iter()
                    .find_map(|p| match p {
                        CompiledPseudo::PseudoElem(pe) => Some(*pe),
                        _ => None,
                    })
                    .unwrap_or(PseudoElement::None);

                let mut steps = Vec::new();
                let mut t_idx = tokens.len() - 1;
                let mut valid = true;
                while t_idx > 0 {
                    t_idx -= 1;
                    let comb = match tokens[t_idx].as_str() {
                        ">" => Combinator::Child,
                        "+" => Combinator::AdjacentSibling,
                        "~" => Combinator::GeneralSibling,
                        _ => Combinator::Descendant,
                    };
                    if comb != Combinator::Descendant {
                        if t_idx == 0 {
                            valid = false;
                            break;
                        }
                        t_idx -= 1;
                    }
                    let Some(anc_sel) = CompiledSimple::compile(&tokens[t_idx], 0) else {
                        valid = false;
                        break;
                    };
                    steps.push((comb, anc_sel));
                }
                if !valid {
                    continue;
                }

                if pseudo == PseudoElement::Selection {
                    sheet.has_selection = true;
                } else if has_content_decl {
                    match pseudo {
                        PseudoElement::Before => sheet.has_before = true,
                        PseudoElement::After => sheet.has_after = true,
                        PseudoElement::Selection | PseudoElement::None => {}
                    }
                }
                if subject.contains_has() || steps.iter().any(|(_, s)| s.contains_has()) {
                    sheet.has_has = true;
                }

                let specificity = selector_part_specificity(part);
                let part_idx = sheet.parts.len();
                if let Some(first_id) = subject.ids.first() {
                    sheet.by_id.entry(first_id.clone()).or_default().push(part_idx);
                } else if let Some(first_cls) = subject.classes.first() {
                    sheet
                        .by_class
                        .entry(first_cls.clone())
                        .or_default()
                        .push(part_idx);
                } else if let Some(ref tag_name) = subject.tag {
                    sheet
                        .by_tag
                        .entry(tag_name.clone())
                        .or_default()
                        .push(part_idx);
                } else {
                    sheet.universal.push(part_idx);
                }

                sheet.parts.push(CompiledPart {
                    rule_idx,
                    specificity,
                    kind,
                    pseudo,
                    subject,
                    steps,
                });
            }
        }
        sheet
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_element_style(
        &self,
        tag: &str,
        id: Option<&str>,
        classes: &[String],
        attrs: &[(String, String)],
        ancestors: &[Rc<AncestorInfo>],
        inline_decls: &[Declaration],
        viewport_width: u32,
        parent_vars: &Rc<HashMap<String, String>>,
    ) -> ResolvedStyle {
        self.resolve_element_style_pos(
            tag,
            id,
            classes,
            attrs,
            SiblingPos::default(),
            &[],
            0,
            ancestors,
            inline_decls,
            viewport_width,
            parent_vars,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_element_style_pos(
        &self,
        tag: &str,
        id: Option<&str>,
        classes: &[String],
        attrs: &[(String, String)],
        sibling_pos: SiblingPos,
        siblings: &[SiblingInfo],
        elem_idx: usize,
        ancestors: &[Rc<AncestorInfo>],
        inline_decls: &[Declaration],
        viewport_width: u32,
        parent_vars: &Rc<HashMap<String, String>>,
    ) -> ResolvedStyle {
        self.resolve_with_pseudo(
            tag,
            id,
            classes,
            attrs,
            sibling_pos,
            siblings,
            elem_idx,
            ancestors,
            inline_decls,
            viewport_width,
            parent_vars,
            PseudoElement::None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_pseudo_element_style(
        &self,
        tag: &str,
        id: Option<&str>,
        classes: &[String],
        attrs: &[(String, String)],
        sibling_pos: SiblingPos,
        siblings: &[SiblingInfo],
        elem_idx: usize,
        ancestors: &[Rc<AncestorInfo>],
        viewport_width: u32,
        parent_vars: &Rc<HashMap<String, String>>,
        target: PseudoElement,
    ) -> Option<ResolvedStyle> {
        let should_run = match target {
            PseudoElement::Before => self.has_before,
            PseudoElement::After => self.has_after,
            PseudoElement::Selection => self.has_selection,
            PseudoElement::None => return None,
        };
        if !should_run {
            return None;
        }
        let st = self.resolve_with_pseudo(
            tag,
            id,
            classes,
            attrs,
            sibling_pos,
            siblings,
            elem_idx,
            ancestors,
            &[],
            viewport_width,
            parent_vars,
            target,
        );
        if target == PseudoElement::Selection {
            return (st.bg_color.is_some() || st.color != "black").then_some(st);
        }
        (st.content.is_some() && st.display != "none").then_some(st)
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_with_pseudo(
        &self,
        tag: &str,
        id: Option<&str>,
        classes: &[String],
        attrs: &[(String, String)],
        sibling_pos: SiblingPos,
        siblings: &[SiblingInfo],
        elem_idx: usize,
        ancestors: &[Rc<AncestorInfo>],
        inline_decls: &[Declaration],
        viewport_width: u32,
        parent_vars: &Rc<HashMap<String, String>>,
        target_pseudo: PseudoElement,
    ) -> ResolvedStyle {
        let mut normal_raw: Vec<(usize, (u16, u16, u16))> = Vec::new();
        let mut hover_raw: Vec<(usize, (u16, u16, u16))> = Vec::new();
        let mut focus_raw: Vec<(usize, (u16, u16, u16))> = Vec::new();

        let mut test_bucket = |bucket: &[usize]| {
            for &p_idx in bucket {
                let p = &self.parts[p_idx];
                if p.matches(
                    tag,
                    id,
                    classes,
                    attrs,
                    sibling_pos,
                    siblings,
                    elem_idx,
                    ancestors,
                    target_pseudo,
                ) {
                    match p.kind {
                        MatchKind::Normal => normal_raw.push((p.rule_idx, p.specificity)),
                        MatchKind::Hover => hover_raw.push((p.rule_idx, p.specificity)),
                        MatchKind::Focus { .. } => focus_raw.push((p.rule_idx, p.specificity)),
                    }
                }
            }
        };

        test_bucket(&self.universal);
        if let Some(list) = self.by_tag.get(tag) {
            test_bucket(list);
        }
        if let Some(id_val) = id
            && let Some(list) = self.by_id.get(id_val)
        {
            test_bucket(list);
        }
        for (ci, cls) in classes.iter().enumerate() {
            if !classes[..ci].iter().any(|prev| prev == cls)
                && let Some(list) = self.by_class.get(cls)
            {
                test_bucket(list);
            }
        }

        let normal_matches = coalesce_rule_matches(normal_raw, self.rules);
        let hover_matches = coalesce_rule_matches(hover_raw, self.rules);
        let focus_matches = coalesce_rule_matches(focus_raw, self.rules);

        let eff_tag = if target_pseudo == PseudoElement::None {
            tag
        } else {
            "span"
        };
        finish_resolved_style(
            eff_tag,
            viewport_width,
            parent_vars,
            inline_decls,
            normal_matches,
            hover_matches,
            focus_matches,
        )
    }
}

fn coalesce_rule_matches<'a>(
    mut raw: Vec<(usize, (u16, u16, u16))>,
    rules: &'a [CssRule],
) -> Vec<((u16, u16, u16), usize, &'a CssRule)> {
    if raw.is_empty() {
        return Vec::new();
    }
    raw.sort_by_key(|&(idx, _)| idx);
    let mut merged: Vec<((u16, u16, u16), usize, &'a CssRule)> = Vec::with_capacity(raw.len());
    for (idx, spec) in raw {
        if let Some(last) = merged.last_mut()
            && last.1 == idx
        {
            if spec > last.0 {
                last.0 = spec;
            }
        } else {
            merged.push((spec, idx, &rules[idx]));
        }
    }
    merged
}

/// Bir CSS seçicisinin (`h1`, `.kart`, `#baslik`, `div.kart`, `h1, h2`)
/// o anki HTML düğümüyle eşleşip eşleşmediğini kontrol eder.
pub fn selector_matches(selector: &str, tag: &str, id: Option<&str>, classes: &[String]) -> bool {
    selector_matches_with_ancestors(selector, tag, id, classes, &[])
}

/// CSS `border: 1px solid #cbd5e1` veya `border-color: rgb(...)` değerinden rengi ayıklar.
fn extract_border_color(val: &str) -> Option<String> {
    let trimmed = val
        .trim()
        .strip_suffix("!important")
        .unwrap_or(val.trim())
        .trim();
    if trimmed.is_empty()
        || matches!(
            trimmed.to_ascii_lowercase().as_str(),
            "none" | "0" | "transparent" | "hidden"
        )
    {
        return None;
    }
    if (trimmed.contains("rgb(") || trimmed.contains("rgba("))
        && let Some(start) = trimmed.find("rgb")
    {
        let color_expr = trimmed[start..].trim();
        return (!color_expr.is_empty()).then(|| color_expr.to_string());
    }
    let last_token = trimmed.split_whitespace().last()?.trim();
    if last_token.is_empty()
        || matches!(
            last_token.to_ascii_lowercase().as_str(),
            "none" | "0" | "transparent" | "hidden" | "solid" | "dashed" | "dotted" | "double"
        )
    {
        None
    } else {
        Some(last_token.to_string())
    }
}

/// CSS Özel Değişkenlerini (`var(--name, fallback)`) geçerli kapsama (`vars`) göre çözer.
fn resolve_css_var_expr<'a>(raw: &'a str, vars: &HashMap<String, String>, depth: u8) -> Cow<'a, str> {
    if depth > 8 || !raw.contains("var(") {
        return Cow::Borrowed(raw);
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;

    while let Some(vidx) = rest.find("var(") {
        out.push_str(&rest[..vidx]);
        let after_start = &rest[vidx + 4..];
        let mut pdepth = 1usize;
        let mut close_pos = None;
        for (idx, ch) in after_start.char_indices() {
            match ch {
                '(' => pdepth += 1,
                ')' => {
                    pdepth -= 1;
                    if pdepth == 0 {
                        close_pos = Some(idx);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(end_idx) = close_pos else {
            out.push_str(&rest[vidx..]);
            return Cow::Owned(out);
        };

        let inner = &after_start[..end_idx];
        let mut parts = split_top_level(inner, ',');
        let var_name = parts
            .first()
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();
        let fallback_opt = (parts.len() > 1).then(|| parts.drain(1..).collect::<Vec<_>>().join(","));

        if let Some(val) = vars.get(&var_name).filter(|v| !v.trim().is_empty()) {
            out.push_str(resolve_css_var_expr(val.trim(), vars, depth + 1).as_ref());
        } else if let Some(fb) = fallback_opt {
            out.push_str(resolve_css_var_expr(fb.trim(), vars, depth + 1).as_ref());
        } else {
            out.push_str(&rest[vidx..vidx + 4 + end_idx + 1]);
        }
        rest = &after_start[end_idx + 1..];
    }
    out.push_str(rest);
    Cow::Owned(out)
}

fn extract_root_css_vars(rules: &[CssRule], viewport_width: u32) -> Rc<HashMap<String, String>> {
    let mut vars = HashMap::new();
    for rule in rules {
        if !rule.matches_viewport(viewport_width) {
            continue;
        }
        let targets_root = split_top_level(&rule.selector, ',')
            .into_iter()
            .any(|p| matches!(p.trim(), ":root" | "html"));
        if targets_root {
            for decl in &rule.declarations {
                if decl.property.starts_with("--") {
                    let clean = decl
                        .value
                        .trim()
                        .strip_suffix("!important")
                        .unwrap_or(decl.value.trim())
                        .trim();
                    let resolved = resolve_css_var_expr(clean, &vars, 0);
                    vars.insert(decl.property.clone(), resolved.trim().to_string());
                }
            }
        }
    }
    Rc::new(vars)
}

/// CSS piksel / uzunluk değerini (`"12px"`, `"16"`, `"calc(10px + 6px)"`, `"2em"`) bağlamla `u32` çözer.
fn parse_px_ctx(val: &str, font_size: u32, viewport_w: u32) -> Option<u32> {
    let clean = val
        .trim()
        .strip_suffix("!important")
        .unwrap_or(val.trim())
        .trim();
    let lower = clean.to_lowercase();
    if lower.starts_with("calc(")
        || lower.contains("clamp(")
        || lower.contains("min(")
        || lower.contains("max(")
        || lower.contains("em")
        || lower.contains("vw")
        || lower.contains("vh")
    {
        let (pct, px) = eval_css_calc_expr(&lower, font_size, viewport_w, 600)?;
        if pct.abs() < 1e-6 && px >= 0.0 {
            return Some(px.round() as u32);
        }
        let resolved = (viewport_w as f64 * pct / 100.0) + px;
        return (resolved >= 0.0).then_some(resolved.round() as u32);
    }
    let first = clean.split_whitespace().next()?.trim();
    first.trim_end_matches("px").trim().parse::<u32>().ok()
}

/// İşaretli CSS konum ofsetini (`"-8px"`, `"50%"`, `"calc(50% - 12px)"`, `"clamp(...)"`) çözer (`top`, `left`, `right`, `bottom`).
fn parse_offset_spec(val: &str, font_size: u32, viewport_w: u32) -> Option<OffsetSpec> {
    let clean = val
        .trim()
        .strip_suffix("!important")
        .unwrap_or(val.trim())
        .trim();
    let lower = clean.to_lowercase();
    if lower == "auto" || lower.is_empty() {
        return None;
    }
    if lower.starts_with("calc(")
        || lower.contains("clamp(")
        || lower.contains("min(")
        || lower.contains("max(")
        || lower.contains("em")
        || lower.contains("vw")
        || lower.contains("vh")
    {
        let (pct, px) = eval_css_calc_expr(&lower, font_size, viewport_w, 600)?;
        return Some(OffsetSpec {
            pct_milli: (pct * 1000.0).round() as i32,
            px_milli: (px * 1000.0).round() as i32,
        });
    }
    let first = clean.split_whitespace().next()?.trim();
    if let Some(pct_s) = first.strip_suffix('%') {
        let pct = pct_s.trim().parse::<f64>().ok()?;
        return Some(OffsetSpec {
            pct_milli: (pct * 1000.0).round() as i32,
            px_milli: 0,
        });
    }
    let px = first.trim_end_matches("px").trim().parse::<f64>().ok()?;
    Some(OffsetSpec {
        pct_milli: 0,
        px_milli: (px * 1000.0).round() as i32,
    })
}

#[allow(dead_code)]
fn parse_signed_px_ctx(val: &str, font_size: u32, viewport_w: u32) -> Option<i32> {
    parse_offset_spec(val, font_size, viewport_w).map(|o| o.resolve(viewport_w as i32))
}

/// Üretilmiş kutular dilimini `(dx, dy)` piksel kaydırır (`position: relative` / `absolute`).
fn shift_boxes_slice(boxes: &mut [LayoutBox], dx: i32, dy: i32) {
    if dx == 0 && dy == 0 {
        return;
    }
    for b in boxes {
        b.x = (b.x as i32 + dx).max(0) as u32;
        b.y = (b.y as i32 + dy).max(0) as u32;
    }
}

/// `position: absolute` öğe kutularını kapsayıcı alan `(ax, ay, aw, ah)` içine yerleştirir
/// ve gerekirse açık genişlik (`width`) yoksa etiket içeriğine göre daraltır.
fn finalize_absolute_slice(boxes: &mut [LayoutBox], anchor: (u32, u32, u32, u32), style: &ResolvedStyle) {
    if boxes.is_empty() {
        return;
    }
    if style.width.is_none() && style.max_width.is_none() {
        let base_left = boxes[0].x;
        let pad_margin = style.padding.max(8);
        let content_w = boxes
            .iter()
            .filter(|b| !b.text.is_empty())
            .map(|b| {
                let cw = ((b.font_size * 64) / 100).max(8);
                let inset = b.x.saturating_sub(base_left);
                inset + (b.text.chars().count() as u32 * cw) + pad_margin + 10
            })
            .max();
        if let Some(cw) = content_w {
            let max_allowed = anchor.2.max(60);
            let tight_w = cw.clamp(48, max_allowed);
            for b in boxes.iter_mut() {
                let inset = b.x.saturating_sub(base_left);
                b.width = b.width.min(tight_w.saturating_sub(inset).max(24));
            }
        }
    }

    let min_x = boxes.iter().map(|b| b.x).min().unwrap_or(anchor.0);
    let min_y = boxes.iter().map(|b| b.y).min().unwrap_or(anchor.1);
    let max_r = boxes.iter().map(|b| b.x + b.width).max().unwrap_or(min_x);
    let max_b = boxes.iter().map(|b| b.y + b.height).max().unwrap_or(min_y);
    let elem_w = max_r.saturating_sub(min_x).max(1) as i32;
    let elem_h = max_b.saturating_sub(min_y).max(1) as i32;

    let (ax, ay, aw, ah) = (anchor.0 as i32, anchor.1 as i32, anchor.2 as i32, anchor.3 as i32);
    let target_x = if let Some(l) = style.left {
        (ax + l.resolve(aw)).max(0) as u32
    } else if let Some(r) = style.right {
        (ax + aw - r.resolve(aw) - elem_w).max(0) as u32
    } else {
        min_x
    };
    let target_y = if let Some(t) = style.top {
        (ay + t.resolve(ah)).max(0) as u32
    } else if let Some(b) = style.bottom {
        (ay + ah - b.resolve(ah) - elem_h).max(0) as u32
    } else {
        min_y
    };

    shift_boxes_slice(boxes, target_x as i32 - min_x as i32, target_y as i32 - min_y as i32);
}

/// CSS Grid `grid-column` / `grid-row` değerinden (`span 2`, `1 / 3`, `2 / span 2`)
/// opsiyonel 1-tabanlı başlangıç indeksi ve kaplanacak iz sayısını çözer.
fn parse_grid_span(spec: Option<&str>) -> (Option<usize>, usize) {
    let raw = spec.unwrap_or("").trim().to_lowercase();
    let clean = raw.strip_suffix("!important").unwrap_or(&raw).trim();
    if clean.is_empty() || clean == "auto" {
        return (None, 1);
    }
    if let Some((left, right)) = clean.split_once('/') {
        let l = left.trim();
        let r = right.trim();
        let start = if let Some(s) = l.strip_prefix("span") {
            let _ = s;
            None
        } else {
            l.parse::<usize>().ok().filter(|&n| n >= 1)
        };
        let span = if let Some(s) = r.strip_prefix("span") {
            s.trim().parse::<usize>().unwrap_or(1)
        } else if let (Some(st), Ok(en)) = (start, r.parse::<usize>()) {
            en.saturating_sub(st).max(1)
        } else {
            1
        };
        return (start, span.clamp(1, 8));
    }
    if let Some(s) = clean.strip_prefix("span") {
        let span = s.trim().parse::<usize>().unwrap_or(1);
        return (None, span.clamp(1, 8));
    }
    if let Ok(st) = clean.parse::<usize>()
        && st >= 1
    {
        return (Some(st), 1);
    }
    (None, 1)
}

fn parse_grid_len_px(raw: &str, avail_w: u32) -> Option<u32> {
    let t = raw.trim().to_ascii_lowercase();
    if let Some(px) = t.strip_suffix("px") {
        return px.trim().parse::<f32>().ok().map(|v| v.round().max(0.0) as u32);
    }
    if let Some(rem) = t.strip_suffix("rem").or_else(|| t.strip_suffix("em")) {
        return rem
            .trim()
            .parse::<f32>()
            .ok()
            .map(|v| (v * 16.0).round().max(0.0) as u32);
    }
    if let Some(pct) = t.strip_suffix('%') {
        return pct
            .trim()
            .parse::<f32>()
            .ok()
            .map(|v| ((avail_w as f32) * v.clamp(0.0, 100.0) / 100.0).round() as u32);
    }
    None
}

fn parse_grid_track_minmax(track: &str, avail_w: u32) -> (u32, bool, Option<u32>) {
    let t = track.trim();
    if let Some(inner) = t.strip_prefix("minmax(").and_then(|s| s.strip_suffix(')'))
        && let Some((min_s, max_s)) = inner.split_once(',')
    {
        let min_px = parse_grid_len_px(min_s, avail_w).unwrap_or(120).max(40);
        let max_trim = max_s.trim();
        let is_fr = max_trim.ends_with("fr") || max_trim == "auto";
        let max_px = if is_fr {
            None
        } else {
            parse_grid_len_px(max_trim, avail_w).map(|v| v.max(min_px))
        };
        return (min_px, is_fr, max_px);
    }
    if let Some(px) = parse_grid_len_px(t, avail_w) {
        let p = px.max(40);
        return (p, false, Some(p));
    }
    (40, true, None)
}

/// CSS `grid-template-columns` kuralını (`repeat(auto-fit, minmax(180px, 1fr))`, `repeat(3, 1fr)`,
/// `200px 1fr 1fr`, `1fr 2fr`) gerçek sütun genişlikleri listesine çevirir.
fn parse_grid_column_widths(spec: Option<&str>, avail_w: u32, gap: u32) -> Vec<u32> {
    let raw = spec.unwrap_or("").trim().to_lowercase();
    if let Some(inner) = raw.strip_prefix("repeat(").and_then(|s| s.strip_suffix(')')) {
        let parts = split_top_level(inner, ',');
        if parts.len() == 2 {
            let cnt_str = parts[0].trim();
            let track_str = parts[1].trim();
            let (min_px, is_fr, max_px) = parse_grid_track_minmax(track_str, avail_w);
            if matches!(cnt_str, "auto-fit" | "auto-fill") {
                let step = min_px.saturating_add(gap).max(40);
                let cols = (avail_w.saturating_add(gap) / step).clamp(1, 8);
                if is_fr {
                    let total_gaps = gap.saturating_mul(cols.saturating_sub(1));
                    let col_w = avail_w.saturating_sub(total_gaps) / cols;
                    return vec![col_w.max(min_px).min(avail_w.max(40)); cols as usize];
                }
                let col_w = max_px.unwrap_or(min_px).min(avail_w.max(40)).max(40);
                return vec![col_w; cols as usize];
            }
            if let Ok(cnt) = cnt_str.parse::<u32>() {
                let c = cnt.clamp(1, 8);
                if is_fr || max_px.is_none() {
                    let total_gaps = gap.saturating_mul(c.saturating_sub(1));
                    let col_w = avail_w.saturating_sub(total_gaps) / c;
                    return vec![col_w.max(40); c as usize];
                }
                if let Some(px) = max_px {
                    return vec![px.min(avail_w.max(40)).max(40); c as usize];
                }
            }
        }
    }

    let tokens: Vec<&str> = raw.split_whitespace().take(8).collect();
    if tokens.is_empty() {
        return vec![avail_w.max(40)];
    }

    let c = tokens.len() as u32;
    let total_gaps = gap.saturating_mul(c.saturating_sub(1));
    let usable = avail_w.saturating_sub(total_gaps);
    let floor_col = (usable / c.max(1)).clamp(20, 40);

    let mut fixed_sum = 0u32;
    let mut fr_sum = 0.0f32;
    let mut parsed: Vec<(Option<u32>, f32)> = Vec::with_capacity(tokens.len());

    for tok in tokens {
        if let Some(px_s) = tok.strip_suffix("px")
            && let Ok(px) = px_s.trim().parse::<u32>()
        {
            let clamped = px.min(usable.max(floor_col));
            fixed_sum += clamped;
            parsed.push((Some(clamped), 0.0));
        } else if let Some(fr_s) = tok.strip_suffix("fr")
            && let Ok(fr) = fr_s.trim().parse::<f32>()
        {
            let w = fr.max(0.1);
            fr_sum += w;
            parsed.push((None, w));
        } else if let Some(pct_s) = tok.strip_suffix('%')
            && let Ok(pct) = pct_s.trim().parse::<u32>()
        {
            let px = (usable * pct.min(100)) / 100;
            fixed_sum += px;
            parsed.push((Some(px), 0.0));
        } else {
            fr_sum += 1.0;
            parsed.push((None, 1.0));
        }
    }

    let rem = usable.saturating_sub(fixed_sum);
    parsed
        .into_iter()
        .map(|(px_opt, fr)| match px_opt {
            Some(px) => px.max(floor_col),
            None => {
                if fr_sum > 0.0 {
                    ((rem as f32) * (fr / fr_sum)).round() as u32
                } else {
                    rem
                }
                .max(floor_col)
            }
        })
        .collect()
}

fn split_ws_top_level(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0usize;
    for ch in raw.chars() {
        match ch {
            '(' => {
                depth += 1;
                cur.push(ch);
            }
            ')' => {
                depth = depth.saturating_sub(1);
                cur.push(ch);
            }
            c if c.is_whitespace() && depth == 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// CSS `grid-template-rows` kuralını (`80px 1fr`, `repeat(2, 100px)`, `minmax(60px, 1fr)`)
/// satır başına isteğe bağlı minimum/sabit piksel yüksekliğine çevirir.
fn parse_grid_row_tracks(
    spec: Option<&str>,
    avail_h: u32,
    gap: u32,
    total_rows: usize,
) -> Vec<Option<u32>> {
    let mut out = vec![None; total_rows];
    let Some(raw_spec) = spec else {
        return out;
    };
    let lower = raw_spec.trim().to_ascii_lowercase();
    if lower.is_empty() || lower == "none" {
        return out;
    }

    let mut tracks: Vec<String> = Vec::new();
    for tok in split_ws_top_level(&lower) {
        if let Some(inner) = tok.strip_prefix("repeat(").and_then(|s| s.strip_suffix(')'))
            && let Some((cnt_s, track_s)) = inner.split_once(',')
            && let Ok(cnt) = cnt_s.trim().parse::<usize>()
        {
            for _ in 0..cnt.min(16) {
                tracks.push(track_s.trim().to_string());
            }
        } else {
            tracks.push(tok);
        }
    }
    if tracks.is_empty() {
        return out;
    }

    enum RowTrack {
        Fixed(u32),
        Fr { weight: f32, min_px: u32 },
        MinOnly(u32),
        Auto,
    }

    let parsed: Vec<RowTrack> = tracks
        .iter()
        .take(total_rows)
        .map(|tok| {
            let t = tok.trim();
            if let Some(inner) = t.strip_prefix("minmax(").and_then(|s| s.strip_suffix(')'))
                && let Some((min_s, max_s)) = inner.split_once(',')
            {
                let min_px = parse_grid_len_px(min_s, avail_h).unwrap_or(0);
                let max_t = max_s.trim();
                if let Some(fr_s) = max_t.strip_suffix("fr")
                    && let Ok(fr) = fr_s.trim().parse::<f32>()
                {
                    return RowTrack::Fr {
                        weight: fr.max(0.1),
                        min_px,
                    };
                }
                if let Some(max_px) = parse_grid_len_px(max_t, avail_h) {
                    return RowTrack::Fixed(max_px.max(min_px));
                }
                return if min_px > 0 {
                    RowTrack::MinOnly(min_px)
                } else {
                    RowTrack::Auto
                };
            }
            if let Some(fr_s) = t.strip_suffix("fr")
                && let Ok(fr) = fr_s.trim().parse::<f32>()
            {
                return RowTrack::Fr {
                    weight: fr.max(0.1),
                    min_px: 0,
                };
            }
            if let Some(px) = parse_grid_len_px(t, avail_h) {
                RowTrack::Fixed(px)
            } else {
                RowTrack::Auto
            }
        })
        .collect();

    let fixed_sum: u32 = parsed
        .iter()
        .map(|t| match t {
            RowTrack::Fixed(px) | RowTrack::MinOnly(px) => *px,
            _ => 0,
        })
        .sum();
    let fr_sum: f32 = parsed
        .iter()
        .map(|t| match t {
            RowTrack::Fr { weight, .. } => *weight,
            _ => 0.0,
        })
        .sum();
    let total_gaps = gap.saturating_mul(parsed.len().saturating_sub(1) as u32);
    let rem_h = avail_h.saturating_sub(fixed_sum.saturating_add(total_gaps));

    for (idx, tr) in parsed.into_iter().enumerate() {
        out[idx] = match tr {
            RowTrack::Fixed(px) | RowTrack::MinOnly(px) => Some(px),
            RowTrack::Fr { weight, min_px } => {
                if avail_h > 0 && fr_sum > 0.0 {
                    let h = ((rem_h as f32) * (weight / fr_sum)).round() as u32;
                    Some(h.max(min_px))
                } else if min_px > 0 {
                    Some(min_px)
                } else {
                    None
                }
            }
            RowTrack::Auto => None,
        };
    }
    out
}

fn intersect_clip_rect(
    existing: Option<(i32, i32, i32, i32)>,
    bounds: (i32, i32, i32, i32),
) -> (i32, i32, i32, i32) {
    match existing {
        Some((ax0, ay0, ax1, ay1)) => (
            ax0.max(bounds.0),
            ay0.max(bounds.1),
            ax1.min(bounds.2).max(ax0.max(bounds.0)),
            ay1.min(bounds.3).max(ay0.max(bounds.1)),
        ),
        None => bounds,
    }
}

/// `overflow: hidden | auto | scroll` kutusu içinde taşan ve/veya kaydırılan çocuk kutuları
/// kapsayıcı sınırlarına göre kaydırıp kırpar.
fn clip_overflow_rect(
    boxes: &mut Vec<LayoutBox>,
    child_start: usize,
    clip_x: u32,
    clip_y: u32,
    clip_w: u32,
    clip_h: u32,
    scroll_y: i32,
) {
    let clip_right = clip_x + clip_w;
    let clip_bottom = clip_y + clip_h;
    if child_start >= boxes.len() {
        return;
    }

    let bounds = (
        clip_x as i32,
        clip_y as i32,
        clip_right as i32,
        clip_bottom as i32,
    );
    let mut idx = child_start;
    while idx < boxes.len() {
        let b = &mut boxes[idx];
        let shifted_y = b.y as i32 - scroll_y;
        let shifted_bottom = shifted_y + b.height as i32;
        if b.x >= clip_right || shifted_bottom <= clip_y as i32 || shifted_y >= clip_bottom as i32
        {
            boxes.remove(idx);
            continue;
        }
        let clamped_top = shifted_y.max(clip_y as i32) as u32;
        let clamped_bottom = (shifted_bottom.min(clip_bottom as i32)).max(clamped_top as i32) as u32;
        b.y = clamped_top;
        b.width = b.width.min(clip_right - b.x);
        b.height = clamped_bottom.saturating_sub(clamped_top);
        b.clip_rect = Some(intersect_clip_rect(b.clip_rect, bounds));
        idx += 1;
    }
}

fn resolve_visibility_hidden(style: &ResolvedStyle, inherited_hidden: bool) -> bool {
    match style.visibility.as_deref() {
        Some("hidden" | "collapse") => true,
        Some("visible") => false,
        _ => inherited_hidden,
    }
}

/// Flexbox `justify-content` için `(başlangıç_ofseti, öğeler_arası_adım_boşluğu)` hesaplar.
fn flex_distribute_offsets(mode: &str, count: u32, free: u32, base_gap: u32) -> (u32, u32) {
    match mode {
        "center" => (free / 2, base_gap),
        "flex-end" => (free, base_gap),
        "space-between" if count > 1 => (0, base_gap + free / (count - 1)),
        "space-around" if count > 0 => {
            let edge = free / (2 * count);
            (edge, base_gap + 2 * edge)
        }
        "space-evenly" if count > 0 => {
            let unit = free / (count + 1);
            (unit, base_gap + unit)
        }
        _ => (0, base_gap),
    }
}

#[allow(clippy::too_many_arguments)]
fn finalize_container_overflow(
    boxes: &mut Vec<LayoutBox>,
    container_idx: Option<usize>,
    child_start: usize,
    clip_x: u32,
    clip_y: u32,
    clip_w: u32,
    natural_h: u32,
    clamped_h: u32,
    overflow: OverflowMode,
    sc_key: Option<String>,
    scroll_offsets: &HashMap<String, i32>,
) {
    let parent_radius = container_idx
        .and_then(|ci| boxes.get(ci))
        .map_or(0, |b| b.border_radius);
    if overflow == OverflowMode::Hidden {
        clip_overflow_rect(boxes, child_start, clip_x, clip_y, clip_w, clamped_h, 0);
        if parent_radius > 0 {
            for b in boxes.iter_mut().skip(child_start) {
                if b.clip_radius == 0 {
                    b.clip_radius = parent_radius;
                }
            }
        }
    } else if overflow == OverflowMode::Scroll && natural_h > clamped_h {
        let max_scroll = natural_h - clamped_h;
        let key = sc_key.unwrap_or_else(|| format!("__sc_{clip_x}_{clip_y}"));
        let scroll_y = scroll_offsets
            .get(&key)
            .copied()
            .unwrap_or(0)
            .clamp(0, max_scroll as i32);
        clip_overflow_rect(
            boxes,
            child_start,
            clip_x,
            clip_y,
            clip_w,
            clamped_h,
            scroll_y,
        );
        if parent_radius > 0 {
            for b in boxes.iter_mut().skip(child_start) {
                if b.clip_radius == 0 {
                    b.clip_radius = parent_radius;
                }
            }
        }
        if let Some(ci) = container_idx
            && let Some(parent) = boxes.get_mut(ci)
        {
            parent.scroll_key = Some(key);
            parent.scroll_max_y = max_scroll;
            parent.scroll_offset_y = scroll_y as u32;
        }
    }
}

/// Tek bir CSS bildirimini (`Declaration`) `ResolvedStyle` yapısına uygular.
fn apply_declaration(decl: &Declaration, style: &mut ResolvedStyle) {
    if decl.property.starts_with("--") {
        let clean = decl
            .value
            .trim()
            .strip_suffix("!important")
            .unwrap_or(decl.value.trim())
            .trim();
        let resolved_val = resolve_css_var_expr(clean, &style.css_vars, 0).trim().to_string();
        Rc::make_mut(&mut style.css_vars).insert(decl.property.clone(), resolved_val);
        return;
    }
    let resolved_buf = resolve_css_var_expr(&decl.value, &style.css_vars, 0);
    let raw_val = resolved_buf.as_ref();

    match decl.property.as_str() {
        "color" => {
            let trimmed = raw_val.trim();
            let lower = trimmed.to_lowercase();
            let clean = lower.strip_suffix("!important").unwrap_or(&lower).trim();
            if !matches!(clean, "inherit" | "initial" | "unset" | "currentcolor") {
                style.color = trimmed.to_string();
            }
        }
        "background-color" | "background" => {
            let trimmed = raw_val.trim();
            let lower = trimmed.to_lowercase();
            let clean = lower.strip_suffix("!important").unwrap_or(&lower).trim();
            if matches!(clean, "transparent" | "none" | "initial" | "unset") {
                style.bg_color = None;
                if decl.property == "background" {
                    style.bg_image = None;
                    style.bg_size = 0;
                }
            } else if clean.contains("linear-gradient(") {
                style.bg_color = Some(trimmed.to_string());
                if decl.property == "background" {
                    style.bg_image = None;
                }
            } else {
                if decl.property == "background" {
                    if let Some(bg_url) = extract_css_bg_url(trimmed) {
                        style.bg_image = Some(bg_url);
                    }
                    if trimmed.split([' ', '\t', '/']).any(|t| t.eq_ignore_ascii_case("cover")) {
                        style.bg_size = 2;
                    } else if trimmed
                        .split([' ', '\t', '/'])
                        .any(|t| t.eq_ignore_ascii_case("contain"))
                    {
                        style.bg_size = 1;
                    }
                }
                let first_color = trimmed.split_whitespace().find(|tok| {
                    let t = tok.trim_end_matches(';');
                    let tl = t.to_lowercase();
                    !tl.starts_with("url(")
                        && tl != "/"
                        && !tl.ends_with("px")
                        && !tl.ends_with('%')
                        && !tl.chars().all(|c| c.is_ascii_digit() || c == '.')
                        && !matches!(
                            tl.as_str(),
                            "no-repeat"
                                | "repeat"
                                | "repeat-x"
                                | "repeat-y"
                                | "center"
                                | "top"
                                | "bottom"
                                | "left"
                                | "right"
                                | "cover"
                                | "contain"
                                | "auto"
                                | "fixed"
                                | "scroll"
                                | "local"
                                | "border-box"
                                | "padding-box"
                                | "content-box"
                                | "!important"
                        )
                });
                if let Some(c) = first_color {
                    style.bg_color = Some(c.to_string());
                }
            }
        }
        "background-image" => {
            let trimmed = raw_val.trim();
            let lower = trimmed.to_lowercase();
            let clean = lower.strip_suffix("!important").unwrap_or(&lower).trim();
            if matches!(clean, "none" | "initial" | "unset") {
                style.bg_image = None;
            } else if clean.contains("linear-gradient(") {
                style.bg_color = Some(trimmed.to_string());
                style.bg_image = None;
            } else if let Some(bg_url) = extract_css_bg_url(trimmed) {
                style.bg_image = Some(bg_url);
            }
        }
        "background-size" => {
            let clean = raw_val
                .trim()
                .strip_suffix("!important")
                .unwrap_or(raw_val.trim())
                .trim()
                .to_ascii_lowercase();
            if clean.contains("cover") {
                style.bg_size = 2;
            } else if clean.contains("contain") {
                style.bg_size = 1;
            } else if matches!(clean.as_str(), "auto" | "initial" | "unset" | "100%" | "100% 100%") {
                style.bg_size = 0;
            }
        }
        "border" | "border-color" => {
            if let Some(c) = extract_border_color(raw_val) {
                style.border_color = Some(c);
                style.border_sides = 15;
            } else {
                style.border_color = None;
                style.border_sides = 0;
            }
        }
        "border-top" | "border-top-color" => {
            if let Some(c) = extract_border_color(raw_val) {
                style.border_color = Some(c);
                style.border_sides |= 1;
            } else {
                style.border_sides &= !1;
                if style.border_sides == 0 {
                    style.border_color = None;
                }
            }
        }
        "border-right" | "border-right-color" => {
            if let Some(c) = extract_border_color(raw_val) {
                style.border_color = Some(c);
                style.border_sides |= 2;
            } else {
                style.border_sides &= !2;
                if style.border_sides == 0 {
                    style.border_color = None;
                }
            }
        }
        "border-bottom" | "border-bottom-color" => {
            if let Some(c) = extract_border_color(raw_val) {
                style.border_color = Some(c);
                style.border_sides |= 4;
            } else {
                style.border_sides &= !4;
                if style.border_sides == 0 {
                    style.border_color = None;
                }
            }
        }
        "border-left" | "border-left-color" => {
            if let Some(c) = extract_border_color(raw_val) {
                style.border_color = Some(c);
                style.border_sides |= 8;
            } else {
                style.border_sides &= !8;
                if style.border_sides == 0 {
                    style.border_color = None;
                }
            }
        }
        "box-sizing" => {
            let v = raw_val.trim().to_lowercase();
            let clean = v.strip_suffix("!important").unwrap_or(&v).trim();
            if clean == "border-box" {
                style.box_sizing_border_box = true;
            } else if clean == "content-box" {
                style.box_sizing_border_box = false;
            }
        }
        "border-radius" => {
            let clean = raw_val
                .trim()
                .strip_suffix("!important")
                .unwrap_or(raw_val.trim())
                .trim();
            let first_tok = clean.split_whitespace().next().unwrap_or("");
            if let Some(pct_s) = first_tok.strip_suffix('%') {
                if let Ok(pct) = pct_s.trim().parse::<f32>()
                    && pct.is_finite()
                {
                    style.border_radius_pct = Some((pct.clamp(0.0, 100.0)).round() as u32);
                    style.border_radius = 0;
                }
            } else if let Some(px) = parse_px_ctx(raw_val, style.font_size, style.viewport_w) {
                style.border_radius = px.min(128);
                style.border_radius_pct = None;
            }
        }
        "vertical-align" => {
            let clean = raw_val
                .trim()
                .strip_suffix("!important")
                .unwrap_or(raw_val.trim())
                .trim()
                .to_ascii_lowercase();
            if matches!(clean.as_str(), "top" | "middle" | "bottom" | "baseline") {
                style.vertical_align = Some(clean);
            }
        }
        "font-size" => {
            if let Some(px) = parse_px_ctx(raw_val, style.font_size, style.viewport_w) {
                style.font_size = px.clamp(10, 64);
            }
        }
        "line-height" => {
            if let Some(lh) = LineHeightSpec::parse(raw_val) {
                style.line_height = Some(lh);
            }
        }
        "position" => {
            let v = raw_val.trim().to_lowercase();
            let clean = v.strip_suffix("!important").unwrap_or(&v).trim();
            if matches!(clean, "static" | "relative" | "absolute" | "fixed" | "sticky") {
                style.position = clean.to_string();
            }
        }
        "top" => style.top = parse_offset_spec(raw_val, style.font_size, style.viewport_w),
        "left" => style.left = parse_offset_spec(raw_val, style.font_size, style.viewport_w),
        "right" => style.right = parse_offset_spec(raw_val, style.font_size, style.viewport_w),
        "bottom" => style.bottom = parse_offset_spec(raw_val, style.font_size, style.viewport_w),
        "z-index" => {
            let clean = raw_val
                .trim()
                .strip_suffix("!important")
                .unwrap_or(raw_val.trim())
                .trim();
            if let Ok(z) = clean.parse::<i32>() {
                style.z_index = z;
            }
        }
        "padding" => {
            if let Some((t, r, b, l)) =
                parse_box_shorthand_px_ctx(raw_val, style.font_size, style.viewport_w)
            {
                style.padding_top = t;
                style.padding_right = r;
                style.padding_bottom = b;
                style.padding_left = l;
                style.padding = l.max(t);
                style.has_explicit_padding = true;
            }
        }
        "padding-top" => {
            if let Some(px) = parse_px_ctx(raw_val, style.font_size, style.viewport_w) {
                style.padding_top = px.min(48);
                style.padding = style.padding_left.max(style.padding_top);
                style.has_explicit_padding = true;
            }
        }
        "padding-right" => {
            if let Some(px) = parse_px_ctx(raw_val, style.font_size, style.viewport_w) {
                style.padding_right = px.min(48);
                style.has_explicit_padding = true;
            }
        }
        "padding-bottom" => {
            if let Some(px) = parse_px_ctx(raw_val, style.font_size, style.viewport_w) {
                style.padding_bottom = px.min(48);
                style.has_explicit_padding = true;
            }
        }
        "padding-left" => {
            if let Some(px) = parse_px_ctx(raw_val, style.font_size, style.viewport_w) {
                style.padding_left = px.min(48);
                style.padding = style.padding_left.max(style.padding_top);
                style.has_explicit_padding = true;
            }
        }
        "margin" => {
            let (t, _r, b, _l, auto_x) =
                parse_margin_shorthand_ctx(raw_val, style.font_size, style.viewport_w);
            style.margin_top = t;
            style.margin_bottom = b;
            style.margin = t.max(b);
            style.margin_auto_x = auto_x;
        }
        "margin-top" => {
            if let Some(px) = parse_px_ctx(raw_val, style.font_size, style.viewport_w) {
                style.margin_top = px.min(64);
                style.margin = style.margin_top.max(style.margin_bottom);
            }
        }
        "margin-bottom" => {
            if let Some(px) = parse_px_ctx(raw_val, style.font_size, style.viewport_w) {
                style.margin_bottom = px.min(64);
                style.margin = style.margin_top.max(style.margin_bottom);
            }
        }
        "gap" => {
            if let Some(px) = parse_px_ctx(raw_val, style.font_size, style.viewport_w) {
                style.gap = px.min(48);
            }
        }
        "width" => {
            style.width = SizeSpec::parse_with_ctx(raw_val, style.font_size, style.viewport_w);
        }
        "min-width" => {
            style.min_width = SizeSpec::parse_with_ctx(raw_val, style.font_size, style.viewport_w);
        }
        "max-width" => {
            style.max_width = SizeSpec::parse_with_ctx(raw_val, style.font_size, style.viewport_w);
        }
        "height" => {
            style.height = SizeSpec::parse_with_ctx(raw_val, style.font_size, style.viewport_w);
        }
        "min-height" => {
            style.min_height =
                SizeSpec::parse_with_ctx(raw_val, style.font_size, style.viewport_w);
        }
        "max-height" => {
            style.max_height =
                SizeSpec::parse_with_ctx(raw_val, style.font_size, style.viewport_w);
        }
        "display" => style.display = raw_val.trim().to_lowercase(),
        "grid-template-columns" => style.grid_template_columns = Some(raw_val.trim().to_string()),
        "grid-template-rows" => style.grid_template_rows = Some(raw_val.trim().to_string()),
        "grid-column" => style.grid_column = Some(raw_val.trim().to_string()),
        "grid-row" => style.grid_row = Some(raw_val.trim().to_string()),
        "overflow" | "overflow-y" => {
            let v = raw_val.trim().to_lowercase();
            let clean = v.strip_suffix("!important").unwrap_or(&v).trim();
            if clean == "hidden" {
                style.overflow = OverflowMode::Hidden;
            } else if matches!(clean, "auto" | "scroll") {
                style.overflow = OverflowMode::Scroll;
            } else if clean == "visible" {
                style.overflow = OverflowMode::Visible;
            }
        }
        "overflow-x" => {
            let v = raw_val.trim().to_lowercase();
            let clean = v.strip_suffix("!important").unwrap_or(&v).trim();
            if clean == "hidden" {
                style.overflow = OverflowMode::Hidden;
            } else if clean == "visible" {
                style.overflow = OverflowMode::Visible;
            }
        }
        "visibility" => {
            let v = raw_val.trim().to_lowercase();
            let clean = v.strip_suffix("!important").unwrap_or(&v).trim();
            if matches!(clean, "hidden" | "collapse" | "visible") {
                style.visibility = Some(clean.to_string());
            }
        }
        "opacity" => {
            let clean = raw_val
                .trim()
                .strip_suffix("!important")
                .unwrap_or(raw_val.trim())
                .trim();
            if let Ok(op) = clean.parse::<f32>() {
                style.opacity_pct = Some((op.clamp(0.0, 1.0) * 100.0).round() as u8);
            }
        }
        "text-align" => style.text_align = raw_val.trim().to_lowercase(),
        "text-decoration" | "text-decoration-line" => {
            let clean = raw_val
                .trim()
                .strip_suffix("!important")
                .unwrap_or(raw_val.trim())
                .trim()
                .to_lowercase();
            if clean.contains("none") {
                style.text_decoration = 1;
            } else {
                let mut mask = 0u8;
                if clean.contains("underline") {
                    mask |= 2;
                }
                if clean.contains("line-through") {
                    mask |= 4;
                }
                if mask != 0 {
                    style.text_decoration = mask;
                }
            }
        }
        "text-transform" => {
            let clean = raw_val
                .trim()
                .strip_suffix("!important")
                .unwrap_or(raw_val.trim())
                .trim()
                .to_lowercase();
            match clean.as_str() {
                "none" => style.text_transform = Some(0),
                "uppercase" => style.text_transform = Some(1),
                "lowercase" => style.text_transform = Some(2),
                "capitalize" => style.text_transform = Some(3),
                _ => {}
            }
        }
        "text-overflow" => {
            let clean = raw_val
                .trim()
                .strip_suffix("!important")
                .unwrap_or(raw_val.trim())
                .trim()
                .to_lowercase();
            if clean == "ellipsis" {
                style.text_overflow_ellipsis = true;
            } else if clean == "clip" {
                style.text_overflow_ellipsis = false;
            }
        }
        "aspect-ratio" => {
            let clean = raw_val
                .trim()
                .strip_suffix("!important")
                .unwrap_or(raw_val.trim())
                .trim()
                .to_lowercase();
            if matches!(clean.as_str(), "auto" | "none" | "initial" | "unset") {
                style.aspect_ratio_milli = None;
            } else if let Some((w_s, h_s)) = clean.split_once('/') {
                if let (Ok(w), Ok(h)) = (w_s.trim().parse::<f64>(), h_s.trim().parse::<f64>())
                    && w > 0.0
                    && h > 0.0
                {
                    style.aspect_ratio_milli =
                        Some(((w / h) * 1000.0).round().clamp(50.0, 20_000.0) as u32);
                }
            } else if let Ok(r) = clean.parse::<f64>()
                && r > 0.0
            {
                style.aspect_ratio_milli =
                    Some((r * 1000.0).round().clamp(50.0, 20_000.0) as u32);
            }
        }
        "content" => {
            style.content = parse_css_content_value(raw_val);
        }
        "letter-spacing" => {
            let clean = raw_val
                .trim()
                .strip_suffix("!important")
                .unwrap_or(raw_val.trim())
                .trim()
                .to_lowercase();
            if clean == "normal" {
                style.letter_spacing = Some(0);
            } else if let Some(off) = parse_offset_spec(&clean, style.font_size, style.viewport_w) {
                let px = off.resolve(style.font_size as i32);
                style.letter_spacing = Some(px.clamp(-2, 24) as i16);
            }
        }
        "white-space" => {
            let clean = raw_val
                .trim()
                .strip_suffix("!important")
                .unwrap_or(raw_val.trim())
                .trim()
                .to_lowercase();
            if matches!(
                clean.as_str(),
                "normal" | "nowrap" | "pre" | "pre-wrap" | "pre-line"
            ) {
                style.white_space = Some(clean);
            }
        }
        "overflow-wrap" | "word-wrap" => {
            let clean = raw_val
                .trim()
                .strip_suffix("!important")
                .unwrap_or(raw_val.trim())
                .trim()
                .to_lowercase();
            match clean.as_str() {
                "break-word" | "anywhere" => style.word_break = Some(WordBreakMode::BreakWord),
                "normal" => style.word_break = Some(WordBreakMode::Normal),
                _ => {}
            }
        }
        "word-break" => {
            let clean = raw_val
                .trim()
                .strip_suffix("!important")
                .unwrap_or(raw_val.trim())
                .trim()
                .to_lowercase();
            match clean.as_str() {
                "break-all" => style.word_break = Some(WordBreakMode::BreakAll),
                "break-word" => style.word_break = Some(WordBreakMode::BreakWord),
                "normal" | "keep-all" => style.word_break = Some(WordBreakMode::Normal),
                _ => {}
            }
        }
        "box-shadow" => {
            parse_box_shadow_into(raw_val, style);
        }
        "list-style" | "list-style-type" => {
            if let Some(lst) = parse_list_style_type(raw_val) {
                style.list_style_type = Some(lst);
            }
        }
        "font-weight" => {
            let v = raw_val.trim().to_lowercase();
            let clean = v.strip_suffix("!important").unwrap_or(&v).trim();
            if clean == "bold" {
                style.font_weight = Some(700);
                style.font_bold = Some(true);
            } else if clean == "normal" {
                style.font_weight = Some(400);
                style.font_bold = Some(false);
            } else if clean == "bolder" {
                let next = style.font_weight.unwrap_or(400).saturating_add(200).min(900);
                style.font_weight = Some(next);
                style.font_bold = Some(next >= 600);
            } else if clean == "lighter" {
                let next = style.font_weight.unwrap_or(700).saturating_sub(200).max(100);
                style.font_weight = Some(next);
                style.font_bold = Some(next >= 600);
            } else if let Ok(num) = clean.parse::<u16>() {
                let w = num.clamp(100, 900);
                style.font_weight = Some(w);
                style.font_bold = Some(w >= 600);
            }
        }
        "flex-direction" => {
            let v = raw_val.trim().to_lowercase();
            let clean = v.strip_suffix("!important").unwrap_or(&v).trim();
            if matches!(clean, "row" | "column") {
                style.flex_direction = Some(clean.to_string());
            }
        }
        "flex-wrap" => {
            let v = raw_val.trim().to_lowercase();
            let clean = v.strip_suffix("!important").unwrap_or(&v).trim();
            if matches!(clean, "wrap" | "nowrap" | "wrap-reverse") {
                style.flex_wrap = Some(clean.to_string());
            }
        }
        "flex-grow" => {
            let v = raw_val.trim().to_lowercase();
            let clean = v.strip_suffix("!important").unwrap_or(&v).trim();
            if let Ok(g) = clean.parse::<f32>() {
                style.flex_grow = g.clamp(0.0, 100.0);
            }
        }
        "flex-shrink" => {
            let v = raw_val.trim().to_lowercase();
            let clean = v.strip_suffix("!important").unwrap_or(&v).trim();
            if let Ok(s) = clean.parse::<f32>() {
                style.flex_shrink = s.clamp(0.0, 100.0);
            }
        }
        "flex-basis" => {
            let v = raw_val.trim().to_lowercase();
            let clean = v.strip_suffix("!important").unwrap_or(&v).trim();
            if clean == "auto" {
                style.flex_basis = None;
            } else if let Some(spec) =
                SizeSpec::parse_with_ctx(clean, style.font_size, style.viewport_w)
            {
                style.flex_basis = Some(spec);
            }
        }
        "flex" => {
            let v = raw_val.trim().to_lowercase();
            let clean = v.strip_suffix("!important").unwrap_or(&v).trim();
            if clean == "none" {
                style.flex_grow = 0.0;
                style.flex_shrink = 0.0;
                style.flex_basis = None;
            } else if clean == "auto" {
                style.flex_grow = 1.0;
                style.flex_shrink = 1.0;
                style.flex_basis = None;
            } else {
                let parts = split_css_ws_top_level(clean);
                let parse_basis_tok = |tok: &str| -> Option<SizeSpec> {
                    if tok == "auto" {
                        None
                    } else {
                        SizeSpec::parse_with_ctx(tok, style.font_size, style.viewport_w)
                    }
                };
                match parts.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
                    [one] => {
                        if !one.ends_with("px")
                            && !one.ends_with('%')
                            && let Ok(g) = one.parse::<f32>()
                        {
                            style.flex_grow = g.clamp(0.0, 100.0);
                            style.flex_shrink = 1.0;
                            style.flex_basis = Some(SizeSpec::Px(0));
                        } else {
                            style.flex_grow = 1.0;
                            style.flex_shrink = 1.0;
                            style.flex_basis = parse_basis_tok(one);
                        }
                    }
                    [g_s, second] => {
                        if let Ok(g) = g_s.parse::<f32>() {
                            style.flex_grow = g.clamp(0.0, 100.0);
                            if !second.ends_with("px")
                                && !second.ends_with('%')
                                && let Ok(sh) = second.parse::<f32>()
                            {
                                style.flex_shrink = sh.clamp(0.0, 100.0);
                                style.flex_basis = Some(SizeSpec::Px(0));
                            } else {
                                style.flex_shrink = 1.0;
                                style.flex_basis = parse_basis_tok(second);
                            }
                        }
                    }
                    [g_s, sh_s, b_s, ..] => {
                        if let Ok(g) = g_s.parse::<f32>() {
                            style.flex_grow = g.clamp(0.0, 100.0);
                        }
                        if let Ok(sh) = sh_s.parse::<f32>() {
                            style.flex_shrink = sh.clamp(0.0, 100.0);
                        }
                        style.flex_basis = parse_basis_tok(b_s);
                    }
                    [] => {}
                }
            }
        }
        "justify-content" => {
            let v = raw_val.trim().to_lowercase();
            let clean = v.strip_suffix("!important").unwrap_or(&v).trim();
            let norm = match clean {
                "start" | "flex-start" => Some("flex-start"),
                "end" | "flex-end" => Some("flex-end"),
                "center" => Some("center"),
                "space-between" => Some("space-between"),
                "space-around" => Some("space-around"),
                "space-evenly" => Some("space-evenly"),
                _ => None,
            };
            if let Some(val) = norm {
                style.justify_content = Some(val.to_string());
            }
        }
        "align-items" => {
            let v = raw_val.trim().to_lowercase();
            let clean = v.strip_suffix("!important").unwrap_or(&v).trim();
            let norm = match clean {
                "start" | "flex-start" => Some("flex-start"),
                "end" | "flex-end" => Some("flex-end"),
                "center" => Some("center"),
                "stretch" => Some("stretch"),
                _ => None,
            };
            if let Some(val) = norm {
                style.align_items = Some(val.to_string());
            }
        }
        "border-collapse" => {
            let v = raw_val.trim().to_lowercase();
            let clean = v.strip_suffix("!important").unwrap_or(&v).trim();
            if clean == "collapse" {
                style.border_collapse = true;
            } else if clean == "separate" {
                style.border_collapse = false;
            }
        }
        "font-style" => {
            let v = raw_val.trim().to_lowercase();
            let clean = v.strip_suffix("!important").unwrap_or(&v).trim();
            if matches!(clean, "italic" | "oblique") {
                style.font_italic = Some(true);
            } else if clean == "normal" {
                style.font_italic = Some(false);
            }
        }
        "font-family" => {
            if let Some(fam) = normalize_font_family(raw_val) {
                style.font_family = Some(fam);
            }
        }
        "object-fit" => {
            let clean = raw_val
                .trim()
                .strip_suffix("!important")
                .unwrap_or(raw_val.trim())
                .trim()
                .to_ascii_lowercase();
            style.object_fit = match clean.as_str() {
                "contain" | "scale-down" => 1,
                "cover" => 2,
                "fill" => 0,
                _ => style.object_fit,
            };
        }
        "transform" => {
            let (dx, dy, sx_m, sy_m, rot_m) =
                parse_css_transform(raw_val, style.font_size, style.viewport_w);
            style.transform_dx = dx;
            style.transform_dy = dy;
            style.transform_scale_x_milli = sx_m;
            style.transform_scale_y_milli = sy_m;
            style.transform_rotate_mdeg = rot_m;
        }
        "animation-name" => {
            let n = raw_val
                .trim()
                .strip_suffix("!important")
                .unwrap_or(raw_val.trim())
                .trim()
                .to_ascii_lowercase();
            if !n.is_empty() && n != "none" {
                style.anim_name = Some(n);
            }
        }
        "animation-duration" => {
            if let Some(ms) = parse_css_time_ms(raw_val) {
                style.anim_duration_ms = ms;
            }
        }
        "animation-iteration-count" => {
            if raw_val.to_ascii_lowercase().contains("infinite") {
                style.anim_infinite = true;
            }
        }
        "animation" => {
            let clean = raw_val
                .trim()
                .strip_suffix("!important")
                .unwrap_or(raw_val.trim());
            for tok in clean.split_whitespace() {
                let low = tok.to_ascii_lowercase();
                if low == "infinite" {
                    style.anim_infinite = true;
                } else if let Some(ms) = parse_css_time_ms(&low) {
                    if style.anim_duration_ms == 0 {
                        style.anim_duration_ms = ms;
                    }
                } else if !matches!(
                    low.as_str(),
                    "linear"
                        | "ease"
                        | "ease-in"
                        | "ease-out"
                        | "ease-in-out"
                        | "normal"
                        | "reverse"
                        | "alternate"
                        | "forwards"
                        | "backwards"
                        | "both"
                        | "none"
                ) && !low.chars().all(|c| c.is_ascii_digit() || c == '.')
                    && !low.starts_with("cubic-bezier")
                    && style.anim_name.is_none()
                {
                    style.anim_name = Some(low);
                }
            }
        }
        "transition-duration" | "transition" => {
            let clean = raw_val
                .trim()
                .strip_suffix("!important")
                .unwrap_or(raw_val.trim());
            for tok in clean.split_whitespace() {
                if let Some(ms) = parse_css_time_ms(tok) {
                    style.transition_ms = style.transition_ms.max(ms);
                }
            }
        }
        _ => {}
    }
}

fn parse_css_time_ms(raw: &str) -> Option<u32> {
    let low = raw
        .trim()
        .strip_suffix("!important")
        .unwrap_or(raw.trim())
        .trim()
        .to_ascii_lowercase();
    if let Some(ms) = low.strip_suffix("ms") {
        return ms
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(|v| (v.round() as u32).min(60_000));
    }
    if let Some(sec) = low.strip_suffix('s') {
        return sec
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(|v| ((v * 1000.0).round() as u32).min(60_000));
    }
    None
}

fn extract_css_bg_url(raw: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    let idx = lower.find("url(")?;
    let rest = raw[idx + 4..].trim_start();
    let inner = if let Some(after_q) = rest.strip_prefix('"') {
        let q_end = after_q.find('"')?;
        after_q[..q_end].trim()
    } else if let Some(after_q) = rest.strip_prefix('\'') {
        let q_end = after_q.find('\'')?;
        after_q[..q_end].trim()
    } else {
        let end = rest.find(')')?;
        rest[..end].trim()
    };
    if inner.is_empty() || inner.eq_ignore_ascii_case("none") {
        None
    } else {
        Some(inner.to_string())
    }
}

fn parse_css_angle_mdeg(raw: &str) -> Option<i32> {
    let t = raw.trim().to_ascii_lowercase();
    if let Some(v) = t.strip_suffix("deg") {
        return v
            .trim()
            .parse::<f64>()
            .ok()
            .map(|d| (d * 1000.0).round().clamp(-3_600_000.0, 3_600_000.0) as i32);
    }
    if let Some(v) = t.strip_suffix("turn") {
        return v
            .trim()
            .parse::<f64>()
            .ok()
            .map(|tr| (tr * 360_000.0).round().clamp(-3_600_000.0, 3_600_000.0) as i32);
    }
    if let Some(v) = t.strip_suffix("rad") {
        return v.trim().parse::<f64>().ok().map(|r| {
            ((r * 180.0 / std::f64::consts::PI) * 1000.0)
                .round()
                .clamp(-3_600_000.0, 3_600_000.0) as i32
        });
    }
    if let Some(v) = t.strip_suffix("grad") {
        return v
            .trim()
            .parse::<f64>()
            .ok()
            .map(|g| (g * 900.0).round().clamp(-3_600_000.0, 3_600_000.0) as i32);
    }
    None
}

fn parse_scale_factor(raw: &str) -> Option<f64> {
    let t = raw.trim();
    if let Some(pct) = t.strip_suffix('%') {
        pct.trim().parse::<f64>().ok().map(|v| v / 100.0)
    } else {
        t.parse::<f64>().ok()
    }
}

#[allow(clippy::type_complexity)]
fn parse_css_transform(
    raw_val: &str,
    font_size: u32,
    viewport_w: u32,
) -> (Option<(f64, f64)>, Option<(f64, f64)>, i32, i32, i32) {
    let clean = raw_val
        .trim()
        .strip_suffix("!important")
        .unwrap_or(raw_val.trim())
        .trim();
    let lower = clean.to_ascii_lowercase();
    if lower.is_empty() || matches!(lower.as_str(), "none" | "initial" | "unset") {
        return (None, None, 1000, 1000, 0);
    }

    let mut dx: Option<(f64, f64)> = None;
    let mut dy: Option<(f64, f64)> = None;
    let mut sx_f = 1.0f64;
    let mut sy_f = 1.0f64;
    let mut rot_mdeg = 0i32;
    let add_pair = |cur: &mut Option<(f64, f64)>, delta: (f64, f64)| {
        *cur = Some(match *cur {
            Some((p, x)) => (p + delta.0, x + delta.1),
            None => delta,
        });
    };

    let mut rest = lower.as_str();
    while let Some(open) = rest.find('(') {
        let name = rest[..open].trim();
        let after = &rest[open + 1..];
        let mut depth = 1usize;
        let mut end_rel = None;
        for (i, ch) in after.char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end_rel = Some(i);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(end) = end_rel else {
            break;
        };
        let inner = &after[..end];
        let args: Vec<&str> = split_top_level(inner, ',')
            .into_iter()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        let fn_name = name.split_whitespace().last().unwrap_or(name);
        match fn_name {
            "translate" => {
                if let Some(a0) = args.first()
                    && let Some(p0) = eval_css_calc_expr(a0, font_size, viewport_w, 600)
                {
                    add_pair(&mut dx, p0);
                }
                if let Some(a1) = args.get(1)
                    && let Some(p1) = eval_css_calc_expr(a1, font_size, viewport_w, 600)
                {
                    add_pair(&mut dy, p1);
                }
            }
            "translatex" => {
                if let Some(a0) = args.first()
                    && let Some(p0) = eval_css_calc_expr(a0, font_size, viewport_w, 600)
                {
                    add_pair(&mut dx, p0);
                }
            }
            "translatey" => {
                if let Some(a0) = args.first()
                    && let Some(p0) = eval_css_calc_expr(a0, font_size, viewport_w, 600)
                {
                    add_pair(&mut dy, p0);
                }
            }
            "scale" => {
                if let Some(s0) = args.first().and_then(|s| parse_scale_factor(s)) {
                    let s1 = args
                        .get(1)
                        .and_then(|s| parse_scale_factor(s))
                        .unwrap_or(s0);
                    sx_f *= s0;
                    sy_f *= s1;
                }
            }
            "scalex" => {
                if let Some(s0) = args.first().and_then(|s| parse_scale_factor(s)) {
                    sx_f *= s0;
                }
            }
            "scaley" => {
                if let Some(s0) = args.first().and_then(|s| parse_scale_factor(s)) {
                    sy_f *= s0;
                }
            }
            "rotate" => {
                if let Some(r_mdeg) = args.first().and_then(|s| parse_css_angle_mdeg(s)) {
                    rot_mdeg = rot_mdeg.saturating_add(r_mdeg).clamp(-3_600_000, 3_600_000);
                }
            }
            _ => {}
        }
        rest = &after[end + 1..];
    }

    (
        dx,
        dy,
        (sx_f * 1000.0).round().clamp(100.0, 4000.0) as i32,
        (sy_f * 1000.0).round().clamp(100.0, 4000.0) as i32,
        rot_mdeg,
    )
}

fn apply_transform_to_boxes(boxes: &mut [LayoutBox], style: &ResolvedStyle) {
    if boxes.is_empty() {
        return;
    }
    let has_scale = style.transform_scale_x_milli != 1000 || style.transform_scale_y_milli != 1000;
    let has_rot = style.transform_rotate_mdeg != 0;
    let has_trans = style.transform_dx.is_some() || style.transform_dy.is_some();
    if !has_scale && !has_rot && !has_trans {
        return;
    }
    let min_x = boxes.iter().map(|b| b.x).min().unwrap_or(0);
    let min_y = boxes.iter().map(|b| b.y).min().unwrap_or(0);
    let max_r = boxes.iter().map(|b| b.x + b.width).max().unwrap_or(min_x);
    let max_b = boxes.iter().map(|b| b.y + b.height).max().unwrap_or(min_y);
    let elem_w = max_r.saturating_sub(min_x).max(1) as f64;
    let elem_h = max_b.saturating_sub(min_y).max(1) as f64;

    if has_scale {
        let sx = style.transform_scale_x_milli as f64 / 1000.0;
        let sy = style.transform_scale_y_milli as f64 / 1000.0;
        let cx = min_x as f64 + elem_w / 2.0;
        let cy = min_y as f64 + elem_h / 2.0;
        for b in boxes.iter_mut() {
            b.x = (cx + (b.x as f64 - cx) * sx).round().max(0.0) as u32;
            b.y = (cy + (b.y as f64 - cy) * sy).round().max(0.0) as u32;
            b.width = ((b.width as f64) * sx).round().max(1.0) as u32;
            b.height = ((b.height as f64) * sy).round().max(1.0) as u32;
            if (sy - 1.0).abs() > 1e-3 {
                b.font_size = ((b.font_size as f64) * sy).round().clamp(8.0, 72.0) as u32;
            }
        }
    }

    if has_rot {
        let min_rx = boxes.iter().map(|b| b.x).min().unwrap_or(0);
        let min_ry = boxes.iter().map(|b| b.y).min().unwrap_or(0);
        let max_rr = boxes.iter().map(|b| b.x + b.width).max().unwrap_or(min_rx);
        let max_rb = boxes.iter().map(|b| b.y + b.height).max().unwrap_or(min_ry);
        let cx = min_rx as f64 + (max_rr.saturating_sub(min_rx) as f64) / 2.0;
        let cy = min_ry as f64 + (max_rb.saturating_sub(min_ry) as f64) / 2.0;
        let rad = (style.transform_rotate_mdeg as f64 / 1000.0).to_radians();
        let (sin_a, cos_a) = rad.sin_cos();
        for b in boxes.iter_mut() {
            let bx_c = b.x as f64 + (b.width as f64) / 2.0;
            let by_c = b.y as f64 + (b.height as f64) / 2.0;
            let rel_x = bx_c - cx;
            let rel_y = by_c - cy;
            let new_bx_c = cx + rel_x * cos_a - rel_y * sin_a;
            let new_by_c = cy + rel_x * sin_a + rel_y * cos_a;
            b.x = (new_bx_c - (b.width as f64) / 2.0).round().max(0.0) as u32;
            b.y = (new_by_c - (b.height as f64) / 2.0).round().max(0.0) as u32;
            b.rotate_mdeg = b.rotate_mdeg.saturating_add(style.transform_rotate_mdeg);
        }
    }

    let dx = style
        .transform_dx
        .map_or(0, |(pct, px)| (elem_w * pct / 100.0 + px).round() as i32);
    let dy = style
        .transform_dy
        .map_or(0, |(pct, px)| (elem_h * pct / 100.0 + px).round() as i32);
    shift_boxes_slice(boxes, dx, dy);
}

fn normalize_font_family(val: &str) -> Option<String> {
    let clean = val
        .trim()
        .strip_suffix("!important")
        .unwrap_or(val.trim())
        .trim();
    let parts: Vec<String> = clean
        .split(',')
        .map(|p| p.trim().trim_matches('"').trim_matches('\'').trim())
        .filter(|p| !p.is_empty() && !p.contains('\t'))
        .map(str::to_string)
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(", "))
    }
}

fn split_css_ws_top_level(clean: &str) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut depth = 0usize;
    for ch in clean.chars() {
        if ch == '(' {
            depth += 1;
            cur.push(ch);
        } else if ch == ')' {
            depth = depth.saturating_sub(1);
            cur.push(ch);
        } else if ch.is_whitespace() && depth == 0 {
            if !cur.is_empty() {
                parts.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        parts.push(cur);
    }
    parts
}

fn parse_box_shorthand_px_ctx(
    val: &str,
    font_size: u32,
    viewport_w: u32,
) -> Option<(u32, u32, u32, u32)> {
    let clean = val
        .trim()
        .strip_suffix("!important")
        .unwrap_or(val.trim())
        .trim();
    let nums: Vec<u32> = split_css_ws_top_level(clean)
        .into_iter()
        .filter_map(|t| parse_px_ctx(&t, font_size, viewport_w))
        .map(|v| v.min(48))
        .collect();
    match nums.as_slice() {
        [a] => Some((*a, *a, *a, *a)),
        [v, h] => Some((*v, *h, *v, *h)),
        [t, h, b] => Some((*t, *h, *b, *h)),
        [t, r, b, l, ..] => Some((*t, *r, *b, *l)),
        [] => None,
    }
}

fn parse_margin_shorthand_ctx(
    val: &str,
    font_size: u32,
    viewport_w: u32,
) -> (u32, u32, u32, u32, bool) {
    let clean = val
        .trim()
        .strip_suffix("!important")
        .unwrap_or(val.trim())
        .trim();
    let tokens: Vec<Option<u32>> = split_css_ws_top_level(clean)
        .into_iter()
        .map(|t| {
            if t.eq_ignore_ascii_case("auto") {
                None
            } else {
                Some(parse_px_ctx(&t, font_size, viewport_w).unwrap_or(0).min(64))
            }
        })
        .collect();
    match tokens.as_slice() {
        [a] => {
            let v = a.unwrap_or(0);
            (v, v, v, v, a.is_none())
        }
        [tb, lr] => {
            let v = tb.unwrap_or(0);
            let h = lr.unwrap_or(0);
            (v, h, v, h, lr.is_none())
        }
        [t, lr, b] => (
            t.unwrap_or(0),
            lr.unwrap_or(0),
            b.unwrap_or(0),
            lr.unwrap_or(0),
            lr.is_none(),
        ),
        [t, r, b, l, ..] => (
            t.unwrap_or(0),
            r.unwrap_or(0),
            b.unwrap_or(0),
            l.unwrap_or(0),
            r.is_none() && l.is_none(),
        ),
        [] => (0, 0, 0, 0, false),
    }
}

fn effective_box_width(avail_width: u32, style: &ResolvedStyle) -> u32 {
    let mut w = avail_width;
    if let Some(spec) = style.width {
        let base = spec.resolve(avail_width);
        let with_pad = if style.box_sizing_border_box {
            base
        } else {
            base.saturating_add(style.padding_left + style.padding_right)
        };
        w = with_pad.clamp(40, avail_width.max(40));
    }
    if let Some(min_spec) = style.min_width {
        w = w.max(min_spec.resolve(avail_width).clamp(24, avail_width.max(24)));
    }
    if let Some(max_spec) = style.max_width {
        w = w.min(max_spec.resolve(avail_width).max(40));
    }
    w
}

/// Belirli bir elementin (etiket + id + class + öznitelikler + atalar + inline style) kendi doğrudan CSS stillerini
/// **CSS Özgüllüğü (Specificity)** sırasıyla (`id > class/attr/pseudo > tag`) hesaplar.
#[allow(clippy::too_many_arguments)]
fn resolve_element_style(
    tag: &str,
    id: Option<&str>,
    classes: &[String],
    attrs: &[(String, String)],
    ancestors: &[Rc<AncestorInfo>],
    inline_decls: &[Declaration],
    rules: &[CssRule],
    viewport_width: u32,
    parent_vars: &Rc<HashMap<String, String>>,
) -> ResolvedStyle {
    resolve_element_style_pos(
        tag,
        id,
        classes,
        attrs,
        SiblingPos::default(),
        &[],
        0,
        ancestors,
        inline_decls,
        rules,
        viewport_width,
        parent_vars,
    )
}

#[allow(clippy::too_many_arguments)]
fn resolve_element_style_pos(
    tag: &str,
    id: Option<&str>,
    classes: &[String],
    attrs: &[(String, String)],
    sibling_pos: SiblingPos,
    siblings: &[SiblingInfo],
    elem_idx: usize,
    ancestors: &[Rc<AncestorInfo>],
    inline_decls: &[Declaration],
    rules: &[CssRule],
    viewport_width: u32,
    parent_vars: &Rc<HashMap<String, String>>,
) -> ResolvedStyle {
    let mut normal_matches: Vec<((u16, u16, u16), usize, &CssRule)> = Vec::new();
    let mut hover_matches: Vec<((u16, u16, u16), usize, &CssRule)> = Vec::new();
    let mut focus_matches: Vec<((u16, u16, u16), usize, &CssRule)> = Vec::new();

    for (rule_idx, rule) in rules.iter().enumerate() {
        if !rule.matches_viewport(viewport_width) {
            continue;
        }
        let mut best_normal: Option<(u16, u16, u16)> = None;
        let mut best_hover: Option<(u16, u16, u16)> = None;
        let mut best_focus: Option<(u16, u16, u16)> = None;

        let subj_empty = siblings.get(elem_idx).is_some_and(|s| s.is_empty);
        for part in split_top_level(&rule.selector, ',')
            .into_iter()
            .map(str::trim)
            .filter(|p| !p.is_empty())
        {
            if part.contains(":focus") {
                if selector_part_matches_with_attrs(
                    part,
                    tag,
                    id,
                    classes,
                    attrs,
                    sibling_pos,
                    siblings,
                    elem_idx,
                    ancestors,
                    PseudoFlags {
                        hover: part.contains(":hover"),
                        focus: true,
                        is_empty: subj_empty,
                        pseudo_elem: PseudoElement::None,
                    },
                ) {
                    let spec = selector_part_specificity(part);
                    best_focus = Some(best_focus.map_or(spec, |prev| prev.max(spec)));
                }
            } else if part.contains(":hover") {
                if selector_part_matches_with_attrs(
                    part,
                    tag,
                    id,
                    classes,
                    attrs,
                    sibling_pos,
                    siblings,
                    elem_idx,
                    ancestors,
                    PseudoFlags {
                        hover: true,
                        focus: false,
                        is_empty: subj_empty,
                        pseudo_elem: PseudoElement::None,
                    },
                ) {
                    let spec = selector_part_specificity(part);
                    best_hover = Some(best_hover.map_or(spec, |prev| prev.max(spec)));
                }
            } else if selector_part_matches_with_attrs(
                part,
                tag,
                id,
                classes,
                attrs,
                sibling_pos,
                siblings,
                elem_idx,
                ancestors,
                PseudoFlags {
                    is_empty: subj_empty,
                    ..PseudoFlags::default()
                },
            ) {
                let spec = selector_part_specificity(part);
                best_normal = Some(best_normal.map_or(spec, |prev| prev.max(spec)));
            }
        }

        if let Some(spec) = best_normal {
            normal_matches.push((spec, rule_idx, rule));
        }
        if let Some(spec) = best_hover {
            hover_matches.push((spec, rule_idx, rule));
        }
        if let Some(spec) = best_focus {
            focus_matches.push((spec, rule_idx, rule));
        }
    }

    finish_resolved_style(
        tag,
        viewport_width,
        parent_vars,
        inline_decls,
        normal_matches,
        hover_matches,
        focus_matches,
    )
}

fn finish_resolved_style(
    tag: &str,
    viewport_width: u32,
    parent_vars: &Rc<HashMap<String, String>>,
    inline_decls: &[Declaration],
    mut normal_matches: Vec<((u16, u16, u16), usize, &CssRule)>,
    mut hover_matches: Vec<((u16, u16, u16), usize, &CssRule)>,
    mut focus_matches: Vec<((u16, u16, u16), usize, &CssRule)>,
) -> ResolvedStyle {
    let is_fieldset = tag == "fieldset";
    let mut style = ResolvedStyle {
        font_size: match tag {
            "h1" => 32,
            "h2" => 24,
            "h3" => 20,
            "small" => 13,
            "legend" => 14,
            _ => 16,
        },
        font_family: matches!(tag, "code" | "pre" | "kbd").then(|| "monospace".to_string()),
        font_bold: (tag == "legend").then_some(true),
        font_weight: (tag == "legend").then_some(700),
        white_space: (tag == "pre").then(|| "pre".to_string()),
        border_color: is_fieldset.then(|| "#cbd5e1".to_string()),
        border_sides: if is_fieldset { 15 } else { 0 },
        border_radius: if is_fieldset { 8 } else { 0 },
        padding_top: if is_fieldset { 16 } else { 0 },
        padding_right: if is_fieldset { 14 } else { 0 },
        padding_bottom: if is_fieldset { 12 } else { 0 },
        padding_left: if is_fieldset { 14 } else { 0 },
        has_explicit_padding: is_fieldset,
        margin_top: if is_fieldset { 10 } else { 0 },
        margin_bottom: if is_fieldset { 12 } else { 0 },
        css_vars: Rc::clone(parent_vars),
        viewport_w: viewport_width,
        display: if is_inline_html_tag(tag) {
            "inline".to_string()
        } else {
            "block".to_string()
        },
        ..Default::default()
    };

    // CSS Kaskadı: Önce özel değişken (--*) kapsamını güncelle, sonra normal bildirileri uygula!
    normal_matches.sort_by_key(|&(spec, idx, _)| (spec, idx));
    for &(_, _, rule) in &normal_matches {
        for decl in &rule.declarations {
            if decl.property.starts_with("--") {
                apply_declaration(decl, &mut style);
            }
        }
    }
    for decl in inline_decls {
        if decl.property.starts_with("--") {
            apply_declaration(decl, &mut style);
        }
    }
    for (_, _, rule) in normal_matches {
        for decl in &rule.declarations {
            if !decl.property.starts_with("--") {
                apply_declaration(decl, &mut style);
            }
        }
    }

    hover_matches.sort_by_key(|&(spec, idx, _)| (spec, idx));
    for (_, _, rule) in hover_matches {
        let mut hover_tmp = style.clone();
        for decl in &rule.declarations {
            if decl.property == "color" {
                let prev = hover_tmp.color.clone();
                apply_declaration(decl, &mut hover_tmp);
                if hover_tmp.color != prev || decl.value.trim().eq_ignore_ascii_case("black") {
                    style.hover_color = Some(hover_tmp.color.clone());
                }
            } else if matches!(decl.property.as_str(), "background-color" | "background") {
                hover_tmp.bg_color = None;
                apply_declaration(decl, &mut hover_tmp);
                if let Some(hbg) = hover_tmp.bg_color.clone() {
                    style.hover_bg_color = Some(hbg);
                }
            }
        }
    }

    focus_matches.sort_by_key(|&(spec, idx, _)| (spec, idx));
    for (_, _, rule) in focus_matches {
        let mut focus_tmp = style.clone();
        for decl in &rule.declarations {
            if matches!(
                decl.property.as_str(),
                "border" | "border-color" | "outline-color" | "outline"
            ) {
                let resolved_b = resolve_css_var_expr(&decl.value, &style.css_vars, 0);
                if let Some(col) = extract_border_color(resolved_b.as_ref()) {
                    style.focus_border_color = Some(col);
                }
            } else if matches!(decl.property.as_str(), "background-color" | "background") {
                focus_tmp.bg_color = None;
                apply_declaration(decl, &mut focus_tmp);
                if let Some(fbg) = focus_tmp.bg_color.clone() {
                    style.focus_bg_color = Some(fbg);
                }
            }
        }
    }

    for decl in inline_decls {
        if !decl.property.starts_with("--") {
            apply_declaration(decl, &mut style);
        }
    }

    style
}

struct OwnNodeAttrs {
    id: Option<String>,
    classes: Vec<String>,
    attrs: Vec<(String, String)>,
    inline_decls: Vec<Declaration>,
}

/// Bir element düğümünün doğrudan `id`, `class`, `attrs` ve satır içi `style` özelliklerini ayıklar.
fn extract_selector_meta(node: &DomNode) -> (Option<String>, Vec<String>, Vec<(String, String)>) {
    let id = node
        .get_attribute("id")
        .map(|v| v.trim().to_lowercase())
        .filter(|v| !v.is_empty());
    let classes: Vec<String> = node
        .get_attribute("class")
        .map(|v| v.split_whitespace().map(str::to_lowercase).collect())
        .unwrap_or_default();
    let attrs: Vec<(String, String)> = node
        .attributes
        .iter()
        .map(|(k, v)| {
            let key = if k.bytes().any(|b| b.is_ascii_uppercase()) {
                k.to_lowercase()
            } else {
                k.clone()
            };
            (key, v.clone())
        })
        .collect();
    (id, classes, attrs)
}

fn extract_own_attrs(node: &DomNode) -> OwnNodeAttrs {
    let (id, classes, attrs) = extract_selector_meta(node);
    let inline_decls = node
        .get_attribute("style")
        .map(parse_inline_declarations)
        .unwrap_or_default();
    OwnNodeAttrs {
        id,
        classes,
        attrs,
        inline_decls,
    }
}

fn build_element_list_siblings_ex(elems: &[&DomNode], recursive: bool) -> Rc<Vec<SiblingInfo>> {
    let mut tag_totals: HashMap<&str, usize> = HashMap::new();
    for ch in elems {
        if let NodeType::Element(tag) = &ch.node_type {
            *tag_totals.entry(tag.as_str()).or_insert(0) += 1;
        }
    }
    let sib_count = elems.len().max(1);
    let mut tag_seen: HashMap<&str, usize> = HashMap::new();
    let mut out = Vec::with_capacity(elems.len());
    for ch in elems {
        let NodeType::Element(tag) = &ch.node_type else {
            continue;
        };
        let (id, classes, attrs) = extract_selector_meta(ch);
        let tp = tag_seen.entry(tag.as_str()).or_insert(0);
        *tp += 1;
        let children = if recursive {
            let child_elems: Vec<&DomNode> = ch
                .children
                .iter()
                .filter(|c| matches!(c.node_type, NodeType::Element(_)))
                .collect();
            if child_elems.is_empty() {
                Rc::new(Vec::new())
            } else {
                build_element_list_siblings_ex(&child_elems, true)
            }
        } else {
            Rc::new(Vec::new())
        };
        out.push(SiblingInfo {
            tag: tag.clone(),
            id,
            classes,
            attrs,
            is_empty: node_is_empty(ch),
            child_pos: out.len() + 1,
            sibling_count: sib_count,
            type_pos: *tp,
            type_count: *tag_totals.get(tag.as_str()).unwrap_or(&1),
            children,
        });
    }
    Rc::new(out)
}

fn build_element_list_siblings(elems: &[&DomNode]) -> Rc<Vec<SiblingInfo>> {
    build_element_list_siblings_ex(elems, false)
}

fn build_children_siblings(children: &[DomNode]) -> Rc<Vec<SiblingInfo>> {
    let elems: Vec<&DomNode> = children
        .iter()
        .filter(|c| matches!(c.node_type, NodeType::Element(_)))
        .collect();
    build_element_list_siblings_ex(&elems, false)
}

pub fn apply_text_transform(text: &str, mode: u8) -> String {
    match mode {
        1 => text.to_uppercase(),
        2 => text.to_lowercase(),
        3 => {
            let mut out = String::with_capacity(text.len());
            let mut prev_alpha_num = false;
            for ch in text.chars() {
                if !prev_alpha_num && ch.is_alphabetic() {
                    for uc in ch.to_uppercase() {
                        out.push(uc);
                    }
                    prev_alpha_num = true;
                } else {
                    out.push(ch);
                    prev_alpha_num = ch.is_alphanumeric();
                }
            }
            out
        }
        _ => text.to_string(),
    }
}

/// Harf aralığı (`letter_spacing`) dikkate alarak metnin piksel genişliğini ölçer.
pub fn measure_text_px_with_spacing(
    text: &str,
    font_size: u32,
    font_family: Option<&str>,
    font_weight: u16,
    is_italic: bool,
    letter_spacing: i16,
) -> u32 {
    let base = measure_text_px(text, font_size, font_family, font_weight, is_italic);
    if letter_spacing == 0 || text.is_empty() {
        return base;
    }
    let gaps = text.chars().filter(|c| !c.is_control()).count().saturating_sub(1) as i32;
    (base as i32 + gaps * (letter_spacing as i32)).max(1) as u32
}

/// Metnin yazı tipi, kalınlığı ve boyutuna göre tahmini ekran piksel genişliğini döndürür.
pub fn measure_text_px(
    text: &str,
    font_size: u32,
    font_family: Option<&str>,
    font_weight: u16,
    is_italic: bool,
) -> u32 {
    if text.is_empty() {
        return 0;
    }
    let fs = font_size.max(8) as f64;
    let is_mono = font_family.is_some_and(|f| {
        let low = f.to_ascii_lowercase();
        low.contains("mono") || low.contains("courier") || low.contains("consolas")
    });
    let mut advance_em = 0.0f64;
    if is_mono {
        for ch in text.chars() {
            if !ch.is_control() {
                advance_em += 0.62;
            }
        }
    } else {
        for ch in text.chars() {
            let ratio = match ch {
                ' ' => 0.28,
                'i' | 'l' | 'I' | '!' | '|' | '.' | ',' | ':' | ';' | '\'' | '`' | 'ı'
                | 'í' | 'ì' | 'î' | 'ï' => 0.29,
                'f' | 'j' | 'r' | 't' | '(' | ')' | '[' | ']' | '{' | '}' | '/' | '\\'
                | '-' | '"' => 0.39,
                'M' | 'W' | 'm' | 'w' | '@' | '%' | '—' | '–' | '•' | '✔' | '✓' | '⚠'
                | '🔒' | '🕵' | '📖' => 0.86,
                '0'..='9' | '+' | '=' | '<' | '>' | '#' | '&' | '$' | '~' | '_' | '*' => 0.57,
                c if c.is_ascii_uppercase()
                    || matches!(c, 'Ğ' | 'Ü' | 'Ş' | 'İ' | 'Ö' | 'Ç' | 'Â') =>
                {
                    0.69
                }
                c if c.is_control() => 0.0,
                _ => 0.54,
            };
            advance_em += ratio;
        }
    }
    let weight_mul = if font_weight >= 600 { 1.09 } else { 1.0 };
    let italic_mul = if is_italic { 1.02 } else { 1.0 };
    (advance_em * fs * weight_mul * italic_mul).ceil().max(1.0) as u32
}

/// Yazı tipi/kalınlık bilgisini kullanarak metni kutu genişliğine göre piksel hassasiyetle satırlara böler.
pub fn wrap_text_styled(
    text: &str,
    max_width: u32,
    font_size: u32,
    font_family: Option<&str>,
    font_weight: u16,
    is_italic: bool,
) -> Vec<String> {
    wrap_text_styled_with_spacing(text, max_width, font_size, font_family, font_weight, is_italic, 0)
}

pub fn wrap_text_styled_with_spacing(
    text: &str,
    max_width: u32,
    font_size: u32,
    font_family: Option<&str>,
    font_weight: u16,
    is_italic: bool,
    letter_spacing: i16,
) -> Vec<String> {
    wrap_text_with_break(
        text,
        max_width,
        font_size,
        font_family,
        font_weight,
        is_italic,
        letter_spacing,
        WordBreakMode::Normal,
    )
}

#[allow(clippy::too_many_arguments)]
fn split_word_to_width(
    word: &str,
    first_w: u32,
    usable_w: u32,
    font_size: u32,
    font_family: Option<&str>,
    font_weight: u16,
    is_italic: bool,
    letter_spacing: i16,
) -> (Vec<String>, String, u32) {
    let mut completed = Vec::new();
    let mut part = String::new();
    let mut cur_limit = first_w;
    for ch in word.chars() {
        part.push(ch);
        if measure_text_px_with_spacing(
            &part,
            font_size,
            font_family,
            font_weight,
            is_italic,
            letter_spacing,
        ) > cur_limit
            && part.chars().count() > 1
        {
            let popped = part.pop();
            completed.push(part);
            part = popped.map_or_else(String::new, |c| c.to_string());
            cur_limit = usable_w;
        }
    }
    let last_w = measure_text_px_with_spacing(
        &part,
        font_size,
        font_family,
        font_weight,
        is_italic,
        letter_spacing,
    );
    (completed, part, last_w)
}

#[allow(clippy::too_many_arguments)]
pub fn wrap_text_with_break(
    text: &str,
    max_width: u32,
    font_size: u32,
    font_family: Option<&str>,
    font_weight: u16,
    is_italic: bool,
    letter_spacing: i16,
    word_break: WordBreakMode,
) -> Vec<String> {
    let usable_w = max_width.saturating_sub(6).max(40);
    let space_w = (measure_text_px(" ", font_size, font_family, font_weight, is_italic) as i32
        + letter_spacing as i32)
        .max(3) as u32;

    let mut lines = Vec::new();
    let mut current_line = String::new();
    let mut current_w = 0u32;

    for word in text.split_whitespace() {
        let word_w = measure_text_px_with_spacing(
            word,
            font_size,
            font_family,
            font_weight,
            is_italic,
            letter_spacing,
        );
        if !current_line.is_empty() && current_w + space_w + word_w <= usable_w {
            current_line.push(' ');
            current_line.push_str(word);
            current_w += space_w + word_w;
            continue;
        }
        if !current_line.is_empty() {
            if word_break == WordBreakMode::BreakAll
                && current_w + space_w + 8 <= usable_w
            {
                let rem_w = usable_w.saturating_sub(current_w + space_w);
                let (mut chunks, tail, tail_w) = split_word_to_width(
                    word,
                    rem_w,
                    usable_w,
                    font_size,
                    font_family,
                    font_weight,
                    is_italic,
                    letter_spacing,
                );
                if let Some(first_chunk) = chunks.first().cloned()
                    && measure_text_px_with_spacing(
                        &first_chunk,
                        font_size,
                        font_family,
                        font_weight,
                        is_italic,
                        letter_spacing,
                    ) <= rem_w
                {
                    current_line.push(' ');
                    current_line.push_str(&first_chunk);
                    lines.push(current_line);
                    for c in chunks.drain(1..) {
                        lines.push(c);
                    }
                    current_line = tail;
                    current_w = tail_w;
                    continue;
                }
            }
            lines.push(current_line);
            current_line = String::new();
        }

        let should_split = match word_break {
            WordBreakMode::Normal => word_w > usable_w && word.chars().count() >= 24,
            WordBreakMode::BreakWord | WordBreakMode::BreakAll => word_w > usable_w,
        };
        if !should_split {
            current_line.push_str(word);
            current_w = word_w;
        } else {
            let (chunks, tail, tail_w) = split_word_to_width(
                word,
                usable_w,
                usable_w,
                font_size,
                font_family,
                font_weight,
                is_italic,
                letter_spacing,
            );
            lines.extend(chunks);
            current_line = tail;
            current_w = tail_w;
        }
    }

    if !current_line.is_empty() {
        lines.push(current_line);
    }

    if lines.is_empty() {
        lines.push(text.to_string());
    }

    lines
}

/// Uzun bir metni kutu genişliğine (`max_width`) ve yazı boyutuna (`font_size`) göre
/// kelimeleri bölmeden otomatik olarak alt satırlara (`Vec<String>`) kaydırır (Word Wrap).
pub fn wrap_text(text: &str, max_width: u32, font_size: u32) -> Vec<String> {
    wrap_text_styled(text, max_width, font_size, None, 400, false)
}

fn parse_css_content_value(raw_val: &str) -> Option<String> {
    let clean = raw_val
        .trim()
        .strip_suffix("!important")
        .unwrap_or(raw_val.trim())
        .trim();
    let lower = clean.to_ascii_lowercase();
    if lower.is_empty() || matches!(lower.as_str(), "none" | "normal" | "initial" | "unset") {
        return None;
    }
    let first = clean.chars().next()?;
    if first != '"' && first != '\'' {
        return None;
    }
    let inner = clean.strip_prefix(first)?.strip_suffix(first)?;
    let mut out = String::with_capacity(inner.len());
    let chars: Vec<char> = inner.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '\\' && i + 1 < chars.len() {
            let next = chars[i + 1];
            if next == 'n' {
                out.push('\n');
                i += 2;
                continue;
            }
            if next == 't' {
                out.push('\t');
                i += 2;
                continue;
            }
            if next.is_ascii_hexdigit() {
                let mut hex = String::new();
                let mut j = i + 1;
                while j < chars.len() && hex.len() < 6 && chars[j].is_ascii_hexdigit() {
                    hex.push(chars[j]);
                    j += 1;
                }
                if j < chars.len() && chars[j] == ' ' {
                    j += 1;
                }
                if let Ok(code) = u32::from_str_radix(&hex, 16)
                    && let Some(c) = char::from_u32(code)
                {
                    out.push(c);
                    i = j;
                    continue;
                }
            }
            out.push(next);
            i += 2;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    Some(out)
}

fn truncate_with_ellipsis(
    text: &str,
    max_w: u32,
    font_size: u32,
    font_family: Option<&str>,
    font_weight: u16,
    is_italic: bool,
    letter_spacing: i16,
) -> String {
    let full_w = measure_text_px_with_spacing(
        text,
        font_size,
        font_family,
        font_weight,
        is_italic,
        letter_spacing,
    );
    if full_w <= max_w || text.is_empty() {
        return text.to_string();
    }
    let dots = "...";
    let dots_w = measure_text_px_with_spacing(
        dots,
        font_size,
        font_family,
        font_weight,
        is_italic,
        letter_spacing,
    );
    if max_w <= dots_w {
        return dots.to_string();
    }
    let char_indices: Vec<usize> = text.char_indices().map(|(idx, _)| idx).collect();
    let mut lo = 0usize;
    let mut hi = char_indices.len();
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let end = char_indices.get(mid).copied().unwrap_or(text.len());
        let cand = format!("{}{dots}", text[..end].trim_end());
        let w = measure_text_px_with_spacing(
            &cand,
            font_size,
            font_family,
            font_weight,
            is_italic,
            letter_spacing,
        );
        if w <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let end = char_indices.get(lo).copied().unwrap_or(text.len());
    format!("{}{dots}", text[..end].trim_end())
}

/// Bir HTML sayfasının `<body>` etiketine uygulanan arka plan rengini (`background-color` / `background`)
/// CSS kurallarından, satır içi `style="..."` veya `bgcolor="..."` özelliğinden çözer.
pub fn resolve_body_background(root: &DomNode, rules: &[CssRule]) -> Option<String> {
    resolve_body_background_for_viewport(root, rules, 860)
}

/// Verilen `viewport_width` değerine göre `@media` kurallarını da dikkate alarak
/// `<body>` arka plan rengini çözer.
pub fn resolve_body_background_for_viewport(
    root: &DomNode,
    rules: &[CssRule],
    viewport_width: u32,
) -> Option<String> {
    let root_vars = extract_root_css_vars(rules, viewport_width);
    let html_info = SiblingInfo {
        tag: "html".to_string(),
        id: None,
        classes: Vec::new(),
        attrs: Vec::new(),
        is_empty: false,
        child_pos: 1,
        sibling_count: 1,
        type_pos: 1,
        type_count: 1,
        children: Rc::new(Vec::new()),
    };
    let html_ancestors = vec![Rc::new(AncestorInfo {
        info: html_info.clone(),
        siblings: Rc::new(vec![html_info]),
        sibling_idx: 0,
    })];
    if let Some(body) = find_body_node(root) {
        let own = extract_own_attrs(body);
        let style = resolve_element_style(
            "body",
            own.id.as_deref(),
            &own.classes,
            &own.attrs,
            &html_ancestors,
            &own.inline_decls,
            rules,
            viewport_width,
            &root_vars,
        );
        if style.bg_color.is_some() {
            return style.bg_color;
        }
        if let Some(bgcolor) = body.get_attribute("bgcolor") {
            let trimmed = bgcolor.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    let style = resolve_element_style(
        "body",
        None,
        &[],
        &[],
        &html_ancestors,
        &[],
        rules,
        viewport_width,
        &root_vars,
    );
    style.bg_color
}

fn find_body_node(node: &DomNode) -> Option<&DomNode> {
    if let NodeType::Element(tag) = &node.node_type
        && tag == "body"
    {
        return Some(node);
    }
    for child in &node.children {
        if let Some(found) = find_body_node(child) {
            return Some(found);
        }
    }
    None
}

/// HTML ağacını (`DomNode`) ve CSS kurallarını (`CssRule`) birleştirerek
/// her kutunun ekranda duracağı `(x, y, width, height)` koordinatlarını hesaplar.
pub fn compute_layout(root: &DomNode, rules: &[CssRule], viewport_width: u32) -> Vec<LayoutBox> {
    compute_layout_with_images(root, rules, viewport_width, &HashMap::new())
}

/// İndirilmiş görsellerin gerçek piksel boyutlarını (`image_sizes`) da dikkate alarak
/// yerleşim hesaplar; böylece `width`/`height` yazılmamış `<img>` etiketleri doğal oranını korur!
pub fn compute_layout_with_images(
    root: &DomNode,
    rules: &[CssRule],
    viewport_width: u32,
    image_sizes: &HashMap<String, (u32, u32)>,
) -> Vec<LayoutBox> {
    compute_layout_with_images_and_scrolls(root, rules, viewport_width, image_sizes, &HashMap::new())
}

/// Görsel boyutlarına ek olarak `overflow: auto | scroll` iç kapsayıcıların kaydırma ofsetlerini
/// (`scroll_offsets`) uygulayarak yerleşim hesaplar.
pub fn compute_layout_with_images_and_scrolls(
    root: &DomNode,
    rules: &[CssRule],
    viewport_width: u32,
    image_sizes: &HashMap<String, (u32, u32)>,
    scroll_offsets: &HashMap<String, i32>,
) -> Vec<LayoutBox> {
    compute_layout_full(root, rules, viewport_width, image_sizes, scroll_offsets).0
}

/// Yerleşim kutularıyla birlikte sayfadaki tüm `#id`, `<a name="...">` ve `data-anka-ref`
/// hedeflerinin son dikey (`y`) konumlarını döndürür (`#fragment` atlama ve `scrollIntoView` için).
pub fn compute_layout_full(
    root: &DomNode,
    rules: &[CssRule],
    viewport_width: u32,
    image_sizes: &HashMap<String, (u32, u32)>,
    scroll_offsets: &HashMap<String, i32>,
) -> (Vec<LayoutBox>, Vec<(String, u32)>) {
    let mut boxes = Vec::new();
    let mut current_y: u32 = 16;
    let base_x: u32 = 16;
    let avail_width = viewport_width.saturating_sub(32).max(120);
    let mut inline_x: u32 = base_x;
    let mut last_inline_height: u32 = 0;

    let root_vars = extract_root_css_vars(rules, viewport_width);
    let sheet = CompiledStyleSheet::compile(rules, viewport_width);
    let root_tree = if sheet.has_has {
        build_element_list_siblings_ex(&[root], true)
    } else {
        Rc::new(Vec::new())
    };
    let global_sel = sheet.resolve_pseudo_element_style(
        "html",
        None,
        &[],
        &[],
        SiblingPos::default(),
        &[],
        0,
        &[],
        viewport_width,
        &root_vars,
        PseudoElement::Selection,
    );
    let anchor_spans = Rc::new(RefCell::new(Vec::<AnchorSpan>::new()));
    let initial_ctx = NodeContext {
        tag: "body".to_string(),
        viewport_width,
        inherited_css_vars: root_vars,
        inherited_selection_bg: global_sel.as_ref().and_then(|s| s.bg_color.clone()),
        inherited_selection_color: global_sel
            .as_ref()
            .filter(|s| s.color != "black")
            .map(|s| s.color.clone()),
        parent_siblings: root_tree,
        current_elem_idx: 0,
        scroll_offsets: Rc::new(scroll_offsets.clone()),
        anchor_spans: Some(Rc::clone(&anchor_spans)),
        ..Default::default()
    };

    layout_node(
        root,
        &initial_ctx,
        &sheet,
        image_sizes,
        base_x,
        avail_width,
        &mut current_y,
        &mut inline_x,
        &mut last_inline_height,
        &mut boxes,
    );

    let mut anchors: Vec<(String, u32)> = Vec::new();
    let mut seen = HashMap::<String, usize>::new();
    for span in anchor_spans.borrow().iter() {
        let s = span.start.min(boxes.len());
        let e = span.end.min(boxes.len());
        let resolved_y = if s < e {
            boxes[s..e]
                .iter()
                .filter(|b| !b.hidden_by_visibility)
                .map(|b| b.y)
                .min()
                .unwrap_or(span.fallback_y)
        } else {
            span.fallback_y
        };
        if let std::collections::hash_map::Entry::Vacant(v) = seen.entry(span.key.clone()) {
            v.insert(anchors.len());
            anchors.push((span.key.clone(), resolved_y));
        }
    }

    boxes.retain(|b| !b.hidden_by_visibility);
    (boxes, anchors)
}

fn find_option_info(node: &DomNode, selected_only: bool) -> Option<(String, String)> {
    if let NodeType::Element(tag) = &node.node_type
        && tag == "option"
    {
        let text = node.get_text().trim().to_string();
        if !text.is_empty() && (!selected_only || node.get_attribute("selected").is_some()) {
            let val = node
                .get_attribute("value")
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| text.clone());
            return Some((text, val));
        }
        return None;
    }
    for child in &node.children {
        if let Some(found) = find_option_info(child, selected_only) {
            return Some(found);
        }
    }
    None
}

fn aspect_height_for_width(w: u32, aspect_ratio_milli: Option<u32>) -> Option<u32> {
    let ratio = aspect_ratio_milli?;
    if ratio == 0 || w == 0 {
        return None;
    }
    Some(((w as f64 * 1000.0) / ratio as f64).round().clamp(16.0, 2000.0) as u32)
}

#[allow(clippy::too_many_arguments)]
fn emit_pseudo_element_box(
    pseudo_style: &ResolvedStyle,
    parent_ctx: &NodeContext,
    base_x: u32,
    avail_width: u32,
    current_y: &mut u32,
    inline_x: &mut u32,
    last_inline_height: &mut u32,
    boxes: &mut Vec<LayoutBox>,
) {
    let Some(raw_content) = &pseudo_style.content else {
        return;
    };
    let ls = pseudo_style
        .letter_spacing
        .or(parent_ctx.inherited_letter_spacing)
        .unwrap_or(0);
    let tt = pseudo_style
        .text_transform
        .or(parent_ctx.inherited_text_transform)
        .unwrap_or(0);
    let rendered = apply_text_transform(raw_content, tt);
    let weight = pseudo_style
        .font_weight
        .or(parent_ctx.inherited_font_weight)
        .unwrap_or(if pseudo_style.font_bold.unwrap_or(false) { 700 } else { 400 });
    let is_italic = pseudo_style
        .font_italic
        .or(parent_ctx.inherited_italic)
        .unwrap_or(false);
    let color = if pseudo_style.color == "black" {
        parent_ctx
            .inherited_color
            .clone()
            .unwrap_or_else(|| "black".to_string())
    } else {
        pseudo_style.color.clone()
    };
    let fam = pseudo_style
        .font_family
        .clone()
        .or_else(|| parent_ctx.inherited_font_family.clone());
    let pad_l = pseudo_style.padding_left;
    let pad_r = pseudo_style.padding_right;
    let pad_t = pseudo_style.padding_top;
    let pad_b = pseudo_style.padding_bottom;
    let pad = pseudo_style.padding;
    let line_h = pseudo_style
        .line_height
        .map_or(pseudo_style.font_size + 10, |lh| lh.resolve(pseudo_style.font_size))
        + pad_t
        + pad_b;
    let text_w = measure_text_px_with_spacing(
        &rendered,
        pseudo_style.font_size,
        fam.as_deref(),
        weight,
        is_italic,
        ls,
    );
    let box_w = pseudo_style
        .width
        .map(|s| s.resolve(avail_width))
        .unwrap_or_else(|| {
            if rendered.is_empty() {
                (pad_l + pad_r).max(6)
            } else {
                text_w + pad_l + pad_r + 8
            }
        })
        .clamp(6, avail_width.max(6));
    let box_h = pseudo_style
        .height
        .map(|s| s.resolve(line_h))
        .unwrap_or(line_h)
        .max(6);

    if pseudo_style.display == "block" {
        if *inline_x > base_x {
            *current_y += (*last_inline_height).max(line_h) + 8;
            *inline_x = base_x;
            *last_inline_height = 0;
        }
        boxes.push(LayoutBox {
            tag: "pseudo".to_string(),
            text: rendered,
            x: base_x,
            y: *current_y,
            width: box_w.max(avail_width.min(box_w)),
            height: box_h,
            color,
            bg_color: pseudo_style.bg_color.clone(),
            border_color: pseudo_style.border_color.clone(),
            border_sides: pseudo_style.border_sides,
            border_radius: pseudo_style.border_radius,
            font_size: pseudo_style.font_size,
            padding: pad,
            text_align: pseudo_style.text_align.clone(),
            is_bold: weight >= 600,
            font_weight: weight,
            is_italic,
            font_family: fam,
            letter_spacing: ls,
            z_index: pseudo_style.z_index.max(parent_ctx.inherited_z_index),
            opacity_pct: pseudo_style
                .opacity_pct
                .or(parent_ctx.inherited_opacity_pct)
                .unwrap_or(100),
            hidden_by_visibility: parent_ctx.visibility_hidden,
            ..Default::default()
        });
        *current_y += box_h + pseudo_style.margin_bottom.max(6);
        return;
    }

    if *inline_x + box_w > base_x + avail_width && *inline_x > base_x {
        *current_y += (*last_inline_height).max(box_h) + 6;
        *inline_x = base_x;
        *last_inline_height = 0;
    }
    boxes.push(LayoutBox {
        tag: "pseudo".to_string(),
        text: rendered,
        x: *inline_x,
        y: *current_y,
        width: box_w,
        height: box_h,
        color,
        bg_color: pseudo_style.bg_color.clone(),
        border_color: pseudo_style.border_color.clone(),
        border_sides: pseudo_style.border_sides,
        border_radius: resolve_border_radius(pseudo_style, box_w, box_h),
        font_size: pseudo_style.font_size,
        padding: pad,
        text_align: pseudo_style.text_align.clone(),
        href: parent_ctx.href.clone(),
        onclick: parent_ctx.onclick.clone(),
        is_bold: weight >= 600,
        font_weight: weight,
        is_italic,
        font_family: fam,
        letter_spacing: ls,
        z_index: pseudo_style.z_index.max(parent_ctx.inherited_z_index),
        opacity_pct: pseudo_style
            .opacity_pct
            .or(parent_ctx.inherited_opacity_pct)
            .unwrap_or(100),
        hidden_by_visibility: parent_ctx.visibility_hidden,
        ..Default::default()
    });
    *inline_x += box_w + 4;
    *last_inline_height = (*last_inline_height).max(box_h);
}

fn assign_child_sibling_ctx(
    ctx: &mut NodeContext,
    siblings: &Rc<Vec<SiblingInfo>>,
    elem_idx: usize,
) {
    if let Some(info) = siblings.get(elem_idx) {
        ctx.current_child_pos = info.child_pos;
        ctx.current_sibling_count = info.sibling_count;
        ctx.current_type_pos = info.type_pos;
        ctx.current_type_count = info.type_count;
        ctx.parent_siblings = Rc::clone(siblings);
        ctx.current_elem_idx = elem_idx;
    }
}

#[allow(clippy::too_many_arguments)]
fn layout_node(
    node: &DomNode,
    ctx: &NodeContext,
    sheet: &CompiledStyleSheet<'_>,
    image_sizes: &HashMap<String, (u32, u32)>,
    base_x: u32,
    avail_width: u32,
    current_y: &mut u32,
    inline_x: &mut u32,
    last_inline_height: &mut u32,
    boxes: &mut Vec<LayoutBox>,
) {
    let start_idx = boxes.len();
    let start_y = *current_y;
    layout_node_inner(
        node,
        ctx,
        sheet,
        image_sizes,
        base_x,
        avail_width,
        current_y,
        inline_x,
        last_inline_height,
        boxes,
    );
    if let Some(spans) = &ctx.anchor_spans
        && let NodeType::Element(tag) = &node.node_type
        && !matches!(
            tag.as_str(),
            "head" | "style" | "script" | "title" | "noscript" | "template" | "datalist" | "option"
        )
        && node.get_attribute("hidden").is_none()
    {
        let end_idx = boxes.len();
        let has_id = node
            .get_attribute("id")
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let has_name = (tag == "a")
            .then(|| {
                node.get_attribute("name")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .flatten();
        let has_ref = node
            .get_attribute("data-anka-ref")
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if has_id.is_some() || has_name.is_some() || has_ref.is_some() {
            let mut list = spans.borrow_mut();
            for key in [has_id, has_name, has_ref].into_iter().flatten() {
                list.push(AnchorSpan {
                    key: key.to_string(),
                    start: start_idx,
                    end: end_idx,
                    fallback_y: start_y,
                });
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn layout_node_inner(
    node: &DomNode,
    ctx: &NodeContext,
    sheet: &CompiledStyleSheet<'_>,
    image_sizes: &HashMap<String, (u32, u32)>,
    base_x: u32,
    avail_width: u32,
    current_y: &mut u32,
    inline_x: &mut u32,
    last_inline_height: &mut u32,
    boxes: &mut Vec<LayoutBox>,
) {
    match &node.node_type {
        NodeType::Element(tag_name) => {
            if matches!(
                tag_name.as_str(),
                "head" | "style" | "script" | "title" | "noscript" | "template" | "datalist" | "option"
            ) {
                return;
            }
            if node.get_attribute("hidden").is_some() {
                return;
            }

            // `<select>` açılır kutusu: Yüzlerce `<option>`'ı sayfaya dökmek yerine tek satırlık seçim kutusu çiz!
            if tag_name == "select" {
                let (raw_label, opt_val) = find_option_info(node, true)
                    .or_else(|| find_option_info(node, false))
                    .unwrap_or_else(|| ("Sec".to_string(), String::new()));
                let short: String = raw_label.chars().take(16).collect();
                let label = format!("{short} ▾");
                let box_h = 30u32;
                let box_w = ((label.chars().count() as u32) * 9 + 22).clamp(68, 190);
                let select_name = node
                    .get_attribute("name")
                    .map(|n| n.trim().to_string())
                    .filter(|n| !n.is_empty());

                if *inline_x + box_w > base_x + avail_width && *inline_x > base_x {
                    *current_y += (*last_inline_height).max(box_h) + 10;
                    *inline_x = base_x;
                }

                boxes.push(LayoutBox {
                    tag: "select".to_string(),
                    text: label,
                    x: *inline_x,
                    y: *current_y,
                    width: box_w,
                    height: box_h,
                    color: "#0f172a".to_string(),
                    bg_color: Some("#f8fafc".to_string()),
                    border_color: Some("#94a3b8".to_string()),
                    font_size: 14,
                    padding: 4,
                    text_align: "left".to_string(),
                    href: None,
                    image_src: None,
                    onclick: node
                        .get_attribute("onclick")
                        .or_else(|| node.get_attribute("onchange"))
                        .map(str::to_string),
                    input_name: select_name,
                    form_action: ctx.form_action.clone(),
                    is_submit: false,
                    is_password: false,
                    is_post_form: ctx.form_method_post,
                    is_multiline: false,
                    is_checked: false,
                    control_value: Some(opt_val),
                    border_radius: 4,
                    has_shadow: false,
                    shadow_layers: 0,
                    is_bold: false,
                    font_weight: 400,
                    is_italic: false,
                    z_index: ctx.inherited_z_index,
                    opacity_pct: ctx.inherited_opacity_pct.unwrap_or(100),
                    font_family: None,
                    hover_color: None,
                    hover_bg_color: None,
                    focus_border_color: None,
                    focus_bg_color: None,
                    is_fixed: false,
                    sticky_top: None,
                    has_oninput: false,
                    text_decoration: 0,
                    border_sides: 15,
                    has_onkey: false,
                    has_onsubmit: ctx.form_has_onsubmit,
                    hidden_by_visibility: ctx.visibility_hidden,
                    ..Default::default()
                });

                *inline_x += box_w + 10;
                *last_inline_height = (*last_inline_height).max(box_h);
                return;
            }

            // `<br>` etiketi: Açık satırı kapatıp bir alt satıra geç!
            if tag_name == "br" {
                if *inline_x > base_x {
                    *current_y += *last_inline_height + 6;
                    *inline_x = base_x;
                    *last_inline_height = 0;
                } else {
                    *current_y += 16;
                }
                return;
            }

            // `<hr>` etiketi: Boydan boya yatay ayırıcı çizgi kutusu!
            if tag_name == "hr" {
                if *inline_x > base_x {
                    *current_y += *last_inline_height + 12;
                    *inline_x = base_x;
                    *last_inline_height = 0;
                }
                boxes.push(LayoutBox {
                    tag: "hr".to_string(),
                    text: String::new(),
                    x: base_x,
                    y: *current_y + 4,
                    width: avail_width,
                    height: 2,
                    color: "#cbd5e1".to_string(),
                    bg_color: Some("#cbd5e1".to_string()),
                    border_color: None,
                    font_size: 4,
                    padding: 0,
                    text_align: "left".to_string(),
                    href: None,
                    image_src: None,
                    onclick: None,
                    input_name: None,
                    form_action: None,
                    is_submit: false,
                    is_password: false,
                    is_post_form: false,
                    is_multiline: false,
                    is_checked: false,
                    control_value: None,
                    border_radius: 0,
                    has_shadow: false,
                    shadow_layers: 0,
                    is_bold: false,
                    font_weight: 400,
                    is_italic: false,
                    z_index: ctx.inherited_z_index,
                    opacity_pct: ctx.inherited_opacity_pct.unwrap_or(100),
                    font_family: None,
                    hover_color: None,
                    hover_bg_color: None,
                    focus_border_color: None,
                    focus_bg_color: None,
                    is_fixed: false,
                    sticky_top: None,
                    has_oninput: false,
                    text_decoration: 0,
                    border_sides: 0,
                    has_onkey: false,
                    has_onsubmit: false,
                    hidden_by_visibility: ctx.visibility_hidden,
                    ..Default::default()
                });
                *current_y += 18;
                return;
            }

            // `<svg>` satır içi vektör grafiği (<rect>, <circle>, <line>):
            if tag_name == "svg" {
                let (svg_w, svg_h, svg_spec) = build_svg_spec(node, avail_width);
                if *inline_x + svg_w > base_x + avail_width && *inline_x > base_x {
                    *current_y += (*last_inline_height).max(svg_h) + 10;
                    *inline_x = base_x;
                    *last_inline_height = 0;
                }
                boxes.push(LayoutBox {
                    tag: "svg".to_string(),
                    text: node
                        .get_attribute("aria-label")
                        .map(|l| format!("[SVG: {l}]"))
                        .unwrap_or_else(|| "[SVG]".to_string()),
                    x: *inline_x,
                    y: *current_y,
                    width: svg_w,
                    height: svg_h,
                    color: "#0f172a".to_string(),
                    bg_color: None,
                    border_color: None,
                    font_size: 12,
                    padding: 0,
                    text_align: "left".to_string(),
                    href: ctx.href.clone(),
                    image_src: Some(svg_spec),
                    onclick: ctx.onclick.clone(),
                    input_name: None,
                    form_action: None,
                    is_submit: false,
                    is_password: false,
                    is_post_form: false,
                    is_multiline: false,
                    is_checked: false,
                    control_value: None,
                    border_radius: 0,
                    has_shadow: false,
                    shadow_layers: 0,
                    is_bold: false,
                    font_weight: 400,
                    is_italic: false,
                    z_index: ctx.inherited_z_index,
                    opacity_pct: ctx.inherited_opacity_pct.unwrap_or(100),
                    font_family: None,
                    hover_color: None,
                    hover_bg_color: None,
                    focus_border_color: None,
                    focus_bg_color: None,
                    is_fixed: false,
                    sticky_top: None,
                    has_oninput: false,
                    text_decoration: 0,
                    border_sides: 0,
                    has_onkey: false,
                    has_onsubmit: false,
                    hidden_by_visibility: ctx.visibility_hidden,
                    ..Default::default()
                });
                *inline_x += svg_w + 10;
                *last_inline_height = (*last_inline_height).max(svg_h);
                return;
            }

            // `<progress value="0.65" max="1.0">` yerleşik ilerleme çubuğu:
            if tag_name == "progress" {
                let p_own = extract_own_attrs(node);
                let p_style = sheet.resolve_element_style_pos(
                    tag_name,
                    p_own.id.as_deref(),
                    &p_own.classes,
                    &p_own.attrs,
                    ctx.sibling_pos(),
                    &ctx.parent_siblings,
                    ctx.current_elem_idx,
                    &ctx.ancestors,
                    &p_own.inline_decls,
                    ctx.viewport_width,
                    &ctx.inherited_css_vars,
                );
                if p_style.display == "none" {
                    return;
                }
                let p_hidden = resolve_visibility_hidden(&p_style, ctx.visibility_hidden);
                let max_val = node
                    .get_attribute("max")
                    .and_then(|s| s.trim().parse::<f64>().ok())
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .unwrap_or(1.0);
                let pct: u8 = if let Some(raw_v) = node.get_attribute("value") {
                    if let Ok(v) = raw_v.trim().parse::<f64>()
                        && v.is_finite()
                    {
                        ((v / max_val) * 100.0).round().clamp(0.0, 100.0) as u8
                    } else {
                        0
                    }
                } else {
                    35
                };
                let bar_w = p_style
                    .width
                    .map(|s| s.resolve(avail_width))
                    .unwrap_or(180)
                    .clamp(48, avail_width.max(48));
                let bar_h = p_style
                    .height
                    .map(|s| s.resolve(240))
                    .unwrap_or(16)
                    .clamp(8, 48);
                if *inline_x + bar_w > base_x + avail_width && *inline_x > base_x {
                    *current_y += (*last_inline_height).max(bar_h) + 10;
                    *inline_x = base_x;
                    *last_inline_height = 0;
                }
                let bar_color = if p_style.color == "black" {
                    "#2563eb".to_string()
                } else {
                    p_style.color.clone()
                };
                let track_bg = p_style
                    .bg_color
                    .clone()
                    .unwrap_or_else(|| "#e2e8f0".to_string());
                let track_border = p_style
                    .border_color
                    .clone()
                    .unwrap_or_else(|| "#cbd5e1".to_string());
                let p_idx = boxes.len();
                boxes.push(LayoutBox {
                    tag: "progress".to_string(),
                    text: format!("{pct}%"),
                    x: *inline_x,
                    y: *current_y + 2,
                    width: bar_w,
                    height: bar_h,
                    color: bar_color,
                    bg_color: Some(track_bg),
                    border_color: Some(track_border),
                    font_size: 11,
                    padding: 0,
                    text_align: "center".to_string(),
                    border_radius: p_style.border_radius.max(8),
                    z_index: ctx.inherited_z_index,
                    opacity_pct: ctx.inherited_opacity_pct.unwrap_or(100),
                    border_sides: 15,
                    hidden_by_visibility: p_hidden,
                    progress_pct: Some(pct),
                    ..Default::default()
                });
                apply_transform_to_boxes(&mut boxes[p_idx..], &p_style);
                *inline_x += bar_w + 10;
                *last_inline_height = (*last_inline_height).max(bar_h + 4);
                return;
            }

            // `<canvas width="300" height="150">` HTML5 2D tuval kutusu:
            if tag_name == "canvas" {
                let cv_own = extract_own_attrs(node);
                let cv_style = sheet.resolve_element_style_pos(
                    tag_name,
                    cv_own.id.as_deref(),
                    &cv_own.classes,
                    &cv_own.attrs,
                    ctx.sibling_pos(),
                    &ctx.parent_siblings,
                    ctx.current_elem_idx,
                    &ctx.ancestors,
                    &cv_own.inline_decls,
                    ctx.viewport_width,
                    &ctx.inherited_css_vars,
                );
                if cv_style.display == "none" {
                    return;
                }
                let cv_hidden = resolve_visibility_hidden(&cv_style, ctx.visibility_hidden);

                let max_cv_w = avail_width.max(16);
                let attr_w = node
                    .get_attribute("width")
                    .and_then(|w| w.trim_end_matches("px").trim().parse::<u32>().ok());
                let attr_h = node
                    .get_attribute("height")
                    .and_then(|h| h.trim_end_matches("px").trim().parse::<u32>().ok());
                let css_w = cv_style.width.map(|s| s.resolve(max_cv_w));
                let css_h = cv_style.height.map(|s| s.resolve(1080));
                let cv_w = css_w.or(attr_w).unwrap_or(300).clamp(1, max_cv_w);
                let cv_h = css_h.or(attr_h).unwrap_or(150).clamp(1, 1080);

                let is_block_canvas = cv_style.display == "block" || cv_style.display == "flex";
                let draw_x = if is_block_canvas {
                    if *inline_x > base_x {
                        *current_y += *last_inline_height + 10;
                        *inline_x = base_x;
                        *last_inline_height = 0;
                    }
                    base_x
                } else {
                    if *inline_x + cv_w > base_x + avail_width && *inline_x > base_x {
                        *current_y += (*last_inline_height).max(cv_h) + 10;
                        *inline_x = base_x;
                        *last_inline_height = 0;
                    }
                    *inline_x
                };

                let canvas_id = node
                    .get_attribute("data-anka-canvas")
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let label = node
                    .get_attribute("aria-label")
                    .filter(|s| !s.trim().is_empty())
                    .map(|l| format!("[Canvas: {}]", l.trim()))
                    .unwrap_or_else(|| "[Canvas]".to_string());
                let has_border = cv_style.border_color.is_some();

                let cv_idx = boxes.len();
                boxes.push(LayoutBox {
                    tag: "canvas".to_string(),
                    text: label,
                    x: draw_x,
                    y: *current_y,
                    width: cv_w,
                    height: cv_h,
                    color: cv_style.color.clone(),
                    bg_color: cv_style.bg_color.clone(),
                    border_color: cv_style.border_color.clone(),
                    font_size: 13,
                    padding: 0,
                    text_align: "left".to_string(),
                    href: ctx.href.clone(),
                    image_src: canvas_id.map(|cid| format!("canvas://{cid}")),
                    onclick: ctx.onclick.clone(),
                    border_radius: resolve_border_radius(&cv_style, cv_w, cv_h),
                    z_index: ctx.inherited_z_index,
                    opacity_pct: ctx.inherited_opacity_pct.unwrap_or(100),
                    border_sides: if has_border { 15 } else { 0 },
                    has_onsubmit: ctx.form_has_onsubmit,
                    object_fit: cv_style.object_fit,
                    hidden_by_visibility: cv_hidden,
                    ..Default::default()
                });
                apply_transform_to_boxes(&mut boxes[cv_idx..], &cv_style);

                if is_block_canvas {
                    *current_y += cv_h + 12;
                    *inline_x = base_x;
                    *last_inline_height = 0;
                } else {
                    *inline_x += cv_w + 10;
                    *last_inline_height = (*last_inline_height).max(cv_h);
                }
                return;
            }

            // `<audio controls>` / `<video controls>` HTML5 medya oynatıcı kontrol iskeleti:
            if tag_name == "audio" || tag_name == "video" {
                let is_video = tag_name == "video";
                let has_controls = node.get_attribute("controls").is_some();
                if !is_video && !has_controls {
                    return;
                }
                let md_own = extract_own_attrs(node);
                let md_style = sheet.resolve_element_style_pos(
                    tag_name,
                    md_own.id.as_deref(),
                    &md_own.classes,
                    &md_own.attrs,
                    ctx.sibling_pos(),
                    &ctx.parent_siblings,
                    ctx.current_elem_idx,
                    &ctx.ancestors,
                    &md_own.inline_decls,
                    ctx.viewport_width,
                    &ctx.inherited_css_vars,
                );
                if md_style.display == "none" {
                    return;
                }
                let md_hidden = resolve_visibility_hidden(&md_style, ctx.visibility_hidden);

                let max_md_w = avail_width.max(120);
                let attr_w = node
                    .get_attribute("width")
                    .and_then(|w| w.trim_end_matches("px").trim().parse::<u32>().ok());
                let attr_h = node
                    .get_attribute("height")
                    .and_then(|h| h.trim_end_matches("px").trim().parse::<u32>().ok());
                let css_w = md_style.width.map(|s| s.resolve(max_md_w));
                let css_h = md_style.height.map(|s| s.resolve(1080));
                let md_w = css_w.or(attr_w).unwrap_or(300).clamp(160, max_md_w);
                let def_h = if is_video {
                    aspect_height_for_width(md_w, md_style.aspect_ratio_milli).unwrap_or(160)
                } else {
                    42
                };
                let md_h = css_h.or(attr_h).unwrap_or(def_h).clamp(36, 1080);

                let is_block_media = is_video || md_style.display == "block" || md_style.display == "flex";
                let draw_x = if is_block_media {
                    if *inline_x > base_x {
                        *current_y += *last_inline_height + 10;
                        *inline_x = base_x;
                        *last_inline_height = 0;
                    }
                    base_x
                } else {
                    if *inline_x + md_w > base_x + avail_width && *inline_x > base_x {
                        *current_y += (*last_inline_height).max(md_h) + 10;
                        *inline_x = base_x;
                        *last_inline_height = 0;
                    }
                    *inline_x
                };

                let media_src = node
                    .get_attribute("src")
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        node.children.iter().find_map(|ch| {
                            if let NodeType::Element(t) = &ch.node_type
                                && t == "source"
                            {
                                ch.get_attribute("src")
                                    .map(|s| s.trim().to_string())
                                    .filter(|s| !s.is_empty())
                            } else {
                                None
                            }
                        })
                    });
                let poster_src = if is_video {
                    node.get_attribute("poster")
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                } else {
                    None
                };

                let playing = node
                    .get_attribute("data-anka-media-playing")
                    .is_some_and(|v| v == "1" || v == "true");
                let muted = node.get_attribute("muted").is_some()
                    || node
                        .get_attribute("data-anka-media-muted")
                        .is_some_and(|v| v == "1" || v == "true");
                let dur_ms = node
                    .get_attribute("data-anka-media-dur")
                    .and_then(|s| s.trim().parse::<u32>().ok())
                    .unwrap_or(0);
                let cur_ms = node
                    .get_attribute("data-anka-media-cur")
                    .and_then(|s| s.trim().parse::<u32>().ok())
                    .unwrap_or(0)
                    .min(if dur_ms > 0 { dur_ms } else { u32::MAX });
                let pct = if dur_ms > 0 {
                    ((cur_ms as u64 * 100) / dur_ms as u64).min(100) as u8
                } else {
                    0
                };

                let fmt_time = |ms: u32| -> String {
                    let s = ms / 1000;
                    format!("{}:{:02}", s / 60, s % 60)
                };
                let play_icon = if playing { "⏸" } else { "▶" };
                let vol_icon = if muted { "🔇" } else { "🔊" };
                let label = format!(
                    "{play_icon} {} / {} {vol_icon}",
                    fmt_time(cur_ms),
                    fmt_time(dur_ms)
                );

                let media_ref = node
                    .get_attribute("id")
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        node.get_attribute("data-anka-ref")
                            .map(|s| format!("created:{}", s.trim()))
                    })
                    .or_else(|| {
                        node.get_attribute("data-anka-media")
                            .map(|s| format!("media:{}", s.trim()))
                    });

                let md_idx = boxes.len();
                boxes.push(LayoutBox {
                    tag: tag_name.clone(),
                    text: label,
                    x: draw_x,
                    y: *current_y,
                    width: md_w,
                    height: md_h,
                    color: if md_style.color == "black" {
                        "#f8fafc".to_string()
                    } else {
                        md_style.color.clone()
                    },
                    bg_color: md_style
                        .bg_color
                        .clone()
                        .or_else(|| Some("#0f172a".to_string())),
                    border_color: md_style
                        .border_color
                        .clone()
                        .or_else(|| Some("#334155".to_string())),
                    font_size: 13,
                    padding: 6,
                    text_align: "left".to_string(),
                    image_src: poster_src,
                    onclick: ctx.onclick.clone(),
                    control_value: media_ref,
                    border_radius: md_style.border_radius.max(8),
                    z_index: ctx.inherited_z_index,
                    opacity_pct: ctx.inherited_opacity_pct.unwrap_or(100),
                    border_sides: 15,
                    progress_pct: Some(pct),
                    media_kind: if is_video { 2 } else { 1 },
                    media_playing: playing,
                    media_muted: muted,
                    media_duration_ms: dur_ms,
                    media_current_ms: cur_ms,
                    media_src,
                    hidden_by_visibility: md_hidden,
                    ..Default::default()
                });
                apply_transform_to_boxes(&mut boxes[md_idx..], &md_style);

                if is_block_media {
                    *current_y += md_h + 12;
                    *inline_x = base_x;
                    *last_inline_height = 0;
                } else {
                    *inline_x += md_w + 10;
                    *last_inline_height = (*last_inline_height).max(md_h);
                }
                return;
            }

            // `<img src="..." alt="..." width="..." height="...">` etiketi:
            if tag_name == "img" {
                let img_own = extract_own_attrs(node);
                let img_style = sheet.resolve_element_style_pos(
                    tag_name,
                    img_own.id.as_deref(),
                    &img_own.classes,
                    &img_own.attrs,
                    ctx.sibling_pos(),
                    &ctx.parent_siblings,
                    ctx.current_elem_idx,
                    &ctx.ancestors,
                    &img_own.inline_decls,
                    ctx.viewport_width,
                    &ctx.inherited_css_vars,
                );
                if img_style.display == "none" {
                    return;
                }
                let img_hidden = resolve_visibility_hidden(&img_style, ctx.visibility_hidden);

                if *inline_x > base_x {
                    *current_y += *last_inline_height + 12;
                    *inline_x = base_x;
                    *last_inline_height = 0;
                }

                let src = node.get_attribute("src").unwrap_or("").trim().to_string();
                let alt = node.get_attribute("alt").unwrap_or("").trim();

                let max_img_w = avail_width.max(80);
                let attr_w = node
                    .get_attribute("width")
                    .and_then(|w| w.trim_end_matches("px").trim().parse::<u32>().ok());
                let attr_h = node
                    .get_attribute("height")
                    .and_then(|h| h.trim_end_matches("px").trim().parse::<u32>().ok());
                let css_w = img_style.width.map(|s| s.resolve(max_img_w));
                let css_h = img_style.height.map(|s| s.resolve(480));
                let req_w = css_w.or(attr_w);
                let req_h = css_h.or(attr_h);

                let (img_w, img_h) = match (req_w, req_h, image_sizes.get(&src)) {
                    (Some(w), Some(h), _) => (w.clamp(16, max_img_w), h.clamp(16, 480)),
                    (Some(w), None, _) if img_style.aspect_ratio_milli.is_some() => {
                        let cw = w.clamp(16, max_img_w);
                        let ch = aspect_height_for_width(cw, img_style.aspect_ratio_milli)
                            .unwrap_or(140)
                            .clamp(16, 480);
                        (cw, ch)
                    }
                    (None, Some(h), _) if img_style.aspect_ratio_milli.is_some() => {
                        let ch = h.clamp(16, 480);
                        let ratio = img_style.aspect_ratio_milli.unwrap_or(1000);
                        let cw = ((ch as f64 * ratio as f64) / 1000.0)
                            .round()
                            .clamp(16.0, max_img_w as f64) as u32;
                        (cw, ch)
                    }
                    (None, None, None) if img_style.aspect_ratio_milli.is_some() => {
                        let cw = 280.clamp(16, max_img_w);
                        let ch = aspect_height_for_width(cw, img_style.aspect_ratio_milli)
                            .unwrap_or(140)
                            .clamp(16, 480);
                        (cw, ch)
                    }
                    (Some(w), None, Some(&(nat_w, nat_h))) if nat_w > 0 => {
                        let cw = w.clamp(16, max_img_w);
                        let ch = ((nat_h as u64 * cw as u64) / nat_w as u64) as u32;
                        (cw, ch.clamp(16, 480))
                    }
                    (None, Some(h), Some(&(nat_w, nat_h))) if nat_h > 0 => {
                        let ch = h.clamp(16, 480);
                        let cw = ((nat_w as u64 * ch as u64) / nat_h as u64) as u32;
                        (cw.clamp(16, max_img_w), ch)
                    }
                    (None, None, Some(&(nat_w, nat_h))) if nat_w > 0 && nat_h > 0 => {
                        if nat_w > max_img_w {
                            let ch = ((nat_h as u64 * max_img_w as u64) / nat_w as u64) as u32;
                            (max_img_w, ch.clamp(16, 480))
                        } else {
                            (nat_w.clamp(16, max_img_w), nat_h.clamp(16, 480))
                        }
                    }
                    _ => (
                        req_w.unwrap_or(280).clamp(16, max_img_w),
                        req_h.unwrap_or(140).clamp(16, 480),
                    ),
                };

                let etiket_yazisi = if !alt.is_empty() {
                    format!("[Gorsel: {alt}]")
                } else if !src.is_empty() {
                    let dosya_adi = src.rsplit('/').next().unwrap_or(&src);
                    format!("[Gorsel: {dosya_adi}]")
                } else {
                    "[Gorsel]".to_string()
                };

                let img_idx = boxes.len();
                boxes.push(LayoutBox {
                    tag: "img".to_string(),
                    text: etiket_yazisi,
                    x: base_x,
                    y: *current_y,
                    width: img_w,
                    height: img_h,
                    color: "#475569".to_string(),
                    bg_color: Some("#f1f5f9".to_string()),
                    border_color: img_style
                        .border_color
                        .clone()
                        .or_else(|| Some("#94a3b8".to_string())),
                    font_size: 14,
                    padding: 0,
                    text_align: "left".to_string(),
                    href: ctx.href.clone(),
                    image_src: if src.is_empty() { None } else { Some(src) },
                    onclick: ctx.onclick.clone(),
                    border_radius: resolve_border_radius(&img_style, img_w, img_h),
                    z_index: ctx.inherited_z_index,
                    opacity_pct: ctx.inherited_opacity_pct.unwrap_or(100),
                    border_sides: 15,
                    has_onsubmit: ctx.form_has_onsubmit,
                    object_fit: img_style.object_fit,
                    hidden_by_visibility: img_hidden,
                    ..Default::default()
                });
                apply_transform_to_boxes(&mut boxes[img_idx..], &img_style);

                *current_y += img_h + 14;
                return;
            }

            // `<input type="text|search|submit" name="q" placeholder="..." value="...">` etiketi:
            if tag_name == "input" {
                let input_type = node
                    .get_attribute("type")
                    .unwrap_or("text")
                    .trim()
                    .to_lowercase();
                if input_type == "hidden" {
                    return;
                }

                if input_type == "checkbox" || input_type == "radio" {
                    let is_radio = input_type == "radio";
                    let is_checked = node.get_attribute("checked").is_some();
                    let val_attr = node
                        .get_attribute("value")
                        .map(|v| v.trim().to_string())
                        .filter(|v| !v.is_empty())
                        .unwrap_or_else(|| "on".to_string());
                    let cb_name = node
                        .get_attribute("name")
                        .map(|n| n.trim().to_string())
                        .filter(|n| !n.is_empty());
                    let box_size = 20u32;
                    if *inline_x + box_size > base_x + avail_width && *inline_x > base_x {
                        *current_y += (*last_inline_height).max(box_size) + 10;
                        *inline_x = base_x;
                    }
                    boxes.push(LayoutBox {
                        tag: input_type,
                        text: if is_checked {
                            if is_radio { "●".to_string() } else { "✓".to_string() }
                        } else {
                            String::new()
                        },
                        x: *inline_x,
                        y: *current_y + 4,
                        width: box_size,
                        height: box_size,
                        color: if is_checked { "#ffffff" } else { "#64748b" }.to_string(),
                        bg_color: Some(if is_checked { "#2563eb" } else { "#ffffff" }.to_string()),
                        border_color: Some(
                            if is_checked { "#1d4ed8" } else { "#94a3b8" }.to_string(),
                        ),
                        font_size: 13,
                        padding: 0,
                        text_align: "center".to_string(),
                        href: None,
                        image_src: None,
                        onclick: node
                            .get_attribute("onclick")
                            .or_else(|| node.get_attribute("onchange"))
                            .map(str::to_string),
                        input_name: cb_name,
                        form_action: ctx.form_action.clone(),
                        is_submit: false,
                        is_password: false,
                        is_post_form: ctx.form_method_post,
                        is_multiline: false,
                        is_checked,
                        control_value: Some(val_attr),
                        border_radius: if is_radio { 10 } else { 4 },
                        has_shadow: false,
                        shadow_layers: 0,
                        is_bold: true,
                        font_weight: 700,
                        is_italic: false,
                        z_index: ctx.inherited_z_index,
                        opacity_pct: ctx.inherited_opacity_pct.unwrap_or(100),
                        font_family: None,
                        hover_color: None,
                        hover_bg_color: None,
                        focus_border_color: None,
                        focus_bg_color: None,
                        is_fixed: false,
                        sticky_top: None,
                        has_oninput: false,
                        text_decoration: 0,
                        border_sides: 15,
                        has_onkey: false,
                        has_onsubmit: ctx.form_has_onsubmit,
                        hidden_by_visibility: ctx.visibility_hidden,
                        ..Default::default()
                    });
                    *inline_x += box_size + 8;
                    *last_inline_height = (*last_inline_height).max(box_size + 4);
                    return;
                }

                let is_submit = input_type == "submit" || input_type == "button";
                let is_password = input_type == "password";
                let value_attr = node.get_attribute("value").unwrap_or("").trim();
                let placeholder = node.get_attribute("placeholder").unwrap_or("").trim();
                let input_name = node
                    .get_attribute("name")
                    .map(|n| n.trim().to_string())
                    .filter(|n| !n.is_empty())
                    .or_else(|| Some("q".to_string()));
                let ctrl_own = extract_own_attrs(node);
                let ctrl_style = sheet.resolve_element_style_pos(
                    tag_name,
                    ctrl_own.id.as_deref(),
                    &ctrl_own.classes,
                    &ctrl_own.attrs,
                    ctx.sibling_pos(),
                    &ctx.parent_siblings,
                    ctx.current_elem_idx,
                    &ctx.ancestors,
                    &ctrl_own.inline_decls,
                    ctx.viewport_width,
                    &ctx.inherited_css_vars,
                );
                if ctrl_style.display == "none" {
                    return;
                }
                let ctrl_hidden = resolve_visibility_hidden(&ctrl_style, ctx.visibility_hidden);

                let display_text = if !value_attr.is_empty() {
                    value_attr.to_string()
                } else if is_submit {
                    "Gonder".to_string()
                } else if !placeholder.is_empty() {
                    placeholder.to_string()
                } else {
                    "Aramak icin tiklayip yazin...".to_string()
                };

                let box_h = 30u32;
                let max_ctrl_w = avail_width.max(48);
                let box_w = if is_submit {
                    ((display_text.chars().count() as u32) * 10 + 28)
                        .clamp(48, 220)
                        .min(max_ctrl_w)
                } else {
                    (avail_width.saturating_sub(110))
                        .clamp(avail_width.min(160), 380)
                        .min(max_ctrl_w)
                };

                if *inline_x + box_w > base_x + avail_width && *inline_x > base_x {
                    *current_y += (*last_inline_height).max(box_h) + 10;
                    *inline_x = base_x;
                }

                let shadow_layers = if is_submit {
                    ctrl_style.shadow_layers.max(1)
                } else {
                    ctrl_style.shadow_layers
                };
                let has_custom_ctrl_border = ctrl_style.border_color.is_some();
                let ctrl_border_sides = if has_custom_ctrl_border {
                    ctrl_style.border_sides
                } else {
                    15
                };
                let ctrl_has_onkey =
                    node.get_attribute("onkeydown").is_some() || node.get_attribute("onkeyup").is_some();
                boxes.push(LayoutBox {
                    tag: if is_submit {
                        "button".to_string()
                    } else {
                        "input".to_string()
                    },
                    text: display_text,
                    x: *inline_x,
                    y: *current_y,
                    width: box_w,
                    height: box_h,
                    color: if is_submit {
                        "#ffffff".to_string()
                    } else if value_attr.is_empty() {
                        "#64748b".to_string()
                    } else {
                        "#0f172a".to_string()
                    },
                    bg_color: ctrl_style.bg_color.or_else(|| {
                        Some(if is_submit {
                            "#2563eb".to_string()
                        } else {
                            "#ffffff".to_string()
                        })
                    }),
                    border_color: ctrl_style.border_color.or_else(|| {
                        Some(if is_submit {
                            "#1d4ed8".to_string()
                        } else {
                            "#94a3b8".to_string()
                        })
                    }),
                    font_size: 15,
                    padding: 4,
                    text_align: if is_submit {
                        "center".to_string()
                    } else {
                        "left".to_string()
                    },
                    href: None,
                    image_src: None,
                    onclick: node.get_attribute("onclick").map(str::to_string),
                    input_name: if is_submit { None } else { input_name },
                    form_action: ctx.form_action.clone(),
                    is_submit,
                    is_password,
                    is_post_form: ctx.form_method_post,
                    is_multiline: false,
                    is_checked: false,
                    control_value: if is_submit || value_attr.is_empty() {
                        None
                    } else {
                        Some(value_attr.to_string())
                    },
                    border_radius: ctrl_style.border_radius.max(5),
                    has_shadow: shadow_layers > 0,
                    shadow_layers,
                    shadow_dx: if shadow_layers > 0 { ctrl_style.shadow_dx } else { 0 },
                    shadow_dy: if shadow_layers > 0 { ctrl_style.shadow_dy } else { 0 },
                    shadow_blur: if shadow_layers > 0 { ctrl_style.shadow_blur } else { 0 },
                    shadow_alpha: if shadow_layers > 0 { ctrl_style.shadow_alpha } else { 0 },
                    shadow_color: if shadow_layers > 0 { ctrl_style.shadow_color } else { None },
                    is_bold: is_submit,
                    font_weight: if is_submit { 700 } else { ctrl_style.font_weight.unwrap_or(400) },
                    is_italic: false,
                    z_index: ctx.inherited_z_index,
                    opacity_pct: ctx.inherited_opacity_pct.unwrap_or(100),
                    font_family: None,
                    hover_color: ctrl_style.hover_color,
                    hover_bg_color: ctrl_style.hover_bg_color,
                    focus_border_color: ctrl_style.focus_border_color,
                    focus_bg_color: ctrl_style.focus_bg_color,
                    is_fixed: false,
                    sticky_top: None,
                    has_oninput: node.get_attribute("oninput").is_some(),
                    text_decoration: ctrl_style.text_decoration,
                    border_sides: ctrl_border_sides,
                    has_onkey: ctrl_has_onkey,
                    has_onsubmit: ctx.form_has_onsubmit,
                    hidden_by_visibility: ctrl_hidden,
                    ..Default::default()
                });

                *inline_x += box_w + 10;
                *last_inline_height = (*last_inline_height).max(box_h);
                return;
            }

            // Çok satırlı metin alanı (`<textarea name="..." rows="3" placeholder="...">`):
            if tag_name == "textarea" {
                if *inline_x > base_x {
                    *current_y += *last_inline_height + 10;
                    *inline_x = base_x;
                    *last_inline_height = 0;
                }

                let rows = node
                    .get_attribute("rows")
                    .and_then(|r| r.trim().parse::<u32>().ok())
                    .unwrap_or(3)
                    .clamp(2, 10);
                let inner_default: String = node
                    .children
                    .iter()
                    .filter_map(|c| match &c.node_type {
                        NodeType::Text(t) => Some(t.as_str()),
                        _ => None,
                    })
                    .collect();
                let placeholder = node.get_attribute("placeholder").unwrap_or("").trim();
                let input_name = node
                    .get_attribute("name")
                    .map(|n| n.trim().to_string())
                    .filter(|n| !n.is_empty())
                    .or_else(|| Some("mesaj".to_string()));
                let display_text = if !inner_default.trim().is_empty() {
                    inner_default.trim().to_string()
                } else if !placeholder.is_empty() {
                    placeholder.to_string()
                } else {
                    "Cok satirli metin yazmak icin tiklayin...".to_string()
                };

                let ctrl_own = extract_own_attrs(node);
                let ctrl_style = sheet.resolve_element_style_pos(
                    tag_name,
                    ctrl_own.id.as_deref(),
                    &ctrl_own.classes,
                    &ctrl_own.attrs,
                    ctx.sibling_pos(),
                    &ctx.parent_siblings,
                    ctx.current_elem_idx,
                    &ctx.ancestors,
                    &ctrl_own.inline_decls,
                    ctx.viewport_width,
                    &ctx.inherited_css_vars,
                );
                if ctrl_style.display == "none" {
                    return;
                }
                let ctrl_hidden = resolve_visibility_hidden(&ctrl_style, ctx.visibility_hidden);
                let box_h = rows * 20 + 14;
                let max_ta_w = avail_width.max(48);
                let box_w = (avail_width.saturating_sub(60))
                    .clamp(avail_width.min(200), 460)
                    .min(max_ta_w);

                let ta_border_sides = if ctrl_style.border_color.is_some() {
                    ctrl_style.border_sides
                } else {
                    15
                };
                let ta_has_onkey =
                    node.get_attribute("onkeydown").is_some() || node.get_attribute("onkeyup").is_some();
                boxes.push(LayoutBox {
                    tag: "textarea".to_string(),
                    text: display_text,
                    x: base_x,
                    y: *current_y,
                    width: box_w,
                    height: box_h,
                    color: "#64748b".to_string(),
                    bg_color: ctrl_style.bg_color.or_else(|| Some("#ffffff".to_string())),
                    border_color: ctrl_style
                        .border_color
                        .or_else(|| Some("#94a3b8".to_string())),
                    font_size: 15,
                    padding: 6,
                    text_align: "left".to_string(),
                    href: None,
                    image_src: None,
                    onclick: None,
                    input_name,
                    form_action: ctx.form_action.clone(),
                    is_submit: false,
                    is_password: false,
                    is_post_form: ctx.form_method_post,
                    is_multiline: true,
                    is_checked: false,
                    control_value: (!inner_default.is_empty()).then_some(inner_default),
                    border_radius: ctrl_style.border_radius.max(6),
                    has_shadow: ctrl_style.shadow_layers > 0,
                    shadow_layers: ctrl_style.shadow_layers,
                    shadow_dx: ctrl_style.shadow_dx,
                    shadow_dy: ctrl_style.shadow_dy,
                    shadow_blur: ctrl_style.shadow_blur,
                    shadow_alpha: ctrl_style.shadow_alpha,
                    shadow_color: ctrl_style.shadow_color,
                    is_bold: false,
                    font_weight: ctrl_style.font_weight.unwrap_or(400),
                    is_italic: false,
                    z_index: ctx.inherited_z_index,
                    opacity_pct: ctx.inherited_opacity_pct.unwrap_or(100),
                    font_family: None,
                    hover_color: ctrl_style.hover_color,
                    hover_bg_color: ctrl_style.hover_bg_color,
                    focus_border_color: ctrl_style.focus_border_color,
                    focus_bg_color: ctrl_style.focus_bg_color,
                    is_fixed: false,
                    sticky_top: None,
                    has_oninput: node.get_attribute("oninput").is_some(),
                    text_decoration: ctrl_style.text_decoration,
                    border_sides: ta_border_sides,
                    has_onkey: ta_has_onkey,
                    has_onsubmit: ctx.form_has_onsubmit,
                    hidden_by_visibility: ctrl_hidden,
                    ..Default::default()
                });

                *current_y += box_h + 12;
                return;
            }

            // Elementin kendi doğrudan CSS özelliklerini (`display`, `position`, `line-height`, `z-index`, `margin`) çöz:
            let elem_sib_pos = ctx.sibling_pos();
            let own = extract_own_attrs(node);
            let mut own_style = sheet.resolve_element_style_pos(
                tag_name,
                own.id.as_deref(),
                &own.classes,
                &own.attrs,
                elem_sib_pos,
                &ctx.parent_siblings,
                ctx.current_elem_idx,
                &ctx.ancestors,
                &own.inline_decls,
                ctx.viewport_width,
                &ctx.inherited_css_vars,
            );
            if own_style.display == "none" {
                return;
            }
            let eff_hidden = resolve_visibility_hidden(&own_style, ctx.visibility_hidden);

            let is_fixed = own_style.position == "fixed";
            let is_sticky = own_style.position == "sticky";
            let sticky_base_top = own_style.top.map(|o| o.resolve(600)).or_else(|| {
                (is_sticky
                    && own_style.bottom.is_none()
                    && own_style.left.is_none()
                    && own_style.right.is_none())
                .then_some(0)
            });
            let sticky_base_bottom = is_sticky
                .then_some(own_style.bottom.map(|o| o.resolve(600)))
                .flatten();
            let sticky_base_left = is_sticky
                .then_some(
                    own_style
                        .left
                        .map(|o| o.resolve(ctx.viewport_width as i32)),
                )
                .flatten();
            let sticky_base_right = is_sticky
                .then_some(
                    own_style
                        .right
                        .map(|o| o.resolve(ctx.viewport_width as i32)),
                )
                .flatten();
            let is_abs = own_style.position == "absolute" || is_fixed;
            let is_rel = own_style.position == "relative";
            let is_inline_tag = (is_inline_html_tag(tag_name) && own_style.display != "block")
                || matches!(
                    own_style.display.as_str(),
                    "inline-block" | "inline" | "inline-flex"
                );
            // Akış dışı (`position: absolute`) değilse ve blok etikete geçiyorsak açık inline satırı kapat:
            if !is_inline_tag && !is_abs && *inline_x > base_x {
                *current_y += *last_inline_height + 12;
                *inline_x = base_x;
                *last_inline_height = 0;
            }

            if own_style.color == "black" {
                if let Some(parent_color) = &ctx.inherited_color {
                    own_style.color = parent_color.clone();
                } else if ctx.href.is_some() {
                    own_style.color = "#1d4ed8".to_string();
                }
            }
            if own_style.text_align == "left"
                && let Some(parent_align) = &ctx.text_align
            {
                own_style.text_align = parent_align.clone();
            }

            // Ebeveyn bağlamını miras alarak çocuklara aktarılacak `next_ctx` oluştur:
            let allow_pseudo = !matches!(
                tag_name.as_str(),
                "img" | "canvas" | "input" | "textarea" | "select" | "hr" | "br" | "svg" | "progress"
            );
            let before_style = if allow_pseudo {
                sheet.resolve_pseudo_element_style(
                    tag_name,
                    own.id.as_deref(),
                    &own.classes,
                    &own.attrs,
                    elem_sib_pos,
                    &ctx.parent_siblings,
                    ctx.current_elem_idx,
                    &ctx.ancestors,
                    ctx.viewport_width,
                    &own_style.css_vars,
                    PseudoElement::Before,
                )
            } else {
                None
            };
            let after_style = if allow_pseudo {
                sheet.resolve_pseudo_element_style(
                    tag_name,
                    own.id.as_deref(),
                    &own.classes,
                    &own.attrs,
                    elem_sib_pos,
                    &ctx.parent_siblings,
                    ctx.current_elem_idx,
                    &ctx.ancestors,
                    ctx.viewport_width,
                    &own_style.css_vars,
                    PseudoElement::After,
                )
            } else {
                None
            };

            let selection_style = if sheet.has_selection {
                sheet.resolve_pseudo_element_style(
                    tag_name,
                    own.id.as_deref(),
                    &own.classes,
                    &own.attrs,
                    elem_sib_pos,
                    &ctx.parent_siblings,
                    ctx.current_elem_idx,
                    &ctx.ancestors,
                    ctx.viewport_width,
                    &own_style.css_vars,
                    PseudoElement::Selection,
                )
            } else {
                None
            };
            let eff_sel_bg = selection_style
                .as_ref()
                .and_then(|s| s.bg_color.clone())
                .or_else(|| ctx.inherited_selection_bg.clone());
            let eff_sel_color = selection_style
                .as_ref()
                .filter(|s| s.color != "black")
                .map(|s| s.color.clone())
                .or_else(|| ctx.inherited_selection_color.clone());

            let own_id_for_scroll = own.id.clone();
            let mut next_ctx = ctx.clone();
            next_ctx.visibility_hidden = eff_hidden;
            next_ctx.tag = tag_name.clone();
            next_ctx.inherited_selection_bg = eff_sel_bg.clone();
            next_ctx.inherited_selection_color = eff_sel_color.clone();
            let anc_info = SiblingInfo {
                tag: tag_name.clone(),
                id: own.id,
                classes: own.classes,
                attrs: own.attrs,
                is_empty: node_is_empty(node),
                child_pos: elem_sib_pos.child_pos,
                sibling_count: elem_sib_pos.sibling_count,
                type_pos: elem_sib_pos.type_pos,
                type_count: elem_sib_pos.type_count,
                children: ctx
                    .parent_siblings
                    .get(ctx.current_elem_idx)
                    .map(|s| Rc::clone(&s.children))
                    .unwrap_or_else(|| Rc::new(Vec::new())),
            };
            next_ctx.ancestors.push(Rc::new(AncestorInfo {
                info: anc_info,
                siblings: Rc::clone(&ctx.parent_siblings),
                sibling_idx: ctx.current_elem_idx,
            }));
            if let Some(href_val) = node.get_attribute("href") {
                next_ctx.href = Some(href_val.to_string());
                if own_style.color == "black" {
                    own_style.color = "#1d4ed8".to_string();
                }
            }
            if let Some(onclick_val) = node.get_attribute("onclick") {
                next_ctx.onclick = Some(onclick_val.to_string());
            }
            if tag_name == "form" {
                let action = node.get_attribute("action").unwrap_or("").trim().to_string();
                next_ctx.form_action = Some(action);
                next_ctx.form_method_post = node
                    .get_attribute("method")
                    .is_some_and(|m| m.trim().eq_ignore_ascii_case("post"));
                next_ctx.form_has_onsubmit = node.get_attribute("onsubmit").is_some();
            }
            next_ctx.inherited_css_vars = own_style.css_vars.clone();
            if own_style.text_decoration == 0 {
                own_style.text_decoration = ctx.inherited_text_decoration & 6;
            }
            next_ctx.inherited_text_decoration = own_style.text_decoration & 6;
            if own_style.text_transform.is_none() {
                own_style.text_transform = ctx.inherited_text_transform;
            }
            next_ctx.inherited_text_transform = own_style.text_transform;
            if own_style.letter_spacing.is_none() {
                own_style.letter_spacing = ctx.inherited_letter_spacing;
            }
            next_ctx.inherited_letter_spacing = own_style.letter_spacing;
            if own_style.white_space.is_none() {
                own_style.white_space = if tag_name == "pre" {
                    Some("pre".to_string())
                } else {
                    ctx.inherited_white_space.clone()
                };
            }
            next_ctx.inherited_white_space = own_style.white_space.clone();
            if own_style.word_break.is_none() {
                own_style.word_break = ctx.inherited_word_break;
            }
            next_ctx.inherited_word_break = own_style.word_break;
            if own_style.list_style_type.is_none() {
                own_style.list_style_type = match tag_name.as_str() {
                    "ol" => Some(ListStyleType::Decimal),
                    "ul" => Some(ListStyleType::Disc),
                    _ => ctx.inherited_list_style,
                };
            }
            next_ctx.inherited_list_style = own_style.list_style_type;
            if own_style.text_align != "left" {
                next_ctx.text_align = Some(own_style.text_align.clone());
            }
            if own_style.color != "black" {
                next_ctx.inherited_color = Some(own_style.color.clone());
            }
            if own_style.font_weight.is_none() {
                own_style.font_weight = ctx.inherited_font_weight;
            }
            if own_style.font_bold.is_none() {
                own_style.font_bold = own_style.font_weight.map(|w| w >= 600).or(ctx.inherited_bold);
            }
            if own_style.font_italic.is_none() {
                own_style.font_italic = ctx.inherited_italic;
            }
            if own_style.line_height.is_none() {
                own_style.line_height = ctx.inherited_line_height;
            }
            if own_style.font_family.is_none() {
                own_style.font_family = ctx.inherited_font_family.clone();
            }
            if let Some(ref fam) = own_style.font_family {
                next_ctx.inherited_font_family = Some(fam.clone());
            }
            if own_style.font_weight.is_some()
                || own_style.font_bold.is_some()
                || matches!(tag_name.as_str(), "b" | "strong" | "h1" | "h2" | "h3")
            {
                let eff_w = own_style.font_weight.unwrap_or_else(|| {
                    if own_style.font_bold.unwrap_or(matches!(
                        tag_name.as_str(),
                        "b" | "strong" | "h1" | "h2" | "h3"
                    )) {
                        700
                    } else {
                        400
                    }
                });
                next_ctx.inherited_font_weight = Some(eff_w);
                next_ctx.inherited_bold = Some(eff_w >= 600);
            }
            if own_style.font_italic.is_some() || matches!(tag_name.as_str(), "em" | "i") {
                next_ctx.inherited_italic = Some(
                    own_style
                        .font_italic
                        .unwrap_or(matches!(tag_name.as_str(), "em" | "i")),
                );
            }
            next_ctx.inherited_line_height = own_style.line_height;

            let eff_z = if own_style.z_index != 0 {
                own_style.z_index
            } else if is_fixed {
                50
            } else if is_sticky {
                40
            } else {
                ctx.inherited_z_index
            };
            own_style.z_index = eff_z;
            next_ctx.inherited_z_index = eff_z;

            let own_op = own_style.opacity_pct.unwrap_or(100);
            let eff_opacity_pct = match ctx.inherited_opacity_pct {
                Some(parent_op) => ((parent_op as u16 * own_op as u16) / 100) as u8,
                None => own_op,
            };
            own_style.opacity_pct = Some(eff_opacity_pct);
            next_ctx.inherited_opacity_pct = if eff_opacity_pct < 100 {
                Some(eff_opacity_pct)
            } else {
                None
            };

            let creates_stack_ctx =
                own_style.z_index != 0 || is_fixed || is_sticky || own_op < 100;
            if let Some(root_z) = ctx.stack_root_z {
                let local_z = if own_style.z_index != 0 {
                    own_style.z_index
                } else if is_fixed {
                    50
                } else if is_sticky {
                    40
                } else {
                    ctx.stack_local_z
                };
                next_ctx.stack_root_z = Some(root_z);
                next_ctx.stack_local_z = local_z;
            } else if creates_stack_ctx {
                next_ctx.stack_root_z = Some(eff_z);
                next_ctx.stack_local_z = 0;
            }

            let elem_box_start = boxes.len();
            let anchor = if is_fixed {
                (0, 0, ctx.viewport_width.max(120), 600)
            } else {
                ctx.containing_block.unwrap_or((16, 16, avail_width, 400))
            };
            let box_avail_w = effective_box_width(
                if is_abs { anchor.2.max(60) } else { avail_width },
                &own_style,
            );
            let flow_base_x = if is_fixed || is_abs {
                anchor.0
            } else if !is_inline_tag && own_style.margin_auto_x && box_avail_w < avail_width {
                base_x + (avail_width - box_avail_w) / 2
            } else {
                base_x
            };

            let mut local_y = anchor.1;
            let mut local_inline_x = anchor.0;
            let mut local_inline_h = 0u32;

            let (flow_y, flow_inline_x, flow_inline_h) = if is_abs {
                (&mut local_y, &mut local_inline_x, &mut local_inline_h)
            } else {
                (current_y, inline_x, last_inline_height)
            };

            if is_rel || is_abs {
                next_ctx.containing_block = Some((flow_base_x, *flow_y, box_avail_w, 200));
            }

            // Dış boşluk (margin-top) uygula:
            if !is_inline_tag && !is_abs && own_style.margin_top > 0 {
                *flow_y += own_style.margin_top;
            }

            next_ctx.parent_has_inline_children = before_style
                .as_ref()
                .is_some_and(|s| s.display != "block")
                || after_style.as_ref().is_some_and(|s| s.display != "block")
                || node.children.iter().any(|ch| {
                    matches!(&ch.node_type, NodeType::Element(t) if is_inline_html_tag(t))
                });

            let is_table = tag_name == "table";
            let is_table_row = tag_name == "tr";
            let is_grid = own_style.display == "grid";
            let child_sibs_rc = if sheet.has_has
                && let Some(me) = ctx.parent_siblings.get(ctx.current_elem_idx)
                && !me.children.is_empty()
            {
                Rc::clone(&me.children)
            } else {
                build_children_siblings(&node.children)
            };
            let is_inline_flex = own_style.display == "inline-flex";
            let is_flex_like = own_style.display == "flex" || is_inline_flex;
            let flex_items: Vec<(usize, &DomNode)> = if is_flex_like || is_grid || is_table_row {
                let raw_elems: Vec<&DomNode> = node
                    .children
                    .iter()
                    .filter(|ch| matches!(ch.node_type, NodeType::Element(_)))
                    .collect();
                raw_elems
                    .into_iter()
                    .enumerate()
                    .filter(|(idx, ch)| {
                        let NodeType::Element(ctag) = &ch.node_type else {
                            return false;
                        };
                        let co = extract_own_attrs(ch);
                        let pos = child_sibs_rc
                            .get(*idx)
                            .map_or_else(SiblingPos::default, |s| s.sibling_pos());
                        let cs = sheet.resolve_element_style_pos(
                            ctag,
                            co.id.as_deref(),
                            &co.classes,
                            &co.attrs,
                            pos,
                            &child_sibs_rc,
                            *idx,
                            &next_ctx.ancestors,
                            &co.inline_decls,
                            ctx.viewport_width,
                            &next_ctx.inherited_css_vars,
                        );
                        cs.display != "none"
                    })
                    .collect()
            } else {
                Vec::new()
            };

            let is_scroll_box = own_style.overflow == OverflowMode::Scroll
                && (own_style.height.is_some() || own_style.max_height.is_some());
            let is_box_container = (!is_inline_tag || is_inline_flex)
                && matches!(
                    tag_name.as_str(),
                    "div"
                        | "section"
                        | "article"
                        | "header"
                        | "footer"
                        | "main"
                        | "nav"
                        | "span"
                        | "fieldset"
                )
                && (own_style.bg_color.is_some()
                    || own_style.bg_image.is_some()
                    || tag_name == "fieldset"
                    || (own_style.border_color.is_some() && own_style.border_sides != 0)
                    || own_style.shadow_layers > 0
                    || is_scroll_box
                    || (own_style.overflow == OverflowMode::Hidden
                        && (own_style.height.is_some() || own_style.max_height.is_some())));

            if tag_name == "details" {
                let is_open = node.get_attribute("open").is_some();
                let mut summary_node: Option<&DomNode> = None;
                for ch in &node.children {
                    if let NodeType::Element(ct) = &ch.node_type
                        && ct == "summary"
                    {
                        summary_node = Some(ch);
                        break;
                    }
                }
                let mut raw_summary = String::new();
                if let Some(snode) = summary_node {
                    collect_plain_text(snode, &mut raw_summary);
                }
                let summary_label = if raw_summary.trim().is_empty() {
                    "Detaylar".to_string()
                } else {
                    raw_summary.trim().to_string()
                };
                let summary_style = summary_node.map(|sn| {
                    let so = extract_own_attrs(sn);
                    sheet.resolve_element_style(
                        "summary",
                        so.id.as_deref(),
                        &so.classes,
                        &so.attrs,
                        &next_ctx.ancestors,
                        &so.inline_decls,
                        ctx.viewport_width,
                        &next_ctx.inherited_css_vars,
                    )
                });
                let hdr_color = summary_style
                    .as_ref()
                    .filter(|s| s.color != "black")
                    .map(|s| s.color.clone())
                    .unwrap_or_else(|| own_style.color.clone());
                let hdr_bg = summary_style
                    .as_ref()
                    .and_then(|s| s.bg_color.clone())
                    .or_else(|| own_style.bg_color.clone())
                    .or_else(|| Some("#f8fafc".to_string()));
                let hdr_border = summary_style
                    .as_ref()
                    .and_then(|s| s.border_color.clone())
                    .or_else(|| own_style.border_color.clone())
                    .or_else(|| Some("#cbd5e1".to_string()));
                let hdr_font_size = summary_style
                    .as_ref()
                    .map_or(own_style.font_size, |s| s.font_size);
                let marker = if is_open { "▼" } else { "▶" };
                let header_text = format!("{marker} {summary_label}");
                let pad_h = 6u32;
                let line_h = hdr_font_size + 14;
                boxes.push(LayoutBox {
                    tag: "details_summary".to_string(),
                    text: header_text,
                    x: flow_base_x,
                    y: *flow_y,
                    width: box_avail_w,
                    height: line_h,
                    color: hdr_color,
                    bg_color: hdr_bg,
                    border_color: hdr_border,
                    font_size: hdr_font_size,
                    padding: pad_h,
                    text_align: "left".to_string(),
                    onclick: summary_node.and_then(|sn| sn.get_attribute("onclick").map(str::to_string)),
                    border_radius: own_style.border_radius.max(6),
                    is_bold: true,
                    font_weight: 600,
                    z_index: eff_z,
                    opacity_pct: eff_opacity_pct,
                    border_sides: 15,
                    hidden_by_visibility: eff_hidden,
                    ..Default::default()
                });
                *flow_y += line_h + 6;

                if is_open {
                    next_ctx.current_style = Rc::new(own_style.clone());
                    let body_x = flow_base_x + 12;
                    let body_w = box_avail_w.saturating_sub(12).max(60);
                    let mut body_inline_x = body_x;
                    let mut body_inline_h = 0u32;
                    let mut elem_idx = 0usize;
                    for child in &node.children {
                        let mut child_idx = None;
                        if let NodeType::Element(ct) = &child.node_type {
                            let idx_now = elem_idx;
                            elem_idx += 1;
                            if ct == "summary" {
                                continue;
                            }
                            child_idx = Some(idx_now);
                        }
                        let mut c_ctx = next_ctx.clone();
                        if let Some(idx_now) = child_idx {
                            assign_child_sibling_ctx(&mut c_ctx, &child_sibs_rc, idx_now);
                        }
                        layout_node(
                            child,
                            &c_ctx,
                            sheet,
                            image_sizes,
                            body_x,
                            body_w,
                            flow_y,
                            &mut body_inline_x,
                            &mut body_inline_h,
                            boxes,
                        );
                    }
                    if body_inline_x > body_x {
                        *flow_y += body_inline_h + 8;
                    }
                }
                if !is_abs && own_style.margin_bottom > 0 {
                    *flow_y += own_style.margin_bottom;
                }
            } else if is_table {
                layout_table_element(
                    node,
                    &own_style,
                    &next_ctx,
                    sheet,
                    image_sizes,
                    flow_base_x,
                    box_avail_w,
                    flow_y,
                    flow_inline_x,
                    flow_inline_h,
                    boxes,
                );
            } else if is_inline_flex && !flex_items.is_empty() {
                // 0.25. `display: inline-flex`: içerik genişliğine sıkışan yatay satır içi esnek düzen!
                let (pad_t, pad_r, pad_b, pad_l) = if own_style.has_explicit_padding {
                    (
                        own_style.padding_top,
                        own_style.padding_right,
                        own_style.padding_bottom,
                        own_style.padding_left,
                    )
                } else if is_box_container {
                    (6, 8, 6, 8)
                } else {
                    (0, 0, 0, 0)
                };
                let gap = own_style.gap.min(24);
                let item_widths: Vec<u32> = flex_items
                    .iter()
                    .map(|&(elem_idx, item)| {
                        let c_own = extract_own_attrs(item);
                        let pos = child_sibs_rc
                            .get(elem_idx)
                            .map_or_else(SiblingPos::default, |s| s.sibling_pos());
                        let c_style = sheet.resolve_element_style_pos(
                            match &item.node_type {
                                NodeType::Element(t) => t.as_str(),
                                _ => "div",
                            },
                            c_own.id.as_deref(),
                            &c_own.classes,
                            &c_own.attrs,
                            pos,
                            &child_sibs_rc,
                            elem_idx,
                            &next_ctx.ancestors,
                            &c_own.inline_decls,
                            ctx.viewport_width,
                            &next_ctx.inherited_css_vars,
                        );
                        c_style
                            .width
                            .map(|w| w.resolve(box_avail_w))
                            .unwrap_or_else(|| estimate_inline_flex_item_w(item, &c_style))
                            .clamp(24, box_avail_w.max(24))
                    })
                    .collect();
                let est_total_w = item_widths.iter().sum::<u32>()
                    + gap.saturating_mul((flex_items.len() as u32).saturating_sub(1))
                    + pad_l
                    + pad_r;
                if *flow_inline_x > flow_base_x
                    && *flow_inline_x + est_total_w.min(box_avail_w) > flow_base_x + box_avail_w
                {
                    *flow_y += (*flow_inline_h).max(24) + 8;
                    *flow_inline_x = flow_base_x;
                    *flow_inline_h = 0;
                }
                let start_x = *flow_inline_x;
                let start_y = *flow_y;
                let container_idx = if is_box_container {
                    let ci = boxes.len();
                    boxes.push(LayoutBox {
                        tag: tag_name.clone(),
                        text: String::new(),
                        x: start_x,
                        y: start_y,
                        width: est_total_w.min(box_avail_w),
                        height: 0,
                        color: own_style.color.clone(),
                        bg_color: own_style.bg_color.clone(),
                        border_color: own_style.border_color.clone(),
                        font_size: own_style.font_size,
                        padding: pad_l.max(pad_t),
                        text_align: own_style.text_align.clone(),
                        href: None,
                        image_src: own_style.bg_image.clone(),
                        object_fit: own_style.bg_size,
                        onclick: None,
                        input_name: None,
                        form_action: None,
                        is_submit: false,
                        is_password: false,
                        is_post_form: false,
                        is_multiline: false,
                        is_checked: false,
                        control_value: None,
                        border_radius: own_style.border_radius,
                        has_shadow: own_style.shadow_layers > 0,
                        shadow_layers: own_style.shadow_layers,
                        shadow_dx: own_style.shadow_dx,
                        shadow_dy: own_style.shadow_dy,
                        shadow_blur: own_style.shadow_blur,
                        shadow_alpha: own_style.shadow_alpha,
                        shadow_color: own_style.shadow_color.clone(),
                        is_bold: own_style.font_bold.unwrap_or(false),
                        font_weight: own_style.font_weight.unwrap_or(400),
                        is_italic: own_style.font_italic.unwrap_or(false),
                        z_index: eff_z,
                        opacity_pct: eff_opacity_pct,
                        font_family: own_style.font_family.clone(),
                        hover_color: own_style.hover_color.clone(),
                        hover_bg_color: own_style.hover_bg_color.clone(),
                        focus_border_color: None,
                        focus_bg_color: None,
                        is_fixed: false,
                        sticky_top: None,
                        has_oninput: false,
                        text_decoration: 0,
                        border_sides: own_style.border_sides,
                        has_onkey: false,
                        has_onsubmit: false,
                        hidden_by_visibility: eff_hidden,
                        ..Default::default()
                    });
                    next_ctx.container_painted_bg = true;
                    Some(ci)
                } else {
                    None
                };

                next_ctx.current_style = Rc::new(own_style.clone());
                let mut col_x = start_x + pad_l;
                let inner_y = start_y + pad_t;
                let mut max_bottom_y = inner_y + 18;
                let limit_x = flow_base_x + box_avail_w;

                for (idx, &(elem_idx, item)) in flex_items.iter().enumerate() {
                    let avail_rem = limit_x.saturating_sub(col_x + pad_r).max(24);
                    let cw = item_widths[idx].min(avail_rem);
                    let mut item_ctx = next_ctx.clone();
                    assign_child_sibling_ctx(&mut item_ctx, &child_sibs_rc, elem_idx);
                    let mut col_y = inner_y;
                    let mut col_inline_x = col_x;
                    let mut col_inline_h = 0;
                    let before_len = boxes.len();
                    layout_node(
                        item,
                        &item_ctx,
                        sheet,
                        image_sizes,
                        col_x,
                        cw,
                        &mut col_y,
                        &mut col_inline_x,
                        &mut col_inline_h,
                        boxes,
                    );
                    if col_inline_x > col_x {
                        col_y += col_inline_h;
                    }
                    let used_right = boxes[before_len..]
                        .iter()
                        .map(|b| b.x + b.width)
                        .max()
                        .unwrap_or(col_x + cw);
                    let bottom = boxes[before_len..]
                        .iter()
                        .map(|b| b.y + b.height)
                        .max()
                        .unwrap_or(col_y);
                    max_bottom_y = max_bottom_y.max(bottom);
                    col_x = used_right.max(col_x + 12) + gap;
                }

                let final_w = (col_x.saturating_sub(gap) + pad_r)
                    .saturating_sub(start_x)
                    .max(pad_l + pad_r + 24);
                let final_h = (max_bottom_y + pad_b).saturating_sub(start_y).max(24);
                if let Some(ci) = container_idx {
                    boxes[ci].width = final_w;
                    boxes[ci].height = final_h;
                    boxes[ci].border_radius = resolve_border_radius(&own_style, final_w, final_h);
                }
                *flow_inline_x = start_x + final_w + own_style.gap.max(6);
                *flow_inline_h = (*flow_inline_h).max(final_h);
            } else if is_grid && !flex_items.is_empty() {
                // 0.5. CSS GRID (`display: grid` + `grid-template-columns`)
                let (pad_t, pad_r, pad_b, pad_l, container_idx) = if is_box_container {
                    let (pt, pr, pb, pl) = if own_style.has_explicit_padding {
                        (
                            own_style.padding_top,
                            own_style.padding_right,
                            own_style.padding_bottom,
                            own_style.padding_left,
                        )
                    } else {
                        (8, 8, 8, 8)
                    };
                    let box_start_y = *flow_y;
                    let ci = boxes.len();
                    boxes.push(LayoutBox {
                        tag: tag_name.clone(),
                        text: String::new(),
                        x: flow_base_x,
                        y: box_start_y,
                        width: box_avail_w,
                        height: 0,
                        color: own_style.color.clone(),
                        bg_color: own_style.bg_color.clone(),
                        border_color: own_style.border_color.clone(),
                        font_size: own_style.font_size,
                        padding: pl.max(pt),
                        text_align: own_style.text_align.clone(),
                        href: None,
                        image_src: own_style.bg_image.clone(),
                        object_fit: own_style.bg_size,
                        onclick: None,
                        input_name: None,
                        form_action: None,
                        is_submit: false,
                        is_password: false,
                        is_post_form: false,
                        is_multiline: false,
                        is_checked: false,
                        control_value: None,
                        border_radius: own_style.border_radius,
                        has_shadow: own_style.shadow_layers > 0,
                        shadow_layers: own_style.shadow_layers,
                        shadow_dx: own_style.shadow_dx,
                        shadow_dy: own_style.shadow_dy,
                        shadow_blur: own_style.shadow_blur,
                        shadow_alpha: own_style.shadow_alpha,
                        shadow_color: own_style.shadow_color.clone(),
                        is_bold: own_style.font_bold.unwrap_or(false),
                        font_weight: own_style.font_weight.unwrap_or(400),
                        is_italic: own_style.font_italic.unwrap_or(false),
                        z_index: eff_z,
                        opacity_pct: eff_opacity_pct,
                        font_family: own_style.font_family.clone(),
                        hover_color: own_style.hover_color.clone(),
                        hover_bg_color: own_style.hover_bg_color.clone(),
                        focus_border_color: None,
                        focus_bg_color: None,
                        is_fixed: false,
                        sticky_top: None,
                        has_oninput: false,
                        text_decoration: 0,
                        border_sides: own_style.border_sides,
                        has_onkey: false,
                        has_onsubmit: false,
                        hidden_by_visibility: eff_hidden,
                        ..Default::default()
                    });
                    next_ctx.container_painted_bg = true;
                    (pt, pr, pb, pl, Some((ci, box_start_y)))
                } else if own_style.has_explicit_padding {
                    (
                        own_style.padding_top,
                        own_style.padding_right,
                        own_style.padding_bottom,
                        own_style.padding_left,
                        None,
                    )
                } else {
                    (0, 0, 0, 0, None)
                };

                let inner_x = flow_base_x + pad_l;
                let inner_w = box_avail_w.saturating_sub(pad_l + pad_r).max(40);
                let gap = own_style.gap;
                let col_widths = parse_grid_column_widths(
                    own_style.grid_template_columns.as_deref(),
                    inner_w,
                    gap,
                );
                let col_count = col_widths.len().max(1);
                let mut col_x_starts = Vec::with_capacity(col_count);
                {
                    let mut cx = inner_x;
                    for &w in &col_widths {
                        col_x_starts.push(cx);
                        cx += w + gap;
                    }
                }
                let grid_start_y = *flow_y + pad_t;
                let grid_child_start = container_idx.map_or(elem_box_start, |(ci, _)| ci + 1);
                next_ctx.current_style = Rc::new(own_style.clone());

                struct GridPlacement<'a> {
                    item: &'a DomNode,
                    elem_idx: usize,
                    row: usize,
                    col: usize,
                    row_span: usize,
                    col_span: usize,
                }
                let mut occupied: Vec<Vec<bool>> = Vec::new();
                let mut cursor_r = 0usize;
                let mut cursor_c = 0usize;
                let mut placements: Vec<GridPlacement<'_>> = Vec::with_capacity(flex_items.len());

                let ensure_rows = |occ: &mut Vec<Vec<bool>>, needed: usize, cols: usize| {
                    while occ.len() < needed {
                        occ.push(vec![false; cols]);
                    }
                };
                let can_place = |occ: &[Vec<bool>], r: usize, c: usize, rs: usize, cs: usize| -> bool {
                    if c + cs > occ[0].len() {
                        return false;
                    }
                    for row_vec in occ.iter().skip(r).take(rs) {
                        if row_vec[c..c + cs].iter().any(|&used| used) {
                            return false;
                        }
                    }
                    true
                };

                for &(elem_idx, item) in &flex_items {
                    let i_tag = match &item.node_type {
                        NodeType::Element(t) => t.clone(),
                        _ => "div".to_string(),
                    };
                    let i_own = extract_own_attrs(item);
                    let pos = child_sibs_rc
                        .get(elem_idx)
                        .map_or_else(SiblingPos::default, |s| s.sibling_pos());
                    let i_style = sheet.resolve_element_style_pos(
                        &i_tag,
                        i_own.id.as_deref(),
                        &i_own.classes,
                        &i_own.attrs,
                        pos,
                        &child_sibs_rc,
                        elem_idx,
                        &next_ctx.ancestors,
                        &i_own.inline_decls,
                        ctx.viewport_width,
                        &next_ctx.inherited_css_vars,
                    );
                    let (col_start_opt, raw_cs) = parse_grid_span(i_style.grid_column.as_deref());
                    let (row_start_opt, rs) = parse_grid_span(i_style.grid_row.as_deref());
                    let cs = raw_cs.clamp(1, col_count);

                    let (placed_r, placed_c) = if let Some(cs_1) = col_start_opt {
                        let c = (cs_1 - 1).min(col_count - cs);
                        let mut r = row_start_opt.map_or(0, |v| v - 1);
                        loop {
                            ensure_rows(&mut occupied, r + rs, col_count);
                            if can_place(&occupied, r, c, rs, cs) {
                                break (r, c);
                            }
                            r += 1;
                        }
                    } else if let Some(rs_1) = row_start_opt {
                        let mut r = rs_1 - 1;
                        'row_search: loop {
                            ensure_rows(&mut occupied, r + rs, col_count);
                            for c in 0..=col_count - cs {
                                if can_place(&occupied, r, c, rs, cs) {
                                    break 'row_search (r, c);
                                }
                            }
                            r += 1;
                        }
                    } else {
                        let (mut r, mut c) = (cursor_r, cursor_c);
                        let found = 'auto_search: loop {
                            ensure_rows(&mut occupied, r + rs, col_count);
                            while c + cs <= col_count {
                                if can_place(&occupied, r, c, rs, cs) {
                                    break 'auto_search (r, c);
                                }
                                c += 1;
                            }
                            r += 1;
                            c = 0;
                        };
                        cursor_r = found.0;
                        cursor_c = found.1 + cs;
                        if cursor_c >= col_count {
                            cursor_r += 1;
                            cursor_c = 0;
                        }
                        found
                    };

                    ensure_rows(&mut occupied, placed_r + rs, col_count);
                    for row_vec in occupied.iter_mut().skip(placed_r).take(rs) {
                        for cell in &mut row_vec[placed_c..placed_c + cs] {
                            *cell = true;
                        }
                    }
                    placements.push(GridPlacement {
                        item,
                        elem_idx,
                        row: placed_r,
                        col: placed_c,
                        row_span: rs,
                        col_span: cs,
                    });
                }

                placements.sort_by_key(|p| (p.row, p.col));
                let total_rows = placements.iter().map(|p| p.row + p.row_span).max().unwrap_or(1);
                let avail_grid_h = own_style
                    .height
                    .or(own_style.min_height)
                    .map_or(0, |s| s.resolve(anchor.3).saturating_sub(pad_t + pad_b));
                let row_min_heights = parse_grid_row_tracks(
                    own_style.grid_template_rows.as_deref(),
                    avail_grid_h,
                    gap,
                    total_rows,
                );
                let mut row_top_y = vec![grid_start_y; total_rows];
                let mut row_bot_y = vec![grid_start_y; total_rows];
                let mut multi_row_boxes: Vec<(usize, usize, usize, usize)> = Vec::new();
                let mut last_row = 0usize;

                for p in &placements {
                    if p.row > last_row {
                        for r in (last_row + 1)..=p.row {
                            if let Some(mh) = row_min_heights[r - 1] {
                                row_bot_y[r - 1] = row_bot_y[r - 1].max(row_top_y[r - 1] + mh);
                            }
                            row_top_y[r] = row_top_y[r].max(row_bot_y[r - 1] + gap);
                            row_bot_y[r] = row_bot_y[r].max(row_top_y[r]);
                        }
                        last_row = p.row;
                    }
                    let col_x = col_x_starts[p.col];
                    let span_w: u32 = col_widths[p.col..p.col + p.col_span]
                        .iter()
                        .sum::<u32>()
                        + gap.saturating_mul((p.col_span - 1) as u32);
                    let cw = span_w.min(inner_w).max(24);
                    let mut item_ctx = next_ctx.clone();
                    assign_child_sibling_ctx(&mut item_ctx, &child_sibs_rc, p.elem_idx);
                    let mut col_y = row_top_y[p.row];
                    let mut col_inline_x = col_x;
                    let mut col_inline_h = 0;
                    let before = boxes.len();
                    layout_node(
                        p.item,
                        &item_ctx,
                        sheet,
                        image_sizes,
                        col_x,
                        cw,
                        &mut col_y,
                        &mut col_inline_x,
                        &mut col_inline_h,
                        boxes,
                    );
                    if col_inline_x > col_x {
                        col_y += col_inline_h + 6;
                    }
                    let after = boxes.len();
                    let actual_bottom = boxes[before..after]
                        .iter()
                        .map(|b| b.y + b.height)
                        .max()
                        .unwrap_or(col_y);
                    let end_r = p.row + p.row_span - 1;
                    row_bot_y[end_r] = row_bot_y[end_r].max(actual_bottom);
                    if (p.row_span > 1 || row_min_heights[p.row].is_some()) && before < after {
                        multi_row_boxes.push((p.row, end_r, before, after));
                    }
                }

                for r in 0..total_rows {
                    if r > 0 {
                        row_top_y[r] = row_top_y[r].max(row_bot_y[r - 1] + gap);
                        row_bot_y[r] = row_bot_y[r].max(row_top_y[r]);
                    }
                    if let Some(mh) = row_min_heights[r] {
                        row_bot_y[r] = row_bot_y[r].max(row_top_y[r] + mh);
                    }
                }
                for (r_st, r_en, b_st, b_en) in multi_row_boxes {
                    let target_h = row_bot_y[r_en].saturating_sub(row_top_y[r_st]);
                    if b_st < b_en {
                        let first = &mut boxes[b_st];
                        if first.bg_color.is_some() || first.border_color.is_some() {
                            first.height = first.height.max(target_h);
                        }
                    }
                }
                let row_start_y = row_bot_y.into_iter().max().unwrap_or(grid_start_y);

                if let Some((ci, box_start_y)) = container_idx {
                    let natural_h = (row_start_y + pad_b)
                        .saturating_sub(box_start_y)
                        .max(pad_t + pad_b + 16);
                    let mut total_h = natural_h;
                    if let Some(mh_spec) = own_style.min_height {
                        total_h = total_h.max(mh_spec.resolve(anchor.3).max(pad_t + pad_b + 12));
                    }
                    if let Some(h_spec) = own_style.height {
                        let resolved_h = h_spec.resolve(anchor.3);
                        let outer_h = if own_style.box_sizing_border_box {
                            resolved_h
                        } else {
                            resolved_h.saturating_add(pad_t + pad_b)
                        };
                        total_h = outer_h.max(pad_t + pad_b + 12);
                    }
                    if let Some(mh_spec) = own_style.max_height {
                        total_h = total_h.min(mh_spec.resolve(anchor.3).max(pad_t + pad_b + 12));
                    }
                    boxes[ci].height = total_h;
                    boxes[ci].border_radius = resolve_border_radius(&own_style, box_avail_w, total_h);
                    finalize_container_overflow(
                        boxes,
                        Some(ci),
                        grid_child_start,
                        flow_base_x,
                        box_start_y,
                        box_avail_w,
                        natural_h,
                        total_h,
                        own_style.overflow,
                        own_id_for_scroll,
                        &ctx.scroll_offsets,
                    );
                    *flow_y = box_start_y + total_h + own_style.margin_bottom.max(12);
                } else {
                    *flow_y = row_start_y + pad_b + own_style.margin;
                }
            } else if !flex_items.is_empty() {
                // 1. CSS FLEXBOX (`display: flex`) ve HTML TABLO SATIRI (`<tr>`) YERLEŞİMİ!
                let (pad_t, pad_r, pad_b, pad_l, container_idx) = if is_box_container && !is_table_row {
                    let (pt, pr, pb, pl) = if own_style.has_explicit_padding {
                        (
                            own_style.padding_top,
                            own_style.padding_right,
                            own_style.padding_bottom,
                            own_style.padding_left,
                        )
                    } else {
                        (8, 8, 8, 8)
                    };
                    let box_start_y = *flow_y;
                    let ci = boxes.len();
                    boxes.push(LayoutBox {
                        tag: tag_name.clone(),
                        text: String::new(),
                        x: flow_base_x,
                        y: box_start_y,
                        width: box_avail_w,
                        height: 0,
                        color: own_style.color.clone(),
                        bg_color: own_style.bg_color.clone(),
                        border_color: own_style.border_color.clone(),
                        font_size: own_style.font_size,
                        padding: pl.max(pt),
                        text_align: own_style.text_align.clone(),
                        href: None,
                        image_src: own_style.bg_image.clone(),
                        object_fit: own_style.bg_size,
                        onclick: None,
                        input_name: None,
                        form_action: None,
                        is_submit: false,
                        is_password: false,
                        is_post_form: false,
                        is_multiline: false,
                        is_checked: false,
                        control_value: None,
                        border_radius: own_style.border_radius,
                        has_shadow: own_style.shadow_layers > 0,
                        shadow_layers: own_style.shadow_layers,
                        shadow_dx: own_style.shadow_dx,
                        shadow_dy: own_style.shadow_dy,
                        shadow_blur: own_style.shadow_blur,
                        shadow_alpha: own_style.shadow_alpha,
                        shadow_color: own_style.shadow_color.clone(),
                        is_bold: own_style.font_bold.unwrap_or(false),
                        font_weight: own_style.font_weight.unwrap_or(400),
                        is_italic: own_style.font_italic.unwrap_or(false),
                        z_index: eff_z,
                        opacity_pct: eff_opacity_pct,
                        font_family: own_style.font_family.clone(),
                        hover_color: own_style.hover_color.clone(),
                        hover_bg_color: own_style.hover_bg_color.clone(),
                        focus_border_color: None,
                        focus_bg_color: None,
                        is_fixed: false,
                        sticky_top: None,
                        has_oninput: false,
                        text_decoration: 0,
                        border_sides: own_style.border_sides,
                        has_onkey: false,
                        has_onsubmit: false,
                        hidden_by_visibility: eff_hidden,
                        ..Default::default()
                    });
                    next_ctx.container_painted_bg = true;
                    (pt, pr, pb, pl, Some((ci, box_start_y)))
                } else if own_style.has_explicit_padding {
                    (
                        own_style.padding_top,
                        own_style.padding_right,
                        own_style.padding_bottom,
                        own_style.padding_left,
                        None,
                    )
                } else {
                    (0, 0, 0, 0, None)
                };

                let inner_x = flow_base_x + pad_l;
                let inner_w = box_avail_w.saturating_sub(pad_l + pad_r).max(40);
                let count = flex_items.len() as u32;
                let gap = if is_table_row { 8 } else { own_style.gap };
                let is_col = !is_table_row && own_style.flex_direction.as_deref() == Some("column");
                let is_wrap =
                    !is_table_row && !is_col && own_style.flex_wrap.as_deref() == Some("wrap");
                let justify = if is_table_row {
                    "flex-start"
                } else {
                    own_style.justify_content.as_deref().unwrap_or("flex-start")
                };
                let align = if is_table_row {
                    "stretch"
                } else {
                    own_style.align_items.as_deref().unwrap_or("stretch")
                };

                let total_gaps = gap.saturating_mul(count.saturating_sub(1));
                let usable_w = inner_w.saturating_sub(total_gaps);
                let mut fixed_sum = 0u32;
                let mut flex_count = 0u32;
                struct FlexItemMeta {
                    explicit_w: Option<u32>,
                    intrinsic_w: u32,
                    has_explicit_h: bool,
                    explicit_floor_h: u32,
                    tag: String,
                    flex_grow: f32,
                    flex_shrink: f32,
                    flex_basis: Option<SizeSpec>,
                    box_sizing_border_box: bool,
                    pad_x: u32,
                }
                let item_meta: Vec<FlexItemMeta> = flex_items
                    .iter()
                    .map(|&(elem_idx, item)| {
                        let c_tag = match &item.node_type {
                            NodeType::Element(t) => t.clone(),
                            _ => "div".to_string(),
                        };
                        let c_own = extract_own_attrs(item);
                        let pos = child_sibs_rc
                            .get(elem_idx)
                            .map_or_else(SiblingPos::default, |s| s.sibling_pos());
                        let c_style = sheet.resolve_element_style_pos(
                            &c_tag,
                            c_own.id.as_deref(),
                            &c_own.classes,
                            &c_own.attrs,
                            pos,
                            &child_sibs_rc,
                            elem_idx,
                            &next_ctx.ancestors,
                            &c_own.inline_decls,
                            ctx.viewport_width,
                            &next_ctx.inherited_css_vars,
                        );
                        let pad_x = c_style.padding_left + c_style.padding_right;
                        let explicit_w = if let Some(w_spec) = c_style.width {
                            let resolved = w_spec.resolve(if is_col { inner_w } else { usable_w });
                            let outer = if c_style.box_sizing_border_box {
                                resolved
                            } else {
                                resolved + pad_x
                            }
                            .clamp(24, inner_w.max(24));
                            fixed_sum += outer;
                            Some(outer)
                        } else {
                            flex_count += 1;
                            None
                        };
                        let intrinsic_w = (estimate_inline_flex_item_w(item, &c_style) + pad_x)
                            .clamp(24, inner_w.max(24));
                        let pad_v = c_style.padding_top + c_style.padding_bottom + 12;
                        let explicit_floor_h = c_style
                            .height
                            .map(|h| h.resolve(anchor.3).max(pad_v))
                            .or_else(|| c_style.min_height.map(|h| h.resolve(anchor.3).max(pad_v)))
                            .unwrap_or(0);
                        FlexItemMeta {
                            explicit_w,
                            intrinsic_w,
                            has_explicit_h: c_style.height.is_some(),
                            explicit_floor_h,
                            tag: c_tag,
                            flex_grow: c_style.flex_grow,
                            flex_shrink: c_style.flex_shrink,
                            flex_basis: c_style.flex_basis,
                            box_sizing_border_box: c_style.box_sizing_border_box,
                            pad_x,
                        }
                    })
                    .collect();

                let start_y = *flow_y + pad_t;
                let flex_child_start = container_idx.map_or(elem_box_start, |(ci, _)| ci + 1);
                next_ctx.current_style = Rc::new(own_style.clone());

                struct FlexPlaced {
                    start: usize,
                    end: usize,
                    width: u32,
                    height: u32,
                    tag: String,
                    has_explicit_h: bool,
                }

                let max_bottom_y = if is_col {
                    let mut placed_cols: Vec<FlexPlaced> = Vec::with_capacity(flex_items.len());
                    let mut cur_y = start_y;
                    for (idx, &(elem_idx, item)) in flex_items.iter().enumerate() {
                        let cw = if let Some(ew) = item_meta[idx].explicit_w {
                            ew
                        } else if align == "stretch" {
                            inner_w
                        } else {
                            item_meta[idx].intrinsic_w
                        };
                        let mut item_ctx = next_ctx.clone();
                        assign_child_sibling_ctx(&mut item_ctx, &child_sibs_rc, elem_idx);
                        let mut col_y = cur_y;
                        let mut col_inline_x = inner_x;
                        let mut col_inline_h = 0;
                        let before = boxes.len();
                        layout_node(
                            item,
                            &item_ctx,
                            sheet,
                            image_sizes,
                            inner_x,
                            cw,
                            &mut col_y,
                            &mut col_inline_x,
                            &mut col_inline_h,
                            boxes,
                        );
                        if col_inline_x > inner_x {
                            col_y += col_inline_h + 6;
                        }
                        let after = boxes.len();
                        let actual_h = boxes[before..after]
                            .iter()
                            .map(|b| b.y + b.height)
                            .max()
                            .unwrap_or(col_y)
                            .saturating_sub(cur_y)
                            .max(item_meta[idx].explicit_floor_h);
                        let actual_w = if item_meta[idx].explicit_w.is_some() || align == "stretch" {
                            cw
                        } else {
                            boxes[before..after]
                                .iter()
                                .map(|b| (b.x + b.width).saturating_sub(inner_x))
                                .max()
                                .unwrap_or(cw)
                                .clamp(24, inner_w.max(24))
                        };
                        let dx = match align {
                            "center" => (inner_w.saturating_sub(actual_w) / 2) as i32,
                            "flex-end" => inner_w.saturating_sub(actual_w) as i32,
                            _ => 0,
                        };
                        if dx != 0 {
                            for b in &mut boxes[before..after] {
                                b.x = ((b.x as i32) + dx).max(0) as u32;
                            }
                        }
                        placed_cols.push(FlexPlaced {
                            start: before,
                            end: after,
                            width: actual_w,
                            height: actual_h,
                            tag: item_meta[idx].tag.clone(),
                            has_explicit_h: item_meta[idx].has_explicit_h,
                        });
                        cur_y += actual_h;
                        if idx + 1 < flex_items.len() {
                            cur_y += gap;
                        }
                    }

                    let sum_h: u32 = placed_cols.iter().map(|p| p.height).sum();
                    let min_gaps = gap.saturating_mul(count.saturating_sub(1));
                    let target_outer_h = own_style
                        .height
                        .map(|h| h.resolve(anchor.3))
                        .or_else(|| own_style.min_height.map(|h| h.resolve(anchor.3)));
                    if let Some(th) = target_outer_h {
                        let target_inner_h = th.saturating_sub(pad_t + pad_b);
                        let free_h = target_inner_h.saturating_sub(sum_h + min_gaps);
                        let sum_grow: f32 = item_meta.iter().map(|m| m.flex_grow).sum();
                        if free_h > 0 && sum_grow > 0.0 {
                            let mut acc_dy = 0i32;
                            for (idx, p) in placed_cols.iter().enumerate() {
                                if acc_dy != 0 {
                                    for b in &mut boxes[p.start..p.end] {
                                        b.y = ((b.y as i32) + acc_dy).max(0) as u32;
                                    }
                                }
                                let g = item_meta[idx].flex_grow;
                                if g > 0.0 {
                                    let add_h = ((free_h as f32) * (g / sum_grow)).round() as u32;
                                    if add_h > 0 && p.start < p.end {
                                        boxes[p.start].height = boxes[p.start].height.max(p.height) + add_h;
                                        acc_dy += add_h as i32;
                                        cur_y += add_h;
                                    }
                                }
                            }
                        } else if free_h > 0 && justify != "flex-start" {
                            let (start_off_y, step_gap_y) =
                                flex_distribute_offsets(justify, count, free_h, gap);
                            let mut target_y = start_y + start_off_y;
                            for p in &placed_cols {
                                let cur_item_y = boxes[p.start..p.end]
                                    .iter()
                                    .map(|b| b.y)
                                    .min()
                                    .unwrap_or(target_y);
                                let dy = target_y as i32 - cur_item_y as i32;
                                if dy != 0 {
                                    for b in &mut boxes[p.start..p.end] {
                                        b.y = ((b.y as i32) + dy).max(0) as u32;
                                    }
                                }
                                target_y += p.height + step_gap_y;
                            }
                        }
                    }
                    cur_y
                } else {
                    let any_flex_sizing = item_meta.iter().any(|m| {
                        m.flex_grow > 0.0 || m.flex_shrink != 1.0 || m.flex_basis.is_some()
                    });
                    let flex_col_w = if flex_count > 0 && fixed_sum > 0 && fixed_sum < usable_w {
                        (usable_w - fixed_sum) / flex_count
                    } else {
                        usable_w / count
                    };
                    let resolve_item_base_w = |m: &FlexItemMeta| -> u32 {
                        if let Some(b_spec) = m.flex_basis {
                            let r = b_spec.resolve(usable_w);
                            if r == 0 {
                                0
                            } else if m.box_sizing_border_box {
                                r
                            } else {
                                r + m.pad_x
                            }
                        } else if let Some(ew) = m.explicit_w {
                            ew
                        } else {
                            m.intrinsic_w
                        }
                    };
                    let mut item_slot_w: Vec<u32> = item_meta
                        .iter()
                        .map(|m| {
                            if any_flex_sizing {
                                resolve_item_base_w(m).clamp(24, inner_w.max(24))
                            } else if is_wrap {
                                m.explicit_w.unwrap_or(m.intrinsic_w).clamp(24, inner_w.max(24))
                            } else if justify != "flex-start" {
                                if let Some(ew) = m.explicit_w {
                                    ew
                                } else if fixed_sum > 0 && flex_count > 0 && fixed_sum < usable_w {
                                    flex_col_w
                                } else {
                                    m.intrinsic_w.min((usable_w / count).max(24))
                                }
                            } else if fixed_sum > 0 && flex_count > 0 && fixed_sum < usable_w {
                                m.explicit_w.unwrap_or(flex_col_w)
                            } else {
                                usable_w / count
                            }
                            .max(24)
                        })
                        .collect();
                    if any_flex_sizing && !is_wrap {
                        let base_vals: Vec<u32> = item_meta.iter().map(resolve_item_base_w).collect();
                        let sum_base: u32 = base_vals.iter().sum();
                        if sum_base <= usable_w {
                            let sum_grow: f32 = item_meta.iter().map(|m| m.flex_grow).sum();
                            if sum_grow > 0.0 {
                                let extra = (usable_w - sum_base) as f32;
                                for (idx, m) in item_meta.iter().enumerate() {
                                    let grown = base_vals[idx] as f32 + extra * (m.flex_grow / sum_grow);
                                    item_slot_w[idx] = (grown.round() as u32).clamp(24, inner_w.max(24));
                                }
                            }
                        } else {
                            let overflow = (sum_base - usable_w) as f32;
                            let denom: f32 = item_meta
                                .iter()
                                .enumerate()
                                .map(|(idx, m)| (base_vals[idx].max(24) as f32) * m.flex_shrink)
                                .sum();
                            if denom > 0.0 {
                                for (idx, m) in item_meta.iter().enumerate() {
                                    let w = base_vals[idx].max(24) as f32;
                                    let cut = overflow * ((w * m.flex_shrink) / denom);
                                    item_slot_w[idx] = ((w - cut).round().max(24.0) as u32).min(inner_w.max(24));
                                }
                            }
                        }
                    }

                    let mut flex_lines: Vec<Vec<(usize, u32)>> = Vec::new();
                    if is_wrap {
                        let mut cur_line: Vec<(usize, u32)> = Vec::new();
                        let mut cur_w = 0u32;
                        for (idx, &cw) in item_slot_w.iter().enumerate() {
                            let needed = if cur_line.is_empty() { cw } else { gap + cw };
                            if !cur_line.is_empty() && cur_w + needed > inner_w {
                                flex_lines.push(cur_line);
                                cur_line = vec![(idx, cw)];
                                cur_w = cw;
                            } else {
                                cur_line.push((idx, cw));
                                cur_w += needed;
                            }
                        }
                        if !cur_line.is_empty() {
                            flex_lines.push(cur_line);
                        }
                    } else {
                        flex_lines.push(
                            item_slot_w
                                .iter()
                                .enumerate()
                                .map(|(i, &w)| (i, w))
                                .collect(),
                        );
                    }

                    let mut cur_line_y = start_y;
                    for (line_idx, line) in flex_lines.iter().enumerate() {
                        let mut placed: Vec<FlexPlaced> = Vec::with_capacity(line.len());
                        for &(idx, cw) in line {
                            let (elem_idx, item_node) = flex_items[idx];
                            let mut item_ctx = next_ctx.clone();
                            assign_child_sibling_ctx(&mut item_ctx, &child_sibs_rc, elem_idx);
                            let mut col_y = cur_line_y;
                            let mut col_inline_x = inner_x;
                            let mut col_inline_h = 0;
                            let before = boxes.len();
                            layout_node(
                                item_node,
                                &item_ctx,
                                sheet,
                                image_sizes,
                                inner_x,
                                cw,
                                &mut col_y,
                                &mut col_inline_x,
                                &mut col_inline_h,
                                boxes,
                            );
                            if col_inline_x > inner_x {
                                col_y += col_inline_h + 6;
                            }
                            let after = boxes.len();
                            let actual_h = boxes[before..after]
                                .iter()
                                .map(|b| b.y + b.height)
                                .max()
                                .unwrap_or(col_y)
                                .saturating_sub(cur_line_y)
                                .max(item_meta[idx].explicit_floor_h);
                            let actual_w = if item_meta[idx].explicit_w.is_some()
                                || item_meta[idx].flex_grow > 0.0
                                || item_meta[idx].flex_basis.is_some()
                                || (!is_wrap && justify == "flex-start")
                            {
                                cw
                            } else {
                                boxes[before..after]
                                    .iter()
                                    .map(|b| (b.x + b.width).saturating_sub(inner_x))
                                    .max()
                                    .unwrap_or(cw)
                                    .clamp(24, inner_w.max(24))
                            };
                            placed.push(FlexPlaced {
                                start: before,
                                end: after,
                                width: actual_w,
                                height: actual_h,
                                tag: item_meta[idx].tag.clone(),
                                has_explicit_h: item_meta[idx].has_explicit_h,
                            });
                        }

                        let line_n = placed.len() as u32;
                        let line_max_h = placed.iter().map(|p| p.height).max().unwrap_or(0);
                        let sum_w: u32 = placed.iter().map(|p| p.width).sum();
                        let min_gaps = gap.saturating_mul(line_n.saturating_sub(1));
                        let free_w = inner_w.saturating_sub(sum_w + min_gaps);
                        let (start_off, step_gap) =
                            flex_distribute_offsets(justify, line_n, free_w, gap);

                        let mut cur_x = inner_x + start_off;
                        for p in &placed {
                            let dx = (cur_x as i32) - (inner_x as i32);
                            let dy = match align {
                                "center" => (line_max_h.saturating_sub(p.height) / 2) as i32,
                                "flex-end" => line_max_h.saturating_sub(p.height) as i32,
                                _ => 0,
                            };
                            if dx != 0 || dy != 0 {
                                for b in &mut boxes[p.start..p.end] {
                                    b.x = ((b.x as i32) + dx).max(0) as u32;
                                    b.y = ((b.y as i32) + dy).max(0) as u32;
                                }
                            }
                            if align == "stretch" && !p.has_explicit_h && p.end > p.start {
                                let first = &mut boxes[p.start];
                                if first.tag == p.tag
                                    && (first.bg_color.is_some() || first.border_color.is_some())
                                {
                                    first.height = first.height.max(line_max_h);
                                }
                            }
                            cur_x += p.width + step_gap;
                        }
                        cur_line_y += line_max_h;
                        if line_idx + 1 < flex_lines.len() {
                            cur_line_y += gap;
                        }
                    }
                    cur_line_y
                };

                if let Some((ci, box_start_y)) = container_idx {
                    let natural_h = (max_bottom_y + pad_b)
                        .saturating_sub(box_start_y)
                        .max(pad_t + pad_b + 16);
                    let mut total_h = natural_h;
                    if let Some(mh_spec) = own_style.min_height {
                        total_h = total_h.max(mh_spec.resolve(anchor.3).max(pad_t + pad_b + 12));
                    }
                    if let Some(h_spec) = own_style.height {
                        total_h = h_spec.resolve(anchor.3).max(pad_t + pad_b + 12);
                    }
                    if let Some(mh_spec) = own_style.max_height {
                        total_h = total_h.min(mh_spec.resolve(anchor.3).max(pad_t + pad_b + 12));
                    }
                    boxes[ci].height = total_h;
                    boxes[ci].border_radius = resolve_border_radius(&own_style, box_avail_w, total_h);
                    finalize_container_overflow(
                        boxes,
                        Some(ci),
                        flex_child_start,
                        flow_base_x,
                        box_start_y,
                        box_avail_w,
                        natural_h,
                        total_h,
                        own_style.overflow,
                        own_id_for_scroll,
                        &ctx.scroll_offsets,
                    );
                    *flow_y = box_start_y + total_h + own_style.margin_bottom.max(12);
                } else {
                    *flow_y = max_bottom_y + own_style.margin_bottom;
                }
            } else if is_box_container {
                // 2. KAPSAYICI KART / KUTU (Container Box)
                let (pad_t, pad_r, pad_b, pad_l) = if own_style.has_explicit_padding {
                    (
                        own_style.padding_top,
                        own_style.padding_right,
                        own_style.padding_bottom,
                        own_style.padding_left,
                    )
                } else {
                    (8, 8, 8, 8)
                };
                let pad_vis = pad_l.max(pad_t);
                let box_start_y = *flow_y;
                let container_idx = boxes.len();
                boxes.push(LayoutBox {
                    tag: tag_name.clone(),
                    text: String::new(),
                    x: flow_base_x,
                    y: box_start_y,
                    width: box_avail_w,
                    height: 0,
                    color: own_style.color.clone(),
                    bg_color: own_style.bg_color.clone(),
                    border_color: own_style.border_color.clone(),
                    font_size: own_style.font_size,
                    padding: pad_vis,
                    text_align: own_style.text_align.clone(),
                    href: None,
                    image_src: own_style.bg_image.clone(),
                    onclick: None,
                    input_name: None,
                    form_action: None,
                    is_submit: false,
                    is_password: false,
                    is_post_form: false,
                    is_multiline: false,
                    is_checked: false,
                    control_value: None,
                    border_radius: own_style.border_radius,
                    has_shadow: own_style.shadow_layers > 0,
                    shadow_layers: own_style.shadow_layers,
                    shadow_dx: own_style.shadow_dx,
                    shadow_dy: own_style.shadow_dy,
                    shadow_blur: own_style.shadow_blur,
                    shadow_alpha: own_style.shadow_alpha,
                    shadow_color: own_style.shadow_color.clone(),
                    is_bold: own_style.font_bold.unwrap_or(false),
                    font_weight: own_style.font_weight.unwrap_or(400),
                    is_italic: own_style.font_italic.unwrap_or(false),
                    z_index: eff_z,
                    opacity_pct: eff_opacity_pct,
                    font_family: own_style.font_family.clone(),
                    hover_color: own_style.hover_color.clone(),
                    hover_bg_color: own_style.hover_bg_color.clone(),
                    focus_border_color: None,
                    focus_bg_color: None,
                    is_fixed: false,
                    sticky_top: None,
                    has_oninput: false,
                    text_decoration: 0,
                    border_sides: own_style.border_sides,
                    has_onkey: false,
                    has_onsubmit: false,
                    object_fit: own_style.bg_size,
                    hidden_by_visibility: eff_hidden,
                    ..Default::default()
                });

                next_ctx.container_painted_bg = true;
                next_ctx.current_style = Rc::new(own_style.clone());
                *flow_y += pad_t;
                let inner_x = flow_base_x + pad_l;
                let inner_w = box_avail_w.saturating_sub(pad_l + pad_r).max(80);
                let mut inner_inline_x = inner_x;
                let mut inner_inline_h = 0;

                if let Some(ref bs) = before_style {
                    emit_pseudo_element_box(
                        bs,
                        &next_ctx,
                        inner_x,
                        inner_w,
                        flow_y,
                        &mut inner_inline_x,
                        &mut inner_inline_h,
                        boxes,
                    );
                }
                let mut elem_idx = 0usize;
                for child in &node.children {
                    let mut child_ctx = next_ctx.clone();
                    if matches!(child.node_type, NodeType::Element(_)) {
                        let idx_now = elem_idx;
                        elem_idx += 1;
                        assign_child_sibling_ctx(&mut child_ctx, &child_sibs_rc, idx_now);
                        if tag_name == "fieldset"
                            && let NodeType::Element(ct) = &child.node_type
                            && ct == "legend"
                        {
                            let mut raw_leg = String::new();
                            collect_plain_text(child, &mut raw_leg);
                            let leg_text = raw_leg.split_whitespace().collect::<Vec<_>>().join(" ");
                            if !leg_text.is_empty() {
                                let leg_own = extract_own_attrs(child);
                                let pos = child_sibs_rc
                                    .get(idx_now)
                                    .map_or_else(SiblingPos::default, |s| s.sibling_pos());
                                let leg_style = sheet.resolve_element_style_pos(
                                    "legend",
                                    leg_own.id.as_deref(),
                                    &leg_own.classes,
                                    &leg_own.attrs,
                                    pos,
                                    &child_sibs_rc,
                                    idx_now,
                                    &next_ctx.ancestors,
                                    &leg_own.inline_decls,
                                    ctx.viewport_width,
                                    &next_ctx.inherited_css_vars,
                                );
                                let leg_fs = leg_style.font_size.clamp(12, 20);
                                let leg_w = (measure_text_px(
                                    &leg_text,
                                    leg_fs,
                                    leg_style.font_family.as_deref(),
                                    leg_style.font_weight.unwrap_or(700),
                                    leg_style.font_italic.unwrap_or(false),
                                ) + 18)
                                    .min(box_avail_w.saturating_sub(24).max(40));
                                let leg_h = leg_fs + 10;
                                boxes.push(LayoutBox {
                                    tag: "legend".to_string(),
                                    text: leg_text,
                                    x: flow_base_x + 12,
                                    y: box_start_y.saturating_sub(leg_h / 2),
                                    width: leg_w,
                                    height: leg_h,
                                    color: if leg_style.color == "black" {
                                        own_style.color.clone()
                                    } else {
                                        leg_style.color.clone()
                                    },
                                    bg_color: leg_style
                                        .bg_color
                                        .or_else(|| own_style.bg_color.clone())
                                        .or_else(|| Some("#ffffff".to_string())),
                                    border_color: leg_style.border_color,
                                    font_size: leg_fs,
                                    padding: 4,
                                    text_align: "center".to_string(),
                                    border_radius: leg_style.border_radius.max(4),
                                    is_bold: true,
                                    font_weight: leg_style.font_weight.unwrap_or(700),
                                    font_family: leg_style.font_family.clone(),
                                    z_index: eff_z,
                                    opacity_pct: eff_opacity_pct,
                                    border_sides: leg_style.border_sides,
                                    hidden_by_visibility: eff_hidden,
                                    ..Default::default()
                                });
                            }
                            continue;
                        }
                    }
                    layout_node(
                        child,
                        &child_ctx,
                        sheet,
                        image_sizes,
                        inner_x,
                        inner_w,
                        flow_y,
                        &mut inner_inline_x,
                        &mut inner_inline_h,
                        boxes,
                    );
                }

                if let Some(ref afs) = after_style {
                    emit_pseudo_element_box(
                        afs,
                        &next_ctx,
                        inner_x,
                        inner_w,
                        flow_y,
                        &mut inner_inline_x,
                        &mut inner_inline_h,
                        boxes,
                    );
                }

                if inner_inline_x > inner_x {
                    *flow_y += inner_inline_h + 8;
                }

                let content_end_y = (*flow_y).saturating_sub(4);
                let natural_h = content_end_y
                    .saturating_sub(box_start_y)
                    .saturating_add(pad_b)
                    .max(pad_t + pad_b + 16);
                let mut total_h = natural_h;
                if let Some(min_h_spec) = own_style.min_height {
                    total_h = total_h.max(min_h_spec.resolve(anchor.3).max(pad_t + pad_b + 12));
                }
                if own_style.height.is_none()
                    && let Some(ah) = aspect_height_for_width(box_avail_w, own_style.aspect_ratio_milli)
                {
                    total_h = total_h.max(ah);
                }
                if let Some(h_spec) = own_style.height {
                    total_h = h_spec.resolve(anchor.3).max(pad_t + pad_b + 12);
                }
                if let Some(mh_spec) = own_style.max_height {
                    total_h = total_h.min(mh_spec.resolve(anchor.3).max(pad_t + pad_b + 12));
                }
                boxes[container_idx].height = total_h;
                boxes[container_idx].border_radius =
                    resolve_border_radius(&own_style, box_avail_w, total_h);
                finalize_container_overflow(
                    boxes,
                    Some(container_idx),
                    container_idx + 1,
                    flow_base_x,
                    box_start_y,
                    box_avail_w,
                    natural_h,
                    total_h,
                    own_style.overflow,
                    own_id_for_scroll,
                    &ctx.scroll_offsets,
                );
                *flow_y = box_start_y + total_h + own_style.margin_bottom.max(12);
            } else {
                // 3. Normal blok / inline element çocukları
                let block_start_y = *flow_y;
                next_ctx.current_style = Rc::new(own_style.clone());
                if let Some(ref bs) = before_style {
                    emit_pseudo_element_box(
                        bs,
                        &next_ctx,
                        flow_base_x,
                        box_avail_w,
                        flow_y,
                        flow_inline_x,
                        flow_inline_h,
                        boxes,
                    );
                }
                let mut elem_idx = 0usize;
                for child in &node.children {
                    let mut child_ctx = next_ctx.clone();
                    if matches!(child.node_type, NodeType::Element(_)) {
                        assign_child_sibling_ctx(&mut child_ctx, &child_sibs_rc, elem_idx);
                        elem_idx += 1;
                    }
                    layout_node(
                        child,
                        &child_ctx,
                        sheet,
                        image_sizes,
                        flow_base_x,
                        box_avail_w,
                        flow_y,
                        flow_inline_x,
                        flow_inline_h,
                        boxes,
                    );
                }

                if let Some(ref afs) = after_style {
                    emit_pseudo_element_box(
                        afs,
                        &next_ctx,
                        flow_base_x,
                        box_avail_w,
                        flow_y,
                        flow_inline_x,
                        flow_inline_h,
                        boxes,
                    );
                }

                if !is_inline_tag && *flow_inline_x > flow_base_x {
                    *flow_y += *flow_inline_h + 12;
                    *flow_inline_x = flow_base_x;
                    *flow_inline_h = 0;
                }
                if !is_inline_tag
                    && let Some(min_h_spec) = own_style.min_height
                {
                    let min_end = block_start_y + min_h_spec.resolve(anchor.3);
                    if *flow_y < min_end {
                        *flow_y = min_end;
                    }
                }
                if !is_inline_tag
                    && own_style.height.is_none()
                    && let Some(ah) = aspect_height_for_width(box_avail_w, own_style.aspect_ratio_milli)
                {
                    let ar_end = block_start_y + ah;
                    if *flow_y < ar_end {
                        *flow_y = ar_end;
                    }
                }
                if !is_inline_tag
                    && let Some(h_spec) = own_style.height
                {
                    *flow_y = block_start_y + h_spec.resolve(anchor.3);
                }
                if !is_inline_tag && !is_abs && own_style.margin_bottom > 0 {
                    *flow_y += own_style.margin_bottom;
                }
            }

            if is_rel {
                let dx = own_style
                    .left
                    .map(|o| o.resolve(anchor.2 as i32))
                    .or_else(|| own_style.right.map(|r| -r.resolve(anchor.2 as i32)))
                    .unwrap_or(0);
                let dy = own_style
                    .top
                    .map(|o| o.resolve(anchor.3 as i32))
                    .or_else(|| own_style.bottom.map(|b| -b.resolve(anchor.3 as i32)))
                    .unwrap_or(0);
                shift_boxes_slice(&mut boxes[elem_box_start..], dx, dy);
            } else if is_abs {
                finalize_absolute_slice(&mut boxes[elem_box_start..], anchor, &own_style);
            }
            apply_transform_to_boxes(&mut boxes[elem_box_start..], &own_style);
            for b in &mut boxes[elem_box_start..] {
                if b.anim_name.is_none() && own_style.anim_name.is_some() {
                    b.anim_name = own_style.anim_name.clone();
                    b.anim_duration_ms = own_style.anim_duration_ms;
                    b.anim_infinite = own_style.anim_infinite;
                }
                if b.transition_ms == 0 && own_style.transition_ms > 0 {
                    b.transition_ms = own_style.transition_ms;
                }
                if b.selection_bg.is_none() && eff_sel_bg.is_some() {
                    b.selection_bg = eff_sel_bg.clone();
                }
                if b.selection_color.is_none() && eff_sel_color.is_some() {
                    b.selection_color = eff_sel_color.clone();
                }
            }

            if is_fixed {
                for b in &mut boxes[elem_box_start..] {
                    b.is_fixed = true;
                    b.sticky_top = None;
                    b.sticky_bottom = None;
                    b.sticky_left = None;
                    b.sticky_right = None;
                    b.sticky_bounds = None;
                }
            } else if is_sticky && elem_box_start < boxes.len() {
                let gx0 = boxes[elem_box_start..].iter().map(|b| b.x).min().unwrap_or(0);
                let gy0 = boxes[elem_box_start..].iter().map(|b| b.y).min().unwrap_or(0);
                let gx1 = boxes[elem_box_start..]
                    .iter()
                    .map(|b| b.x + b.width)
                    .max()
                    .unwrap_or(gx0);
                let gy1 = boxes[elem_box_start..]
                    .iter()
                    .map(|b| b.y + b.height)
                    .max()
                    .unwrap_or(gy0);
                for b in &mut boxes[elem_box_start..] {
                    if !b.is_fixed
                        && b.sticky_top.is_none()
                        && b.sticky_bottom.is_none()
                        && b.sticky_left.is_none()
                        && b.sticky_right.is_none()
                    {
                        let off_l = b.x.saturating_sub(gx0) as i32;
                        let off_t = b.y.saturating_sub(gy0) as i32;
                        let tail_r = gx1.saturating_sub(b.x + b.width) as i32;
                        let tail_b = gy1.saturating_sub(b.y + b.height) as i32;
                        b.sticky_top = sticky_base_top.map(|v| v + off_t);
                        b.sticky_bottom = sticky_base_bottom.map(|v| v + tail_b);
                        b.sticky_left = sticky_base_left.map(|v| v + off_l);
                        b.sticky_right = sticky_base_right.map(|v| v + tail_r);
                        b.sticky_rel_insets = (off_l, off_t, tail_r, tail_b);
                    }
                }
            } else if !is_sticky
                && !is_fixed
                && !is_inline_tag
                && !matches!(tag_name.as_str(), "body" | "html" | "document")
                && elem_box_start < boxes.len()
            {
                let has_unbounded_sticky = boxes[elem_box_start..].iter().any(|b| {
                    !b.is_fixed
                        && b.sticky_bounds.is_none()
                        && (b.sticky_top.is_some()
                            || b.sticky_bottom.is_some()
                            || b.sticky_left.is_some()
                            || b.sticky_right.is_some())
                });
                if has_unbounded_sticky {
                    let (cp_t, cp_r, cp_b, cp_l) = if is_box_container {
                        (
                            own_style.padding_top,
                            own_style.padding_right,
                            own_style.padding_bottom,
                            own_style.padding_left,
                        )
                    } else {
                        (0, 0, 0, 0)
                    };
                    let min_x = flow_base_x.saturating_add(cp_l) as i32;
                    let max_x = flow_base_x
                        .saturating_add(box_avail_w)
                        .saturating_sub(cp_r)
                        .max(flow_base_x + 24) as i32;
                    let raw_min_y = boxes[elem_box_start..]
                        .iter()
                        .map(|b| b.y)
                        .min()
                        .unwrap_or(*flow_y);
                    let raw_max_y = boxes[elem_box_start..]
                        .iter()
                        .map(|b| b.y + b.height)
                        .max()
                        .unwrap_or(*flow_y)
                        .max(*flow_y);
                    let min_y = raw_min_y.saturating_add(cp_t) as i32;
                    let max_y = raw_max_y.saturating_sub(cp_b).max(min_y as u32) as i32;
                    for b in &mut boxes[elem_box_start..] {
                        if !b.is_fixed
                            && b.sticky_bounds.is_none()
                            && (b.sticky_top.is_some()
                                || b.sticky_bottom.is_some()
                                || b.sticky_left.is_some()
                                || b.sticky_right.is_some())
                        {
                            let (il, it, ir, ib) = b.sticky_rel_insets;
                            b.sticky_bounds = Some((min_x + il, min_y + it, max_x - ir, max_y - ib));
                        }
                    }
                }
            }

            if let Some(root_z) = ctx.stack_root_z {
                let local_z = next_ctx.stack_local_z;
                for b in &mut boxes[elem_box_start..] {
                    if b.z_ctx.is_none() {
                        b.z_ctx = Some((root_z, local_z));
                    }
                }
            }
        }

        NodeType::Text(text) => {
            let current_tag = ctx.tag.as_str();
            let mut style = (*ctx.current_style).clone();
            let tf_mode = style
                .text_transform
                .or(ctx.inherited_text_transform)
                .unwrap_or(0);
            let ls = style
                .letter_spacing
                .or(ctx.inherited_letter_spacing)
                .unwrap_or(0);
            let text_owned = apply_text_transform(text, tf_mode);
            let text = &text_owned;

            if ctx.href.is_some() && style.color == "black" {
                style.color = "#1d4ed8".to_string();
            }

            // Ebeveyn `.kart` / `<div>` zaten kart arka planını çizdiyse, içindeki düz metin
            // satırlarının her birine tekrar tekrar çerçeve/arka plan basma!
            if ctx.container_painted_bg
                && matches!(current_tag, "p" | "li" | "div" | "span" | "td" | "th")
            {
                style.bg_color = None;
                style.border_color = None;
                style.border_sides = 0;
                style.hover_bg_color = None;
                style.has_shadow = false;
            }
            let text_font_weight = style.font_weight.unwrap_or_else(|| {
                if matches!(current_tag, "h1" | "h2" | "h3" | "strong" | "b" | "th")
                    || style.font_bold == Some(true)
                {
                    700
                } else {
                    400
                }
            });
            let text_is_bold = style.font_bold.unwrap_or(text_font_weight >= 600);
            let text_is_italic = style
                .font_italic
                .unwrap_or(matches!(current_tag, "em" | "i"));
            let ws = style
                .white_space
                .as_deref()
                .unwrap_or(if current_tag == "pre" { "pre" } else { "normal" });
            let is_nowrap = ws == "nowrap";
            let is_pre = ws == "pre" || ws == "pre-wrap";

            let pad_t = style.padding_top;
            let pad_l = style.padding_left;
            let pad_r = style.padding_right;
            let pad_b = style.padding_bottom;
            let pad = style.padding;
            let base_line_h = style
                .line_height
                .map_or(style.font_size + 10, |lh| lh.resolve(style.font_size));
            let line_height = base_line_h + pad_t + pad_b;

            // GERÇEK SATIR İÇİ (INLINE) AKIŞ:
            // Uzun/kısa tüm inline öğeler (`a`, `span`, `b`, `em`, `code`, `button`, `inline-block`)
            // ve karma `<p>`/`<li>`/`<div>` içindeki metin düğümleri mevcut satır genişliğine göre
            // kelimelerle akıp gerektiğinde bir alt satıra taşar (`white-space: nowrap` hariç)!
            let is_inline_flow = ((is_inline_html_tag(current_tag) && style.display != "block")
                || style.display == "inline-block"
                || style.display == "inline"
                || (matches!(current_tag, "p" | "li" | "div" | "td")
                    && (*inline_x > base_x || ctx.parent_has_inline_children)))
                && !is_pre;

            if is_inline_flow {
                let is_pill_or_btn = current_tag == "button"
                    || style.bg_color.is_some()
                    || style.border_color.is_some();
                let extra_w = if is_pill_or_btn { 16 } else { 4 } + pad_l + pad_r;
                let row_gap = if is_pill_or_btn { 10 } else { 6 };
                let words: Vec<&str> = text.split_whitespace().collect();

                if is_nowrap && !words.is_empty() {
                    let is_ellipsis =
                        style.overflow == OverflowMode::Hidden && style.text_overflow_ellipsis;
                    let raw_line = words.join(" ");
                    let max_box_w = effective_box_width(avail_width, &style).max(40);
                    let single_line = if is_ellipsis {
                        truncate_with_ellipsis(
                            &raw_line,
                            max_box_w.saturating_sub(extra_w),
                            style.font_size,
                            style.font_family.as_deref(),
                            text_font_weight,
                            text_is_italic,
                            ls,
                        )
                    } else {
                        raw_line
                    };
                    let single_w = (measure_text_px_with_spacing(
                        &single_line,
                        style.font_size,
                        style.font_family.as_deref(),
                        text_font_weight,
                        text_is_italic,
                        ls,
                    ) + extra_w)
                        .max(40);
                    if *inline_x + single_w > base_x + avail_width && *inline_x > base_x {
                        *current_y += (*last_inline_height).max(line_height) + 6;
                        *inline_x = base_x;
                        *last_inline_height = 0;
                    }
                    let clamped_w = if is_ellipsis {
                        single_w.min(max_box_w)
                    } else {
                        single_w.min(ctx.viewport_width.max(avail_width))
                    };
                    let inline_y = if style.vertical_align.as_deref() == Some("middle")
                        && *last_inline_height > line_height
                    {
                        *current_y + (*last_inline_height - line_height) / 2
                    } else {
                        *current_y
                    };
                    boxes.push(LayoutBox {
                        tag: current_tag.to_string(),
                        text: single_line,
                        x: *inline_x,
                        y: inline_y,
                        width: clamped_w,
                        height: line_height,
                        color: style.color.clone(),
                        bg_color: style.bg_color.clone(),
                        border_color: style.border_color.clone(),
                        font_size: style.font_size,
                        padding: pad,
                        text_align: style.text_align.clone(),
                        href: ctx.href.clone(),
                        image_src: style.bg_image.clone(),
                        object_fit: style.bg_size,
                        onclick: ctx.onclick.clone(),
                        input_name: None,
                        form_action: if current_tag == "button" {
                            ctx.form_action.clone()
                        } else {
                            None
                        },
                        is_submit: current_tag == "button"
                            && ctx.form_action.is_some()
                            && ctx.onclick.is_none(),
                        is_password: false,
                        is_post_form: ctx.form_method_post,
                        is_multiline: false,
                        is_checked: false,
                        control_value: None,
                        border_radius: resolve_border_radius(&style, clamped_w, line_height),
                        has_shadow: style.has_shadow,
                        shadow_layers: style.shadow_layers,
                        shadow_dx: style.shadow_dx,
                        shadow_dy: style.shadow_dy,
                        shadow_blur: style.shadow_blur,
                        shadow_alpha: style.shadow_alpha,
                        shadow_color: style.shadow_color.clone(),
                        is_bold: text_is_bold,
                        font_weight: text_font_weight,
                        is_italic: text_is_italic,
                        z_index: style.z_index,
                        opacity_pct: style.opacity_pct.unwrap_or(100),
                        font_family: style.font_family.clone(),
                        hover_color: style.hover_color.clone(),
                        hover_bg_color: style.hover_bg_color.clone(),
                        focus_border_color: None,
                        focus_bg_color: None,
                        is_fixed: false,
                        sticky_top: None,
                        has_oninput: false,
                        text_decoration: style.text_decoration,
                        border_sides: style.border_sides,
                        has_onkey: false,
                        has_onsubmit: current_tag == "button" && ctx.form_has_onsubmit,
                        letter_spacing: ls,
                        selection_bg: ctx.inherited_selection_bg.clone(),
                        selection_color: ctx.inherited_selection_color.clone(),
                        hidden_by_visibility: ctx.visibility_hidden,
                        ..Default::default()
                    });
                    *inline_x += clamped_w + row_gap;
                    *last_inline_height = (*last_inline_height).max(line_height);
                    return;
                }

                let mut wi = 0usize;
                if words.len() <= 3 && !words.is_empty() && *inline_x > base_x {
                    let phrase = words.join(" ");
                    let phrase_w = measure_text_px_with_spacing(
                        &phrase,
                        style.font_size,
                        style.font_family.as_deref(),
                        text_font_weight,
                        text_is_italic,
                        ls,
                    ) + extra_w;
                    if phrase_w <= avail_width && *inline_x + phrase_w > base_x + avail_width {
                        *current_y += (*last_inline_height).max(line_height) + 6;
                        *inline_x = base_x;
                        *last_inline_height = 0;
                    }
                }

                while wi < words.len() {
                    let first_word_w = measure_text_px_with_spacing(
                        words[wi],
                        style.font_size,
                        style.font_family.as_deref(),
                        text_font_weight,
                        text_is_italic,
                        ls,
                    ) + extra_w;
                    if *inline_x + first_word_w > base_x + avail_width && *inline_x > base_x {
                        *current_y += (*last_inline_height).max(line_height) + 6;
                        *inline_x = base_x;
                        *last_inline_height = 0;
                    }
                    let rem_w = (base_x + avail_width).saturating_sub(*inline_x).max(first_word_w);
                    let mut seg = words[wi].to_string();
                    wi += 1;
                    while wi < words.len() {
                        let cand = format!("{seg} {}", words[wi]);
                        let cand_w = measure_text_px_with_spacing(
                            &cand,
                            style.font_size,
                            style.font_family.as_deref(),
                            text_font_weight,
                            text_is_italic,
                            ls,
                        ) + extra_w;
                        if cand_w <= rem_w {
                            seg = cand;
                            wi += 1;
                        } else {
                            break;
                        }
                    }

                    let item_w = (measure_text_px_with_spacing(
                        &seg,
                        style.font_size,
                        style.font_family.as_deref(),
                        text_font_weight,
                        text_is_italic,
                        ls,
                    ) + extra_w)
                        .min(avail_width.max(40));
                    let inline_y = if style.vertical_align.as_deref() == Some("middle")
                        && *last_inline_height > line_height
                    {
                        *current_y + (*last_inline_height - line_height) / 2
                    } else {
                        *current_y
                    };
                    boxes.push(LayoutBox {
                        tag: current_tag.to_string(),
                        text: seg,
                        x: *inline_x,
                        y: inline_y,
                        width: item_w,
                        height: line_height,
                        color: style.color.clone(),
                        bg_color: style.bg_color.clone(),
                        border_color: style.border_color.clone(),
                        font_size: style.font_size,
                        padding: pad,
                        text_align: style.text_align.clone(),
                        href: ctx.href.clone(),
                        image_src: style.bg_image.clone(),
                        object_fit: style.bg_size,
                        onclick: ctx.onclick.clone(),
                        input_name: None,
                        form_action: if current_tag == "button" {
                            ctx.form_action.clone()
                        } else {
                            None
                        },
                        is_submit: current_tag == "button"
                            && ctx.form_action.is_some()
                            && ctx.onclick.is_none(),
                        is_password: false,
                        is_post_form: ctx.form_method_post,
                        is_multiline: false,
                        is_checked: false,
                        control_value: None,
                        border_radius: resolve_border_radius(&style, item_w, line_height),
                        has_shadow: style.has_shadow,
                        shadow_layers: style.shadow_layers,
                        shadow_dx: style.shadow_dx,
                        shadow_dy: style.shadow_dy,
                        shadow_blur: style.shadow_blur,
                        shadow_alpha: style.shadow_alpha,
                        shadow_color: style.shadow_color.clone(),
                        is_bold: text_is_bold,
                        font_weight: text_font_weight,
                        is_italic: text_is_italic,
                        z_index: style.z_index,
                        opacity_pct: style.opacity_pct.unwrap_or(100),
                        font_family: style.font_family.clone(),
                        hover_color: style.hover_color.clone(),
                        hover_bg_color: style.hover_bg_color.clone(),
                        focus_border_color: None,
                        focus_bg_color: None,
                        is_fixed: false,
                        sticky_top: None,
                        has_oninput: false,
                        text_decoration: style.text_decoration,
                        border_sides: style.border_sides,
                        has_onkey: false,
                        has_onsubmit: current_tag == "button" && ctx.form_has_onsubmit,
                        letter_spacing: ls,
                        selection_bg: ctx.inherited_selection_bg.clone(),
                        selection_color: ctx.inherited_selection_color.clone(),
                        hidden_by_visibility: ctx.visibility_hidden,
                        ..Default::default()
                    });

                    *inline_x += item_w + row_gap;
                    *last_inline_height = (*last_inline_height).max(line_height);
                }
                return;
            }

            // Normal blok kutuya geçmeden önce açık inline satırı varsa kapat:
            if *inline_x > base_x {
                *current_y += *last_inline_height + 12;
                *inline_x = base_x;
                *last_inline_height = 0;
            }

            let list_marker = if current_tag == "li" {
                match style.list_style_type.unwrap_or(ListStyleType::Disc) {
                    ListStyleType::None => None,
                    ListStyleType::Disc => Some("• ".to_string()),
                    ListStyleType::Circle => Some("◦ ".to_string()),
                    ListStyleType::Square => Some("▪ ".to_string()),
                    ListStyleType::Decimal => Some(format!("{}. ", ctx.current_type_pos.max(1))),
                }
            } else {
                None
            };
            let is_list_item = list_marker.is_some();
            let x = if is_list_item { base_x + 16 } else { base_x };
            let width = if is_list_item {
                avail_width.saturating_sub(16).max(60)
            } else {
                avail_width
            };

            let formatted_text = match list_marker {
                Some(prefix) => format!("{prefix}{text}"),
                None => text.clone(),
            };

            let is_ellipsis =
                is_nowrap && style.overflow == OverflowMode::Hidden && style.text_overflow_ellipsis;
            let inner_wrap_w = width.saturating_sub(pad * 2 + 12).max(60);
            let lines: Vec<String> = if is_pre {
                let raw_lines: Vec<String> = formatted_text
                    .split('\n')
                    .map(|l| l.trim_end_matches('\r').to_string())
                    .collect();
                if raw_lines.is_empty() {
                    vec![formatted_text]
                } else {
                    raw_lines
                }
            } else if is_nowrap {
                let single_raw = formatted_text.split_whitespace().collect::<Vec<_>>().join(" ");
                if is_ellipsis {
                    let max_text_w = width.saturating_sub(pad * 2 + 12).max(20);
                    vec![truncate_with_ellipsis(
                        &single_raw,
                        max_text_w,
                        style.font_size,
                        style.font_family.as_deref(),
                        text_font_weight,
                        text_is_italic,
                        ls,
                    )]
                } else {
                    vec![single_raw]
                }
            } else {
                wrap_text_with_break(
                    &formatted_text,
                    inner_wrap_w,
                    style.font_size,
                    style.font_family.as_deref(),
                    text_font_weight,
                    text_is_italic,
                    ls,
                    style.word_break.unwrap_or_default(),
                )
            };
            let line_count = lines.len();

            // Eğer çok satırlı bir paragrafın kendi bg/border'ı varsa onu da tek bir arka plan kutusunda birleştir:
            let has_own_frame = line_count > 1
                && (style.bg_color.is_some()
                    || style.bg_image.is_some()
                    || (style.border_color.is_some() && style.border_sides != 0));
            if has_own_frame {
                let total_frame_h =
                    (line_count as u32) * (base_line_h + 4) + pad * 2;
                boxes.push(LayoutBox {
                    tag: current_tag.to_string(),
                    text: String::new(),
                    x,
                    y: *current_y,
                    width,
                    height: total_frame_h,
                    color: style.color.clone(),
                    bg_color: style.bg_color.clone(),
                    border_color: style.border_color.clone(),
                    font_size: style.font_size,
                    padding: pad,
                    text_align: style.text_align.clone(),
                    href: None,
                    image_src: style.bg_image.clone(),
                    object_fit: style.bg_size,
                    onclick: None,
                    input_name: None,
                    form_action: None,
                    is_submit: false,
                    is_password: false,
                    is_post_form: false,
                    is_multiline: false,
                    is_checked: false,
                    control_value: None,
                    border_radius: resolve_border_radius(&style, width, total_frame_h),
                    has_shadow: style.has_shadow,
                    shadow_layers: style.shadow_layers,
                    shadow_dx: style.shadow_dx,
                    shadow_dy: style.shadow_dy,
                    shadow_blur: style.shadow_blur,
                    shadow_alpha: style.shadow_alpha,
                    shadow_color: style.shadow_color.clone(),
                    is_bold: text_is_bold,
                    font_weight: text_font_weight,
                    is_italic: text_is_italic,
                    z_index: style.z_index,
                    opacity_pct: style.opacity_pct.unwrap_or(100),
                    font_family: style.font_family.clone(),
                    hover_color: None,
                    hover_bg_color: None,
                    focus_border_color: None,
                    focus_bg_color: None,
                    is_fixed: false,
                    sticky_top: None,
                    has_oninput: false,
                    text_decoration: 0,
                    border_sides: style.border_sides,
                    has_onkey: false,
                    has_onsubmit: false,
                    hidden_by_visibility: ctx.visibility_hidden,
                    ..Default::default()
                });
                *current_y += pad;
            }

            for (idx, line) in lines.into_iter().enumerate() {
                let y = *current_y;
                let h = if has_own_frame { base_line_h } else { line_height };
                let box_w = if is_nowrap && !is_ellipsis {
                    (measure_text_px_with_spacing(
                        &line,
                        style.font_size,
                        style.font_family.as_deref(),
                        text_font_weight,
                        text_is_italic,
                        ls,
                    ) + pad * 2
                        + 16)
                        .max(width)
                } else {
                    width
                };
                boxes.push(LayoutBox {
                    tag: current_tag.to_string(),
                    text: line,
                    x: if has_own_frame { x + pad } else { x },
                    y,
                    width: if has_own_frame {
                        width.saturating_sub(pad * 2)
                    } else {
                        box_w
                    },
                    height: h,
                    color: style.color.clone(),
                    bg_color: if has_own_frame {
                        None
                    } else {
                        style.bg_color.clone()
                    },
                    border_color: if has_own_frame {
                        None
                    } else {
                        style.border_color.clone()
                    },
                    font_size: style.font_size,
                    padding: if has_own_frame { 0 } else { pad },
                    text_align: style.text_align.clone(),
                    href: ctx.href.clone(),
                    image_src: if has_own_frame {
                        None
                    } else {
                        style.bg_image.clone()
                    },
                    object_fit: if has_own_frame { 0 } else { style.bg_size },
                    onclick: ctx.onclick.clone(),
                    input_name: None,
                    form_action: None,
                    is_submit: false,
                    is_password: false,
                    is_post_form: false,
                    is_multiline: false,
                    is_checked: false,
                    control_value: None,
                    border_radius: if has_own_frame {
                        0
                    } else {
                        resolve_border_radius(&style, box_w, h)
                    },
                    has_shadow: if has_own_frame { false } else { style.has_shadow },
                    shadow_layers: if has_own_frame { 0 } else { style.shadow_layers },
                    shadow_dx: if has_own_frame { 0 } else { style.shadow_dx },
                    shadow_dy: if has_own_frame { 0 } else { style.shadow_dy },
                    shadow_blur: if has_own_frame { 0 } else { style.shadow_blur },
                    shadow_alpha: if has_own_frame { 0 } else { style.shadow_alpha },
                    shadow_color: if has_own_frame { None } else { style.shadow_color.clone() },
                    is_bold: text_is_bold,
                    font_weight: text_font_weight,
                    is_italic: text_is_italic,
                    z_index: style.z_index,
                    opacity_pct: style.opacity_pct.unwrap_or(100),
                    font_family: style.font_family.clone(),
                    hover_color: if has_own_frame {
                        None
                    } else {
                        style.hover_color.clone()
                    },
                    hover_bg_color: if has_own_frame {
                        None
                    } else {
                        style.hover_bg_color.clone()
                    },
                    focus_border_color: None,
                    focus_bg_color: None,
                    is_fixed: false,
                    sticky_top: None,
                    has_oninput: false,
                    text_decoration: style.text_decoration,
                    border_sides: if has_own_frame { 0 } else { style.border_sides },
                    has_onkey: false,
                    has_onsubmit: false,
                    letter_spacing: ls,
                    selection_bg: ctx.inherited_selection_bg.clone(),
                    selection_color: ctx.inherited_selection_color.clone(),
                    hidden_by_visibility: ctx.visibility_hidden,
                    ..Default::default()
                });

                if idx + 1 < line_count {
                    *current_y += h + 4;
                } else {
                    *current_y += h + if has_own_frame { pad + 12 } else { 12 };
                }
            }
        }
    }
}

fn sanitize_svg_token(val: &str) -> String {
    val.chars()
        .filter(|c| !matches!(c, '\t' | '\r' | '\n' | '|' | ';' | '^'))
        .collect::<String>()
        .trim()
        .to_string()
}

fn collect_svg_shapes(node: &DomNode, out: &mut Vec<String>) {
    if let NodeType::Element(tag) = &node.node_type {
        match tag.as_str() {
            "rect" => {
                let x = node.get_attribute("x").unwrap_or("0").trim();
                let y = node.get_attribute("y").unwrap_or("0").trim();
                let w = node.get_attribute("width").unwrap_or("0").trim();
                let h = node.get_attribute("height").unwrap_or("0").trim();
                let rx = node.get_attribute("rx").unwrap_or("0").trim();
                let fill = sanitize_svg_token(node.get_attribute("fill").unwrap_or("#1d4ed8"));
                let stroke = sanitize_svg_token(node.get_attribute("stroke").unwrap_or("none"));
                let sw = node.get_attribute("stroke-width").unwrap_or("0").trim();
                out.push(format!("R:{x}^{y}^{w}^{h}^{rx}^{fill}^{stroke}^{sw}"));
            }
            "circle" => {
                let cx = node.get_attribute("cx").unwrap_or("0").trim();
                let cy = node.get_attribute("cy").unwrap_or("0").trim();
                let r = node.get_attribute("r").unwrap_or("10").trim();
                let fill = sanitize_svg_token(node.get_attribute("fill").unwrap_or("#1d4ed8"));
                let stroke = sanitize_svg_token(node.get_attribute("stroke").unwrap_or("none"));
                let sw = node.get_attribute("stroke-width").unwrap_or("0").trim();
                out.push(format!("C:{cx}^{cy}^{r}^{fill}^{stroke}^{sw}"));
            }
            "line" => {
                let x1 = node.get_attribute("x1").unwrap_or("0").trim();
                let y1 = node.get_attribute("y1").unwrap_or("0").trim();
                let x2 = node.get_attribute("x2").unwrap_or("0").trim();
                let y2 = node.get_attribute("y2").unwrap_or("0").trim();
                let stroke = sanitize_svg_token(node.get_attribute("stroke").unwrap_or("#0f172a"));
                let sw = node.get_attribute("stroke-width").unwrap_or("2").trim();
                out.push(format!("L:{x1}^{y1}^{x2}^{y2}^{stroke}^{sw}"));
            }
            "ellipse" => {
                let cx = node.get_attribute("cx").unwrap_or("0").trim();
                let cy = node.get_attribute("cy").unwrap_or("0").trim();
                let rx = node.get_attribute("rx").unwrap_or("12").trim();
                let ry = node.get_attribute("ry").unwrap_or("8").trim();
                let fill = sanitize_svg_token(node.get_attribute("fill").unwrap_or("#1d4ed8"));
                let stroke = sanitize_svg_token(node.get_attribute("stroke").unwrap_or("none"));
                let sw = node.get_attribute("stroke-width").unwrap_or("0").trim();
                out.push(format!("E:{cx}^{cy}^{rx}^{ry}^{fill}^{stroke}^{sw}"));
            }
            "polygon" | "polyline" => {
                if let Some(pts_raw) = node.get_attribute("points") {
                    let nums: Vec<&str> = pts_raw
                        .split(|c: char| c.is_ascii_whitespace() || c == ',')
                        .filter(|s| !s.is_empty())
                        .collect();
                    let mut path_d = String::new();
                    for pair in nums.as_chunks::<2>().0 {
                        if path_d.is_empty() {
                            path_d.push_str(&format!("M {} {}", pair[0], pair[1]));
                        } else {
                            path_d.push_str(&format!(" L {} {}", pair[0], pair[1]));
                        }
                    }
                    if tag == "polygon" && !path_d.is_empty() {
                        path_d.push_str(" Z");
                    }
                    if !path_d.is_empty() {
                        let def_fill = if tag == "polyline" { "none" } else { "#0f172a" };
                        let def_stroke = if tag == "polyline" { "#0f172a" } else { "none" };
                        let fill =
                            sanitize_svg_token(node.get_attribute("fill").unwrap_or(def_fill));
                        let stroke =
                            sanitize_svg_token(node.get_attribute("stroke").unwrap_or(def_stroke));
                        let sw = node.get_attribute("stroke-width").unwrap_or("1.5").trim();
                        out.push(format!("P:{path_d}^{fill}^{stroke}^{sw}"));
                    }
                }
            }
            "path" => {
                if let Some(d_raw) = node.get_attribute("d") {
                    let d_clean = d_raw
                        .chars()
                        .map(|c| match c {
                            ',' | '\t' | '\r' | '\n' | '|' | ';' | '^' => ' ',
                            _ => c,
                        })
                        .collect::<String>()
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ");
                    if !d_clean.is_empty() {
                        let fill = sanitize_svg_token(node.get_attribute("fill").unwrap_or("#0f172a"));
                        let stroke =
                            sanitize_svg_token(node.get_attribute("stroke").unwrap_or("none"));
                        let sw = node.get_attribute("stroke-width").unwrap_or("1.5").trim();
                        out.push(format!("P:{d_clean}^{fill}^{stroke}^{sw}"));
                    }
                }
            }
            _ => {}
        }
    }
    for ch in &node.children {
        collect_svg_shapes(ch, out);
    }
}

/// Saf Rust ile Base64 (standart ve URL-güvenli) veriyi bayt dizisine çözer.
pub fn decode_base64_bytes(raw: &str) -> Option<Vec<u8>> {
    let mut vals = Vec::with_capacity(raw.len());
    for b in raw.bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            vals.push(255u8);
            continue;
        }
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        vals.push(v);
    }
    if vals.is_empty() || vals.len() % 4 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity((vals.len() / 4) * 3);
    for chunk in vals.as_chunks::<4>().0 {
        if chunk[0] == 255 || chunk[1] == 255 {
            return None;
        }
        out.push((chunk[0] << 2) | (chunk[1] >> 4));
        if chunk[2] != 255 {
            out.push((chunk[1] << 4) | (chunk[2] >> 2));
            if chunk[3] != 255 {
                out.push((chunk[2] << 6) | chunk[3]);
            }
        }
    }
    Some(out)
}

/// URL percent-encoding (`%3Csvg...%3E`) dizisini baytlara çözer (`data:` URI'ler için).
pub fn decode_percent_bytes(raw: &str) -> Vec<u8> {
    let b = raw.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(hi), Some(lo)) = (hex_val(b[i + 1]), hex_val(b[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// `data:<mime>[;base64],<payload>` URI'sinden `(mime_lower, raw_bytes)` ayırır.
pub fn decode_data_uri_payload(uri: &str) -> Option<(String, Vec<u8>)> {
    let clean = uri.trim();
    let rest = if clean.len() >= 5 && clean[..5].eq_ignore_ascii_case("data:") {
        &clean[5..]
    } else {
        return None;
    };
    let (meta, payload) = rest.split_once(',')?;
    let mut is_base64 = false;
    let mut mime = "text/plain";
    for (idx, seg) in meta.split(';').enumerate() {
        let t = seg.trim();
        if idx == 0 && !t.is_empty() && !t.contains('=') {
            mime = t;
        } else if t.eq_ignore_ascii_case("base64") {
            is_base64 = true;
        }
    }
    let bytes = if is_base64 {
        decode_base64_bytes(payload)?
    } else {
        decode_percent_bytes(payload)
    };
    Some((mime.to_ascii_lowercase(), bytes))
}

fn find_svg_node(node: &DomNode) -> Option<&DomNode> {
    if matches!(&node.node_type, NodeType::Element(t) if t == "svg") {
        return Some(node);
    }
    for ch in &node.children {
        if let Some(found) = find_svg_node(ch) {
            return Some(found);
        }
    }
    None
}

/// Ham SVG XML metnini (`<svg ...>...</svg>`) `(w, h, "svg://...")` paketine çevirir.
pub fn svg_xml_to_spec(
    xml: &str,
    hint_w: Option<u32>,
    hint_h: Option<u32>,
) -> Option<(u32, u32, String)> {
    let dom = anka_html::parse_html(xml);
    let svg_node = find_svg_node(&dom)?;
    Some(build_svg_spec_with_hints(
        svg_node,
        hint_w.unwrap_or(1024),
        hint_w,
        hint_h,
    ))
}

/// `data:image/svg+xml,...` URI'sini ağa çıkmadan doğrudan `svg://...` tanımına dönüştürür.
pub fn svg_data_uri_to_spec(
    uri: &str,
    hint_w: Option<u32>,
    hint_h: Option<u32>,
) -> Option<(u32, u32, String)> {
    let (mime, bytes) = decode_data_uri_payload(uri)?;
    if !mime.contains("svg") {
        return None;
    }
    let xml = String::from_utf8_lossy(&bytes);
    svg_xml_to_spec(&xml, hint_w, hint_h)
}

/// Satır içi `<svg>` elementini `anka-paint` rasterleştiricisi için taşınabilir `svg://...` tanımına dönüştürür.
fn build_svg_spec(node: &DomNode, avail_width: u32) -> (u32, u32, String) {
    build_svg_spec_with_hints(node, avail_width, None, None)
}

fn build_svg_spec_with_hints(
    node: &DomNode,
    avail_width: u32,
    hint_w: Option<u32>,
    hint_h: Option<u32>,
) -> (u32, u32, String) {
    let parse_dim = |attr: &str| -> Option<u32> {
        node.get_attribute(attr)
            .and_then(|s| s.trim().trim_end_matches("px").trim().parse::<f32>().ok())
            .map(|v| v.round() as u32)
    };
    let vb_nums: Vec<f32> = node
        .get_attribute("viewbox")
        .map(|vb| {
            vb.split([' ', ','])
                .filter(|p| !p.is_empty())
                .filter_map(|p| p.parse::<f32>().ok())
                .collect()
        })
        .unwrap_or_default();

    let (vx, vy, vw_opt, vh_opt) = if vb_nums.len() == 4 {
        (vb_nums[0], vb_nums[1], Some(vb_nums[2]), Some(vb_nums[3]))
    } else {
        (0.0, 0.0, None, None)
    };

    let w = hint_w
        .filter(|&v| v > 0)
        .or_else(|| parse_dim("width"))
        .or_else(|| vw_opt.map(|v| v.round() as u32))
        .unwrap_or(64)
        .clamp(16, avail_width.max(40));
    let h = hint_h
        .filter(|&v| v > 0)
        .or_else(|| parse_dim("height"))
        .or_else(|| vh_opt.map(|v| v.round() as u32))
        .unwrap_or(w)
        .clamp(16, 320);

    let vw = vw_opt.unwrap_or(w as f32).max(1.0);
    let vh = vh_opt.unwrap_or(h as f32).max(1.0);
    let mut shapes = Vec::new();
    collect_svg_shapes(node, &mut shapes);
    let spec = format!(
        "svg://w={w}&h={h}&vb={vx},{vy},{vw},{vh}|{}",
        shapes.join(";")
    );
    (w, h, spec)
}

fn estimate_inline_flex_item_w(node: &DomNode, style: &ResolvedStyle) -> u32 {
    let mut txt = String::new();
    collect_plain_text(node, &mut txt);
    let compact: String = txt.split_whitespace().collect::<Vec<_>>().join(" ");
    let transformed = apply_text_transform(&compact, style.text_transform.unwrap_or(0));
    let default_w = match &node.node_type {
        NodeType::Element(t) if matches!(t.as_str(), "b" | "strong" | "h1" | "h2" | "h3") => 700,
        _ => 400,
    };
    let weight = style.font_weight.unwrap_or(default_w);
    let is_italic = style
        .font_italic
        .unwrap_or(matches!(&node.node_type, NodeType::Element(t) if matches!(t.as_str(), "em" | "i")));
    let text_w = measure_text_px_with_spacing(
        &transformed,
        style.font_size,
        style.font_family.as_deref(),
        weight,
        is_italic,
        style.letter_spacing.unwrap_or(0),
    );
    text_w.saturating_add(18).max(28)
}

struct TableRowMeta<'a> {
    tr: &'a DomNode,
    section: Option<(&'a str, &'a DomNode, usize)>,
    tr_sibs: Rc<Vec<SiblingInfo>>,
    tr_idx: usize,
}

fn collect_table_rows<'a>(
    node: &'a DomNode,
    section_info: Option<(&'a str, &'a DomNode, usize)>,
    out: &mut Vec<TableRowMeta<'a>>,
) {
    let direct_trs: Vec<&'a DomNode> = node
        .children
        .iter()
        .filter(|ch| matches!(&ch.node_type, NodeType::Element(t) if t == "tr"))
        .collect();
    let tr_sibs_rc = build_element_list_siblings(&direct_trs);
    let mut tr_idx = 0usize;
    let mut elem_idx = 0usize;
    for ch in &node.children {
        if let NodeType::Element(tag) = &ch.node_type {
            let cur_elem_idx = elem_idx;
            elem_idx += 1;
            if tag == "tr" {
                out.push(TableRowMeta {
                    tr: ch,
                    section: section_info,
                    tr_sibs: Rc::clone(&tr_sibs_rc),
                    tr_idx,
                });
                tr_idx += 1;
            } else if matches!(tag.as_str(), "thead" | "tbody" | "tfoot") {
                collect_table_rows(ch, Some((tag.as_str(), ch, cur_elem_idx)), out);
            }
        }
    }
}

fn collect_plain_text(node: &DomNode, out: &mut String) {
    match &node.node_type {
        NodeType::Text(t) => {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(t.trim());
        }
        NodeType::Element(_) => {
            for c in &node.children {
                collect_plain_text(c, out);
            }
        }
    }
}

struct PlacedTableCell<'a> {
    node: &'a DomNode,
    cell_idx: usize,
    col: usize,
    colspan: usize,
    rowspan: usize,
}

fn compute_table_column_widths(
    rows: &[Vec<PlacedTableCell<'_>>],
    col_count: usize,
    avail_w: u32,
    gap: u32,
    parent_ctx: &NodeContext,
    sheet: &CompiledStyleSheet<'_>,
) -> Vec<u32> {
    let total_gaps = gap.saturating_mul((col_count as u32).saturating_sub(1));
    let usable_w = avail_w.saturating_sub(total_gaps).max(col_count as u32 * 40);
    let mut fixed_w: Vec<Option<u32>> = vec![None; col_count];
    let mut text_weights: Vec<u32> = vec![4; col_count];

    for row in rows {
        for pc in row {
            if pc.col >= col_count {
                continue;
            }
            if pc.colspan == 1 {
                let c_own = extract_own_attrs(pc.node);
                let tag = match &pc.node.node_type {
                    NodeType::Element(t) => t.as_str(),
                    _ => "td",
                };
                let c_style = sheet.resolve_element_style(
                    tag,
                    c_own.id.as_deref(),
                    &c_own.classes,
                    &c_own.attrs,
                    &parent_ctx.ancestors,
                    &c_own.inline_decls,
                    parent_ctx.viewport_width,
                    &parent_ctx.inherited_css_vars,
                );
                if let Some(w_spec) = c_style.width {
                    fixed_w[pc.col] = Some(w_spec.resolve(usable_w).clamp(40, usable_w));
                } else if let Some(attr_w) = pc
                    .node
                    .get_attribute("width")
                    .and_then(|s| s.trim().trim_end_matches("px").parse::<u32>().ok())
                {
                    fixed_w[pc.col] = Some(attr_w.clamp(40, usable_w));
                }
                let mut txt = String::new();
                collect_plain_text(pc.node, &mut txt);
                let len = (txt.chars().count() as u32).clamp(4, 36);
                text_weights[pc.col] = text_weights[pc.col].max(len);
            }
        }
    }

    let fixed_sum: u32 = fixed_w.iter().flatten().sum();
    let flex_indices: Vec<usize> = fixed_w
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.is_none().then_some(i))
        .collect();

    if flex_indices.is_empty() || fixed_sum >= usable_w {
        let eq = (usable_w / col_count as u32).max(40);
        return vec![eq; col_count];
    }

    let rem_w = usable_w - fixed_sum;
    let total_weight: u32 = flex_indices.iter().map(|&i| text_weights[i]).sum::<u32>().max(1);
    let min_col = (rem_w / flex_indices.len() as u32).min(48);
    let mut widths = vec![0u32; col_count];
    for i in 0..col_count {
        widths[i] = match fixed_w[i] {
            Some(fw) => fw,
            None => ((rem_w * text_weights[i]) / total_weight).max(min_col),
        };
    }
    let sum_now: u32 = widths.iter().sum();
    if sum_now > usable_w {
        let scale = usable_w as f32 / sum_now as f32;
        for w in &mut widths {
            *w = ((*w as f32 * scale) as u32).max(40);
        }
    }
    widths
}

#[allow(clippy::too_many_arguments)]
fn layout_table_element(
    node: &DomNode,
    table_style: &ResolvedStyle,
    table_ctx: &NodeContext,
    sheet: &CompiledStyleSheet<'_>,
    image_sizes: &HashMap<String, (u32, u32)>,
    flow_base_x: u32,
    box_avail_w: u32,
    flow_y: &mut u32,
    flow_inline_x: &mut u32,
    flow_inline_h: &mut u32,
    boxes: &mut Vec<LayoutBox>,
) {
    if *flow_inline_x > flow_base_x {
        *flow_y += *flow_inline_h + 10;
        *flow_inline_x = flow_base_x;
        *flow_inline_h = 0;
    }

    let mut row_nodes = Vec::new();
    collect_table_rows(node, None, &mut row_nodes);
    if row_nodes.is_empty() {
        return;
    }

    let row_count = row_nodes.len();
    let raw_rows: Vec<Vec<(&DomNode, usize, usize)>> = row_nodes
        .iter()
        .enumerate()
        .map(|(r_idx, rm)| {
            rm.tr.children
                .iter()
                .filter_map(|ch| {
                    if let NodeType::Element(t) = &ch.node_type
                        && matches!(t.as_str(), "td" | "th")
                    {
                        let colspan = ch
                            .get_attribute("colspan")
                            .and_then(|s| s.trim().parse::<usize>().ok())
                            .unwrap_or(1)
                            .clamp(1, 16);
                        let rowspan = match ch
                            .get_attribute("rowspan")
                            .and_then(|s| s.trim().parse::<usize>().ok())
                        {
                            Some(0) => row_count.saturating_sub(r_idx).max(1),
                            Some(n) => n.clamp(1, 64),
                            None => 1,
                        };
                        Some((ch, colspan, rowspan))
                    } else {
                        None
                    }
                })
                .collect()
        })
        .collect();

    let mut occupied: Vec<Vec<bool>> = vec![Vec::new(); row_count];
    let mut placed_rows: Vec<Vec<PlacedTableCell<'_>>> = Vec::with_capacity(row_count);
    let mut col_count = 0usize;
    for (r_idx, raw_cells) in raw_rows.iter().enumerate() {
        let mut col_cursor = 0usize;
        let mut row_placed = Vec::with_capacity(raw_cells.len());
        for (cell_idx, &(cell_node, colspan, raw_rowspan)) in raw_cells.iter().enumerate() {
            while occupied[r_idx].get(col_cursor).copied().unwrap_or(false) {
                col_cursor += 1;
            }
            let eff_rs = raw_rowspan.min(row_count - r_idx).max(1);
            let needed_cols = col_cursor + colspan;
            for occ_row in occupied.iter_mut().skip(r_idx).take(eff_rs) {
                if occ_row.len() < needed_cols {
                    occ_row.resize(needed_cols, false);
                }
                for slot in &mut occ_row[col_cursor..needed_cols] {
                    *slot = true;
                }
            }
            col_count = col_count.max(needed_cols);
            row_placed.push(PlacedTableCell {
                node: cell_node,
                cell_idx,
                col: col_cursor,
                colspan,
                rowspan: eff_rs,
            });
            col_cursor += colspan;
        }
        placed_rows.push(row_placed);
    }
    if col_count == 0 {
        return;
    }

    let attr_border = node
        .get_attribute("border")
        .is_some_and(|b| b.trim() != "0" && !b.trim().is_empty());
    let table_has_border = attr_border || table_style.border_color.is_some();
    let collapsed = table_style.border_collapse;
    let gap = if collapsed {
        0u32
    } else if table_has_border {
        2u32
    } else {
        8u32
    };

    let mut row_ctx = table_ctx.clone();
    row_ctx.current_style = Rc::new(table_style.clone());
    let sec_sibs_rc = build_children_siblings(&node.children);
    let col_widths = compute_table_column_widths(
        &placed_rows,
        col_count,
        box_avail_w,
        gap,
        &row_ctx,
        sheet,
    );
    let mut col_x_offsets = Vec::with_capacity(col_count);
    {
        let mut cx = flow_base_x;
        for &cw in &col_widths {
            col_x_offsets.push(cx);
            cx += cw + gap;
        }
    }

    let table_box_start = boxes.len();
    let table_start_y = *flow_y;
    let mut row_start_y = *flow_y;
    let mut row_top_y = vec![0u32; row_count];
    let mut row_bot_y = vec![0u32; row_count];

    struct CellFinalizeMeta {
        start_row: usize,
        end_row: usize,
        required_bot_y: u32,
        frame_idx: Option<usize>,
        cell_w: u32,
        border_radius: u32,
        border_radius_pct: Option<u32>,
        content_start: usize,
        content_end: usize,
        natural_end_y: u32,
        pad_b: u32,
        vertical_align: Option<String>,
        sticky_top: Option<i32>,
        box_start: usize,
        box_end: usize,
    }
    let mut active_rowspans: Vec<CellFinalizeMeta> = Vec::new();

    for (r_idx, row) in placed_rows.iter().enumerate() {
        row_top_y[r_idx] = row_start_y;
        let rm = &row_nodes[r_idx];
        let tr_node = rm.tr;
        let tr_own = extract_own_attrs(tr_node);
        let mut tr_ancestors = row_ctx.ancestors.clone();
        let mut sec_sticky_top: Option<i32> = None;
        if let Some((sec_tag, sec_node, sec_idx)) = rm.section {
            let sec_own = extract_own_attrs(sec_node);
            let sec_pos = sec_sibs_rc
                .get(sec_idx)
                .map_or_else(SiblingPos::default, |s| s.sibling_pos());
            let sec_style = sheet.resolve_element_style_pos(
                sec_tag,
                sec_own.id.as_deref(),
                &sec_own.classes,
                &sec_own.attrs,
                sec_pos,
                &sec_sibs_rc,
                sec_idx,
                &tr_ancestors,
                &sec_own.inline_decls,
                row_ctx.viewport_width,
                &row_ctx.inherited_css_vars,
            );
            if sec_style.position == "sticky" {
                sec_sticky_top = Some(sec_style.top.map(|o| o.resolve(600)).unwrap_or(0));
            }
            let sec_info = sec_sibs_rc.get(sec_idx).cloned().unwrap_or(SiblingInfo {
                tag: sec_tag.to_string(),
                id: sec_own.id,
                classes: sec_own.classes,
                attrs: sec_own.attrs,
                is_empty: false,
                child_pos: 1,
                sibling_count: 1,
                type_pos: 1,
                type_count: 1,
                children: Rc::new(Vec::new()),
            });
            tr_ancestors.push(Rc::new(AncestorInfo {
                info: sec_info,
                siblings: Rc::clone(&sec_sibs_rc),
                sibling_idx: sec_idx,
            }));
        }
        let tr_pos = rm
            .tr_sibs
            .get(rm.tr_idx)
            .map_or_else(SiblingPos::default, |s| s.sibling_pos());
        let tr_style = sheet.resolve_element_style_pos(
            "tr",
            tr_own.id.as_deref(),
            &tr_own.classes,
            &tr_own.attrs,
            tr_pos,
            &rm.tr_sibs,
            rm.tr_idx,
            &tr_ancestors,
            &tr_own.inline_decls,
            row_ctx.viewport_width,
            &row_ctx.inherited_css_vars,
        );
        let tr_sticky_top = if tr_style.position == "sticky" {
            Some(tr_style.top.map(|o| o.resolve(600)).unwrap_or(0))
        } else {
            sec_sticky_top
        };
        let mut cell_parent_ctx = row_ctx.clone();
        cell_parent_ctx.ancestors = tr_ancestors;
        let tr_info = rm.tr_sibs.get(rm.tr_idx).cloned().unwrap_or(SiblingInfo {
            tag: "tr".to_string(),
            id: tr_own.id.clone(),
            classes: tr_own.classes.clone(),
            attrs: tr_own.attrs.clone(),
            is_empty: false,
            child_pos: tr_pos.child_pos,
            sibling_count: tr_pos.sibling_count,
            type_pos: tr_pos.type_pos,
            type_count: tr_pos.type_count,
            children: Rc::new(Vec::new()),
        });
        cell_parent_ctx.ancestors.push(Rc::new(AncestorInfo {
            info: tr_info,
            siblings: Rc::clone(&rm.tr_sibs),
            sibling_idx: rm.tr_idx,
        }));

        let row_cell_nodes: Vec<&DomNode> = row.iter().map(|pc| pc.node).collect();
        let cell_sibs_rc = build_element_list_siblings(&row_cell_nodes);
        let mut max_bottom_y = row_start_y;
        let mut row_cells_meta: Vec<CellFinalizeMeta> = Vec::with_capacity(row.len());

        for pc in row {
            let cell = pc.node;
            let cell_idx = pc.cell_idx;
            let col_idx = pc.col;
            if col_idx >= col_count {
                break;
            }
            let cell_pos = cell_sibs_rc
                .get(cell_idx)
                .map_or_else(SiblingPos::default, |s| s.sibling_pos());
            let take_cols = pc.colspan.min(col_count - col_idx);
            let cell_x = col_x_offsets[col_idx];
            let cell_w: u32 = col_widths[col_idx..(col_idx + take_cols)]
                .iter()
                .sum::<u32>()
                + gap.saturating_mul((take_cols as u32).saturating_sub(1));

            let cell_tag = match &cell.node_type {
                NodeType::Element(t) => t.as_str(),
                _ => "td",
            };
            let cell_own = extract_own_attrs(cell);
            let mut cell_style = sheet.resolve_element_style_pos(
                cell_tag,
                cell_own.id.as_deref(),
                &cell_own.classes,
                &cell_own.attrs,
                cell_pos,
                &cell_sibs_rc,
                cell_idx,
                &cell_parent_ctx.ancestors,
                &cell_own.inline_decls,
                cell_parent_ctx.viewport_width,
                &cell_parent_ctx.inherited_css_vars,
            );
            if tr_style.bg_color.is_some() && cell_style.bg_color.is_none() {
                cell_style.bg_color = tr_style.bg_color.clone();
            }
            let cell_sticky_top = if cell_style.position == "sticky" {
                Some(cell_style.top.map(|o| o.resolve(600)).unwrap_or(0))
            } else {
                tr_sticky_top
            };
            let default_th_bg = cell_tag == "th" && (table_has_border || row_count > 1);
            let cell_bg = cell_style
                .bg_color
                .clone()
                .or_else(|| default_th_bg.then(|| "#f1f5f9".to_string()));
            let cell_border = cell_style.border_color.clone().or_else(|| {
                table_has_border.then(|| {
                    table_style
                        .border_color
                        .clone()
                        .unwrap_or_else(|| "#cbd5e1".to_string())
                })
            });

            let has_cell_frame = cell_bg.is_some() || cell_border.is_some();
            let mut cell_y = row_start_y;
            let mut inner_x = cell_x;
            let mut inner_w = cell_w.max(40);
            let mut inner_ctx = cell_parent_ctx.clone();
            inner_ctx.visibility_hidden =
                resolve_visibility_hidden(&cell_style, cell_parent_ctx.visibility_hidden);
            inner_ctx.tag = cell_tag.to_string();
            inner_ctx.current_style = Rc::new(cell_style.clone());
            let cell_info = cell_sibs_rc.get(cell_idx).cloned().unwrap_or(SiblingInfo {
                tag: cell_tag.to_string(),
                id: cell_own.id.clone(),
                classes: cell_own.classes.clone(),
                attrs: cell_own.attrs.clone(),
                is_empty: node_is_empty(cell),
                child_pos: cell_pos.child_pos,
                sibling_count: cell_pos.sibling_count,
                type_pos: cell_pos.type_pos,
                type_count: cell_pos.type_count,
                children: Rc::new(Vec::new()),
            });
            inner_ctx.ancestors.push(Rc::new(AncestorInfo {
                info: cell_info,
                siblings: Rc::clone(&cell_sibs_rc),
                sibling_idx: cell_idx,
            }));

            let cell_box_start = boxes.len();
            let mut frame_idx_opt = None;
            if has_cell_frame {
                let pad_x = if cell_style.has_explicit_padding {
                    cell_style.padding_left.max(4)
                } else {
                    8
                };
                let pad_y = if cell_style.has_explicit_padding {
                    cell_style.padding_top.max(4)
                } else {
                    6
                };
                let frame_idx = boxes.len();
                boxes.push(LayoutBox {
                    tag: cell_tag.to_string(),
                    text: String::new(),
                    x: cell_x,
                    y: row_start_y,
                    width: cell_w,
                    height: 0,
                    color: cell_style.color.clone(),
                    bg_color: cell_bg,
                    border_color: cell_border,
                    font_size: cell_style.font_size,
                    padding: pad_x,
                    text_align: cell_style.text_align.clone(),
                    href: None,
                    image_src: None,
                    onclick: None,
                    input_name: None,
                    form_action: None,
                    is_submit: false,
                    is_password: false,
                    is_post_form: false,
                    is_multiline: false,
                    is_checked: false,
                    control_value: None,
                    border_radius: cell_style.border_radius,
                    has_shadow: cell_style.has_shadow,
                    shadow_layers: cell_style.shadow_layers,
                    shadow_dx: cell_style.shadow_dx,
                    shadow_dy: cell_style.shadow_dy,
                    shadow_blur: cell_style.shadow_blur,
                    shadow_alpha: cell_style.shadow_alpha,
                    shadow_color: cell_style.shadow_color.clone(),
                    is_bold: cell_tag == "th" || cell_style.font_bold.unwrap_or(false),
                    font_weight: cell_style
                        .font_weight
                        .unwrap_or(if cell_tag == "th" { 700 } else { 400 }),
                    is_italic: cell_style.font_italic.unwrap_or(false),
                    z_index: cell_style.z_index,
                    opacity_pct: cell_style.opacity_pct.unwrap_or(100),
                    font_family: cell_style.font_family.clone(),
                    hover_color: None,
                    hover_bg_color: None,
                    focus_border_color: None,
                    focus_bg_color: None,
                    is_fixed: false,
                    sticky_top: None,
                    has_oninput: false,
                    text_decoration: cell_style.text_decoration,
                    border_sides: if cell_style.border_color.is_some()
                        && cell_style.border_sides != 15
                    {
                        cell_style.border_sides
                    } else if collapsed && (table_has_border || cell_style.border_color.is_some()) {
                        let mut mask = 1u8 | 8u8;
                        if col_idx + take_cols >= col_count {
                            mask |= 2;
                        }
                        if r_idx + pc.rowspan >= row_count {
                            mask |= 4;
                        }
                        mask
                    } else if cell_style.border_color.is_some() {
                        cell_style.border_sides
                    } else if table_has_border {
                        15
                    } else {
                        0
                    },
                    has_onkey: false,
                    has_onsubmit: false,
                    hidden_by_visibility: inner_ctx.visibility_hidden,
                    ..Default::default()
                });
                frame_idx_opt = Some(frame_idx);
                inner_ctx.container_painted_bg = true;
                inner_x = cell_x + pad_x;
                inner_w = cell_w.saturating_sub(pad_x * 2).max(24);
                cell_y += pad_y;
            }

            let cell_content_start = boxes.len();
            let mut cell_inline_x = inner_x;
            let mut cell_inline_h = 0u32;
            let cell_child_sibs_rc = build_children_siblings(&cell.children);
            let mut cell_child_idx = 0usize;
            for child in &cell.children {
                let mut c_ctx = inner_ctx.clone();
                if matches!(child.node_type, NodeType::Element(_)) {
                    assign_child_sibling_ctx(&mut c_ctx, &cell_child_sibs_rc, cell_child_idx);
                    cell_child_idx += 1;
                }
                layout_node(
                    child,
                    &c_ctx,
                    sheet,
                    image_sizes,
                    inner_x,
                    inner_w,
                    &mut cell_y,
                    &mut cell_inline_x,
                    &mut cell_inline_h,
                    boxes,
                );
            }
            if cell_inline_x > inner_x {
                cell_y += cell_inline_h + 6;
            }
            let cell_content_end = boxes.len();
            let natural_end_y = cell_y;
            let pad_b = if has_cell_frame {
                if cell_style.has_explicit_padding {
                    cell_style.padding_bottom.max(4)
                } else {
                    4
                }
            } else {
                0
            };
            cell_y += pad_b;
            let mut cell_req_bot = cell_y;
            if let Some(ch_spec) = cell_style.height.or(cell_style.min_height) {
                cell_req_bot = cell_req_bot.max(row_start_y + ch_spec.resolve(600));
            }
            let eff_valign = cell_style
                .vertical_align
                .clone()
                .or_else(|| cell.get_attribute("valign").map(|v| v.trim().to_ascii_lowercase()))
                .or_else(|| tr_style.vertical_align.clone())
                .or_else(|| tr_node.get_attribute("valign").map(|v| v.trim().to_ascii_lowercase()));
            let end_row = (r_idx + pc.rowspan - 1).min(row_count - 1);
            let meta = CellFinalizeMeta {
                start_row: r_idx,
                end_row,
                required_bot_y: cell_req_bot,
                frame_idx: frame_idx_opt,
                cell_w,
                border_radius: cell_style.border_radius,
                border_radius_pct: cell_style.border_radius_pct,
                content_start: cell_content_start,
                content_end: cell_content_end,
                natural_end_y,
                pad_b,
                vertical_align: eff_valign,
                sticky_top: cell_sticky_top,
                box_start: cell_box_start,
                box_end: boxes.len(),
            };
            if end_row == r_idx {
                if cell_req_bot > max_bottom_y {
                    max_bottom_y = cell_req_bot;
                }
                row_cells_meta.push(meta);
            } else {
                active_rowspans.push(meta);
            }
        }

        for sp in &active_rowspans {
            if sp.end_row == r_idx && sp.required_bot_y > max_bottom_y {
                max_bottom_y = sp.required_bot_y;
            }
        }

        let mut row_h = max_bottom_y.saturating_sub(row_start_y).max(28);
        if let Some(trh_spec) = tr_style.height.or(tr_style.min_height) {
            row_h = row_h.max(trh_spec.resolve(600));
        }
        row_bot_y[r_idx] = row_start_y + row_h;

        let finalize_cell = |boxes: &mut Vec<LayoutBox>, meta: CellFinalizeMeta, span_top: u32, span_bot: u32| {
            let span_h = span_bot.saturating_sub(span_top).max(28);
            if let Some(bi) = meta.frame_idx {
                boxes[bi].height = span_h;
                if let Some(pct) = meta.border_radius_pct {
                    let dim = meta.cell_w.min(span_h);
                    let px = (dim.saturating_mul(pct.min(50))) / 100;
                    boxes[bi].border_radius = if pct > 0 && dim >= 2 { px.max(1) } else { px };
                } else {
                    boxes[bi].border_radius = meta.border_radius;
                }
            }
            let content_limit_y = span_bot.saturating_sub(meta.pad_b);
            let slack = content_limit_y.saturating_sub(meta.natural_end_y);
            let shift_y = match meta.vertical_align.as_deref() {
                Some("middle") => slack / 2,
                Some("bottom") => slack,
                _ => 0,
            };
            if shift_y > 0 {
                for b in &mut boxes[meta.content_start..meta.content_end] {
                    b.y += shift_y;
                }
            }
            if let Some(st_top) = meta.sticky_top {
                for b in &mut boxes[meta.box_start..meta.box_end] {
                    if !b.is_fixed && b.sticky_top.is_none() {
                        let off_t = b.y.saturating_sub(span_top) as i32;
                        let tail_b = span_bot.saturating_sub(b.y + b.height) as i32;
                        b.sticky_top = Some(st_top + off_t);
                        b.sticky_rel_insets = (0, off_t, 0, tail_b);
                        if b.z_index <= 0 {
                            b.z_index = 2;
                        }
                    }
                }
            }
        };

        for meta in row_cells_meta {
            finalize_cell(boxes, meta, row_top_y[r_idx], row_bot_y[r_idx]);
        }
        let mut keep_spans = Vec::new();
        for sp in active_rowspans {
            if sp.end_row == r_idx {
                let s_top = row_top_y[sp.start_row];
                let s_bot = row_bot_y[r_idx];
                finalize_cell(boxes, sp, s_top, s_bot);
            } else {
                keep_spans.push(sp);
            }
        }
        active_rowspans = keep_spans;

        row_start_y = row_bot_y[r_idx] + gap;
    }

    let table_end_y = row_start_y.saturating_sub(gap).max(table_start_y);
    let table_min_x = flow_base_x as i32;
    let table_max_x = (flow_base_x + box_avail_w) as i32;
    let table_min_y = table_start_y as i32;
    let table_max_y = table_end_y as i32;
    for b in &mut boxes[table_box_start..] {
        if !b.is_fixed && b.sticky_top.is_some() && b.sticky_bounds.is_none() {
            let (_il, it, _ir, ib) = b.sticky_rel_insets;
            b.sticky_bounds = Some((
                table_min_x,
                table_min_y + it,
                table_max_x,
                (table_max_y - ib).max(table_min_y + it),
            ));
        }
    }

    *flow_y = row_start_y + table_style.margin_bottom;
}

fn parse_anim_rgb(raw: &str) -> Option<(u8, u8, u8)> {
    let s = raw.trim().to_ascii_lowercase();
    if let Some(hex) = s.strip_prefix('#') {
        if hex.len() == 6 {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            return Some((r, g, b));
        }
        if hex.len() == 3 {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            return Some((r, g, b));
        }
    }
    if let Some(inner) = s
        .strip_prefix("rgb(")
        .or_else(|| s.strip_prefix("rgba("))
        .and_then(|x| x.strip_suffix(')'))
    {
        let nums: Vec<u8> = inner
            .split(',')
            .take(3)
            .filter_map(|p| p.trim().parse::<f32>().ok())
            .map(|v| v.round().clamp(0.0, 255.0) as u8)
            .collect();
        if nums.len() == 3 {
            return Some((nums[0], nums[1], nums[2]));
        }
    }
    None
}

fn lerp_anim_rgb(a: &str, b: &str, f: f32) -> Option<String> {
    let (r0, g0, b0) = parse_anim_rgb(a)?;
    let (r1, g1, b1) = parse_anim_rgb(b)?;
    let lerp = |u: u8, v: u8| -> u8 { (u as f32 + (v as f32 - u as f32) * f).round().clamp(0.0, 255.0) as u8 };
    Some(format!("#{:02x}{:02x}{:02x}", lerp(r0, r1), lerp(g0, g1), lerp(b0, b1)))
}

/// `@keyframes` animasyon kurallarını verilen geçen süre (`elapsed_ms`) için
/// eşleşen `LayoutBox` kutularına (`opacity`, `color`, `background-color`, `transform: rotate`) uygular.
pub fn apply_keyframes_at_time(
    boxes: &mut [LayoutBox],
    keyframes: &[KeyframesRule],
    elapsed_ms: u64,
) {
    if keyframes.is_empty() {
        return;
    }
    for b in boxes {
        let Some(ref anim_name) = b.anim_name else {
            continue;
        };
        if b.anim_duration_ms == 0 {
            continue;
        }
        let Some(kf) = keyframes.iter().find(|k| &k.name == anim_name) else {
            continue;
        };
        if kf.stops.is_empty() {
            continue;
        }
        let dur = b.anim_duration_ms as u64;
        let pct = if b.anim_infinite {
            ((elapsed_ms % dur) as f32 / dur as f32) * 100.0
        } else if elapsed_ms >= dur {
            100.0
        } else {
            (elapsed_ms as f32 / dur as f32) * 100.0
        };

        let mut s0 = &kf.stops[0];
        let mut s1 = &kf.stops[kf.stops.len() - 1];
        for w in kf.stops.windows(2) {
            if pct >= w[0].offset_pct && pct <= w[1].offset_pct {
                s0 = &w[0];
                s1 = &w[1];
                break;
            }
        }
        if pct <= kf.stops[0].offset_pct {
            s0 = &kf.stops[0];
            s1 = &kf.stops[0];
        } else if pct >= kf.stops[kf.stops.len() - 1].offset_pct {
            s0 = s1;
        }
        let span = (s1.offset_pct - s0.offset_pct).abs();
        let f = if span < 0.001 {
            0.0
        } else {
            ((pct - s0.offset_pct) / span).clamp(0.0, 1.0)
        };

        let find_prop = |decls: &[Declaration], keys: &[&str]| -> Option<String> {
            decls
                .iter()
                .rev()
                .find(|d| keys.contains(&d.property.as_str()))
                .map(|d| d.value.clone())
        };

        if let (Some(v0), Some(v1)) = (
            find_prop(&s0.declarations, &["opacity"])
                .and_then(|s| s.trim().parse::<f32>().ok()),
            find_prop(&s1.declarations, &["opacity"])
                .and_then(|s| s.trim().parse::<f32>().ok()),
        ) {
            let op = (v0 + (v1 - v0) * f).clamp(0.0, 1.0);
            b.opacity_pct = (op * 100.0).round() as u8;
        } else if let Some(v0) =
            find_prop(&s0.declarations, &["opacity"]).and_then(|s| s.trim().parse::<f32>().ok())
        {
            b.opacity_pct = (v0.clamp(0.0, 1.0) * 100.0).round() as u8;
        }

        if let (Some(c0), Some(c1)) = (
            find_prop(&s0.declarations, &["background-color", "background"]),
            find_prop(&s1.declarations, &["background-color", "background"]),
        ) && let Some(mixed) = lerp_anim_rgb(&c0, &c1, f)
        {
            b.bg_color = Some(mixed);
        }

        if let (Some(c0), Some(c1)) = (
            find_prop(&s0.declarations, &["color"]),
            find_prop(&s1.declarations, &["color"]),
        ) && let Some(mixed) = lerp_anim_rgb(&c0, &c1, f)
        {
            b.color = mixed;
        }

        if let (Some(t0), Some(t1)) = (
            find_prop(&s0.declarations, &["transform"]),
            find_prop(&s1.declarations, &["transform"]),
        ) {
            let (_, _, _, _, r0) = parse_css_transform(&t0, b.font_size.max(12), 800);
            let (_, _, _, _, r1) = parse_css_transform(&t1, b.font_size.max(12), 800);
            if r0 != 0 || r1 != 0 {
                b.rotate_mdeg = (r0 as f32 + (r1 - r0) as f32 * f).round() as i32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anka_css::parse_css;
    use anka_html::parse_html;

    #[test]
    fn test_html_ve_css_birlesik_yerlesim() {
        let html = "<body><h1>Merhaba Anka!</h1><p>Yerli Tarayici</p></body>";
        let css = "h1 { color: red; background-color: #f1f5f9; font-size: 40px; } p { color: blue; }";

        let dom = parse_html(html);
        let kurallar = parse_css(css);

        let kutular = compute_layout(&dom, &kurallar, 800);

        assert_eq!(kutular.len(), 2);
        assert_eq!(kutular[0].tag, "h1");
        assert_eq!(kutular[0].text, "Merhaba Anka!");
        assert_eq!(kutular[0].x, 16);
        assert_eq!(kutular[0].y, 16);
        assert_eq!(kutular[0].color, "red");
        assert_eq!(kutular[0].bg_color, Some("#f1f5f9".to_string()));
        assert_eq!(kutular[0].font_size, 40);
        assert_eq!(kutular[0].height, 50); // 40 + 10

        assert_eq!(kutular[1].tag, "p");
        assert_eq!(kutular[1].text, "Yerli Tarayici");
        assert_eq!(kutular[1].y, 78); // 16 + 50 + 12
        assert_eq!(kutular[1].color, "blue");
    }

    #[test]
    fn test_uzun_metin_satir_kaydirma_ve_liste() {
        let html = "<ul><li>Bu cok uzun bir liste maddesidir ve dar ekranda alt satira kaymalidir</li></ul>";
        let dom = parse_html(html);
        let kutular = compute_layout(&dom, &[], 220);

        assert!(kutular.len() >= 2);
        assert!(kutular[0].text.starts_with("• "));
        assert_eq!(kutular[0].x, 32);
    }

    #[test]
    fn test_class_id_border_ve_yanyana_linkler() {
        let html = "<body><nav><a href=\"/1\">Menu 1</a><a href=\"/2\">Menu 2</a></nav><div class=\"kart\" id=\"ozel\"><p>Kart Icerigi</p></div></body>";
        let css = ".kart { background-color: #e0f2fe; border: 1px solid #0284c7; } #ozel { color: #0369a1; }";

        let dom = parse_html(html);
        let kurallar = parse_css(css);
        let kutular = compute_layout(&dom, &kurallar, 800);

        // 2 menü linki + 1 birleşik `.kart` çerçeve kutusu + 1 içindeki `<p>` metin kutusu = 4 kutu
        assert_eq!(kutular.len(), 4);
        // İlk iki menü linki aynı satırda (y = 16) yan yana (farklı x) durmalı!
        assert_eq!(kutular[0].y, 16);
        assert_eq!(kutular[1].y, 16);
        assert!(kutular[1].x > kutular[0].x);

        // 3. kutu kapsayıcı `.kart` kutusu (arka plan ve çerçeve tek bir kutuda birleşik!)
        assert_eq!(kutular[2].bg_color, Some("#e0f2fe".to_string()));
        assert_eq!(kutular[2].border_color, Some("#0284c7".to_string()));
        // 4. kutu içindeki metin (#ozel rengini miras almış ve tekrar çerçeve çizmiyor!)
        assert_eq!(kutular[3].color, "#0369a1");
        assert_eq!(kutular[3].border_color, None);
    }

    #[test]
    fn test_img_etiketi_kutu_yerlesimi() {
        let html = "<body><h1>Galeri</h1><img src=\"/logo.bmp\" alt=\"Anka Logosu\" width=\"320\" height=\"120\"><p>Alt yazi</p></body>";
        let dom = parse_html(html);
        let kutular = compute_layout(&dom, &[], 800);

        assert_eq!(kutular.len(), 3);
        let img = &kutular[1];
        assert_eq!(img.tag, "img");
        assert_eq!(img.image_src.as_deref(), Some("/logo.bmp"));
        assert_eq!(img.text, "[Gorsel: Anka Logosu]");
        assert_eq!(img.width, 320);
        assert_eq!(img.height, 120);
        assert!(kutular[2].y >= img.y + img.height);
    }

    #[test]
    fn test_flexbox_yanyana_sutunlar_ve_kutu_modeli() {
        let html = "<body><div class=\"satir\"><div class=\"kutu\"><p>Sutun 1</p></div><div class=\"kutu\"><p>Sutun 2</p></div></div></body>";
        let css = ".satir { display: flex; gap: 16px; } .kutu { background-color: #f8fafc; border: 1px solid #cbd5e1; padding: 10px; text-align: center; }";

        let dom = parse_html(html);
        let kurallar = parse_css(css);
        let kutular = compute_layout(&dom, &kurallar, 800);

        // 2 kapsayıcı kutu (Sutun 1 ve Sutun 2) aynı `y` yüksekliğinde, yan yana (`x` farklı) dizilmeli!
        let kartlar: Vec<&LayoutBox> = kutular.iter().filter(|b| b.tag == "div").collect();
        assert_eq!(kartlar.len(), 2);
        assert_eq!(kartlar[0].y, kartlar[1].y);
        assert!(kartlar[1].x > kartlar[0].x + kartlar[0].width);
        assert_eq!(kartlar[0].padding, 10);
        assert_eq!(kartlar[0].text_align, "center");
    }

    #[test]
    fn test_form_ve_input_yerlesimi() {
        let html = "<body><form action=\"https://tr.wikipedia.org/w/index.php\"><input type=\"text\" name=\"search\" placeholder=\"Vikipedi ara\"><input type=\"submit\" value=\"Ara\"></form></body>";
        let dom = parse_html(html);
        let kutular = compute_layout(&dom, &[], 800);

        assert_eq!(kutular.len(), 2);
        assert_eq!(kutular[0].tag, "input");
        assert_eq!(kutular[0].input_name.as_deref(), Some("search"));
        assert_eq!(
            kutular[0].form_action.as_deref(),
            Some("https://tr.wikipedia.org/w/index.php")
        );
        assert!(!kutular[0].is_submit);

        assert_eq!(kutular[1].tag, "button");
        assert!(kutular[1].is_submit);
        // Metin kutusu ile Gönder butonu aynı satırda yan yana olmalı!
        assert_eq!(kutular[0].y, kutular[1].y);
        assert!(kutular[1].x > kutular[0].x);
    }

    #[test]
    fn test_display_none_hidden_br_ve_inline_etiketler() {
        let html = "<body><div style=\"display: none\"><p>Gizli CSS</p></div><p hidden>Gizli Attr</p><noscript><p>Noscript</p></noscript><p>Satir 1</p><br><small>Kucuk Not</small><strong>Kalın Baslik</strong></body>";
        let dom = parse_html(html);
        let kutular = compute_layout(&dom, &[], 800);

        assert!(!kutular.iter().any(|b| b.text.contains("Gizli")));
        assert!(!kutular.iter().any(|b| b.text.contains("Noscript")));
        let small = kutular.iter().find(|b| b.tag == "small").expect("small bulunamadi");
        let strong = kutular.iter().find(|b| b.tag == "strong").expect("strong bulunamadi");
        assert_eq!(small.font_size, 13);
        assert!(small.y > kutular[0].y + kutular[0].height);
        assert_eq!(strong.text, "Kalın Baslik");
    }

    #[test]
    fn test_table_tr_td_yatay_yerlesim() {
        let html = "<body><table><tr><td>Sutun A</td><td>Sutun B</td><td>Sutun C</td></tr></table></body>";
        let dom = parse_html(html);
        let kutular = compute_layout(&dom, &[], 800);

        assert_eq!(kutular.len(), 3);
        assert_eq!(kutular[0].y, kutular[1].y);
        assert_eq!(kutular[1].y, kutular[2].y);
        assert!(kutular[1].x > kutular[0].x);
        assert!(kutular[2].x > kutular[1].x);
    }

    #[test]
    fn test_body_arka_plani_ve_orantisal_gorsel_boyutu() {
        let html = "<body bgcolor=\"#f6f6ef\"><img src=\"/hero.png\" alt=\"Hero\"></body>";
        let dom = parse_html(html);
        let bg = resolve_body_background(&dom, &[]);
        assert_eq!(bg.as_deref(), Some("#f6f6ef"));

        let mut sizes = HashMap::new();
        sizes.insert("/hero.png".to_string(), (800, 400));
        let kutular = compute_layout_with_images(&dom, &[], 500, &sizes);
        assert_eq!(kutular.len(), 1);
        // 500px viewport -> max_w = 468, oranti 2:1 -> height ~ 234
        assert!(kutular[0].width <= 468);
        assert_eq!(kutular[0].height, (kutular[0].width * 400) / 800);
    }

    #[test]
    fn test_select_option_ve_link_alt_etiket_rengi() {
        let html = "<body><select><option>Turkce</option><option selected>English</option></select><a href=\"/en\"><strong>English</strong></a></body>";
        let dom = parse_html(html);
        let kutular = compute_layout(&dom, &[], 800);

        assert_eq!(kutular.len(), 2);
        assert_eq!(kutular[0].tag, "select");
        assert!(kutular[0].text.starts_with("English"));
        assert_eq!(kutular[1].tag, "strong");
        assert_eq!(kutular[1].href.as_deref(), Some("/en"));
        assert_eq!(kutular[1].color, "#1d4ed8");
    }

    #[test]
    fn test_css_soy_cocuk_secicileri_ve_genislik() {
        let html = "<body><div class=\"menu\"><a href=\"/1\">Menu Link</a></div><div class=\"kart\"><div><p>Torun</p></div><p>Cocuk</p></div></body>";
        let css = ".menu a { color: red; } .kart > p { color: green; } .kart { background-color: #f8fafc; max-width: 300px; }";
        let dom = parse_html(html);
        let kurallar = parse_css(css);
        let kutular = compute_layout(&dom, &kurallar, 800);

        let menu_link = kutular.iter().find(|b| b.text == "Menu Link").unwrap();
        let torun = kutular.iter().find(|b| b.text == "Torun").unwrap();
        let cocuk = kutular.iter().find(|b| b.text == "Cocuk").unwrap();
        let kart = kutular.iter().find(|b| b.tag == "div" && b.bg_color.is_some()).unwrap();

        assert_eq!(menu_link.color, "red");
        assert_eq!(torun.color, "black");
        assert_eq!(cocuk.color, "green");
        assert_eq!(kart.width, 300);
    }

    #[test]
    fn test_post_form_ve_parola_input_ozellikleri() {
        let html = "<body><form action=\"/oturum\" method=\"post\"><input type=\"text\" name=\"user\"><input type=\"password\" name=\"pw\"><input type=\"submit\" value=\"Giris\"></form></body>";
        let dom = parse_html(html);
        let kutular = compute_layout(&dom, &[], 800);

        let user_box = kutular
            .iter()
            .find(|b| b.input_name.as_deref() == Some("user"))
            .expect("user input kutusu");
        let pw_box = kutular
            .iter()
            .find(|b| b.input_name.as_deref() == Some("pw"))
            .expect("password input kutusu");
        let submit_box = kutular
            .iter()
            .find(|b| b.is_submit)
            .expect("submit butonu");

        assert!(!user_box.is_password);
        assert!(user_box.is_post_form);
        assert!(pw_box.is_password);
        assert!(pw_box.is_post_form);
        assert!(submit_box.is_post_form);
        assert_eq!(submit_box.form_action.as_deref(), Some("/oturum"));
    }

    #[test]
    fn test_css_border_radius_ayristirma() {
        let html = "<body><div class=\"yuvarlak\"><p>Yuvarlak Kose</p></div><a class=\"btn\" href=\"/ok\">Buton</a></body>";
        let css = ".yuvarlak { background-color: #f8fafc; border-radius: 12px; padding: 8px; } .btn { background-color: #dbeafe; border-radius: 6px; }";
        let dom = parse_html(html);
        let kurallar = parse_css(css);
        let kutular = compute_layout(&dom, &kurallar, 800);

        let kart = kutular
            .iter()
            .find(|b| b.tag == "div" && b.bg_color.is_some())
            .expect("yuvarlak div");
        let btn = kutular.iter().find(|b| b.tag == "a").expect("btn link");

        assert_eq!(kart.border_radius, 12);
        assert_eq!(btn.border_radius, 6);
    }

    #[test]
    fn test_textarea_cok_satirli_yerlesim() {
        let html = "<body><form action=\"/not\" method=\"POST\"><textarea name=\"icerik\" rows=\"4\" placeholder=\"Not yaz...\"></textarea><input type=\"submit\" value=\"Gonder\"></form></body>";
        let dom = parse_html(html);
        let kutular = compute_layout(&dom, &[], 800);

        let area = kutular
            .iter()
            .find(|b| b.tag == "textarea")
            .expect("textarea kutusu");
        assert!(area.is_multiline);
        assert!(area.is_post_form);
        assert_eq!(area.input_name.as_deref(), Some("icerik"));
        assert_eq!(area.text, "Not yaz...");
        assert_eq!(area.height, 94);
    }

    #[test]
    fn test_box_shadow_ve_font_weight_style_mirasi() {
        let html = "<body><div class=\"kart\"><p>Kalin ve Egik</p><p class=\"duz\">Normal</p></div></body>";
        let css = ".kart { background-color: #ecfdf5; box-shadow: 0 4px 10px rgba(0,0,0,0.1); font-weight: bold; font-style: italic; } .duz { font-weight: normal; font-style: normal; }";
        let dom = parse_html(html);
        let kurallar = parse_css(css);
        let kutular = compute_layout(&dom, &kurallar, 800);

        let kart = kutular
            .iter()
            .find(|b| b.tag == "div" && b.bg_color.is_some())
            .expect("golgeli kart kutusu");
        let p_miras = kutular
            .iter()
            .find(|b| b.text == "Kalin ve Egik")
            .expect("miras alan p");
        let p_duz = kutular.iter().find(|b| b.text == "Normal").expect("normal p");

        assert!(kart.has_shadow);
        assert!(!p_miras.has_shadow);
        assert!(p_miras.is_bold);
        assert!(p_miras.is_italic);
        assert!(!p_duz.is_bold);
        assert!(!p_duz.is_italic);
    }

    #[test]
    fn test_position_relative_absolute_z_index_ve_line_height() {
        let html = concat!(
            "<body>",
            "<div class=\"kapsayici\"><div class=\"rozet\"><p>YENI</p></div><p class=\"govde\">Ana metin</p></div>",
            "<p class=\"kayik\">Kaydirildi</p>",
            "</body>"
        );
        let css = concat!(
            ".kapsayici { position: relative; background-color: #ecfdf5; padding: 10px; }",
            ".rozet { position: absolute; top: 6px; right: 8px; z-index: 25; background-color: #ef4444; color: white; }",
            ".govde { line-height: 36px; }",
            ".kayik { position: relative; top: 10px; left: 20px; }"
        );
        let dom = parse_html(html);
        let kurallar = parse_css(css);
        let kutular = compute_layout(&dom, &kurallar, 800);

        let kapsayici = kutular
            .iter()
            .find(|b| b.tag == "div" && b.bg_color.as_deref() == Some("#ecfdf5"))
            .expect("kapsayici kart");
        let rozet = kutular
            .iter()
            .find(|b| b.tag == "div" && b.bg_color.as_deref() == Some("#ef4444"))
            .expect("absolute rozet");
        let rozet_metin = kutular.iter().find(|b| b.text == "YENI").expect("rozet metni");
        let govde = kutular.iter().find(|b| b.text == "Ana metin").expect("govde metni");
        let kayik = kutular.iter().find(|b| b.text == "Kaydirildi").expect("relative metin");

        assert_eq!(govde.height, 36);
        assert_eq!(rozet.z_index, 25);
        assert_eq!(rozet_metin.z_index, 25);
        // Rozet `position: absolute` olduğu için kapsayıcının sağ üst köşesine yerleşmeli:
        assert!(rozet.x > kapsayici.x + 300);
        assert_eq!(rozet.y, kapsayici.y + 6);
        // `position: relative; left: 20px` baz X=16'dan +20 = 36 olmalı:
        assert_eq!(kayik.x, 36);
    }

    #[test]
    fn test_css_grid_overflow_hidden_ve_opacity() {
        let html = concat!(
            "<body>",
            "<div class=\"izgara\">",
            "<div class=\"hucre\"><p>Hucre 1</p></div>",
            "<div class=\"hucre\"><p>Hucre 2</p></div>",
            "<div class=\"hucre silik\"><p>Hucre 3</p></div>",
            "<div class=\"hucre\"><p>Hucre 4</p></div>",
            "</div>",
            "<div class=\"kesik\"><p>Gorunur</p><p>Satir 2</p><p>Tasan</p></div>",
            "</body>"
        );
        let css = concat!(
            ".izgara { display: grid; grid-template-columns: repeat(3, 1fr); gap: 10px; }",
            ".hucre { background-color: #ecfdf5; border: 1px solid #6ee7b7; padding: 8px; }",
            ".silik { opacity: 0.6; }",
            ".kesik { background-color: #ffedd5; overflow: hidden; max-height: 50px; padding: 8px; }"
        );
        let dom = parse_html(html);
        let kurallar = parse_css(css);
        let kutular = compute_layout(&dom, &kurallar, 800);

        let h1 = kutular.iter().find(|b| b.text == "Hucre 1").unwrap();
        let h2 = kutular.iter().find(|b| b.text == "Hucre 2").unwrap();
        let h3 = kutular.iter().find(|b| b.text == "Hucre 3").unwrap();
        let h4 = kutular.iter().find(|b| b.text == "Hucre 4").unwrap();
        assert_eq!(h1.y, h2.y);
        assert_eq!(h2.y, h3.y);
        assert!(h2.x > h1.x && h3.x > h2.x);
        // 4. hücre ikinci satıra geçip ilk sütun X konumuna hizalanmalı:
        assert_eq!(h4.x, h1.x);
        assert!(h4.y > h1.y);
        assert_eq!(h3.opacity_pct, 60);

        let kesik = kutular
            .iter()
            .find(|b| b.tag == "div" && b.bg_color.as_deref() == Some("#ffedd5"))
            .unwrap();
        assert_eq!(kesik.height, 50);
        // `overflow: hidden` nedeniyle `kesik` altındaki taşan metin elenmeli:
        assert!(kutular.iter().all(|b| b.text != "Tasan"));
    }

    #[test]
    fn test_media_query_duyarli_yerlesim() {
        let html = concat!(
            "<body>",
            "<div class=\"duyarli\">",
            "<div class=\"kutu\"><p>Sutun A</p></div>",
            "<div class=\"kutu\"><p>Sutun B</p></div>",
            "<div class=\"kutu gizli_dar\"><p>Ekstra</p></div>",
            "</div></body>"
        );
        let css = concat!(
            ".duyarli { display: grid; grid-template-columns: repeat(3, 1fr); gap: 8px; }",
            "@media (max-width: 650px) {",
            "  .duyarli { grid-template-columns: 1fr; }",
            "  .gizli_dar { display: none; }",
            "}"
        );
        let dom = parse_html(html);
        let rules = parse_css(css);

        // Geniş masaüstü (900px): 3 sütun yan yana, `Ekstra` görünür
        let genis = compute_layout(&dom, &rules, 900);
        let a_g = genis.iter().find(|b| b.text == "Sutun A").unwrap();
        let b_g = genis.iter().find(|b| b.text == "Sutun B").unwrap();
        assert_eq!(a_g.y, b_g.y);
        assert!(genis.iter().any(|b| b.text == "Ekstra"));

        // Dar mobil/pencere (500px): tek sütun alt alta, `.gizli_dar` gizlenir
        let dar = compute_layout(&dom, &rules, 500);
        let a_d = dar.iter().find(|b| b.text == "Sutun A").unwrap();
        let b_d = dar.iter().find(|b| b.text == "Sutun B").unwrap();
        assert_eq!(a_d.x, b_d.x);
        assert!(b_d.y > a_d.y);
        assert!(dar.iter().all(|b| b.text != "Ekstra"));
    }

    #[test]
    fn test_oznetelik_hover_gradient_font_family_ve_svg() {
        let html = concat!(
            "<body>",
            "<div class=\"kahraman\"><h1>Anka</h1></div>",
            "<div data-rol=\"rozet\" class=\"kutu\"><p>Rozet</p></div>",
            "<a class=\"pill\" href=\"https://example.org/haber\">Haber</a>",
            "<pre>kod</pre>",
            "<svg width=\"48\" height=\"48\" viewBox=\"0 0 48 48\">",
            "<rect x=\"2\" y=\"2\" width=\"44\" height=\"44\" rx=\"8\" fill=\"#0f172a\"/>",
            "<circle cx=\"24\" cy=\"24\" r=\"12\" fill=\"#38bdf8\"/>",
            "<line x1=\"10\" y1=\"24\" x2=\"38\" y2=\"24\" stroke=\"#ffffff\" stroke-width=\"2\"/>",
            "</svg>",
            "</body>"
        );
        let css = concat!(
            ".kahraman { background: linear-gradient(135deg, #0f172a, #1d4ed8); font-family: 'Georgia', serif; }",
            "[data-rol=\"rozet\"] { color: #92400e; background-color: #fef3c7; }",
            "a.pill { color: #1d4ed8; background-color: #eff6ff; }",
            "a.pill:hover { color: #ffffff; background-color: #1d4ed8; }",
            "a[href^=\"https\"] { font-weight: bold; }"
        );
        let dom = parse_html(html);
        let rules = parse_css(css);
        let kutular = compute_layout(&dom, &rules, 800);

        let h1 = kutular.iter().find(|b| b.text == "Anka").unwrap();
        assert_eq!(h1.font_family.as_deref(), Some("Georgia, serif"));

        let kahraman = kutular
            .iter()
            .find(|b| b.tag == "div" && b.bg_color.as_deref().is_some_and(|s| s.starts_with("linear-gradient")))
            .expect("gradient div");
        assert!(kahraman.bg_color.as_deref().unwrap().contains("#1d4ed8"));

        let rozet = kutular.iter().find(|b| b.text == "Rozet").unwrap();
        assert_eq!(rozet.color, "#92400e");

        let link = kutular.iter().find(|b| b.text == "Haber").unwrap();
        assert!(link.is_bold);
        assert_eq!(link.hover_color.as_deref(), Some("#ffffff"));
        assert_eq!(link.hover_bg_color.as_deref(), Some("#1d4ed8"));

        let kod = kutular.iter().find(|b| b.text == "kod").unwrap();
        assert_eq!(kod.font_family.as_deref(), Some("monospace"));

        let svg = kutular.iter().find(|b| b.tag == "svg").unwrap();
        assert_eq!(svg.width, 48);
        assert_eq!(svg.height, 48);
        let spec = svg.image_src.as_deref().unwrap();
        assert!(spec.starts_with("svg://w=48&h=48&vb=0,0,48,48|"));
        assert!(spec.contains("R:2^2^44^44^8^#0f172a"));
        assert!(spec.contains("C:24^24^12^#38bdf8"));
        assert!(spec.contains("L:10^24^38^24^#ffffff^2"));
    }

    #[test]
    fn test_v040_ozgulluk_border_box_auto_ortalama_ve_inline_akis() {
        let html = concat!(
            "<body>",
            "<div class=\"panel\" style=\"box-sizing: border-box; width: 400px; padding: 20px; border: 5px solid #334155; margin: 12px auto;\">",
            "<p class=\"ozel\">Ozgulluk ve Inline Akis Testi: <b>Kalin</b> ve <a href=\"#\">uzun link</a> paragraf icinde kesilmeden alt satira akar.</p>",
            "</div>",
            "<div class=\"kutu-icerik\" style=\"box-sizing: content-box; width: 300px; padding: 15px; border: 5px solid #475569;\">",
            "<p>Icerik Kutusu</p>",
            "</div>",
            "</body>"
        );
        let css = concat!(
            "div.panel p.ozel { color: #0f172a; }",
            "p { color: #dc2626; }"
        );
        let dom = parse_html(html);
        let rules = parse_css(css);
        let kutular = compute_layout(&dom, &rules, 800);

        // Specificity: `div.panel p.ozel` (0,2,2) mutlak surette sonraki `p` (0,0,1) kuralini yenmeli:
        let kalin = kutular.iter().find(|b| b.text == "Kalin").unwrap();
        assert_eq!(kalin.color, "#0f172a");

        // border-box: toplam dis genislik 400px ve margin: auto ile ortalanmis (`x = (800 - 400) / 2 = 200`):
        let panel = kutular
            .iter()
            .find(|b| b.tag == "div" && b.border_color.as_deref() == Some("#334155"))
            .unwrap();
        assert_eq!(panel.width, 400);
        assert_eq!(panel.x, 200);

        // content-box: toplam ic+dolgu genisligi = 300 + 2*15 = 330px:
        let icerik_kutusu = kutular
            .iter()
            .find(|b| b.tag == "div" && b.border_color.as_deref() == Some("#475569"))
            .unwrap();
        assert_eq!(icerik_kutusu.width, 330);

        // Inline akis: <b> ve <a> tek satir icinde 28 karakter siniri olmadan duzgun akmali:
        assert!(kutular.iter().any(|b| b.tag == "a" && b.text == "uzun link"));
    }

    #[test]
    fn test_tablo_cok_satir_hizalama_th_ve_colspan() {
        let html = concat!(
            "<body><table border=\"1\">",
            "<thead><tr><th>Mod</th><th>Motor</th><th>Durum</th></tr></thead>",
            "<tbody>",
            "<tr><td>Telek</td><td>Saf Rust</td><td>100</td></tr>",
            "<tr><td colspan=\"2\">Genis Hucre</td><td>OK</td></tr>",
            "</tbody></table></body>"
        );
        let dom = parse_html(html);
        let boxes = compute_layout(&dom, &[], 800);

        let mod_h = boxes.iter().find(|b| b.text == "Mod").unwrap();
        let telek = boxes.iter().find(|b| b.text == "Telek").unwrap();
        let genis = boxes.iter().find(|b| b.text == "Genis Hucre").unwrap();
        let durum_h = boxes.iter().find(|b| b.text == "Durum").unwrap();
        let n100 = boxes.iter().find(|b| b.text == "100").unwrap();
        let ok = boxes.iter().find(|b| b.text == "OK").unwrap();

        // Aynı sütundaki hücreler aynı X başlangıcına hizalanmalı:
        assert_eq!(mod_h.x, telek.x);
        assert_eq!(telek.x, genis.x);
        assert_eq!(durum_h.x, n100.x);
        assert_eq!(n100.x, ok.x);
        assert!(mod_h.is_bold);

        // `colspan="2"` kapsayıcı hücresi iki sütun toplamına denk genişlikte olmalı:
        let genis_frame = boxes
            .iter()
            .find(|b| b.tag == "td" && b.text.is_empty() && b.y == genis.y - 6)
            .unwrap();
        let telek_frame = boxes
            .iter()
            .find(|b| b.tag == "td" && b.text.is_empty() && b.y == telek.y - 6 && b.x == telek.x - 8)
            .unwrap();
        assert!(genis_frame.width > telek_frame.width);
    }

    #[test]
    fn test_v041_checkbox_radio_ve_svg_path() {
        let html = concat!(
            "<body><form action=\"/gonder\">",
            "<input type=\"checkbox\" name=\"kabul\" value=\"evet\" checked>",
            "<input type=\"radio\" name=\"sec\" value=\"tr\" checked>",
            "<input type=\"radio\" name=\"sec\" value=\"en\">",
            "<select name=\"dil\"><option value=\"tr\">Turkce</option><option value=\"en\" selected>English</option></select>",
            "</form>",
            "<svg width=\"32\" height=\"32\" viewBox=\"0 0 32 32\"><path d=\"M 2 2 L 30 16 L 2 30 Z\" fill=\"#1d4ed8\" stroke=\"#ffffff\" stroke-width=\"2\"/></svg>",
            "</body>"
        );
        let boxes = compute_layout(&parse_html(html), &[], 800);

        let cb = boxes.iter().find(|b| b.tag == "checkbox").unwrap();
        assert!(cb.is_checked);
        assert_eq!(cb.control_value.as_deref(), Some("evet"));
        assert_eq!(cb.width, 20);

        let radios: Vec<_> = boxes.iter().filter(|b| b.tag == "radio").collect();
        assert_eq!(radios.len(), 2);
        assert!(radios[0].is_checked);
        assert!(!radios[1].is_checked);

        let sel = boxes.iter().find(|b| b.tag == "select").unwrap();
        assert_eq!(sel.input_name.as_deref(), Some("dil"));
        assert_eq!(sel.control_value.as_deref(), Some("en"));

        let svg = boxes.iter().find(|b| b.tag == "svg").unwrap();
        let spec = svg.image_src.as_deref().unwrap();
        assert!(spec.contains("P:M 2 2 L 30 16 L 2 30 Z^#1d4ed8^#ffffff^2"));
    }

    #[test]
    fn test_v042_fixed_sticky_nth_child_min_height_ve_svg_sekilleri() {
        let css = concat!(
            ".nav { position: fixed; top: 0; background: #0f172a; color: #ffffff; }",
            ".alt { min-height: 120px; border: 1px solid #cbd5e1; }",
            ".bosluk { min-height: 80px; }",
            ".yapiskan { position: sticky; top: 12px; background: #ffffff; padding: 6px; }",
            "li:first-child { color: #16a34a; }",
            "li:last-child { color: #dc2626; }",
            "li:nth-child(even) { background: #e2e8f0; }"
        );
        let html = concat!(
            "<body>",
            "<div class=\"alt\">Kisa icerik</div>",
            "<div class=\"bosluk\"><p>Ust satir</p></div>",
            "<div class=\"nav\"><a href=\"/ana\">Sabit Baslik</a></div>",
            "<div class=\"yapiskan\"><p>Yapiskan Satir</p></div>",
            "<ul><li>Bir</li><li>Iki</li><li>Uc</li><li>Dort</li></ul>",
            "<svg width=\"60\" height=\"40\" viewBox=\"0 0 60 40\">",
            "<ellipse cx=\"20\" cy=\"20\" rx=\"12\" ry=\"6\" fill=\"#2563eb\" stroke=\"#ffffff\" stroke-width=\"1\"/>",
            "<polygon points=\"40,5 55,30 30,30\" fill=\"#ef4444\"/>",
            "<polyline points=\"2,36 30,36 58,36\" stroke=\"#0f172a\" stroke-width=\"2\"/>",
            "</svg>",
            "</body>"
        );
        let boxes = compute_layout(&parse_html(html), &parse_css(css), 800);

        let nav = boxes
            .iter()
            .find(|b| b.tag == "a" && b.text == "Sabit Baslik")
            .unwrap();
        assert!(nav.is_fixed);
        assert!(nav.z_index >= 50);
        assert!(nav.y < 30);

        let alt = boxes
            .iter()
            .find(|b| b.tag == "div" && b.height >= 120)
            .unwrap();
        assert!(alt.height >= 120);

        let yap_box = boxes
            .iter()
            .find(|b| b.tag == "div" && b.sticky_top == Some(12) && b.text.is_empty())
            .unwrap();
        assert!(yap_box.y >= alt.y + alt.height + 80);
        let yap = boxes
            .iter()
            .find(|b| b.tag == "p" && b.text == "Yapiskan Satir")
            .unwrap();
        assert!(yap.sticky_top.unwrap() > 12);
        assert_eq!(yap.sticky_top.unwrap() - 12, (yap.y - yap_box.y) as i32);

        let li1 = boxes.iter().find(|b| b.text.contains("Bir")).unwrap();
        let li2 = boxes
            .iter()
            .find(|b| b.tag == "li" && b.bg_color.as_deref() == Some("#e2e8f0"))
            .unwrap();
        let li4 = boxes.iter().find(|b| b.text.contains("Dort")).unwrap();
        assert_eq!(li1.color, "#16a34a");
        assert_eq!(li4.color, "#dc2626");
        assert_eq!(li2.bg_color.as_deref(), Some("#e2e8f0"));

        let svg = boxes.iter().find(|b| b.tag == "svg").unwrap();
        let spec = svg.image_src.as_deref().unwrap();
        assert!(spec.contains("E:20^20^12^6^#2563eb^#ffffff^1"));
        assert!(spec.contains("P:M 40 5 L 55 30 L 30 30 Z^#ef4444^none^1.5"));
        assert!(spec.contains("P:M 2 36 L 30 36 L 58 36^none^#0f172a^2"));
    }

    #[test]
    fn test_v043_not_focus_inline_flex_coklu_golge_ve_ic_ice_kisitlama() {
        let css = concat!(
            ".btn { color: #334155; }",
            ".btn:not(.pasif) { color: #2563eb; }",
            "div[data-kutu]:not([hidden]) { background-color: #f8fafc; border: 1px solid #cbd5e1; border-radius: 10px; box-shadow: 0 1px 2px rgba(15,23,42,0.08), 0 8px 16px rgba(15,23,42,0.12); padding: 10px; }",
            "input:focus { border: 2px solid #dc2626; background-color: #fef2f2; }",
            ".rozetler { display: inline-flex; gap: 10px; }"
        );
        let html = concat!(
            "<body>",
            "<div data-kutu=\"ana\">",
            "  <div class=\"rozetler\"><span>Ilk</span><span>Iki</span></div>",
            "  <p class=\"btn\">AktifBtn</p>",
            "  <p class=\"btn pasif\">PasifBtn</p>",
            "  <table><tr><td>1</td><td>2</td><td>3</td><td>4</td><td>5</td><td>6</td><td>7</td><td><input type=\"text\" name=\"hucre_girdi\" value=\"ABC\"></td></tr></table>",
            "</div>",
            "</body>"
        );
        let boxes = compute_layout(&parse_html(html), &parse_css(css), 860);

        let aktif = boxes.iter().find(|b| b.text == "AktifBtn").unwrap();
        let pasif = boxes.iter().find(|b| b.text == "PasifBtn").unwrap();
        assert_eq!(aktif.color, "#2563eb");
        assert_eq!(pasif.color, "#334155");

        let dis_kart = boxes
            .iter()
            .find(|b| b.tag == "div" && b.shadow_layers >= 2 && b.bg_color.as_deref() == Some("#f8fafc"))
            .expect("Dis :not([hidden]) kart ve cok katmanli golge olmali");
        assert!(dis_kart.shadow_layers >= 2);

        let r1 = boxes.iter().find(|b| b.text == "Ilk").unwrap();
        let r2 = boxes.iter().find(|b| b.text == "Iki").unwrap();
        assert_eq!(r1.y, r2.y);
        assert!(r2.x > r1.x);

        let inp = boxes
            .iter()
            .find(|b| b.tag == "input" && b.input_name.as_deref() == Some("hucre_girdi"))
            .unwrap();
        assert_eq!(inp.focus_border_color.as_deref(), Some("#dc2626"));
        assert_eq!(inp.focus_bg_color.as_deref(), Some("#fef2f2"));
        assert!(inp.width <= 120, "Ic ice tablo hucresinde input genisligi sigmali: {}", inp.width);
    }

    #[test]
    fn test_v044_css_vars_text_decoration_white_space_ve_kismi_kenarlik() {
        let css = concat!(
            ":root { --tema-yazi: #dc2626; --tema-arka: #f0fdf4; }",
            ".yerel-kapsam { --tema-yazi: #1d4ed8; }",
            ".vurgulu { color: var(--tema-yazi); background-color: var(--olmayan-renk, #fef3c7); border-left: 4px solid #2563eb; border-bottom: 2px solid #059669; padding: 8px; }",
            "a.duz { text-decoration: none; }",
            ".cizili { text-decoration: line-through; }",
            ".tek-satir { white-space: nowrap; }",
            ".onceden-bicimli { white-space: pre; }"
        );
        let html = concat!(
            "<body>",
            "<div class=\"yerel-kapsam\">",
            "  <p class=\"vurgulu\">YerelVarMetin</p>",
            "</div>",
            "<a class=\"duz\" href=\"https://example.com\">AltCizgisiz</a>",
            "<span class=\"cizili\">UstuCizili</span>",
            "<div style=\"width: 110px;\"><p class=\"tek-satir\">Bu uzun metin hic kirilmadan tek satirda kalmalidir</p></div>",
            "<div class=\"onceden-bicimli\">IlkPreSatir\nIkinciPreSatir</div>",
            "<form onsubmit=\"kontrol()\">",
            "  <input type=\"text\" name=\"ad\" value=\"Baslangic\" onkeydown=\"tus()\">",
            "  <textarea name=\"aciklama\">NotSatiri</textarea>",
            "  <button type=\"submit\">Gonder</button>",
            "</form>",
            "</body>"
        );
        let boxes = compute_layout(&parse_html(html), &parse_css(css), 860);

        let vurgulu = boxes
            .iter()
            .find(|b| b.text == "YerelVarMetin")
            .expect("YerelVarMetin kutusu bulunmali");
        assert_eq!(vurgulu.color, "#1d4ed8");
        assert_eq!(vurgulu.bg_color.as_deref(), Some("#fef3c7"));
        // border-bottom (4) | border-left (8) = 12
        assert_eq!(vurgulu.border_sides, 12);

        let duz_link = boxes.iter().find(|b| b.text == "AltCizgisiz").unwrap();
        assert_eq!(duz_link.text_decoration, 1);

        let ustu = boxes.iter().find(|b| b.text == "UstuCizili").unwrap();
        assert_eq!(ustu.text_decoration, 4);

        let nowrap_sayisi = boxes
            .iter()
            .filter(|b| b.text.contains("Bu uzun metin"))
            .count();
        assert_eq!(nowrap_sayisi, 1, "white-space: nowrap tek satirda kalmali");

        assert!(boxes.iter().any(|b| b.text == "IlkPreSatir"));
        assert!(boxes.iter().any(|b| b.text == "IkinciPreSatir"));

        let inp = boxes
            .iter()
            .find(|b| b.tag == "input" && b.input_name.as_deref() == Some("ad"))
            .unwrap();
        assert!(inp.has_onkey);
        assert!(inp.has_onsubmit);
        assert_eq!(inp.control_value.as_deref(), Some("Baslangic"));

        let ta = boxes
            .iter()
            .find(|b| b.tag == "textarea" && b.input_name.as_deref() == Some("aciklama"))
            .unwrap();
        assert!(ta.has_onsubmit);
        assert_eq!(ta.control_value.as_deref(), Some("NotSatiri"));

        let btn = boxes
            .iter()
            .find(|b| b.tag == "button" && b.text == "Gonder")
            .unwrap();
        assert!(btn.has_onsubmit);
    }

    #[test]
    fn test_v045_flex_wrap_align_justify_border_collapse_ve_sayisal_font_weight() {
        let css = concat!(
            ".wrap-box { display: flex; flex-wrap: wrap; gap: 10px; width: 230px; }",
            ".wrap-item { width: 100px; height: 24px; }",
            ".between-box { display: flex; justify-content: space-between; align-items: center; width: 300px; }",
            ".tall-item { width: 60px; height: 80px; }",
            ".short-item { width: 60px; height: 20px; }",
            ".center-box { display: flex; justify-content: center; width: 300px; }",
            ".mid-item { width: 100px; height: 20px; }",
            "table.collapsed { border-collapse: collapse; }",
            "table.collapsed td { border: 1px solid #334155; padding: 4px; width: 60px; }",
            ".w300 { font-weight: 300; }",
            ".w600 { font-weight: 600; }",
            ".w800 { font-weight: 800; }"
        );
        let html = concat!(
            "<body>",
            "<div class=\"wrap-box\">",
            "  <div class=\"wrap-item\">W1</div>",
            "  <div class=\"wrap-item\">W2</div>",
            "  <div class=\"wrap-item\">W3</div>",
            "</div>",
            "<div class=\"between-box\">",
            "  <div class=\"tall-item\">B_Left</div>",
            "  <div class=\"short-item\">B_Right</div>",
            "</div>",
            "<div class=\"center-box\"><div class=\"mid-item\">Ortali</div></div>",
            "<table class=\"collapsed\">",
            "  <tr><td>H1</td><td>H2</td></tr>",
            "  <tr><td>H3</td><td>H4</td></tr>",
            "</table>",
            "<p class=\"w300\">Ince300</p>",
            "<div class=\"w600\"><span>Kalitim600</span></div>",
            "<p class=\"w800\">Extra800</p>",
            "</body>"
        );
        let boxes = compute_layout(&parse_html(html), &parse_css(css), 800);

        let w1 = boxes.iter().find(|b| b.text == "W1").unwrap();
        let w2 = boxes.iter().find(|b| b.text == "W2").unwrap();
        let w3 = boxes.iter().find(|b| b.text == "W3").unwrap();
        assert_eq!(w1.y, w2.y, "ilk iki oge ayni satirda olmali");
        assert!(w3.y > w1.y, "flex-wrap ucuncu ogeyi yeni satira indirmeli");

        let b_left = boxes.iter().find(|b| b.text == "B_Left").unwrap();
        let b_right = boxes.iter().find(|b| b.text == "B_Right").unwrap();
        assert!(b_right.x >= b_left.x + 180, "space-between sag ogeyi saga itmeli");
        assert!(b_right.y > b_left.y, "align-items: center kisa ogeyi dikey ortalamali");

        let ortali = boxes.iter().find(|b| b.text == "Ortali").unwrap();
        assert!(ortali.x >= 80 && ortali.x <= 120, "justify-content: center x={}", ortali.x);

        let td_boxes: Vec<&LayoutBox> = boxes.iter().filter(|b| b.tag == "td" && b.text.is_empty()).collect();
        assert_eq!(td_boxes.len(), 4);
        assert_eq!(td_boxes[1].x, td_boxes[0].x + td_boxes[0].width, "collapse yatay bosluk=0");
        assert_eq!(td_boxes[2].y, td_boxes[0].y + td_boxes[0].height, "collapse dikey bosluk=0");

        assert_eq!(boxes.iter().find(|b| b.text == "Ince300").unwrap().font_weight, 300);
        assert_eq!(boxes.iter().find(|b| b.text == "Kalitim600").unwrap().font_weight, 600);
        assert_eq!(boxes.iter().find(|b| b.text == "Extra800").unwrap().font_weight, 800);
    }

    #[test]
    fn test_v046_flex_column_overflow_scroll_visibility_ve_display_none() {
        let css = concat!(
            ".col-flex { display: flex; flex-direction: column; justify-content: space-between; align-items: center; width: 200px; height: 150px; }",
            ".cf-item { width: 80px; height: 24px; }",
            ".gizli-flex { display: none; }",
            ".vis-hide { visibility: hidden; height: 42px; background-color: #ef4444; }",
            ".vis-show { visibility: visible; }",
            ".scroll-kutu { overflow-y: auto; max-height: 60px; width: 240px; }"
        );
        let html = concat!(
            "<body>",
            "<div class=\"col-flex\">",
            "  <div class=\"cf-item\">UstOge</div>",
            "  <div class=\"cf-item gizli-flex\">YokOge</div>",
            "  <div class=\"cf-item\">AltOge</div>",
            "</div>",
            "<div class=\"vis-hide\"><span class=\"vis-show\">IcGorunur</span></div>",
            "<p>SonrakiParagraf</p>",
            "<div id=\"kayan\" class=\"scroll-kutu\">",
            "  <p>Satir1</p><p>Satir2</p><p>Satir3</p><p>Satir4</p><p>Satir5</p>",
            "</div>",
            "</body>"
        );
        let dom = parse_html(html);
        let rules = parse_css(css);
        let empty_imgs = std::collections::HashMap::new();
        let mut scrolls = std::collections::HashMap::new();

        let boxes = compute_layout_with_images_and_scrolls(&dom, &rules, 800, &empty_imgs, &scrolls);

        assert!(
            !boxes.iter().any(|b| b.text == "YokOge"),
            "display: none olan flex cocugu akistan tamamen cikarilmali"
        );
        let ust = boxes.iter().find(|b| b.text == "UstOge").unwrap();
        let alt = boxes.iter().find(|b| b.text == "AltOge").unwrap();
        assert!(
            alt.y >= ust.y + 80,
            "flex-direction: column + space-between alt ogeyi asagi itmeli (ust.y={}, alt.y={})",
            ust.y,
            alt.y
        );
        assert!(
            ust.x >= 50 && ust.x <= 90,
            "flex column align-items: center yatay ortalamali (ust.x={})",
            ust.x
        );

        assert!(
            !boxes.iter().any(|b| b.bg_color.as_deref() == Some("#ef4444")),
            "visibility: hidden kapsayicinin arka plani cizilmemeli"
        );
        let ic = boxes.iter().find(|b| b.text == "IcGorunur").unwrap();
        let sonra = boxes.iter().find(|b| b.text == "SonrakiParagraf").unwrap();
        assert!(
            sonra.y >= ic.y + 30,
            "visibility: hidden yerini korumali (ic.y={}, sonra.y={})",
            ic.y,
            sonra.y
        );

        let scroll_box = boxes
            .iter()
            .find(|b| b.scroll_key.is_some() && b.scroll_max_y > 0)
            .expect("overflow-y: auto kapsayici scroll_key ve scroll_max_y uretmeli");
        let skey = scroll_box.scroll_key.clone().unwrap();
        let max_off = scroll_box.scroll_max_y as i32;
        assert!(boxes.iter().any(|b| b.text == "Satir1"));
        assert!(!boxes.iter().any(|b| b.text == "Satir5"));

        scrolls.insert(skey, max_off);
        let scrolled =
            compute_layout_with_images_and_scrolls(&dom, &rules, 800, &empty_imgs, &scrolls);
        assert!(!scrolled.iter().any(|b| b.text == "Satir1"));
        assert!(scrolled.iter().any(|b| b.text == "Satir5"));
    }

    #[test]
    fn test_v047_flex_grow_shrink_grid_span_ve_stacking_context() {
        let css = concat!(
            "body { margin: 0; padding: 0; }",
            ".grow-row { display: flex; width: 600px; }",
            ".g1 { flex: 1; }",
            ".g2 { flex: 2; }",
            ".shrink-row { display: flex; width: 220px; }",
            ".s1 { width: 180px; flex-shrink: 1; }",
            ".s2 { width: 180px; flex-shrink: 1; }",
            ".col-flex { display: flex; flex-direction: column; width: 200px; height: 240px; }",
            ".cf-top { height: 40px; }",
            ".cf-grow { flex-grow: 1; }",
            ".grid-s { display: grid; grid-template-columns: repeat(3, 1fr); width: 320px; gap: 10px; }",
            ".span2 { grid-column: span 2; }",
            ".row2 { grid-row: span 2; background-color: #dbeafe; }",
            ".ctx-a { position: relative; z-index: 10; }",
            ".ctx-a-kid { position: relative; z-index: 999; }",
            ".ctx-b { position: relative; z-index: 20; }",
            ".ctx-b-kid { position: relative; z-index: 1; }",
        );
        let html = concat!(
            "<body>",
            "<div class=\"grow-row\"><div class=\"g1\">Buyu1</div><div class=\"g2\">Buyu2</div></div>",
            "<div class=\"shrink-row\"><div class=\"s1\">Daral1</div><div class=\"s2\">Daral2</div></div>",
            "<div class=\"col-flex\"><div class=\"cf-top\">SabitUst</div><div class=\"cf-grow\">DikeyBuyu</div></div>",
            "<div class=\"grid-s\">",
            "  <div class=\"span2\">Genis2</div>",
            "  <div class=\"row2\">Uzun2</div>",
            "  <div style=\"height: 40px;\">HucreA</div>",
            "  <div style=\"height: 40px;\">HucreB</div>",
            "</div>",
            "<div class=\"ctx-a\"><div class=\"ctx-a-kid\">AltUst</div></div>",
            "<div class=\"ctx-b\"><div class=\"ctx-b-kid\">UstAlt</div></div>",
            "</body>"
        );
        let dom = parse_html(html);
        let rules = parse_css(css);
        let boxes = compute_layout_with_images_and_scrolls(
            &dom,
            &rules,
            800,
            &std::collections::HashMap::new(),
            &std::collections::HashMap::new(),
        );

        let b1 = boxes.iter().find(|b| b.text == "Buyu1").unwrap();
        let b2 = boxes.iter().find(|b| b.text == "Buyu2").unwrap();
        assert!(
            b2.width >= b1.width + 120,
            "flex: 2 kutusu flex: 1 kutusundan belirgin genis olmali (b1={}, b2={})",
            b1.width,
            b2.width
        );

        let s1 = boxes.iter().find(|b| b.text == "Daral1").unwrap();
        let s2 = boxes.iter().find(|b| b.text == "Daral2").unwrap();
        assert!(
            s1.width + s2.width <= 224,
            "flex-shrink 220px konteynere sigmali (s1={}, s2={})",
            s1.width,
            s2.width
        );

        let cf_grow = boxes.iter().find(|b| b.text == "DikeyBuyu").unwrap();
        assert!(
            cf_grow.height >= 160,
            "sutun flex-grow kalan dikey boslugu doldurmali (h={})",
            cf_grow.height
        );

        let g_wide = boxes.iter().find(|b| b.text == "Genis2").unwrap();
        let g_tall = boxes.iter().find(|b| b.bg_color.as_deref() == Some("#dbeafe")).unwrap();
        let hucre_a = boxes.iter().find(|b| b.text == "HucreA").unwrap();
        assert!(
            g_wide.width >= 190,
            "grid-column: span 2 iki sutunu kapsamali (w={})",
            g_wide.width
        );
        assert!(
            g_tall.x >= g_wide.x + g_wide.width,
            "span 2 sonrasinda 3. sutuna yerlesmeli"
        );
        assert!(
            g_tall.height >= 60,
            "grid-row: span 2 iki satiri kapsamali (h={})",
            g_tall.height
        );
        assert!(
            hucre_a.y > g_wide.y && hucre_a.x < g_tall.x,
            "HucreA 2. satirin 1. sutununa yerlesmeli"
        );

        let a_kid = boxes.iter().find(|b| b.text == "AltUst").unwrap();
        let b_kid = boxes.iter().find(|b| b.text == "UstAlt").unwrap();
        assert_eq!(a_kid.z_ctx, Some((10, 999)));
        assert_eq!(b_kid.z_ctx, Some((20, 1)));
        assert!(a_kid.z_ctx < b_kid.z_ctx);
    }

    #[test]
    fn test_v048_css_calc_min_width_ve_sticky_sinir_kalitimi() {
        let css = concat!(
            "body { margin: 0; padding: 0; }",
            ".kapsayici { width: 500px; background-color: #f8fafc; padding: 10px; }",
            ".calc-kutu { width: calc(100% - 80px); height: calc(20px * 2 + 12px); background-color: #dbeafe; }",
            ".yarim-calc { width: calc((100% - 20px) / 2); min-width: 180px; background-color: #dcfce7; }",
            ".em-kutu { font-size: 20px; width: calc(5em + 40px); padding: calc(0.5em + 2px); background-color: #fef3c7; }",
            ".bolum { width: 400px; background-color: #f1f5f9; padding: 8px; }",
            ".yapiskan-ust { position: sticky; top: 14px; left: 8px; background-color: #e2e8f0; }",
            ".yapiskan-alt { position: sticky; bottom: 10px; background-color: #fee2e2; }",
        );
        let html = concat!(
            "<body>",
            "<div class=\"kapsayici\">",
            "  <div class=\"calc-kutu\">CalcAna</div>",
            "  <div class=\"yarim-calc\">YarimCalc</div>",
            "  <div class=\"em-kutu\">EmCalc</div>",
            "</div>",
            "<div class=\"bolum\">",
            "  <div class=\"yapiskan-ust\">YapiskanUstMetin</div>",
            "  <p>Birim satir 1</p><p>Birim satir 2</p><p>Birim satir 3</p>",
            "  <div class=\"yapiskan-alt\">YapiskanAltMetin</div>",
            "</div>",
            "</body>"
        );
        let dom = parse_html(html);
        let rules = parse_css(css);
        let boxes = compute_layout(&dom, &rules, 800);

        // .kapsayici content-box width: 500px, padding: 10px -> ic genislik 500px.
        // calc(100% - 80px) = 420, height = calc(20px * 2 + 12px) = 52
        let calc_bg = boxes
            .iter()
            .find(|b| b.bg_color.as_deref() == Some("#dbeafe"))
            .expect("calc-kutu bulunmali");
        assert_eq!(calc_bg.width, 420);
        assert_eq!(calc_bg.height, 52);

        // (500 - 20) / 2 = 240 >= min-width 180
        let yarim_bg = boxes
            .iter()
            .find(|b| b.bg_color.as_deref() == Some("#dcfce7"))
            .expect("yarim-calc bulunmali");
        assert_eq!(yarim_bg.width, 240);

        // font-size: 20px -> 5em + 40px = 140px; padding = 0.5em + 2px = 12px -> box-sizing content-box + 24 = 164px
        let em_bg = boxes
            .iter()
            .find(|b| b.bg_color.as_deref() == Some("#fef3c7"))
            .expect("em-kutu bulunmali");
        assert_eq!(em_bg.width, 164);

        // Sticky kutular ebeveyn .bolum sinirlarini (sticky_bounds) kalitsal olarak almali:
        let sticky_u_box = boxes
            .iter()
            .find(|b| b.bg_color.as_deref() == Some("#e2e8f0"))
            .expect("yapiskan-ust kutusu bulunmali");
        let sticky_u_txt = boxes
            .iter()
            .find(|b| b.text == "YapiskanUstMetin")
            .expect("YapiskanUstMetin bulunmali");
        assert_eq!(sticky_u_box.sticky_top, Some(14));
        assert_eq!(sticky_u_box.sticky_left, Some(8));
        assert_eq!(
            sticky_u_txt.sticky_top,
            Some(14 + (sticky_u_txt.y - sticky_u_box.y) as i32)
        );
        assert!(sticky_u_box.sticky_bounds.is_some());
        let (bx0, _by0, bx1, by1) = sticky_u_box.sticky_bounds.unwrap();
        assert!(bx1 > bx0 && by1 > sticky_u_box.y as i32 + sticky_u_box.height as i32);

        let sticky_a_box = boxes
            .iter()
            .find(|b| b.bg_color.as_deref() == Some("#fee2e2"))
            .expect("yapiskan-alt kutusu bulunmali");
        assert_eq!(sticky_a_box.sticky_top, None);
        assert_eq!(sticky_a_box.sticky_bottom, Some(10));
        assert!(sticky_a_box.sticky_bounds.is_some());
    }

    #[test]
    fn test_compiled_stylesheet_large_dom_and_rules_fast() {
        let mut css = String::from(":root { ");
        for i in 0..250 {
            css.push_str(&format!("--var-{i}: #123456; "));
        }
        css.push_str("--vurgulu-arka: #dbeafe; --vurgulu-yazi: #1e3a8a; }\n");
        for i in 0..1200 {
            css.push_str(&format!(
                ".kural-{i}, .kural-{i}:hover, .baska-{i} > span:not(.pasif)::before {{ color: var(--var-0); margin-top: 2px; }}\n"
            ));
        }
        css.push_str(
            ".wiki-kart > .satir .etiket:not(.gizli) { color: var(--vurgulu-yazi); background-color: var(--vurgulu-arka); padding: 6px; }\n",
        );

        let mut html = String::from("<body><div class=\"wiki-kart\">");
        for i in 0..500 {
            html.push_str(&format!(
                "<div class=\"satir kural-{}\"><span class=\"etiket\">Oge {i}</span><a href=\"/m/{i}\">Baglanti</a><small class=\"kural-{}\">Alt</small></div>",
                i % 200,
                i % 300
            ));
        }
        html.push_str("</div></body>");

        let start = std::time::Instant::now();
        let dom = parse_html(&html);
        let rules = parse_css(&css);
        let boxes = compute_layout(&dom, &rules, 1280);
        let elapsed = start.elapsed();

        let matched = boxes
            .iter()
            .find(|b| b.text == "Oge 0")
            .expect("Hedef etiket kutusu uretilmeli");
        assert_eq!(matched.color, "#1e3a8a");
        assert_eq!(matched.bg_color.as_deref(), Some("#dbeafe"));
        assert!(
            elapsed.as_secs_f32() < 3.0,
            "Buyuk DOM/CSS yerlesimi beklenenden yavas: {elapsed:?}"
        );
    }

    #[test]
    fn test_v049_transform_object_fit_progress_ve_details() {
        let html = r#"
            <body>
                <div style="position:relative; left:80px; width:100px; height:40px; background:#fff; transform: translate(20px, 10px) scale(2, 1.5);">Kutu</div>
                <img src="a.png" style="width:120px; height:80px; object-fit: cover;" />
                <img src="b.png" style="object-fit: contain;" />
                <progress value="65" max="100"></progress>
                <details><summary>Baslik</summary><p>Gizli Govde</p></details>
                <details open><summary>Acik Baslik</summary><p>Gorunur Govde</p></details>
            </body>
        "#;
        let dom = parse_html(html);
        let rules = parse_css("");
        let boxes = compute_layout(&dom, &rules, 900);

        let moved_div = boxes
            .iter()
            .find(|b| b.tag == "div" && b.width == 200)
            .unwrap();
        assert_eq!(moved_div.x, 66);
        assert_eq!(moved_div.height, 60);
        let moved_txt = boxes.iter().find(|b| b.text == "Kutu").unwrap();
        assert!(moved_txt.x >= moved_div.x);

        let imgs: Vec<&LayoutBox> = boxes.iter().filter(|b| b.tag == "img").collect();
        assert_eq!(imgs.len(), 2);
        assert_eq!(imgs[0].width, 120);
        assert_eq!(imgs[0].height, 80);
        assert_eq!(imgs[0].object_fit, 2);
        assert_eq!(imgs[1].object_fit, 1);

        let prog = boxes.iter().find(|b| b.tag == "progress").unwrap();
        assert_eq!(prog.progress_pct, Some(65));
        assert_eq!(prog.text, "65%");

        let summaries: Vec<&LayoutBox> = boxes
            .iter()
            .filter(|b| b.tag == "details_summary")
            .collect();
        assert_eq!(summaries.len(), 2);
        assert!(summaries[0].text.contains("Baslik"));
        assert!(boxes.iter().all(|b| b.text != "Gizli Govde"));
        assert!(boxes.iter().any(|b| b.text == "Gorunur Govde"));
    }

    #[test]
    fn test_v050_metin_olcumu_flex_cakismasiz_ve_clip_rect() {
        assert!(
            measure_text_px("MMMM", 14, None, 400, false)
                > measure_text_px("iiii", 14, None, 400, false) * 2
        );
        assert!(
            measure_text_px("Oturum", 13, None, 700, false)
                > measure_text_px("Oturum", 13, None, 400, false)
        );

        let css = concat!(
            ".row { display: flex; flex-wrap: wrap; gap: 6px; width: 420px; }",
            ".pill { white-space: nowrap; font-weight: 600; font-size: 13px; padding: 6px 10px; border: 1px solid #cbd5e1; }",
            ".kirp { overflow: hidden; max-height: 44px; width: 220px; }"
        );
        let html = concat!(
            "<body>",
            "<nav class=\"row\">",
            "<a class=\"pill\" href=\"a\">Indirilenler (Ctrl+J)</a>",
            "<a class=\"pill\" href=\"b\">Ayarlar</a>",
            "<a class=\"pill\" href=\"c\">Oturum (POST/Cookie)</a>",
            "<a class=\"pill\" href=\"d\">Not Formu</a>",
            "</nav>",
            "<div class=\"kirp\"><p>Satir 1</p><p>Satir 2</p><p>Satir 3</p></div>",
            "</body>"
        );
        let dom = parse_html(html);
        let rules = parse_css(css);
        let boxes = compute_layout(&dom, &rules, 800);

        let pills: Vec<&LayoutBox> = boxes.iter().filter(|b| b.tag == "a").collect();
        assert_eq!(pills.len(), 4);
        for pair in pills.windows(2) {
            if pair[0].y == pair[1].y {
                assert!(
                    pair[0].x + pair[0].width <= pair[1].x,
                    "Ayni satirdaki pill butonlar cakismamali: {:?} vs {:?}",
                    (pair[0].text.as_str(), pair[0].x, pair[0].width),
                    (pair[1].text.as_str(), pair[1].x, pair[1].width)
                );
            }
        }

        let s1 = boxes.iter().find(|b| b.text == "Satir 1").unwrap();
        assert!(s1.clip_rect.is_some());
    }

    #[test]
    fn test_v050_rotate_background_image_ve_fieldset_legend() {
        let css = concat!(
            ".card { width: 260px; background: url('/bg/hero.png') center / cover no-repeat; transform: rotate(45deg); padding: 14px; }",
            ".contain-box { background-image: url(\"https://cdn.example/a.jpg\"); background-size: contain; height: 90px; }"
        );
        let html = concat!(
            "<body>",
            "<div class=\"card\"><p>Arka plan uzeri</p></div>",
            "<div class=\"contain-box\"><p>Contain Kutu</p></div>",
            "<fieldset><legend>Hesap Bilgileri</legend><p>Alan Icerigi</p></fieldset>",
            "</body>"
        );
        let dom = parse_html(html);
        let rules = parse_css(css);
        let boxes = compute_layout(&dom, &rules, 800);

        let card_bg = boxes
            .iter()
            .find(|b| b.tag == "div" && b.image_src.as_deref() == Some("/bg/hero.png"))
            .unwrap();
        assert_eq!(card_bg.object_fit, 2);
        assert_eq!(card_bg.rotate_mdeg, 45_000);
        assert!(card_bg.bg_color.is_none());

        let contain_box = boxes
            .iter()
            .find(|b| b.image_src.as_deref() == Some("https://cdn.example/a.jpg"))
            .unwrap();
        assert_eq!(contain_box.object_fit, 1);

        let fs = boxes.iter().find(|b| b.tag == "fieldset").unwrap();
        let leg = boxes.iter().find(|b| b.tag == "legend").unwrap();
        assert_eq!(leg.text, "Hesap Bilgileri");
        assert!(leg.border_sides == 0 || fs.border_sides == 15);
        assert_eq!(fs.border_sides, 15);
        assert!(leg.y < fs.y, "legend y={:?} should notch above fieldset y={:?}", leg.y, fs.y);
    }

    #[test]
    fn test_v051_data_uri_svg_text_transform_letter_spacing_ve_yuzde_konum() {
        let svg_xml = "<svg viewBox=\"0 0 24 24\"><circle cx=\"12\" cy=\"12\" r=\"9\" fill=\"#2563eb\"/></svg>";
        let b64_uri = "data:image/svg+xml;base64,PHN2ZyB2aWV3Qm94PSIwIDAgMjQgMjQiPjxjaXJjbGUgY3g9IjEyIiBjeT0iMTIiIHI9IjkiIGZpbGw9IiMyNTYzZWIiLz48L3N2Zz4=";
        let (_, _, spec_b64) = svg_data_uri_to_spec(b64_uri, Some(32), Some(32)).unwrap();
        assert!(spec_b64.starts_with("svg://w=32&h=32&vb=0,0,24,24|C:12^12^9^#2563eb"));

        let pct_uri = "data:image/svg+xml,%3Csvg%20viewBox%3D%220%200%2020%2020%22%3E%3Crect%20x%3D%222%22%20y%3D%222%22%20width%3D%2216%22%20height%3D%2216%22%20fill%3D%22#ef4444%22/%3E%3C/svg%3E";
        let (_, _, spec_pct) = svg_data_uri_to_spec(pct_uri, Some(20), Some(20)).unwrap();
        assert!(spec_pct.contains("R:2^2^16^16"));
        assert!(svg_xml.contains("24"));

        let css = concat!(
            ".up { text-transform: uppercase; letter-spacing: 3px; }",
            ".cap { text-transform: capitalize; }",
            ".box { position: relative; width: 400px; height: 200px; }",
            ".pin { position: absolute; left: 50%; top: 50%; width: 60px; height: 20px; }",
            ".bgsvg { width: 80px; height: 40px; background-image: url(\"data:image/svg+xml,%3Csvg%20viewBox%3D'0%200%2020%2020'%3E%3Ccircle%20cx%3D'10'%20cy%3D'10'%20r%3D'8'%20fill%3D'%2316a34a'/%3E%3C/svg%3E\"); }"
        );
        let html = concat!(
            "<body>",
            "<p class=\"up\">merhaba anka</p>",
            "<p class=\"cap\">telek web motoru</p>",
            "<div class=\"box\"><div class=\"pin\">Orta</div></div>",
            "<div class=\"bgsvg\"><p>Ikon</p></div>",
            "</body>"
        );
        let dom = parse_html(html);
        let rules = parse_css(css);
        let boxes = compute_layout(&dom, &rules, 800);

        let up_box = boxes.iter().find(|b| b.text == "MERHABA ANKA").unwrap();
        assert_eq!(up_box.letter_spacing, 3);
        assert!(boxes.iter().any(|b| b.text == "Telek Web Motoru"));

        let pin = boxes.iter().find(|b| b.text == "Orta").unwrap();
        assert!(
            pin.x >= 200 && pin.x <= 240,
            "left: 50% in 400px box should place pin near x=200+, got x={}",
            pin.x
        );
        assert!(
            boxes
                .iter()
                .any(|b| b.image_src.as_deref().is_some_and(|s| s.starts_with("data:image/svg+xml")))
        );
    }

    #[test]
    fn test_v052_pseudo_ellipsis_autofit_grid_ve_aspect_ratio() {
        let css = concat!(
            ".etiket::before { content: \"[ON]\"; color: #2563eb; }",
            ".etiket::after { content: \"!\"; color: #16a34a; }",
            ".kisalt { width: 140px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }",
            ".izgara { display: grid; grid-template-columns: repeat(auto-fit, minmax(180px, 1fr)); gap: 10px; width: 600px; }",
            ".oran { width: 200px; aspect-ratio: 2 / 1; background-color: #f8fafc; border: 1px solid #cbd5e1; }"
        );
        let html = concat!(
            "<body>",
            "<p class=\"etiket\">Anka</p>",
            "<p class=\"kisalt\">Bu cok uzun bir baslik metnidir ve sigmaz</p>",
            "<div class=\"izgara\"><div>K1</div><div>K2</div><div>K3</div><div>K4</div></div>",
            "<img src=\"/video.png\" style=\"width: 320px; aspect-ratio: 16 / 9;\" />",
            "<div class=\"oran\"><p>Oran</p></div>",
            "</body>"
        );
        let dom = parse_html(html);
        let rules = parse_css(css);
        let boxes = compute_layout(&dom, &rules, 720);

        let pos_before = boxes.iter().position(|b| b.text == "[ON]").expect("::before kutusu olmali");
        let pos_main = boxes.iter().position(|b| b.text == "Anka").expect("Anka metni olmali");
        let pos_after = boxes.iter().position(|b| b.text == "!").expect("::after kutusu olmali");
        assert!(pos_before < pos_main && pos_main < pos_after);
        assert_eq!(boxes[pos_before].color, "#2563eb");
        assert_eq!(boxes[pos_after].color, "#16a34a");

        let ell = boxes
            .iter()
            .find(|b| b.text.ends_with("..."))
            .expect("text-overflow: ellipsis metni kisaltmali");
        assert!(ell.width <= 140);
        assert!(ell.text.len() < "Bu cok uzun bir baslik metnidir ve sigmaz".len());

        let k1 = boxes.iter().find(|b| b.text == "K1").unwrap();
        let k2 = boxes.iter().find(|b| b.text == "K2").unwrap();
        let k3 = boxes.iter().find(|b| b.text == "K3").unwrap();
        let k4 = boxes.iter().find(|b| b.text == "K4").unwrap();
        assert_eq!(k1.y, k2.y);
        assert_eq!(k2.y, k3.y);
        assert!(k1.x < k2.x && k2.x < k3.x);
        assert!(k4.y > k1.y, "4. kart alt satira inmeli (auto-fit 3 sutun)");

        let vid = boxes.iter().find(|b| b.tag == "img").unwrap();
        assert_eq!(vid.width, 320);
        assert_eq!(vid.height, 180);

        let oran_box = boxes
            .iter()
            .find(|b| b.tag == "div" && b.bg_color.as_deref() == Some("#f8fafc") && b.width == 200)
            .expect(".oran kutusu olmali");
        assert!(oran_box.height >= 100);
    }

    #[test]
    fn test_v053_clamp_grid_rows_word_break_ve_clip_radius() {
        let css = concat!(
            ".clamp-dar { width: clamp(120px, 20%, 300px); font-size: clamp(12px, 2vw, 22px); }",
            ".clamp-genis { width: clamp(120px, 50%, 300px); }",
            ".satirli-izgara { display: grid; grid-template-columns: 1fr 1fr; grid-template-rows: 90px 1fr; height: 260px; gap: 10px; width: 400px; }",
            ".hucre-a { background-color: #dbeafe; }",
            ".hucre-b { background-color: #dcfce7; }",
            ".kirilgan { width: 120px; overflow-wrap: break-word; }",
            ".yuvarlak { width: 200px; height: 60px; border-radius: 14px; overflow: hidden; }",
            ".tasan { height: 120px; background-color: #fee2e2; }"
        );
        let html = concat!(
            "<body>",
            "<div class=\"clamp-dar\"><p>DarClamp</p></div>",
            "<div class=\"clamp-genis\"><p>GenisClamp</p></div>",
            "<div class=\"satirli-izgara\">",
            "<div class=\"hucre-a\"><p>R1</p></div>",
            "<div><p>R1b</p></div>",
            "<div class=\"hucre-b\"><p>R2</p></div>",
            "<div><p>R2b</p></div>",
            "</div>",
            "<p class=\"kirilgan\">CokUzunBolunemezBirKelime</p>",
            "<div class=\"yuvarlak\"><div class=\"tasan\"><p>KlipIci</p></div></div>",
            "</body>"
        );
        let dom = parse_html(html);
        let rules = parse_css(css);
        // avail_width = 800 - 32 = 768 -> %20=153 -> clamp 153; %50=384 -> clamp 300!
        let boxes = compute_layout(&dom, &rules, 800);

        let dar = boxes.iter().find(|b| b.text == "DarClamp").unwrap();
        assert!(dar.font_size >= 15 && dar.font_size <= 22);
        let dar_div = SizeSpec::parse_with_ctx("clamp(120px, 20%, 300px)", 16, 800).unwrap();
        assert_eq!(dar_div.resolve(500), 120);
        assert_eq!(dar_div.resolve(800), 160);
        assert_eq!(dar_div.resolve(2000), 300);

        let r1 = boxes
            .iter()
            .find(|b| b.tag == "div" && b.bg_color.as_deref() == Some("#dbeafe"))
            .expect(".hucre-a kutusu olmali");
        let r2 = boxes
            .iter()
            .find(|b| b.tag == "div" && b.bg_color.as_deref() == Some("#dcfce7"))
            .expect(".hucre-b kutusu olmali");
        assert!(r1.height >= 90, "ilk satir min 90px olmali: {}", r1.height);
        assert!(
            r2.height >= 150,
            "ikinci satir 1fr ile ~160px esnemeli: {}",
            r2.height
        );

        let broken_lines: Vec<&LayoutBox> = boxes
            .iter()
            .filter(|b| b.tag == "p" && b.width == 120)
            .collect();
        assert!(
            broken_lines.len() >= 2,
            "overflow-wrap: break-word 120px kutuda uzun kelimeyi bolmeli: {broken_lines:?}"
        );
        let joined: String = broken_lines.iter().map(|b| b.text.as_str()).collect();
        assert_eq!(joined, "CokUzunBolunemezBirKelime");

        let clip_child = boxes
            .iter()
            .find(|b| b.text == "KlipIci")
            .expect("yuvarlak overflow: hidden cocugu olmali");
        assert!(clip_child.clip_rect.is_some());
        assert_eq!(clip_child.clip_radius, 14);
    }

    #[test]
    fn test_v054_border_radius_yuzde_seciciler_ve_tablo_sticky_orta() {
        let css = concat!(
            ".avatar { width: 60px; height: 60px; border-radius: 50%; background-color: #2563eb; }",
            ".hap { width: 120px; height: 32px; border-radius: 50%; background-color: #0f172a; }",
            ".wrap h2 + p { color: #b91c1c; }",
            ".wrap p:nth-of-type(2) { color: #15803d; }",
            ".wrap h2 ~ span { background-color: #fef3c7; }",
            "thead { position: sticky; top: 8px; }"
        );
        let html = concat!(
            "<body>",
            "<div class=\"avatar\"></div>",
            "<div class=\"hap\"></div>",
            "<img src=\"/p.png\" width=\"48\" height=\"48\" style=\"border-radius: 50%;\">",
            "<div class=\"wrap\">",
            "<h2>Baslik</h2>",
            "<p>IlkParagraf</p>",
            "<span>BirinciSpan</span>",
            "<p>IkinciParagraf</p>",
            "<span>IkinciSpan</span>",
            "</div>",
            "<table border=\"1\">",
            "<thead><tr><th>Sutun</th></tr></thead>",
            "<tbody>",
            "<tr><td style=\"height: 84px; vertical-align: middle;\">OrtaYazi</td></tr>",
            "<tr><td>AltSatir</td></tr>",
            "</tbody>",
            "</table>",
            "</body>"
        );
        let dom = parse_html(html);
        let rules = parse_css(css);
        let boxes = compute_layout(&dom, &rules, 800);

        let av = boxes
            .iter()
            .find(|b| b.tag == "div" && b.bg_color.as_deref() == Some("#2563eb"))
            .unwrap();
        assert_eq!(av.width, 60);
        assert_eq!(av.height, 60);
        assert_eq!(av.border_radius, 30);

        let hap = boxes
            .iter()
            .find(|b| b.tag == "div" && b.bg_color.as_deref() == Some("#0f172a"))
            .unwrap();
        assert_eq!(hap.width, 120);
        assert_eq!(hap.height, 32);
        assert_eq!(hap.border_radius, 16);

        let img = boxes.iter().find(|b| b.tag == "img").unwrap();
        assert_eq!(img.border_radius, 24);

        let ilk_p = boxes.iter().find(|b| b.text == "IlkParagraf").unwrap();
        assert_eq!(ilk_p.color, "#b91c1c");
        let iki_p = boxes.iter().find(|b| b.text == "IkinciParagraf").unwrap();
        assert_eq!(iki_p.color, "#15803d");
        let s1 = boxes.iter().find(|b| b.text == "BirinciSpan").unwrap();
        let s2 = boxes.iter().find(|b| b.text == "IkinciSpan").unwrap();
        assert_eq!(s1.bg_color.as_deref(), Some("#fef3c7"));
        assert_eq!(s2.bg_color.as_deref(), Some("#fef3c7"));

        let th_box = boxes
            .iter()
            .find(|b| b.tag == "th" && b.text.is_empty())
            .unwrap();
        let th_txt = boxes.iter().find(|b| b.text == "Sutun").unwrap();
        assert_eq!(th_box.sticky_top, Some(8));
        assert!(th_txt.sticky_top.unwrap_or(0) > 8);
        assert!(th_box.sticky_bounds.is_some());
        assert!(th_box.z_index >= 2);

        let orta_txt = boxes.iter().find(|b| b.text == "OrtaYazi").unwrap();
        let orta_frame = boxes
            .iter()
            .find(|b| b.tag == "td" && b.text.is_empty() && b.height >= 84)
            .unwrap();
        // Orta hizali metin ust kenardan belirgin bicimde asagi kaymali (> +18px):
        assert!(
            orta_txt.y >= orta_frame.y + 18,
            "orta_txt.y={} frame.y={} frame.h={}",
            orta_txt.y,
            orta_frame.y,
            orta_frame.height
        );
    }

    #[test]
    fn test_v055_list_style_pseudo_classes_ve_box_shadow() {
        let css = concat!(
            "ul.nav { list-style: none; }",
            "ol.adimlar { list-style-type: decimal; }",
            "ul.kare li { list-style-type: square; }",
            "input:checked + label { color: #16a34a; }",
            "input:checked ~ .panel { background-color: #dbeafe; }",
            "button:disabled { color: #94a3b8; }",
            "button:enabled { color: #1d4ed8; }",
            ".rozet:empty { background-color: #ef4444; width: 20px; height: 20px; }",
            ".golgeli { background-color: #ffffff; box-shadow: 2px 6px 14px rgba(37, 99, 235, 0.25); }"
        );
        let html = concat!(
            "<html><body>",
            "<ul class=\"nav\"><li>AnaSayfa</li><li>Hakkimizda</li></ul>",
            "<ol><li>Birinci</li><li>Ikinci</li></ol>",
            "<ul class=\"kare\"><li>KareOge</li></ul>",
            "<form>",
            "<input type=\"checkbox\" name=\"k\" value=\"1\" checked>",
            "<label>SeciliEtiket</label>",
            "<div class=\"panel\"><p>AcilanPanel</p></div>",
            "<button type=\"button\" disabled>PasifButon</button>",
            "<button type=\"button\">EtkinButon</button>",
            "</form>",
            "<div class=\"rozet\"></div>",
            "<div class=\"golgeli\"><p>GolgeliKart</p></div>",
            "</body></html>"
        );
        let dom = anka_html::parse_html(html);
        let rules = anka_css::parse_css(css);
        let boxes = compute_layout(&dom, &rules, 800);

        // 1. list-style: none madde imi koymaz; <ol> numaralandirir; square kare koyar:
        assert!(boxes.iter().any(|b| b.text == "AnaSayfa"));
        assert!(!boxes.iter().any(|b| b.text.contains("• AnaSayfa")));
        assert!(boxes.iter().any(|b| b.text == "1. Birinci"));
        assert!(boxes.iter().any(|b| b.text == "2. Ikinci"));
        assert!(boxes.iter().any(|b| b.text == "▪ KareOge"));

        // 2. :checked +/~, :disabled, :enabled, :empty:
        let secili = boxes.iter().find(|b| b.text == "SeciliEtiket").unwrap();
        assert_eq!(secili.color, "#16a34a");
        assert!(
            boxes
                .iter()
                .any(|b| b.tag == "div" && b.bg_color.as_deref() == Some("#dbeafe"))
        );
        let pasif = boxes.iter().find(|b| b.text == "PasifButon").unwrap();
        assert_eq!(pasif.color, "#94a3b8");
        let etkin = boxes.iter().find(|b| b.text == "EtkinButon").unwrap();
        assert_eq!(etkin.color, "#1d4ed8");
        assert!(
            boxes
                .iter()
                .any(|b| b.tag == "div" && b.bg_color.as_deref() == Some("#ef4444"))
        );

        // 3. box-shadow ofset, blur ve alpha cozulmesi:
        let golgeli = boxes
            .iter()
            .find(|b| b.tag == "div" && b.has_shadow && b.shadow_blur == 14)
            .expect("box-shadow blur=14 bulunmali");
        assert_eq!(golgeli.shadow_dx, 2);
        assert_eq!(golgeli.shadow_dy, 6);
        assert!(golgeli.shadow_alpha >= 60);
        assert!(golgeli.shadow_color.is_some());
    }

    #[test]
    fn test_v060_canvas_layout_kutusu() {
        let html = r#"
            <div>
                <canvas id="c1" width="320" height="90" data-anka-canvas="cv_1" style="display:block; border: 1px solid #334155;"></canvas>
                <canvas id="c2"></canvas>
            </div>
        "#;
        let dom = anka_html::parse_html(html);
        let rules = anka_css::parse_css("");
        let boxes = compute_layout(&dom, &rules, 800);
        let c1 = boxes
            .iter()
            .find(|b| b.tag == "canvas" && b.image_src.as_deref() == Some("canvas://cv_1"))
            .expect("canvas://cv_1 kutusu uretilmeli");
        assert_eq!(c1.width, 320);
        assert_eq!(c1.height, 90);
        assert_eq!(c1.border_color.as_deref(), Some("#334155"));

        let c2 = boxes
            .iter()
            .find(|b| b.tag == "canvas" && b.image_src.is_none())
            .expect("varsayilan canvas kutusu uretilmeli");
        assert_eq!(c2.width, 300);
        assert_eq!(c2.height, 150);
    }

    #[test]
    fn test_v070_has_selection_rowspan_subgrid_border_box_ve_keyframes() {
        // 1. :has(...), ::selection ve tablo rowspan + colspan:
        let css = r#"
            ::selection { background-color: #fde047; color: #0f172a; }
            .kart { background-color: #ffffff; padding: 8px; }
            .kart:has(> .rozet) { background-color: #fef3c7; }
            .kart:has(.uyari) p { color: #b91c1c; }
            h2:has(+ p) { color: #1d4ed8; }
            .ozel::selection { background-color: #38bdf8; }
            .altgrid { display: grid; grid-template-columns: 1fr 1fr; padding: 12px; box-sizing: border-box; gap: 8px; }
            .nabiz { animation: nabiz 1000ms infinite; background-color: #000000; }
            @keyframes nabiz {
                from { opacity: 0.2; background-color: #000000; }
                to { opacity: 1.0; background-color: #ffffff; }
            }
        "#;
        let html = r#"
            <html><body>
                <div class="kart"><span class="rozet">Yeni</span><p class="uyari">UyariMetin</p></div>
                <div class="kart"><p>NormalMetin</p></div>
                <h2>Baslik</h2><p class="ozel">Secilebilir</p>
                <div class="altgrid"><div>Sol</div><div>Sag</div></div>
                <table border="1">
                    <tr><td rowspan="2" valign="middle">SoldakiIkiSatir</td><td>UstSag</td></tr>
                    <tr><td>AltSag</td></tr>
                </table>
                <div class="nabiz">Animasyon</div>
            </body></html>
        "#;
        let dom = anka_html::parse_html(html);
        let parsed = anka_css::parse_stylesheet(css);
        let mut boxes = compute_layout(&dom, &parsed.rules, 800);

        // :has(> .rozet) ve :has(.uyari) p:
        assert!(boxes.iter().any(|b| b.bg_color.as_deref() == Some("#fef3c7")));
        let uyari_p = boxes.iter().find(|b| b.text == "UyariMetin").unwrap();
        assert_eq!(uyari_p.color, "#b91c1c");
        let normal_p = boxes.iter().find(|b| b.text == "NormalMetin").unwrap();
        assert_ne!(normal_p.color, "#b91c1c");
        let h2_b = boxes.iter().find(|b| b.text == "Baslik").unwrap();
        assert_eq!(h2_b.color, "#1d4ed8");

        // ::selection kalitimi ve ozel kural:
        let sec = boxes.iter().find(|b| b.text == "Secilebilir").unwrap();
        assert_eq!(sec.selection_bg.as_deref(), Some("#38bdf8"));
        assert_eq!(sec.selection_color.as_deref(), Some("#0f172a"));

        // Şeffaf altgrid padding iceride kalmali (Sol x >= 16 + 12 = 28):
        let sol = boxes.iter().find(|b| b.text == "Sol").unwrap();
        assert!(sol.x >= 28, "Altgrid sol icerik padding kadar iceride olmali: x={}", sol.x);

        // Tablo rowspan=2 hucresi iki satiri kapsamali ve AltSag ustune binmemeli:
        let rowspan_box = boxes.iter().find(|b| b.text == "SoldakiIkiSatir").unwrap();
        let ust_sag = boxes.iter().find(|b| b.text == "UstSag").unwrap();
        let alt_sag = boxes.iter().find(|b| b.text == "AltSag").unwrap();
        assert!(
            alt_sag.x >= rowspan_box.x + rowspan_box.width,
            "rowspan=2 ikinci satirdaki AltSag'i saga kaydirmali: rowspan=({}..{}), alt_sag.x={}",
            rowspan_box.x,
            rowspan_box.x + rowspan_box.width,
            alt_sag.x
        );
        assert!(alt_sag.y > ust_sag.y);
        let span_frame = boxes
            .iter()
            .find(|b| b.tag == "td" && b.bg_color.is_none() && b.border_color.is_some() && b.x < ust_sag.x)
            .unwrap();
        assert!(span_frame.height >= 56, "rowspan=2 cercevesi iki satir yuksekliginde olmali: {}", span_frame.height);

        // @keyframes interpolasyonu:
        apply_keyframes_at_time(&mut boxes, &parsed.keyframes, 500);
        let anim_box = boxes.iter().find(|b| b.text == "Animasyon").unwrap();
        assert!((58..=62).contains(&anim_box.opacity_pct), "opacity=%60 olmali: {}", anim_box.opacity_pct);
    }

    #[test]
    fn test_v070_audio_video_kontrol_kutulari() {
        let html = r#"
            <html><body>
                <audio id="ses1" controls src="http://anka.local/bip.wav" data-anka-media-dur="10000" data-anka-media-cur="2500"></audio>
                <video id="vid1" controls width="320" height="180" poster="http://anka.local/kapak.bmp">
                    <source src="http://anka.local/clip.mp4">
                </video>
                <audio id="gizli" src="http://anka.local/arka.wav"></audio>
            </body></html>
        "#;
        let dom = anka_html::parse_html(html);
        let rules = anka_css::parse_css("");
        let boxes = compute_layout(&dom, &rules, 800);

        let au = boxes.iter().find(|b| b.tag == "audio").expect("audio controls kutusu");
        assert_eq!(au.media_kind, 1);
        assert_eq!(au.progress_pct, Some(25));
        assert!(au.text.contains("0:02 / 0:10"));
        assert_eq!(au.media_src.as_deref(), Some("http://anka.local/bip.wav"));

        let vd = boxes.iter().find(|b| b.tag == "video").expect("video controls kutusu");
        assert_eq!(vd.media_kind, 2);
        assert_eq!(vd.width, 320);
        assert_eq!(vd.height, 180);
        assert_eq!(vd.image_src.as_deref(), Some("http://anka.local/kapak.bmp"));
        assert_eq!(vd.media_src.as_deref(), Some("http://anka.local/clip.mp4"));

        // `controls` olmayan <audio> gorunur kutu uretmemeli:
        assert_eq!(boxes.iter().filter(|b| b.tag == "audio").count(), 1);
    }
}
