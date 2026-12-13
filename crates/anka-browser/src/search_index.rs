// Saf Rust Yerel HTML Dizinleme ve Ters Indeks Arama Motoru (`http://anka.local/ara`)
// Gizli (Incognito) sekmeler kesinlikle dizine eklenmez ve diske yazılmaz.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use anka_html::{DomNode, NodeType};

/// Dizinlenmiş tek bir sayfa belgesi
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedPage {
    pub url: String,
    pub title: String,
    pub text: String,
    pub indexed_at_s: u64,
}

/// Arama sonucunda döndürülen eşleşmiş belge özeti
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub url: String,
    pub title: String,
    pub snippet: String,
    pub score: u32,
    pub indexed_at_s: u64,
}

/// Ters indeks tabanlı yerel HTML arama dizini
#[derive(Debug, Clone, Default)]
pub struct LocalSearchIndex {
    docs: HashMap<String, IndexedPage>,
    postings: HashMap<String, HashSet<String>>,
    max_docs: usize,
}

impl LocalSearchIndex {
    pub fn new() -> Self {
        Self {
            docs: HashMap::new(),
            postings: HashMap::new(),
            max_docs: 500,
        }
    }

    pub fn doc_count(&self) -> usize {
        self.docs.len()
    }

    pub fn term_count(&self) -> usize {
        self.postings.len()
    }

    pub fn clear(&mut self) {
        self.docs.clear();
        self.postings.clear();
    }

    /// Sayfa metnini ve başlığını ters indekse işler.
    /// `is_incognito == true` ise kesinlikle dizinlenmez.
    pub fn index_page(
        &mut self,
        url: &str,
        title: &str,
        plain_text: &str,
        is_incognito: bool,
        now_s: u64,
    ) -> bool {
        if is_incognito {
            return false;
        }
        let clean_url = canonical_index_url(url);
        if should_skip_index_url(&clean_url) {
            return false;
        }

        let clean_title: String = title.split_whitespace().collect::<Vec<_>>().join(" ");
        let clean_text = truncate_chars(
            &plain_text.split_whitespace().collect::<Vec<_>>().join(" "),
            4000,
        );
        if clean_title.is_empty() && clean_text.is_empty() {
            return false;
        }

        if self.docs.contains_key(&clean_url) {
            self.remove_url_postings(&clean_url);
        } else if self.max_docs > 0
            && self.docs.len() >= self.max_docs
            && let Some(oldest_url) = self
                .docs
                .iter()
                .min_by_key(|(_, d)| d.indexed_at_s)
                .map(|(u, _)| u.clone())
        {
            self.remove_url_postings(&oldest_url);
            self.docs.remove(&oldest_url);
        }

        let mut tokens: BTreeSet<String> = BTreeSet::new();
        for tok in tokenize_text(&clean_title)
            .into_iter()
            .chain(tokenize_text(&clean_text))
            .chain(tokenize_text(&clean_url))
        {
            tokens.insert(tok);
        }
        for tok in tokens {
            self.postings
                .entry(tok)
                .or_default()
                .insert(clean_url.clone());
        }

        self.docs.insert(
            clean_url.clone(),
            IndexedPage {
                url: clean_url,
                title: clean_title,
                text: clean_text,
                indexed_at_s: now_s,
            },
        );
        true
    }

    /// Ters indeksi kullanarak sorguya uyan belgeleri puanlayıp sıralar.
    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchHit> {
        let q_tokens = tokenize_text(query);
        if q_tokens.is_empty() || limit == 0 {
            return Vec::new();
        }
        let uniq_q: Vec<String> = {
            let mut seen = HashSet::new();
            q_tokens
                .into_iter()
                .filter(|t| seen.insert(t.clone()))
                .collect()
        };

        let mut candidates: HashSet<&str> = HashSet::new();
        for tok in &uniq_q {
            if let Some(urls) = self.postings.get(tok) {
                for u in urls {
                    candidates.insert(u.as_str());
                }
            }
            // Ön ek eşleşmesi için kısa ters indeks taraması (ör. "tasar" -> "tasarim"):
            for (term, urls) in &self.postings {
                if term.len() > tok.len() && term.starts_with(tok.as_str()) {
                    for u in urls {
                        candidates.insert(u.as_str());
                    }
                }
            }
        }

        let folded_phrase = fold_tr_lowercase(query).trim().to_string();
        let mut hits = Vec::with_capacity(candidates.len());
        for url in candidates {
            let Some(doc) = self.docs.get(url) else {
                continue;
            };
            let title_toks = tokenize_text(&doc.title);
            let body_toks = tokenize_text(&doc.text);
            let url_toks = tokenize_text(&doc.url);

            let mut score = 0u32;
            let mut matched_terms = 0usize;
            for q in &uniq_q {
                let t_hits = count_token_or_prefix(&title_toks, q);
                let b_hits = count_token_or_prefix(&body_toks, q);
                let u_hits = count_token_or_prefix(&url_toks, q);
                if t_hits + b_hits + u_hits > 0 {
                    matched_terms += 1;
                    score += (t_hits * 6 + b_hits * 2 + u_hits * 3).min(48) as u32;
                }
            }
            if score == 0 {
                continue;
            }
            if matched_terms == uniq_q.len() && uniq_q.len() > 1 {
                score += 18;
            }
            if !folded_phrase.is_empty()
                && (fold_tr_lowercase(&doc.title).contains(&folded_phrase)
                    || fold_tr_lowercase(&doc.text).contains(&folded_phrase))
            {
                score += 20;
            }

            let snippet = build_snippet(&doc.text, &uniq_q);
            hits.push(SearchHit {
                url: doc.url.clone(),
                title: if doc.title.is_empty() {
                    doc.url.clone()
                } else {
                    doc.title.clone()
                },
                snippet,
                score,
                indexed_at_s: doc.indexed_at_s,
            });
        }

        hits.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| b.indexed_at_s.cmp(&a.indexed_at_s))
                .then_with(|| a.url.cmp(&b.url))
        });
        hits.truncate(limit);
        hits
    }

    pub fn save_to_file(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut out = String::from("# anka-search-index-v1\n");
        let mut sorted: Vec<&IndexedPage> = self.docs.values().collect();
        sorted.sort_by(|a, b| b.indexed_at_s.cmp(&a.indexed_at_s).then_with(|| a.url.cmp(&b.url)));
        for doc in sorted {
            out.push_str(&format!(
                "{}\t{}\t{}\t{}\n",
                doc.indexed_at_s,
                escape_tsv(&doc.url),
                escape_tsv(&doc.title),
                escape_tsv(&doc.text)
            ));
        }
        std::fs::write(path, out).map_err(|e| e.to_string())
    }

    pub fn load_from_file(path: &Path) -> Self {
        let mut idx = Self::new();
        let Ok(raw) = std::fs::read_to_string(path) else {
            return idx;
        };
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let parts: Vec<&str> = line.splitn(4, '\t').collect();
            if parts.len() != 4 {
                continue;
            }
            let ts = parts[0].trim().parse::<u64>().unwrap_or(0);
            let url = unescape_tsv(parts[1]);
            let title = unescape_tsv(parts[2]);
            let text = unescape_tsv(parts[3]);
            idx.index_page(&url, &title, &text, false, ts);
        }
        idx
    }

    fn remove_url_postings(&mut self, url: &str) {
        self.postings.retain(|_, urls| {
            urls.remove(url);
            !urls.is_empty()
        });
    }
}

/// DOM ağacından `<script>`, `<style>`, `<noscript>`, `<template>` hariç düz metni çıkarır.
pub fn extract_dom_plain_text(dom: &DomNode, max_chars: usize) -> String {
    fn walk(node: &DomNode, out: &mut String, max_chars: usize) {
        if out.chars().count() >= max_chars {
            return;
        }
        match &node.node_type {
            NodeType::Text(t) => {
                let trimmed = t.trim();
                if !trimmed.is_empty() {
                    if !out.is_empty() {
                        out.push(' ');
                    }
                    out.push_str(trimmed);
                }
            }
            NodeType::Element(tag) => {
                if matches!(
                    tag.to_ascii_lowercase().as_str(),
                    "script" | "style" | "noscript" | "template"
                ) {
                    return;
                }
                for ch in &node.children {
                    walk(ch, out, max_chars);
                    if out.chars().count() >= max_chars {
                        break;
                    }
                }
            }
        }
    }
    let mut out = String::new();
    walk(dom, &mut out, max_chars);
    truncate_chars(&out, max_chars)
}

fn canonical_index_url(raw: &str) -> String {
    raw.trim().split('#').next().unwrap_or("").trim().to_string()
}

fn should_skip_index_url(url: &str) -> bool {
    if url.is_empty() {
        return true;
    }
    let low = url.to_ascii_lowercase();
    low.starts_with("javascript:")
        || low.starts_with("data:")
        || low.starts_with("about:")
        || low == "http://anka.local/ara"
        || low.starts_with("http://anka.local/ara?")
        || low == "http://anka.local/ara-temizle"
        || low.ends_with("-temizle")
        || low == "http://anka.local/cokme-testi"
}

fn fold_tr_lowercase(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            'ç' | 'Ç' => out.push('c'),
            'ğ' | 'Ğ' => out.push('g'),
            'ı' | 'İ' => out.push('i'),
            'ö' | 'Ö' => out.push('o'),
            'ş' | 'Ş' => out.push('s'),
            'ü' | 'Ü' => out.push('u'),
            _ => {
                for lc in ch.to_lowercase() {
                    out.push(lc);
                }
            }
        }
    }
    out
}

fn tokenize_text(s: &str) -> Vec<String> {
    let folded = fold_tr_lowercase(s);
    let mut tokens = Vec::new();
    let mut cur = String::new();
    for ch in folded.chars() {
        if ch.is_alphanumeric() {
            cur.push(ch);
        } else if !cur.is_empty() {
            if cur.chars().count() >= 2 {
                tokens.push(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
        }
    }
    if cur.chars().count() >= 2 {
        tokens.push(cur);
    }
    tokens
}

fn count_token_or_prefix(doc_tokens: &[String], q: &str) -> usize {
    doc_tokens
        .iter()
        .filter(|t| t.as_str() == q || t.starts_with(q))
        .count()
}

fn build_snippet(text: &str, query_tokens: &[String]) -> String {
    if text.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = text.chars().collect();
    let total = chars.len();
    if total <= 160 {
        return text.to_string();
    }
    let folded_chars: Vec<char> = fold_tr_lowercase(text).chars().collect();
    let mut start_pos = 0usize;
    'outer: for qt in query_tokens {
        let qchars: Vec<char> = qt.chars().collect();
        if qchars.is_empty() || qchars.len() > folded_chars.len() {
            continue;
        }
        for i in 0..=folded_chars.len() - qchars.len() {
            if folded_chars[i..i + qchars.len()] == qchars[..] {
                start_pos = i.saturating_sub(36);
                break 'outer;
            }
        }
    }
    let end_pos = (start_pos + 150).min(total);
    let mut out = String::new();
    if start_pos > 0 {
        out.push_str("...");
    }
    out.extend(&chars[start_pos..end_pos]);
    if end_pos < total {
        out.push_str("...");
    }
    out
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        s.chars().take(max_chars).collect()
    }
}

fn escape_tsv(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

fn unescape_tsv(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use anka_html::parse_html;

    #[test]
    fn test_v070_yerel_arama_ters_indeks_ve_gizli_sekme_muafiyeti() {
        let mut idx = LocalSearchIndex::new();
        assert!(idx.index_page(
            "https://example.org/rust-motor",
            "Anka Saf Rust Tarayici",
            "HTTP/2 çoklu akis, Canvas 2D çizim ve yerel ters indeks arama motoru.",
            false,
            100,
        ));
        assert!(idx.index_page(
            "https://example.org/hava",
            "Istanbul Hava Durumu",
            "Bugun hava gunesli ve acik.",
            false,
            101,
        ));
        // Gizli sekmeden gelen sayfa kesinlikle dizine girmemeli!
        assert!(!idx.index_page(
            "https://gizli.example.org/sifre",
            "Gizli Kasa",
            "Cok gizli Rust kasa notlari.",
            true,
            102,
        ));
        assert_eq!(idx.doc_count(), 2);

        // Türkçe karakter katlamalı arama ("çizim" -> "cizim")
        let hits = idx.search("cizim ters indeks", 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].url, "https://example.org/rust-motor");
        assert!(hits[0].score > 20);

        // DOM düz metin çıkarma <script>/<style> atlamalı:
        let dom = parse_html(
            "<html><head><style>body{color:red}</style><script>const x = 1;</script></head><body><h1>Merhaba</h1><p>Anka motoru</p></body></html>",
        );
        let plain = extract_dom_plain_text(&dom, 500);
        assert!(plain.contains("Merhaba Anka motoru"), "plain: {plain}");
        assert!(!plain.contains("color:red"));
        assert!(!plain.contains("const x"));

        // Kalıcı TSV diske kaydet / geri yükle:
        let dir = std::env::temp_dir().join("anka_search_idx_test");
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("search_index.tsv");
        idx.save_to_file(&path).unwrap();
        let reloaded = LocalSearchIndex::load_from_file(&path);
        assert_eq!(reloaded.doc_count(), 2);
        assert_eq!(reloaded.search("istanbul", 5).len(), 1);
        assert_eq!(reloaded.search("gizli", 5).len(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
