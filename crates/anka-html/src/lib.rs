// Anka Browser - HTML Ayrıştırıcı ve DOM Ağacı (İstasyon 3)

/// Bir DOM düğümünün (kutunun) türü:
/// HTML'de her şey ya bir Etikettir (Element) VEYA düz bir Yazıdır (Text).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeType {
    // Etiket adı (örneğin: "html", "body", "h1", "p")
    Element(String),

    // Etiketin içindeki düz metin (örneğin: "Merhaba Anka!")
    Text(String),
}

/// DOM Ağacındaki her bir kutuyu (düğümü) temsil eden paket:
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomNode {
    // Bu kutu bir etiket mi yoksa düz yazı mı?
    pub node_type: NodeType,

    // Etiket özellikleri (örneğin: [("href", "https://example.com")])
    pub attributes: Vec<(String, String)>,

    // Bu kutunun içinde bulunan alt kutuların (çocukların) listesi
    pub children: Vec<DomNode>,
}

impl DomNode {
    /// Yeni bir Etiket (Element) kutusu oluşturmak için kısayol fonksiyonu
    pub fn element(tag_name: &str) -> Self {
        DomNode {
            node_type: NodeType::Element(tag_name.to_lowercase()),
            attributes: Vec::new(),
            children: Vec::new(),
        }
    }

    /// Özellikleriyle birlikte yeni bir Etiket (Element) kutusu oluşturur
    pub fn element_with_attrs(tag_name: &str, attributes: Vec<(String, String)>) -> Self {
        DomNode {
            node_type: NodeType::Element(tag_name.to_lowercase()),
            attributes,
            children: Vec::new(),
        }
    }

    /// Yeni bir Düz Yazı (Text) kutusu oluşturmak için kısayol fonksiyonu
    /// İçindeki `&amp;`, `&lt;`, `&gt;`, `&quot;`, `&nbsp;` gibi HTML karakter kodlarını otomatik çözer.
    pub fn text(content: &str) -> Self {
        DomNode {
            node_type: NodeType::Text(decode_html_entities(content)),
            attributes: Vec::new(),
            children: Vec::new(),
        }
    }

    /// Etiketin belirli bir özelliğinin (örn: "href") değerini döner
    pub fn get_attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// Etiketin belirli bir özelliğini (örn: `"style"`) günceller veya yoksa yeni ekler.
    pub fn set_attribute(&mut self, name: &str, value: &str) {
        if let Some((_, v)) = self
            .attributes
            .iter_mut()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
        {
            *v = value.to_string();
        } else {
            self.attributes.push((name.to_lowercase(), value.to_string()));
        }
    }

    /// Etiketten belirtilen özelliği kaldırır (`checked`, `selected` vb.).
    pub fn remove_attribute(&mut self, name: &str) {
        self.attributes.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
    }

    /// Bu düğümün tüm çocuklarını temizleyip içine tek bir düz yazı (`NodeType::Text`) yerleştirir.
    /// JavaScript'teki `element.innerText = "..."` / `textContent = "..."` işleminin karşılığıdır!
    pub fn set_text(&mut self, new_text: &str) {
        self.children.clear();
        self.children.push(DomNode::text(new_text));
    }

    /// Bu düğümün iç HTML içeriğini güvenli şekilde ayrıştırarak çocuk düğümlerle değiştirir (`element.innerHTML = "..."`).
    pub fn set_inner_html(&mut self, raw_html: &str) {
        fn strip_scripts_and_collect(node: DomNode, out: &mut Vec<DomNode>) {
            match node.node_type {
                NodeType::Text(_) => out.push(node),
                NodeType::Element(ref tag) => {
                    if tag == "script" {
                        return;
                    }
                    if matches!(tag.as_str(), "document" | "html" | "body" | "head") {
                        for ch in node.children {
                            strip_scripts_and_collect(ch, out);
                        }
                    } else {
                        let mut clean_child = node;
                        let mut clean_grandchildren = Vec::with_capacity(clean_child.children.len());
                        for ch in clean_child.children {
                            strip_scripts_and_collect(ch, &mut clean_grandchildren);
                        }
                        clean_child.children = clean_grandchildren;
                        out.push(clean_child);
                    }
                }
            }
        }

        let parsed = parse_html(raw_html);
        let mut next_children = Vec::new();
        strip_scripts_and_collect(parsed, &mut next_children);
        self.children = next_children;
    }

    /// Bu düğümün altındaki tüm çocukları HTML metni olarak geri seriler (`element.innerHTML`).
    pub fn get_inner_html(&self) -> String {
        fn escape_attr(s: &str) -> String {
            s.replace('&', "&amp;").replace('"', "&quot;")
        }
        fn escape_text(s: &str) -> String {
            s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        }
        fn write_node(node: &DomNode, out: &mut String) {
            match &node.node_type {
                NodeType::Text(t) => out.push_str(&escape_text(t)),
                NodeType::Element(tag) => {
                    out.push('<');
                    out.push_str(tag);
                    for (k, v) in &node.attributes {
                        out.push(' ');
                        out.push_str(k);
                        out.push_str("=\"");
                        out.push_str(&escape_attr(v));
                        out.push('"');
                    }
                    out.push('>');
                    if matches!(
                        tag.as_str(),
                        "br" | "hr" | "img" | "input" | "meta" | "link" | "source"
                    ) {
                        return;
                    }
                    for ch in &node.children {
                        write_node(ch, out);
                    }
                    out.push_str("</");
                    out.push_str(tag);
                    out.push('>');
                }
            }
        }
        let mut out = String::new();
        for ch in &self.children {
            write_node(ch, &mut out);
        }
        out
    }

    /// Bu düğümün içindeki düz metni okur (JavaScript `element.innerText` okuması için).
    pub fn get_text(&self) -> String {
        let mut out = String::new();
        for child in &self.children {
            match &child.node_type {
                NodeType::Text(t) => out.push_str(t),
                NodeType::Element(_) => out.push_str(&child.get_text()),
            }
        }
        out
    }

    /// DOM ağacında `id="..."` özelliği verilen kimlikle eşleşen düğümü değiştirilebilir (`&mut`)
    /// olarak bulur (`document.getElementById("...")` temel taşı!).
    pub fn find_by_id_mut(&mut self, target_id: &str) -> Option<&mut DomNode> {
        if let NodeType::Element(_) = &self.node_type
            && self
                .get_attribute("id")
                .is_some_and(|v| v.trim() == target_id)
        {
            return Some(self);
        }

        for child in &mut self.children {
            if let Some(found) = child.find_by_id_mut(target_id) {
                return Some(found);
            }
        }
        None
    }

    /// DOM ağacında belirtilen özellik değerine (`data-anka-ref="..."` vb.) sahip düğümü bulur.
    pub fn find_by_attr_mut(&mut self, attr_name: &str, attr_val: &str) -> Option<&mut DomNode> {
        if let NodeType::Element(_) = &self.node_type
            && self
                .get_attribute(attr_name)
                .is_some_and(|v| v.trim() == attr_val)
        {
            return Some(self);
        }
        for child in &mut self.children {
            if let Some(found) = child.find_by_attr_mut(attr_name, attr_val) {
                return Some(found);
            }
        }
        None
    }

    fn matches_simple_selector_with_ancestors(&self, sel: &str, ancestors: &[&DomNode]) -> bool {
        let NodeType::Element(tag_name) = &self.node_type else {
            return false;
        };
        let (base_raw, pseudos) = split_html_top_level_pseudos(sel.trim());
        let mut s = base_raw.trim();
        if s.is_empty() && pseudos.is_empty() {
            return false;
        }
        if !s.is_empty() && s != "*" {
            let mut i = 0usize;
            let bytes = s.as_bytes();
            // Başta etiket adı varsa (`tag#...`, `tag.cls`, `tag[...]`, veya sadece `tag`) oku:
            if !matches!(bytes[0], b'#' | b'.' | b'[') {
                while i < bytes.len() && !matches!(bytes[i], b'#' | b'.' | b'[') {
                    i += 1;
                }
                let expected_tag = &s[..i];
                if expected_tag != "*" && !tag_name.eq_ignore_ascii_case(expected_tag) {
                    return false;
                }
                s = &s[i..];
            }

            let chars: Vec<char> = s.chars().collect();
            let mut pos = 0usize;
            while pos < chars.len() {
                match chars[pos] {
                    '#' => {
                        pos += 1;
                        let start = pos;
                        while pos < chars.len() && !matches!(chars[pos], '#' | '.' | '[') {
                            pos += 1;
                        }
                        let tid: String = chars[start..pos].iter().collect();
                        if tid.is_empty()
                            || !self.get_attribute("id").is_some_and(|v| v.trim() == tid)
                        {
                            return false;
                        }
                    }
                    '.' => {
                        pos += 1;
                        let start = pos;
                        while pos < chars.len() && !matches!(chars[pos], '#' | '.' | '[') {
                            pos += 1;
                        }
                        let tcls: String = chars[start..pos].iter().collect();
                        if tcls.is_empty()
                            || !self
                                .get_attribute("class")
                                .is_some_and(|c| c.split_whitespace().any(|w| w == tcls))
                        {
                            return false;
                        }
                    }
                    '[' => {
                        pos += 1;
                        let start = pos;
                        let mut in_quote = None;
                        while pos < chars.len() {
                            let ch = chars[pos];
                            if let Some(q) = in_quote {
                                if ch == q {
                                    in_quote = None;
                                }
                                pos += 1;
                            } else if ch == '"' || ch == '\'' {
                                in_quote = Some(ch);
                                pos += 1;
                            } else if ch == ']' {
                                break;
                            } else {
                                pos += 1;
                            }
                        }
                        let inner: String = chars[start..pos].iter().collect();
                        if pos < chars.len() && chars[pos] == ']' {
                            pos += 1;
                        }
                        let inner = inner.trim();
                        if let Some((attr_k, raw_v)) = inner.split_once('=') {
                            let key = attr_k.trim();
                            let val = raw_v
                                .trim()
                                .trim_matches('"')
                                .trim_matches('\'');
                            if !self.get_attribute(key).is_some_and(|v| v == val) {
                                return false;
                            }
                        } else if self.get_attribute(inner).is_none() {
                            return false;
                        }
                    }
                    _ => return false,
                }
            }
        }

        for pseudo in pseudos {
            let p = pseudo.trim();
            if let Some(inner) = p.strip_prefix("not(").and_then(|x| x.strip_suffix(')')) {
                if split_selector_commas(inner)
                    .into_iter()
                    .any(|sub| self.matches_simple_selector_with_ancestors(&sub, ancestors))
                {
                    return false;
                }
            } else if let Some(inner) = p.strip_prefix("has(").and_then(|x| x.strip_suffix(')')) {
                if !split_selector_commas(inner)
                    .into_iter()
                    .any(|sub| matches_has_relative_dom(self, ancestors, &sub))
                {
                    return false;
                }
            } else if p.eq_ignore_ascii_case("empty") {
                if self.children.iter().any(|ch| match &ch.node_type {
                    NodeType::Element(_) => true,
                    NodeType::Text(t) => !t.is_empty(),
                }) {
                    return false;
                }
            } else if !p.is_empty() {
                return false;
            }
        }
        true
    }

    fn matches_simple_selector(&self, sel: &str) -> bool {
        self.matches_simple_selector_with_ancestors(sel, &[])
    }

    /// Tekil veya birleşik CSS seçicisinin (`a, b`, `.kapsayici > .ogre`, `.kutu span`)
    /// `ancestors` bağlamı ile bu düğüme uyup uymadığını kontrol eder.
    pub fn matches_selector_with_ancestors(&self, selector: &str, ancestors: &[&DomNode]) -> bool {
        if !matches!(self.node_type, NodeType::Element(ref tag) if !matches!(tag.as_str(), "document" | "#document"))
        {
            return false;
        }
        split_selector_commas(selector)
            .into_iter()
            .any(|part| matches_selector_chain(self, ancestors, &part))
    }

    /// Öğenin verilen CSS seçicisi (`div.kart`, `[data-id="1"]`, `a, button`) ile eşleşip eşleşmediğini kontrol eder (`el.matches(...)`).
    pub fn matches_selector(&self, selector: &str) -> bool {
        self.matches_selector_with_ancestors(selector, &[])
    }

    /// Ağaç içinde `target_id` öğesini ata zinciriyle bulup `selector` ile eşleşip eşleşmediğini döndürür (`el.matches(...)`).
    pub fn node_matches_selector(&self, target_id: &str, selector: &str) -> bool {
        fn walk<'a>(
            node: &'a DomNode,
            target_id: &str,
            selector: &str,
            ancestors: &mut Vec<&'a DomNode>,
        ) -> Option<bool> {
            if node.matches_target(target_id) {
                return Some(node.matches_selector_with_ancestors(selector, ancestors));
            }
            ancestors.push(node);
            for ch in &node.children {
                if let Some(res) = walk(ch, target_id, selector, ancestors) {
                    return Some(res);
                }
            }
            ancestors.pop();
            None
        }
        let mut ancestors = Vec::new();
        walk(self, target_id, selector, &mut ancestors).unwrap_or(false)
    }

    /// `target_id` öğesinin kendisinden başlayarak yukarı ata zincirinde `selector` ile eşleşen en yakın öğenin
    /// kararlı DOM referansını döndürür (`el.closest(...)`).
    pub fn find_closest_selector_ref(
        &mut self,
        target_id: &str,
        selector: &str,
        counter: &mut usize,
    ) -> Option<String> {
        fn find_path(node: &DomNode, target_id: &str, path: &mut Vec<usize>) -> bool {
            if node.matches_target(target_id) {
                return true;
            }
            for (idx, child) in node.children.iter().enumerate() {
                path.push(idx);
                if find_path(child, target_id, path) {
                    return true;
                }
                path.pop();
            }
            false
        }

        let mut path: Vec<usize> = Vec::new();
        let found_at_root = self.matches_target(target_id);
        if !found_at_root && !find_path(self, target_id, &mut path) {
            return None;
        }

        let matched_depth = {
            let mut nodes_along_path: Vec<&DomNode> = Vec::with_capacity(path.len() + 1);
            let mut cursor: &DomNode = self;
            nodes_along_path.push(cursor);
            for &idx in &path {
                cursor = cursor.children.get(idx)?;
                nodes_along_path.push(cursor);
            }
            (0..nodes_along_path.len()).rev().find(|&depth| {
                let cand = nodes_along_path[depth];
                cand.matches_selector_with_ancestors(selector, &nodes_along_path[..depth])
            })?
        };

        let target = descend_node_mut(self, &path[..matched_depth])?;
        Some(target.ensure_element_ref(counter))
    }

    /// CSS seçiciyle (`#id`, `.class`, `tag`, `tag.class`, `[attr]`, `.a > .b`, `.a .b`) eşleşen ilk düğümü bulur (`document.querySelector`).
    pub fn find_by_selector_mut(&mut self, selector: &str) -> Option<&mut DomNode> {
        let sel = selector.trim();
        if sel.is_empty() {
            return None;
        }
        fn find_match_path<'a>(
            node: &'a DomNode,
            sel: &str,
            ancestors: &mut Vec<&'a DomNode>,
            path: &mut Vec<usize>,
        ) -> bool {
            if node.matches_selector_with_ancestors(sel, ancestors) {
                return true;
            }
            ancestors.push(node);
            for (idx, child) in node.children.iter().enumerate() {
                path.push(idx);
                if find_match_path(child, sel, ancestors, path) {
                    return true;
                }
                path.pop();
            }
            ancestors.pop();
            false
        }
        let mut ancestors = Vec::new();
        let mut path = Vec::new();
        if !find_match_path(self, sel, &mut ancestors, &mut path) {
            return None;
        }
        let target = descend_node_mut(self, &path)?;
        Some(target)
    }

    /// CSS seçiciyle eşleşen tüm öğeler için kararlı DOM referansları üretir (`document.querySelectorAll`).
    pub fn collect_selector_refs(
        &mut self,
        selector: &str,
        counter: &mut usize,
        out: &mut Vec<String>,
    ) {
        let sel = selector.trim();
        if sel.is_empty() {
            return;
        }
        fn collect_paths<'a>(
            node: &'a DomNode,
            sel: &str,
            ancestors: &mut Vec<&'a DomNode>,
            cur_path: &mut Vec<usize>,
            paths: &mut Vec<Vec<usize>>,
        ) {
            if node.matches_selector_with_ancestors(sel, ancestors) {
                paths.push(cur_path.clone());
            }
            ancestors.push(node);
            for (idx, child) in node.children.iter().enumerate() {
                cur_path.push(idx);
                collect_paths(child, sel, ancestors, cur_path, paths);
                cur_path.pop();
            }
            ancestors.pop();
        }
        let paths = {
            let mut ancestors = Vec::new();
            let mut cur_path = Vec::new();
            let mut paths = Vec::new();
            collect_paths(self, sel, &mut ancestors, &mut cur_path, &mut paths);
            paths
        };
        for path in paths {
            if let Some(target) = descend_node_mut(self, &path) {
                out.push(target.ensure_element_ref(counter));
            }
        }
    }

    /// Bu element düğümü için kararlı JS referansı (`id`, `created:...` veya `qsa:...`) döndürür; yoksa atar.
    pub fn ensure_element_ref(&mut self, counter: &mut usize) -> String {
        if let Some(id) = self.get_attribute("id").filter(|v| !v.trim().is_empty()) {
            return id.trim().to_string();
        }
        if let Some(uid) = self
            .get_attribute("data-anka-ref")
            .filter(|v| !v.trim().is_empty())
        {
            return format!("created:{uid}");
        }
        if let Some(qref) = self
            .get_attribute("data-anka-qsa")
            .filter(|v| !v.trim().is_empty())
        {
            return format!("qsa:{qref}");
        }
        *counter += 1;
        let qid = format!("_qsa_{counter}");
        self.set_attribute("data-anka-qsa", &qid);
        format!("qsa:{qid}")
    }

    /// Düğümün sığ veya derin (`deep`) taze bir kopyasını üretir; iç takip kimliklerini yeniler.
    pub fn clone_subtree_fresh(&self, deep: bool, uid_alloc: &mut usize) -> DomNode {
        let mut cloned_attrs = Vec::with_capacity(self.attributes.len());
        let mut had_created_ref = false;
        for (k, v) in &self.attributes {
            if k == "data-anka-qsa" {
                continue;
            }
            if k == "data-anka-ref" {
                *uid_alloc += 1;
                cloned_attrs.push((k.clone(), format!("__anka_c_{uid_alloc}")));
                had_created_ref = true;
            } else {
                cloned_attrs.push((k.clone(), v.clone()));
            }
        }
        if !had_created_ref && matches!(self.node_type, NodeType::Element(_)) {
            *uid_alloc += 1;
            cloned_attrs.push(("data-anka-ref".to_string(), format!("__anka_c_{uid_alloc}")));
        }
        let cloned_children = if deep {
            self.children
                .iter()
                .map(|c| c.clone_subtree_fresh(true, uid_alloc))
                .collect()
        } else {
            Vec::new()
        };
        DomNode {
            node_type: self.node_type.clone(),
            attributes: cloned_attrs,
            children: cloned_children,
        }
    }

    /// `target_id` öğesinin ileri (`nextElementSibling`) veya geri (`previousElementSibling`) kardeşini bulur.
    pub fn sibling_ref(
        &mut self,
        target_id: &str,
        forward: bool,
        counter: &mut usize,
    ) -> Option<String> {
        if let Some(idx) = self.children.iter().position(|c| c.matches_target(target_id)) {
            let sibling_opt = if forward {
                self.children[(idx + 1)..]
                    .iter_mut()
                    .find(|c| matches!(c.node_type, NodeType::Element(_)))
            } else {
                self.children[..idx]
                    .iter_mut()
                    .rev()
                    .find(|c| matches!(c.node_type, NodeType::Element(_)))
            };
            return sibling_opt.map(|sib| sib.ensure_element_ref(counter));
        }
        for child in &mut self.children {
            if let Some(found) = child.sibling_ref(target_id, forward, counter) {
                return Some(found);
            }
        }
        None
    }

    /// `target_id` öğesinin ebeveyn element referansını (`parentElement` / `parentNode`) döndürür.
    pub fn parent_ref(&mut self, target_id: &str, counter: &mut usize) -> Option<String> {
        if self.children.iter().any(|c| c.matches_target(target_id)) {
            if let NodeType::Element(ref tag) = self.node_type
                && !matches!(tag.as_str(), "document" | "#document")
            {
                return Some(self.ensure_element_ref(counter));
            }
            return None;
        }
        for child in &mut self.children {
            if let Some(found) = child.parent_ref(target_id, counter) {
                return Some(found);
            }
        }
        None
    }

    /// Bir DOM düğümünün `anka-js` referans dizesiyle (`id`, `created:...`, `qsa:...`, `qs:...`) eşleşip eşleşmediğini kontrol eder.
    pub fn matches_target(&self, target_id: &str) -> bool {
        if !matches!(self.node_type, NodeType::Element(_)) {
            return false;
        }
        if let Some(uid) = target_id.strip_prefix("created:") {
            self.get_attribute("data-anka-ref")
                .is_some_and(|v| v.trim() == uid)
        } else if let Some(qref) = target_id.strip_prefix("qsa:") {
            self.get_attribute("data-anka-qsa")
                .is_some_and(|v| v.trim() == qref)
        } else if let Some(sel) = target_id.strip_prefix("qs:") {
            self.matches_simple_selector(sel.trim())
        } else {
            self.get_attribute("id")
                .is_some_and(|v| v.trim() == target_id)
        }
    }

    /// Belirli özelliğe sahip ilk eşleşen alt düğümü DOM ağacından çıkarıp döndürür.
    pub fn take_by_attr(&mut self, attr_name: &str, attr_val: &str) -> Option<DomNode> {
        if let Some(idx) = self.children.iter().position(|c| {
            matches!(c.node_type, NodeType::Element(_))
                && c.get_attribute(attr_name)
                    .is_some_and(|v| v.trim() == attr_val)
        }) {
            return Some(self.children.remove(idx));
        }
        for child in &mut self.children {
            if let Some(taken) = child.take_by_attr(attr_name, attr_val) {
                return Some(taken);
            }
        }
        None
    }

    /// Belirli özelliğe sahip ilk eşleşen alt düğümü DOM ağacından siler (`element.remove()`).
    pub fn remove_by_attr(&mut self, attr_name: &str, attr_val: &str) -> bool {
        self.take_by_attr(attr_name, attr_val).is_some()
    }

    /// Basit CSS seçiciyle eşleşen ilk alt düğümü DOM ağacından çıkarıp döndürür.
    pub fn take_by_selector(&mut self, selector: &str) -> Option<DomNode> {
        let sel = selector.trim();
        if sel.is_empty() {
            return None;
        }
        if let Some(idx) = self
            .children
            .iter()
            .position(|c| c.matches_simple_selector(sel))
        {
            return Some(self.children.remove(idx));
        }
        for child in &mut self.children {
            if let Some(taken) = child.take_by_selector(sel) {
                return Some(taken);
            }
        }
        None
    }

    /// Basit CSS seçiciyle eşleşen ilk alt düğümü DOM ağacından siler (`element.remove()`).
    pub fn remove_by_selector(&mut self, selector: &str) -> bool {
        self.take_by_selector(selector).is_some()
    }
}

/// Etiketin içindeki özellikleri (örn: `a href="Status.html"` veya `div hidden class="x"`) ayrıştırır.
/// Değer almayan mantıksal özellikleri (`hidden`, `disabled`, `checked`) de güvenle destekler!
fn parse_tag_and_attrs(tag_content: &str) -> (String, Vec<(String, String)>) {
    let mut parts = tag_content.splitn(2, char::is_whitespace);
    let tag_name = parts.next().unwrap_or("").to_lowercase();
    let mut attrs = Vec::new();

    if let Some(mut rest) = parts.next() {
        while !rest.is_empty() {
            rest = rest.trim_start();
            if rest.is_empty() {
                break;
            }
            // Bir sonraki boşluk ve `=` konumlarına bak: eğer `=`'den önce boşluk varsa
            // bu değer almayan bir mantıksal özelliktir (örn: `hidden`, `disabled`).
            let next_ws = rest.find(char::is_whitespace);
            let next_eq = rest.find('=');

            match (next_ws, next_eq) {
                (Some(ws), Some(eq)) if ws < eq => {
                    let bool_key = rest[..ws].trim().to_lowercase();
                    if !bool_key.is_empty() {
                        attrs.push((bool_key, String::new()));
                    }
                    rest = &rest[ws..];
                }
                (_, Some(eq_idx)) => {
                    let key = rest[..eq_idx].trim().to_lowercase();
                    let after_eq = rest[eq_idx + 1..].trim_start();
                    if let Some(quote) = after_eq.chars().next().filter(|&c| c == '"' || c == '\'')
                    {
                        let after_quote = &after_eq[1..];
                        if let Some(end_quote) = after_quote.find(quote) {
                            let val = decode_html_entities(&after_quote[..end_quote]);
                            if !key.is_empty() {
                                attrs.push((key, val));
                            }
                            rest = &after_quote[end_quote + 1..];
                            continue;
                        }
                    }
                    let end_val = after_eq.find(char::is_whitespace).unwrap_or(after_eq.len());
                    let val = decode_html_entities(&after_eq[..end_val]);
                    if !key.is_empty() {
                        attrs.push((key, val));
                    }
                    rest = &after_eq[end_val..];
                }
                (Some(ws), None) => {
                    let bool_key = rest[..ws].trim().to_lowercase();
                    if !bool_key.is_empty() {
                        attrs.push((bool_key, String::new()));
                    }
                    rest = &rest[ws..];
                }
                (None, None) => {
                    let bool_key = rest.trim().to_lowercase();
                    if !bool_key.is_empty() {
                        attrs.push((bool_key, String::new()));
                    }
                    break;
                }
            }
        }
    }

    (tag_name, attrs)
}

fn find_ascii_case_insensitive(haystack: &str, needle_lower: &[u8]) -> Option<usize> {
    let h = haystack.as_bytes();
    let nlen = needle_lower.len();
    if nlen == 0 {
        return Some(0);
    }
    if h.len() < nlen {
        return None;
    }
    h.windows(nlen)
        .position(|w| w.eq_ignore_ascii_case(needle_lower))
}

/// Düz HTML metnini okur ve iç içe kutulardan oluşan DOM Ağacına (`DomNode`) dönüştürür.
/// Örnek girdi: "<body><h1>Merhaba</h1><p>Anka</p></body>"
pub fn parse_html(raw: &str) -> DomNode {
    // Masanın üstündeki "Açık Kutular Yığını" (Stack).
    // En altta tüm sayfayı tutan bir "document" (belge) kutusuyla başlıyoruz.
    let mut stack: Vec<DomNode> = vec![DomNode::element("document")];
    let mut kalan = raw;

    while !kalan.is_empty() {
        // 1. DURUM: Metinde '<' (etiket başlangıcı) var mı?
        if let Some(tag_start) = kalan.find('<') {
            // '<' işaretinden önce düz bir yazı varsa (örn: "Merhaba"),
            // onu şu an açık olan en üstteki kutunun içine (children) ekle!
            let onceki_yazi = kalan[..tag_start].trim();
            if !onceki_yazi.is_empty()
                && let Some(acik_kutu) = stack.last_mut()
            {
                acik_kutu.children.push(DomNode::text(onceki_yazi));
            }

            // Şimdi '<' ile '>' arasındaki etiket kısmını bulalım
            kalan = &kalan[tag_start + 1..];

            // HTML Yorumu (`<!-- ... -->`) içindeki `>` işaretlerinin yorumu erken kesmesini önle!
            if kalan.starts_with("!--") {
                if let Some(end_comment) = kalan.find("-->") {
                    kalan = &kalan[end_comment + 3..];
                } else {
                    kalan = "";
                }
                continue;
            }

            let Some(tag_end) = kalan.find('>') else {
                // Eğer '>' kapatılmamışsa (bozuk HTML), döngüyü güvenle bitir
                break;
            };

            let tag_icerigi = kalan[..tag_end].trim();
            kalan = &kalan[tag_end + 1..];

            // Yorum satırı (<!-- ... -->) veya <!DOCTYPE html> ise atla
            if tag_icerigi.starts_with('!') || tag_icerigi.starts_with('?') {
                continue;
            }

            // 2. DURUM: Kapanış Etiketi mi? (Başında '/' varsa, örn: "</h1>" veya "</body>")
            if tag_icerigi.starts_with('/') {
                // Masanın üstünde kapatılacak bir kutu varsa (en alttaki document hariç):
                // Kutuyu yığından al (pop) ve bir alttaki ebeveyn kutunun çocuklarına ekle!
                if stack.len() > 1 {
                    let biten_kutu = stack.pop().unwrap();
                    if let Some(ebeveyn_kutu) = stack.last_mut() {
                        ebeveyn_kutu.children.push(biten_kutu);
                    }
                }
            } else {
                // 3. DURUM: Açılış Etiketi! (Örn: "h1", "body", "p class='ozel'", "br/")
                let kendi_kapanan_mi = tag_icerigi.ends_with('/');
                let temiz_etiket = tag_icerigi.trim_end_matches('/');

                // Etiketin adını ve varsa özelliklerini (örn: href="...") ayrıştır
                let (etiket_adi, ozellikler) = parse_tag_and_attrs(temiz_etiket);

                if etiket_adi.is_empty() {
                    continue;
                }

                // Kendi kendine kapanan (içine çocuk almayan) etiketler: <br>, <img>, <meta>, <source> vb.
                let tekil_etiket = matches!(
                    etiket_adi.as_str(),
                    "area"
                        | "base"
                        | "br"
                        | "col"
                        | "embed"
                        | "hr"
                        | "img"
                        | "input"
                        | "link"
                        | "meta"
                        | "param"
                        | "source"
                        | "track"
                        | "wbr"
                );

                if kendi_kapanan_mi || tekil_etiket {
                    if let Some(acik_kutu) = stack.last_mut() {
                        acik_kutu
                            .children
                            .push(DomNode::element_with_attrs(&etiket_adi, ozellikler));
                    }
                } else {
                    // ÖZEL RAW TEXT KURALI (`<script>` ve `<style>`):
                    // JavaScript (`if (x < 5)`) veya CSS (`div > p`) içindeki `<` / `>` işaretleri
                    // HTML etiketi sanılmasın diye kapanış etiketine kadar tüm ham kodu tek parça al!
                    if etiket_adi == "script" || etiket_adi == "style" || etiket_adi == "textarea" {
                        let close_tag = format!("</{etiket_adi}>");
                        let mut raw_node = DomNode::element_with_attrs(&etiket_adi, ozellikler);
                        if let Some(end_idx) =
                            find_ascii_case_insensitive(kalan, close_tag.as_bytes())
                        {
                            let raw_kod = kalan[..end_idx].trim();
                            if !raw_kod.is_empty() {
                                raw_node.children.push(DomNode {
                                    node_type: NodeType::Text(raw_kod.to_string()),
                                    attributes: Vec::new(),
                                    children: Vec::new(),
                                });
                            }
                            kalan = &kalan[end_idx + close_tag.len()..];
                        } else {
                            let raw_kod = kalan.trim();
                            if !raw_kod.is_empty() {
                                raw_node.children.push(DomNode {
                                    node_type: NodeType::Text(raw_kod.to_string()),
                                    attributes: Vec::new(),
                                    children: Vec::new(),
                                });
                            }
                            kalan = "";
                        }
                        if let Some(acik_kutu) = stack.last_mut() {
                            acik_kutu.children.push(raw_node);
                        }
                    } else {
                        // Normal açılış etiketi (örn: <h1> veya <a href="...">):
                        // Yeni kutuyu aç ve masanın en üstüne koy (içine gelecek yazıları beklesin)
                        stack.push(DomNode::element_with_attrs(&etiket_adi, ozellikler));
                    }
                }
            }
        } else {
            // Hiç '<' kalmadıysa, sona kalan düz yazıyı da açık kutuya ekle ve bitir
            let son_yazi = kalan.trim();
            if !son_yazi.is_empty()
                && let Some(acik_kutu) = stack.last_mut()
            {
                acik_kutu.children.push(DomNode::text(son_yazi));
            }
            break;
        }
    }

    // HATA TOLERANSI (Bozuk HTML Koruması):
    // Eğer siteyi yazan kişi bazı etiketleri kapatmayı unuttuysa,
    // açık kalan tüm kutuları sırayla kapatıp ebeveynlerine bağla!
    while stack.len() > 1 {
        let biten_kutu = stack.pop().unwrap();
        if let Some(ebeveyn_kutu) = stack.last_mut() {
            ebeveyn_kutu.children.push(biten_kutu);
        }
    }

    // En alttaki "document" kutusunu çıkar.
    // Eğer içinde tek bir ana kök etiket (örn: <html> veya <body>) varsa doğrudan onu döndür.
    let mut document = stack.pop().unwrap();
    if document.children.len() == 1 {
        document.children.remove(0)
    } else {
        document
    }
}

/// HTML içindeki özel karakter kodlarını (`&amp;`, `&rsquo;`, `&mdash;`, `&#8217;`, `&#x27;` vb.)
/// gerçek okunabilir Unicode karakterlere dönüştürür.
pub fn decode_html_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;

    while let Some(amp_idx) = rest.find('&') {
        out.push_str(&rest[..amp_idx]);
        let after_amp = &rest[amp_idx + 1..];

        if let Some(semi_idx) = after_amp.find(';').filter(|&idx| idx > 0 && idx <= 12) {
            let entity = &after_amp[..semi_idx];
            if let Some(decoded) = decode_single_entity(entity) {
                out.push_str(&decoded);
                rest = &after_amp[semi_idx + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after_amp;
    }
    out.push_str(rest);
    out
}

fn decode_single_entity(entity: &str) -> Option<String> {
    if let Some(hex) = entity.strip_prefix("#x").or_else(|| entity.strip_prefix("#X")) {
        let code = u32::from_str_radix(hex, 16).ok()?;
        return char::from_u32(code).map(|c| c.to_string());
    }
    if let Some(dec) = entity.strip_prefix('#') {
        let code = dec.parse::<u32>().ok()?;
        return char::from_u32(code).map(|c| c.to_string());
    }

    let s = match entity {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" => " ",
        "rsquo" | "lsquo" => "'",
        "rdquo" | "ldquo" => "\"",
        "mdash" => "—",
        "ndash" => "–",
        "hellip" => "...",
        "copy" => "©",
        "reg" => "®",
        "trade" => "™",
        "laquo" => "«",
        "raquo" => "»",
        "bull" => "•",
        "middot" => "·",
        _ => return None,
    };
    Some(s.to_string())
}

/// DOM ağacındaki `<title>...</title>` etiketinin içindeki sayfa başlığını bulur.
pub fn extract_title(node: &DomNode) -> Option<String> {
    if let NodeType::Element(tag) = &node.node_type
        && tag == "title"
    {
        for child in &node.children {
            if let NodeType::Text(text) = &child.node_type {
                let t = text.trim();
                if !t.is_empty() {
                    return Some(t.to_string());
                }
            }
        }
        return None;
    }

    for child in &node.children {
        if let Some(title) = extract_title(child) {
            return Some(title);
        }
    }
    None
}

/// DOM ağacındaki tüm `<style>...</style>` etiketlerinin içindeki CSS metinlerini toplar.
pub fn extract_styles(node: &DomNode) -> String {
    let mut css = String::new();
    collect_styles(node, &mut css);
    css
}

/// DOM ağacından çıkarılan betik kaynağı (`Inline` veya harici `External(src)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptSource {
    Inline(String),
    External(String),
}

fn is_executable_script_type(node: &DomNode) -> bool {
    let Some(raw) = node.get_attribute("type") else {
        return true;
    };
    let t = raw.trim().to_ascii_lowercase();
    matches!(
        t.as_str(),
        "" | "text/javascript"
            | "application/javascript"
            | "application/x-javascript"
            | "text/ecmascript"
            | "module"
    )
}

/// DOM ağacındaki çalıştırılabilir `<script>` ve `<script src="...">` öğelerini DOM sırasıyla toplar.
pub fn extract_script_sources(node: &DomNode) -> Vec<ScriptSource> {
    let mut out = Vec::new();
    collect_script_sources(node, &mut out);
    out
}

fn collect_script_sources(node: &DomNode, out: &mut Vec<ScriptSource>) {
    if let NodeType::Element(tag) = &node.node_type
        && tag == "script"
    {
        if !is_executable_script_type(node) {
            return;
        }
        if let Some(src) = node.get_attribute("src") {
            let trimmed = src.trim();
            if !trimmed.is_empty() {
                out.push(ScriptSource::External(trimmed.to_string()));
                return;
            }
        }
        for child in &node.children {
            if let NodeType::Text(code) = &child.node_type
                && !code.trim().is_empty()
            {
                out.push(ScriptSource::Inline(code.clone()));
            }
        }
        return;
    }

    for child in &node.children {
        collect_script_sources(child, out);
    }
}

/// DOM ağacındaki tüm `<script>...</script>` bloklarının içindeki JavaScript kaynak kodlarını sırayla toplar.
pub fn extract_scripts(node: &DomNode) -> Vec<String> {
    extract_script_sources(node)
        .into_iter()
        .filter_map(|s| match s {
            ScriptSource::Inline(code) => Some(code),
            ScriptSource::External(_) => None,
        })
        .collect()
}

/// DOM ağacındaki `<link rel="stylesheet" href="...">` etiketlerinin `href` adreslerini toplar.
pub fn extract_stylesheet_links(node: &DomNode) -> Vec<String> {
    let mut links = Vec::new();
    collect_stylesheet_links(node, &mut links);
    links
}

fn collect_stylesheet_links(node: &DomNode, out: &mut Vec<String>) {
    if let NodeType::Element(tag) = &node.node_type
        && tag == "link"
    {
        let is_stylesheet = node
            .get_attribute("rel")
            .is_some_and(|r| r.eq_ignore_ascii_case("stylesheet"));
        if is_stylesheet && let Some(href) = node.get_attribute("href") {
            let trimmed = href.trim();
            if !trimmed.is_empty() {
                out.push(trimmed.to_string());
            }
        }
    }

    for child in &node.children {
        collect_stylesheet_links(child, out);
    }
}

/// DOM ağacındaki `<link rel="icon" href="...">` veya `<link rel="shortcut icon" href="...">` adresini bulur.
pub fn extract_favicon_href(node: &DomNode) -> Option<String> {
    if let NodeType::Element(tag) = &node.node_type
        && tag == "link"
        && let Some(rel) = node.get_attribute("rel")
        && rel
            .split_ascii_whitespace()
            .any(|tok| tok.eq_ignore_ascii_case("icon"))
        && let Some(href) = node.get_attribute("href")
    {
        let trimmed = href.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    for child in &node.children {
        if let Some(found) = extract_favicon_href(child) {
            return Some(found);
        }
    }
    None
}

fn collect_styles(node: &DomNode, out: &mut String) {
    if let NodeType::Element(tag) = &node.node_type
        && tag == "style"
    {
        for child in &node.children {
            if let NodeType::Text(text) = &child.node_type {
                out.push_str(text);
                out.push('\n');
            }
        }
        return;
    }

    for child in &node.children {
        collect_styles(child, out);
    }
}

fn descend_node_mut<'a>(mut cur: &'a mut DomNode, path: &[usize]) -> Option<&'a mut DomNode> {
    for &idx in path {
        cur = cur.children.get_mut(idx)?;
    }
    Some(cur)
}

fn split_html_top_level_pseudos(s: &str) -> (&str, Vec<&str>) {
    let mut pdepth = 0usize;
    let mut bdepth = 0usize;
    let mut in_quote: Option<char> = None;
    let mut colons = Vec::new();
    let mut prev_colon = false;
    for (idx, ch) in s.char_indices() {
        if let Some(q) = in_quote {
            if ch == q {
                in_quote = None;
            }
            prev_colon = false;
            continue;
        }
        match ch {
            '"' | '\'' => in_quote = Some(ch),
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

fn matches_has_relative_dom(anchor: &DomNode, ancestors: &[&DomNode], raw_rel: &str) -> bool {
    let rel = raw_rel.trim();
    if rel.is_empty() {
        return false;
    }
    let (direct_only, sub_sel) = if let Some(rest) = rel.strip_prefix('>') {
        (true, rest.trim())
    } else {
        (false, rel)
    };
    if let Some(rest_sib) = rel.strip_prefix('+') {
        let rest_sel = rest_sib.trim();
        if let Some(parent) = ancestors.last() {
            let elems: Vec<&DomNode> = parent
                .children
                .iter()
                .filter(|c| matches!(c.node_type, NodeType::Element(_)))
                .collect();
            if let Some(pos) = elems.iter().position(|&e| std::ptr::eq(e, anchor))
                && let Some(&next_el) = elems.get(pos + 1)
            {
                return matches_selector_chain(next_el, ancestors, rest_sel);
            }
        }
        return false;
    }
    if let Some(rest_sib) = rel.strip_prefix('~') {
        let rest_sel = rest_sib.trim();
        if let Some(parent) = ancestors.last() {
            let elems: Vec<&DomNode> = parent
                .children
                .iter()
                .filter(|c| matches!(c.node_type, NodeType::Element(_)))
                .collect();
            if let Some(pos) = elems.iter().position(|&e| std::ptr::eq(e, anchor)) {
                return elems[pos + 1..]
                    .iter()
                    .any(|&sib| matches_selector_chain(sib, ancestors, rest_sel));
            }
        }
        return false;
    }

    fn walk_descendants<'a>(
        cur: &'a DomNode,
        sub_sel: &str,
        direct_only: bool,
        rel_ancs: &mut Vec<&'a DomNode>,
    ) -> bool {
        for ch in &cur.children {
            if matches!(ch.node_type, NodeType::Element(_)) {
                if matches_selector_chain(ch, rel_ancs, sub_sel) {
                    return true;
                }
                if !direct_only {
                    rel_ancs.push(ch);
                    if walk_descendants(ch, sub_sel, false, rel_ancs) {
                        return true;
                    }
                    rel_ancs.pop();
                }
            }
        }
        false
    }

    let mut rel_ancs = Vec::new();
    walk_descendants(anchor, sub_sel, direct_only, &mut rel_ancs)
}

/// Virgülle ayrılmış üst düzey seçici parçalarını (`a, b`) tırnak/parantez içini koruyarak böler.
fn split_selector_commas(selector: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut bracket = 0usize;
    let mut paren = 0usize;
    let mut in_quote: Option<char> = None;
    for ch in selector.chars() {
        if let Some(q) = in_quote {
            if ch == q {
                in_quote = None;
            }
            cur.push(ch);
        } else if ch == '"' || ch == '\'' {
            in_quote = Some(ch);
            cur.push(ch);
        } else if ch == '[' {
            bracket += 1;
            cur.push(ch);
        } else if ch == ']' {
            bracket = bracket.saturating_sub(1);
            cur.push(ch);
        } else if ch == '(' {
            paren += 1;
            cur.push(ch);
        } else if ch == ')' {
            paren = paren.saturating_sub(1);
            cur.push(ch);
        } else if ch == ',' && bracket == 0 && paren == 0 {
            let t = cur.trim().to_string();
            if !t.is_empty() {
                parts.push(t);
            }
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    let t = cur.trim().to_string();
    if !t.is_empty() {
        parts.push(t);
    }
    parts
}

/// Birleştirici (` ` torun veya `>` doğrudan çocuk) zincirini tek seçici parçasına (`part`) göre eşleştirir.
fn matches_selector_chain(node: &DomNode, ancestors: &[&DomNode], part: &str) -> bool {
    let mut seq: Vec<(bool, String)> = Vec::new(); // (direct_child_of_prev, selector)
    let chars: Vec<char> = part.trim().chars().collect();
    let mut i = 0usize;
    let mut next_direct = false;

    while i < chars.len() {
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        if chars[i] == '>' {
            next_direct = true;
            i += 1;
            continue;
        }
        let start = i;
        let mut bracket = 0usize;
        let mut paren = 0usize;
        let mut in_quote: Option<char> = None;
        while i < chars.len() {
            let ch = chars[i];
            if let Some(q) = in_quote {
                if ch == q {
                    in_quote = None;
                }
                i += 1;
            } else if ch == '"' || ch == '\'' {
                in_quote = Some(ch);
                i += 1;
            } else if ch == '[' {
                bracket += 1;
                i += 1;
            } else if ch == ']' {
                bracket = bracket.saturating_sub(1);
                i += 1;
            } else if ch == '(' {
                paren += 1;
                i += 1;
            } else if ch == ')' {
                paren = paren.saturating_sub(1);
                i += 1;
            } else if bracket == 0 && paren == 0 && (ch.is_whitespace() || ch == '>') {
                break;
            } else {
                i += 1;
            }
        }
        let tok: String = chars[start..i].iter().collect();
        if !tok.is_empty() {
            seq.push((next_direct, tok));
            next_direct = false;
        }
    }

    let Some((_, last_sel)) = seq.last() else {
        return false;
    };
    if !node.matches_simple_selector_with_ancestors(last_sel, ancestors) {
        return false;
    }
    let mut anc_idx = ancestors.len();
    for s_idx in (0..seq.len().saturating_sub(1)).rev() {
        let direct = seq[s_idx + 1].0;
        let wanted = &seq[s_idx].1;
        if direct {
            if anc_idx == 0 {
                return false;
            }
            anc_idx -= 1;
            if !ancestors[anc_idx].matches_simple_selector_with_ancestors(wanted, &ancestors[..anc_idx])
            {
                return false;
            }
        } else {
            let mut found = false;
            while anc_idx > 0 {
                anc_idx -= 1;
                if ancestors[anc_idx]
                    .matches_simple_selector_with_ancestors(wanted, &ancestors[..anc_idx])
                {
                    found = true;
                    break;
                }
            }
            if !found {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_html_agaci_olusturma() {
        let html = "<body><h1>Merhaba Anka!</h1><p>Yerli tarayici</p></body>";
        let kok = parse_html(html);

        // En dış kutu "body" olmalı ve içinde 2 çocuk (h1 ve p) bulunmalı
        assert_eq!(kok.node_type, NodeType::Element("body".to_string()));
        assert_eq!(kok.children.len(), 2);

        // 1. Çocuk: <h1>Merhaba Anka!</h1>
        let h1 = &kok.children[0];
        assert_eq!(h1.node_type, NodeType::Element("h1".to_string()));
        assert_eq!(h1.children.len(), 1);
        assert_eq!(
            h1.children[0].node_type,
            NodeType::Text("Merhaba Anka!".to_string())
        );

        // 2. Çocuk: <p>Yerli tarayici</p>
        let p = &kok.children[1];
        assert_eq!(p.node_type, NodeType::Element("p".to_string()));
        assert_eq!(p.children.len(), 1);
        assert_eq!(
            p.children[0].node_type,
            NodeType::Text("Yerli tarayici".to_string())
        );
    }

    #[test]
    fn test_kapanmamis_bozuk_html_toleransi() {
        // Kapanış etiketleri (</p> ve </div>) unutulmuş bozuk HTML:
        let bozuk_html = "<div><p>Kapanmayan yazi";
        let kok = parse_html(bozuk_html);

        // Motorumuz çökmemeli, otomatik kapatıp ağacı kurmalı!
        assert_eq!(kok.node_type, NodeType::Element("div".to_string()));
        assert_eq!(kok.children.len(), 1);
        assert_eq!(kok.children[0].node_type, NodeType::Element("p".to_string()));
    }

    #[test]
    fn test_link_href_ozelligi_okuma() {
        let html = "<p><a href=\"Status.html\">Durum Sayfasi</a></p>";
        let kok = parse_html(html);

        let link = &kok.children[0];
        assert_eq!(link.node_type, NodeType::Element("a".to_string()));
        assert_eq!(link.get_attribute("href"), Some("Status.html"));
    }

    #[test]
    fn test_style_etiketi_css_cikarma() {
        let html = "<html><head><style>h1 { color: #ff5733; }</style></head><body><h1>Anka</h1></body></html>";
        let kok = parse_html(html);

        let css = extract_styles(&kok);
        assert!(css.contains("h1 { color: #ff5733; }"));
    }

    #[test]
    fn test_html_entity_ve_title_cikarma() {
        let html = "<html><head><title>Anka &amp; Telek</title></head><body><p>A &lt; B &nbsp; &quot;OK&quot;</p></body></html>";
        let kok = parse_html(html);

        assert_eq!(extract_title(&kok), Some("Anka & Telek".to_string()));
        let p_text = &kok.children[1].children[0].children[0].node_type;
        assert_eq!(*p_text, NodeType::Text("A < B   \"OK\"".to_string()));
    }

    #[test]
    fn test_harici_stylesheet_link_cikarma() {
        let html = "<html><head><link rel=\"stylesheet\" href=\"/css/main.css\"></head><body></body></html>";
        let kok = parse_html(html);

        let links = extract_stylesheet_links(&kok);
        assert_eq!(links, vec!["/css/main.css".to_string()]);
    }

    #[test]
    fn test_favicon_link_cikarma() {
        let html = "<html><head><link rel=\"shortcut icon\" href=\"/assets/anka.png\"></head><body></body></html>";
        let kok = parse_html(html);
        assert_eq!(extract_favicon_href(&kok).as_deref(), Some("/assets/anka.png"));

        let html_no = "<html><head><link rel=\"stylesheet\" href=\"/main.css\"></head><body></body></html>";
        assert_eq!(extract_favicon_href(&parse_html(html_no)), None);
    }

    #[test]
    fn test_script_cikarma_ve_dom_id_guncelleme() {
        let html = "<html><body><p id=\"sayac\">0</p><script>if (a < 5) { a = a + 1; }</script></body></html>";
        let mut kok = parse_html(html);

        // `<script>` içindeki `<` işareti HTML etiketi sanılmadan ham JS olarak çıkarılmalı!
        let scripts = extract_scripts(&kok);
        assert_eq!(scripts, vec!["if (a < 5) { a = a + 1; }".to_string()]);

        // `find_by_id_mut` ile `<p id="sayac">` bulunup canlı olarak metni değiştirilebilmeli!
        let node = kok.find_by_id_mut("sayac").expect("sayac bulunmali");
        assert_eq!(node.get_text(), "0");
        node.set_text("42");
        assert_eq!(node.get_text(), "42");
    }

    #[test]
    fn test_sayisal_entity_style_cocuk_secici_ve_hidden_ozelligi() {
        let html = "<html><head><style>div > p { color: green; }</style></head><body><div hidden class=\"gizli\"><p>It&#8217;s &mdash; &ldquo;OK&rdquo; &#x21;</p></div></body></html>";
        let kok = parse_html(html);

        assert!(extract_styles(&kok).contains("div > p { color: green; }"));
        let div = &kok.children[1].children[0];
        assert!(div.get_attribute("hidden").is_some());
        assert_eq!(div.get_attribute("class"), Some("gizli"));
        assert_eq!(div.children[0].get_text(), "It’s — \"OK\" !");
    }

    #[test]
    fn test_dom_dinamik_silme_ve_ozellik_arama() {
        let mut kok = parse_html(
            "<body><ul id=\"liste\"><li data-anka-ref=\"r1\">Bir</li><li class=\"sil\">Iki</li></ul></body>",
        );
        let r1 = kok.find_by_attr_mut("data-anka-ref", "r1").expect("r1 bulunmali");
        assert_eq!(r1.get_text(), "Bir");

        assert!(kok.remove_by_selector(".sil"));
        assert!(kok.find_by_selector_mut(".sil").is_none());
        assert!(kok.remove_by_attr("data-anka-ref", "r1"));
        assert!(kok.find_by_attr_mut("data-anka-ref", "r1").is_none());
    }

    #[test]
    fn test_v043_inner_html_ve_script_filtreleme() {
        let mut kok = parse_html("<html><body><div id=\"kutu\"><p>Eski</p></div></body></html>");
        let kutu = kok.find_by_id_mut("kutu").expect("kutu bulunmali");
        kutu.set_inner_html(
            "<b>Merhaba</b><span class=\"vurgu\">Anka</span><script>alert(1)</script>",
        );

        let cikti = kutu.get_inner_html();
        assert!(cikti.contains("<b>Merhaba</b>"));
        assert!(cikti.contains("<span class=\"vurgu\">Anka</span>"));
        assert!(!cikti.contains("alert"));
        assert!(!cikti.contains("<script"));
        assert_eq!(kutu.children.len(), 2);
    }

    #[test]
    fn test_v048_matches_ve_closest_seciciler() {
        let mut kok = parse_html(
            "<body><section class=\"kart\" data-id=\"42\"><div class=\"ic\"><span id=\"hedef\" class=\"vurgu aktif\">Metin</span></div></section></body>",
        );
        assert!(kok.node_matches_selector("hedef", "span.vurgu.aktif"));
        assert!(kok.node_matches_selector("hedef", ".kart > .ic > span#hedef"));
        assert!(!kok.node_matches_selector("hedef", "button"));

        let mut ctr = 0usize;
        let closest_div = kok
            .find_closest_selector_ref("hedef", ".ic", &mut ctr)
            .expect(".ic bulunmali");
        assert!(closest_div.starts_with("qsa:"));

        let closest_sec = kok
            .find_closest_selector_ref("hedef", "section[data-id=\"42\"]", &mut ctr)
            .expect("section bulunmali");
        assert!(closest_sec.starts_with("qsa:"));
        assert_ne!(closest_div, closest_sec);

        assert!(
            kok.find_closest_selector_ref("hedef", "form.yok", &mut ctr)
                .is_none()
        );
    }

    #[test]
    fn test_html5_void_elements_and_raw_case_insensitive_end() {
        let html = "<html><head><STYLE>p { color: red; }</STYLE><SCRIPT>let a = 1 < 2;</SCRIPT></head><body><picture><source srcset=\"a.webp\"><img src=\"a.jpg\"></picture><p id=\"sonraki\">Gorunur</p></body></html>";
        let kok = parse_html(html);
        assert!(extract_styles(&kok).contains("color: red"));
        assert_eq!(extract_scripts(&kok), vec!["let a = 1 < 2;".to_string()]);
        let body = &kok.children[1];
        assert_eq!(body.children.len(), 2);
        assert_eq!(body.children[1].get_attribute("id"), Some("sonraki"));
    }

    #[test]
    fn test_v052_harici_ve_filtreli_script_cikarma() {
        let html = concat!(
            "<html><head>",
            "<script type=\"application/ld+json\">{\"@type\":\"WebPage\"}</script>",
            "<script src=\"/app.js\"></script>",
            "</head><body>",
            "<script>let n = 1;</script>",
            "<script type=\"module\" src=\"https://cdn.example/mod.js\"></script>",
            "</body></html>"
        );
        let kok = parse_html(html);
        let sources = extract_script_sources(&kok);
        assert_eq!(
            sources,
            vec![
                ScriptSource::External("/app.js".to_string()),
                ScriptSource::Inline("let n = 1;".to_string()),
                ScriptSource::External("https://cdn.example/mod.js".to_string()),
            ]
        );
        assert_eq!(extract_scripts(&kok), vec!["let n = 1;".to_string()]);
    }

    #[test]
    fn test_v070_has_ve_not_secicileri() {
        let mut kok = parse_html(concat!(
            "<div class=\"kart\" id=\"k1\"><span class=\"rozet\">Yeni</span><p>A</p></div>",
            "<div class=\"kart\" id=\"k2\"><p>B</p></div>",
            "<h2 id=\"b1\">Baslik</h2><p id=\"p1\">Sonraki</p>"
        ));
        let mut ctr = 0usize;
        let mut has_rozet = Vec::new();
        kok.collect_selector_refs(".kart:has(> .rozet)", &mut ctr, &mut has_rozet);
        assert_eq!(has_rozet, vec!["k1".to_string()]);

        let mut no_rozet = Vec::new();
        kok.collect_selector_refs(".kart:not(:has(.rozet))", &mut ctr, &mut no_rozet);
        assert_eq!(no_rozet, vec!["k2".to_string()]);

        let mut has_sib = Vec::new();
        kok.collect_selector_refs("h2:has(+ p)", &mut ctr, &mut has_sib);
        assert_eq!(has_sib, vec!["b1".to_string()]);
    }
}
