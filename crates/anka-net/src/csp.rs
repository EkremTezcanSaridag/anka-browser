// Anka Browser - Temel Content-Security-Policy (CSP) Ayrıştırıcı ve Politika Denetleyicisi (v0.5.4)
// HTTP `Content-Security-Policy` başlıklarından `default-src`, `script-src`, `style-src`,
// `img-src` ve `connect-src` direktiflerini okur ve kaynak yükleme iznini denetler.

use std::collections::HashMap;

use anka_url::Url;

/// Denetlenebilen başlıca CSP yönergeleri:
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CspDirective {
    DefaultSrc,
    ScriptSrc,
    StyleSrc,
    ImgSrc,
    ConnectSrc,
}

impl CspDirective {
    fn from_name(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "default-src" => Some(Self::DefaultSrc),
            "script-src" => Some(Self::ScriptSrc),
            "style-src" => Some(Self::StyleSrc),
            "img-src" => Some(Self::ImgSrc),
            "connect-src" => Some(Self::ConnectSrc),
            _ => None,
        }
    }
}

/// Bir HTTP yanıtından ayrıştırılmış `Content-Security-Policy` kuralları:
/// Birden fazla `Content-Security-Policy` başlığı varsa her katman ayrı değerlendirilir (kesişim).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CspPolicy {
    layers: Vec<HashMap<CspDirective, Vec<String>>>,
}

impl CspPolicy {
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }

    /// HTTP yanıt başlıklarından `Content-Security-Policy` kurallarını çıkarır.
    pub fn from_headers(headers: &[(String, String)]) -> Self {
        let mut policy = Self::empty();
        for (k, v) in headers {
            if !k.eq_ignore_ascii_case("content-security-policy") {
                continue;
            }
            for policy_chunk in v.split(',') {
                policy.merge_policy_str(policy_chunk);
            }
        }
        policy
    }

    /// Tek bir CSP politika metnini (`<meta http-equiv="Content-Security-Policy">` veya başlık parçası) katman olarak ekler.
    pub fn merge_policy_str(&mut self, policy_str: &str) {
        let mut directives: HashMap<CspDirective, Vec<String>> = HashMap::new();
        for dir_part in policy_str.split(';') {
            let tokens: Vec<&str> = dir_part.split_whitespace().collect();
            let Some((first, rest)) = tokens.split_first() else {
                continue;
            };
            if let Some(dir) = CspDirective::from_name(first) {
                let sources: Vec<String> =
                    rest.iter().map(|s| s.to_ascii_lowercase()).collect();
                directives.entry(dir).or_insert(sources);
            }
        }
        if !directives.is_empty() {
            self.layers.push(directives);
        }
    }

    /// Sayfa içi (`<script>...</script>`) betiklerin çalışmasına izin verilip verilmediğini döndürür.
    pub fn allows_inline_script(&self) -> bool {
        self.layers.iter().all(|map| {
            let Some(sources) = map
                .get(&CspDirective::ScriptSrc)
                .or_else(|| map.get(&CspDirective::DefaultSrc))
            else {
                return true;
            };
            sources.iter().any(|s| s == "'unsafe-inline'")
        })
    }

    /// Verilen kaynak türünün (`script-src`, `style-src`, `img-src`, `connect-src`)
    /// `target_url` adresinden yüklenmesine izin verilip verilmediğini kontrol eder.
    pub fn allows_url(&self, directive: CspDirective, target_url: &Url, doc_url: &Url) -> bool {
        self.layers.iter().all(|map| {
            let Some(sources) = map
                .get(&directive)
                .or_else(|| map.get(&CspDirective::DefaultSrc))
            else {
                return true;
            };
            if sources.is_empty() || sources.iter().any(|s| s == "'none'") {
                return false;
            }
            sources.iter().any(|expr| source_matches(expr, target_url, doc_url))
        })
    }

    /// `data:` şemalı alt kaynaklar (ör. SVG/PNG Data URI görseller) için izin kontrolü:
    pub fn allows_data_uri(&self, directive: CspDirective) -> bool {
        self.layers.iter().all(|map| {
            let Some(sources) = map
                .get(&directive)
                .or_else(|| map.get(&CspDirective::DefaultSrc))
            else {
                return true;
            };
            if sources.iter().any(|s| s == "'none'") {
                return false;
            }
            sources.iter().any(|s| s == "*" || s == "data:")
        })
    }
}

fn source_matches(expr: &str, target: &Url, doc: &Url) -> bool {
    let e = expr.trim().to_ascii_lowercase();
    if e == "*" {
        return target.scheme == "http" || target.scheme == "https";
    }
    if e == "'self'" {
        return same_origin(target, doc);
    }
    if let Some(scheme_only) = e.strip_suffix(':')
        && !scheme_only.contains('/')
    {
        return target.scheme.eq_ignore_ascii_case(scheme_only);
    }
    // Şema + host veya çıplak host / wildcard (`https://cdn.example.com`, `*.example.com`)
    let (req_scheme, host_port_part) = if let Some((sc, rest)) = e.split_once("://") {
        (Some(sc), rest)
    } else {
        (None, e.as_str())
    };
    if let Some(sc) = req_scheme
        && !target.scheme.eq_ignore_ascii_case(sc)
    {
        return false;
    }
    let host_port = host_port_part.split('/').next().unwrap_or(host_port_part);
    let (pat_host, pat_port) = match host_port.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) => (h, p.parse::<u16>().ok()),
        _ => (host_port, None),
    };
    if let Some(pp) = pat_port
        && target.effective_port() != Some(pp)
    {
        return false;
    }
    let target_host = target.host.trim().to_ascii_lowercase();
    if let Some(suffix) = pat_host.strip_prefix("*.") {
        target_host == suffix || target_host.ends_with(&format!(".{suffix}"))
    } else {
        !pat_host.is_empty() && target_host == pat_host
    }
}

fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme.eq_ignore_ascii_case(&b.scheme)
        && a.host.eq_ignore_ascii_case(&b.host)
        && a.effective_port() == b.effective_port()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_csp_yonerge_ve_kaynak_denetimi() {
        let doc = Url::parse("https://app.example.com/ana").unwrap();
        let headers = vec![(
            "Content-Security-Policy".to_string(),
            "default-src 'self'; script-src 'self' https://*.cdn.example.com; img-src *; style-src 'self' 'unsafe-inline'; connect-src https://api.example.com:8443"
                .to_string(),
        )];
        let csp = CspPolicy::from_headers(&headers);
        assert!(!csp.allows_inline_script());

        // Aynı köken ve wildcard Alt Alan adı:
        assert!(csp.allows_url(
            CspDirective::ScriptSrc,
            &Url::parse("https://app.example.com/app.js").unwrap(),
            &doc
        ));
        assert!(csp.allows_url(
            CspDirective::ScriptSrc,
            &Url::parse("https://static.cdn.example.com/v1.js").unwrap(),
            &doc
        ));
        assert!(!csp.allows_url(
            CspDirective::ScriptSrc,
            &Url::parse("https://evil.org/hack.js").unwrap(),
            &doc
        ));

        // connect-src port + host eşleşmesi:
        assert!(csp.allows_url(
            CspDirective::ConnectSrc,
            &Url::parse("https://api.example.com:8443/v1").unwrap(),
            &doc
        ));
        assert!(!csp.allows_url(
            CspDirective::ConnectSrc,
            &Url::parse("https://api.example.com/v1").unwrap(),
            &doc
        ));

        // img-src * şeması http/https'e izin verir:
        assert!(csp.allows_url(
            CspDirective::ImgSrc,
            &Url::parse("https://img.other.org/logo.png").unwrap(),
            &doc
        ));
    }

    #[test]
    fn test_csp_none_ve_coklu_baslik_kesisimi() {
        let doc = Url::parse("https://anka.local/sayfa").unwrap();
        let headers = vec![
            (
                "Content-Security-Policy".to_string(),
                "default-src 'self' https://trusted.org".to_string(),
            ),
            (
                "Content-Security-Policy".to_string(),
                "script-src 'none'".to_string(),
            ),
        ];
        let csp = CspPolicy::from_headers(&headers);
        assert!(!csp.allows_inline_script());
        assert!(!csp.allows_url(
            CspDirective::ScriptSrc,
            &Url::parse("https://anka.local/a.js").unwrap(),
            &doc
        ));
        // img-src her iki katmanda da default-src/açık olduğu için first-layer 'self' geçerli:
        assert!(csp.allows_url(
            CspDirective::ImgSrc,
            &Url::parse("https://anka.local/p.png").unwrap(),
            &doc
        ));
    }

    #[test]
    fn test_csp_meta_politika_birlestirme() {
        let doc = Url::parse("https://anka.local/meta").unwrap();
        let headers = vec![(
            "Content-Security-Policy".to_string(),
            "img-src 'self' https://cdn.example.com".to_string(),
        )];
        let mut csp = CspPolicy::from_headers(&headers);
        csp.merge_policy_str("script-src 'none'; img-src 'self'");
        assert!(!csp.allows_url(
            CspDirective::ScriptSrc,
            &Url::parse("https://anka.local/app.js").unwrap(),
            &doc
        ));
        assert!(!csp.allows_url(
            CspDirective::ImgSrc,
            &Url::parse("https://cdn.example.com/pic.png").unwrap(),
            &doc
        ));
        assert!(csp.allows_url(
            CspDirective::ImgSrc,
            &Url::parse("https://anka.local/logo.png").unwrap(),
            &doc
        ));
    }
}
