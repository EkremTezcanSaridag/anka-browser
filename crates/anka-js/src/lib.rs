// Anka Browser - Sıfırdan JavaScript Motoru ve Canlı DOM API (İstasyon 7 - v0.2.7)
// Hiçbir üçüncü parti JS kütüphanesi (V8, QuickJS, Boa vb.) kullanmadan,
// kendi Lexer (sözcük ayrıştırıcı), ifade değerlendirici (expression evaluator),
// fonksiyon ortamı ve DOM köprümüzü saf Rust ile sıfırdan inşa ediyoruz!

use std::collections::{BTreeMap, HashMap};

use anka_html::{DomNode, NodeType};

/// JavaScript dilindeki temel veri tipleri:
#[derive(Debug, Clone, PartialEq)]
pub enum JsValue {
    Number(f64),
    Str(String),
    Bool(bool),
    Null,
    Array(Vec<JsValue>),
    Object(BTreeMap<String, JsValue>),
    /// `document.getElementById("sayac")` çağrısından dönen canlı DOM öğesi referansı!
    ElementRef(String),
    /// `fetch(url).then(res => ...)` callback'ine geçirilen, hem metin hem de `.status`/`.ok`/`.text()`/`.json()` sunan yanıt!
    FetchResponse {
        body: String,
        status: u16,
        status_text: String,
        ok: bool,
    },
    /// `fetch(...)` veya `Promise.resolve(...)` / `Promise.all(...)` sonucu oluşan asenkron söz nesnesi!
    Promise(u64),
    Undefined,
}

impl JsValue {
    /// Bir JavaScript değerini ekranda / metin birleştirmede görünecek yazıya çevirir.
    pub fn to_js_string(&self) -> String {
        match self {
            JsValue::Number(n) => {
                if n.fract() == 0.0 {
                    format!("{}", *n as i64)
                } else {
                    format!("{n}")
                }
            }
            JsValue::Str(s) => s.clone(),
            JsValue::Bool(b) => b.to_string(),
            JsValue::Null => "null".to_string(),
            JsValue::Array(items) => items
                .iter()
                .map(JsValue::to_js_string)
                .collect::<Vec<_>>()
                .join(","),
            JsValue::Object(_) => "[object Object]".to_string(),
            JsValue::ElementRef(id) => format!("[Element #{id}]"),
            JsValue::FetchResponse { body, .. } => body.clone(),
            JsValue::Promise(_) => "[object Promise]".to_string(),
            JsValue::Undefined => "undefined".to_string(),
        }
    }

    /// Bir JavaScript değerinin `if (...)` içinde doğru (`true`) sayılıp sayılmayacağını belirler.
    pub fn is_truthy(&self) -> bool {
        match self {
            JsValue::Bool(b) => *b,
            JsValue::Number(n) => *n != 0.0 && !n.is_nan(),
            JsValue::Str(s) => !s.is_empty(),
            JsValue::Array(_)
            | JsValue::Object(_)
            | JsValue::ElementRef(_)
            | JsValue::FetchResponse { .. }
            | JsValue::Promise(_) => true,
            JsValue::Null | JsValue::Undefined => false,
        }
    }

    /// Sayısal işlemlerde değeri `f64` sayısına çevirir.
    pub fn to_number(&self) -> f64 {
        match self {
            JsValue::Number(n) => *n,
            JsValue::Bool(true) => 1.0,
            JsValue::Bool(false) => 0.0,
            JsValue::Str(s) => s.trim().parse::<f64>().unwrap_or(0.0),
            JsValue::FetchResponse { body, .. } => body.trim().parse::<f64>().unwrap_or(0.0),
            JsValue::Array(items) if items.is_empty() => 0.0,
            JsValue::Array(items) if items.len() == 1 => items[0].to_number(),
            JsValue::Array(_)
            | JsValue::Object(_)
            | JsValue::ElementRef(_)
            | JsValue::Promise(_)
            | JsValue::Null
            | JsValue::Undefined => 0.0,
        }
    }
}

/// Sözcük Ayrıştırıcının (Lexer) ürettiği atomik JavaScript parçacıkları (Token):
#[derive(Debug, Clone, PartialEq)]
enum Token {
    Let,
    Const,
    Var,
    Function,
    If,
    Else,
    Switch,
    Case,
    Default,
    While,
    For,
    Break,
    Continue,
    Return,
    Try,
    Catch,
    Finally,
    Throw,
    True,
    False,
    Null,
    Ident(String),
    Number(f64),
    Str(String),
    Plus,
    Minus,
    Star,
    Slash,
    PlusPlus,
    MinusMinus,
    Eq,
    Arrow,
    EqEq,
    NotEq,
    Bang,
    AndAnd,
    OrOr,
    Lt,
    Le,
    Gt,
    Ge,
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Colon,
    Dot,
    Comma,
    Semicolon,
}

/// Akış kontrolü dönüş durumu (döngülerde `break`/`continue` ve `return` için):
#[derive(Debug, Clone)]
enum LoopFlow {
    Normal(JsValue),
    Return(JsValue),
    Break,
    Continue,
    Throw(JsValue),
}

fn format_thrown_message(val: &JsValue) -> String {
    if let JsValue::Object(map) = val
        && let Some(msg) = map.get("message")
    {
        return msg.to_js_string();
    }
    val.to_js_string()
}

fn wrap_error_object(val: JsValue) -> JsValue {
    if let JsValue::Object(ref map) = val
        && map.contains_key("message")
    {
        return val;
    }
    let mut err_map = BTreeMap::new();
    err_map.insert("name".to_string(), JsValue::Str("Error".to_string()));
    err_map.insert("message".to_string(), JsValue::Str(val.to_js_string()));
    JsValue::Object(err_map)
}

/// Kullanıcı tarafından tanımlanan bir JavaScript fonksiyonu (`function artir() { ... }`):
#[derive(Debug, Clone)]
struct JsFunction {
    params: Vec<String>,
    body: Vec<Token>,
}

/// Ham JavaScript kaynak kodunu token listesine dönüştüren Lexer (Sözcük Ayrıştırıcı):
fn tokenize(src: &str) -> Vec<Token> {
    let chars: Vec<char> = src.chars().collect();
    let len = chars.len();
    let mut i = 0;
    let mut tokens = Vec::new();

    while i < len {
        let ch = chars[i];

        // 1. Boşlukları atla
        if ch.is_whitespace() {
            i += 1;
            continue;
        }

        // 2. Tek satırlık yorum (`// ...`)
        if ch == '/' && i + 1 < len && chars[i + 1] == '/' {
            i += 2;
            while i < len && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }

        // 3. Çok satırlık yorum (`/* ... */`)
        if ch == '/' && i + 1 < len && chars[i + 1] == '*' {
            i += 2;
            while i + 1 < len && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(len);
            continue;
        }

        // 4. Metin sabitleri (`"..."` veya `'...'`)
        if ch == '"' || ch == '\'' {
            let quote = ch;
            i += 1;
            let mut s = String::new();
            while i < len && chars[i] != quote {
                if chars[i] == '\\' && i + 1 < len {
                    i += 1;
                    match chars[i] {
                        'n' => s.push('\n'),
                        't' => s.push('\t'),
                        other => s.push(other),
                    }
                } else {
                    s.push(chars[i]);
                }
                i += 1;
            }
            if i < len {
                i += 1; // Kapanış tırnağını geç
            }
            tokens.push(Token::Str(s));
            continue;
        }

        // 5. Sayılar (`42`, `3.14`)
        if ch.is_ascii_digit() {
            let start = i;
            while i < len && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let num_str: String = chars[start..i].iter().collect();
            let val = num_str.parse::<f64>().unwrap_or(0.0);
            tokens.push(Token::Number(val));
            continue;
        }

        // 6. Anahtar kelimeler ve değişken/fonksiyon adları (`let`, `document`, `sayac`)
        if ch.is_alphabetic() || ch == '_' || ch == '$' {
            let start = i;
            while i < len && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '$') {
                i += 1;
            }
            let ident: String = chars[start..i].iter().collect();
            let tok = match ident.as_str() {
                "let" => Token::Let,
                "const" => Token::Const,
                "var" => Token::Var,
                "function" => Token::Function,
                "if" => Token::If,
                "else" => Token::Else,
                "switch" => Token::Switch,
                "case" => Token::Case,
                "default" => Token::Default,
                "while" => Token::While,
                "for" => Token::For,
                "break" => Token::Break,
                "continue" => Token::Continue,
                "return" => Token::Return,
                "try" => Token::Try,
                "catch" => Token::Catch,
                "finally" => Token::Finally,
                "throw" => Token::Throw,
                "true" => Token::True,
                "false" => Token::False,
                "null" => Token::Null,
                _ => Token::Ident(ident),
            };
            tokens.push(tok);
            continue;
        }

        // 7. Çok karakterli ve tek karakterli operatörler
        match ch {
            '+' => {
                if i + 1 < len && chars[i + 1] == '+' {
                    tokens.push(Token::PlusPlus);
                    i += 2;
                } else {
                    tokens.push(Token::Plus);
                    i += 1;
                }
            }
            '-' => {
                if i + 1 < len && chars[i + 1] == '-' {
                    tokens.push(Token::MinusMinus);
                    i += 2;
                } else {
                    tokens.push(Token::Minus);
                    i += 1;
                }
            }
            '*' => {
                tokens.push(Token::Star);
                i += 1;
            }
            '/' => {
                tokens.push(Token::Slash);
                i += 1;
            }
            '=' => {
                if i + 2 < len && chars[i + 1] == '=' && chars[i + 2] == '=' {
                    tokens.push(Token::EqEq);
                    i += 3;
                } else if i + 1 < len && chars[i + 1] == '=' {
                    tokens.push(Token::EqEq);
                    i += 2;
                } else if i + 1 < len && chars[i + 1] == '>' {
                    tokens.push(Token::Arrow);
                    i += 2;
                } else {
                    tokens.push(Token::Eq);
                    i += 1;
                }
            }
            '!' => {
                if i + 2 < len && chars[i + 1] == '=' && chars[i + 2] == '=' {
                    tokens.push(Token::NotEq);
                    i += 3;
                } else if i + 1 < len && chars[i + 1] == '=' {
                    tokens.push(Token::NotEq);
                    i += 2;
                } else {
                    tokens.push(Token::Bang);
                    i += 1;
                }
            }
            '<' => {
                if i + 1 < len && chars[i + 1] == '=' {
                    tokens.push(Token::Le);
                    i += 2;
                } else {
                    tokens.push(Token::Lt);
                    i += 1;
                }
            }
            '>' => {
                if i + 1 < len && chars[i + 1] == '=' {
                    tokens.push(Token::Ge);
                    i += 2;
                } else {
                    tokens.push(Token::Gt);
                    i += 1;
                }
            }
            '(' => {
                tokens.push(Token::LParen);
                i += 1;
            }
            ')' => {
                tokens.push(Token::RParen);
                i += 1;
            }
            '{' => {
                tokens.push(Token::LBrace);
                i += 1;
            }
            '}' => {
                tokens.push(Token::RBrace);
                i += 1;
            }
            '[' => {
                tokens.push(Token::LBracket);
                i += 1;
            }
            ']' => {
                tokens.push(Token::RBracket);
                i += 1;
            }
            ':' => {
                tokens.push(Token::Colon);
                i += 1;
            }
            '&' => {
                if i + 1 < len && chars[i + 1] == '&' {
                    tokens.push(Token::AndAnd);
                    i += 2;
                } else {
                    i += 1;
                }
            }
            '|' => {
                if i + 1 < len && chars[i + 1] == '|' {
                    tokens.push(Token::OrOr);
                    i += 2;
                } else {
                    i += 1;
                }
            }
            '.' => {
                tokens.push(Token::Dot);
                i += 1;
            }
            ',' => {
                tokens.push(Token::Comma);
                i += 1;
            }
            ';' => {
                tokens.push(Token::Semicolon);
                i += 1;
            }
            _ => {
                // Desteklenmeyen karakterleri çökmeden atla (hata toleransı)
                i += 1;
            }
        }
    }

    tokens
}

/// `setTimeout(callback, delayMs)` veya `setInterval(callback, intervalMs)` zamanlayıcı görevi:
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsTimer {
    pub id: u64,
    pub delay_ms: u64,
    pub code: String,
    pub repeat_ms: Option<u64>,
}

/// `fetch(url).then(callback)` ile kuyruğa alınan asenkron ağ görevi:
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsFetchTask {
    pub promise_id: u64,
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
    pub callback: String,
}

#[derive(Debug, Clone)]
struct JsThenLink {
    callback: String,
    next_promise_id: u64,
}

#[derive(Debug, Clone)]
struct JsPromiseAllWaiter {
    target_promise_id: u64,
    slots: Vec<Option<JsValue>>,
    member_ids: Vec<Option<u64>>,
}

/// Her bir tarayıcı sekmesine ait canlı JavaScript çalışma ortamı (Runtime):
/// Değişkenleri (`let sayac = 0`), fonksiyonları (`function artir() { ... }`),
/// `document.title` güncellemesini ve `console.log(...)` kayıtlarını saklar!
#[derive(Debug, Clone, Default)]
pub struct JsRuntime {
    pub variables: HashMap<String, JsValue>,
    functions: HashMap<String, JsFunction>,
    pub document_title: Option<String>,
    pub logs: Vec<String>,
    /// `document.createElement(...)` ile üretilip henüz `appendChild` bekleyen DOM düğümleri
    pub created_nodes: HashMap<String, DomNode>,
    next_created_id: usize,
    /// `setTimeout(...)` ile bekleyen zamanlayıcı görevleri
    pub pending_timers: Vec<JsTimer>,
    next_timer_id: u64,
    /// `fetch(...)` ile bekleyen ağ istekleri
    pub pending_fetches: Vec<JsFetchTask>,
    next_promise_id: u64,
    resolved_promises: HashMap<u64, JsValue>,
    promise_then_links: HashMap<u64, Vec<JsThenLink>>,
    promise_bridge_targets: HashMap<u64, Vec<u64>>,
    promise_all_waiters: Vec<JsPromiseAllWaiter>,
    /// Origin'e özel kalıcı istemci deposu (`localStorage`)
    pub local_storage: BTreeMap<String, String>,
    /// Sekme ömrüne özel oturum deposu (`sessionStorage`)
    pub session_storage: BTreeMap<String, String>,
    /// Sayfa içinde `localStorage` güncellendiyse diske ve diğer sekmelere yansıtılır
    pub local_storage_dirty: bool,
    /// Sayfa içinde `sessionStorage` güncellendiyse işçi sekme deposu yenilenir
    pub session_storage_dirty: bool,
    /// Olay dinleyicisi `event.preventDefault()` çağırdıysa veya `false` döndürdüyse `true` olur
    pub event_default_prevented: bool,
    /// Yakalanmayan son JS çalışma hatası mesajı (`DevTools` konsol denetimi için)
    pub last_error: Option<String>,
    pending_throw: Option<JsValue>,
}

impl JsRuntime {
    /// Yeni ve boş bir JavaScript çalışma zamanı oluşturur.
    pub fn new() -> Self {
        Self::default()
    }

    /// Bekleyen `setTimeout` veya `fetch` görevi varsa `true` döner (GUI timer döngüsü için).
    pub fn has_pending_async(&self) -> bool {
        !self.pending_timers.is_empty() || !self.pending_fetches.is_empty()
    }

    fn alloc_promise(&mut self) -> u64 {
        self.next_promise_id += 1;
        self.next_promise_id
    }

    fn attach_promise_then(
        &mut self,
        pid: u64,
        cb_code: String,
        dom: &mut DomNode,
    ) -> u64 {
        let next_pid = self.alloc_promise();
        let clean_cb = cb_code.trim().to_string();
        if let Some(resolved_val) = self.resolved_promises.get(&pid).cloned() {
            let ret = if clean_cb.is_empty() {
                resolved_val
            } else {
                self.invoke_callback(&clean_cb, vec![resolved_val], dom)
            };
            self.resolve_promise(next_pid, ret, dom);
            return next_pid;
        }
        if let Some(task) = self
            .pending_fetches
            .iter_mut()
            .find(|t| t.promise_id == pid && t.callback.is_empty())
        {
            task.callback = clean_cb.clone();
        }
        self.promise_then_links
            .entry(pid)
            .or_default()
            .push(JsThenLink {
                callback: clean_cb,
                next_promise_id: next_pid,
            });
        next_pid
    }

    /// Bekleyen bir Promise'i değerle çözer; bağlı `.then(...)` zincirlerini ve `Promise.all` gruplarını tetikler.
    pub fn resolve_promise(&mut self, pid: u64, value: JsValue, dom: &mut DomNode) {
        if let JsValue::Promise(inner_pid) = value {
            if inner_pid != pid {
                if let Some(inner_val) = self.resolved_promises.get(&inner_pid).cloned() {
                    self.resolve_promise(pid, inner_val, dom);
                } else {
                    self.promise_bridge_targets
                        .entry(inner_pid)
                        .or_default()
                        .push(pid);
                }
                return;
            }
            return;
        }

        self.resolved_promises.insert(pid, value.clone());

        if let Some(bridges) = self.promise_bridge_targets.remove(&pid) {
            for target_pid in bridges {
                self.resolve_promise(target_pid, value.clone(), dom);
            }
        }

        if let Some(links) = self.promise_then_links.remove(&pid) {
            for link in links {
                let next_val = if link.callback.is_empty() {
                    value.clone()
                } else {
                    self.invoke_callback(&link.callback, vec![value.clone()], dom)
                };
                self.resolve_promise(link.next_promise_id, next_val, dom);
            }
        }

        let mut completed_groups: Vec<(u64, Vec<JsValue>)> = Vec::new();
        let mut idx = 0usize;
        while idx < self.promise_all_waiters.len() {
            let mut matched = false;
            let waiter = &mut self.promise_all_waiters[idx];
            for (slot_i, mid_opt) in waiter.member_ids.iter().enumerate() {
                if *mid_opt == Some(pid) && waiter.slots[slot_i].is_none() {
                    waiter.slots[slot_i] = Some(value.clone());
                    matched = true;
                }
            }
            if matched && waiter.slots.iter().all(Option::is_some) {
                let done = self.promise_all_waiters.remove(idx);
                let arr = done.slots.into_iter().flatten().collect();
                completed_groups.push((done.target_promise_id, arr));
            } else {
                idx += 1;
            }
        }
        for (group_pid, arr) in completed_groups {
            self.resolve_promise(group_pid, JsValue::Array(arr), dom);
        }
    }

    /// `fetch(...)` ağ yanıtı geldiğinde tekli veya zincirli `.then(...)` / `Promise.all(...)` akışını tamamlar.
    pub fn complete_fetch_task(&mut self, task: &JsFetchTask, resp: JsValue, dom: &mut DomNode) {
        if self.promise_then_links.contains_key(&task.promise_id) || task.callback.trim().is_empty() {
            self.resolve_promise(task.promise_id, resp, dom);
        } else {
            let ret = self.invoke_callback(&task.callback, vec![resp], dom);
            self.resolve_promise(task.promise_id, ret, dom);
        }
    }

    /// Tanımlı fonksiyonu (`name`) verilen argümanlarla çalıştırır (parametreleri geçici bağlayarak).
    fn call_function_by_name(
        &mut self,
        name: &str,
        args: Vec<JsValue>,
        dom: &mut DomNode,
        steps: &mut usize,
    ) -> JsValue {
        let Some(func) = self.functions.get(name).cloned() else {
            return JsValue::Undefined;
        };
        let mut saved = Vec::new();
        for (idx, param) in func.params.iter().enumerate() {
            saved.push((param.clone(), self.variables.get(param).cloned()));
            let arg_val = args.get(idx).cloned().unwrap_or(JsValue::Undefined);
            self.variables.insert(param.clone(), arg_val);
        }
        let mut body_flow = self.exec_block_flow(&func.body, dom, steps);
        for (param, old_val) in saved {
            match old_val {
                Some(v) => {
                    self.variables.insert(param, v);
                }
                None => {
                    self.variables.remove(&param);
                }
            }
        }
        match &mut body_flow {
            LoopFlow::Throw(err) => {
                self.pending_throw = Some(err.clone());
                JsValue::Undefined
            }
            LoopFlow::Normal(v) | LoopFlow::Return(v) => v.clone(),
            LoopFlow::Break | LoopFlow::Continue => JsValue::Undefined,
        }
    }

    /// `fetch(...).then(...)` veya zamanlayıcı dönüşünde geri çağrıyı argümanıyla yürütür.
    pub fn invoke_callback(
        &mut self,
        callback: &str,
        args: Vec<JsValue>,
        dom: &mut DomNode,
    ) -> JsValue {
        let trimmed = callback.trim();
        let bare = trimmed.strip_suffix("()").unwrap_or(trimmed);
        if self.functions.contains_key(bare) {
            let mut steps = 0usize;
            return self.call_function_by_name(bare, args, dom, &mut steps);
        }
        self.eval(trimmed, dom)
    }

    /// DOM olayı (`keydown`, `keyup`, `submit`, vb.) için `event` nesnesini bağlayıp dinleyiciyi yürütür.
    /// Dinleyici `event.preventDefault()` çağırır veya `false` döndürürse `true` döner.
    pub fn invoke_event_handler(
        &mut self,
        event_type: &str,
        handler: &str,
        key: Option<&str>,
        target_value: Option<&str>,
        dom: &mut DomNode,
    ) -> bool {
        let mut ev_map = BTreeMap::new();
        ev_map.insert("type".to_string(), JsValue::Str(event_type.to_string()));
        if let Some(k) = key {
            ev_map.insert("key".to_string(), JsValue::Str(k.to_string()));
        }
        if let Some(v) = target_value {
            ev_map.insert("value".to_string(), JsValue::Str(v.to_string()));
        }
        let ev_obj = JsValue::Object(ev_map);
        let prev_event = self.variables.insert("event".to_string(), ev_obj.clone());
        self.event_default_prevented = false;

        let ret = self.invoke_callback(handler, vec![ev_obj], dom);
        if matches!(ret, JsValue::Bool(false)) {
            self.event_default_prevented = true;
        }

        match prev_event {
            Some(old) => {
                self.variables.insert("event".to_string(), old);
            }
            None => {
                self.variables.remove("event");
            }
        }
        self.event_default_prevented
    }

    /// Belirtilen süre (`elapsed_ms`) dolan bekleyen `setTimeout` ve `setInterval` görevlerini yürütür.
    pub fn tick_timers(&mut self, dom: &mut DomNode, elapsed_ms: u64) -> usize {
        let mut due = Vec::new();
        let mut remaining = Vec::new();
        for mut timer in self.pending_timers.drain(..) {
            if timer.delay_ms <= elapsed_ms {
                if let Some(period) = timer.repeat_ms {
                    remaining.push(JsTimer {
                        id: timer.id,
                        delay_ms: period,
                        code: timer.code.clone(),
                        repeat_ms: Some(period),
                    });
                }
                due.push(timer.code);
            } else {
                timer.delay_ms -= elapsed_ms;
                remaining.push(timer);
            }
        }
        self.pending_timers = remaining;
        let count = due.len();
        for code in due {
            self.invoke_callback(&code, Vec::new(), dom);
        }
        count
    }

    /// `created:...`, `qs:...` veya `#id` referansına karşılık gelen canlı `DomNode`'a erişir.
    fn with_target_node_mut<R>(
        &mut self,
        dom: &mut DomNode,
        target_id: &str,
        f: impl FnOnce(&mut DomNode) -> R,
    ) -> Option<R> {
        if let Some(uid) = target_id.strip_prefix("created:") {
            if let Some(node) = self.created_nodes.get_mut(uid) {
                return Some(f(node));
            }
            return dom.find_by_attr_mut("data-anka-ref", uid).map(f);
        }
        resolve_dom_node(dom, target_id).map(f)
    }

    /// Yeni üretilen veya mevcut canlı DOM ağacında duran düğümü referansına göre ayırıp döndürür.
    fn take_node_by_ref(&mut self, dom: &mut DomNode, node_ref: &str) -> Option<DomNode> {
        if let Some(uid) = node_ref.strip_prefix("created:") {
            self.created_nodes
                .remove(uid)
                .or_else(|| dom.take_by_attr("data-anka-ref", uid))
        } else if let Some(qref) = node_ref.strip_prefix("qsa:") {
            dom.take_by_attr("data-anka-qsa", qref)
        } else if let Some(sel) = node_ref.strip_prefix("qs:") {
            dom.take_by_selector(sel)
        } else {
            dom.take_by_attr("id", node_ref)
        }
    }

    fn edge_element_child_ref(
        &mut self,
        dom: &mut DomNode,
        target_id: &str,
        last: bool,
    ) -> JsValue {
        let mut next_id = self.next_created_id;
        let out = self.with_target_node_mut(dom, target_id, |parent| {
            let mut it = parent
                .children
                .iter_mut()
                .filter(|c| matches!(c.node_type, NodeType::Element(_)));
            let child = if last { it.next_back() } else { it.next() }?;
            if let Some(id) = child.get_attribute("id").filter(|v| !v.trim().is_empty()) {
                return Some(id.trim().to_string());
            }
            if let Some(uid) = child
                .get_attribute("data-anka-ref")
                .filter(|v| !v.trim().is_empty())
            {
                return Some(format!("created:{uid}"));
            }
            if let Some(qref) = child
                .get_attribute("data-anka-qsa")
                .filter(|v| !v.trim().is_empty())
            {
                return Some(format!("qsa:{qref}"));
            }
            next_id += 1;
            let qid = format!("_edge_{next_id}");
            child.set_attribute("data-anka-qsa", &qid);
            Some(format!("qsa:{qid}"))
        });
        self.next_created_id = next_id;
        match out.flatten() {
            Some(r) => JsValue::ElementRef(r),
            None => JsValue::Null,
        }
    }

    /// Bir DOM öğesinden `.innerText`, `.textContent` veya `.value` özelliğini okur.
    fn read_element_prop(
        &mut self,
        dom: &mut DomNode,
        target_id: &str,
        prop: &str,
    ) -> Option<JsValue> {
        match prop {
            "innerText" | "textContent" => {
                let txt = self
                    .with_target_node_mut(dom, target_id, |n| n.get_text())
                    .unwrap_or_default();
                Some(JsValue::Str(txt))
            }
            "innerHTML" => {
                let html = self
                    .with_target_node_mut(dom, target_id, |n| n.get_inner_html())
                    .unwrap_or_default();
                Some(JsValue::Str(html))
            }
            "className" => {
                let cls = self
                    .with_target_node_mut(dom, target_id, |n| {
                        n.get_attribute("class").unwrap_or("").to_string()
                    })
                    .unwrap_or_default();
                Some(JsValue::Str(cls))
            }
            "value" => {
                let val = self
                    .with_target_node_mut(dom, target_id, |n| {
                        if matches!(&n.node_type, NodeType::Element(t) if t.eq_ignore_ascii_case("textarea"))
                        {
                            return n.get_text();
                        }
                        if matches!(&n.node_type, NodeType::Element(t) if t.eq_ignore_ascii_case("select"))
                        {
                            fn read_sel(node: &DomNode) -> Option<String> {
                                if let NodeType::Element(t) = &node.node_type
                                    && t.eq_ignore_ascii_case("option")
                                    && node.get_attribute("selected").is_some()
                                {
                                    return Some(
                                        node.get_attribute("value")
                                            .map(str::to_string)
                                            .unwrap_or_else(|| node.get_text().trim().to_string()),
                                    );
                                }
                                node.children.iter().find_map(read_sel)
                            }
                            fn read_first(node: &DomNode) -> Option<String> {
                                if let NodeType::Element(t) = &node.node_type
                                    && t.eq_ignore_ascii_case("option")
                                {
                                    return Some(
                                        node.get_attribute("value")
                                            .map(str::to_string)
                                            .unwrap_or_else(|| node.get_text().trim().to_string()),
                                    );
                                }
                                node.children.iter().find_map(read_first)
                            }
                            return read_sel(n).or_else(|| read_first(n)).unwrap_or_default();
                        }
                        n.get_attribute("value")
                            .map(str::to_string)
                            .unwrap_or_else(|| n.get_text())
                    })
                    .unwrap_or_default();
                Some(JsValue::Str(val))
            }
            "checked" => {
                let is_chk = self
                    .with_target_node_mut(dom, target_id, |n| n.get_attribute("checked").is_some())
                    .unwrap_or(false);
                Some(JsValue::Bool(is_chk))
            }
            "firstChild" | "firstElementChild" => {
                Some(self.edge_element_child_ref(dom, target_id, false))
            }
            "lastChild" | "lastElementChild" => {
                Some(self.edge_element_child_ref(dom, target_id, true))
            }
            "nextSibling" | "nextElementSibling" => {
                let found = dom.sibling_ref(target_id, true, &mut self.next_created_id);
                Some(found.map_or(JsValue::Null, JsValue::ElementRef))
            }
            "previousSibling" | "previousElementSibling" => {
                let found = dom.sibling_ref(target_id, false, &mut self.next_created_id);
                Some(found.map_or(JsValue::Null, JsValue::ElementRef))
            }
            "parentNode" | "parentElement" => {
                let found = dom.parent_ref(target_id, &mut self.next_created_id);
                Some(found.map_or(JsValue::Null, JsValue::ElementRef))
            }
            _ => None,
        }
    }

    /// Verilen JavaScript kodunu bu sekmenin canlı DOM ağacı (`dom: &mut DomNode`)
    /// üzerinde çalıştırır. DOM'da bir değişiklik yapıldıysa veya kod başarıyla yürütüldüyse
    /// dönen son değeri (`JsValue`) verir.
    pub fn eval(&mut self, code: &str, dom: &mut DomNode) -> JsValue {
        self.pending_throw = None;
        let tokens = tokenize(code);
        let mut steps = 0usize;
        self.exec_block(&tokens, dom, &mut steps)
    }

    /// Bir token bloğunu sırayla çalıştırır. `steps` sayacı sonsuz döngülere karşı güvenlik sınırıdır.
    fn exec_block(&mut self, tokens: &[Token], dom: &mut DomNode, steps: &mut usize) -> JsValue {
        match self.exec_block_flow(tokens, dom, steps) {
            LoopFlow::Normal(v) | LoopFlow::Return(v) => v,
            LoopFlow::Throw(err) => {
                let msg = format_thrown_message(&err);
                self.logs.push(format!("[Hata] {msg}"));
                self.last_error = Some(msg);
                JsValue::Undefined
            }
            LoopFlow::Break | LoopFlow::Continue => JsValue::Undefined,
        }
    }

    fn exec_block_flow(
        &mut self,
        tokens: &[Token],
        dom: &mut DomNode,
        steps: &mut usize,
    ) -> LoopFlow {
        let mut pos = 0;
        let mut last_val = JsValue::Undefined;

        while pos < tokens.len() && *steps < 10_000 {
            *steps += 1;

            match &tokens[pos] {
                Token::Semicolon => {
                    pos += 1;
                }

                // 1. `let x = ...;` / `const x = ...;` / `var x = ...;`
                Token::Let | Token::Const | Token::Var => {
                    pos += 1;
                    if let Some(Token::Ident(name)) = tokens.get(pos).cloned() {
                        pos += 1;
                        let val = if matches!(tokens.get(pos), Some(Token::Eq)) {
                            pos += 1;
                            self.eval_expr(tokens, &mut pos, dom, steps)
                        } else {
                            JsValue::Undefined
                        };
                        if let Some(err) = self.pending_throw.take() {
                            return LoopFlow::Throw(err);
                        }
                        self.variables.insert(name, val.clone());
                        last_val = val;
                    }
                    if matches!(tokens.get(pos), Some(Token::Semicolon)) {
                        pos += 1;
                    }
                }

                // 2. `function ad(p1, p2) { ... }`
                Token::Function => {
                    pos += 1;
                    if let Some(Token::Ident(fn_name)) = tokens.get(pos).cloned() {
                        pos += 1;
                        let mut params = Vec::new();
                        if matches!(tokens.get(pos), Some(Token::LParen)) {
                            pos += 1;
                            while pos < tokens.len() && !matches!(tokens[pos], Token::RParen) {
                                if let Token::Ident(p) = &tokens[pos] {
                                    params.push(p.clone());
                                }
                                pos += 1;
                            }
                            if matches!(tokens.get(pos), Some(Token::RParen)) {
                                pos += 1;
                            }
                        }
                        if matches!(tokens.get(pos), Some(Token::LBrace)) {
                            let body = extract_brace_block(tokens, &mut pos);
                            self.functions.insert(fn_name, JsFunction { params, body });
                        }
                    }
                }

                // 3. `if (kosul) { ... } else { ... }`
                Token::If => {
                    pos += 1;
                    let cond = if matches!(tokens.get(pos), Some(Token::LParen)) {
                        pos += 1;
                        let v = self.eval_expr(tokens, &mut pos, dom, steps);
                        if matches!(tokens.get(pos), Some(Token::RParen)) {
                            pos += 1;
                        }
                        v.is_truthy()
                    } else {
                        false
                    };

                    let then_block = if matches!(tokens.get(pos), Some(Token::LBrace)) {
                        extract_brace_block(tokens, &mut pos)
                    } else {
                        Vec::new()
                    };

                    let else_block = if matches!(tokens.get(pos), Some(Token::Else)) {
                        pos += 1;
                        if matches!(tokens.get(pos), Some(Token::LBrace)) {
                            extract_brace_block(tokens, &mut pos)
                        } else {
                            Vec::new()
                        }
                    } else {
                        Vec::new()
                    };

                    let branch_flow = if cond {
                        self.exec_block_flow(&then_block, dom, steps)
                    } else if !else_block.is_empty() {
                        self.exec_block_flow(&else_block, dom, steps)
                    } else {
                        LoopFlow::Normal(last_val.clone())
                    };
                    match branch_flow {
                        LoopFlow::Normal(v) => last_val = v,
                        other => return other,
                    }
                }

                // 3.5. `while (kosul) { ... }`
                Token::While => {
                    pos += 1;
                    let cond_tokens = extract_paren_block(tokens, &mut pos);
                    let body = extract_brace_block(tokens, &mut pos);
                    while *steps < 10_000 {
                        *steps += 1;
                        let mut cpos = 0;
                        let cond_ok = if cond_tokens.is_empty() {
                            false
                        } else {
                            self.eval_expr(&cond_tokens, &mut cpos, dom, steps)
                                .is_truthy()
                        };
                        if !cond_ok {
                            break;
                        }
                        match self.exec_block_flow(&body, dom, steps) {
                            LoopFlow::Normal(v) => last_val = v,
                            LoopFlow::Continue => {}
                            LoopFlow::Break => break,
                            LoopFlow::Return(v) => return LoopFlow::Return(v),
                            LoopFlow::Throw(err) => return LoopFlow::Throw(err),
                        }
                    }
                }

                // 3.6. `for (baslangic; kosul; artis) { ... }`
                Token::For => {
                    pos += 1;
                    let header_tokens = extract_paren_block(tokens, &mut pos);
                    let body = extract_brace_block(tokens, &mut pos);
                    let (init_toks, cond_toks, step_toks) = split_for_header(&header_tokens);
                    if !init_toks.is_empty() {
                        let _ = self.exec_block_flow(&init_toks, dom, steps);
                    }
                    while *steps < 10_000 {
                        *steps += 1;
                        let cond_ok = if cond_toks.is_empty() {
                            true
                        } else {
                            let mut cpos = 0;
                            self.eval_expr(&cond_toks, &mut cpos, dom, steps)
                                .is_truthy()
                        };
                        if !cond_ok {
                            break;
                        }
                        match self.exec_block_flow(&body, dom, steps) {
                            LoopFlow::Normal(v) => last_val = v,
                            LoopFlow::Continue => {}
                            LoopFlow::Break => break,
                            LoopFlow::Return(v) => return LoopFlow::Return(v),
                            LoopFlow::Throw(err) => return LoopFlow::Throw(err),
                        }
                        if !step_toks.is_empty() {
                            let mut spos = 0;
                            let _ = self.exec_statement_expr(&step_toks, &mut spos, dom, steps);
                            if let Some(err) = self.pending_throw.take() {
                                return LoopFlow::Throw(err);
                            }
                        }
                    }
                }

                // 3.7. `try { ... } catch (err) { ... } finally { ... }`
                Token::Try => {
                    pos += 1;
                    let try_body = extract_brace_block(tokens, &mut pos);
                    let mut catch_param: Option<String> = None;
                    let mut catch_body = Vec::new();
                    if matches!(tokens.get(pos), Some(Token::Catch)) {
                        pos += 1;
                        if matches!(tokens.get(pos), Some(Token::LParen)) {
                            pos += 1;
                            if let Some(Token::Ident(pname)) = tokens.get(pos).cloned() {
                                catch_param = Some(pname);
                            }
                            while pos < tokens.len() && !matches!(tokens[pos], Token::RParen) {
                                pos += 1;
                            }
                            if matches!(tokens.get(pos), Some(Token::RParen)) {
                                pos += 1;
                            }
                        }
                        if matches!(tokens.get(pos), Some(Token::LBrace)) {
                            catch_body = extract_brace_block(tokens, &mut pos);
                        }
                    }
                    let finally_body = if matches!(tokens.get(pos), Some(Token::Finally)) {
                        pos += 1;
                        if matches!(tokens.get(pos), Some(Token::LBrace)) {
                            extract_brace_block(tokens, &mut pos)
                        } else {
                            Vec::new()
                        }
                    } else {
                        Vec::new()
                    };

                    self.pending_throw = None;
                    let mut flow_res = self.exec_block_flow(&try_body, dom, steps);
                    if let Some(pending) = self.pending_throw.take() {
                        flow_res = LoopFlow::Throw(pending);
                    }
                    if let LoopFlow::Throw(err_val) = flow_res {
                        let prev = catch_param.as_ref().and_then(|p| {
                            self.variables
                                .insert(p.clone(), wrap_error_object(err_val.clone()))
                                .map(|old| (p.clone(), old))
                        });
                        flow_res = self.exec_block_flow(&catch_body, dom, steps);
                        if let Some(pending) = self.pending_throw.take() {
                            flow_res = LoopFlow::Throw(pending);
                        }
                        if let Some(ref pname) = catch_param {
                            if let Some((k, old)) = prev {
                                self.variables.insert(k, old);
                            } else {
                                self.variables.remove(pname);
                            }
                        }
                    }
                    if !finally_body.is_empty() {
                        let fin_flow = self.exec_block_flow(&finally_body, dom, steps);
                        if let Some(pending) = self.pending_throw.take() {
                            return LoopFlow::Throw(pending);
                        }
                        if !matches!(fin_flow, LoopFlow::Normal(_)) {
                            return fin_flow;
                        }
                    }
                    match flow_res {
                        LoopFlow::Normal(v) => last_val = v,
                        other => return other,
                    }
                }

                // 3.8. `throw ifade;`
                Token::Throw => {
                    pos += 1;
                    let err_val = self.eval_expr(tokens, &mut pos, dom, steps);
                    return LoopFlow::Throw(err_val);
                }

                Token::Break => {
                    return LoopFlow::Break;
                }

                Token::Continue => {
                    return LoopFlow::Continue;
                }

                // 3.9. `switch (ifade) { case x: ... break; default: ... }`
                Token::Switch => {
                    pos += 1;
                    let disc_tokens = extract_paren_block(tokens, &mut pos);
                    let mut dpos = 0usize;
                    let disc_val = if disc_tokens.is_empty() {
                        JsValue::Undefined
                    } else {
                        self.eval_expr(&disc_tokens, &mut dpos, dom, steps)
                    };
                    if let Some(err) = self.pending_throw.take() {
                        return LoopFlow::Throw(err);
                    }
                    let body = extract_brace_block(tokens, &mut pos);
                    let clauses = split_switch_clauses(&body);

                    let mut matched_idx: Option<usize> = None;
                    let mut default_idx: Option<usize> = None;
                    for (ci, (expr_opt, _)) in clauses.iter().enumerate() {
                        match expr_opt {
                            Some(ctoks) if matched_idx.is_none() => {
                                let mut cpos = 0usize;
                                let cval = self.eval_expr(ctoks, &mut cpos, dom, steps);
                                if let Some(err) = self.pending_throw.take() {
                                    return LoopFlow::Throw(err);
                                }
                                if js_values_equal(&disc_val, &cval) {
                                    matched_idx = Some(ci);
                                }
                            }
                            None if default_idx.is_none() => {
                                default_idx = Some(ci);
                            }
                            _ => {}
                        }
                    }

                    if let Some(start_ci) = matched_idx.or(default_idx) {
                        for (_, clause_body) in &clauses[start_ci..] {
                            if clause_body.is_empty() {
                                continue;
                            }
                            match self.exec_block_flow(clause_body, dom, steps) {
                                LoopFlow::Normal(v) => last_val = v,
                                LoopFlow::Break => break,
                                other @ (LoopFlow::Return(_)
                                | LoopFlow::Continue
                                | LoopFlow::Throw(_)) => return other,
                            }
                        }
                    }
                }

                // 4. `return ifade;`
                Token::Return => {
                    pos += 1;
                    let ret_val = self.eval_expr(tokens, &mut pos, dom, steps);
                    if let Some(err) = self.pending_throw.take() {
                        return LoopFlow::Throw(err);
                    }
                    return LoopFlow::Return(ret_val);
                }

                // 5. İfade veya Atama Deyimi (`x = x + 1;`, `x++;`, `document.getElementById("a").innerText = "Selam";`)
                _ => {
                    last_val = self.exec_statement_expr(tokens, &mut pos, dom, steps);
                    if let Some(err) = self.pending_throw.take() {
                        return LoopFlow::Throw(err);
                    }
                    if matches!(tokens.get(pos), Some(Token::Semicolon)) {
                        pos += 1;
                    }
                }
            }
        }

        LoopFlow::Normal(last_val)
    }

    /// Atamaları (`x = 5`, `x++`, `document.title = ...`, `el.innerText = ...`, `el.style.color = ...`)
    /// veya serbest fonksiyon çağrılarını (`console.log(...)`, `artir()`) yürütür.
    fn exec_statement_expr(
        &mut self,
        tokens: &[Token],
        pos: &mut usize,
        dom: &mut DomNode,
        steps: &mut usize,
    ) -> JsValue {
        // A) Basit değişken artırma/azaltma veya atama: `sayac++`, `sayac--`, `sayac = ...`
        // ve değişken dizi/nesne mutasyonları: `arr.push(...)`, `arr[i] = ...`, `obj.k = ...`
        if let Some(Token::Ident(var_name)) = tokens.get(*pos).cloned() {
            match tokens.get(*pos + 1) {
                Some(Token::PlusPlus) => {
                    *pos += 2;
                    let next_num = self
                        .variables
                        .get(&var_name)
                        .map_or(0.0, JsValue::to_number)
                        + 1.0;
                    let val = JsValue::Number(next_num);
                    self.variables.insert(var_name, val.clone());
                    return val;
                }
                Some(Token::MinusMinus) => {
                    *pos += 2;
                    let next_num = self
                        .variables
                        .get(&var_name)
                        .map_or(0.0, JsValue::to_number)
                        - 1.0;
                    let val = JsValue::Number(next_num);
                    self.variables.insert(var_name, val.clone());
                    return val;
                }
                Some(Token::Eq) => {
                    *pos += 2;
                    let val = self.eval_expr(tokens, pos, dom, steps);
                    self.variables.insert(var_name, val.clone());
                    return val;
                }
                Some(Token::Dot) => {
                    if let (Some(Token::Ident(field)), Some(Token::Eq)) =
                        (tokens.get(*pos + 2).cloned(), tokens.get(*pos + 3))
                        && matches!(self.variables.get(&var_name), Some(JsValue::Object(_)))
                    {
                        *pos += 4;
                        let val = self.eval_expr(tokens, pos, dom, steps);
                        if let Some(JsValue::Object(map)) = self.variables.get_mut(&var_name) {
                            map.insert(field, val.clone());
                        }
                        return val;
                    }
                }
                Some(Token::LBracket) => {
                    let save_idx_pos = *pos;
                    *pos += 2;
                    let key_val = self.eval_expr(tokens, pos, dom, steps);
                    if matches!(tokens.get(*pos), Some(Token::RBracket))
                        && matches!(tokens.get(*pos + 1), Some(Token::Eq))
                    {
                        *pos += 2;
                        let rhs = self.eval_expr(tokens, pos, dom, steps);
                        match self.variables.get_mut(&var_name) {
                            Some(JsValue::Array(items)) => {
                                let idx = key_val.to_number();
                                if idx >= 0.0 {
                                    let ui = idx as usize;
                                    while items.len() <= ui && items.len() < 4096 {
                                        items.push(JsValue::Undefined);
                                    }
                                    if ui < items.len() {
                                        items[ui] = rhs.clone();
                                    }
                                }
                                return rhs;
                            }
                            Some(JsValue::Object(map)) => {
                                map.insert(key_val.to_js_string(), rhs.clone());
                                return rhs;
                            }
                            _ => {}
                        }
                    }
                    *pos = save_idx_pos;
                }
                _ => {}
            }
        }

        // B) `document.title = "..."`
        if let (Some(Token::Ident(obj)), Some(Token::Dot), Some(Token::Ident(prop)), Some(Token::Eq)) =
            (
                tokens.get(*pos),
                tokens.get(*pos + 1),
                tokens.get(*pos + 2),
                tokens.get(*pos + 3),
            )
            && obj == "document"
            && prop == "title"
        {
            *pos += 4;
            let val = self.eval_expr(tokens, pos, dom, steps);
            self.document_title = Some(val.to_js_string());
            return val;
        }

        // C) `document.getElementById("id").innerText = ...` veya `.style.color = ...`
        // veya değişken üzerinden `kutu.innerText = ...` / `kutu.style.color = ...`
        let saved_pos = *pos;
        if let Some(target_id) = self.try_parse_element_target(tokens, pos, dom, steps) {
            // `.innerText = ...` / `.textContent = ...` / `.innerHTML = ...` / `.className = ...`
            if let (Some(Token::Dot), Some(Token::Ident(prop)), Some(Token::Eq)) = (
                tokens.get(*pos),
                tokens.get(*pos + 1),
                tokens.get(*pos + 2),
            ) && (prop == "innerText"
                || prop == "textContent"
                || prop == "innerHTML"
                || prop == "className")
            {
                let prop_name = prop.clone();
                *pos += 3;
                let val = self.eval_expr(tokens, pos, dom, steps);
                let text = val.to_js_string();
                self.with_target_node_mut(dom, &target_id, |node| {
                    if prop_name == "innerHTML" {
                        node.set_inner_html(&text);
                    } else if prop_name == "className" {
                        if text.trim().is_empty() {
                            node.remove_attribute("class");
                        } else {
                            node.set_attribute("class", text.trim());
                        }
                    } else {
                        node.set_text(&text);
                    }
                });
                return val;
            }

            // `.classList.add(...)` / `.remove(...)` / `.toggle(...)`
            if let (Some(Token::Dot), Some(Token::Ident(sub))) =
                (tokens.get(*pos), tokens.get(*pos + 1))
                && sub == "classList"
            {
                *pos += 2;
                return self.eval_classlist_access(dom, &target_id, tokens, pos, steps);
            }

            // `.checked = ...` (`<input type="checkbox|radio">` işaretini canlı güncelle)
            if let (Some(Token::Dot), Some(Token::Ident(prop)), Some(Token::Eq)) = (
                tokens.get(*pos),
                tokens.get(*pos + 1),
                tokens.get(*pos + 2),
            ) && prop == "checked"
            {
                *pos += 3;
                let val = self.eval_expr(tokens, pos, dom, steps);
                let is_chk = val.is_truthy();
                self.with_target_node_mut(dom, &target_id, |node| {
                    if is_chk {
                        node.set_attribute("checked", "checked");
                    } else {
                        node.remove_attribute("checked");
                    }
                });
                return JsValue::Bool(is_chk);
            }

            // `.value = ...` (`<input>`, `<textarea>` veya `<select>` değerini canlı güncelle)
            if let (Some(Token::Dot), Some(Token::Ident(prop)), Some(Token::Eq)) = (
                tokens.get(*pos),
                tokens.get(*pos + 1),
                tokens.get(*pos + 2),
            ) && prop == "value"
            {
                *pos += 3;
                let val = self.eval_expr(tokens, pos, dom, steps);
                let val_text = val.to_js_string();
                self.with_target_node_mut(dom, &target_id, |node| {
                    node.set_attribute("value", &val_text);
                    if matches!(&node.node_type, NodeType::Element(t) if t.eq_ignore_ascii_case("textarea"))
                    {
                        node.set_text(&val_text);
                    } else if matches!(&node.node_type, NodeType::Element(t) if t.eq_ignore_ascii_case("select"))
                    {
                        fn set_selected(n: &mut DomNode, target: &str) {
                            if let NodeType::Element(t) = &n.node_type
                                && t.eq_ignore_ascii_case("option")
                            {
                                let opt_val = n
                                    .get_attribute("value")
                                    .map(str::to_string)
                                    .unwrap_or_else(|| n.get_text().trim().to_string());
                                if opt_val == target || n.get_text().trim() == target {
                                    n.set_attribute("selected", "selected");
                                } else {
                                    n.remove_attribute("selected");
                                }
                                return;
                            }
                            for ch in &mut n.children {
                                set_selected(ch, target);
                            }
                        }
                        set_selected(node, &val_text);
                    }
                });
                return val;
            }

            // `.appendChild`, `.remove`, `.addEventListener`, `.setAttribute`, `.getAttribute`,
            // `.removeAttribute`, `.hasAttribute`, `.classList`, ve okunabilir özellikler:
            if let Some(res) = self.eval_element_member_call(dom, &target_id, tokens, pos, steps) {
                return res;
            }

            // `.style.color = ...` veya `.style.backgroundColor = ...`
            if let (
                Some(Token::Dot),
                Some(Token::Ident(style_kw)),
                Some(Token::Dot),
                Some(Token::Ident(css_prop)),
                Some(Token::Eq),
            ) = (
                tokens.get(*pos),
                tokens.get(*pos + 1),
                tokens.get(*pos + 2),
                tokens.get(*pos + 3),
                tokens.get(*pos + 4),
            ) && style_kw == "style"
            {
                let css_key = match css_prop.as_str() {
                    "backgroundColor" => "background-color".to_string(),
                    "fontSize" => "font-size".to_string(),
                    "fontWeight" => "font-weight".to_string(),
                    "borderColor" => "border-color".to_string(),
                    "borderCollapse" => "border-collapse".to_string(),
                    "lineHeight" => "line-height".to_string(),
                    "zIndex" => "z-index".to_string(),
                    "flexDirection" => "flex-direction".to_string(),
                    "flexWrap" => "flex-wrap".to_string(),
                    "flexGrow" => "flex-grow".to_string(),
                    "flexShrink" => "flex-shrink".to_string(),
                    "flexBasis" => "flex-basis".to_string(),
                    "gridColumn" => "grid-column".to_string(),
                    "gridRow" => "grid-row".to_string(),
                    "justifyContent" => "justify-content".to_string(),
                    "alignItems" => "align-items".to_string(),
                    "maxHeight" => "max-height".to_string(),
                    "minHeight" => "min-height".to_string(),
                    "overflowY" => "overflow-y".to_string(),
                    "overflowX" => "overflow-x".to_string(),
                    other => other.to_lowercase(),
                };
                *pos += 5;
                let val = self.eval_expr(tokens, pos, dom, steps);
                let css_val = val.to_js_string();
                self.with_target_node_mut(dom, &target_id, |node| {
                    let mevcut = node.get_attribute("style").unwrap_or("").to_string();
                    let yeni_stil = if mevcut.trim().is_empty() {
                        format!("{css_key}: {css_val};")
                    } else {
                        format!("{mevcut}; {css_key}: {css_val};")
                    };
                    node.set_attribute("style", &yeni_stil);
                });
                return val;
            }
        }

        // Atama deseni değilse pozisyonu geri sar ve normal ifade olarak değerlendir
        *pos = saved_pos;
        self.eval_expr(tokens, pos, dom, steps)
    }

    /// `document.getElementById("...")`, `document.querySelector("...")` veya `ElementRef` değişkenini çözer.
    fn try_parse_element_target(
        &mut self,
        tokens: &[Token],
        pos: &mut usize,
        dom: &mut DomNode,
        steps: &mut usize,
    ) -> Option<String> {
        // 1. `document.getElementById("...")` veya `document.querySelector("...")`
        if let (
            Some(Token::Ident(doc)),
            Some(Token::Dot),
            Some(Token::Ident(method)),
            Some(Token::LParen),
        ) = (
            tokens.get(*pos),
            tokens.get(*pos + 1),
            tokens.get(*pos + 2),
            tokens.get(*pos + 3),
        ) && doc == "document"
            && (method == "getElementById" || method == "querySelector")
        {
            let is_qs = method == "querySelector";
            *pos += 4;
            let arg = self.eval_expr(tokens, pos, dom, steps);
            if matches!(tokens.get(*pos), Some(Token::RParen)) {
                *pos += 1;
            }
            let s = arg.to_js_string();
            return Some(if is_qs { format!("qs:{s}") } else { s });
        }

        // 2. Daha önce `let kutu = document.getElementById("...");` veya `liste[i]` ile seçilen öğe
        if let Some(Token::Ident(var_name)) = tokens.get(*pos).cloned() {
            if let Some(JsValue::ElementRef(id)) = self.variables.get(&var_name).cloned() {
                *pos += 1;
                return Some(id);
            }
            if matches!(tokens.get(*pos + 1), Some(Token::LBracket))
                && let Some(JsValue::Array(items)) = self.variables.get(&var_name).cloned()
            {
                *pos += 2;
                let idx_val = self.eval_expr(tokens, pos, dom, steps);
                if matches!(tokens.get(*pos), Some(Token::RBracket)) {
                    *pos += 1;
                }
                let idx = idx_val.to_number();
                if idx >= 0.0
                    && let Some(JsValue::ElementRef(id)) = items.get(idx as usize)
                {
                    return Some(id.clone());
                }
                return None;
            }
        }

        None
    }

    /// İfade değerlendirme: `||` -> `&&` -> karşılaştırma -> toplama -> çarpma -> birincil + postfix
    fn eval_expr(
        &mut self,
        tokens: &[Token],
        pos: &mut usize,
        dom: &mut DomNode,
        steps: &mut usize,
    ) -> JsValue {
        self.eval_or(tokens, pos, dom, steps)
    }

    fn eval_or(
        &mut self,
        tokens: &[Token],
        pos: &mut usize,
        dom: &mut DomNode,
        steps: &mut usize,
    ) -> JsValue {
        let mut left = self.eval_and(tokens, pos, dom, steps);
        while matches!(tokens.get(*pos), Some(Token::OrOr)) {
            *pos += 1;
            if left.is_truthy() {
                skip_logical_operand(tokens, pos, false);
            } else {
                left = self.eval_and(tokens, pos, dom, steps);
            }
        }
        left
    }

    fn eval_and(
        &mut self,
        tokens: &[Token],
        pos: &mut usize,
        dom: &mut DomNode,
        steps: &mut usize,
    ) -> JsValue {
        let mut left = self.eval_comparison(tokens, pos, dom, steps);
        while matches!(tokens.get(*pos), Some(Token::AndAnd)) {
            *pos += 1;
            if !left.is_truthy() {
                skip_logical_operand(tokens, pos, true);
            } else {
                left = self.eval_comparison(tokens, pos, dom, steps);
            }
        }
        left
    }

    fn eval_comparison(
        &mut self,
        tokens: &[Token],
        pos: &mut usize,
        dom: &mut DomNode,
        steps: &mut usize,
    ) -> JsValue {
        let left = self.eval_additive(tokens, pos, dom, steps);
        if let Some(op) = tokens.get(*pos).cloned() {
            match op {
                Token::EqEq | Token::NotEq | Token::Lt | Token::Le | Token::Gt | Token::Ge => {
                    *pos += 1;
                    let right = self.eval_additive(tokens, pos, dom, steps);
                    let res = match op {
                        Token::EqEq => left.to_js_string() == right.to_js_string(),
                        Token::NotEq => left.to_js_string() != right.to_js_string(),
                        Token::Lt => left.to_number() < right.to_number(),
                        Token::Le => left.to_number() <= right.to_number(),
                        Token::Gt => left.to_number() > right.to_number(),
                        Token::Ge => left.to_number() >= right.to_number(),
                        _ => false,
                    };
                    return JsValue::Bool(res);
                }
                _ => {}
            }
        }
        left
    }

    /// Toplama, çıkarma ve JavaScript metin birleştirme (`"Sayi: " + 5` -> `"Sayi: 5"`)
    fn eval_additive(
        &mut self,
        tokens: &[Token],
        pos: &mut usize,
        dom: &mut DomNode,
        steps: &mut usize,
    ) -> JsValue {
        let mut left = self.eval_multiplicative(tokens, pos, dom, steps);

        while let Some(op) = tokens.get(*pos).cloned() {
            match op {
                Token::Plus => {
                    *pos += 1;
                    let right = self.eval_multiplicative(tokens, pos, dom, steps);
                    left = match (&left, &right) {
                        (JsValue::Str(_), _) | (_, JsValue::Str(_)) => {
                            JsValue::Str(format!("{}{}", left.to_js_string(), right.to_js_string()))
                        }
                        _ => JsValue::Number(left.to_number() + right.to_number()),
                    };
                }
                Token::Minus => {
                    *pos += 1;
                    let right = self.eval_multiplicative(tokens, pos, dom, steps);
                    left = JsValue::Number(left.to_number() - right.to_number());
                }
                _ => break,
            }
        }

        left
    }

    /// Çarpma ve bölme (`*`, `/`)
    fn eval_multiplicative(
        &mut self,
        tokens: &[Token],
        pos: &mut usize,
        dom: &mut DomNode,
        steps: &mut usize,
    ) -> JsValue {
        let mut left = self.eval_postfix(tokens, pos, dom, steps);

        while let Some(op) = tokens.get(*pos).cloned() {
            match op {
                Token::Star => {
                    *pos += 1;
                    let right = self.eval_postfix(tokens, pos, dom, steps);
                    left = JsValue::Number(left.to_number() * right.to_number());
                }
                Token::Slash => {
                    *pos += 1;
                    let right = self.eval_postfix(tokens, pos, dom, steps);
                    let denom = right.to_number();
                    left = if denom == 0.0 {
                        JsValue::Number(0.0)
                    } else {
                        JsValue::Number(left.to_number() / denom)
                    };
                }
                _ => break,
            }
        }

        left
    }

    /// Dizi/nesne indeksleme (`arr[i]`, `obj["k"]`) ve özellik/metot zinciri (`obj.ad`, `arr.length`, `arr.join(", ")`)
    fn eval_postfix(
        &mut self,
        tokens: &[Token],
        pos: &mut usize,
        dom: &mut DomNode,
        steps: &mut usize,
    ) -> JsValue {
        let mut val = self.eval_primary(tokens, pos, dom, steps);

        loop {
            if matches!(tokens.get(*pos), Some(Token::LBracket)) {
                *pos += 1;
                let key_val = self.eval_expr(tokens, pos, dom, steps);
                if matches!(tokens.get(*pos), Some(Token::RBracket)) {
                    *pos += 1;
                }
                val = match val {
                    JsValue::Array(items) => {
                        let idx = key_val.to_number();
                        if idx >= 0.0 {
                            items.get(idx as usize).cloned().unwrap_or(JsValue::Undefined)
                        } else {
                            JsValue::Undefined
                        }
                    }
                    JsValue::Object(map) => {
                        map.get(&key_val.to_js_string())
                            .cloned()
                            .unwrap_or(JsValue::Undefined)
                    }
                    JsValue::Str(s) => {
                        let idx = key_val.to_number();
                        if idx >= 0.0 {
                            s.chars()
                                .nth(idx as usize)
                                .map(|c| JsValue::Str(c.to_string()))
                                .unwrap_or(JsValue::Undefined)
                        } else {
                            JsValue::Undefined
                        }
                    }
                    _ => JsValue::Undefined,
                };
                continue;
            }

            if matches!(tokens.get(*pos), Some(Token::Dot))
                && let Some(Token::Ident(prop)) = tokens.get(*pos + 1).cloned()
            {
                match &val {
                    JsValue::Array(items) if prop == "length" && !matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        *pos += 2;
                        val = JsValue::Number(items.len() as f64);
                        continue;
                    }
                    JsValue::Array(items) if prop == "join" && matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        let sep = args.first().map_or_else(|| ",".to_string(), JsValue::to_js_string);
                        let joined = items
                            .iter()
                            .map(JsValue::to_js_string)
                            .collect::<Vec<_>>()
                            .join(&sep);
                        val = JsValue::Str(joined);
                        continue;
                    }
                    JsValue::Array(items) if prop == "forEach" && matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        let cb_code = args.first().map_or_else(String::new, JsValue::to_js_string);
                        let items_owned = items.clone();
                        for (idx, item) in items_owned.into_iter().enumerate() {
                            if !cb_code.trim().is_empty() {
                                self.invoke_callback(
                                    &cb_code,
                                    vec![item, JsValue::Number(idx as f64)],
                                    dom,
                                );
                            }
                        }
                        val = JsValue::Undefined;
                        continue;
                    }
                    JsValue::Array(items) if prop == "map" && matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        let cb_code = args.first().map_or_else(String::new, JsValue::to_js_string);
                        let items_owned = items.clone();
                        let mut mapped = Vec::with_capacity(items_owned.len());
                        for (idx, item) in items_owned.into_iter().enumerate() {
                            let res = if cb_code.trim().is_empty() {
                                JsValue::Undefined
                            } else {
                                self.invoke_callback(
                                    &cb_code,
                                    vec![item, JsValue::Number(idx as f64)],
                                    dom,
                                )
                            };
                            mapped.push(res);
                        }
                        val = JsValue::Array(mapped);
                        continue;
                    }
                    JsValue::Array(items) if prop == "filter" && matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        let cb_code = args.first().map_or_else(String::new, JsValue::to_js_string);
                        let items_owned = items.clone();
                        let mut kept = Vec::new();
                        for (idx, item) in items_owned.into_iter().enumerate() {
                            let ok = !cb_code.trim().is_empty()
                                && self
                                    .invoke_callback(
                                        &cb_code,
                                        vec![item.clone(), JsValue::Number(idx as f64)],
                                        dom,
                                    )
                                    .is_truthy();
                            if ok {
                                kept.push(item);
                            }
                        }
                        val = JsValue::Array(kept);
                        continue;
                    }
                    JsValue::Array(items) if prop == "find" && matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        let cb_code = args.first().map_or_else(String::new, JsValue::to_js_string);
                        let items_owned = items.clone();
                        let mut found = JsValue::Undefined;
                        for (idx, item) in items_owned.into_iter().enumerate() {
                            if !cb_code.trim().is_empty()
                                && self
                                    .invoke_callback(
                                        &cb_code,
                                        vec![item.clone(), JsValue::Number(idx as f64)],
                                        dom,
                                    )
                                    .is_truthy()
                            {
                                found = item;
                                break;
                            }
                        }
                        val = found;
                        continue;
                    }
                    JsValue::Array(items) if prop == "some" && matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        let cb_code = args.first().map_or_else(String::new, JsValue::to_js_string);
                        let items_owned = items.clone();
                        let mut any_ok = false;
                        for (idx, item) in items_owned.into_iter().enumerate() {
                            if !cb_code.trim().is_empty()
                                && self
                                    .invoke_callback(
                                        &cb_code,
                                        vec![item, JsValue::Number(idx as f64)],
                                        dom,
                                    )
                                    .is_truthy()
                            {
                                any_ok = true;
                                break;
                            }
                        }
                        val = JsValue::Bool(any_ok);
                        continue;
                    }
                    JsValue::Array(items) if prop == "every" && matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        let cb_code = args.first().map_or_else(String::new, JsValue::to_js_string);
                        let items_owned = items.clone();
                        let mut all_ok = true;
                        for (idx, item) in items_owned.into_iter().enumerate() {
                            if cb_code.trim().is_empty()
                                || !self
                                    .invoke_callback(
                                        &cb_code,
                                        vec![item, JsValue::Number(idx as f64)],
                                        dom,
                                    )
                                    .is_truthy()
                            {
                                all_ok = false;
                                break;
                            }
                        }
                        val = JsValue::Bool(all_ok);
                        continue;
                    }
                    JsValue::Array(items) if prop == "includes" && matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        let needle = args.first().cloned().unwrap_or(JsValue::Undefined);
                        let has = items.iter().any(|it| js_values_equal(it, &needle));
                        val = JsValue::Bool(has);
                        continue;
                    }
                    JsValue::Promise(pid) if prop == "then" && matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        let promise_id = *pid;
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        let cb_code = args.first().map_or_else(String::new, JsValue::to_js_string);
                        let next_pid = self.attach_promise_then(promise_id, cb_code, dom);
                        val = JsValue::Promise(next_pid);
                        continue;
                    }
                    JsValue::Str(s) if prop == "length" && !matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        *pos += 2;
                        val = JsValue::Number(s.chars().count() as f64);
                        continue;
                    }
                    JsValue::FetchResponse {
                        body,
                        status,
                        status_text,
                        ok,
                    } => match prop.as_str() {
                        "status" if !matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                            let st = *status;
                            *pos += 2;
                            val = JsValue::Number(f64::from(st));
                            continue;
                        }
                        "ok" if !matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                            let is_ok = *ok;
                            *pos += 2;
                            val = JsValue::Bool(is_ok);
                            continue;
                        }
                        "statusText" if !matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                            let st_txt = status_text.clone();
                            *pos += 2;
                            val = JsValue::Str(st_txt);
                            continue;
                        }
                        "body" if !matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                            let b = body.clone();
                            *pos += 2;
                            val = JsValue::Str(b);
                            continue;
                        }
                        "length" if !matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                            let n = body.chars().count();
                            *pos += 2;
                            val = JsValue::Number(n as f64);
                            continue;
                        }
                        "text" if matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                            let b = body.clone();
                            *pos += 3;
                            let _ = self.parse_call_args(tokens, pos, dom, steps);
                            val = JsValue::Str(b);
                            continue;
                        }
                        "json" if matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                            let b = body.clone();
                            *pos += 3;
                            let _ = self.parse_call_args(tokens, pos, dom, steps);
                            val = parse_json_str(&b).unwrap_or(JsValue::Undefined);
                            continue;
                        }
                        _ => {}
                    },
                    JsValue::ElementRef(target_ref) => {
                        let ref_id = target_ref.clone();
                        if let Some(res) =
                            self.eval_element_member_call(dom, &ref_id, tokens, pos, steps)
                        {
                            val = res;
                            continue;
                        }
                    }
                    JsValue::Object(map) => {
                        *pos += 2;
                        val = map.get(&prop).cloned().unwrap_or(JsValue::Undefined);
                        continue;
                    }
                    _ => {}
                }
            }
            break;
        }

        val
    }

    /// Birincil ifadeler: sayılar, metinler, değişkenler, `console.log`, `document.getElementById`, fonksiyon çağrıları
    fn eval_primary(
        &mut self,
        tokens: &[Token],
        pos: &mut usize,
        dom: &mut DomNode,
        steps: &mut usize,
    ) -> JsValue {
        let Some(tok) = tokens.get(*pos).cloned() else {
            return JsValue::Undefined;
        };

        match tok {
            Token::Number(n) => {
                *pos += 1;
                JsValue::Number(n)
            }
            Token::Str(s) => {
                *pos += 1;
                JsValue::Str(s)
            }
            Token::True => {
                *pos += 1;
                JsValue::Bool(true)
            }
            Token::False => {
                *pos += 1;
                JsValue::Bool(false)
            }
            Token::Null => {
                *pos += 1;
                JsValue::Null
            }
            Token::Bang => {
                *pos += 1;
                let v = self.eval_primary(tokens, pos, dom, steps);
                JsValue::Bool(!v.is_truthy())
            }
            Token::Minus => {
                *pos += 1;
                let v = self.eval_primary(tokens, pos, dom, steps);
                JsValue::Number(-v.to_number())
            }
            Token::LParen => {
                if let Some((params, after_arrow)) = try_parse_arrow_params_after_lparen(tokens, *pos)
                {
                    *pos = after_arrow;
                    return self.register_arrow_fn(params, tokens, pos);
                }
                *pos += 1;
                let v = self.eval_expr(tokens, pos, dom, steps);
                if matches!(tokens.get(*pos), Some(Token::RParen)) {
                    *pos += 1;
                }
                v
            }
            Token::Function => {
                // Anonim callback fonksiyonu: `function(veri) { ... }`
                *pos += 1;
                let mut params = Vec::new();
                if matches!(tokens.get(*pos), Some(Token::LParen)) {
                    *pos += 1;
                    while *pos < tokens.len() && !matches!(tokens[*pos], Token::RParen) {
                        if let Token::Ident(p) = &tokens[*pos] {
                            params.push(p.clone());
                        }
                        *pos += 1;
                    }
                    if matches!(tokens.get(*pos), Some(Token::RParen)) {
                        *pos += 1;
                    }
                }
                let body = extract_brace_block(tokens, pos);
                let anon_name = format!("__anka_cb_{}", self.functions.len());
                self.functions.insert(
                    anon_name.clone(),
                    JsFunction { params, body },
                );
                JsValue::Str(format!("{anon_name}()"))
            }
            Token::LBracket => {
                // Dizi sabiti: `[10, "anka", true]`
                *pos += 1;
                let mut items = Vec::new();
                while *pos < tokens.len() && !matches!(tokens[*pos], Token::RBracket) {
                    items.push(self.eval_expr(tokens, pos, dom, steps));
                    if matches!(tokens.get(*pos), Some(Token::Comma)) {
                        *pos += 1;
                    } else {
                        break;
                    }
                }
                if matches!(tokens.get(*pos), Some(Token::RBracket)) {
                    *pos += 1;
                }
                JsValue::Array(items)
            }
            Token::LBrace => {
                // Nesne sabiti: `{ ad: "Anka", "surum": 3 }`
                *pos += 1;
                let mut map = BTreeMap::new();
                while *pos < tokens.len() && !matches!(tokens[*pos], Token::RBrace) {
                    let key = match tokens.get(*pos).cloned() {
                        Some(Token::Ident(k)) | Some(Token::Str(k)) => {
                            *pos += 1;
                            k
                        }
                        _ => break,
                    };
                    if matches!(tokens.get(*pos), Some(Token::Colon)) {
                        *pos += 1;
                    }
                    let val = self.eval_expr(tokens, pos, dom, steps);
                    map.insert(key, val);
                    if matches!(tokens.get(*pos), Some(Token::Comma)) {
                        *pos += 1;
                    } else {
                        break;
                    }
                }
                if matches!(tokens.get(*pos), Some(Token::RBrace)) {
                    *pos += 1;
                }
                JsValue::Object(map)
            }
            Token::Ident(name) => {
                *pos += 1;

                // -1. Tek parametreli ok fonksiyonu: `x => x * 2` veya `x => { return x * 2; }`
                if matches!(tokens.get(*pos), Some(Token::Arrow)) {
                    *pos += 1;
                    return self.register_arrow_fn(vec![name], tokens, pos);
                }

                // 0. `new Error("...")` ve `Error("...")` oluşturucuları
                if name == "new" {
                    return self.eval_primary(tokens, pos, dom, steps);
                }
                if name == "Error" && matches!(tokens.get(*pos), Some(Token::LParen)) {
                    *pos += 1;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    let msg = args.first().map_or_else(String::new, JsValue::to_js_string);
                    return wrap_error_object(JsValue::Str(msg));
                }

                // 1. `console.log(...)`, `console.warn(...)` ve `console.error(...)`
                if name == "console"
                    && matches!(tokens.get(*pos), Some(Token::Dot))
                    && let Some(Token::Ident(m)) = tokens.get(*pos + 1).cloned()
                    && matches!(m.as_str(), "log" | "warn" | "error")
                    && matches!(tokens.get(*pos + 2), Some(Token::LParen))
                {
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    let msg: Vec<String> = args.iter().map(JsValue::to_js_string).collect();
                    let joined = msg.join(" ");
                    match m.as_str() {
                        "warn" => self.logs.push(format!("[Uyari] {joined}")),
                        "error" => {
                            self.logs.push(format!("[Hata] {joined}"));
                            self.last_error = Some(joined);
                        }
                        _ => self.logs.push(joined),
                    }
                    return JsValue::Undefined;
                }

                // 1.5. `JSON.parse(...)` ve `JSON.stringify(...)`
                if name == "JSON"
                    && matches!(tokens.get(*pos), Some(Token::Dot))
                    && let Some(Token::Ident(m)) = tokens.get(*pos + 1).cloned()
                    && matches!(tokens.get(*pos + 2), Some(Token::LParen))
                {
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    if m == "parse" {
                        let raw = args.first().map_or_else(String::new, JsValue::to_js_string);
                        return parse_json_str(&raw).unwrap_or(JsValue::Undefined);
                    }
                    if m == "stringify" {
                        let val = args.first().cloned().unwrap_or(JsValue::Undefined);
                        return JsValue::Str(stringify_js_value(&val));
                    }
                }

                // 2. `document.getElementById(...)`, `document.querySelector(...)`, `document.createElement(...)`, `document.title`
                if name == "document" && matches!(tokens.get(*pos), Some(Token::Dot)) {
                    *pos += 1;
                    if let Some(Token::Ident(prop)) = tokens.get(*pos).cloned() {
                        *pos += 1;
                        if (prop == "getElementById" || prop == "querySelector")
                            && matches!(tokens.get(*pos), Some(Token::LParen))
                        {
                            let is_qs = prop == "querySelector";
                            *pos += 1;
                            let args = self.parse_call_args(tokens, pos, dom, steps);
                            let raw_arg = args.first().map_or_else(String::new, JsValue::to_js_string);
                            let target_ref = if is_qs {
                                format!("qs:{raw_arg}")
                            } else {
                                raw_arg
                            };
                            // Ardından `.getAttribute(...)`, `.setAttribute(...)`, `.removeAttribute(...)`,
                            // `.hasAttribute(...)`, `.classList`, `.addEventListener(...)` veya özellik erişimi geliyorsa yürüt:
                            if let Some(member_val) = self.eval_element_member_call(
                                dom,
                                &target_ref,
                                tokens,
                                pos,
                                steps,
                            ) {
                                return member_val;
                            }
                            return JsValue::ElementRef(target_ref);
                        }
                        if prop == "querySelectorAll"
                            && matches!(tokens.get(*pos), Some(Token::LParen))
                        {
                            *pos += 1;
                            let args = self.parse_call_args(tokens, pos, dom, steps);
                            let raw_arg = args.first().map_or_else(String::new, JsValue::to_js_string);
                            let mut refs = Vec::new();
                            dom.collect_selector_refs(&raw_arg, &mut self.next_created_id, &mut refs);
                            return JsValue::Array(
                                refs.into_iter().map(JsValue::ElementRef).collect(),
                            );
                        }
                        if prop == "createElement"
                            && matches!(tokens.get(*pos), Some(Token::LParen))
                        {
                            *pos += 1;
                            let args = self.parse_call_args(tokens, pos, dom, steps);
                            let tag = args
                                .first()
                                .map_or_else(|| "div".to_string(), JsValue::to_js_string);
                            let clean_tag = if tag.trim().is_empty() {
                                "div".to_string()
                            } else {
                                tag.trim().to_lowercase()
                            };
                            self.next_created_id += 1;
                            let uid = format!("__anka_c_{}", self.next_created_id);
                            let mut node = DomNode::element(&clean_tag);
                            node.set_attribute("data-anka-ref", &uid);
                            self.created_nodes.insert(uid.clone(), node);
                            return JsValue::ElementRef(format!("created:{uid}"));
                        }
                        if prop == "title" {
                            return JsValue::Str(
                                self.document_title.clone().unwrap_or_default(),
                            );
                        }
                    }
                    return JsValue::Undefined;
                }

                // 2.5. `setTimeout(fnOrCode, delayMs)`, `setInterval(fnOrCode, intervalMs)` ve `clearTimeout`/`clearInterval(id)`
                if (name == "setTimeout" || name == "setInterval")
                    && matches!(tokens.get(*pos), Some(Token::LParen))
                {
                    let is_interval = name == "setInterval";
                    *pos += 1;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    self.next_timer_id += 1;
                    let id = self.next_timer_id;
                    if let Some(cb) = args.first() {
                        let raw_cb = cb.to_js_string();
                        let h = raw_cb.trim();
                        if !h.is_empty() {
                            let code = if h.contains('(') || h.contains(';') {
                                h.to_string()
                            } else {
                                format!("{h}()")
                            };
                            let delay_ms = args.get(1).map_or(0, |v| v.to_number().max(0.0) as u64);
                            self.pending_timers.push(JsTimer {
                                id,
                                delay_ms: if is_interval { delay_ms.max(16) } else { delay_ms },
                                code,
                                repeat_ms: is_interval.then(|| delay_ms.max(16)),
                            });
                        }
                    }
                    return JsValue::Number(id as f64);
                }
                if (name == "clearTimeout" || name == "clearInterval")
                    && matches!(tokens.get(*pos), Some(Token::LParen))
                {
                    *pos += 1;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    let id = args.first().map_or(0, |v| v.to_number().max(0.0) as u64);
                    if id > 0 {
                        self.pending_timers.retain(|t| t.id != id);
                    }
                    return JsValue::Undefined;
                }

                // 2.6. `Promise.resolve(v)`, `Promise.all([...])` ve `fetch(url, { method, headers, body })`
                if name == "Promise"
                    && matches!(tokens.get(*pos), Some(Token::Dot))
                    && let Some(Token::Ident(m)) = tokens.get(*pos + 1).cloned()
                    && matches!(tokens.get(*pos + 2), Some(Token::LParen))
                {
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    if m == "resolve" {
                        let v = args.first().cloned().unwrap_or(JsValue::Undefined);
                        if let JsValue::Promise(inner) = v {
                            return JsValue::Promise(inner);
                        }
                        let pid = self.alloc_promise();
                        self.resolved_promises.insert(pid, v);
                        return JsValue::Promise(pid);
                    }
                    if m == "all" {
                        let all_pid = self.alloc_promise();
                        let items = match args.first() {
                            Some(JsValue::Array(list)) => list.clone(),
                            _ => Vec::new(),
                        };
                        if items.is_empty() {
                            self.resolved_promises
                                .insert(all_pid, JsValue::Array(Vec::new()));
                            return JsValue::Promise(all_pid);
                        }
                        let mut slots = vec![None; items.len()];
                        let mut member_ids = vec![None; items.len()];
                        for (i, item) in items.into_iter().enumerate() {
                            if let JsValue::Promise(cpid) = item {
                                if let Some(val) = self.resolved_promises.get(&cpid).cloned() {
                                    slots[i] = Some(val);
                                } else {
                                    member_ids[i] = Some(cpid);
                                }
                            } else {
                                slots[i] = Some(item);
                            }
                        }
                        if slots.iter().all(Option::is_some) {
                            let collected = slots.into_iter().flatten().collect();
                            self.resolved_promises
                                .insert(all_pid, JsValue::Array(collected));
                        } else {
                            self.promise_all_waiters.push(JsPromiseAllWaiter {
                                target_promise_id: all_pid,
                                slots,
                                member_ids,
                            });
                        }
                        return JsValue::Promise(all_pid);
                    }
                    return JsValue::Undefined;
                }

                if name == "fetch" && matches!(tokens.get(*pos), Some(Token::LParen)) {
                    *pos += 1;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    let url = args.first().map_or_else(String::new, JsValue::to_js_string);
                    let mut method = "GET".to_string();
                    let mut headers: Vec<(String, String)> = Vec::new();
                    let mut body: Option<String> = None;
                    let mut callback = String::new();
                    match args.get(1) {
                        Some(JsValue::Object(opts)) => {
                            if let Some(m) = opts.get("method") {
                                let ms = m.to_js_string().trim().to_ascii_uppercase();
                                if !ms.is_empty() {
                                    method = ms;
                                }
                            }
                            if let Some(JsValue::Object(hmap)) = opts.get("headers") {
                                for (k, v) in hmap {
                                    headers.push((k.clone(), v.to_js_string()));
                                }
                            }
                            if let Some(bval) = opts.get("body")
                                && !matches!(bval, JsValue::Null | JsValue::Undefined)
                            {
                                body = Some(bval.to_js_string());
                            }
                        }
                        Some(other) => callback = other.to_js_string(),
                        None => {}
                    }
                    let promise_id = self.alloc_promise();
                    if !url.trim().is_empty() {
                        self.pending_fetches.push(JsFetchTask {
                            promise_id,
                            url: url.trim().to_string(),
                            method,
                            headers,
                            body,
                            callback: callback.trim().to_string(),
                        });
                    } else {
                        self.resolved_promises
                            .insert(promise_id, JsValue::Undefined);
                    }
                    return JsValue::Promise(promise_id);
                }

                // 2.7. `localStorage` / `sessionStorage` API (`setItem`, `getItem`, `removeItem`, `clear`, `key`, `length`)
                if (name == "localStorage" || name == "sessionStorage")
                    && matches!(tokens.get(*pos), Some(Token::Dot))
                {
                    *pos += 1;
                    return self.eval_storage_access(
                        name == "localStorage",
                        tokens,
                        pos,
                        dom,
                        steps,
                    );
                }
                if name == "window"
                    && matches!(tokens.get(*pos), Some(Token::Dot))
                    && matches!(tokens.get(*pos + 1), Some(Token::Ident(s)) if s == "localStorage" || s == "sessionStorage")
                    && matches!(tokens.get(*pos + 2), Some(Token::Dot))
                {
                    let is_local = matches!(tokens.get(*pos + 1), Some(Token::Ident(s)) if s == "localStorage");
                    *pos += 3;
                    return self.eval_storage_access(is_local, tokens, pos, dom, steps);
                }

                // 3. Kullanıcı tanımlı fonksiyon çağrısı: `artir()` veya `topla(3, 5)`
                if matches!(tokens.get(*pos), Some(Token::LParen)) {
                    *pos += 1;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    return self.call_function_by_name(&name, args, dom, steps);
                }

                // 3.5. Dizi değişkeni üzerinde mutasyon metodları (`d.push(...)`, `d.pop()`)
                if matches!(tokens.get(*pos), Some(Token::Dot))
                    && let Some(Token::Ident(method)) = tokens.get(*pos + 1).cloned()
                    && matches!(method.as_str(), "push" | "pop")
                    && matches!(tokens.get(*pos + 2), Some(Token::LParen))
                    && matches!(self.variables.get(&name), Some(JsValue::Array(_)))
                {
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    if let Some(JsValue::Array(items)) = self.variables.get_mut(&name) {
                        if method == "push" {
                            items.extend(args);
                            return JsValue::Number(items.len() as f64);
                        }
                        return items.pop().unwrap_or(JsValue::Undefined);
                    }
                }

                // 4. Değişken veya fonksiyon referansı okuması (`event.preventDefault()`, DOM metod/özellikleri)
                if let Some(val) = self.variables.get(&name).cloned() {
                    if matches!(val, JsValue::Object(_))
                        && matches!(tokens.get(*pos), Some(Token::Dot))
                        && let Some(Token::Ident(m)) = tokens.get(*pos + 1).cloned()
                        && m == "preventDefault"
                        && matches!(tokens.get(*pos + 2), Some(Token::LParen))
                    {
                        *pos += 3;
                        let _ = self.parse_call_args(tokens, pos, dom, steps);
                        self.event_default_prevented = true;
                        return JsValue::Undefined;
                    }
                    if let JsValue::ElementRef(ref id) = val
                        && let Some(member_val) =
                            self.eval_element_member_call(dom, id, tokens, pos, steps)
                    {
                        return member_val;
                    }
                    return val;
                }
                if self.functions.contains_key(&name) {
                    return JsValue::Str(format!("{name}()"));
                }
                JsValue::Undefined
            }
            _ => {
                *pos += 1;
                JsValue::Undefined
            }
        }
    }

    /// Parantez içindeki virgülle ayrılmış fonksiyon argümanlarını değerlendirir (`(a, b + 1)`).
    fn parse_call_args(
        &mut self,
        tokens: &[Token],
        pos: &mut usize,
        dom: &mut DomNode,
        steps: &mut usize,
    ) -> Vec<JsValue> {
        let mut args = Vec::new();
        while *pos < tokens.len() && !matches!(tokens[*pos], Token::RParen) {
            args.push(self.eval_expr(tokens, pos, dom, steps));
            if matches!(tokens.get(*pos), Some(Token::Comma)) {
                *pos += 1;
            } else {
                break;
            }
        }
        if matches!(tokens.get(*pos), Some(Token::RParen)) {
            *pos += 1;
        }
        args
    }

    /// DOM öğesi üzerindeki `.getAttribute`, `.setAttribute`, `.removeAttribute`, `.hasAttribute`,
    /// `.addEventListener`, `.appendChild`, `.remove`, `.classList` ve okunabilir özellikleri yürütür.
    fn eval_element_member_call(
        &mut self,
        dom: &mut DomNode,
        target_id: &str,
        tokens: &[Token],
        pos: &mut usize,
        steps: &mut usize,
    ) -> Option<JsValue> {
        if !matches!(tokens.get(*pos), Some(Token::Dot)) {
            return None;
        }
        let Token::Ident(member) = tokens.get(*pos + 1).cloned()? else {
            return None;
        };

        if matches!(tokens.get(*pos + 2), Some(Token::LParen)) {
            match member.as_str() {
                "getAttribute" => {
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    let attr = args.first().map_or_else(String::new, JsValue::to_js_string);
                    let found = self
                        .with_target_node_mut(dom, target_id, |node| {
                            node.get_attribute(&attr).map(str::to_string)
                        })
                        .flatten();
                    return Some(found.map_or(JsValue::Null, JsValue::Str));
                }
                "hasAttribute" => {
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    let attr = args.first().map_or_else(String::new, JsValue::to_js_string);
                    let has = self
                        .with_target_node_mut(dom, target_id, |node| {
                            node.get_attribute(&attr).is_some()
                        })
                        .unwrap_or(false);
                    return Some(JsValue::Bool(has));
                }
                "matches" => {
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    let sel = args.first().map_or_else(String::new, JsValue::to_js_string);
                    let matched = if let Some(uid) = target_id.strip_prefix("created:") {
                        if let Some(created) = self.created_nodes.get(uid) {
                            created.matches_selector(&sel)
                        } else {
                            dom.node_matches_selector(target_id, &sel)
                        }
                    } else {
                        dom.node_matches_selector(target_id, &sel)
                    };
                    return Some(JsValue::Bool(matched));
                }
                "closest" => {
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    let sel = args.first().map_or_else(String::new, JsValue::to_js_string);
                    if let Some(uid) = target_id.strip_prefix("created:")
                        && let Some(created) = self.created_nodes.get(uid)
                    {
                        return Some(if created.matches_selector(&sel) {
                            JsValue::ElementRef(target_id.to_string())
                        } else {
                            JsValue::Null
                        });
                    }
                    let found_ref = dom.find_closest_selector_ref(
                        target_id,
                        &sel,
                        &mut self.next_created_id,
                    );
                    return Some(found_ref.map_or(JsValue::Null, JsValue::ElementRef));
                }
                "setAttribute" => {
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    if args.len() >= 2 {
                        let attr = args[0].to_js_string();
                        let val_s = args[1].to_js_string();
                        self.with_target_node_mut(dom, target_id, |node| {
                            node.set_attribute(&attr, &val_s);
                        });
                    }
                    return Some(JsValue::Undefined);
                }
                "removeAttribute" => {
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    if let Some(attr_val) = args.first() {
                        let attr = attr_val.to_js_string();
                        self.with_target_node_mut(dom, target_id, |node| {
                            node.remove_attribute(&attr);
                        });
                    }
                    return Some(JsValue::Undefined);
                }
                "addEventListener" => {
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    let event_type = args.first().map_or_else(String::new, JsValue::to_js_string);
                    let raw_handler = args.get(1).map_or_else(String::new, JsValue::to_js_string);
                    let attr_opt = match event_type.to_ascii_lowercase().as_str() {
                        "click" => Some("onclick"),
                        "change" => Some("onchange"),
                        "input" => Some("oninput"),
                        "keydown" => Some("onkeydown"),
                        "keyup" => Some("onkeyup"),
                        "submit" => Some("onsubmit"),
                        _ => None,
                    };
                    if let Some(attr) = attr_opt
                        && !raw_handler.trim().is_empty()
                    {
                        let h = raw_handler.trim();
                        let call_code = if h.contains('(') || h.contains(';') {
                            h.to_string()
                        } else {
                            format!("{h}()")
                        };
                        self.with_target_node_mut(dom, target_id, |node| {
                            node.set_attribute(attr, &call_code);
                        });
                    }
                    return Some(JsValue::Undefined);
                }
                "appendChild" => {
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    if let Some(JsValue::ElementRef(child_ref)) = args.first().cloned() {
                        if let Some(child_node) = self.take_node_by_ref(dom, &child_ref) {
                            self.with_target_node_mut(dom, target_id, |parent| {
                                parent.children.push(child_node);
                            });
                        }
                        return Some(JsValue::ElementRef(child_ref));
                    }
                    return Some(JsValue::Undefined);
                }
                "insertBefore" => {
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    if let Some(JsValue::ElementRef(new_ref)) = args.first().cloned() {
                        let ref_opt = match args.get(1) {
                            Some(JsValue::ElementRef(r)) => Some(r.clone()),
                            _ => None,
                        };
                        if let Some(new_node) = self.take_node_by_ref(dom, &new_ref) {
                            self.with_target_node_mut(dom, target_id, |parent| {
                                if let Some(ref ref_id) = ref_opt
                                    && let Some(idx) =
                                        parent.children.iter().position(|c| c.matches_target(ref_id))
                                {
                                    parent.children.insert(idx, new_node);
                                } else {
                                    parent.children.push(new_node);
                                }
                            });
                        }
                        return Some(JsValue::ElementRef(new_ref));
                    }
                    return Some(JsValue::Undefined);
                }
                "replaceChild" => {
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    if let (
                        Some(JsValue::ElementRef(new_ref)),
                        Some(JsValue::ElementRef(old_ref)),
                    ) = (args.first().cloned(), args.get(1).cloned())
                    {
                        let has_old = self
                            .with_target_node_mut(dom, target_id, |parent| {
                                parent.children.iter().any(|c| c.matches_target(&old_ref))
                            })
                            .unwrap_or(false);
                        if has_old && let Some(new_node) = self.take_node_by_ref(dom, &new_ref) {
                            self.with_target_node_mut(dom, target_id, |parent| {
                                if let Some(idx) =
                                    parent.children.iter().position(|c| c.matches_target(&old_ref))
                                {
                                    parent.children[idx] = new_node;
                                }
                            });
                            return Some(JsValue::ElementRef(old_ref));
                        }
                    }
                    return Some(JsValue::Undefined);
                }
                "removeChild" => {
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    if let Some(JsValue::ElementRef(child_ref)) = args.first().cloned() {
                        let removed = self
                            .with_target_node_mut(dom, target_id, |parent| {
                                parent
                                    .children
                                    .iter()
                                    .position(|c| c.matches_target(&child_ref))
                                    .map(|idx| parent.children.remove(idx))
                            })
                            .flatten();
                        if let Some(mut node) = removed {
                            self.next_created_id += 1;
                            let uid = format!("__anka_c_{}", self.next_created_id);
                            node.set_attribute("data-anka-ref", &uid);
                            self.created_nodes.insert(uid.clone(), node);
                            return Some(JsValue::ElementRef(format!("created:{uid}")));
                        }
                    }
                    return Some(JsValue::Null);
                }
                "cloneNode" => {
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    let deep = args.first().is_some_and(JsValue::is_truthy);
                    let mut next_id = self.next_created_id;
                    let cloned_opt = self.with_target_node_mut(dom, target_id, |node| {
                        node.clone_subtree_fresh(deep, &mut next_id)
                    });
                    self.next_created_id = next_id;
                    if let Some(cloned) = cloned_opt {
                        let uid = cloned
                            .get_attribute("data-anka-ref")
                            .map(str::to_string)
                            .unwrap_or_else(|| {
                                self.next_created_id += 1;
                                format!("__anka_c_{}", self.next_created_id)
                            });
                        self.created_nodes.insert(uid.clone(), cloned);
                        return Some(JsValue::ElementRef(format!("created:{uid}")));
                    }
                    return Some(JsValue::Null);
                }
                "remove" => {
                    *pos += 3;
                    let _ = self.parse_call_args(tokens, pos, dom, steps);
                    if let Some(uid) = target_id.strip_prefix("created:") {
                        if self.created_nodes.remove(uid).is_none() {
                            dom.remove_by_attr("data-anka-ref", uid);
                        }
                    } else if let Some(sel) = target_id.strip_prefix("qs:") {
                        dom.remove_by_selector(sel);
                    } else if let Some(qsa) = target_id.strip_prefix("qsa:") {
                        dom.remove_by_attr("data-anka-qsa", qsa);
                    } else {
                        dom.remove_by_selector(&format!("#{target_id}"));
                    }
                    return Some(JsValue::Undefined);
                }
                _ => return None,
            }
        }

        if member == "classList" {
            *pos += 2;
            return Some(self.eval_classlist_access(dom, target_id, tokens, pos, steps));
        }

        if !matches!(tokens.get(*pos + 2), Some(Token::Eq))
            && let Some(prop_val) = self.read_element_prop(dom, target_id, &member)
        {
            *pos += 2;
            return Some(prop_val);
        }

        None
    }

    /// DOM öğesinin `.classList` API'sini (`.add`, `.remove`, `.toggle`, `.contains`, `.length`) yürütür.
    fn eval_classlist_access(
        &mut self,
        dom: &mut DomNode,
        target_id: &str,
        tokens: &[Token],
        pos: &mut usize,
        steps: &mut usize,
    ) -> JsValue {
        if !matches!(tokens.get(*pos), Some(Token::Dot)) {
            return JsValue::Undefined;
        }
        *pos += 1;
        let Some(Token::Ident(member)) = tokens.get(*pos).cloned() else {
            return JsValue::Undefined;
        };
        *pos += 1;

        if member == "length" || member == "value" {
            let cur = self
                .with_target_node_mut(dom, target_id, |n| {
                    n.get_attribute("class").unwrap_or("").to_string()
                })
                .unwrap_or_default();
            if member == "length" {
                return JsValue::Number(cur.split_whitespace().count() as f64);
            }
            return JsValue::Str(cur);
        }

        if !matches!(tokens.get(*pos), Some(Token::LParen)) {
            return JsValue::Undefined;
        }
        *pos += 1;
        let args = self.parse_call_args(tokens, pos, dom, steps);

        self.with_target_node_mut(dom, target_id, |node| {
            let mut classes: Vec<String> = node
                .get_attribute("class")
                .unwrap_or("")
                .split_whitespace()
                .map(str::to_string)
                .collect();
            match member.as_str() {
                "contains" => {
                    let needle = args.first().map_or_else(String::new, JsValue::to_js_string);
                    JsValue::Bool(classes.iter().any(|c| c == &needle))
                }
                "add" => {
                    for arg in &args {
                        let tok = arg.to_js_string().trim().to_string();
                        if !tok.is_empty() && !classes.iter().any(|c| c == &tok) {
                            classes.push(tok);
                        }
                    }
                    if classes.is_empty() {
                        node.remove_attribute("class");
                    } else {
                        node.set_attribute("class", &classes.join(" "));
                    }
                    JsValue::Undefined
                }
                "remove" => {
                    let to_rm: Vec<String> = args
                        .iter()
                        .map(|a| a.to_js_string().trim().to_string())
                        .collect();
                    classes.retain(|c| !to_rm.iter().any(|r| r == c));
                    if classes.is_empty() {
                        node.remove_attribute("class");
                    } else {
                        node.set_attribute("class", &classes.join(" "));
                    }
                    JsValue::Undefined
                }
                "toggle" => {
                    let tok = args
                        .first()
                        .map_or_else(String::new, |a| a.to_js_string().trim().to_string());
                    if tok.is_empty() {
                        return JsValue::Bool(false);
                    }
                    let has_now = classes.iter().any(|c| c == &tok);
                    let want = if let Some(force) = args.get(1) {
                        force.is_truthy()
                    } else {
                        !has_now
                    };
                    if want && !has_now {
                        classes.push(tok);
                    } else if !want {
                        classes.retain(|c| c != &tok);
                    }
                    if classes.is_empty() {
                        node.remove_attribute("class");
                    } else {
                        node.set_attribute("class", &classes.join(" "));
                    }
                    JsValue::Bool(want)
                }
                _ => JsValue::Undefined,
            }
        })
        .unwrap_or(JsValue::Undefined)
    }

    /// `localStorage` ve `sessionStorage` erişimlerini ortak yoldan değerlendirir.
    fn eval_storage_access(
        &mut self,
        is_local: bool,
        tokens: &[Token],
        pos: &mut usize,
        dom: &mut DomNode,
        steps: &mut usize,
    ) -> JsValue {
        let Some(Token::Ident(member)) = tokens.get(*pos).cloned() else {
            return JsValue::Undefined;
        };
        *pos += 1;

        if member == "length" && !matches!(tokens.get(*pos), Some(Token::LParen)) {
            let len = if is_local {
                self.local_storage.len()
            } else {
                self.session_storage.len()
            };
            return JsValue::Number(len as f64);
        }

        if !matches!(tokens.get(*pos), Some(Token::LParen)) {
            return JsValue::Undefined;
        }
        *pos += 1;
        let args = self.parse_call_args(tokens, pos, dom, steps);

        let (store, dirty_flag) = if is_local {
            (&mut self.local_storage, &mut self.local_storage_dirty)
        } else {
            (&mut self.session_storage, &mut self.session_storage_dirty)
        };

        match member.as_str() {
            "setItem" => {
                if args.len() >= 2 {
                    store.insert(args[0].to_js_string(), args[1].to_js_string());
                    *dirty_flag = true;
                }
                JsValue::Undefined
            }
            "getItem" => {
                let key = args.first().map_or_else(String::new, JsValue::to_js_string);
                match store.get(&key) {
                    Some(v) => JsValue::Str(v.clone()),
                    None => JsValue::Null,
                }
            }
            "removeItem" => {
                let key = args.first().map_or_else(String::new, JsValue::to_js_string);
                if store.remove(&key).is_some() {
                    *dirty_flag = true;
                }
                JsValue::Undefined
            }
            "clear" => {
                if !store.is_empty() {
                    store.clear();
                    *dirty_flag = true;
                }
                JsValue::Undefined
            }
            "key" => {
                let idx = args.first().map_or(-1.0, JsValue::to_number);
                if idx >= 0.0 {
                    match store.keys().nth(idx as usize) {
                        Some(k) => JsValue::Str(k.clone()),
                        None => JsValue::Null,
                    }
                } else {
                    JsValue::Null
                }
            }
            _ => JsValue::Undefined,
        }
    }

    fn register_arrow_fn(
        &mut self,
        params: Vec<String>,
        tokens: &[Token],
        pos: &mut usize,
    ) -> JsValue {
        let body = if matches!(tokens.get(*pos), Some(Token::LBrace)) {
            extract_brace_block(tokens, pos)
        } else {
            let mut expr_toks = Vec::new();
            let mut paren = 0usize;
            let mut bracket = 0usize;
            let mut brace = 0usize;
            while *pos < tokens.len() {
                let tok = &tokens[*pos];
                if paren == 0
                    && bracket == 0
                    && brace == 0
                    && matches!(
                        tok,
                        Token::Comma | Token::RParen | Token::RBracket | Token::Semicolon
                    )
                {
                    break;
                }
                match tok {
                    Token::LParen => paren += 1,
                    Token::RParen => paren = paren.saturating_sub(1),
                    Token::LBracket => bracket += 1,
                    Token::RBracket => bracket = bracket.saturating_sub(1),
                    Token::LBrace => brace += 1,
                    Token::RBrace => brace = brace.saturating_sub(1),
                    _ => {}
                }
                expr_toks.push(tok.clone());
                *pos += 1;
            }
            let mut wrapped = Vec::with_capacity(expr_toks.len() + 1);
            wrapped.push(Token::Return);
            wrapped.extend(expr_toks);
            wrapped
        };
        let anon_name = format!("__anka_cb_{}", self.functions.len());
        self.functions
            .insert(anon_name.clone(), JsFunction { params, body });
        JsValue::Str(format!("{anon_name}()"))
    }
}

fn try_parse_arrow_params_after_lparen(
    tokens: &[Token],
    lparen_pos: usize,
) -> Option<(Vec<String>, usize)> {
    let mut i = lparen_pos + 1;
    let mut params = Vec::new();
    while i < tokens.len() {
        match &tokens[i] {
            Token::RParen => {
                if matches!(tokens.get(i + 1), Some(Token::Arrow)) {
                    return Some((params, i + 2));
                }
                return None;
            }
            Token::Ident(p) => {
                params.push(p.clone());
                i += 1;
                if matches!(tokens.get(i), Some(Token::Comma)) {
                    i += 1;
                }
            }
            _ => return None,
        }
    }
    None
}

fn js_values_equal(a: &JsValue, b: &JsValue) -> bool {
    match (a, b) {
        (JsValue::Number(x), JsValue::Number(y)) => (x - y).abs() < 1e-12,
        (JsValue::Str(x), JsValue::Str(y)) => x == y,
        (JsValue::Bool(x), JsValue::Bool(y)) => x == y,
        (JsValue::Null, JsValue::Null) | (JsValue::Undefined, JsValue::Undefined) => true,
        (JsValue::ElementRef(x), JsValue::ElementRef(y)) => x == y,
        (JsValue::Promise(x), JsValue::Promise(y)) => x == y,
        (JsValue::Number(_), JsValue::Str(_)) | (JsValue::Str(_), JsValue::Number(_)) => {
            a.to_js_string() == b.to_js_string()
        }
        _ => false,
    }
}

fn split_switch_clauses(tokens: &[Token]) -> Vec<(Option<Vec<Token>>, Vec<Token>)> {
    let mut clauses: Vec<(Option<Vec<Token>>, Vec<Token>)> = Vec::new();
    let mut current_label: Option<Option<Vec<Token>>> = None;
    let mut current_body: Vec<Token> = Vec::new();

    let mut i = 0usize;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;

    while i < tokens.len() {
        let top = paren == 0 && bracket == 0 && brace == 0;
        if top && matches!(tokens[i], Token::Case | Token::Default) {
            if let Some(lbl) = current_label.take() {
                clauses.push((lbl, std::mem::take(&mut current_body)));
            } else {
                current_body.clear();
            }
            let is_default = matches!(tokens[i], Token::Default);
            i += 1;
            if is_default {
                if matches!(tokens.get(i), Some(Token::Colon)) {
                    i += 1;
                }
                current_label = Some(None);
            } else {
                let mut expr = Vec::new();
                let mut ep = 0usize;
                let mut eb = 0usize;
                let mut ebr = 0usize;
                while i < tokens.len() {
                    if ep == 0 && eb == 0 && ebr == 0 && matches!(tokens[i], Token::Colon) {
                        i += 1;
                        break;
                    }
                    match tokens[i] {
                        Token::LParen => ep += 1,
                        Token::RParen => ep = ep.saturating_sub(1),
                        Token::LBracket => eb += 1,
                        Token::RBracket => eb = eb.saturating_sub(1),
                        Token::LBrace => ebr += 1,
                        Token::RBrace => ebr = ebr.saturating_sub(1),
                        _ => {}
                    }
                    expr.push(tokens[i].clone());
                    i += 1;
                }
                current_label = Some(Some(expr));
            }
            continue;
        }
        match tokens[i] {
            Token::LParen => paren += 1,
            Token::RParen => paren = paren.saturating_sub(1),
            Token::LBracket => bracket += 1,
            Token::RBracket => bracket = bracket.saturating_sub(1),
            Token::LBrace => brace += 1,
            Token::RBrace => brace = brace.saturating_sub(1),
            _ => {}
        }
        current_body.push(tokens[i].clone());
        i += 1;
    }
    if let Some(lbl) = current_label.take() {
        clauses.push((lbl, current_body));
    }
    clauses
}

/// `ElementRef` anahtarına göre (`qs:...` ise seçiciyle, değilse `id` ile) DOM düğümünü bulur.
fn resolve_dom_node<'a>(dom: &'a mut DomNode, ref_str: &str) -> Option<&'a mut DomNode> {
    if let Some(selector) = ref_str.strip_prefix("qs:") {
        dom.find_by_selector_mut(selector)
    } else if let Some(qsa_id) = ref_str.strip_prefix("qsa:") {
        dom.find_by_attr_mut("data-anka-qsa", qsa_id)
    } else {
        dom.find_by_id_mut(ref_str)
    }
}

/// `{ ... }` süslü parantez bloğunun içindeki token dilimini iç içe blokları sayarak ayıklar.
fn extract_brace_block(tokens: &[Token], pos: &mut usize) -> Vec<Token> {
    if !matches!(tokens.get(*pos), Some(Token::LBrace)) {
        return Vec::new();
    }
    *pos += 1;
    let start = *pos;
    let mut depth = 1usize;

    while *pos < tokens.len() && depth > 0 {
        match tokens[*pos] {
            Token::LBrace => depth += 1,
            Token::RBrace => depth -= 1,
            _ => {}
        }
        *pos += 1;
    }

    let end = if depth == 0 { *pos - 1 } else { *pos };
    tokens[start..end].to_vec()
}

/// Kısa devreli (`&&` / `||`) operatörlerde sağ taraf çalıştırılmadan token konumunu ilerletir.
fn skip_logical_operand(tokens: &[Token], pos: &mut usize, stop_at_and: bool) {
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    while *pos < tokens.len() {
        match tokens[*pos] {
            Token::LParen => paren += 1,
            Token::RParen => {
                if paren == 0 {
                    break;
                }
                paren -= 1;
            }
            Token::LBracket => bracket += 1,
            Token::RBracket => {
                if bracket == 0 {
                    break;
                }
                bracket -= 1;
            }
            Token::LBrace => brace += 1,
            Token::RBrace => {
                if brace == 0 {
                    break;
                }
                brace -= 1;
            }
            Token::OrOr if paren == 0 && bracket == 0 && brace == 0 => break,
            Token::AndAnd if stop_at_and && paren == 0 && bracket == 0 && brace == 0 => break,
            Token::Semicolon | Token::Comma | Token::Colon
                if paren == 0 && bracket == 0 && brace == 0 =>
            {
                break;
            }
            _ => {}
        }
        *pos += 1;
    }
}

/// `( ... )` parantez bloğunun içindeki token dilimini iç içe parantezleri sayarak ayıklar.
fn extract_paren_block(tokens: &[Token], pos: &mut usize) -> Vec<Token> {
    if !matches!(tokens.get(*pos), Some(Token::LParen)) {
        return Vec::new();
    }
    *pos += 1;
    let start = *pos;
    let mut depth = 1usize;
    while *pos < tokens.len() && depth > 0 {
        match tokens[*pos] {
            Token::LParen => depth += 1,
            Token::RParen => depth -= 1,
            _ => {}
        }
        *pos += 1;
    }
    let end = if depth == 0 { *pos - 1 } else { *pos };
    tokens[start..end].to_vec()
}

/// `for (baslangic; kosul; artis)` başlık dilimini `;` sınırlarından 3 parçaya böler.
fn split_for_header(tokens: &[Token]) -> (Vec<Token>, Vec<Token>, Vec<Token>) {
    let mut parts: Vec<Vec<Token>> = Vec::with_capacity(3);
    let mut cur = Vec::new();
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    for tok in tokens {
        match tok {
            Token::LParen => paren += 1,
            Token::RParen => paren = paren.saturating_sub(1),
            Token::LBracket => bracket += 1,
            Token::RBracket => bracket = bracket.saturating_sub(1),
            Token::LBrace => brace += 1,
            Token::RBrace => brace = brace.saturating_sub(1),
            Token::Semicolon if paren == 0 && bracket == 0 && brace == 0 && parts.len() < 2 => {
                parts.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(tok.clone());
    }
    parts.push(cur);
    while parts.len() < 3 {
        parts.push(Vec::new());
    }
    let step = parts.pop().unwrap_or_default();
    let cond = parts.pop().unwrap_or_default();
    let init = parts.pop().unwrap_or_default();
    (init, cond, step)
}

/// Saf Rust JSON ayrıştırıcısı (`JSON.parse` için sıfır bağımlılık).
pub fn parse_json_str(input: &str) -> Option<JsValue> {
    let bytes = input.as_bytes();
    let mut i = 0;
    let val = parse_json_value(bytes, &mut i, 0)?;
    skip_json_ws(bytes, &mut i);
    if i == bytes.len() { Some(val) } else { None }
}

fn skip_json_ws(bytes: &[u8], i: &mut usize) {
    while *i < bytes.len() && bytes[*i].is_ascii_whitespace() {
        *i += 1;
    }
}

fn parse_json_value(bytes: &[u8], i: &mut usize, depth: usize) -> Option<JsValue> {
    if depth > 64 {
        return None;
    }
    skip_json_ws(bytes, i);
    let b = *bytes.get(*i)?;
    match b {
        b'"' => parse_json_string(bytes, i).map(JsValue::Str),
        b'{' => parse_json_object(bytes, i, depth + 1),
        b'[' => parse_json_array(bytes, i, depth + 1),
        b't' if bytes[*i..].starts_with(b"true") => {
            *i += 4;
            Some(JsValue::Bool(true))
        }
        b'f' if bytes[*i..].starts_with(b"false") => {
            *i += 5;
            Some(JsValue::Bool(false))
        }
        b'n' if bytes[*i..].starts_with(b"null") => {
            *i += 4;
            Some(JsValue::Null)
        }
        b'-' | b'0'..=b'9' => parse_json_number(bytes, i).map(JsValue::Number),
        _ => None,
    }
}

fn parse_json_string(bytes: &[u8], i: &mut usize) -> Option<String> {
    if *bytes.get(*i)? != b'"' {
        return None;
    }
    *i += 1;
    let mut out = String::new();
    while *i < bytes.len() {
        let b = bytes[*i];
        if b == b'"' {
            *i += 1;
            return Some(out);
        }
        if b == b'\\' {
            *i += 1;
            let esc = *bytes.get(*i)?;
            *i += 1;
            match esc {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'/' => out.push('/'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'b' => out.push('\u{0008}'),
                b'f' => out.push('\u{000C}'),
                b'u' => {
                    let hex_slice = bytes.get(*i..*i + 4)?;
                    let hex = std::str::from_utf8(hex_slice).ok()?;
                    let code = u32::from_str_radix(hex, 16).ok()?;
                    *i += 4;
                    if let Some(ch) = char::from_u32(code) {
                        out.push(ch);
                    }
                }
                other => out.push(other as char),
            }
        } else {
            let s = std::str::from_utf8(&bytes[*i..]).ok()?;
            let ch = s.chars().next()?;
            out.push(ch);
            *i += ch.len_utf8();
        }
    }
    None
}

fn parse_json_number(bytes: &[u8], i: &mut usize) -> Option<f64> {
    let start = *i;
    if bytes.get(*i) == Some(&b'-') {
        *i += 1;
    }
    while *i < bytes.len()
        && matches!(
            bytes[*i],
            b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-'
        )
    {
        *i += 1;
    }
    let slice = std::str::from_utf8(bytes.get(start..*i)?).ok()?;
    slice.parse::<f64>().ok()
}

fn parse_json_array(bytes: &[u8], i: &mut usize, depth: usize) -> Option<JsValue> {
    *i += 1; // skip `[`
    let mut items = Vec::new();
    skip_json_ws(bytes, i);
    if bytes.get(*i) == Some(&b']') {
        *i += 1;
        return Some(JsValue::Array(items));
    }
    loop {
        items.push(parse_json_value(bytes, i, depth)?);
        skip_json_ws(bytes, i);
        match bytes.get(*i) {
            Some(&b',') => *i += 1,
            Some(&b']') => {
                *i += 1;
                return Some(JsValue::Array(items));
            }
            _ => return None,
        }
    }
}

fn parse_json_object(bytes: &[u8], i: &mut usize, depth: usize) -> Option<JsValue> {
    *i += 1; // skip `{`
    let mut map = BTreeMap::new();
    skip_json_ws(bytes, i);
    if bytes.get(*i) == Some(&b'}') {
        *i += 1;
        return Some(JsValue::Object(map));
    }
    loop {
        skip_json_ws(bytes, i);
        let key = parse_json_string(bytes, i)?;
        skip_json_ws(bytes, i);
        if bytes.get(*i) != Some(&b':') {
            return None;
        }
        *i += 1;
        let val = parse_json_value(bytes, i, depth)?;
        map.insert(key, val);
        skip_json_ws(bytes, i);
        match bytes.get(*i) {
            Some(&b',') => *i += 1,
            Some(&b'}') => {
                *i += 1;
                return Some(JsValue::Object(map));
            }
            _ => return None,
        }
    }
}

/// Bir `JsValue` değerini standart JSON metnine (`JSON.stringify`) dönüştürür.
pub fn stringify_js_value(val: &JsValue) -> String {
    match val {
        JsValue::Number(n) => {
            if !n.is_finite() {
                "null".to_string()
            } else if n.fract() == 0.0 && *n >= (i64::MIN as f64) && *n <= (i64::MAX as f64) {
                format!("{}", *n as i64)
            } else {
                format!("{n}")
            }
        }
        JsValue::Str(s) => format!("\"{}\"", escape_json_str(s)),
        JsValue::FetchResponse { body, .. } => format!("\"{}\"", escape_json_str(body)),
        JsValue::Bool(b) => b.to_string(),
        JsValue::Null
        | JsValue::Undefined
        | JsValue::ElementRef(_)
        | JsValue::Promise(_) => "null".to_string(),
        JsValue::Array(items) => {
            let parts: Vec<String> = items.iter().map(stringify_js_value).collect();
            format!("[{}]", parts.join(","))
        }
        JsValue::Object(map) => {
            let parts: Vec<String> = map
                .iter()
                .filter(|(_, v)| !matches!(v, JsValue::Undefined))
                .map(|(k, v)| format!("\"{}\":{}", escape_json_str(k), stringify_js_value(v)))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
    }
}

fn escape_json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use anka_html::parse_html;

    #[test]
    fn test_degisken_aritmetik_ve_console_log() {
        let mut dom = parse_html("<body></body>");
        let mut js = JsRuntime::new();

        js.eval(
            r#"
            let a = 10;
            let b = 5 * 3;
            let toplam = a + b;
            console.log("Sonuc:", toplam);
            "#,
            &mut dom,
        );

        assert_eq!(js.variables.get("toplam"), Some(&JsValue::Number(25.0)));
        assert_eq!(js.logs, vec!["Sonuc: 25".to_string()]);
    }

    #[test]
    fn test_dom_getelementbyid_innertext_ve_style_guncelleme() {
        let mut dom = parse_html("<body><p id=\"mesaj\">Eski</p></body>");
        let mut js = JsRuntime::new();

        js.eval(
            r##"
            document.title = "Canli Baslik";
            document.getElementById("mesaj").innerText = "Anka JS Calisiyor!";
            document.getElementById("mesaj").style.color = "#dc2626";
            "##,
            &mut dom,
        );

        assert_eq!(js.document_title.as_deref(), Some("Canli Baslik"));
        let mesaj = dom.find_by_id_mut("mesaj").unwrap();
        assert_eq!(mesaj.get_text(), "Anka JS Calisiyor!");
        assert!(mesaj.get_attribute("style").unwrap().contains("color: #dc2626"));
    }

    #[test]
    fn test_fonksiyon_if_else_ve_canli_sayac_onclick() {
        let mut dom = parse_html("<body><p id=\"sayac\">Sayac: 0</p></body>");
        let mut js = JsRuntime::new();

        // Sayfa yüklenirken `<script>` tanımı çalıştırılır
        js.eval(
            r#"
            let n = 0;
            function artir() {
                n++;
                if (n >= 2) {
                    document.getElementById("sayac").innerText = "Harika! Sayac: " + n;
                } else {
                    document.getElementById("sayac").innerText = "Sayac: " + n;
                }
            }
            "#,
            &mut dom,
        );

        // Kullanıcı butona 1. kez tıklar (`onclick="artir()"`)
        js.eval("artir()", &mut dom);
        assert_eq!(dom.find_by_id_mut("sayac").unwrap().get_text(), "Sayac: 1");

        // Kullanıcı butona 2. kez tıklar (`onclick="artir()"`)
        js.eval("artir()", &mut dom);
        assert_eq!(
            dom.find_by_id_mut("sayac").unwrap().get_text(),
            "Harika! Sayac: 2"
        );
    }

    #[test]
    fn test_queryselector_ve_addeventlistener_click() {
        let mut dom = parse_html(
            "<body><p id=\"durum\">Bekliyor</p><button class=\"reset-btn\">Sifirla</button></body>",
        );
        let mut js = JsRuntime::new();

        js.eval(
            r##"
            function yenile() {
                document.querySelector("#durum").innerText = "Sifirlandi!";
            }
            let dugme = document.querySelector(".reset-btn");
            dugme.addEventListener("click", yenile);
            dugme.setAttribute("data-ok", "evet");
            "##,
            &mut dom,
        );

        let btn = dom.find_by_selector_mut(".reset-btn").unwrap();
        assert_eq!(btn.get_attribute("onclick"), Some("yenile()"));
        assert_eq!(btn.get_attribute("data-ok"), Some("evet"));

        let olay = btn.get_attribute("onclick").unwrap().to_string();
        js.eval(&olay, &mut dom);
        assert_eq!(
            dom.find_by_selector_mut("#durum").unwrap().get_text(),
            "Sifirlandi!"
        );

        // Anonim `function() { ... }` callback desteği:
        js.eval(
            r##"
            document.querySelector(".reset-btn").addEventListener("click", function() {
                document.querySelector("#durum").innerText = "Anonim Tetiklendi";
            });
            "##,
            &mut dom,
        );
        let anon_cb = dom
            .find_by_selector_mut(".reset-btn")
            .unwrap()
            .get_attribute("onclick")
            .unwrap()
            .to_string();
        js.eval(&anon_cb, &mut dom);
        assert_eq!(
            dom.find_by_id_mut("durum").unwrap().get_text(),
            "Anonim Tetiklendi"
        );
    }

    #[test]
    fn test_create_element_append_child_remove_value_ve_set_timeout() {
        let mut dom = parse_html(
            "<body><input id=\"ad\" value=\"Eski\"><ul id=\"liste\"><li id=\"eski\">Ilk</li></ul></body>",
        );
        let mut js = JsRuntime::new();

        js.eval(
            r##"
            let mevcud = document.getElementById("ad").value;
            document.getElementById("ad").value = mevcud + " -> Yeni";

            let yeni = document.createElement("li");
            yeni.innerText = "Eklenen Satir";
            yeni.style.color = "#065f46";
            document.getElementById("liste").appendChild(yeni);

            document.getElementById("eski").remove();

            setTimeout(function() {
                document.getElementById("ad").value = "Zamanlayici Calisti";
            }, 150);
            "##,
            &mut dom,
        );

        assert_eq!(
            dom.find_by_id_mut("ad").unwrap().get_attribute("value"),
            Some("Eski -> Yeni")
        );
        assert!(dom.find_by_id_mut("eski").is_none());
        let liste = dom.find_by_id_mut("liste").unwrap();
        assert_eq!(liste.children.len(), 1);
        assert_eq!(liste.children[0].get_text(), "Eklenen Satir");

        // 50 ms geçince henüz 150 ms zamanlayıcı tetiklenmemeli, 100 ms daha geçince çalışmalı:
        assert_eq!(js.tick_timers(&mut dom, 50), 0);
        assert_eq!(js.tick_timers(&mut dom, 100), 1);
        assert_eq!(
            dom.find_by_id_mut("ad").unwrap().get_attribute("value"),
            Some("Zamanlayici Calisti")
        );
    }

    #[test]
    fn test_fetch_then_ve_parametre_aktarimi() {
        let mut dom = parse_html("<body><p id=\"sonuc\">Bekleniyor</p></body>");
        let mut js = JsRuntime::new();

        js.eval(
            r##"
            fetch("http://anka.local/saat").then(function(yanit) {
                document.getElementById("sonuc").innerText = "API: " + yanit;
            });
            "##,
            &mut dom,
        );

        assert!(js.has_pending_async());
        assert_eq!(js.pending_fetches.len(), 1);
        let task = js.pending_fetches.remove(0);
        assert_eq!(task.url, "http://anka.local/saat");

        js.invoke_callback(
            &task.callback,
            vec![JsValue::Str("Anka 01:00 UTC".to_string())],
            &mut dom,
        );
        assert!(!js.has_pending_async());
        assert_eq!(
            dom.find_by_id_mut("sonuc").unwrap().get_text(),
            "API: Anka 01:00 UTC"
        );
    }

    #[test]
    fn test_local_ve_session_storage_api() {
        let mut dom = parse_html("<body><p id=\"bilgi\"></p></body>");
        let mut js = JsRuntime::new();

        js.eval(
            r##"
            localStorage.setItem("tema", "koyu");
            localStorage.setItem("dil", "tr");
            sessionStorage.setItem("sekme_not", "taslak");
            let eski = localStorage.getItem("olmayan");
            if (eski == null) {
                if (!eski) {
                    document.getElementById("bilgi").innerText =
                        localStorage.getItem("tema") + "|" + sessionStorage.getItem("sekme_not") + "|" + localStorage.length;
                }
            }
            localStorage.removeItem("dil");
            sessionStorage.clear();
            "##,
            &mut dom,
        );

        assert_eq!(dom.find_by_id_mut("bilgi").unwrap().get_text(), "koyu|taslak|2");
        assert!(js.local_storage_dirty);
        assert!(js.session_storage_dirty);
        assert_eq!(js.local_storage.get("tema").map(String::as_str), Some("koyu"));
        assert!(!js.local_storage.contains_key("dil"));
        assert!(js.session_storage.is_empty());
    }

    #[test]
    fn test_zengin_js_diziler_nesneler_donguler_ve_json() {
        let mut dom = parse_html("<body><p id=\"ozet\"></p></body>");
        let mut js = JsRuntime::new();

        js.eval(
            r##"
            let d = [10, 20];
            d.push(30);
            d[1] = 25;
            let cikarilan = d.pop();

            let obj = { ad: "Anka", surum: "0.3.8" };
            obj.durum = "Hazir";

            let paket = JSON.parse('{"motor":"Sifirdan","kod":304,"liste":["JS","CSS","Cache"]}');
            let toplam = 0;
            for (let i = 0; i < paket.liste.length; i++) {
                toplam = toplam + (i + 1);
            }

            let seri = JSON.stringify({ isim: obj.ad, toplam: toplam, seri: d });
            document.getElementById("ozet").innerText =
                d.join("-") + "|" + cikarilan + "|" + obj.durum + "|" + paket.motor + "|" + paket.liste[1] + "|" + toplam;
            console.log(seri);
            "##,
            &mut dom,
        );

        assert_eq!(
            dom.find_by_id_mut("ozet").unwrap().get_text(),
            "10-25|30|Hazir|Sifirdan|CSS|6"
        );
        assert_eq!(
            js.logs,
            vec![r#"{"isim":"Anka","seri":[10,25],"toplam":6}"#.to_string()]
        );
    }

    #[test]
    fn test_mantiksal_and_or_ve_break_continue() {
        let mut dom = parse_html("<body><p id=\"sonuc\"></p></body>");
        let mut js = JsRuntime::new();

        js.eval(
            r##"
            let yanEtki = 0;
            function dokun() {
                yanEtki = yanEtki + 1;
                return true;
            }
            let a = false && dokun();
            let b = true || dokun();
            let c = true && (false || 7 > 3);

            let top = 0;
            let k = 0;
            while (k < 10) {
                k++;
                if (k == 2) { continue; }
                if (k == 5) { break; }
                top = top + k;
            }

            document.getElementById("sonuc").innerText =
                yanEtki + "|" + a + "|" + b + "|" + c + "|" + top;
            "##,
            &mut dom,
        );

        assert_eq!(
            dom.find_by_id_mut("sonuc").unwrap().get_text(),
            "0|false|true|true|8"
        );
    }

    #[test]
    fn test_v042_dom_checked_ve_select_value() {
        let mut dom = parse_html(concat!(
            "<body>",
            "<input id=\"onay\" type=\"checkbox\" checked>",
            "<select id=\"dil\"><option value=\"tr\" selected>Turkce</option><option value=\"en\">English</option></select>",
            "<p id=\"cikti\"></p>",
            "</body>"
        ));
        let mut js = JsRuntime::new();

        js.eval(
            r##"
            let chk = document.getElementById("onay");
            let sel = document.getElementById("dil");
            let ilk = chk.checked + "|" + sel.value;
            chk.checked = false;
            sel.value = "en";
            document.getElementById("cikti").innerText = ilk + "->" + chk.checked + "|" + sel.value;
            "##,
            &mut dom,
        );

        assert_eq!(
            dom.find_by_id_mut("cikti").unwrap().get_text(),
            "true|tr->false|en"
        );
        assert_eq!(dom.find_by_id_mut("onay").unwrap().get_attribute("checked"), None);
    }

    #[test]
    fn test_v043_classlist_innerhtml_cleartimeout_ve_olay_dinleyiciler() {
        let mut dom = parse_html(concat!(
            "<body>",
            "<div id=\"kart\" class=\"kart soluk\">Eski</div>",
            "<input id=\"girdi\" type=\"text\" value=\"bas\">",
            "<p id=\"sayac\">0</p>",
            "<p id=\"olay_cikti\"></p>",
            "</body>"
        ));
        let mut js = JsRuntime::new();

        js.eval(
            r##"
            let k = document.getElementById("kart");
            k.classList.add("aktif");
            k.classList.remove("soluk");
            k.classList.toggle("vurgulu");
            k.classList.toggle("vurgulu");
            k.classList.toggle("vurgulu");
            let sinifBilgi = k.classList.contains("aktif") + "|" + k.classList.contains("soluk") + "|" + k.classList.length + "|" + k.className;

            k.innerHTML = "<strong>Yeni</strong><script>kotu()</script>";
            let icerik = k.innerHTML;

            let silinecek = setTimeout(function() {
                document.getElementById("sayac").innerText = "CALISMAMALI";
            }, 50);
            clearTimeout(silinecek);

            setTimeout(function() {
                document.getElementById("sayac").innerText = "KALAN_OK";
            }, 50);

            function girdi_degisti() {
                document.getElementById("olay_cikti").innerText = "degisti:" + document.getElementById("girdi").value;
            }
            document.getElementById("girdi").addEventListener("input", girdi_degisti);
            document.getElementById("girdi").addEventListener("change", "onay_is()");

            document.getElementById("olay_cikti").innerText = sinifBilgi + "::" + icerik;
            "##,
            &mut dom,
        );

        let ran = js.tick_timers(&mut dom, 100);
        assert_eq!(ran, 1);
        assert_eq!(dom.find_by_id_mut("sayac").unwrap().get_text(), "KALAN_OK");

        let olay_metin = dom.find_by_id_mut("olay_cikti").unwrap().get_text();
        assert!(olay_metin.starts_with("true|false|3|kart aktif vurgulu::"));
        assert!(olay_metin.contains("<strong>Yeni</strong>"));
        assert!(!olay_metin.contains("kotu"));

        let girdi = dom.find_by_id_mut("girdi").unwrap();
        assert_eq!(girdi.get_attribute("oninput"), Some("girdi_degisti()"));
        assert_eq!(girdi.get_attribute("onchange"), Some("onay_is()"));
    }

    #[test]
    fn test_v044_dom_attribute_api_textarea_value_ve_key_submit_olaylari() {
        let mut dom = parse_html(concat!(
            "<body>",
            "<div id=\"kutu\" data-aktif=\"evet\">Merhaba</div>",
            "<textarea id=\"not_alani\">IlkNot</textarea>",
            "<input id=\"girdi\" type=\"text\" value=\"A\">",
            "<form id=\"formum\" onsubmit=\"form_kontrol()\"><input id=\"ad\" type=\"text\" value=\"Anka\"></form>",
            "<p id=\"cikti\"></p>",
            "</body>"
        ));
        let mut js = JsRuntime::new();

        js.eval(
            r##"
            let k = document.getElementById("kutu");
            let ilk = k.getAttribute("data-aktif");
            let var1 = k.hasAttribute("data-aktif");
            k.setAttribute("data-rol", "yonetici");
            k.removeAttribute("data-aktif");
            let var2 = k.hasAttribute("data-aktif");

            let ta = document.getElementById("not_alani");
            let taIlk = ta.value;
            ta.value = "GuncelNot";
            let taSon = ta.value;

            function tus_yakala() {
                document.getElementById("cikti").innerText = event.type + ":" + event.key;
                if (event.key == "!") {
                    event.preventDefault();
                }
            }
            document.getElementById("girdi").addEventListener("keydown", tus_yakala);

            function form_kontrol() {
                event.preventDefault();
                document.getElementById("cikti").setAttribute("data-submit", "durdu");
                document.getElementById("cikti").innerText = "SUBMIT:" + document.getElementById("ad").value;
            }

            document.getElementById("cikti").innerText = ilk + "|" + var1 + "|" + var2 + "|" + k.getAttribute("data-rol") + "|" + taIlk + "->" + taSon;
            "##,
            &mut dom,
        );

        assert_eq!(
            dom.find_by_id_mut("cikti").unwrap().get_text(),
            "evet|true|false|yonetici|IlkNot->GuncelNot"
        );
        assert_eq!(
            dom.find_by_id_mut("not_alani").unwrap().get_text(),
            "GuncelNot"
        );

        let key_handler = dom
            .find_by_id_mut("girdi")
            .unwrap()
            .get_attribute("onkeydown")
            .unwrap()
            .to_string();
        assert!(!js.invoke_event_handler("keydown", &key_handler, Some("x"), Some("Ax"), &mut dom));
        assert_eq!(dom.find_by_id_mut("cikti").unwrap().get_text(), "keydown:x");

        assert!(js.invoke_event_handler("keydown", &key_handler, Some("!"), Some("A!"), &mut dom));
        assert_eq!(dom.find_by_id_mut("cikti").unwrap().get_text(), "keydown:!");

        let sub_handler = dom
            .find_by_id_mut("formum")
            .unwrap()
            .get_attribute("onsubmit")
            .unwrap()
            .to_string();
        assert!(js.invoke_event_handler("submit", &sub_handler, None, None, &mut dom));
        let cikti = dom.find_by_id_mut("cikti").unwrap();
        assert_eq!(cikti.get_text(), "SUBMIT:Anka");
        assert_eq!(cikti.get_attribute("data-submit"), Some("durdu"));
    }

    #[test]
    fn test_v045_query_selector_all_foreach_ve_fetch_status_ok_json() {
        let mut dom = parse_html(concat!(
            "<body>",
            "<ul><li class=\"madde\">A</li><li class=\"madde\">B</li><li class=\"madde\">C</li></ul>",
            "<p id=\"sayac_qsa\"></p>",
            "<p id=\"api_ozet\"></p>",
            "</body>"
        ));
        let mut js = JsRuntime::new();

        js.eval(
            r##"
            let maddeler = document.querySelectorAll(".madde");
            maddeler[1].innerText = "B_Indis";
            let adlar = [];
            maddeler.forEach(function(el) {
                el.setAttribute("data-secili", "1");
                adlar.push(el.innerText);
            });
            document.getElementById("sayac_qsa").innerText = maddeler.length + ":" + adlar.join(",");

            fetch("http://anka.local/api-test").then(function(res) {
                let d = res.json();
                document.getElementById("api_ozet").innerText = res.status + "|" + res.ok + "|" + res.statusText + "|" + d.surum + "|" + res.text();
            });
            "##,
            &mut dom,
        );

        assert_eq!(
            dom.find_by_id_mut("sayac_qsa").unwrap().get_text(),
            "3:A,B_Indis,C"
        );
        assert_eq!(js.pending_fetches.len(), 1);
        let task = js.pending_fetches.remove(0);
        js.invoke_callback(
            &task.callback,
            vec![JsValue::FetchResponse {
                body: "{\"surum\":\"0.4.5\"}".to_string(),
                status: 201,
                status_text: "Created".to_string(),
                ok: true,
            }],
            &mut dom,
        );
        assert_eq!(
            dom.find_by_id_mut("api_ozet").unwrap().get_text(),
            "201|true|Created|0.4.5|{\"surum\":\"0.4.5\"}"
        );
    }

    #[test]
    fn test_v046_fetch_secenekleri_insert_before_replace_child_ve_camelcase_style() {
        let mut dom = parse_html(concat!(
            "<body>",
            "<div id=\"kutu\"></div>",
            "<ul id=\"liste\"><li id=\"iki\">Iki</li><li id=\"uc\">Uc</li></ul>",
            "<p id=\"sonuc\"></p>",
            "</body>"
        ));
        let mut js = JsRuntime::new();

        js.eval(
            r##"
            let kutu = document.getElementById("kutu");
            kutu.style.flexDirection = "column";
            kutu.style.justifyContent = "space-between";
            kutu.style.alignItems = "center";
            kutu.style.overflowY = "auto";
            kutu.style.maxHeight = "120px";
            kutu.style.visibility = "hidden";

            let liste = document.getElementById("liste");
            let bir = document.createElement("li");
            bir.innerText = "Bir";
            liste.insertBefore(bir, liste.firstElementChild);

            let yeniSon = document.createElement("li");
            yeniSon.innerText = "SonYeni";
            liste.replaceChild(yeniSon, liste.lastElementChild);

            let yazilar = [];
            document.querySelectorAll("li").forEach(function(item) {
                yazilar.push(item.innerText);
            });
            document.getElementById("sonuc").innerText =
                yazilar.join(">") + "|" + liste.firstElementChild.innerText + "|" + liste.lastElementChild.innerText;

            fetch("http://anka.local/api-yankila", {
                method: "POST",
                headers: { "Content-Type": "application/json", "X-Test": "46" },
                body: "{\"k\":1}"
            }).then(function(res) {
                document.getElementById("sonuc").setAttribute("data-fetch", res.status + ":" + res.body);
            });
            "##,
            &mut dom,
        );

        let stil = dom
            .find_by_id_mut("kutu")
            .unwrap()
            .get_attribute("style")
            .unwrap()
            .to_string();
        for parca in [
            "flex-direction: column",
            "justify-content: space-between",
            "align-items: center",
            "overflow-y: auto",
            "max-height: 120px",
            "visibility: hidden",
        ] {
            assert!(stil.contains(parca), "style eksik: {parca} -> {stil}");
        }

        assert_eq!(
            dom.find_by_id_mut("sonuc").unwrap().get_text(),
            "Bir>Iki>SonYeni|Bir|SonYeni"
        );

        assert_eq!(js.pending_fetches.len(), 1);
        let task = js.pending_fetches.remove(0);
        assert_eq!(task.url, "http://anka.local/api-yankila");
        assert_eq!(task.method, "POST");
        assert_eq!(task.body.as_deref(), Some("{\"k\":1}"));
        assert!(
            task.headers
                .iter()
                .any(|(k, v)| k == "Content-Type" && v == "application/json")
        );
        assert!(
            task.headers
                .iter()
                .any(|(k, v)| k == "X-Test" && v == "46")
        );

        js.invoke_callback(
            &task.callback,
            vec![JsValue::FetchResponse {
                body: "{\"method\":\"POST\"}".to_string(),
                status: 200,
                status_text: "OK".to_string(),
                ok: true,
            }],
            &mut dom,
        );
        assert_eq!(
            dom.find_by_id_mut("sonuc")
                .unwrap()
                .get_attribute("data-fetch"),
            Some("200:{\"method\":\"POST\"}")
        );
    }

    #[test]
    fn test_v047_try_catch_finally_remove_clone_ve_set_interval() {
        let mut dom = parse_html(concat!(
            "<body>",
            "<ul id=\"liste\"><li id=\"a\" class=\"item\">Bir</li><li id=\"b\">Iki</li><li id=\"c\">Uc</li></ul>",
            "<p id=\"out\"></p>",
            "<p id=\"nav\"></p>",
            "<p id=\"tick_sayac\"></p>",
            "</body>"
        ));
        let mut js = JsRuntime::new();

        js.eval(
            r##"
            let iz = "";
            try {
                throw new Error("Patladi");
            } catch (err) {
                iz = iz + "C:" + err.message;
            } finally {
                iz = iz + "|F";
            }
            console.warn("UyariTest");
            console.error("HataTest");

            let liste = document.getElementById("liste");
            let b = document.getElementById("b");
            let a = document.getElementById("a");
            document.getElementById("nav").innerText =
                b.previousElementSibling.getAttribute("id")
                + ">" + b.nextElementSibling.getAttribute("id")
                + "@" + b.parentElement.getAttribute("id");

            let kopya = a.cloneNode(true);
            kopya.setAttribute("id", "kopya1");
            let bosKopya = a.cloneNode(false);
            bosKopya.setAttribute("id", "kopya0");
            liste.removeChild(b);
            liste.appendChild(kopya);
            liste.appendChild(bosKopya);

            let tick = 0;
            let iv = setInterval(function() {
                tick++;
                document.getElementById("tick_sayac").innerText = "T:" + tick;
            }, 100);
            document.getElementById("out").innerText = iz;
            "##,
            &mut dom,
        );

        assert_eq!(dom.find_by_id_mut("out").unwrap().get_text(), "C:Patladi|F");
        assert_eq!(dom.find_by_id_mut("nav").unwrap().get_text(), "a>c@liste");
        assert!(dom.find_by_id_mut("b").is_none());
        assert_eq!(dom.find_by_id_mut("kopya1").unwrap().get_text(), "Bir");
        assert_eq!(dom.find_by_id_mut("kopya0").unwrap().get_text(), "");
        assert!(js.logs.iter().any(|l| l == "[Uyari] UyariTest"));
        assert!(js.logs.iter().any(|l| l == "[Hata] HataTest"));

        assert_eq!(js.tick_timers(&mut dom, 100), 1);
        assert_eq!(dom.find_by_id_mut("tick_sayac").unwrap().get_text(), "T:1");
        assert_eq!(js.tick_timers(&mut dom, 100), 1);
        assert_eq!(dom.find_by_id_mut("tick_sayac").unwrap().get_text(), "T:2");

        js.eval("clearInterval(iv);", &mut dom);
        assert_eq!(js.tick_timers(&mut dom, 100), 0);

        js.eval("throw \"AcikHata\";", &mut dom);
        assert_eq!(js.last_error.as_deref(), Some("AcikHata"));
        assert!(js.logs.iter().any(|l| l == "[Hata] AcikHata"));
    }

    #[test]
    fn test_v048_switch_array_map_filter_promise_all_ve_closest() {
        let mut dom = parse_html(
            "<body>\
             <section id=\"ana\" class=\"kart\" data-rol=\"vitrin\">\
               <div class=\"govde\"><button id=\"dugme\" class=\"btn aktif\">Tikla</button></div>\
             </section>\
             <p id=\"sw\">-</p>\
             <p id=\"arr\">-</p>\
             <p id=\"prom\">-</p>\
             <p id=\"dom_res\">-</p>\
             </body>",
        );
        let mut js = JsRuntime::new();

        js.eval(
            r##"
            function sinifla(k) {
                let out = "";
                switch (k) {
                    case 1:
                        out = out + "A";
                    case 2:
                        out = out + "B";
                        break;
                    case "uc":
                        out = "C";
                        break;
                    default:
                        out = "D";
                }
                return out;
            }
            document.getElementById("sw").innerText =
                sinifla(1) + "|" + sinifla(2) + "|" + sinifla("uc") + "|" + sinifla(99);

            let sayilar = [1, 2, 3, 4, 5];
            let ciftKat = sayilar.filter(n => n > 2).map((n, i) => n * 10 + i);
            let varMi = sayilar.includes(4);
            let hepsi = sayilar.every(x => x > 0);
            document.getElementById("arr").innerText =
                ciftKat.join(",") + "|" + varMi + "|" + hepsi;

            let btn = document.getElementById("dugme");
            let kart = btn.closest(".kart[data-rol=\"vitrin\"]");
            let yok = btn.closest("form.yok");
            document.getElementById("dom_res").innerText =
                btn.matches("button.btn.aktif") + "|" + kart.getAttribute("id") + "|" + (yok == null);

            Promise.resolve(5)
                .then(x => x * 3)
                .then(x => { document.getElementById("prom").innerText = "S:" + x; });

            Promise.all([
                fetch("http://anka.local/p1"),
                fetch("http://anka.local/p2").then(r => r.json())
            ]).then(sonuclar => {
                let d1 = sonuclar[0].text();
                let d2 = sonuclar[1].ok;
                document.getElementById("prom").innerText =
                    document.getElementById("prom").innerText + "|" + d1 + ":" + d2;
            });
            "##,
            &mut dom,
        );

        assert_eq!(dom.find_by_id_mut("sw").unwrap().get_text(), "AB|B|C|D");
        assert_eq!(
            dom.find_by_id_mut("arr").unwrap().get_text(),
            "30,41,52|true|true"
        );
        assert_eq!(
            dom.find_by_id_mut("dom_res").unwrap().get_text(),
            "true|ana|true"
        );
        assert_eq!(dom.find_by_id_mut("prom").unwrap().get_text(), "S:15");

        assert_eq!(js.pending_fetches.len(), 2);
        let t1 = js.pending_fetches.remove(0);
        let t2 = js.pending_fetches.remove(0);

        js.complete_fetch_task(
            &t1,
            JsValue::FetchResponse {
                body: "Bir".to_string(),
                status: 200,
                status_text: "OK".to_string(),
                ok: true,
            },
            &mut dom,
        );
        js.complete_fetch_task(
            &t2,
            JsValue::FetchResponse {
                body: "{\"ok\":\"Tamam2\"}".to_string(),
                status: 200,
                status_text: "OK".to_string(),
                ok: true,
            },
            &mut dom,
        );

        assert_eq!(
            dom.find_by_id_mut("prom").unwrap().get_text(),
            "S:15|Bir:Tamam2"
        );
    }
}
