// Anka Browser - Strict-Transport-Security (HSTS) Deposu ve Otomatik HTTPS Yükseltme (v0.5.5)
// RFC 6797 uyumlu `Strict-Transport-Security: max-age=...; includeSubDomains` başlıklarını ayrıştırır,
// alt alan adı kurallarını çözer ve `http://` isteklerini kalıcı `hsts.tsv` üzerinden `https://`'ye yükseltir.

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anka_url::Url;

const MAX_HSTS_ENTRIES: usize = 2048;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HstsEntry {
    pub expires_epoch: u64,
    pub include_subdomains: bool,
}

#[derive(Debug, Clone, Default)]
pub struct HstsStore {
    entries: HashMap<String, HstsEntry>,
    disk_path: Option<PathBuf>,
}

fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn default_hsts_path() -> Option<PathBuf> {
    if let Ok(appdata) = std::env::var("APPDATA")
        && !appdata.trim().is_empty()
    {
        return Some(PathBuf::from(appdata).join("anka-browser").join("hsts.tsv"));
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return Some(
            PathBuf::from(home)
                .join(".config")
                .join("anka-browser")
                .join("hsts.tsv"),
        );
    }
    None
}

fn is_eligible_host(host: &str) -> bool {
    let lc = host.trim().to_ascii_lowercase();
    if lc.is_empty() || lc == "localhost" || lc == "anka.local" || lc.ends_with(".local") {
        return false;
    }
    let bare = lc.trim_start_matches('[').trim_end_matches(']');
    bare.parse::<IpAddr>().is_err()
}

/// `Strict-Transport-Security` başlık değerinden `(max_age_secs, include_subdomains)` çıkarır.
pub fn parse_hsts_header(header_val: &str) -> Option<(u64, bool)> {
    let mut max_age: Option<u64> = None;
    let mut include_subdomains = false;
    for raw_part in header_val.split(';') {
        let part = raw_part.trim();
        if part.is_empty() {
            continue;
        }
        if part.eq_ignore_ascii_case("includesubdomains") {
            include_subdomains = true;
            continue;
        }
        if let Some((k, v)) = part.split_once('=')
            && k.trim().eq_ignore_ascii_case("max-age")
        {
            let cleaned = v.trim().trim_matches('"').trim_matches('\'');
            if let Ok(secs) = cleaned.parse::<u64>() {
                max_age = Some(secs);
            } else {
                return None;
            }
        }
    }
    max_age.map(|secs| (secs, include_subdomains))
}

impl HstsStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_disk_path(path: PathBuf) -> Self {
        let mut store = Self {
            entries: HashMap::new(),
            disk_path: Some(path.clone()),
        };
        if let Ok(raw) = std::fs::read_to_string(&path) {
            store.load_tsv(&raw);
        }
        store
    }

    pub fn attach_disk_path(&mut self, path: PathBuf) {
        if let Ok(raw) = std::fs::read_to_string(&path) {
            self.load_tsv(&raw);
        }
        self.disk_path = Some(path);
    }

    pub fn load_tsv(&mut self, raw: &str) {
        let now = now_epoch();
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let mut cols = trimmed.split('\t');
            let Some(host) = cols.next().map(|s| s.trim().to_ascii_lowercase()) else {
                continue;
            };
            let Some(exp) = cols.next().and_then(|s| s.trim().parse::<u64>().ok()) else {
                continue;
            };
            let sub = cols.next().is_some_and(|s| s.trim() == "1");
            if is_eligible_host(&host) && exp > now {
                self.entries.insert(
                    host,
                    HstsEntry {
                        expires_epoch: exp,
                        include_subdomains: sub,
                    },
                );
            }
        }
    }

    pub fn serialize_tsv(&self) -> String {
        let now = now_epoch();
        let mut rows: Vec<(&String, &HstsEntry)> = self
            .entries
            .iter()
            .filter(|(_, e)| e.expires_epoch > now)
            .collect();
        rows.sort_by(|a, b| a.0.cmp(b.0));
        let mut out = String::new();
        for (host, entry) in rows {
            out.push_str(&format!(
                "{}\t{}\t{}\n",
                host,
                entry.expires_epoch,
                u8::from(entry.include_subdomains)
            ));
        }
        out
    }

    fn persist(&self) {
        let Some(ref path) = self.disk_path else {
            return;
        };
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(path, self.serialize_tsv());
    }

    pub fn len(&self) -> usize {
        let now = now_epoch();
        self.entries.values().filter(|e| e.expires_epoch > now).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.persist();
    }

    pub fn disk_path(&self) -> Option<&Path> {
        self.disk_path.as_deref()
    }

    /// Yalnızca geçerli `https://` yanıtlarından gelen HSTS talimatını kaydeder veya `max-age=0` ile siler.
    pub fn record_header(&mut self, url: &Url, header_val: &str) -> bool {
        if !url.scheme.eq_ignore_ascii_case("https") {
            return false;
        }
        let host = url.host.trim().to_ascii_lowercase();
        if !is_eligible_host(&host) {
            return false;
        }
        let Some((max_age, include_subdomains)) = parse_hsts_header(header_val) else {
            return false;
        };
        if max_age == 0 {
            let removed = self.entries.remove(&host).is_some();
            if removed {
                self.persist();
            }
            return removed;
        }
        let now = now_epoch();
        let expires_epoch = now.saturating_add(max_age);
        if self.entries.len() >= MAX_HSTS_ENTRIES && !self.entries.contains_key(&host) {
            self.entries.retain(|_, e| e.expires_epoch > now);
            if self.entries.len() >= MAX_HSTS_ENTRIES
                && let Some(oldest_k) = self
                    .entries
                    .iter()
                    .min_by_key(|(_, e)| e.expires_epoch)
                    .map(|(k, _)| k.clone())
            {
                self.entries.remove(&oldest_k);
            }
        }
        self.entries.insert(
            host,
            HstsEntry {
                expires_epoch,
                include_subdomains,
            },
        );
        self.persist();
        true
    }

    /// Verilen alan adının doğrudan veya üst `includeSubDomains` kuralıyla HSTS kapsamında olup olmadığını kontrol eder.
    pub fn is_hsts_host(&self, host: &str) -> bool {
        let lc = host.trim().to_ascii_lowercase();
        if !is_eligible_host(&lc) {
            return false;
        }
        let now = now_epoch();
        if let Some(entry) = self.entries.get(&lc)
            && entry.expires_epoch > now
        {
            return true;
        }
        let mut cursor = lc.as_str();
        while let Some((_, parent)) = cursor.split_once('.') {
            if let Some(entry) = self.entries.get(parent)
                && entry.include_subdomains
                && entry.expires_epoch > now
            {
                return true;
            }
            cursor = parent;
        }
        false
    }

    /// `http://` adresi HSTS politikası kapsamındaysa `https://` şemasına yükseltir.
    pub fn upgrade_url(&self, raw_url: &str) -> String {
        let Ok(parsed) = Url::parse(raw_url.trim()) else {
            return raw_url.to_string();
        };
        if !parsed.scheme.eq_ignore_ascii_case("http") || !self.is_hsts_host(&parsed.host) {
            return raw_url.to_string();
        }
        let port_part = match parsed.port {
            Some(80) | None => String::new(),
            Some(p) => format!(":{p}"),
        };
        let query_part = parsed
            .query
            .as_deref()
            .map_or_else(String::new, |q| format!("?{q}"));
        let frag_part = parsed
            .fragment
            .as_deref()
            .map_or_else(String::new, |f| format!("#{f}"));
        format!(
            "https://{}{}{}{}{}",
            parsed.host, port_part, parsed.path, query_part, frag_part
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hsts_parse_upgrade_subdomains_ve_max_age_zero() {
        let mut store = HstsStore::new();
        let doc_https = Url::parse("https://example.com/giris").unwrap();
        assert!(store.record_header(&doc_https, "max-age=3600; includeSubDomains"));
        assert!(store.is_hsts_host("example.com"));
        assert!(store.is_hsts_host("app.example.com"));
        assert!(!store.is_hsts_host("otherexample.com"));

        assert_eq!(
            store.upgrade_url("http://app.example.com:80/panel?x=1#ust"),
            "https://app.example.com/panel?x=1#ust"
        );
        // http:// uzerinden gelen baslik yoksayilir:
        let doc_http = Url::parse("http://insecure.org/").unwrap();
        assert!(!store.record_header(&doc_http, "max-age=7200"));
        assert!(!store.is_hsts_host("insecure.org"));

        // max-age=0 kaydi kaldirir:
        assert!(store.record_header(&doc_https, "max-age=0"));
        assert!(!store.is_hsts_host("example.com"));
        assert!(!store.is_hsts_host("app.example.com"));
        assert_eq!(
            store.upgrade_url("http://app.example.com/panel"),
            "http://app.example.com/panel"
        );
    }

    #[test]
    fn test_hsts_disk_kaliciligi_ve_ip_filtresi() {
        let base_dir = std::env::temp_dir().join(format!(
            "anka_hsts_test_{}_{}",
            std::process::id(),
            now_epoch()
        ));
        let path = base_dir.join("hsts.tsv");

        let mut store = HstsStore::with_disk_path(path.clone());
        let ip_url = Url::parse("https://127.0.0.1/").unwrap();
        assert!(!store.record_header(&ip_url, "max-age=3600"));

        let site_url = Url::parse("https://secure.example.org/").unwrap();
        assert!(store.record_header(&site_url, "max-age=86400"));

        let reloaded = HstsStore::with_disk_path(path.clone());
        assert!(reloaded.is_hsts_host("secure.example.org"));
        assert!(!reloaded.is_hsts_host("sub.secure.example.org"));

        let _ = std::fs::remove_dir_all(&base_dir);
    }
}
