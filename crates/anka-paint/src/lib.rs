// Anka Browser - Çizim Listesi (Display List), RGB Renk Motoru ve Görsel Çözücü (İstasyon 6)
// Sıfır harici crate bağımlılığıyla BMP ve PPM (P6) görsellerini saf Rust ile,
// Linux üzerinde ise PNG / JPEG / GIF / WebP dosyalarını sistemdeki `gdk-pixbuf` ile çözer!

use anka_layout::LayoutBox;

/// Bilgisayar ekranındaki bir pikselin Kırmızı (R), Yeşil (G) ve Mavi (B) renk değerleri (0 - 255)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RgbColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl RgbColor {
    /// CSS renk adını (örn: "red", "navy", "orange"), Hex kodunu ("#ff5733", "#0f0")
    /// veya `rgb(...)` / `rgba(...)` fonksiyonunu (R, G, B) piksel değerine çevirir.
    /// Saydam (`transparent` veya `alpha == 0`) ise `None` döndüren `try_from_css` yardımcı metodunu kullanır.
    pub fn from_css_name(name: &str) -> Self {
        Self::try_from_css(name).unwrap_or(RgbColor { r: 0, g: 0, b: 0 })
    }

    /// CSS renk ifadesini çözer; `transparent`, `none`, `rgba(..., 0)` veya
    /// çözülemeyen karmaşık ifadeler (örn: `linear-gradient(...)`) için `None` döndürür.
    /// Böylece bilinmeyen arka plan değerleri yanlışlıkla simsiyah boyanmaz!
    pub fn try_from_css(name: &str) -> Option<Self> {
        Self::try_from_css_inner(name, 0)
    }

    fn try_from_css_inner(name: &str, depth: usize) -> Option<Self> {
        if depth > 4 {
            return None;
        }
        let mut temiz = name.trim().to_lowercase();
        if let Some(stripped) = temiz.strip_suffix("!important") {
            temiz = stripped.trim().to_string();
        }
        if temiz.is_empty()
            || matches!(
                temiz.as_str(),
                "transparent" | "none" | "inherit" | "initial" | "unset" | "currentcolor"
            )
        {
            return None;
        }

        // `var(--ozellik, yedek_renk)` ifadelerinden yedek (fallback) rengi çıkar
        if let Some(inner) = temiz.strip_prefix("var(").and_then(|s| s.strip_suffix(')'))
            && let Some((_, fallback)) = inner.split_once(',')
        {
            return Self::try_from_css_inner(fallback, depth + 1);
        }

        if let Some(tek_renk) = Self::parse_single_color(&temiz) {
            return Some(tek_renk);
        }

        // `background: url(/bg.png) no-repeat #f8f9fa` gibi çok parçalı shorthand ifadelerden rengi bul
        if temiz.contains(char::is_whitespace) && !temiz.starts_with("rgb") {
            for token in temiz.split_whitespace() {
                if let Some(c) = Self::parse_single_color(token) {
                    return Some(c);
                }
            }
        }

        None
    }

    fn parse_single_color(temiz: &str) -> Option<Self> {
        // 1. DURUM: `#hex` (6 haneli, 8 haneli veya 3 haneli)
        if let Some(hex) = temiz.strip_prefix('#') {
            if (hex.len() == 6 || hex.len() == 8)
                && let (Ok(r), Ok(g), Ok(b)) = (
                    u8::from_str_radix(&hex[0..2], 16),
                    u8::from_str_radix(&hex[2..4], 16),
                    u8::from_str_radix(&hex[4..6], 16),
                )
            {
                if hex.len() == 8 && &hex[6..8] == "00" {
                    return None;
                }
                return Some(RgbColor { r, g, b });
            }
            if hex.len() == 3
                && let (Ok(r), Ok(g), Ok(b)) = (
                    u8::from_str_radix(&hex[0..1], 16),
                    u8::from_str_radix(&hex[1..2], 16),
                    u8::from_str_radix(&hex[2..3], 16),
                )
            {
                return Some(RgbColor {
                    r: r * 17,
                    g: g * 17,
                    b: b * 17,
                });
            }
        }

        // 2. DURUM: `rgb(r, g, b)`, `rgba(r, g, b, a)` veya `rgb(r g b / a)`
        if let Some(inner) = temiz
            .strip_prefix("rgba(")
            .or_else(|| temiz.strip_prefix("rgb("))
            .and_then(|s| s.strip_suffix(')'))
        {
            let parts: Vec<&str> = inner
                .split([',', ' ', '/'])
                .filter(|p| !p.is_empty())
                .collect();
            if parts.len() >= 3
                && let (Ok(r), Ok(g), Ok(b)) = (
                    parts[0].trim().parse::<u8>(),
                    parts[1].trim().parse::<u8>(),
                    parts[2].trim().parse::<u8>(),
                )
            {
                if parts.len() >= 4 {
                    let alpha_str = parts[3].trim().trim_end_matches('%');
                    if let Ok(a) = alpha_str.parse::<f32>()
                        && a <= 0.0
                    {
                        return None;
                    }
                }
                return Some(RgbColor { r, g, b });
            }
        }

        // 3. DURUM: Standart CSS İngilizce renk adları (bilinmeyen ifade kesinlikle `None` döner!)
        let c = match temiz {
            "red" => RgbColor { r: 220, g: 38, b: 38 },
            "crimson" => RgbColor { r: 220, g: 20, b: 60 },
            "blue" => RgbColor { r: 37, g: 99, b: 235 },
            "navy" => RgbColor { r: 0, g: 0, b: 128 },
            "skyblue" => RgbColor { r: 135, g: 206, b: 235 },
            "green" => RgbColor { r: 22, g: 163, b: 74 },
            "lime" => RgbColor { r: 0, g: 255, b: 0 },
            "teal" => RgbColor { r: 0, g: 128, b: 128 },
            "olive" => RgbColor { r: 128, g: 128, b: 0 },
            "yellow" => RgbColor { r: 234, g: 179, b: 8 },
            "gold" => RgbColor { r: 255, g: 215, b: 0 },
            "orange" => RgbColor { r: 249, g: 115, b: 22 },
            "coral" => RgbColor { r: 255, g: 127, b: 80 },
            "purple" => RgbColor { r: 128, g: 0, b: 128 },
            "rebeccapurple" => RgbColor { r: 102, g: 51, b: 153 },
            "indigo" => RgbColor { r: 75, g: 0, b: 130 },
            "violet" => RgbColor { r: 238, g: 130, b: 238 },
            "pink" => RgbColor { r: 236, g: 72, b: 153 },
            "magenta" | "fuchsia" => RgbColor { r: 255, g: 0, b: 255 },
            "cyan" | "aqua" => RgbColor { r: 0, g: 255, b: 255 },
            "brown" => RgbColor { r: 165, g: 42, b: 42 },
            "maroon" => RgbColor { r: 128, g: 0, b: 0 },
            "beige" => RgbColor { r: 245, g: 245, b: 220 },
            "ivory" => RgbColor { r: 255, g: 255, b: 240 },
            "white" => RgbColor { r: 255, g: 255, b: 255 },
            "silver" => RgbColor { r: 192, g: 192, b: 192 },
            "lightgray" | "lightgrey" => RgbColor { r: 211, g: 211, b: 211 },
            "gray" | "grey" => RgbColor { r: 107, g: 114, b: 128 },
            "darkgray" | "darkgrey" => RgbColor { r: 64, g: 64, b: 64 },
            "slategray" | "slategrey" => RgbColor { r: 112, g: 128, b: 144 },
            "black" => RgbColor { r: 0, g: 0, b: 0 },
            _ => return None,
        };
        Some(c)
    }
}

/// Ekrana doğrudan çizilebilecek şekilde ham piksellerine (`R, G, B, A`) çözülmüş görsel paketi:
/// - `width`: Görselin piksel cinsinden genişliği
/// - `height`: Görselin piksel cinsinden yüksekliği
/// - `rgba`: Soldan sağa, yukarıdan aşağıya her piksel için 4 bayt (`[R, G, B, A]`)
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl DecodedImage {
    /// Verilen ham resim baytlarını (BMP, PPM P6 veya Linux'ta PNG/JPEG/GIF/WebP)
    /// otomatik tanıyarak piksellere (`DecodedImage`) dönüştürür.
    pub fn decode_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 4 {
            return None;
        }

        // 1. Önce kendi yazdığımız saf Rust BMP çözücüsünü dene (`"BM"` imzası)
        if bytes.starts_with(b"BM") {
            return Self::decode_bmp(bytes);
        }

        // 2. Saf Rust PPM (P6 ikili RGB) çözücüsünü dene (`"P6"` imzası)
        if bytes.starts_with(b"P6") {
            return Self::decode_ppm_p6(bytes);
        }

        // 3. Linux üzerinde PNG, JPEG, GIF, WebP gibi sıkıştırılmış formatları
        // sistemin yerleşik `libgdk_pixbuf-2.0.so` kütüphanesiyle çöz!
        #[cfg(target_os = "linux")]
        {
            linux_pixbuf::decode_with_gdk_pixbuf(bytes)
        }

        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }

    /// `data:image/svg+xml,...` veya `data:image/<png|jpeg|bmp|...>;base64,...` veri URI'sini doğrudan çözer.
    pub fn from_data_uri(uri: &str) -> Option<Self> {
        if let Some((_, _, spec)) = anka_layout::svg_data_uri_to_spec(uri, None, None) {
            return Self::from_svg_spec(&spec);
        }
        let (_, bytes) = anka_layout::decode_data_uri_payload(uri)?;
        Self::decode_bytes(&bytes)
    }

    /// Satır içi `<svg>` (`svg://w=..&h=..&vb=..|R:...;C:...;L:...`) şablonunu
    /// temel şekilleriyle (`rect`, `circle`, `line`) saf Rust ile RGBA piksellerine rasterleştirir.
    pub fn from_svg_spec(spec: &str) -> Option<Self> {
        let body = spec.strip_prefix("svg://")?;
        let (header, shapes_raw) = body.split_once('|').unwrap_or((body, ""));
        let mut w = 64u32;
        let mut h = 64u32;
        let mut vb = (0.0f32, 0.0f32, 64.0f32, 64.0f32);
        let mut has_vb = false;

        for kv in header.split('&') {
            if let Some(v) = kv.strip_prefix("w=") {
                w = v.parse::<u32>().ok().unwrap_or(64).clamp(4, 1024);
            } else if let Some(v) = kv.strip_prefix("h=") {
                h = v.parse::<u32>().ok().unwrap_or(64).clamp(4, 1024);
            } else if let Some(v) = kv.strip_prefix("vb=") {
                let nums: Vec<f32> = v.split(',').filter_map(|p| p.parse::<f32>().ok()).collect();
                if nums.len() == 4 {
                    vb = (nums[0], nums[1], nums[2].max(1.0), nums[3].max(1.0));
                    has_vb = true;
                }
            }
        }
        if !has_vb {
            vb = (0.0, 0.0, w as f32, h as f32);
        }

        let mut rgba = vec![0u8; (w * h * 4) as usize];
        let sx = w as f32 / vb.2;
        let sy = h as f32 / vb.3;
        let scale_min = sx.min(sy).max(0.01);

        let put_px = |buf: &mut [u8], px: i32, py: i32, c: RgbColor| {
            svg_put_px(buf, w, h, px, py, c);
        };

        for shape in shapes_raw.split(';').filter(|s| !s.is_empty()) {
            if let Some(rest) = shape.strip_prefix("R:") {
                let f: Vec<&str> = rest.split('^').collect();
                if f.len() >= 8 {
                    let rx_v = f[0].parse::<f32>().unwrap_or(0.0);
                    let ry_v = f[1].parse::<f32>().unwrap_or(0.0);
                    let rw_v = f[2].parse::<f32>().unwrap_or(0.0);
                    let rh_v = f[3].parse::<f32>().unwrap_or(0.0);
                    let rad_v = f[4].parse::<f32>().unwrap_or(0.0);
                    let fill_c = (!f[5].eq_ignore_ascii_case("none"))
                        .then(|| RgbColor::try_from_css(f[5]))
                        .flatten();
                    let stroke_c = (!f[6].eq_ignore_ascii_case("none"))
                        .then(|| RgbColor::try_from_css(f[6]))
                        .flatten();
                    let sw = f[7].parse::<f32>().unwrap_or(0.0) * scale_min;

                    let x0 = (rx_v - vb.0) * sx;
                    let y0 = (ry_v - vb.1) * sy;
                    let pw = rw_v * sx;
                    let ph = rh_v * sy;
                    let cr = (rad_v * scale_min).min(pw * 0.5).min(ph * 0.5).max(0.0);

                    let min_px = (x0.floor() as i32 - 2).max(0);
                    let max_px = ((x0 + pw).ceil() as i32 + 2).min(w as i32 - 1);
                    let min_py = (y0.floor() as i32 - 2).max(0);
                    let max_py = ((y0 + ph).ceil() as i32 + 2).min(h as i32 - 1);

                    for py in min_py..=max_py {
                        for px in min_px..=max_px {
                            let fx = px as f32 + 0.5;
                            let fy = py as f32 + 0.5;
                            let dx = (fx - (x0 + cr)).min(0.0).abs().max((fx - (x0 + pw - cr)).max(0.0));
                            let dy = (fy - (y0 + cr)).min(0.0).abs().max((fy - (y0 + ph - cr)).max(0.0));
                            let in_outer_box = fx >= x0 && fx <= x0 + pw && fy >= y0 && fy <= y0 + ph;
                            let inside = in_outer_box && (dx * dx + dy * dy <= cr * cr + 0.25);
                            if !inside {
                                continue;
                            }
                            let near_edge = fx - x0 < sw
                                || (x0 + pw) - fx < sw
                                || fy - y0 < sw
                                || (y0 + ph) - fy < sw
                                || (cr > 0.5 && (dx * dx + dy * dy).sqrt() > cr - sw);
                            if let Some(sc) = stroke_c
                                && sw > 0.0
                                && near_edge
                            {
                                put_px(&mut rgba, px, py, sc);
                            } else if let Some(fc) = fill_c {
                                put_px(&mut rgba, px, py, fc);
                            }
                        }
                    }
                }
            } else if let Some(rest) = shape.strip_prefix("C:") {
                let f: Vec<&str> = rest.split('^').collect();
                if f.len() >= 6 {
                    let cx = (f[0].parse::<f32>().unwrap_or(0.0) - vb.0) * sx;
                    let cy = (f[1].parse::<f32>().unwrap_or(0.0) - vb.1) * sy;
                    let r = f[2].parse::<f32>().unwrap_or(0.0) * scale_min;
                    let fill_c = (!f[3].eq_ignore_ascii_case("none"))
                        .then(|| RgbColor::try_from_css(f[3]))
                        .flatten();
                    let stroke_c = (!f[4].eq_ignore_ascii_case("none"))
                        .then(|| RgbColor::try_from_css(f[4]))
                        .flatten();
                    let sw = f[5].parse::<f32>().unwrap_or(0.0) * scale_min;

                    let min_px = ((cx - r).floor() as i32 - 2).max(0);
                    let max_px = ((cx + r).ceil() as i32 + 2).min(w as i32 - 1);
                    let min_py = ((cy - r).floor() as i32 - 2).max(0);
                    let max_py = ((cy + r).ceil() as i32 + 2).min(h as i32 - 1);
                    for py in min_py..=max_py {
                        for px in min_px..=max_px {
                            let d = ((px as f32 + 0.5 - cx).powi(2) + (py as f32 + 0.5 - cy).powi(2)).sqrt();
                            if d <= r + 0.25 {
                                if let Some(sc) = stroke_c
                                    && sw > 0.0
                                    && d >= (r - sw).max(0.0)
                                {
                                    put_px(&mut rgba, px, py, sc);
                                } else if let Some(fc) = fill_c {
                                    put_px(&mut rgba, px, py, fc);
                                }
                            }
                        }
                    }
                }
            } else if let Some(rest) = shape.strip_prefix("E:") {
                let f: Vec<&str> = rest.split('^').collect();
                if f.len() >= 7 {
                    let cx = (f[0].parse::<f32>().unwrap_or(0.0) - vb.0) * sx;
                    let cy = (f[1].parse::<f32>().unwrap_or(0.0) - vb.1) * sy;
                    let rx = (f[2].parse::<f32>().unwrap_or(10.0) * sx).max(0.5);
                    let ry = (f[3].parse::<f32>().unwrap_or(6.0) * sy).max(0.5);
                    let fill_c = (!f[4].eq_ignore_ascii_case("none"))
                        .then(|| RgbColor::try_from_css(f[4]))
                        .flatten();
                    let stroke_c = (!f[5].eq_ignore_ascii_case("none"))
                        .then(|| RgbColor::try_from_css(f[5]))
                        .flatten();
                    let sw = f[6].parse::<f32>().unwrap_or(0.0) * scale_min;

                    let min_px = ((cx - rx).floor() as i32 - 2).max(0);
                    let max_px = ((cx + rx).ceil() as i32 + 2).min(w as i32 - 1);
                    let min_py = ((cy - ry).floor() as i32 - 2).max(0);
                    let max_py = ((cy + ry).ceil() as i32 + 2).min(h as i32 - 1);
                    let irx = (rx - sw).max(0.01);
                    let iry = (ry - sw).max(0.01);
                    for py in min_py..=max_py {
                        for px in min_px..=max_px {
                            let dx = px as f32 + 0.5 - cx;
                            let dy = py as f32 + 0.5 - cy;
                            let outer = (dx * dx) / (rx * rx) + (dy * dy) / (ry * ry);
                            if outer <= 1.03 {
                                let inner = (dx * dx) / (irx * irx) + (dy * dy) / (iry * iry);
                                if let Some(sc) = stroke_c
                                    && sw > 0.0
                                    && inner >= 0.98
                                {
                                    put_px(&mut rgba, px, py, sc);
                                } else if let Some(fc) = fill_c {
                                    put_px(&mut rgba, px, py, fc);
                                }
                            }
                        }
                    }
                }
            } else if let Some(rest) = shape.strip_prefix("L:") {
                let f: Vec<&str> = rest.split('^').collect();
                if f.len() >= 6 {
                    let x1 = (f[0].parse::<f32>().unwrap_or(0.0) - vb.0) * sx;
                    let y1 = (f[1].parse::<f32>().unwrap_or(0.0) - vb.1) * sy;
                    let x2 = (f[2].parse::<f32>().unwrap_or(0.0) - vb.0) * sx;
                    let y2 = (f[3].parse::<f32>().unwrap_or(0.0) - vb.1) * sy;
                    let stroke_c = (!f[4].eq_ignore_ascii_case("none"))
                        .then(|| RgbColor::try_from_css(f[4]))
                        .flatten();
                    let sw = (f[5].parse::<f32>().unwrap_or(1.5) * scale_min).max(1.0);
                    let half = (sw * 0.5).max(0.75);
                    if let Some(sc) = stroke_c {
                        svg_stroke_segment(&mut rgba, w, h, x1, y1, x2, y2, half, sc);
                    }
                }
            } else if let Some(rest) = shape.strip_prefix("P:") {
                let f: Vec<&str> = rest.split('^').collect();
                if f.len() >= 4 {
                    let fill_c = (!f[1].eq_ignore_ascii_case("none"))
                        .then(|| RgbColor::try_from_css(f[1]))
                        .flatten();
                    let stroke_c = (!f[2].eq_ignore_ascii_case("none"))
                        .then(|| RgbColor::try_from_css(f[2]))
                        .flatten();
                    let sw = f[3].parse::<f32>().unwrap_or(1.5) * scale_min;
                    let subpaths = flatten_svg_path(f[0], vb, sx, sy);

                    if let Some(fc) = fill_c {
                        let (mut min_x, mut min_y, mut max_x, mut max_y) = (w as f32, h as f32, 0.0f32, 0.0f32);
                        let mut any_poly = false;
                        for (pts, _) in &subpaths {
                            if pts.len() >= 3 {
                                any_poly = true;
                                for &(px, py) in pts {
                                    min_x = min_x.min(px);
                                    min_y = min_y.min(py);
                                    max_x = max_x.max(px);
                                    max_y = max_y.max(py);
                                }
                            }
                        }
                        if any_poly {
                            let x0 = (min_x.floor() as i32).max(0);
                            let y0 = (min_y.floor() as i32).max(0);
                            let x1 = (max_x.ceil() as i32).min(w as i32 - 1);
                            let y1 = (max_y.ceil() as i32).min(h as i32 - 1);
                            for py in y0..=y1 {
                                let fy = py as f32 + 0.5;
                                for px in x0..=x1 {
                                    let fx = px as f32 + 0.5;
                                    let mut inside = false;
                                    for (pts, _) in &subpaths {
                                        let n = pts.len();
                                        if n < 3 {
                                            continue;
                                        }
                                        let mut j = n - 1;
                                        for i in 0..n {
                                            let (xi, yi) = pts[i];
                                            let (xj, yj) = pts[j];
                                            if ((yi > fy) != (yj > fy))
                                                && (fx < (xj - xi) * (fy - yi) / (yj - yi) + xi)
                                            {
                                                inside = !inside;
                                            }
                                            j = i;
                                        }
                                    }
                                    if inside {
                                        put_px(&mut rgba, px, py, fc);
                                    }
                                }
                            }
                        }
                    }

                    if let Some(sc) = stroke_c
                        && sw > 0.0
                    {
                        let half = (sw * 0.5).max(0.75);
                        for (pts, closed) in &subpaths {
                            for win in pts.windows(2) {
                                svg_stroke_segment(
                                    &mut rgba, w, h, win[0].0, win[0].1, win[1].0, win[1].1,
                                    half, sc,
                                );
                            }
                            if *closed && pts.len() >= 2 {
                                let last = pts[pts.len() - 1];
                                let first = pts[0];
                                svg_stroke_segment(
                                    &mut rgba, w, h, last.0, last.1, first.0, first.1, half, sc,
                                );
                            }
                        }
                    }
                }
            }
        }

        Some(DecodedImage {
            width: w,
            height: h,
            rgba,
        })
    }

    /// SIFIR BAĞIMLILIKLI SAF RUST BMP ÇÖZÜCÜSÜ (24-bit ve 32-bit sıkıştırılmamış BMP):
    /// Bir BMP dosyasının bayt yapısını adım adım okuyarak RGBA piksellerine çevirir:
    /// - 0..2: `"BM"` dosya imzası
    /// - 10..14: Piksel verisinin başladığı bayt konumu (`pixel_offset`)
    /// - 18..22: Genişlik (`width`), 22..26: Yükseklik (`height`, pozitifse alttan üste sıralıdır!)
    /// - 28..30: Piksel başına bit sayısı (`24` = BGR, `32` = BGRA)
    pub fn decode_bmp(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 54 || &bytes[0..2] != b"BM" {
            return None;
        }

        let pixel_offset = u32::from_le_bytes(bytes[10..14].try_into().ok()?) as usize;
        let raw_w = i32::from_le_bytes(bytes[18..22].try_into().ok()?);
        let raw_h = i32::from_le_bytes(bytes[22..26].try_into().ok()?);
        let bpp = u16::from_le_bytes(bytes[28..30].try_into().ok()?);
        let compression = u32::from_le_bytes(bytes[30..34].try_into().ok()?);

        // Yalnızca sıkıştırılmamış (BI_RGB = 0) 24-bit veya 32-bit BMP desteklenir
        if raw_w <= 0 || raw_h == 0 || compression != 0 || (bpp != 24 && bpp != 32) {
            return None;
        }

        let width = raw_w as u32;
        let height = raw_h.unsigned_abs();
        let bottom_up = raw_h > 0;

        // Aşırı büyük/bozuk başlıklara karşı bellek taşması koruması
        if width > 4096 || height > 4096 {
            return None;
        }

        let bytes_per_pixel = (bpp / 8) as usize;
        // BMP formatında her piksel satırı 4 baytın katı olacak şekilde hizalanır (row padding)
        let row_stride = (width as usize * bytes_per_pixel).div_ceil(4) * 4;
        let needed = pixel_offset.checked_add(row_stride.checked_mul(height as usize)?)?;
        if bytes.len() < needed {
            return None;
        }

        let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];

        for y in 0..height as usize {
            let src_y = if bottom_up {
                (height as usize - 1) - y
            } else {
                y
            };
            let row_start = pixel_offset + src_y * row_stride;

            for x in 0..width as usize {
                let src_idx = row_start + x * bytes_per_pixel;
                let dst_idx = (y * width as usize + x) * 4;
                // BMP pikselleri hafızada BGR(A) sırasındadır -> Biz RGBA'ya çeviriyoruz!
                rgba[dst_idx] = bytes[src_idx + 2]; // R
                rgba[dst_idx + 1] = bytes[src_idx + 1]; // G
                rgba[dst_idx + 2] = bytes[src_idx]; // B
                rgba[dst_idx + 3] = if bytes_per_pixel == 4 {
                    bytes[src_idx + 3]
                } else {
                    255
                };
            }
        }

        Some(DecodedImage {
            width,
            height,
            rgba,
        })
    }

    /// SIFIR BAĞIMLILIKLI SAF RUST PPM (`P6`) ÇÖZÜCÜSÜ:
    /// Başlık formatı: `P6\n<genislik> <yukseklik>\n255\n<R,G,B baytlari...>`
    pub fn decode_ppm_p6(bytes: &[u8]) -> Option<Self> {
        let mut idx = 0;
        let mut tokens = Vec::with_capacity(4);

        while tokens.len() < 4 && idx < bytes.len() {
            // Boşlukları atla
            while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
                idx += 1;
            }
            // `#` ile başlayan PPM yorum satırlarını atla
            if idx < bytes.len() && bytes[idx] == b'#' {
                while idx < bytes.len() && bytes[idx] != b'\n' {
                    idx += 1;
                }
                continue;
            }
            let start = idx;
            while idx < bytes.len() && !bytes[idx].is_ascii_whitespace() {
                idx += 1;
            }
            if idx > start {
                tokens.push(std::str::from_utf8(&bytes[start..idx]).ok()?);
            }
        }

        if tokens.len() < 4 || tokens[0] != "P6" {
            return None;
        }
        let width: u32 = tokens[1].parse().ok()?;
        let height: u32 = tokens[2].parse().ok()?;
        let max_val: u32 = tokens[3].parse().ok()?;
        if width == 0 || height == 0 || width > 4096 || height > 4096 || max_val != 255 {
            return None;
        }

        // Başlıktan sonra tam 1 boşluk karakteri (genellikle `\n`) bulunur
        if idx >= bytes.len() {
            return None;
        }
        let pixel_start = idx + 1;
        let expected_rgb = (width as usize) * (height as usize) * 3;
        if bytes.len() < pixel_start + expected_rgb {
            return None;
        }

        let mut rgba = Vec::with_capacity((width as usize) * (height as usize) * 4);
        let (rgb_chunks, _) = bytes[pixel_start..pixel_start + expected_rgb].as_chunks::<3>();
        for &[r, g, b] in rgb_chunks {
            rgba.push(r);
            rgba.push(g);
            rgba.push(b);
            rgba.push(255);
        }

        Some(DecodedImage {
            width,
            height,
            rgba,
        })
    }

    /// Telek Engine'in yerleşik (çevrimdışı test amaçlı) **Anka Kuşu / Gün Batımı Amblemi** görselini
    /// saf piksel matematiğiyle üretir (`http://anka.local/anka-logo.bmp` için kullanılır).
    pub fn generate_anka_banner(width: u32, height: u32) -> Self {
        let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];
        let w_f = width.max(1) as f32;
        let h_f = height.max(1) as f32;

        for y in 0..height {
            for x in 0..width {
                let u = x as f32 / w_f;
                let v = y as f32 / h_f;

                // 1. Arka plan: Gece lacivertinden kızıl gün batımına yumuşak geçiş (Gradient)
                let mut r = (24.0 + u * 165.0 + v * 35.0).min(255.0) as u8;
                let mut g = (34.0 + (1.0 - u) * 35.0 + v * 45.0).min(255.0) as u8;
                let mut b = (68.0 + (1.0 - u) * 90.0).min(255.0) as u8;

                // 2. Ortada parlayan güneş diski (Anka ateşi)
                let dx = (x as f32 - w_f * 0.28) / (h_f * 0.32);
                let dy = (y as f32 - h_f * 0.50) / (h_f * 0.32);
                let dist = (dx * dx + dy * dy).sqrt();
                if dist < 1.0 {
                    // Altın sarısı -> ateş turuncusu çekirdek
                    r = 250;
                    g = (210.0 - dist * 110.0).max(80.0) as u8;
                    b = (70.0 - dist * 50.0).max(15.0) as u8;
                }

                // 3. Stilize Anka kanatları (V şeklinde simetrik iki kanat çizgisi)
                let wx = (x as f32 - w_f * 0.28) / (h_f * 0.45);
                let wy = (y as f32 - h_f * 0.50) / (h_f * 0.45);
                let wing_curve = (wx.abs() * 0.65) - 0.15;
                if wx.abs() < 0.85 && (wy + wing_curve).abs() < 0.10 {
                    r = 255;
                    g = 248;
                    b = 220;
                }

                // 4. Sağ tarafta Telek Engine renk spektrumu çubukları (RGB piksel doğrulaması!)
                if u > 0.56 && u < 0.92 && v > 0.24 && v < 0.76 {
                    let stripe = ((v - 0.24) / 0.13) as u32;
                    match stripe {
                        0 => {
                            r = 239;
                            g = 68;
                            b = 68;
                        } // Kızıl
                        1 => {
                            r = 245;
                            g = 158;
                            b = 11;
                        } // Kehribar
                        2 => {
                            r = 16;
                            g = 185;
                            b = 129;
                        } // Zümrüt
                        _ => {
                            r = 59;
                            g = 130;
                            b = 246;
                        } // Gökyüzü
                    }
                }

                // 5. İnce dış çerçeve
                if x < 2 || y < 2 || x + 2 >= width || y + 2 >= height {
                    r = 248;
                    g = 250;
                    b = 252;
                }

                let idx = (y as usize * width as usize + x as usize) * 4;
                rgba[idx] = r;
                rgba[idx + 1] = g;
                rgba[idx + 2] = b;
                rgba[idx + 3] = 255;
            }
        }

        DecodedImage {
            width,
            height,
            rgba,
        }
    }
}

fn svg_put_px(buf: &mut [u8], w: u32, h: u32, px: i32, py: i32, c: RgbColor) {
    if px >= 0 && py >= 0 && (px as u32) < w && (py as u32) < h {
        let idx = ((py as u32 * w + px as u32) * 4) as usize;
        buf[idx] = c.r;
        buf[idx + 1] = c.g;
        buf[idx + 2] = c.b;
        buf[idx + 3] = 255;
    }
}

#[allow(clippy::too_many_arguments)]
fn svg_stroke_segment(
    buf: &mut [u8],
    w: u32,
    h: u32,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    half: f32,
    sc: RgbColor,
) {
    let min_px = (x1.min(x2) - half - 1.0).floor().max(0.0) as i32;
    let max_px = (x1.max(x2) + half + 1.0).ceil().min(w as f32 - 1.0) as i32;
    let min_py = (y1.min(y2) - half - 1.0).floor().max(0.0) as i32;
    let max_py = (y1.max(y2) + half + 1.0).ceil().min(h as f32 - 1.0) as i32;
    let vx_l = x2 - x1;
    let vy_l = y2 - y1;
    let len2 = vx_l * vx_l + vy_l * vy_l;
    for py in min_py..=max_py {
        for px in min_px..=max_px {
            let fx = px as f32 + 0.5;
            let fy = py as f32 + 0.5;
            let t = if len2 > 0.0001 {
                (((fx - x1) * vx_l + (fy - y1) * vy_l) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let proj_x = x1 + t * vx_l;
            let proj_y = y1 + t * vy_l;
            let dist = ((fx - proj_x).powi(2) + (fy - proj_y).powi(2)).sqrt();
            if dist <= half {
                svg_put_px(buf, w, h, px, py, sc);
            }
        }
    }
}

enum SvgTok {
    Cmd(char),
    Num(f32),
}

fn tokenize_svg_path_d(d: &str) -> Vec<SvgTok> {
    let mut out = Vec::new();
    let chars: Vec<char> = d.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        if ch.is_ascii_whitespace() || ch == ',' {
            i += 1;
            continue;
        }
        if matches!(
            ch,
            'M' | 'm' | 'L' | 'l' | 'H' | 'h' | 'V' | 'v' | 'C' | 'c' | 'Q' | 'q' | 'Z' | 'z'
        ) {
            out.push(SvgTok::Cmd(ch));
            i += 1;
            continue;
        }
        if ch == '+' || ch == '-' || ch == '.' || ch.is_ascii_digit() {
            let start = i;
            if ch == '+' || ch == '-' {
                i += 1;
            }
            let mut seen_dot = ch == '.';
            while i < chars.len() {
                let c = chars[i];
                if c.is_ascii_digit() {
                    i += 1;
                } else if c == '.' && !seen_dot {
                    seen_dot = true;
                    i += 1;
                } else {
                    break;
                }
            }
            let num_str: String = chars[start..i].iter().collect();
            if let Ok(v) = num_str.parse::<f32>() {
                out.push(SvgTok::Num(v));
            }
            continue;
        }
        i += 1;
    }
    out
}

fn flatten_svg_path(d: &str, vb: (f32, f32, f32, f32), sx: f32, sy: f32) -> Vec<(Vec<(f32, f32)>, bool)> {
    let toks = tokenize_svg_path_d(d);
    let mut subpaths: Vec<(Vec<(f32, f32)>, bool)> = Vec::new();
    let to_px = |x: f32, y: f32| -> (f32, f32) { ((x - vb.0) * sx, (y - vb.1) * sy) };

    let mut cur = (0.0f32, 0.0f32);
    let mut sub_start = (0.0f32, 0.0f32);
    let mut cur_cmd = '\0';
    let mut ti = 0usize;

    let read_num = |toks: &[SvgTok], idx: &mut usize| -> Option<f32> {
        match toks.get(*idx) {
            Some(SvgTok::Num(v)) => {
                *idx += 1;
                Some(*v)
            }
            _ => None,
        }
    };

    while ti < toks.len() {
        if let SvgTok::Cmd(c) = toks[ti] {
            cur_cmd = c;
            ti += 1;
            if c == 'Z' || c == 'z' {
                if let Some(last) = subpaths.last_mut() {
                    last.1 = true;
                }
                cur = sub_start;
                continue;
            }
        }
        let Some(next_peek) = toks.get(ti) else {
            break;
        };
        if matches!(next_peek, SvgTok::Cmd(_)) {
            continue;
        }

        match cur_cmd {
            'M' | 'm' => {
                let (Some(mut x), Some(mut y)) = (read_num(&toks, &mut ti), read_num(&toks, &mut ti))
                else {
                    break;
                };
                if cur_cmd == 'm' {
                    x += cur.0;
                    y += cur.1;
                }
                cur = (x, y);
                sub_start = cur;
                subpaths.push((vec![to_px(cur.0, cur.1)], false));
                cur_cmd = if cur_cmd == 'm' { 'l' } else { 'L' };
            }
            'L' | 'l' => {
                let (Some(mut x), Some(mut y)) = (read_num(&toks, &mut ti), read_num(&toks, &mut ti))
                else {
                    break;
                };
                if cur_cmd == 'l' {
                    x += cur.0;
                    y += cur.1;
                }
                cur = (x, y);
                if subpaths.is_empty() {
                    subpaths.push((Vec::new(), false));
                }
                subpaths.last_mut().unwrap().0.push(to_px(cur.0, cur.1));
            }
            'H' | 'h' => {
                let Some(mut x) = read_num(&toks, &mut ti) else {
                    break;
                };
                if cur_cmd == 'h' {
                    x += cur.0;
                }
                cur.0 = x;
                if subpaths.is_empty() {
                    subpaths.push((Vec::new(), false));
                }
                subpaths.last_mut().unwrap().0.push(to_px(cur.0, cur.1));
            }
            'V' | 'v' => {
                let Some(mut y) = read_num(&toks, &mut ti) else {
                    break;
                };
                if cur_cmd == 'v' {
                    y += cur.1;
                }
                cur.1 = y;
                if subpaths.is_empty() {
                    subpaths.push((Vec::new(), false));
                }
                subpaths.last_mut().unwrap().0.push(to_px(cur.0, cur.1));
            }
            'C' | 'c' => {
                let (Some(mut x1), Some(mut y1), Some(mut x2), Some(mut y2), Some(mut x), Some(mut y)) = (
                    read_num(&toks, &mut ti),
                    read_num(&toks, &mut ti),
                    read_num(&toks, &mut ti),
                    read_num(&toks, &mut ti),
                    read_num(&toks, &mut ti),
                    read_num(&toks, &mut ti),
                ) else {
                    break;
                };
                if cur_cmd == 'c' {
                    x1 += cur.0;
                    y1 += cur.1;
                    x2 += cur.0;
                    y2 += cur.1;
                    x += cur.0;
                    y += cur.1;
                }
                if subpaths.is_empty() {
                    subpaths.push((vec![to_px(cur.0, cur.1)], false));
                }
                let p0 = cur;
                let pts = &mut subpaths.last_mut().unwrap().0;
                for step in 1..=12 {
                    let t = step as f32 / 12.0;
                    let mt = 1.0 - t;
                    let px = mt * mt * mt * p0.0
                        + 3.0 * mt * mt * t * x1
                        + 3.0 * mt * t * t * x2
                        + t * t * t * x;
                    let py = mt * mt * mt * p0.1
                        + 3.0 * mt * mt * t * y1
                        + 3.0 * mt * t * t * y2
                        + t * t * t * y;
                    pts.push(to_px(px, py));
                }
                cur = (x, y);
            }
            'Q' | 'q' => {
                let (Some(mut x1), Some(mut y1), Some(mut x), Some(mut y)) = (
                    read_num(&toks, &mut ti),
                    read_num(&toks, &mut ti),
                    read_num(&toks, &mut ti),
                    read_num(&toks, &mut ti),
                ) else {
                    break;
                };
                if cur_cmd == 'q' {
                    x1 += cur.0;
                    y1 += cur.1;
                    x += cur.0;
                    y += cur.1;
                }
                if subpaths.is_empty() {
                    subpaths.push((vec![to_px(cur.0, cur.1)], false));
                }
                let p0 = cur;
                let pts = &mut subpaths.last_mut().unwrap().0;
                for step in 1..=8 {
                    let t = step as f32 / 8.0;
                    let mt = 1.0 - t;
                    let px = mt * mt * p0.0 + 2.0 * mt * t * x1 + t * t * x;
                    let py = mt * mt * p0.1 + 2.0 * mt * t * y1 + t * t * y;
                    pts.push(to_px(px, py));
                }
                cur = (x, y);
            }
            _ => {
                ti += 1;
            }
        }
    }

    subpaths
}

/// Linux ortamında PNG, JPEG, GIF ve WebP görsellerini sistemde kurulu `libgdk_pixbuf-2.0.so.0`
/// kütüphanesini `dlopen` ile çalışma zamanında yükleyerek sıfır crate ve sıfır `-dev`
/// bağımlılığıyla RGBA piksellerine çözen alt modül:
#[cfg(target_os = "linux")]
mod linux_pixbuf {
    use std::ffi::{CStr, c_char, c_int, c_void};
    use std::ptr::null_mut;
    use std::sync::OnceLock;

    use super::DecodedImage;

    type GdkPixbufLoader = c_void;
    type GdkPixbuf = c_void;

    const RTLD_NOW: c_int = 2;

    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    struct PixbufApi {
        loader_new: unsafe extern "C" fn() -> *mut GdkPixbufLoader,
        loader_write:
            unsafe extern "C" fn(*mut GdkPixbufLoader, *const u8, usize, *mut *mut c_void) -> c_int,
        loader_close: unsafe extern "C" fn(*mut GdkPixbufLoader, *mut *mut c_void) -> c_int,
        loader_get_pixbuf: unsafe extern "C" fn(*mut GdkPixbufLoader) -> *mut GdkPixbuf,
        get_width: unsafe extern "C" fn(*const GdkPixbuf) -> c_int,
        get_height: unsafe extern "C" fn(*const GdkPixbuf) -> c_int,
        get_rowstride: unsafe extern "C" fn(*const GdkPixbuf) -> c_int,
        get_n_channels: unsafe extern "C" fn(*const GdkPixbuf) -> c_int,
        get_pixels: unsafe extern "C" fn(*const GdkPixbuf) -> *const u8,
        object_unref: unsafe extern "C" fn(*mut c_void),
    }

    unsafe impl Send for PixbufApi {}
    unsafe impl Sync for PixbufApi {}

    static PIXBUF_API: OnceLock<Option<PixbufApi>> = OnceLock::new();

    unsafe fn load_sym<T>(handle: *mut c_void, name: &CStr) -> Option<T> {
        let ptr = unsafe { dlsym(handle, name.as_ptr()) };
        if ptr.is_null() {
            None
        } else {
            Some(unsafe { std::mem::transmute_copy(&ptr) })
        }
    }

    fn pixbuf_api() -> Option<&'static PixbufApi> {
        PIXBUF_API
            .get_or_init(|| unsafe {
                let pb = dlopen(c"libgdk_pixbuf-2.0.so.0".as_ptr(), RTLD_NOW);
                let pb = if pb.is_null() {
                    dlopen(c"libgdk_pixbuf-2.0.so".as_ptr(), RTLD_NOW)
                } else {
                    pb
                };
                let gobj = dlopen(c"libgobject-2.0.so.0".as_ptr(), RTLD_NOW);
                let gobj = if gobj.is_null() {
                    dlopen(c"libgobject-2.0.so".as_ptr(), RTLD_NOW)
                } else {
                    gobj
                };
                if pb.is_null() || gobj.is_null() {
                    return None;
                }

                Some(PixbufApi {
                    loader_new: load_sym(pb, c"gdk_pixbuf_loader_new")?,
                    loader_write: load_sym(pb, c"gdk_pixbuf_loader_write")?,
                    loader_close: load_sym(pb, c"gdk_pixbuf_loader_close")?,
                    loader_get_pixbuf: load_sym(pb, c"gdk_pixbuf_loader_get_pixbuf")?,
                    get_width: load_sym(pb, c"gdk_pixbuf_get_width")?,
                    get_height: load_sym(pb, c"gdk_pixbuf_get_height")?,
                    get_rowstride: load_sym(pb, c"gdk_pixbuf_get_rowstride")?,
                    get_n_channels: load_sym(pb, c"gdk_pixbuf_get_n_channels")?,
                    get_pixels: load_sym(pb, c"gdk_pixbuf_get_pixels")?,
                    object_unref: load_sym(gobj, c"g_object_unref")?,
                })
            })
            .as_ref()
    }

    pub fn decode_with_gdk_pixbuf(bytes: &[u8]) -> Option<DecodedImage> {
        let api = pixbuf_api()?;
        unsafe {
            let loader = (api.loader_new)();
            if loader.is_null() {
                return None;
            }

            let write_ok = (api.loader_write)(loader, bytes.as_ptr(), bytes.len(), null_mut());
            let close_ok = (api.loader_close)(loader, null_mut());
            if write_ok == 0 || close_ok == 0 {
                (api.object_unref)(loader);
                return None;
            }

            let pixbuf = (api.loader_get_pixbuf)(loader);
            if pixbuf.is_null() {
                (api.object_unref)(loader);
                return None;
            }

            let w = (api.get_width)(pixbuf);
            let h = (api.get_height)(pixbuf);
            let rowstride = (api.get_rowstride)(pixbuf);
            let channels = (api.get_n_channels)(pixbuf);
            let pixels_ptr = (api.get_pixels)(pixbuf);

            if w <= 0
                || h <= 0
                || w > 4096
                || h > 4096
                || (channels != 3 && channels != 4)
                || pixels_ptr.is_null()
            {
                (api.object_unref)(loader);
                return None;
            }

            let width = w as u32;
            let height = h as u32;
            let stride = rowstride as usize;
            let ch = channels as usize;
            let total_src = stride * (height as usize);
            let src = std::slice::from_raw_parts(pixels_ptr, total_src);

            let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];
            for y in 0..height as usize {
                let row = &src[y * stride..];
                for x in 0..width as usize {
                    let s = x * ch;
                    let d = (y * width as usize + x) * 4;
                    rgba[d] = row[s];
                    rgba[d + 1] = row[s + 1];
                    rgba[d + 2] = row[s + 2];
                    rgba[d + 3] = if ch == 4 { row[s + 3] } else { 255 };
                }
            }

            (api.object_unref)(loader);

            Some(DecodedImage {
                width,
                height,
                rgba,
            })
        }
    }
}

/// Ekran kartına / pencereye gönderilecek tek bir çizim emri:
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PaintCommand {
    pub tag: String,
    pub text: String,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub font_size: u32,
    pub padding: u32,
    pub text_align: String,
    pub color: RgbColor,
    pub bg_color: Option<RgbColor>,
    pub border_color: Option<RgbColor>,
    pub href: Option<String>,
    /// Eğer bu komut bir `<img>` etiketi ise kaynak adresi (`src`)
    pub image_src: Option<String>,
    /// İndirilip piksellerine çözülmüş gerçek görsel verisi (varsa)
    pub image: Option<DecodedImage>,
    /// Eğer bu kutuda JavaScript tıklama olayı (`onclick="..."`) varsa çalıştırılacak JS kodu
    pub onclick: Option<String>,
    /// HTML `<form>` / `<input>` bilgileri:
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
    pub shadow_color: Option<RgbColor>,
    pub is_bold: bool,
    pub font_weight: u16,
    pub is_italic: bool,
    pub font_family: Option<String>,
    pub hover_color: Option<RgbColor>,
    pub hover_bg_color: Option<RgbColor>,
    pub focus_border_color: Option<RgbColor>,
    pub focus_bg_color: Option<RgbColor>,
    pub bg_gradient: Option<(RgbColor, RgbColor, bool)>,
    pub bg_gradient_stops: Vec<(u16, RgbColor)>,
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
    pub selection_bg: Option<RgbColor>,
    pub selection_color: Option<RgbColor>,
    pub media_kind: u8,
    pub media_playing: bool,
    pub media_muted: bool,
    pub media_duration_ms: u32,
    pub media_current_ms: u32,
    pub media_src: Option<String>,
}

/// CSS `object-fit: fill | contain | cover` için kaynak ve hedef piksel dikdörtgenleri.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ObjectFitDraw {
    pub dst_x: f64,
    pub dst_y: f64,
    pub dst_w: f64,
    pub dst_h: f64,
    pub src_x: f64,
    pub src_y: f64,
    pub src_w: f64,
    pub src_h: f64,
}

/// Verilen kutu boyutu (`box_w x box_h`), görsel boyutu (`img_w x img_h`) ve `object_fit` moduna
/// (`0 = fill`, `1 = contain`, `2 = cover`) göre kırpma/ölçekleme geometrisini hesaplar.
pub fn compute_object_fit(
    box_w: u32,
    box_h: u32,
    img_w: u32,
    img_h: u32,
    object_fit: u8,
) -> ObjectFitDraw {
    let bw = box_w.max(1) as f64;
    let bh = box_h.max(1) as f64;
    let iw = img_w.max(1) as f64;
    let ih = img_h.max(1) as f64;
    match object_fit {
        1 => {
            let scale = (bw / iw).min(bh / ih);
            let dw = (iw * scale).max(1.0);
            let dh = (ih * scale).max(1.0);
            ObjectFitDraw {
                dst_x: (bw - dw) / 2.0,
                dst_y: (bh - dh) / 2.0,
                dst_w: dw,
                dst_h: dh,
                src_x: 0.0,
                src_y: 0.0,
                src_w: iw,
                src_h: ih,
            }
        }
        2 => {
            let scale = (bw / iw).max(bh / ih);
            let sw = (bw / scale).min(iw).max(1.0);
            let sh = (bh / scale).min(ih).max(1.0);
            ObjectFitDraw {
                dst_x: 0.0,
                dst_y: 0.0,
                dst_w: bw,
                dst_h: bh,
                src_x: (iw - sw) / 2.0,
                src_y: (ih - sh) / 2.0,
                src_w: sw,
                src_h: sh,
            }
        }
        _ => ObjectFitDraw {
            dst_x: 0.0,
            dst_y: 0.0,
            dst_w: bw,
            dst_h: bh,
            src_x: 0.0,
            src_y: 0.0,
            src_w: iw,
            src_h: ih,
        },
    }
}

/// CSS `position: fixed | sticky` (`top`, `bottom`, `left`, `right` ve kapsayıcı sınırları) kurallarına göre çizim `(x, y)` koordinatını hesaplar.
pub fn effective_draw_rect(
    cmd: &PaintCommand,
    scroll_x: i32,
    scroll_y: i32,
    viewport_w: i32,
    viewport_h: i32,
) -> (i32, i32) {
    if cmd.is_fixed {
        return (cmd.x as i32, cmd.y as i32);
    }
    let base_x = cmd.x as i32 - scroll_x;
    let base_y = cmd.y as i32 - scroll_y;
    let mut dx = base_x;
    let mut dy = base_y;

    if let Some(st) = cmd.sticky_top {
        dy = dy.max(st);
    }
    if let Some(sb) = cmd.sticky_bottom {
        let target = viewport_h - sb - cmd.height as i32;
        dy = dy.min(target);
    }
    if let Some(sl) = cmd.sticky_left {
        dx = dx.max(sl);
    }
    if let Some(sr) = cmd.sticky_right {
        let target = viewport_w - sr - cmd.width as i32;
        dx = dx.min(target);
    }

    if let Some((bmin_x, bmin_y, bmax_x, bmax_y)) = cmd.sticky_bounds {
        let floor_y = bmin_y - scroll_y;
        let ceil_y = (bmax_y - scroll_y - cmd.height as i32).max(floor_y);
        if cmd.sticky_top.is_some() {
            dy = dy.min(ceil_y).max(base_y.min(ceil_y));
        } else if cmd.sticky_bottom.is_some() {
            dy = dy.max(floor_y).min(base_y.max(floor_y));
        } else {
            dy = dy.clamp(floor_y.min(ceil_y), ceil_y.max(floor_y));
        }

        let floor_x = bmin_x - scroll_x;
        let ceil_x = (bmax_x - scroll_x - cmd.width as i32).max(floor_x);
        if cmd.sticky_left.is_some() {
            dx = dx.min(ceil_x).max(base_x.min(ceil_x));
        } else if cmd.sticky_right.is_some() {
            dx = dx.max(floor_x).min(base_x.max(floor_x));
        }
    }

    (dx, dy)
}

/// `is_fixed` ve `sticky_top` (ebeveyn alt sınırı dahil) konumlandırmasını dikkate alarak çizim Y koordinatını hesaplar.
pub fn effective_draw_y(cmd: &PaintCommand, scroll_y: i32) -> i32 {
    if cmd.is_fixed {
        cmd.y as i32
    } else if cmd.sticky_top.is_some() || cmd.sticky_bounds.is_some() {
        effective_draw_rect(cmd, 0, scroll_y, 1280, 720).1
    } else {
        cmd.y as i32 - scroll_y
    }
}

/// CSS `linear-gradient(...)` ifadesinden çoklu durakları (`(binde_0_1000, RgbColor)`) ve yönünü (`true` = dikey) çözer.
pub fn parse_linear_gradient_stops(val: &str) -> Option<(Vec<(u16, RgbColor)>, bool)> {
    let lower = val.trim().to_lowercase();
    let idx = lower.find("linear-gradient(")?;
    let inner_start = idx + "linear-gradient(".len();
    let rest = &val[inner_start..];
    let mut depth = 1usize;
    let mut end_rel = None;
    for (i, ch) in rest.char_indices() {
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
    let inner = &rest[..end_rel?];

    let mut args = Vec::new();
    let mut cur_start = 0;
    let mut pdepth = 0usize;
    for (i, ch) in inner.char_indices() {
        match ch {
            '(' => pdepth += 1,
            ')' => pdepth = pdepth.saturating_sub(1),
            ',' if pdepth == 0 => {
                args.push(inner[cur_start..i].trim());
                cur_start = i + 1;
            }
            _ => {}
        }
    }
    args.push(inner[cur_start..].trim());

    let mut vertical = true;
    let mut reverse = false;
    let mut stops_start = 0usize;
    if let Some(first) = args.first() {
        let fl = first.to_lowercase();
        if fl.starts_with("to ") || fl.ends_with("deg") || fl.ends_with("rad") || fl.ends_with("turn") {
            stops_start = 1;
            if fl.contains("right") || fl.starts_with("90deg") {
                vertical = false;
            } else if fl.contains("left") || fl.starts_with("270deg") {
                vertical = false;
                reverse = true;
            } else if fl.contains("top") && !fl.contains("bottom") {
                vertical = true;
                reverse = true;
            }
        }
    }

    let parse_stop = |raw: &str| -> Option<(RgbColor, Option<u16>)> {
        if let Some(c) = RgbColor::try_from_css(raw) {
            return Some((c, None));
        }
        let (left, right) = raw.rsplit_once(' ')?;
        let col = RgbColor::try_from_css(left.trim())?;
        let pct = right
            .trim()
            .strip_suffix('%')
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| (v.clamp(0.0, 100.0) * 10.0).round() as u16);
        Some((col, pct))
    };

    let parsed_raw: Vec<(RgbColor, Option<u16>)> =
        args[stops_start..].iter().filter_map(|s| parse_stop(s)).collect();
    let count = parsed_raw.len();
    if count < 2 {
        return None;
    }

    let mut stops: Vec<(u16, RgbColor)> = Vec::with_capacity(count);
    for (idx, (col, pct_opt)) in parsed_raw.into_iter().enumerate() {
        let pos = pct_opt.unwrap_or_else(|| ((idx as u32 * 1000) / (count as u32 - 1)) as u16);
        stops.push((pos.min(1000), col));
    }
    if reverse {
        for (pos, _) in &mut stops {
            *pos = 1000u16.saturating_sub(*pos);
        }
        stops.reverse();
    }
    Some((stops, vertical))
}

/// CSS `linear-gradient(...)` ifadesinden baslangıç/bitiş renklerini ve yönünü (`true` = dikey) çözer.
pub fn parse_linear_gradient(val: &str) -> Option<(RgbColor, RgbColor, bool)> {
    let (stops, vertical) = parse_linear_gradient_stops(val)?;
    let first = stops.first()?.1;
    let last = stops.last()?.1;
    Some((first, last, vertical))
}

/// Opaklık yüzdesine (`0..=100`) göre rengi beyaz tabana yaklaştırır (`opacity: 0.6`).
fn blend_with_white(c: RgbColor, opacity_pct: u8) -> RgbColor {
    if opacity_pct >= 100 {
        return c;
    }
    let a = opacity_pct as u16;
    let inv = 100 - a;
    RgbColor {
        r: ((c.r as u16 * a + 255 * inv) / 100) as u8,
        g: ((c.g as u16 * a + 255 * inv) / 100) as u8,
        b: ((c.b as u16 * a + 255 * inv) / 100) as u8,
    }
}

/// `anka-layout` modülünden gelen koordinatlı kutuları (`LayoutBox`),
/// ekranın doğrudan boyayabileceği RGB renkli çizim emirlerine (`PaintCommand`) dönüştürür.
pub fn build_display_list(boxes: &[LayoutBox]) -> Vec<PaintCommand> {
    let mut ordered: Vec<&LayoutBox> = boxes.iter().collect();
    // `sort_by_key` kararlı (stable) olduğu için aynı katmandaki DOM sırası bozulmaz;
    // iç içe yığınlama bağlamı (`z_ctx = Some((root_z, local_z))`) dış komşuların üstüne taşmaz.
    ordered.sort_by_key(|b| b.z_ctx.unwrap_or((b.z_index, 0)));

    let mut commands = Vec::with_capacity(ordered.len());

    for b in ordered {
        let opacity = b.opacity_pct.min(100);
        let color = blend_with_white(RgbColor::from_css_name(&b.color), opacity);
        let bg_color = b
            .bg_color
            .as_deref()
            .and_then(RgbColor::try_from_css)
            .map(|c| blend_with_white(c, opacity));
        let border_color = b
            .border_color
            .as_deref()
            .and_then(RgbColor::try_from_css)
            .map(|c| blend_with_white(c, opacity));
        let parsed_grad_stops = b
            .bg_color
            .as_deref()
            .and_then(parse_linear_gradient_stops)
            .map(|(stops, vert)| {
                let blended: Vec<(u16, RgbColor)> = stops
                    .into_iter()
                    .map(|(pos, c)| (pos, blend_with_white(c, opacity)))
                    .collect();
                (blended, vert)
            });
        let bg_gradient = parsed_grad_stops.as_ref().and_then(|(stops, vert)| {
            let f = stops.first()?.1;
            let l = stops.last()?.1;
            Some((f, l, *vert))
        });
        let bg_gradient_stops = parsed_grad_stops
            .map(|(stops, _)| stops)
            .unwrap_or_default();
        let selection_bg = b
            .selection_bg
            .as_deref()
            .and_then(RgbColor::try_from_css)
            .map(|c| blend_with_white(c, opacity));
        let selection_color = b
            .selection_color
            .as_deref()
            .and_then(RgbColor::try_from_css)
            .map(|c| blend_with_white(c, opacity));
        let hover_color = b
            .hover_color
            .as_deref()
            .and_then(RgbColor::try_from_css)
            .map(|c| blend_with_white(c, opacity));
        let hover_bg_color = b
            .hover_bg_color
            .as_deref()
            .and_then(RgbColor::try_from_css)
            .map(|c| blend_with_white(c, opacity));
        let focus_border_color = b
            .focus_border_color
            .as_deref()
            .and_then(RgbColor::try_from_css)
            .map(|c| blend_with_white(c, opacity));
        let focus_bg_color = b
            .focus_bg_color
            .as_deref()
            .and_then(RgbColor::try_from_css)
            .map(|c| blend_with_white(c, opacity));
        let image = b.image_src.as_deref().and_then(|src| {
            if let Some(svg_img) = DecodedImage::from_svg_spec(src) {
                return Some(svg_img);
            }
            if let Some((_, _, spec)) =
                anka_layout::svg_data_uri_to_spec(src, Some(b.width), Some(b.height))
            {
                return DecodedImage::from_svg_spec(&spec);
            }
            None
        });

        commands.push(PaintCommand {
            tag: b.tag.clone(),
            text: b.text.clone(),
            x: b.x,
            y: b.y,
            width: b.width,
            height: b.height,
            font_size: b.font_size,
            padding: b.padding,
            text_align: b.text_align.clone(),
            color,
            bg_color,
            border_color,
            href: b.href.clone(),
            image_src: b.image_src.clone(),
            image,
            onclick: b.onclick.clone(),
            input_name: b.input_name.clone(),
            form_action: b.form_action.clone(),
            is_submit: b.is_submit,
            is_password: b.is_password,
            is_post_form: b.is_post_form,
            is_multiline: b.is_multiline,
            is_checked: b.is_checked,
            control_value: b.control_value.clone(),
            border_radius: b.border_radius,
            has_shadow: b.has_shadow,
            shadow_layers: b.shadow_layers.max(u8::from(b.has_shadow)),
            shadow_dx: b.shadow_dx,
            shadow_dy: b.shadow_dy,
            shadow_blur: b.shadow_blur,
            shadow_alpha: b.shadow_alpha,
            shadow_color: b.shadow_color.as_deref().and_then(RgbColor::try_from_css),
            is_bold: b.is_bold,
            font_weight: b.font_weight,
            is_italic: b.is_italic,
            font_family: b.font_family.clone(),
            hover_color,
            hover_bg_color,
            focus_border_color,
            focus_bg_color,
            bg_gradient,
            bg_gradient_stops,
            is_fixed: b.is_fixed,
            sticky_top: b.sticky_top,
            sticky_bottom: b.sticky_bottom,
            sticky_left: b.sticky_left,
            sticky_right: b.sticky_right,
            sticky_bounds: b.sticky_bounds,
            has_oninput: b.has_oninput,
            text_decoration: b.text_decoration,
            border_sides: if border_color.is_some() { b.border_sides } else { 0 },
            has_onkey: b.has_onkey,
            has_onsubmit: b.has_onsubmit,
            scroll_key: b.scroll_key.clone(),
            scroll_max_y: b.scroll_max_y,
            scroll_offset_y: b.scroll_offset_y,
            object_fit: b.object_fit,
            progress_pct: b.progress_pct,
            clip_rect: b.clip_rect,
            clip_radius: b.clip_radius,
            rotate_mdeg: b.rotate_mdeg,
            letter_spacing: b.letter_spacing,
            selection_bg,
            selection_color,
            media_kind: b.media_kind,
            media_playing: b.media_playing,
            media_muted: b.media_muted,
            media_duration_ms: b.media_duration_ms,
            media_current_ms: b.media_current_ms,
            media_src: b.media_src.clone(),
        });
    }

    commands
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_renk_donusumu_ve_cizim_listesi() {
        let kutular = vec![
            LayoutBox {
                tag: "div".to_string(),
                text: "Ust Katman".to_string(),
                x: 20,
                y: 20,
                width: 100,
                height: 30,
                color: "white".to_string(),
                bg_color: Some("#ef4444".to_string()),
                border_color: None,
                font_size: 14,
                padding: 4,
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
                border_radius: 4,
                has_shadow: false,
                shadow_layers: 0,
                is_bold: true,
                font_weight: 700,
                is_italic: false,
                z_index: 10,
                opacity_pct: 100,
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
                ..LayoutBox::default()
            },
            LayoutBox {
                tag: "h1".to_string(),
                text: "Anka Browser".to_string(),
                x: 16,
                y: 16,
                width: 768,
                height: 48,
                color: "red".to_string(),
                bg_color: Some("#f1f5f9".to_string()),
                border_color: Some("#cbd5e1".to_string()),
                font_size: 40,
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
                border_radius: 8,
                has_shadow: true,
                shadow_layers: 1,
                is_bold: true,
                font_weight: 700,
                is_italic: false,
                z_index: 0,
                opacity_pct: 100,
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
                has_onsubmit: false,
                ..LayoutBox::default()
            },
        ];

        let cizim_listesi = build_display_list(&kutular);

        assert_eq!(cizim_listesi.len(), 2);
        // z_index=0 altta (ilk), z_index=10 ustte (son) cizilmeli:
        assert_eq!(cizim_listesi[0].text, "Anka Browser");
        assert_eq!(cizim_listesi[1].text, "Ust Katman");
        assert_eq!(
            cizim_listesi[0].color,
            RgbColor {
                r: 220,
                g: 38,
                b: 38
            }
        );
        assert_eq!(
            cizim_listesi[0].bg_color,
            Some(RgbColor {
                r: 241,
                g: 245,
                b: 249
            })
        );

        let mut yarim = kutular[0].clone();
        yarim.opacity_pct = 50;
        let bl = build_display_list(&[yarim]);
        assert_eq!(bl[0].color, RgbColor { r: 255, g: 255, b: 255 });
        let soft_bg = bl[0].bg_color.expect("yarim saydam bg");
        assert!(soft_bg.r > 239 && soft_bg.g > 150);
    }

    #[test]
    fn test_hex_renk_cozumleme() {
        // 6 haneli Hex kodu (#ff5733 -> R:255, G:87, B:51)
        assert_eq!(
            RgbColor::from_css_name("#ff5733"),
            RgbColor {
                r: 255,
                g: 87,
                b: 51
            }
        );

        // 3 haneli kısa Hex kodu (#0f0 -> R:0, G:255, B:0)
        assert_eq!(
            RgbColor::from_css_name("#0f0"),
            RgbColor { r: 0, g: 255, b: 0 }
        );

        // `rgb(...)`, `transparent` ve standart web renk adları
        assert_eq!(
            RgbColor::from_css_name("rgb(15, 23, 42)"),
            RgbColor { r: 15, g: 23, b: 42 }
        );
        assert_eq!(
            RgbColor::from_css_name("orange"),
            RgbColor {
                r: 249,
                g: 115,
                b: 22
            }
        );
        assert_eq!(RgbColor::try_from_css("transparent"), None);
        assert_eq!(RgbColor::try_from_css("rgba(0, 0, 0, 0)"), None);
        assert_eq!(RgbColor::try_from_css("linear-gradient(#fff, #000)"), None);
        assert_eq!(
            RgbColor::try_from_css("var(--background-color-base, #ffffff)"),
            Some(RgbColor {
                r: 255,
                g: 255,
                b: 255
            })
        );
        assert_eq!(
            RgbColor::try_from_css("url(/logo.png) no-repeat #f8f9fa !important"),
            Some(RgbColor {
                r: 248,
                g: 249,
                b: 250
            })
        );
    }

    #[test]
    fn test_saf_rust_bmp_gorsel_cozucu() {
        // 2x1 piksellik 24-bit sıkıştırılmamış geçerli bir BMP dosyası üret:
        // Sol piksel: Kırmızı (BGR: 0, 0, 255), Sağ piksel: Mavi (BGR: 255, 0, 0)
        // 2 piksel * 3 bayt = 6 bayt -> 4'ün katı olması için 2 bayt dolgu (padding) = 8 bayt
        let mut bmp = vec![0u8; 54 + 8];
        bmp[0] = b'B';
        bmp[1] = b'M';
        bmp[10..14].copy_from_slice(&54u32.to_le_bytes()); // pixel_offset
        bmp[14..18].copy_from_slice(&40u32.to_le_bytes()); // DIB header size
        bmp[18..22].copy_from_slice(&2i32.to_le_bytes()); // width = 2
        bmp[22..26].copy_from_slice(&1i32.to_le_bytes()); // height = 1
        bmp[26..28].copy_from_slice(&1u16.to_le_bytes()); // planes = 1
        bmp[28..30].copy_from_slice(&24u16.to_le_bytes()); // 24-bit BGR
        // Piksel 0 (Kırmızı): B=0, G=0, R=255
        bmp[54] = 0;
        bmp[55] = 0;
        bmp[56] = 255;
        // Piksel 1 (Mavi): B=255, G=0, R=0
        bmp[57] = 255;
        bmp[58] = 0;
        bmp[59] = 0;

        let img = DecodedImage::decode_bytes(&bmp).expect("BMP cozulebilmeli");
        assert_eq!(img.width, 2);
        assert_eq!(img.height, 1);
        assert_eq!(&img.rgba[0..4], &[255, 0, 0, 255]); // Sol piksel: Kırmızı RGBA
        assert_eq!(&img.rgba[4..8], &[0, 0, 255, 255]); // Sağ piksel: Mavi RGBA
    }

    #[test]
    fn test_saf_rust_ppm_p6_gorsel_cozucu() {
        let mut ppm = b"P6\n2 1\n255\n".to_vec();
        ppm.extend_from_slice(&[10, 200, 30, 250, 120, 5]);

        let img = DecodedImage::decode_bytes(&ppm).expect("PPM P6 cozulebilmeli");
        assert_eq!(img.width, 2);
        assert_eq!(img.height, 1);
        assert_eq!(&img.rgba[0..4], &[10, 200, 30, 255]);
        assert_eq!(&img.rgba[4..8], &[250, 120, 5, 255]);
    }

    #[test]
    fn test_linear_gradient_hover_font_ve_svg_raster() {
        assert_eq!(RgbColor::try_from_css("linear-gradient(#fff, #000)"), None);
        let grad = parse_linear_gradient("linear-gradient(to right, #0f172a, #1d4ed8)")
            .expect("gradient cozulmeli");
        assert_eq!(grad.0, RgbColor { r: 15, g: 23, b: 42 });
        assert_eq!(grad.1, RgbColor { r: 29, g: 78, b: 216 });
        assert!(!grad.2);

        let svg_img = DecodedImage::from_svg_spec(
            "svg://w=40&h=40&vb=0,0,40,40|R:0^0^40^40^6^#0f172a^none^0;C:20^20^8^#38bdf8^none^0;L:5^20^35^20^#ffffff^2",
        )
        .expect("SVG rasterlestirilmeli");
        assert_eq!(svg_img.width, 40);
        assert_eq!(svg_img.height, 40);
        // Merkez piksel (20,20) beyaz çizginin (`#ffffff`) üzerinde olmalı:
        let center_idx = ((20 * 40 + 20) * 4) as usize;
        assert_eq!(&svg_img.rgba[center_idx..center_idx + 4], &[255, 255, 255, 255]);
        // Köşeye yakın iç piksel (6,6) koyu dikdörtgen renginde (`#0f172a`) olmalı:
        let corner_idx = ((6 * 40 + 6) * 4) as usize;
        assert_eq!(&svg_img.rgba[corner_idx..corner_idx + 4], &[15, 23, 42, 255]);

        // `<path d="...">` üçgen dolgusu + kenar çizgisi rasterizasyonu:
        let path_img = DecodedImage::from_svg_spec(
            "svg://w=40&h=40&vb=0,0,40,40|P:M 5 5 L 35 20 L 5 35 Z^#ef4444^#ffffff^2",
        )
        .expect("SVG path rasterlestirilmeli");
        // Üçgen içi (12, 20) kırmızı (#ef4444) dolmalı:
        let tri_idx = ((20 * 40 + 12) * 4) as usize;
        assert_eq!(&path_img.rgba[tri_idx..tri_idx + 4], &[239, 68, 68, 255]);
        // Dış köşe (38, 2) saydam kalmalı:
        let out_idx = ((2 * 40 + 38) * 4) as usize;
        assert_eq!(path_img.rgba[out_idx + 3], 0);
    }

    #[test]
    fn test_v042_svg_ellipse_polygon_ve_effective_draw_y() {
        let svg_img = DecodedImage::from_svg_spec(
            "svg://w=40&h=40&vb=0,0,40,40|E:20^20^14^8^#2563eb^#ffffff^2;P:M 2 35 L 38 35^none^#ef4444^2",
        )
        .expect("SVG ellipse ve polyline rasterlestirilmeli");
        let center_idx = ((20 * 40 + 20) * 4) as usize;
        assert_eq!(&svg_img.rgba[center_idx..center_idx + 4], &[37, 99, 235, 255]);
        let poly_idx = ((35 * 40 + 20) * 4) as usize;
        assert_eq!(&svg_img.rgba[poly_idx..poly_idx + 4], &[239, 68, 68, 255]);

        let cmds = build_display_list(&[
            LayoutBox {
                tag: "div".to_string(),
                text: "Sabit".to_string(),
                x: 0,
                y: 24,
                width: 100,
                height: 30,
                color: "#000000".to_string(),
                bg_color: None,
                border_color: None,
                font_size: 14,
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
                is_bold: false,
                font_weight: 400,
                is_italic: false,
                z_index: 50,
                opacity_pct: 100,
                font_family: None,
                hover_color: None,
                hover_bg_color: None,
                focus_border_color: None,
                focus_bg_color: None,
                shadow_layers: 0,
                has_oninput: false,
                is_fixed: true,
                sticky_top: None,
                text_decoration: 0,
                border_sides: 0,
                has_onkey: false,
                has_onsubmit: false,
                ..LayoutBox::default()
            },
            LayoutBox {
                tag: "div".to_string(),
                text: "Yapiskan".to_string(),
                x: 0,
                y: 200,
                width: 100,
                height: 30,
                color: "#000000".to_string(),
                bg_color: None,
                border_color: None,
                font_size: 14,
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
                z_index: 40,
                opacity_pct: 100,
                font_family: None,
                hover_color: None,
                hover_bg_color: None,
                focus_border_color: None,
                focus_bg_color: None,
                is_fixed: false,
                sticky_top: Some(12),
                has_oninput: false,
                text_decoration: 0,
                border_sides: 0,
                has_onkey: false,
                has_onsubmit: false,
                ..LayoutBox::default()
            },
        ]);
        assert_eq!(effective_draw_y(&cmds[1], 300), 24);
        assert_eq!(effective_draw_y(&cmds[0], 50), 150);
        assert_eq!(effective_draw_y(&cmds[0], 250), 12);
    }

    #[test]
    fn test_v047_stacking_context_siralama() {
        let b_20_1 = LayoutBox {
            tag: "div".to_string(),
            text: "S20_1".to_string(),
            width: 40,
            height: 20,
            z_index: 1,
            z_ctx: Some((20, 1)),
            ..LayoutBox::default()
        };

        let mut b_15_0 = b_20_1.clone();
        b_15_0.text = "S15_0".to_string();
        b_15_0.z_index = 0;
        b_15_0.z_ctx = Some((15, 0));

        let mut b_15_neg = b_20_1.clone();
        b_15_neg.text = "S15_neg1".to_string();
        b_15_neg.z_index = -1;
        b_15_neg.z_ctx = Some((15, -1));

        let mut b_10_999 = b_20_1.clone();
        b_10_999.text = "S10_999".to_string();
        b_10_999.z_index = 999;
        b_10_999.z_ctx = Some((10, 999));

        let cmds = build_display_list(&[b_20_1, b_15_0, b_15_neg, b_10_999]);
        let sira: Vec<&str> = cmds.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(sira, vec!["S10_999", "S15_neg1", "S15_0", "S20_1"]);
    }

    #[test]
    fn test_v048_sticky_yatay_ve_alt_sinirlar() {
        let top_bounded = LayoutBox {
            tag: "div".to_string(),
            text: "UstYapiskan".to_string(),
            x: 20,
            y: 200,
            width: 100,
            height: 40,
            sticky_top: Some(12),
            sticky_bounds: Some((16, 150, 400, 320)),
            ..LayoutBox::default()
        };
        let bottom_bounded = LayoutBox {
            tag: "div".to_string(),
            text: "AltYapiskan".to_string(),
            x: 20,
            y: 480,
            width: 100,
            height: 30,
            sticky_bottom: Some(16),
            sticky_bounds: Some((16, 120, 400, 520)),
            ..LayoutBox::default()
        };
        let left_bounded = LayoutBox {
            tag: "div".to_string(),
            text: "SolYapiskan".to_string(),
            x: 160,
            y: 20,
            width: 80,
            height: 24,
            sticky_left: Some(10),
            sticky_bounds: Some((80, 20, 340, 120)),
            ..LayoutBox::default()
        };
        let cmds = build_display_list(&[top_bounded, bottom_bounded, left_bounded]);

        // scroll_y = 50 -> henuz ustten yapismaz: 200 - 50 = 150
        assert_eq!(effective_draw_rect(&cmds[0], 0, 50, 800, 400), (20, 150));
        // scroll_y = 220 -> tepeye 12px'te yapisir (ceil = 320 - 220 - 40 = 60 >= 12)
        assert_eq!(effective_draw_rect(&cmds[0], 0, 220, 800, 400), (20, 12));
        // scroll_y = 278 -> kapsayici alt sinirina (320 - 278 - 40 = 2) kelepcelenir
        assert_eq!(effective_draw_rect(&cmds[0], 0, 278, 800, 400), (20, 2));

        // Alt yapisma: viewport_h = 300, sticky_bottom = 16 -> target = 300 - 16 - 30 = 254
        assert_eq!(effective_draw_rect(&cmds[1], 0, 0, 800, 300), (20, 254));
        // Asagi kaydikca (scroll_y = 220 -> y-sy = 260) artık normal yerine oturur veya 254'te durur
        assert_eq!(effective_draw_rect(&cmds[1], 0, 260, 800, 300), (20, 220));

        // Yatay yapisma: scroll_x = 180 -> left 10px'te yapisir; scroll_x = 260 -> sağ sinir 340-260-80 = 0
        assert_eq!(effective_draw_rect(&cmds[2], 180, 0, 800, 300), (10, 20));
        assert_eq!(effective_draw_rect(&cmds[2], 260, 0, 800, 300), (0, 20));
    }

    #[test]
    fn test_v049_object_fit_ve_progress_komutu() {
        let contain = compute_object_fit(100, 100, 200, 100, 1);
        assert!((contain.dst_w - 100.0).abs() < 0.01);
        assert!((contain.dst_h - 50.0).abs() < 0.01);
        assert!((contain.dst_y - 25.0).abs() < 0.01);

        let cover = compute_object_fit(100, 100, 200, 100, 2);
        assert!((cover.src_w - 100.0).abs() < 0.01);
        assert!((cover.src_h - 100.0).abs() < 0.01);
        assert!((cover.src_x - 50.0).abs() < 0.01);

        let b = LayoutBox {
            tag: "progress".to_string(),
            text: "75%".to_string(),
            width: 180,
            height: 16,
            object_fit: 2,
            progress_pct: Some(75),
            ..LayoutBox::default()
        };
        let cmds = build_display_list(&[b]);
        assert_eq!(cmds.len(), 1);
        assert_eq!(cmds[0].object_fit, 2);
        assert_eq!(cmds[0].progress_pct, Some(75));
    }

    #[test]
    fn test_v051_data_uri_svg_ve_letter_spacing() {
        let b64_svg = "data:image/svg+xml;base64,PHN2ZyB2aWV3Qm94PSIwIDAgMTYgMTYiPjxjaXJjbGUgY3g9IjgiIGN5PSI4IiByPSI2IiBmaWxsPSIjMTZhMzRhIi8+PC9zdmc+";
        let img = DecodedImage::from_data_uri(b64_svg).unwrap();
        assert!(img.width >= 16 && img.height >= 16);
        assert!(
            img.rgba
                .as_chunks::<4>()
                .0
                .iter()
                .any(|px| px[1] > 140 && px[3] == 255)
        );

        let b = LayoutBox {
            tag: "div".to_string(),
            text: "Aralik".to_string(),
            width: 120,
            height: 24,
            image_src: Some(b64_svg.to_string()),
            letter_spacing: 3,
            ..LayoutBox::default()
        };
        let cmds = build_display_list(&[b]);
        assert_eq!(cmds[0].letter_spacing, 3);
        assert!(cmds[0].image.is_some());
    }

    #[test]
    fn test_v070_coklu_gradyan_selection_ve_medya_komutu() {
        let b = LayoutBox {
            tag: "audio".to_string(),
            text: "▶ 0:03 / 0:10 🔊".to_string(),
            width: 300,
            height: 42,
            bg_color: Some("linear-gradient(to right, #0f172a 0%, #2563eb 50%, #38bdf8 100%)".to_string()),
            selection_bg: Some("#fde047".to_string()),
            selection_color: Some("#0f172a".to_string()),
            media_kind: 1,
            media_playing: false,
            media_muted: false,
            media_duration_ms: 10_000,
            media_current_ms: 3_000,
            media_src: Some("http://anka.local/ses.wav".to_string()),
            progress_pct: Some(30),
            opacity_pct: 100,
            ..LayoutBox::default()
        };
        let cmds = build_display_list(&[b]);
        assert_eq!(cmds[0].bg_gradient_stops.len(), 3);
        assert_eq!(cmds[0].bg_gradient_stops[1].0, 500);
        assert_eq!(cmds[0].selection_bg, Some(RgbColor { r: 253, g: 224, b: 71 }));
        assert_eq!(cmds[0].selection_color, Some(RgbColor { r: 15, g: 23, b: 42 }));
        assert_eq!(cmds[0].media_kind, 1);
        assert_eq!(cmds[0].media_duration_ms, 10_000);
        assert_eq!(cmds[0].media_current_ms, 3_000);
    }
}
