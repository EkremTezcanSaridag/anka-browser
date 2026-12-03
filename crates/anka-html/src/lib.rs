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

    /// Tek bir DOM öğesinin basit seçici (`#id`, `.class`, `tag`, `tag.class`) ile eşleşip eşleşmediğini kontrol eder.
    fn matches_simple_selector(&self, sel: &str) -> bool {
        let NodeType::Element(tag_name) = &self.node_type else {
            return false;
        };
        if let Some(target_id) = sel.strip_prefix('#') {
            self.get_attribute("id").is_some_and(|v| v.trim() == target_id)
        } else if let Some(target_cls) = sel.strip_prefix('.') {
            self.get_attribute("class")
                .is_some_and(|c| c.split_whitespace().any(|w| w == target_cls))
        } else if let Some((t, cls)) = sel.split_once('.') {
            tag_name.eq_ignore_ascii_case(t)
                && self
                    .get_attribute("class")
                    .is_some_and(|c| c.split_whitespace().any(|w| w == cls))
        } else {
            tag_name.eq_ignore_ascii_case(sel)
        }
    }

    /// Basit CSS seçiciyle (`#id`, `.class`, `tag`, `tag.class`) eşleşen ilk düğümü bulur (`document.querySelector`).
    pub fn find_by_selector_mut(&mut self, selector: &str) -> Option<&mut DomNode> {
        let sel = selector.trim();
        if sel.is_empty() {
            return None;
        }
        if self.matches_simple_selector(sel) {
            return Some(self);
        }

        for child in &mut self.children {
            if let Some(found) = child.find_by_selector_mut(sel) {
                return Some(found);
            }
        }
        None
    }

    /// Basit CSS seçiciyle (`#id`, `.class`, `tag`, `tag.class`) eşleşen tüm öğeler için kararlı DOM referansları üretir (`document.querySelectorAll`).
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
        if self.matches_simple_selector(sel) {
            out.push(self.ensure_element_ref(counter));
        }
        for child in &mut self.children {
            child.collect_selector_refs(sel, counter, out);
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

                // Kendi kendine kapanan (içine çocuk almayan) etiketler: <br>, <img>, <meta> vb.
                let tekil_etiket = matches!(
                    etiket_adi.as_str(),
                    "br" | "hr" | "img" | "meta" | "link" | "input"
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
                        let lower_kalan = kalan.to_lowercase();
                        if let Some(end_idx) = lower_kalan.find(&close_tag) {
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

/// DOM ağacındaki tüm `<script>...</script>` bloklarının içindeki JavaScript kaynak kodlarını sırayla toplar.
pub fn extract_scripts(node: &DomNode) -> Vec<String> {
    let mut scripts = Vec::new();
    collect_scripts(node, &mut scripts);
    scripts
}

fn collect_scripts(node: &DomNode, out: &mut Vec<String>) {
    if let NodeType::Element(tag) = &node.node_type
        && tag == "script"
    {
        for child in &node.children {
            if let NodeType::Text(code) = &child.node_type
                && !code.trim().is_empty()
            {
                out.push(code.clone());
            }
        }
        return;
    }

    for child in &node.children {
        collect_scripts(child, out);
    }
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
}
