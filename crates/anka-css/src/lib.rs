// Anka Browser - CSS Ayrıştırıcı ve Stil Motoru (İstasyon 4 - v0.2.9)
// Gerçek web sitelerindeki /* ... */ yorumlarını, @media / @keyframes / @font-face bloklarını
// ve @import; satırlarını bozulmadan atlayabilen sağlam CSS okuyucusu!

/// Tek bir CSS özelliğini tutan kutu (Örn: "color: red")
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declaration {
    // Özellik adı (örn: "color", "background", "font-size")
    pub property: String,

    // Özelliğin değeri (örn: "red", "#ffffff", "24px")
    pub value: String,
}

/// Bir `@keyframes` bloğundaki tek bir durak (`from` / `50%` / `to`):
#[derive(Debug, Clone, PartialEq)]
pub struct KeyframeStop {
    pub offset_pct: f32,
    pub declarations: Vec<Declaration>,
}

/// Ayrıştırılmış `@keyframes <ad> { ... }` kuralı:
#[derive(Debug, Clone, PartialEq)]
pub struct KeyframesRule {
    pub name: String,
    pub stops: Vec<KeyframeStop>,
}

/// Normal CSS kuralları ile `@keyframes` animasyon kurallarını birlikte döndüren ayrıştırma sonucu:
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedStylesheet {
    pub rules: Vec<CssRule>,
    pub keyframes: Vec<KeyframesRule>,
}

/// Bir CSS kural bloğunu tutan kutu (Örn: "h1 { color: red; font-size: 24px; }")
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CssRule {
    // Bu kural hangi etiketi hedefliyor? (örn: "h1", "p", "body")
    pub selector: String,

    // Bu etikete uygulanacak özelliklerin listesi
    pub declarations: Vec<Declaration>,

    // Varsa `@media (...)` koşulu (örn: "screen and (max-width: 720px)")
    pub media: Option<String>,
}

impl CssRule {
    /// Bu CSS kuralının verilen pencere/tuval genişliği (`viewport_width`) için
    /// geçerli olup olmadığını döndürür (`@media min-width / max-width`).
    pub fn matches_viewport(&self, viewport_width: u32) -> bool {
        let Some(cond) = self.media.as_deref() else {
            return true;
        };
        media_matches_viewport(cond, viewport_width)
    }
}

fn parse_media_px(raw: &str) -> Option<u32> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if let Some(px) = trimmed.strip_suffix("px") {
        return px.trim().parse::<f32>().ok().map(|v| v.round().max(0.0) as u32);
    }
    if let Some(rem) = trimmed.strip_suffix("rem").or_else(|| trimmed.strip_suffix("em")) {
        return rem
            .trim()
            .parse::<f32>()
            .ok()
            .map(|v| (v * 16.0).round().max(0.0) as u32);
    }
    trimmed.parse::<f32>().ok().map(|v| v.round().max(0.0) as u32)
}

fn single_media_query_matches(query: &str, viewport_width: u32) -> bool {
    let lower = query.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return true;
    }

    // `print` veya `speech` ortamlarını ekran tarayıcısında dışla (`all`/`screen` hariç)
    for part in lower.split("and") {
        let bare = part.replace("only", "").trim().to_string();
        if !bare.contains('(') && matches!(bare.as_str(), "print" | "speech") {
            return false;
        }
    }

    // Parantez içi `(min-width: ...)` / `(max-width: ...)` / `(width: ...)` koşullarını denetle
    let mut rest = lower.as_str();
    while let Some(open) = rest.find('(') {
        let after = &rest[open + 1..];
        let Some(close) = after.find(')') else {
            break;
        };
        let feature = &after[..close];
        if let Some((k, v)) = feature.split_once(':') {
            let key = k.trim();
            if key == "min-width"
                && let Some(limit) = parse_media_px(v)
                && viewport_width < limit
            {
                return false;
            }
            if key == "max-width"
                && let Some(limit) = parse_media_px(v)
                && viewport_width > limit
            {
                return false;
            }
            if key == "width"
                && let Some(exact) = parse_media_px(v)
                && viewport_width != exact
            {
                return false;
            }
        }
        rest = &after[close + 1..];
    }

    true
}

fn media_matches_viewport(media: &str, viewport_width: u32) -> bool {
    media
        .split(',')
        .any(|q| single_media_query_matches(q, viewport_width))
}

/// CSS metnindeki tüm `/* ... */` yorumlarını temizler.
fn strip_css_comments(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;

    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        let after_start = &rest[start + 2..];
        if let Some(end) = after_start.find("*/") {
            rest = &after_start[end + 2..];
        } else {
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

/// Tek bir kural bloğunun (`color: red; font-size: 24px;`) özelliklerini ayrıştırır.
fn parse_declarations(declarations_part: &str) -> Vec<Declaration> {
    let mut declarations = Vec::new();
    for item in declarations_part.split(';') {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        if let Some((prop, val)) = item.split_once(':') {
            let property = prop.trim().to_lowercase();
            let value = val.trim().to_string();
            if !property.is_empty() && !value.is_empty() {
                declarations.push(Declaration { property, value });
            }
        }
    }
    declarations
}

fn parse_keyframe_offsets(selector: &str) -> Vec<f32> {
    let mut out = Vec::new();
    for raw_tok in selector.split(',') {
        let tok = raw_tok.trim().to_ascii_lowercase();
        if tok == "from" {
            out.push(0.0);
        } else if tok == "to" {
            out.push(100.0);
        } else if let Some(pct) = tok.strip_suffix('%')
            && let Ok(v) = pct.trim().parse::<f32>()
            && v.is_finite()
        {
            out.push(v.clamp(0.0, 100.0));
        }
    }
    out
}

fn parse_keyframes_body(name: &str, inner: &str) -> Option<KeyframesRule> {
    let clean_name = name.trim().trim_matches('"').trim_matches('\'').to_ascii_lowercase();
    if clean_name.is_empty() {
        return None;
    }
    let inner_rules = parse_css_with_media(inner, None, None);
    let mut stops = Vec::new();
    for r in inner_rules {
        let decls = r.declarations;
        if decls.is_empty() {
            continue;
        }
        for offset_pct in parse_keyframe_offsets(&r.selector) {
            stops.push(KeyframeStop {
                offset_pct,
                declarations: decls.clone(),
            });
        }
    }
    if stops.is_empty() {
        return None;
    }
    stops.sort_by(|a, b| a.offset_pct.total_cmp(&b.offset_pct));
    Some(KeyframesRule {
        name: clean_name,
        stops,
    })
}

fn parse_css_with_media(
    raw: &str,
    active_media: Option<&str>,
    mut out_keyframes: Option<&mut Vec<KeyframesRule>>,
) -> Vec<CssRule> {
    let cleaned = strip_css_comments(raw);
    let bytes = cleaned.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut rules = Vec::new();

    while i < len {
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }

        // `@` ile başlayan kurallar (@media, @keyframes, @font-face, @import, @charset)
        if bytes[i] == b'@' {
            let at_start = i;
            while i < len && bytes[i] != b'{' && bytes[i] != b';' {
                i += 1;
            }
            if i < len && bytes[i] == b';' {
                i += 1;
                continue;
            }
            if i < len && bytes[i] == b'{' {
                let header = cleaned[at_start..i].trim();
                let inner_start = i + 1;
                let mut depth = 1usize;
                i += 1;
                while i < len && depth > 0 {
                    if bytes[i] == b'{' {
                        depth += 1;
                    } else if bytes[i] == b'}' {
                        depth -= 1;
                    }
                    i += 1;
                }
                let inner_end = if depth == 0 { i.saturating_sub(1) } else { len };

                let header_lower = header.to_ascii_lowercase();
                if let Some(cond_raw) = header_lower.strip_prefix("@media") {
                    let cond = cond_raw.trim();
                    let merged_media = match (active_media, cond.is_empty()) {
                        (Some(parent), false) => Some(format!("{parent} and {cond}")),
                        (Some(parent), true) => Some(parent.to_string()),
                        (None, false) => Some(cond.to_string()),
                        (None, true) => None,
                    };
                    rules.extend(parse_css_with_media(
                        &cleaned[inner_start..inner_end],
                        merged_media.as_deref(),
                        out_keyframes.as_deref_mut(),
                    ));
                } else if let Some(kf_out) = out_keyframes.as_deref_mut()
                    && let Some(kf_name) = header_lower
                        .strip_prefix("@keyframes")
                        .or_else(|| header_lower.strip_prefix("@-webkit-keyframes"))
                    && let Some(kf) = parse_keyframes_body(kf_name, &cleaned[inner_start..inner_end])
                {
                    kf_out.push(kf);
                }
            }
            continue;
        }

        // Normal CSS kuralı: `selector { declarations }`
        let sel_start = i;
        while i < len && bytes[i] != b'{' && bytes[i] != b'}' {
            i += 1;
        }
        if i >= len {
            break;
        }
        if bytes[i] == b'}' {
            i += 1;
            continue;
        }

        let selector = cleaned[sel_start..i].trim().to_lowercase();
        i += 1;

        let decl_start = i;
        let mut depth = 1usize;
        while i < len && depth > 0 {
            if bytes[i] == b'{' {
                depth += 1;
            } else if bytes[i] == b'}' {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            i += 1;
        }
        let decl_end = i;
        if i < len && bytes[i] == b'}' {
            i += 1;
        }

        if !selector.is_empty() {
            let declarations = parse_declarations(&cleaned[decl_start..decl_end]);
            rules.push(CssRule {
                selector,
                declarations,
                media: active_media.map(str::to_string),
            });
        }
    }

    rules
}

/// Satır içi `style="..."` özelliği içindeki CSS bildirimlerini tek başına ayrıştırır.
pub fn parse_inline_declarations(raw: &str) -> Vec<Declaration> {
    if raw.contains("/*") {
        let cleaned = strip_css_comments(raw);
        parse_declarations(&cleaned)
    } else {
        parse_declarations(raw)
    }
}

/// CSS içindeki `@import url(...)` / `@import "..."` yollarını sırayla çıkarır.
pub fn extract_css_imports(raw: &str) -> Vec<String> {
    let cleaned = strip_css_comments(raw);
    let lower = cleaned.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'@' && lower[i..].starts_with("@import") {
            let after_kw = i + "@import".len();
            if after_kw < bytes.len() && bytes[after_kw].is_ascii_alphanumeric() {
                i = after_kw;
                continue;
            }
            let stmt_end = cleaned[after_kw..]
                .find([';', '{'])
                .map_or(cleaned.len(), |off| after_kw + off);
            let stmt = cleaned[after_kw..stmt_end].trim();
            let stmt_lower = stmt.to_ascii_lowercase();
            let extracted = if let Some(u_idx) = stmt_lower.find("url(") {
                let inner_start = u_idx + 4;
                if let Some(close_rel) = stmt[inner_start..].find(')') {
                    let arg = stmt[inner_start..inner_start + close_rel].trim();
                    arg.trim_matches(|c| c == '"' || c == '\'').trim()
                } else {
                    ""
                }
            } else if let Some(q_char) = stmt.chars().find(|c| *c == '"' || *c == '\'') {
                if let Some(s_idx) = stmt.find(q_char) {
                    let after_q = &stmt[s_idx + 1..];
                    after_q.split(q_char).next().unwrap_or("").trim()
                } else {
                    ""
                }
            } else {
                ""
            };
            if !extracted.is_empty() && !extracted.to_ascii_lowercase().starts_with("data:") {
                out.push(extracted.to_string());
            }
            i = stmt_end.saturating_add(1);
            continue;
        }
        i += 1;
    }
    out
}

/// Verilen CSS metnini doğrayarak `CssRule` kutularının listesine çevirir.
/// `/* yorum */` bloklarını temizler, `@media (min-width / max-width) { ... }` iç kurallarını
/// medya koşuluyla çıkarır ve `@keyframes`/`@import` kurallarını güvenle atlar.
pub fn parse_css(raw: &str) -> Vec<CssRule> {
    parse_css_with_media(raw, None, None)
}

/// Hem normal CSS kurallarını hem `@keyframes` animasyon tanımlarını ayrıştırır.
pub fn parse_stylesheet(raw: &str) -> ParsedStylesheet {
    let mut keyframes = Vec::new();
    let rules = parse_css_with_media(raw, None, Some(&mut keyframes));
    ParsedStylesheet { rules, keyframes }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tek_css_kurali_dograma() {
        let css = "h1 { color: red; font-size: 24px; }";
        let kurallar = parse_css(css);

        assert_eq!(kurallar.len(), 1);
        assert_eq!(kurallar[0].selector, "h1");
        assert_eq!(kurallar[0].declarations.len(), 2);

        assert_eq!(
            kurallar[0].declarations[0],
            Declaration {
                property: "color".to_string(),
                value: "red".to_string(),
            }
        );
        assert_eq!(
            kurallar[0].declarations[1],
            Declaration {
                property: "font-size".to_string(),
                value: "24px".to_string(),
            }
        );
    }

    #[test]
    fn test_birden_fazla_css_kurali() {
        let css = "
            body { background: white; }
            p { color: black; }
        ";
        let kurallar = parse_css(css);

        assert_eq!(kurallar.len(), 2);
        assert_eq!(kurallar[0].selector, "body");
        assert_eq!(kurallar[1].selector, "p");
    }

    #[test]
    fn test_yorumlar_ve_media_bloklari_bozmamali() {
        let css = "
            /* Ana sayfa stilleri */
            @import url('foo.css');
            @keyframes fade { from { opacity: 0; } to { opacity: 1; } }
            @media (max-width: 600px) {
                body { background: black; }
                p { font-size: 10px; }
            }
            h1 { color: rgb(15, 23, 42); }
        ";
        let kurallar = parse_css(css);

        assert_eq!(kurallar.len(), 3);
        assert_eq!(kurallar[0].selector, "body");
        assert!(kurallar[0].matches_viewport(500));
        assert!(!kurallar[0].matches_viewport(800));
        assert_eq!(kurallar[2].selector, "h1");
        assert_eq!(kurallar[2].declarations[0].value, "rgb(15, 23, 42)");
        assert!(kurallar[2].matches_viewport(1200));
    }

    #[test]
    fn test_media_min_ve_max_width_eslesmesi() {
        let css = "
            @media screen and (min-width: 600px) and (max-width: 900px) {
                .tablet { color: #2563eb; }
            }
            @media print {
                .yazdir { color: #000000; }
            }
        ";
        let kurallar = parse_css(css);
        assert_eq!(kurallar.len(), 2);

        assert!(!kurallar[0].matches_viewport(599));
        assert!(kurallar[0].matches_viewport(600));
        assert!(kurallar[0].matches_viewport(780));
        assert!(kurallar[0].matches_viewport(900));
        assert!(!kurallar[0].matches_viewport(901));

        assert!(!kurallar[1].matches_viewport(860));
    }

    #[test]
    fn test_parse_inline_declarations() {
        let decls = parse_inline_declarations(
            "/* ic yorum */ color: #1d4ed8; font-size: 15px; display: flex;",
        );
        assert_eq!(decls.len(), 3);
        assert_eq!(decls[0].property, "color");
        assert_eq!(decls[0].value, "#1d4ed8");
        assert_eq!(decls[2].property, "display");
        assert_eq!(decls[2].value, "flex");
    }

    #[test]
    fn test_v052_css_import_url_cikarma() {
        let css = r#"
            /* @import url('yorumlu-atlanmali.css'); */
            @import url('base/reset.css');
            @import "theme/dark.css";
            @import url("/styles/print.css") screen;
            @import url("data:text/css,body{}");
            body { color: #0f172a; }
        "#;
        let imports = extract_css_imports(css);
        assert_eq!(
            imports,
            vec![
                "base/reset.css".to_string(),
                "theme/dark.css".to_string(),
                "/styles/print.css".to_string(),
            ]
        );
    }

    #[test]
    fn test_v070_keyframes_ve_selection_ayristirma() {
        let css = r#"
            @keyframes nabiz {
                from { opacity: 0.4; transform: scale(0.95); }
                50% { opacity: 1; transform: scale(1.05); }
                to { opacity: 0.4; }
            }
            .kart { transition: opacity 250ms; animation: nabiz 1.2s infinite; }
            ::selection { background-color: #fde047; color: #0f172a; }
        "#;
        let parsed = parse_stylesheet(css);
        assert_eq!(parsed.rules.len(), 2);
        assert_eq!(parsed.rules[1].selector, "::selection");
        assert_eq!(parsed.keyframes.len(), 1);
        assert_eq!(parsed.keyframes[0].name, "nabiz");
        assert_eq!(parsed.keyframes[0].stops.len(), 3);
        assert_eq!(parsed.keyframes[0].stops[0].offset_pct, 0.0);
        assert_eq!(parsed.keyframes[0].stops[1].offset_pct, 50.0);
        assert_eq!(parsed.keyframes[0].stops[2].offset_pct, 100.0);
    }
}
