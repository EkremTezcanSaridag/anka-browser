// Anka Browser - Sıfırdan JavaScript Motoru ve Canlı DOM API (İstasyon 7 - v0.2.7)
// Hiçbir üçüncü parti JS kütüphanesi (V8, QuickJS, Boa vb.) kullanmadan,
// kendi Lexer (sözcük ayrıştırıcı), ifade değerlendirici (expression evaluator),
// fonksiyon ortamı ve DOM köprümüzü saf Rust ile sıfırdan inşa ediyoruz!

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use anka_html::{DomNode, NodeType};

pub mod canvas2d;
pub mod realtime;

type CanvasGradientSpec = (f64, f64, f64, f64, Vec<(f64, canvas2d::CanvasRgba)>);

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
                if n.is_nan() {
                    "NaN".to_string()
                } else if n.is_infinite() {
                    if *n < 0.0 { "-Infinity" } else { "Infinity" }.to_string()
                } else if n.fract() == 0.0 && *n >= (i64::MIN as f64) && *n <= (i64::MAX as f64) {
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
            JsValue::Object(map) => {
                if let Some(JsValue::Number(ms)) = map.get("__date_ms") {
                    format_js_date_utc(*ms)
                } else if let Some(JsValue::Str(pat)) = map.get("__regex_pattern") {
                    let fl = map
                        .get("__regex_flags")
                        .map_or_else(String::new, JsValue::to_js_string);
                    format!("/{pat}/{fl}")
                } else if let Some(JsValue::Str(href)) = map.get("__url_href") {
                    href.clone()
                } else if map.contains_key("__usp_pairs") {
                    serialize_usp_pairs(map)
                } else {
                    "[object Object]".to_string()
                }
            }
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
    Async,
    Await,
    Class,
    Extends,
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
    Regex(String, String),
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
    Question,
    Nullish,
    Dot,
    DotDotDot,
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
    wrap_error_object_with_stack(val, &[])
}

fn wrap_error_object_with_stack(mut val: JsValue, call_stack: &[String]) -> JsValue {
    let stack_str = if call_stack.is_empty() {
        "    at <anonymous>".to_string()
    } else {
        call_stack
            .iter()
            .rev()
            .map(|f| format!("    at {f}"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    if let JsValue::Object(ref mut map) = val
        && map.contains_key("message")
    {
        if !map.contains_key("stack") {
            let name = map
                .get("name")
                .map_or_else(|| "Error".to_string(), JsValue::to_js_string);
            let msg = map
                .get("message")
                .map_or_else(String::new, JsValue::to_js_string);
            map.insert(
                "stack".to_string(),
                JsValue::Str(format!("{name}: {msg}\n{stack_str}")),
            );
        }
        return val;
    }
    let msg_s = val.to_js_string();
    let mut err_map = BTreeMap::new();
    err_map.insert("name".to_string(), JsValue::Str("Error".to_string()));
    err_map.insert("message".to_string(), JsValue::Str(msg_s.clone()));
    err_map.insert(
        "stack".to_string(),
        JsValue::Str(format!("Error: {msg_s}\n{stack_str}")),
    );
    JsValue::Object(err_map)
}

#[derive(Debug, Clone)]
struct MutationObservation {
    target_ref: String,
    child_list: bool,
    attributes: bool,
    attribute_old_value: bool,
    subtree: bool,
}

#[derive(Debug, Clone)]
struct MutationObserverEntry {
    id: u64,
    callback: JsValue,
    active: bool,
    observations: Vec<MutationObservation>,
    queue: Vec<JsValue>,
}

/// Sözlüksel kapanım (closure) ve yerel kapsam çerçevesi:
#[derive(Debug, Clone)]
struct ClosureFrame {
    vars: HashMap<String, JsValue>,
    parent: Option<Arc<Mutex<ClosureFrame>>>,
}

/// Kullanıcı tarafından tanımlanan bir JavaScript fonksiyonu (`function artir() { ... }`):
#[derive(Debug, Clone)]
struct JsFunction {
    params: Vec<String>,
    body: Vec<Token>,
    is_async: bool,
    captured_env: Option<Arc<Mutex<ClosureFrame>>>,
}

#[derive(Debug, Clone)]
struct JsClassDef {
    parent: Option<String>,
    constructor: Option<JsFunction>,
    methods: HashMap<String, JsFunction>,
}

fn lex_template_literal(chars: &[char], i: &mut usize, tokens: &mut Vec<Token>) {
    *i += 1; // açılış `` ` `` geç
    let len = chars.len();
    let mut parts: Vec<(String, Option<String>)> = Vec::new();
    let mut cur = String::new();

    while *i < len && chars[*i] != '`' {
        if chars[*i] == '\\' && *i + 1 < len {
            *i += 1;
            match chars[*i] {
                'n' => cur.push('\n'),
                't' => cur.push('\t'),
                'r' => cur.push('\r'),
                other => cur.push(other),
            }
            *i += 1;
            continue;
        }
        if chars[*i] == '$' && *i + 1 < len && chars[*i + 1] == '{' {
            *i += 2;
            let mut expr_src = String::new();
            let mut brace_depth = 1usize;
            while *i < len && brace_depth > 0 {
                let c = chars[*i];
                if c == '"' || c == '\'' || c == '`' {
                    let q = c;
                    expr_src.push(c);
                    *i += 1;
                    while *i < len && chars[*i] != q {
                        if chars[*i] == '\\' && *i + 1 < len {
                            expr_src.push(chars[*i]);
                            expr_src.push(chars[*i + 1]);
                            *i += 2;
                        } else {
                            expr_src.push(chars[*i]);
                            *i += 1;
                        }
                    }
                    if *i < len {
                        expr_src.push(chars[*i]);
                        *i += 1;
                    }
                    continue;
                }
                if c == '{' {
                    brace_depth += 1;
                    expr_src.push(c);
                    *i += 1;
                } else if c == '}' {
                    brace_depth -= 1;
                    if brace_depth == 0 {
                        *i += 1;
                        break;
                    }
                    expr_src.push(c);
                    *i += 1;
                } else {
                    expr_src.push(c);
                    *i += 1;
                }
            }
            parts.push((std::mem::take(&mut cur), Some(expr_src)));
            continue;
        }
        cur.push(chars[*i]);
        *i += 1;
    }
    if *i < len && chars[*i] == '`' {
        *i += 1;
    }

    if parts.is_empty() {
        tokens.push(Token::Str(cur));
        return;
    }

    tokens.push(Token::LParen);
    for (idx, (lit, expr_opt)) in parts.into_iter().enumerate() {
        if idx == 0 {
            tokens.push(Token::Str(lit));
        } else if !lit.is_empty() {
            tokens.push(Token::Plus);
            tokens.push(Token::Str(lit));
        }
        if let Some(expr_src) = expr_opt {
            tokens.push(Token::Plus);
            tokens.push(Token::LParen);
            tokens.extend(tokenize(&expr_src));
            tokens.push(Token::RParen);
        }
    }
    if !cur.is_empty() {
        tokens.push(Token::Plus);
        tokens.push(Token::Str(cur));
    }
    tokens.push(Token::RParen);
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

        // 4. Metin sabitleri (`"..."` veya `'...'`) ve Şablon Dizileri (`` `...${...}...` ``)
        if ch == '`' {
            lex_template_literal(&chars, &mut i, &mut tokens);
            continue;
        }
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
                "async" => Token::Async,
                "await" => Token::Await,
                "class" => Token::Class,
                "extends" => Token::Extends,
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
                let prev_allows_regex = match tokens.last() {
                    None => true,
                    Some(
                        Token::Number(_)
                        | Token::Str(_)
                        | Token::Regex(_, _)
                        | Token::True
                        | Token::False
                        | Token::Null
                        | Token::RParen
                        | Token::RBracket
                        | Token::PlusPlus
                        | Token::MinusMinus,
                    ) => false,
                    Some(Token::Ident(id)) => {
                        matches!(
                            id.as_str(),
                            "typeof" | "void" | "delete" | "in" | "instanceof" | "of"
                        )
                    }
                    Some(_) => true,
                };
                if prev_allows_regex
                    && let Some((pat, flags, next_i)) = try_lex_regex_literal(&chars, i)
                {
                    tokens.push(Token::Regex(pat, flags));
                    i = next_i;
                    continue;
                }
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
            '?' => {
                if i + 1 < len && chars[i + 1] == '?' {
                    tokens.push(Token::Nullish);
                    i += 2;
                } else {
                    tokens.push(Token::Question);
                    i += 1;
                }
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
                if i + 2 < len && chars[i + 1] == '.' && chars[i + 2] == '.' {
                    tokens.push(Token::DotDotDot);
                    i += 3;
                } else {
                    tokens.push(Token::Dot);
                    i += 1;
                }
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
    pub pass_timestamp: bool,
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
    pub signal_id: Option<u64>,
}

#[derive(Debug, Clone)]
enum PromiseOutcome {
    Fulfilled(JsValue),
    Rejected(JsValue),
}

#[derive(Debug, Clone)]
struct JsThenLink {
    on_fulfilled: Option<String>,
    on_rejected: Option<String>,
    is_finally: bool,
    next_promise_id: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PromiseGroupKind {
    All,
    AllSettled,
    Race,
}

#[derive(Debug, Clone)]
struct JsPromiseAllWaiter {
    kind: PromiseGroupKind,
    target_promise_id: u64,
    slots: Vec<Option<JsValue>>,
    member_ids: Vec<Option<u64>>,
}

#[derive(Debug, Clone)]
struct AsyncTryFrame {
    catch_param: Option<String>,
    catch_body: Vec<Token>,
    finally_body: Vec<Token>,
    after_tokens: Vec<Token>,
}

#[derive(Debug, Clone)]
struct JsAsyncContinuation {
    ret_pid: u64,
    assign_var: Option<String>,
    is_return_await: bool,
    rest_tokens: Vec<Token>,
    param_bindings: Vec<(String, JsValue)>,
    catch_frames: Vec<AsyncTryFrame>,
    closure_frame: Option<Arc<Mutex<ClosureFrame>>>,
}

#[derive(Debug, Clone)]
struct BroadcastHandle {
    id: u64,
    name: String,
    closed: bool,
    onmessage: Option<JsValue>,
    listeners: Vec<JsValue>,
}

/// Her bir tarayıcı sekmesine ait canlı JavaScript çalışma ortamı (Runtime):
/// Değişkenleri (`let sayac = 0`), fonksiyonları (`function artir() { ... }`),
/// `document.title` güncellemesini ve `console.log(...)` kayıtlarını saklar!
#[derive(Debug, Clone, Default)]
pub struct JsRuntime {
    pub variables: HashMap<String, JsValue>,
    functions: HashMap<String, JsFunction>,
    active_closure: Option<Arc<Mutex<ClosureFrame>>>,
    classes: HashMap<String, JsClassDef>,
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
    next_signal_id: u64,
    aborted_signals: HashSet<u64>,
    signal_reasons: HashMap<u64, JsValue>,
    next_promise_id: u64,
    resolved_promises: HashMap<u64, PromiseOutcome>,
    promise_then_links: HashMap<u64, Vec<JsThenLink>>,
    promise_bridge_targets: HashMap<u64, Vec<u64>>,
    promise_all_waiters: Vec<JsPromiseAllWaiter>,
    async_conts: HashMap<u64, JsAsyncContinuation>,
    next_async_cont_id: u64,
    next_async_tmp_id: u64,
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
    /// Etkin sayfa adresi (`location` / `history.pushState` / göreceli yol çözümleme için)
    pub page_url: String,
    /// `history.pushState` / `replaceState` / `location.hash` ile talep edilen yeni URL
    pub pending_history_url: Option<String>,
    /// `window.scrollTo` ile talep edilen dikey kaydırma konumu
    pub pending_scroll_y: Option<i32>,
    /// `el.scrollIntoView()` veya `location.hash` ile talep edilen hedef öğe kimliği
    pub pending_scroll_target: Option<String>,
    /// `performance.now()` / `requestAnimationFrame` başlangıç zamanı
    start_instant: Option<std::time::Instant>,
    /// `new Error().stack` izi için etkin çağrı yığını
    call_stack: Vec<String>,
    /// Kanonik DOM öğesi referansı -> `(olay_turu, dinleyici_cb)` listesi (`addEventListener` / `dispatchEvent`)
    dom_event_listeners: HashMap<String, Vec<(String, JsValue)>>,
    /// Son `dispatchEvent` içinde `event.stopPropagation()` çağrıldı mı?
    active_event_stop_propagation: bool,
    /// Canlı DOM değişim gözlemcileri (`MutationObserver`)
    mutation_observers: Vec<MutationObserverEntry>,
    next_observer_id: u64,
    /// `<canvas>` 2D piksel yüzeyleri (`data-anka-canvas` -> `CanvasSurface`)
    canvases: HashMap<String, canvas2d::CanvasSurface>,
    next_canvas_id: u64,
    canvas_gradients: HashMap<u64, CanvasGradientSpec>,
    next_canvas_grad_id: u64,
    /// Gerçek zamanlı ağ (`WebSocket` & `EventSource`) köprüsü ve açık oturumlar
    realtime_bridge: realtime::RealtimeBridgeSlot,
    realtime_handles: Vec<realtime::RealtimeHandle>,
    next_realtime_id: u64,
    /// `<img src>` ve `<video poster>` için çözülmüş RGBA piksel önbelleği (`src -> (w, h, rgba)`)
    image_pixels: HashMap<String, (u32, u32, Vec<u8>)>,
    /// Oynatma durumunda olan `<audio>` / `<video>` öğesi var mı?
    has_active_media: bool,
    next_media_id: u64,
    /// Aynı kökenli sekmeler arası `BroadcastChannel` uçları ve bekleyen yayın kuyruğu
    broadcast_handles: Vec<BroadcastHandle>,
    next_broadcast_id: u64,
    pub pending_broadcasts: Vec<(String, String)>,
}

impl JsRuntime {
    /// Yeni ve boş bir JavaScript çalışma zamanı oluşturur.
    pub fn new() -> Self {
        Self::default()
    }

    pub fn performance_now_ms(&mut self) -> f64 {
        let origin = self.start_instant.get_or_insert_with(std::time::Instant::now);
        (origin.elapsed().as_secs_f64() * 1000.0).max(0.001)
    }

    fn get_var(&self, name: &str) -> Option<JsValue> {
        let mut cur = self.active_closure.clone();
        while let Some(arc) = cur {
            let borrowed = arc.lock().unwrap();
            if let Some(v) = borrowed.vars.get(name) {
                return Some(v.clone());
            }
            let next = borrowed.parent.clone();
            drop(borrowed);
            cur = next;
        }
        self.variables.get(name).cloned()
    }

    fn has_var(&self, name: &str) -> bool {
        self.get_var(name).is_some()
    }

    fn declare_var(&mut self, name: String, val: JsValue) {
        if let Some(ref frame) = self.active_closure {
            frame.lock().unwrap().vars.insert(name, val);
        } else {
            self.variables.insert(name, val);
        }
    }

    fn assign_var(&mut self, name: String, val: JsValue) {
        let mut cur = self.active_closure.clone();
        while let Some(arc) = cur {
            let next = {
                let mut borrowed = arc.lock().unwrap();
                if let Some(slot) = borrowed.vars.get_mut(&name) {
                    *slot = val;
                    return;
                }
                borrowed.parent.clone()
            };
            cur = next;
        }
        if self.variables.contains_key(&name) || self.active_closure.is_none() {
            self.variables.insert(name, val);
        } else if let Some(ref frame) = self.active_closure {
            frame.lock().unwrap().vars.insert(name, val);
        }
    }

    fn with_var_mut<R>(&mut self, name: &str, f: impl FnOnce(&mut JsValue) -> R) -> Option<R> {
        let mut cur = self.active_closure.clone();
        while let Some(arc) = cur {
            let next = {
                let mut borrowed = arc.lock().unwrap();
                if let Some(v) = borrowed.vars.get_mut(name) {
                    return Some(f(v));
                }
                borrowed.parent.clone()
            };
            cur = next;
        }
        self.variables.get_mut(name).map(f)
    }

    fn remove_active_var(&mut self, name: &str) {
        if let Some(ref frame) = self.active_closure {
            frame.lock().unwrap().vars.remove(name);
        } else {
            self.variables.remove(name);
        }
    }

    /// Bekleyen `setTimeout`, `fetch` veya açık `WebSocket`/`EventSource` görevi varsa `true` döner (GUI timer döngüsü için).
    pub fn has_pending_async(&self) -> bool {
        self.has_active_media
            || !self.pending_timers.is_empty()
            || !self.pending_fetches.is_empty()
            || self.realtime_handles.iter().any(|h| match h.kind {
                realtime::RealtimeKind::WebSocket => h.ready_state < 3,
                realtime::RealtimeKind::EventSource => h.ready_state < 2,
            })
    }

    pub fn set_realtime_bridge(&mut self, bridge: Box<dyn realtime::JsRealtimeBridge>) {
        self.realtime_bridge = realtime::RealtimeBridgeSlot(Some(Arc::new(Mutex::new(bridge))));
    }

    /// `drawImage` / `img.width` için önceden çözülmüş RGBA piksel tamponunu kaydeder.
    pub fn register_image_pixels(&mut self, src: &str, width: u32, height: u32, rgba: Vec<u8>) {
        let expected = (width as usize).saturating_mul(height as usize).saturating_mul(4);
        if !src.trim().is_empty() && width > 0 && height > 0 && rgba.len() == expected {
            self.image_pixels.insert(src.to_string(), (width, height, rgba));
        }
    }

    /// DOM içinde hâlâ oynatılan (`data-anka-media-playing="1"`) `<audio>`/`<video>` var mı?
    pub fn has_playing_media(dom: &DomNode) -> bool {
        fn walk(n: &DomNode) -> bool {
            if let NodeType::Element(tag) = &n.node_type
                && (tag.eq_ignore_ascii_case("audio") || tag.eq_ignore_ascii_case("video"))
                && n.get_attribute("data-anka-media-playing") == Some("1")
            {
                return true;
            }
            n.children.iter().any(walk)
        }
        walk(dom)
    }

    /// DOM'daki `<audio>`/`<video>` öğelerine kimlik (`id`/`data-anka-ref`/`data-anka-media`) yoksa `data-anka-media` atar.
    pub fn ensure_media_ids(&mut self, dom: &mut DomNode) {
        fn walk(n: &mut DomNode, next_id: &mut u64) {
            if let NodeType::Element(tag) = &n.node_type
                && (tag.eq_ignore_ascii_case("audio") || tag.eq_ignore_ascii_case("video"))
                && n.get_attribute("id").is_none_or(|v| v.trim().is_empty())
                && n.get_attribute("data-anka-ref").is_none()
                && n.get_attribute("data-anka-media").is_none()
            {
                *next_id += 1;
                n.set_attribute("data-anka-media", &format!("m_{}", *next_id));
            }
            for ch in &mut n.children {
                walk(ch, next_id);
            }
        }
        let mut nid = self.next_media_id;
        walk(dom, &mut nid);
        self.next_media_id = nid;
        self.has_active_media = Self::has_playing_media(dom);
    }

    /// Eşleşen medya kaynağının bilinen WAV süresini DOM özniteliğine (`data-anka-media-dur`) işler.
    pub fn set_media_duration_by_src(dom: &mut DomNode, media_src: &str, duration_ms: u32) {
        fn walk(n: &mut DomNode, media_src: &str, duration_ms: u32) {
            if let NodeType::Element(tag) = &n.node_type
                && (tag.eq_ignore_ascii_case("audio") || tag.eq_ignore_ascii_case("video"))
            {
                let own_match = n.get_attribute("src") == Some(media_src);
                let child_match = n.children.iter().any(|ch| {
                    matches!(&ch.node_type, NodeType::Element(ct) if ct.eq_ignore_ascii_case("source"))
                        && ch.get_attribute("src") == Some(media_src)
                });
                if (own_match || child_match)
                    && n.get_attribute("data-anka-media-dur")
                        .and_then(|s| s.parse::<u32>().ok())
                        .unwrap_or(0)
                        == 0
                {
                    n.set_attribute("data-anka-media-dur", &duration_ms.to_string());
                }
            }
            for ch in &mut n.children {
                walk(ch, media_src, duration_ms);
            }
        }
        walk(dom, media_src, duration_ms);
    }

    fn with_media_node_mut<R>(
        &mut self,
        dom: &mut DomNode,
        media_ref: &str,
        f: impl FnOnce(&mut DomNode) -> R,
    ) -> Option<R> {
        if let Some(mid) = media_ref.strip_prefix("media:") {
            return dom.find_by_attr_mut("data-anka-media", mid).map(f);
        }
        self.with_target_node_mut(dom, media_ref, f)
    }

    /// Kullanıcı medya kontrol çubuğuna tıkladığında oynat/duraklat durumunu değiştirir.
    pub fn toggle_media_play(&mut self, dom: &mut DomNode, media_ref: &str) -> bool {
        let res = self.with_media_node_mut(dom, media_ref, |node| {
            let was_playing = node.get_attribute("data-anka-media-playing") == Some("1");
            let next_playing = !was_playing;
            if next_playing {
                let cur = node
                    .get_attribute("data-anka-media-cur")
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);
                let dur = node
                    .get_attribute("data-anka-media-dur")
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);
                if dur > 0 && cur >= dur {
                    node.set_attribute("data-anka-media-cur", "0");
                }
                node.set_attribute("data-anka-media-playing", "1");
            } else {
                node.set_attribute("data-anka-media-playing", "0");
            }
            let dispatch_id = node
                .get_attribute("id")
                .filter(|v| !v.trim().is_empty())
                .map(str::to_string)
                .or_else(|| {
                    node.get_attribute("data-anka-ref")
                        .map(|r| format!("created:{r}"))
                });
            (next_playing, dispatch_id)
        });
        self.has_active_media = Self::has_playing_media(dom);
        if let Some((next_playing, did_opt)) = res {
            if let Some(did) = did_opt {
                let ev = if next_playing { "play" } else { "pause" };
                self.dispatch_dom_event(dom, &did, JsValue::Str(ev.to_string()));
            }
            next_playing
        } else {
            false
        }
    }

    /// Kullanıcı medya ses simgesine tıkladığında sessiz (`muted`) durumunu değiştirir.
    pub fn toggle_media_mute(&mut self, dom: &mut DomNode, media_ref: &str) -> bool {
        let res = self.with_media_node_mut(dom, media_ref, |node| {
            let was_muted = node.get_attribute("muted").is_some()
                || node.get_attribute("data-anka-media-muted") == Some("1");
            let next_muted = !was_muted;
            node.set_attribute("data-anka-media-muted", if next_muted { "1" } else { "0" });
            if next_muted {
                node.set_attribute("muted", "");
            } else {
                node.remove_attribute("muted");
            }
            let dispatch_id = node
                .get_attribute("id")
                .filter(|v| !v.trim().is_empty())
                .map(str::to_string)
                .or_else(|| {
                    node.get_attribute("data-anka-ref")
                        .map(|r| format!("created:{r}"))
                });
            (next_muted, dispatch_id)
        });
        if let Some((next_muted, did_opt)) = res {
            if let Some(did) = did_opt {
                self.dispatch_dom_event(dom, &did, JsValue::Str("volumechange".to_string()));
            }
            next_muted
        } else {
            false
        }
    }

    fn extract_draw_image_source(
        &mut self,
        dom: &mut DomNode,
        src_val: &JsValue,
    ) -> Option<(u32, u32, Vec<u8>)> {
        match src_val {
            JsValue::ElementRef(eid) => {
                enum Lookup {
                    Canvas(Option<String>, u32, u32),
                    ImgSrc(String),
                }
                let lookup = self.with_target_node_mut(dom, eid, |node| {
                    if let NodeType::Element(tag) = &node.node_type {
                        if tag.eq_ignore_ascii_case("canvas") {
                            let cid = node.get_attribute("data-anka-canvas").map(str::to_string);
                            let w = node
                                .get_attribute("width")
                                .and_then(|s| s.trim().parse::<u32>().ok())
                                .unwrap_or(300);
                            let h = node
                                .get_attribute("height")
                                .and_then(|s| s.trim().parse::<u32>().ok())
                                .unwrap_or(150);
                            return Some(Lookup::Canvas(cid, w, h));
                        }
                        if tag.eq_ignore_ascii_case("img")
                            && let Some(src) = node.get_attribute("src")
                        {
                            return Some(Lookup::ImgSrc(src.to_string()));
                        }
                        if tag.eq_ignore_ascii_case("video")
                            && let Some(poster) = node.get_attribute("poster")
                        {
                            return Some(Lookup::ImgSrc(poster.to_string()));
                        }
                    }
                    None
                })??;
                match lookup {
                    Lookup::Canvas(Some(cid), w, h) => {
                        if let Some(s) = self.canvases.get(&cid) {
                            Some((s.width, s.height, s.rgba.clone()))
                        } else {
                            let bytes = (w as usize).saturating_mul(h as usize).saturating_mul(4);
                            Some((w, h, vec![0; bytes]))
                        }
                    }
                    Lookup::Canvas(None, w, h) => {
                        let bytes = (w as usize).saturating_mul(h as usize).saturating_mul(4);
                        Some((w, h, vec![0; bytes]))
                    }
                    Lookup::ImgSrc(src) => self.lookup_registered_image(&src),
                }
            }
            JsValue::Object(map) => {
                if let Some(JsValue::Str(cid)) = map.get("__canvas2d_ref")
                    && let Some(s) = self.canvases.get(cid)
                {
                    return Some((s.width, s.height, s.rgba.clone()));
                }
                None
            }
            _ => None,
        }
    }

    fn lookup_registered_image(&self, raw_src: &str) -> Option<(u32, u32, Vec<u8>)> {
        let trimmed = raw_src.trim();
        if let Some(found) = self.image_pixels.get(trimmed) {
            return Some(found.clone());
        }
        let no_leading = trimmed.trim_start_matches('/');
        for (k, v) in &self.image_pixels {
            if k == trimmed
                || k.ends_with(&format!("/{no_leading}"))
                || trimmed.ends_with(k.trim_start_matches('/'))
            {
                return Some(v.clone());
            }
        }
        None
    }

    pub fn snapshot_canvases(&self) -> HashMap<String, (u32, u32, Vec<u8>)> {
        self.canvases
            .iter()
            .map(|(k, surf)| (k.clone(), (surf.width, surf.height, surf.rgba.clone())))
            .collect()
    }

    pub fn get_canvas_bitmap(&self, cid: &str) -> Option<(u32, u32, Vec<u8>)> {
        self.canvases
            .get(cid)
            .map(|surf| (surf.width, surf.height, surf.rgba.clone()))
    }

    pub fn canvas_revision_sum(&self) -> u64 {
        self.canvases.values().map(|s| s.revision).sum()
    }

    fn ensure_canvas_surface(&mut self, dom: &mut DomNode, target_id: &str) -> (String, u32, u32) {
        let mut next_cid = self.next_canvas_id;
        let info = self.with_target_node_mut(dom, target_id, |node| {
            let cid = if let Some(existing) = node.get_attribute("data-anka-canvas")
                && !existing.trim().is_empty()
            {
                existing.trim().to_string()
            } else {
                next_cid += 1;
                let fresh = format!("cv_{next_cid}");
                node.set_attribute("data-anka-canvas", &fresh);
                fresh
            };
            let w = node
                .get_attribute("width")
                .and_then(|s| s.trim().parse::<u32>().ok())
                .unwrap_or(300)
                .clamp(1, 2048);
            let h = node
                .get_attribute("height")
                .and_then(|s| s.trim().parse::<u32>().ok())
                .unwrap_or(150)
                .clamp(1, 2048);
            (cid, w, h)
        });
        self.next_canvas_id = next_cid;
        let (cid, w, h) = info.unwrap_or_else(|| {
            self.next_canvas_id += 1;
            (format!("cv_{}", self.next_canvas_id), 300, 150)
        });
        self.canvases
            .entry(cid.clone())
            .or_insert_with(|| canvas2d::CanvasSurface::new(w, h));
        (cid, w, h)
    }

    fn sync_canvas_prop(&mut self, canvas_id: &str, prop: &str, val: &JsValue) {
        let grad_opt = if let JsValue::Object(gm) = val
            && let Some(JsValue::Number(gid_f)) = gm.get("__canvas_grad_id")
            && let Some((x0, y0, x1, y1, stops)) = self.canvas_gradients.get(&(*gid_f as u64))
        {
            Some(canvas2d::CanvasPaint::LinearGradient {
                x0: *x0,
                y0: *y0,
                x1: *x1,
                y1: *y1,
                stops: stops.clone(),
            })
        } else {
            None
        };
        let Some(surf) = self.canvases.get_mut(canvas_id) else {
            return;
        };
        match prop {
            "fillStyle" => {
                if let Some(g) = grad_opt {
                    surf.state.fill_paint = g;
                } else if let Some(c) = canvas2d::parse_canvas_color(&val.to_js_string()) {
                    surf.state.fill_paint = canvas2d::CanvasPaint::Color(c);
                }
            }
            "strokeStyle" => {
                if let Some(g) = grad_opt {
                    surf.state.stroke_paint = g;
                } else if let Some(c) = canvas2d::parse_canvas_color(&val.to_js_string()) {
                    surf.state.stroke_paint = canvas2d::CanvasPaint::Color(c);
                }
            }
            "lineWidth" => {
                let lw = val.to_number();
                if lw > 0.0 && lw.is_finite() {
                    surf.state.line_width = lw.clamp(0.1, 200.0);
                }
            }
            "globalAlpha" => {
                let a = val.to_number();
                if a.is_finite() && (0.0..=1.0).contains(&a) {
                    surf.state.global_alpha = a;
                }
            }
            "font" => {
                if let Some(px) = canvas2d::parse_css_font_px(&val.to_js_string()) {
                    surf.state.font_px = px;
                }
            }
            "textAlign" => {
                surf.state.text_align = val.to_js_string().to_ascii_lowercase();
            }
            _ => {}
        }
    }

    fn create_websocket(&mut self, raw_url: &str, protocols: &[String]) -> JsValue {
        self.next_realtime_id += 1;
        let js_id = self.next_realtime_id;
        let bridge_arc = self.realtime_bridge.0.clone();
        let conn_res = if let Some(ref b) = bridge_arc
            && let Ok(mut g) = b.lock()
        {
            g.ws_connect(raw_url, protocols)
        } else {
            Err("No realtime bridge configured".to_string())
        };
        let (bridge_id, init_state, immediate_err) = match conn_res {
            Ok(bid) => {
                let rs = bridge_arc
                    .as_ref()
                    .and_then(|b| b.lock().ok().map(|g| g.ws_ready_state(bid)))
                    .unwrap_or(0);
                (bid, rs, None)
            }
            Err(e) => (0, 3, Some(e)),
        };
        if let Some(err) = immediate_err {
            self.logs.push(format!("WebSocket hatasi ({raw_url}): {err}"));
        }
        let handle = realtime::RealtimeHandle {
            js_id,
            bridge_id,
            kind: realtime::RealtimeKind::WebSocket,
            url: raw_url.to_string(),
            protocol: protocols.first().cloned().unwrap_or_default(),
            ready_state: init_state,
            onopen: None,
            onmessage: None,
            onclose: None,
            onerror: None,
            listeners: Vec::new(),
        };
        let out = handle.build_js_object();
        self.realtime_handles.push(handle);
        out
    }

    fn create_eventsource(&mut self, raw_url: &str, last_id: Option<&str>) -> JsValue {
        self.next_realtime_id += 1;
        let js_id = self.next_realtime_id;
        let bridge_arc = self.realtime_bridge.0.clone();
        let conn_res = if let Some(ref b) = bridge_arc
            && let Ok(mut g) = b.lock()
        {
            g.sse_connect(raw_url, last_id)
        } else {
            Err("No realtime bridge configured".to_string())
        };
        let (bridge_id, init_state, immediate_err) = match conn_res {
            Ok(bid) => {
                let rs = bridge_arc
                    .as_ref()
                    .and_then(|b| b.lock().ok().map(|g| g.sse_ready_state(bid)))
                    .unwrap_or(0);
                (bid, rs, None)
            }
            Err(e) => (0, 2, Some(e)),
        };
        if let Some(err) = immediate_err {
            self.logs.push(format!("EventSource hatasi ({raw_url}): {err}"));
        }
        let handle = realtime::RealtimeHandle {
            js_id,
            bridge_id,
            kind: realtime::RealtimeKind::EventSource,
            url: raw_url.to_string(),
            protocol: String::new(),
            ready_state: init_state,
            onopen: None,
            onmessage: None,
            onclose: None,
            onerror: None,
            listeners: Vec::new(),
        };
        let out = handle.build_js_object();
        self.realtime_handles.push(handle);
        out
    }

    fn sync_realtime_prop(&mut self, map: &BTreeMap<String, JsValue>, prop: &str, val: &JsValue) {
        if let Some(JsValue::Number(bc_f)) = map.get("__bc_id") {
            let bc_id = *bc_f as u64;
            if prop == "onmessage"
                && let Some(h) = self.broadcast_handles.iter_mut().find(|h| h.id == bc_id)
            {
                h.onmessage = if matches!(val, JsValue::Null | JsValue::Undefined) {
                    None
                } else {
                    Some(val.clone())
                };
            }
            return;
        }
        let (kind, js_id) = if let Some(JsValue::Number(id_f)) = map.get("__ws_id") {
            (realtime::RealtimeKind::WebSocket, *id_f as u64)
        } else if let Some(JsValue::Number(id_f)) = map.get("__sse_id") {
            (realtime::RealtimeKind::EventSource, *id_f as u64)
        } else {
            return;
        };
        let Some(h) = self
            .realtime_handles
            .iter_mut()
            .find(|h| h.kind == kind && h.js_id == js_id)
        else {
            return;
        };
        let cb_opt = if matches!(val, JsValue::Null | JsValue::Undefined) {
            None
        } else {
            Some(val.clone())
        };
        match prop {
            "onopen" => h.onopen = cb_opt,
            "onmessage" => h.onmessage = cb_opt,
            "onclose" => h.onclose = cb_opt,
            "onerror" => h.onerror = cb_opt,
            _ => {}
        }
    }

    fn read_realtime_prop(&self, map: &BTreeMap<String, JsValue>, prop: &str) -> Option<JsValue> {
        if let Some(JsValue::Number(bc_f)) = map.get("__bc_id") {
            let bc_id = *bc_f as u64;
            let h = self.broadcast_handles.iter().find(|h| h.id == bc_id)?;
            return match prop {
                "name" => Some(JsValue::Str(h.name.clone())),
                _ => None,
            };
        }
        let (kind, js_id) = if let Some(JsValue::Number(id_f)) = map.get("__ws_id") {
            (realtime::RealtimeKind::WebSocket, *id_f as u64)
        } else if let Some(JsValue::Number(id_f)) = map.get("__sse_id") {
            (realtime::RealtimeKind::EventSource, *id_f as u64)
        } else {
            return None;
        };
        let h = self
            .realtime_handles
            .iter()
            .find(|h| h.kind == kind && h.js_id == js_id)?;
        match prop {
            "readyState" => Some(JsValue::Number(h.ready_state as f64)),
            "protocol" => Some(JsValue::Str(h.protocol.clone())),
            "url" => Some(JsValue::Str(h.url.clone())),
            _ => None,
        }
    }

    /// Diğer aynı kökenli sekmelere iletilmek üzere bekleyen `BroadcastChannel` mesajlarını alır.
    pub fn drain_outgoing_broadcasts(&mut self) -> Vec<(String, String)> {
        std::mem::take(&mut self.pending_broadcasts)
    }

    /// Dışarıdan (ör. başka bir sekmeden) gelen `BroadcastChannel` mesajını bu çalışma zamanındaki alıcılara iletir.
    pub fn deliver_broadcast(
        &mut self,
        channel: &str,
        json_payload: &str,
        origin: &str,
        dom: &mut DomNode,
    ) -> usize {
        self.dispatch_broadcast_to_handles(None, channel, json_payload, origin, dom)
    }

    fn dispatch_broadcast_to_handles(
        &mut self,
        sender_id: Option<u64>,
        channel: &str,
        json_payload: &str,
        origin: &str,
        dom: &mut DomNode,
    ) -> usize {
        let mut cbs: Vec<JsValue> = Vec::new();
        for h in &self.broadcast_handles {
            if !h.closed && h.name == channel && Some(h.id) != sender_id {
                if let Some(ref onmsg) = h.onmessage {
                    cbs.push(onmsg.clone());
                }
                cbs.extend(h.listeners.iter().cloned());
            }
        }
        if cbs.is_empty() {
            return 0;
        }
        let data_val = parse_json_str(json_payload)
            .unwrap_or_else(|| JsValue::Str(json_payload.to_string()));
        let mut ev = BTreeMap::new();
        ev.insert("__event_obj".to_string(), JsValue::Bool(true));
        ev.insert("type".to_string(), JsValue::Str("message".to_string()));
        ev.insert("data".to_string(), data_val);
        ev.insert("origin".to_string(), JsValue::Str(origin.to_string()));
        let ev_val = JsValue::Object(ev);
        let mut fired = 0usize;
        for cb in cbs {
            let code = cb.to_js_string();
            if !code.trim().is_empty() {
                self.invoke_callback(&code, vec![ev_val.clone()], dom);
                fired += 1;
            }
        }
        fired
    }

    /// Açık `WebSocket` ve `EventSource` bağlantılarından gelen ağ olaylarını ilgili JS dinleyicilerine dağıtır.
    pub fn poll_realtime_network(&mut self, dom: &mut DomNode) -> usize {
        let Some(bridge_arc) = self.realtime_bridge.0.clone() else {
            return 0;
        };
        let mut total_dispatched = 0usize;
        for _pass in 0..4 {
            let (ws_evs, sse_evs) = {
                let Ok(mut g) = bridge_arc.lock() else {
                    break;
                };
                (g.ws_drain(), g.sse_drain())
            };
            let mut dispatch_list = Vec::new();
            for (bid, ev) in ws_evs {
                if let Some(h) = self.realtime_handles.iter_mut().find(|h| {
                    h.kind == realtime::RealtimeKind::WebSocket && h.bridge_id == bid
                }) {
                    match &ev {
                        realtime::RealtimeEventKind::Open { protocol } => {
                            h.ready_state = 1;
                            if !protocol.is_empty() {
                                h.protocol = protocol.clone();
                            }
                        }
                        realtime::RealtimeEventKind::Close { .. } => {
                            h.ready_state = 3;
                        }
                        _ => {}
                    }
                    dispatch_list.push((h.clone(), ev));
                }
            }
            for (bid, ev) in sse_evs {
                if let Some(h) = self.realtime_handles.iter_mut().find(|h| {
                    h.kind == realtime::RealtimeKind::EventSource && h.bridge_id == bid
                }) {
                    match &ev {
                        realtime::RealtimeEventKind::Open { .. } => h.ready_state = 1,
                        realtime::RealtimeEventKind::Error(_) => h.ready_state = 2,
                        _ => {}
                    }
                    dispatch_list.push((h.clone(), ev));
                }
            }

            // Olay öncesi güncel readyState sorgusu için bridge ile senkronize et
            if let Ok(g) = bridge_arc.lock() {
                for h in &mut self.realtime_handles {
                    if h.bridge_id != 0 {
                        h.ready_state = match h.kind {
                            realtime::RealtimeKind::WebSocket => g.ws_ready_state(h.bridge_id),
                            realtime::RealtimeKind::EventSource => g.sse_ready_state(h.bridge_id),
                        };
                    }
                }
            }

            let mut pass_dispatched = 0usize;
            for (h, ev) in dispatch_list {
                let ev_js = realtime::build_realtime_event_js(&ev, &h.url);
                let ev_name = match &ev {
                    realtime::RealtimeEventKind::Open { .. } => "open".to_string(),
                    realtime::RealtimeEventKind::Message { event_type, .. } => event_type.clone(),
                    realtime::RealtimeEventKind::Close { .. } => "close".to_string(),
                    realtime::RealtimeEventKind::Error(_) => "error".to_string(),
                };
                let prop_cb = match &ev {
                    realtime::RealtimeEventKind::Open { .. } => h.onopen.as_ref(),
                    realtime::RealtimeEventKind::Message { event_type, .. }
                        if event_type == "message" =>
                    {
                        h.onmessage.as_ref()
                    }
                    realtime::RealtimeEventKind::Close { .. } => h.onclose.as_ref(),
                    realtime::RealtimeEventKind::Error(_) => h.onerror.as_ref(),
                    _ => None,
                };
                if let Some(cb) = prop_cb {
                    let _ = self.invoke_callback_value(cb, vec![ev_js.clone()], dom);
                    pass_dispatched += 1;
                }
                for (lt, lcb) in &h.listeners {
                    if lt == &ev_name {
                        let _ = self.invoke_callback_value(lcb, vec![ev_js.clone()], dom);
                        pass_dispatched += 1;
                    }
                }
            }
            if pass_dispatched == 0 {
                break;
            }
            total_dispatched += pass_dispatched;
            self.flush_mutation_observers(dom);
        }
        total_dispatched
    }

    fn alloc_promise(&mut self) -> u64 {
        self.next_promise_id += 1;
        self.next_promise_id
    }

    fn invoke_callback_checked(
        &mut self,
        callback: &str,
        args: Vec<JsValue>,
        dom: &mut DomNode,
    ) -> Result<JsValue, JsValue> {
        let prev_throw = self.pending_throw.take();
        let val = self.invoke_callback(callback, args, dom);
        if let Some(err) = self.pending_throw.take() {
            self.pending_throw = prev_throw;
            return Err(err);
        }
        self.pending_throw = prev_throw;
        Ok(val)
    }

    fn dispatch_promise_link(
        &mut self,
        link: &JsThenLink,
        outcome: &PromiseOutcome,
        dom: &mut DomNode,
    ) -> PromiseOutcome {
        if link.is_finally {
            if let Some(cb) = &link.on_fulfilled
                && let Err(err) = self.invoke_callback_checked(cb, Vec::new(), dom)
            {
                return PromiseOutcome::Rejected(err);
            }
            return outcome.clone();
        }
        match outcome {
            PromiseOutcome::Fulfilled(val) => {
                if let Some(cb) = &link.on_fulfilled {
                    match self.invoke_callback_checked(cb, vec![val.clone()], dom) {
                        Ok(ret) => PromiseOutcome::Fulfilled(ret),
                        Err(err) => PromiseOutcome::Rejected(err),
                    }
                } else {
                    PromiseOutcome::Fulfilled(val.clone())
                }
            }
            PromiseOutcome::Rejected(reason) => {
                if let Some(cb) = &link.on_rejected {
                    match self.invoke_callback_checked(cb, vec![reason.clone()], dom) {
                        Ok(ret) => PromiseOutcome::Fulfilled(ret),
                        Err(err) => PromiseOutcome::Rejected(err),
                    }
                } else {
                    PromiseOutcome::Rejected(reason.clone())
                }
            }
        }
    }

    fn attach_promise_link(
        &mut self,
        pid: u64,
        on_fulfilled: Option<String>,
        on_rejected: Option<String>,
        is_finally: bool,
        dom: &mut DomNode,
    ) -> u64 {
        let next_pid = self.alloc_promise();
        let link = JsThenLink {
            on_fulfilled: on_fulfilled.and_then(|s| {
                let t = s.trim().to_string();
                (!t.is_empty()).then_some(t)
            }),
            on_rejected: on_rejected.and_then(|s| {
                let t = s.trim().to_string();
                (!t.is_empty()).then_some(t)
            }),
            is_finally,
            next_promise_id: next_pid,
        };
        if let Some(settled) = self.resolved_promises.get(&pid).cloned() {
            let next_outcome = self.dispatch_promise_link(&link, &settled, dom);
            self.settle_promise(next_pid, next_outcome, dom);
            return next_pid;
        }
        if !link.is_finally
            && let Some(ref ok_cb) = link.on_fulfilled
            && let Some(task) = self
                .pending_fetches
                .iter_mut()
                .find(|t| t.promise_id == pid && t.callback.is_empty())
        {
            task.callback = ok_cb.clone();
        }
        self.promise_then_links.entry(pid).or_default().push(link);
        next_pid
    }

    fn settle_promise(&mut self, pid: u64, outcome: PromiseOutcome, dom: &mut DomNode) {
        if let PromiseOutcome::Fulfilled(JsValue::Promise(inner_pid)) = &outcome {
            let inner_pid = *inner_pid;
            if inner_pid != pid {
                if let Some(inner_outcome) = self.resolved_promises.get(&inner_pid).cloned() {
                    self.settle_promise(pid, inner_outcome, dom);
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
        if self.resolved_promises.contains_key(&pid) {
            return;
        }

        self.resolved_promises.insert(pid, outcome.clone());

        if let Some(bridges) = self.promise_bridge_targets.remove(&pid) {
            for target_pid in bridges {
                self.settle_promise(target_pid, outcome.clone(), dom);
            }
        }

        if let Some(links) = self.promise_then_links.remove(&pid) {
            for link in links {
                let next_outcome = self.dispatch_promise_link(&link, &outcome, dom);
                self.settle_promise(link.next_promise_id, next_outcome, dom);
            }
        }

        let mut completed_groups: Vec<(u64, PromiseOutcome)> = Vec::new();
        let mut idx = 0usize;
        while idx < self.promise_all_waiters.len() {
            let waiter = &mut self.promise_all_waiters[idx];
            if !waiter.member_ids.contains(&Some(pid)) {
                idx += 1;
                continue;
            }
            match waiter.kind {
                PromiseGroupKind::Race => {
                    let done = self.promise_all_waiters.remove(idx);
                    completed_groups.push((done.target_promise_id, outcome.clone()));
                }
                PromiseGroupKind::All => match &outcome {
                    PromiseOutcome::Fulfilled(val) => {
                        for (slot_i, mid_opt) in waiter.member_ids.iter().enumerate() {
                            if *mid_opt == Some(pid) && waiter.slots[slot_i].is_none() {
                                waiter.slots[slot_i] = Some(val.clone());
                            }
                        }
                        if waiter.slots.iter().all(Option::is_some) {
                            let done = self.promise_all_waiters.remove(idx);
                            let arr = done.slots.into_iter().flatten().collect();
                            completed_groups.push((
                                done.target_promise_id,
                                PromiseOutcome::Fulfilled(JsValue::Array(arr)),
                            ));
                        } else {
                            idx += 1;
                        }
                    }
                    PromiseOutcome::Rejected(reason) => {
                        let done = self.promise_all_waiters.remove(idx);
                        completed_groups.push((
                            done.target_promise_id,
                            PromiseOutcome::Rejected(reason.clone()),
                        ));
                    }
                },
                PromiseGroupKind::AllSettled => {
                    let item_obj = make_settled_outcome_obj(&outcome);
                    for (slot_i, mid_opt) in waiter.member_ids.iter().enumerate() {
                        if *mid_opt == Some(pid) && waiter.slots[slot_i].is_none() {
                            waiter.slots[slot_i] = Some(item_obj.clone());
                        }
                    }
                    if waiter.slots.iter().all(Option::is_some) {
                        let done = self.promise_all_waiters.remove(idx);
                        let arr = done.slots.into_iter().flatten().collect();
                        completed_groups.push((
                            done.target_promise_id,
                            PromiseOutcome::Fulfilled(JsValue::Array(arr)),
                        ));
                    } else {
                        idx += 1;
                    }
                }
            }
        }
        for (group_pid, group_outcome) in completed_groups {
            self.settle_promise(group_pid, group_outcome, dom);
        }
    }

    /// Bekleyen bir Promise'i değerle çözer; bağlı `.then(...)`/`.finally(...)` zincirlerini ve `Promise.all` gruplarını tetikler.
    pub fn resolve_promise(&mut self, pid: u64, value: JsValue, dom: &mut DomNode) {
        self.settle_promise(pid, PromiseOutcome::Fulfilled(value), dom);
    }

    /// Bekleyen bir Promise'i hatayla reddeder; bağlı `.catch(...)`/`.then(_, err)`/`.finally(...)` zincirlerini tetikler.
    pub fn reject_promise(&mut self, pid: u64, reason: JsValue, dom: &mut DomNode) {
        self.settle_promise(pid, PromiseOutcome::Rejected(reason), dom);
    }

    /// `fetch(...)` ağ yanıtı geldiğinde tekli veya zincirli `.then(...)` / `Promise.all(...)` akışını tamamlar.
    pub fn complete_fetch_task(&mut self, task: &JsFetchTask, resp: JsValue, dom: &mut DomNode) {
        if self.promise_then_links.contains_key(&task.promise_id) || task.callback.trim().is_empty() {
            self.resolve_promise(task.promise_id, resp, dom);
        } else {
            match self.invoke_callback_checked(&task.callback, vec![resp], dom) {
                Ok(ret) => self.resolve_promise(task.promise_id, ret, dom),
                Err(err) => self.reject_promise(task.promise_id, err, dom),
            }
        }
    }

    /// `fetch(...)` ağ/adres hatasıyla başarısız olduğunda Promise'i reddederek `.catch(...)`/`.finally(...)` akışını çalıştırır.
    pub fn reject_fetch_task(&mut self, task: &JsFetchTask, reason: JsValue, dom: &mut DomNode) {
        self.reject_promise(task.promise_id, reason, dom);
    }

    pub fn is_fetch_aborted(&self, task: &JsFetchTask) -> bool {
        task.signal_id
            .is_some_and(|sid| self.aborted_signals.contains(&sid))
    }

    pub fn abort_reason_for(&self, task: &JsFetchTask) -> JsValue {
        if let Some(sid) = task.signal_id
            && let Some(r) = self.signal_reasons.get(&sid)
        {
            return r.clone();
        }
        make_abort_error(None)
    }

    fn alloc_signal(&mut self) -> u64 {
        self.next_signal_id += 1;
        self.next_signal_id
    }

    fn trigger_abort(&mut self, signal_id: u64, reason: Option<JsValue>, dom: &mut DomNode) {
        let abort_err = make_abort_error(reason);
        self.aborted_signals.insert(signal_id);
        self.signal_reasons.insert(signal_id, abort_err.clone());
        let mut kept = Vec::with_capacity(self.pending_fetches.len());
        let mut aborted = Vec::new();
        for task in self.pending_fetches.drain(..) {
            if task.signal_id == Some(signal_id) {
                aborted.push(task);
            } else {
                kept.push(task);
            }
        }
        self.pending_fetches = kept;
        for task in aborted {
            self.reject_fetch_task(&task, abort_err.clone(), dom);
        }
    }

    fn resolve_class_method(
        &self,
        class_name: &str,
        method_name: &str,
    ) -> Option<(String, JsFunction)> {
        let mut cur = Some(class_name.to_string());
        for _ in 0..16 {
            let name = cur?;
            let cls = self.classes.get(&name)?;
            if let Some(m) = cls.methods.get(method_name) {
                return Some((name, m.clone()));
            }
            cur = cls.parent.clone();
        }
        None
    }

    fn call_method_with_this(
        &mut self,
        class_name: &str,
        mut this_obj: JsValue,
        func: &JsFunction,
        args: Vec<JsValue>,
        dom: &mut DomNode,
        steps: &mut usize,
    ) -> (JsValue, JsValue) {
        if func.is_async {
            let ret_pid = self.alloc_promise();
            let mut param_bindings = resolve_fn_param_values(&func.params, &args);
            param_bindings.push(("this".to_string(), this_obj.clone()));
            param_bindings.push(("__super_class".to_string(), JsValue::Str(class_name.to_string())));
            let closure = Arc::new(Mutex::new(ClosureFrame {
                vars: HashMap::new(),
                parent: func.captured_env.clone(),
            }));
            self.run_async_with_params(
                ret_pid,
                func.body.clone(),
                param_bindings,
                Vec::new(),
                Some(closure),
                dom,
                steps,
            );
            return (JsValue::Promise(ret_pid), this_obj);
        }

        let mut frame_vars = HashMap::new();
        frame_vars.insert("this".to_string(), this_obj.clone());
        frame_vars.insert(
            "__super_class".to_string(),
            JsValue::Str(class_name.to_string()),
        );
        for (k, v) in resolve_fn_param_values(&func.params, &args) {
            frame_vars.insert(k, v);
        }
        let frame = Arc::new(Mutex::new(ClosureFrame {
            vars: frame_vars,
            parent: func.captured_env.clone(),
        }));
        self.call_stack.push(format!("{class_name}.{ctor_or_method}", ctor_or_method = "method"));
        let prev_closure = self.active_closure.replace(Arc::clone(&frame));
        let mut body_flow = self.exec_block_flow(&func.body, dom, steps);
        self.call_stack.pop();
        this_obj = frame
            .lock()
            .unwrap()
            .vars
            .get("this")
            .cloned()
            .unwrap_or(this_obj);
        self.active_closure = prev_closure;

        let ret = match &mut body_flow {
            LoopFlow::Throw(err) => {
                self.pending_throw = Some(err.clone());
                JsValue::Undefined
            }
            LoopFlow::Normal(v) | LoopFlow::Return(v) => v.clone(),
            LoopFlow::Break | LoopFlow::Continue => JsValue::Undefined,
        };
        (ret, this_obj)
    }

    fn instantiate_class(
        &mut self,
        class_name: &str,
        args: Vec<JsValue>,
        dom: &mut DomNode,
        steps: &mut usize,
    ) -> JsValue {
        let mut map = BTreeMap::new();
        map.insert("__class".to_string(), JsValue::Str(class_name.to_string()));
        let instance = JsValue::Object(map);
        let ctor_opt = self
            .classes
            .get(class_name)
            .and_then(|c| c.constructor.clone());
        if let Some(ctor) = ctor_opt {
            let (ret, updated) =
                self.call_method_with_this(class_name, instance, &ctor, args, dom, steps);
            if matches!(ret, JsValue::Object(_)) {
                return ret;
            }
            return updated;
        }
        instance
    }

    /// Tanımlı fonksiyonu (`name`) veya kapanım tutan değişkeni verilen argümanlarla çalıştırır.
    fn call_function_by_name(
        &mut self,
        name: &str,
        args: Vec<JsValue>,
        dom: &mut DomNode,
        steps: &mut usize,
    ) -> JsValue {
        let resolved_fn = if let Some(JsValue::Str(s)) = self.get_var(name)
            && let Some(target) = s.strip_suffix("()")
            && let Some(f) = self.functions.get(target).cloned()
        {
            Some(f)
        } else {
            self.functions.get(name).cloned()
        };
        let Some(func) = resolved_fn else {
            return JsValue::Undefined;
        };
        if func.is_async {
            let ret_pid = self.alloc_promise();
            let param_bindings = resolve_fn_param_values(&func.params, &args);
            let closure = Arc::new(Mutex::new(ClosureFrame {
                vars: HashMap::new(),
                parent: func.captured_env.clone(),
            }));
            self.run_async_with_params(
                ret_pid,
                func.body,
                param_bindings,
                Vec::new(),
                Some(closure),
                dom,
                steps,
            );
            return JsValue::Promise(ret_pid);
        }
        let mut frame_vars = HashMap::new();
        for (k, v) in resolve_fn_param_values(&func.params, &args) {
            frame_vars.insert(k, v);
        }
        let frame = Arc::new(Mutex::new(ClosureFrame {
            vars: frame_vars,
            parent: func.captured_env.clone(),
        }));
        self.call_stack.push(name.to_string());
        let prev_closure = self.active_closure.replace(frame);
        let mut body_flow = self.exec_block_flow(&func.body, dom, steps);
        self.active_closure = prev_closure;
        self.call_stack.pop();
        match &mut body_flow {
            LoopFlow::Throw(err) => {
                self.pending_throw = Some(err.clone());
                JsValue::Undefined
            }
            LoopFlow::Normal(v) | LoopFlow::Return(v) => v.clone(),
            LoopFlow::Break | LoopFlow::Continue => JsValue::Undefined,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn run_async_with_params(
        &mut self,
        ret_pid: u64,
        stream: Vec<Token>,
        mut param_bindings: Vec<(String, JsValue)>,
        catch_frames: Vec<AsyncTryFrame>,
        closure_frame: Option<Arc<Mutex<ClosureFrame>>>,
        dom: &mut DomNode,
        steps: &mut usize,
    ) {
        let prev_closure = std::mem::replace(&mut self.active_closure, closure_frame.clone());
        let mut saved = Vec::new();
        if let Some(ref frame) = closure_frame {
            let mut f = frame.lock().unwrap();
            for (pname, pval) in &param_bindings {
                f.vars.insert(pname.clone(), pval.clone());
            }
        } else {
            saved.reserve(param_bindings.len());
            for (pname, pval) in &param_bindings {
                saved.push((pname.clone(), self.variables.get(pname).cloned()));
                self.variables.insert(pname.clone(), pval.clone());
            }
        }
        let mut state_stream = stream;
        let mut state_catch = catch_frames;
        let mut pos = 0usize;

        enum AsyncStepBreak {
            Suspend(u64, Option<String>, bool, Vec<Token>, Vec<AsyncTryFrame>),
            Fulfilled(JsValue),
            Rejected(JsValue),
        }

        let outcome = loop {
            if *steps >= 10_000 {
                break AsyncStepBreak::Fulfilled(JsValue::Undefined);
            }
            *steps += 1;

            while pos < state_stream.len() && matches!(state_stream[pos], Token::Semicolon) {
                pos += 1;
            }
            if pos >= state_stream.len() {
                if let Some(frame) = state_catch.pop() {
                    if !frame.finally_body.is_empty() {
                        let mut next = frame.finally_body;
                        next.extend(frame.after_tokens);
                        state_stream = next;
                        pos = 0;
                        continue;
                    }
                    state_stream = frame.after_tokens;
                    pos = 0;
                    continue;
                }
                break AsyncStepBreak::Fulfilled(JsValue::Undefined);
            }

            // Try bloğu `await` içeriyorsa coroutine catch yığınına it:
            if matches!(state_stream.get(pos), Some(Token::Try)) {
                let mut scan = pos + 1;
                let try_body = extract_brace_block(&state_stream, &mut scan);
                let mut catch_param: Option<String> = None;
                let mut catch_body = Vec::new();
                if matches!(state_stream.get(scan), Some(Token::Catch)) {
                    scan += 1;
                    if matches!(state_stream.get(scan), Some(Token::LParen)) {
                        scan += 1;
                        if let Some(Token::Ident(pname)) = state_stream.get(scan).cloned() {
                            catch_param = Some(pname);
                        }
                        while scan < state_stream.len() && !matches!(state_stream[scan], Token::RParen) {
                            scan += 1;
                        }
                        if matches!(state_stream.get(scan), Some(Token::RParen)) {
                            scan += 1;
                        }
                    }
                    if matches!(state_stream.get(scan), Some(Token::LBrace)) {
                        catch_body = extract_brace_block(&state_stream, &mut scan);
                    }
                }
                let finally_body = if matches!(state_stream.get(scan), Some(Token::Finally)) {
                    scan += 1;
                    if matches!(state_stream.get(scan), Some(Token::LBrace)) {
                        extract_brace_block(&state_stream, &mut scan)
                    } else {
                        Vec::new()
                    }
                } else {
                    Vec::new()
                };
                if tokens_contain_await_shallow(&try_body)
                    || tokens_contain_await_shallow(&catch_body)
                    || tokens_contain_await_shallow(&finally_body)
                {
                    let after_tokens = state_stream[scan..].to_vec();
                    state_catch.push(AsyncTryFrame {
                        catch_param,
                        catch_body,
                        finally_body,
                        after_tokens,
                    });
                    state_stream = try_body;
                    pos = 0;
                    continue;
                }
            }

            // `if (...) { ... } else { ... }` `await` içeriyorsa dallanıp sürdür:
            if matches!(state_stream.get(pos), Some(Token::If)) {
                let mut scan = pos + 1;
                let cond_toks = extract_paren_block(&state_stream, &mut scan);
                let then_blk = if matches!(state_stream.get(scan), Some(Token::LBrace)) {
                    extract_brace_block(&state_stream, &mut scan)
                } else {
                    Vec::new()
                };
                let else_blk = if matches!(state_stream.get(scan), Some(Token::Else)) {
                    scan += 1;
                    if matches!(state_stream.get(scan), Some(Token::LBrace)) {
                        extract_brace_block(&state_stream, &mut scan)
                    } else {
                        Vec::new()
                    }
                } else {
                    Vec::new()
                };
                if tokens_contain_await_shallow(&cond_toks)
                    || tokens_contain_await_shallow(&then_blk)
                    || tokens_contain_await_shallow(&else_blk)
                {
                    if let Some((tmp_stmt, rewritten_cond)) =
                        self.try_hoist_await_expr(&cond_toks)
                    {
                        let mut next = tmp_stmt;
                        next.push(Token::If);
                        next.push(Token::LParen);
                        next.extend(rewritten_cond);
                        next.push(Token::RParen);
                        next.push(Token::LBrace);
                        next.extend(then_blk);
                        next.push(Token::RBrace);
                        if !else_blk.is_empty() {
                            next.push(Token::Else);
                            next.push(Token::LBrace);
                            next.extend(else_blk);
                            next.push(Token::RBrace);
                        }
                        next.extend_from_slice(&state_stream[scan..]);
                        state_stream = next;
                        pos = 0;
                        continue;
                    }
                    let mut cpos = 0;
                    let cond_ok = self.eval_expr(&cond_toks, &mut cpos, dom, steps).is_truthy();
                    if let Some(err) = self.pending_throw.take() {
                        match self.handle_async_exception(err, &mut state_catch, &mut state_stream, &mut pos, &mut param_bindings, dom) {
                            Ok(()) => continue,
                            Err(fatal) => break AsyncStepBreak::Rejected(fatal),
                        }
                    }
                    let chosen = if cond_ok { then_blk } else { else_blk };
                    let mut next = chosen;
                    next.extend_from_slice(&state_stream[scan..]);
                    state_stream = next;
                    pos = 0;
                    continue;
                }
            }

            // `while (...) { ... }` gövdesinde `await` varsa adım adım aç:
            if matches!(state_stream.get(pos), Some(Token::While)) {
                let mut scan = pos + 1;
                let cond_toks = extract_paren_block(&state_stream, &mut scan);
                let body_blk = if matches!(state_stream.get(scan), Some(Token::LBrace)) {
                    extract_brace_block(&state_stream, &mut scan)
                } else {
                    Vec::new()
                };
                if tokens_contain_await_shallow(&body_blk) {
                    let mut cpos = 0;
                    let cond_ok = self.eval_expr(&cond_toks, &mut cpos, dom, steps).is_truthy();
                    if let Some(err) = self.pending_throw.take() {
                        match self.handle_async_exception(err, &mut state_catch, &mut state_stream, &mut pos, &mut param_bindings, dom) {
                            Ok(()) => continue,
                            Err(fatal) => break AsyncStepBreak::Rejected(fatal),
                        }
                    }
                    if cond_ok {
                        let mut next = body_blk;
                        next.extend_from_slice(&state_stream[pos..]);
                        state_stream = next;
                        pos = 0;
                        continue;
                    } else {
                        pos = scan;
                        continue;
                    }
                }
            }

            let stmt_end = next_statement_end(&state_stream, pos);
            let stmt = &state_stream[pos..stmt_end];

            if tokens_contain_await_shallow(stmt) {
                let stmt_trim_end = stmt
                    .iter()
                    .rposition(|t| !matches!(t, Token::Semicolon))
                    .map_or(0, |i| i + 1);
                let core = &stmt[..stmt_trim_end];

                // Doğrudan formlar:
                // 1) `return await expr;`
                // 2) `let/const/var name = await expr;`
                // 3) `name = await expr;`
                // 4) `await expr;`
                enum DirectAwaitKind<'a> {
                    Return(&'a [Token]),
                    VarDecl(String, &'a [Token]),
                    Assign(String, &'a [Token]),
                    Expr(&'a [Token]),
                }
                let direct_opt = match core {
                    [Token::Return, Token::Await, rest @ ..]
                        if !tokens_contain_await_shallow(rest) =>
                    {
                        Some(DirectAwaitKind::Return(rest))
                    }
                    [Token::Let | Token::Const | Token::Var, Token::Ident(vn), Token::Eq, Token::Await, rest @ ..]
                        if !tokens_contain_await_shallow(rest) =>
                    {
                        Some(DirectAwaitKind::VarDecl(vn.clone(), rest))
                    }
                    [Token::Ident(vn), Token::Eq, Token::Await, rest @ ..]
                        if !tokens_contain_await_shallow(rest) =>
                    {
                        Some(DirectAwaitKind::Assign(vn.clone(), rest))
                    }
                    [Token::Await, rest @ ..] if !tokens_contain_await_shallow(rest) => {
                        Some(DirectAwaitKind::Expr(rest))
                    }
                    _ => None,
                };

                if let Some(kind) = direct_opt {
                    let (is_ret, assign_var, rhs_toks) = match kind {
                        DirectAwaitKind::Return(r) => (true, None, r),
                        DirectAwaitKind::VarDecl(n, r) | DirectAwaitKind::Assign(n, r) => {
                            (false, Some(n), r)
                        }
                        DirectAwaitKind::Expr(r) => (false, None, r),
                    };
                    let mut epos = 0;
                    let awaited = self.eval_expr(rhs_toks, &mut epos, dom, steps);
                    if let Some(err) = self.pending_throw.take() {
                        match self.handle_async_exception(err, &mut state_catch, &mut state_stream, &mut pos, &mut param_bindings, dom) {
                            Ok(()) => continue,
                            Err(fatal) => break AsyncStepBreak::Rejected(fatal),
                        }
                    }
                    match awaited {
                        JsValue::Promise(wpid) => {
                            if let Some(settled) = self.resolved_promises.get(&wpid).cloned() {
                                match settled {
                                    PromiseOutcome::Fulfilled(v) => {
                                        if is_ret {
                                            break AsyncStepBreak::Fulfilled(v);
                                        }
                                        if let Some(vn) = assign_var {
                                            self.declare_var(vn.clone(), v.clone());
                                            if let Some((_, bv)) = param_bindings.iter_mut().find(|(p, _)| *p == vn) {
                                                *bv = v;
                                            }
                                        }
                                        pos = stmt_end;
                                        continue;
                                    }
                                    PromiseOutcome::Rejected(err) => {
                                        match self.handle_async_exception(err, &mut state_catch, &mut state_stream, &mut pos, &mut param_bindings, dom) {
                                            Ok(()) => continue,
                                            Err(fatal) => break AsyncStepBreak::Rejected(fatal),
                                        }
                                    }
                                }
                            } else {
                                break AsyncStepBreak::Suspend(
                                    wpid,
                                    assign_var,
                                    is_ret,
                                    state_stream[stmt_end..].to_vec(),
                                    state_catch,
                                );
                            }
                        }
                        other => {
                            if is_ret {
                                break AsyncStepBreak::Fulfilled(other);
                            }
                            if let Some(vn) = assign_var {
                                self.declare_var(vn.clone(), other.clone());
                                if let Some((_, bv)) = param_bindings.iter_mut().find(|(p, _)| *p == vn) {
                                    *bv = other;
                                }
                            }
                            pos = stmt_end;
                            continue;
                        }
                    }
                } else if let Some((tmp_stmt, rewritten_stmt)) = self.try_hoist_await_expr(core) {
                    let mut next = tmp_stmt;
                    next.extend(rewritten_stmt);
                    next.push(Token::Semicolon);
                    next.extend_from_slice(&state_stream[stmt_end..]);
                    state_stream = next;
                    pos = 0;
                    continue;
                }
            }

            let stmt_owned = stmt.to_vec();
            match self.exec_block_flow(&stmt_owned, dom, steps) {
                LoopFlow::Normal(_) => {
                    pos = stmt_end;
                }
                LoopFlow::Return(v) => break AsyncStepBreak::Fulfilled(v),
                LoopFlow::Throw(err) => {
                    match self.handle_async_exception(err, &mut state_catch, &mut state_stream, &mut pos, &mut param_bindings, dom) {
                        Ok(()) => continue,
                        Err(fatal) => break AsyncStepBreak::Rejected(fatal),
                    }
                }
                LoopFlow::Break | LoopFlow::Continue => {
                    pos = stmt_end;
                }
            }
        };

        self.active_closure = prev_closure;
        for (pname, old_val) in saved {
            match old_val {
                Some(v) => {
                    self.variables.insert(pname, v);
                }
                None => {
                    self.variables.remove(&pname);
                }
            }
        }

        match outcome {
            AsyncStepBreak::Fulfilled(v) => {
                self.settle_promise(ret_pid, PromiseOutcome::Fulfilled(v), dom);
            }
            AsyncStepBreak::Rejected(err) => {
                self.settle_promise(ret_pid, PromiseOutcome::Rejected(err), dom);
            }
            AsyncStepBreak::Suspend(wpid, assign_var, is_return_await, rest_tokens, catch_frames) => {
                self.next_async_cont_id += 1;
                let cid = self.next_async_cont_id;
                self.async_conts.insert(
                    cid,
                    JsAsyncContinuation {
                        ret_pid,
                        assign_var,
                        is_return_await,
                        rest_tokens,
                        param_bindings,
                        catch_frames,
                        closure_frame: closure_frame.clone(),
                    },
                );
                self.attach_promise_link(
                    wpid,
                    Some(format!("__anka_async_ok_{cid}()")),
                    Some(format!("__anka_async_err_{cid}()")),
                    false,
                    dom,
                );
            }
        }
    }

    fn handle_async_exception(
        &mut self,
        err_val: JsValue,
        catch_frames: &mut Vec<AsyncTryFrame>,
        state_stream: &mut Vec<Token>,
        pos: &mut usize,
        param_bindings: &mut Vec<(String, JsValue)>,
        dom: &mut DomNode,
    ) -> Result<(), JsValue> {
        while let Some(frame) = catch_frames.pop() {
            if !frame.catch_body.is_empty() {
                if let Some(ref cp) = frame.catch_param {
                    let wrapped = wrap_error_object_with_stack(err_val, &self.call_stack);
                    self.declare_var(cp.clone(), wrapped.clone());
                    if let Some((_, bv)) = param_bindings.iter_mut().find(|(p, _)| p == cp) {
                        *bv = wrapped;
                    }
                }
                let mut next = frame.catch_body;
                if !frame.finally_body.is_empty() {
                    catch_frames.push(AsyncTryFrame {
                        catch_param: None,
                        catch_body: Vec::new(),
                        finally_body: frame.finally_body,
                        after_tokens: frame.after_tokens,
                    });
                } else {
                    next.extend(frame.after_tokens);
                }
                *state_stream = next;
                *pos = 0;
                return Ok(());
            }
            if !frame.finally_body.is_empty() {
                let mut fin_steps = 0usize;
                let fin_res = self.exec_block_flow(&frame.finally_body, dom, &mut fin_steps);
                if let LoopFlow::Throw(e2) = fin_res {
                    return self.handle_async_exception(
                        e2,
                        catch_frames,
                        state_stream,
                        pos,
                        param_bindings,
                        dom,
                    );
                }
            }
        }
        Err(err_val)
    }

    fn try_hoist_await_expr(&mut self, toks: &[Token]) -> Option<(Vec<Token>, Vec<Token>)> {
        let mut inner_aw_idx: Option<usize> = None;
        let mut inner_op_end = 0usize;
        let mut fn_depth = 0usize;
        let mut brace_fn = 0usize;
        for (i, t) in toks.iter().enumerate() {
            match t {
                Token::Function => fn_depth = 1,
                Token::LBrace if fn_depth == 1 => {
                    fn_depth = 0;
                    brace_fn += 1;
                }
                Token::RBrace if brace_fn > 0 => brace_fn -= 1,
                Token::Await if brace_fn == 0 => {
                    let op_end = await_operand_end(toks, i + 1);
                    if !tokens_contain_await_shallow(&toks[i + 1..op_end]) {
                        inner_aw_idx = Some(i);
                        inner_op_end = op_end;
                        break;
                    }
                }
                _ => {}
            }
        }
        let aw_idx = inner_aw_idx?;
        self.next_async_tmp_id += 1;
        let tmp_name = format!("__anka_aw_tmp_{}", self.next_async_tmp_id);
        let mut tmp_stmt = vec![
            Token::Let,
            Token::Ident(tmp_name.clone()),
            Token::Eq,
            Token::Await,
        ];
        tmp_stmt.extend_from_slice(&toks[aw_idx + 1..inner_op_end]);
        tmp_stmt.push(Token::Semicolon);

        let mut rewritten = Vec::with_capacity(toks.len());
        rewritten.extend_from_slice(&toks[..aw_idx]);
        rewritten.push(Token::Ident(tmp_name));
        rewritten.extend_from_slice(&toks[inner_op_end..]);
        Some((tmp_stmt, rewritten))
    }

    fn resume_async_cont(
        &mut self,
        cid: u64,
        res: Result<JsValue, JsValue>,
        dom: &mut DomNode,
    ) -> JsValue {
        let Some(mut cont) = self.async_conts.remove(&cid) else {
            return JsValue::Undefined;
        };
        let mut steps = 0usize;
        match res {
            Ok(val) => {
                if cont.is_return_await {
                    self.settle_promise(cont.ret_pid, PromiseOutcome::Fulfilled(val), dom);
                    return JsValue::Undefined;
                }
                if let Some(vn) = cont.assign_var {
                    if let Some((_, bv)) = cont.param_bindings.iter_mut().find(|(p, _)| *p == vn) {
                        *bv = val.clone();
                    } else if let Some(ref frame) = cont.closure_frame {
                        frame.lock().unwrap().vars.insert(vn, val);
                    } else {
                        self.variables.insert(vn, val);
                    }
                }
                self.run_async_with_params(
                    cont.ret_pid,
                    cont.rest_tokens,
                    cont.param_bindings,
                    cont.catch_frames,
                    cont.closure_frame.clone(),
                    dom,
                    &mut steps,
                );
            }
            Err(err_val) => {
                let mut stream = Vec::new();
                let mut pos = 0usize;
                match self.handle_async_exception(
                    err_val,
                    &mut cont.catch_frames,
                    &mut stream,
                    &mut pos,
                    &mut cont.param_bindings,
                    dom,
                ) {
                    Ok(()) => {
                        self.run_async_with_params(
                            cont.ret_pid,
                            stream,
                            cont.param_bindings,
                            cont.catch_frames,
                            cont.closure_frame,
                            dom,
                            &mut steps,
                        );
                    }
                    Err(fatal) => {
                        self.settle_promise(cont.ret_pid, PromiseOutcome::Rejected(fatal), dom);
                    }
                }
            }
        }
        JsValue::Undefined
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
        if let Some(id_str) = bare.strip_prefix("__anka_async_ok_")
            && let Ok(cid) = id_str.parse::<u64>()
        {
            let val = args.into_iter().next().unwrap_or(JsValue::Undefined);
            return self.resume_async_cont(cid, Ok(val), dom);
        }
        if let Some(id_str) = bare.strip_prefix("__anka_async_err_")
            && let Ok(cid) = id_str.parse::<u64>()
        {
            let err = args.into_iter().next().unwrap_or(JsValue::Undefined);
            return self.resume_async_cont(cid, Err(err), dom);
        }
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

    /// Belirtilen süre (`elapsed_ms`) dolan bekleyen `setTimeout`, `setInterval` ve `requestAnimationFrame` görevlerini yürütür.
    pub fn tick_timers(&mut self, dom: &mut DomNode, elapsed_ms: u64) -> usize {
        let mut due: Vec<(String, bool)> = Vec::new();
        let mut remaining = Vec::new();
        for mut timer in self.pending_timers.drain(..) {
            if timer.delay_ms <= elapsed_ms {
                if let Some(period) = timer.repeat_ms {
                    remaining.push(JsTimer {
                        id: timer.id,
                        delay_ms: period,
                        code: timer.code.clone(),
                        repeat_ms: Some(period),
                        pass_timestamp: false,
                    });
                }
                due.push((timer.code, timer.pass_timestamp));
            } else {
                timer.delay_ms -= elapsed_ms;
                remaining.push(timer);
            }
        }
        self.pending_timers = remaining;
        let mut count = due.len();
        for (code, pass_ts) in due {
            let cb_args = if pass_ts {
                vec![JsValue::Number(self.performance_now_ms())]
            } else {
                Vec::new()
            };
            self.invoke_callback(&code, cb_args, dom);
        }
        let (media_changed, media_still_playing, media_evs) =
            advance_playing_media_tree(dom, elapsed_ms, &mut self.next_created_id);
        self.has_active_media = media_still_playing;
        for (target_id, ev_name) in media_evs {
            self.dispatch_dom_event(dom, &target_id, JsValue::Str(ev_name.to_string()));
        }
        if media_changed {
            count += 1;
        }
        count += self.poll_realtime_network(dom);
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
            if let Some(node) = dom.find_by_attr_mut("data-anka-ref", uid) {
                return Some(f(node));
            }
            for root in self.created_nodes.values_mut() {
                if let Some(found) = root.find_by_attr_mut("data-anka-ref", uid) {
                    return Some(f(found));
                }
            }
            return None;
        }
        if let Some(node) = resolve_dom_node(dom, target_id) {
            return Some(f(node));
        }
        for root in self.created_nodes.values_mut() {
            if let Some(found) = resolve_dom_node(root, target_id) {
                return Some(f(found));
            }
        }
        None
    }

    fn canonical_node_ref(&mut self, dom: &mut DomNode, target_id: &str) -> String {
        if target_id == "__document" || target_id == "__window" {
            return target_id.to_string();
        }
        let mut next_id = self.next_created_id;
        let out = self
            .with_target_node_mut(dom, target_id, |node| node.ensure_element_ref(&mut next_id))
            .unwrap_or_else(|| target_id.to_string());
        self.next_created_id = next_id;
        out
    }

    fn collect_ancestor_refs(&mut self, dom: &mut DomNode, canon_ref: &str) -> Vec<String> {
        let mut chain = Vec::new();
        let mut cur = canon_ref.to_string();
        for _ in 0..64 {
            let mut next_id = self.next_created_id;
            let parent_opt = dom.parent_ref(&cur, &mut next_id);
            self.next_created_id = next_id;
            let Some(p) = parent_opt else {
                break;
            };
            if chain.iter().any(|x| x == &p) {
                break;
            }
            chain.push(p.clone());
            cur = p;
        }
        chain
    }

    fn invoke_callback_value(
        &mut self,
        callback: &JsValue,
        args: Vec<JsValue>,
        dom: &mut DomNode,
    ) -> JsValue {
        let cb_str = callback.to_js_string();
        if cb_str.trim().is_empty() {
            return JsValue::Undefined;
        }
        self.invoke_callback(&cb_str, args, dom)
    }

    fn register_dom_listener(
        &mut self,
        dom: &mut DomNode,
        target_id: &str,
        event_type: &str,
        listener: JsValue,
    ) {
        let ev_lc = event_type.trim().to_ascii_lowercase();
        if ev_lc.is_empty() {
            return;
        }
        let canon = self.canonical_node_ref(dom, target_id);
        let entry = self.dom_event_listeners.entry(canon).or_default();
        if !entry
            .iter()
            .any(|(t, l)| t == &ev_lc && l.to_js_string() == listener.to_js_string())
        {
            entry.push((ev_lc, listener));
        }
    }

    fn unregister_dom_listener(
        &mut self,
        dom: &mut DomNode,
        target_id: &str,
        event_type: &str,
        listener: &JsValue,
    ) {
        let ev_lc = event_type.trim().to_ascii_lowercase();
        let canon = self.canonical_node_ref(dom, target_id);
        let needle = listener.to_js_string();
        if let Some(list) = self.dom_event_listeners.get_mut(&canon) {
            list.retain(|(t, l)| !(t == &ev_lc && l.to_js_string() == needle));
        }
    }

    fn dispatch_dom_event(
        &mut self,
        dom: &mut DomNode,
        target_id: &str,
        ev_val: JsValue,
    ) -> JsValue {
        let mut ev_map = match ev_val {
            JsValue::Object(m) => m,
            JsValue::Str(t) => BTreeMap::from([("type".to_string(), JsValue::Str(t))]),
            _ => return JsValue::Bool(true),
        };
        let ev_type = ev_map
            .get("type")
            .map_or_else(String::new, JsValue::to_js_string)
            .trim()
            .to_ascii_lowercase();
        if ev_type.is_empty() {
            return JsValue::Bool(true);
        }
        let bubbles = ev_map.get("bubbles").is_some_and(JsValue::is_truthy);
        let cancelable = ev_map.get("cancelable").is_none_or(JsValue::is_truthy);
        let target_canon = self.canonical_node_ref(dom, target_id);
        let target_js = if target_canon == "__document" {
            JsValue::Null
        } else {
            JsValue::ElementRef(target_canon.clone())
        };
        ev_map.insert("target".to_string(), target_js);
        ev_map.insert("defaultPrevented".to_string(), JsValue::Bool(false));
        ev_map.insert("__stopped".to_string(), JsValue::Bool(false));

        let mut path = vec![target_canon.clone()];
        if bubbles && target_canon != "__document" {
            path.extend(self.collect_ancestor_refs(dom, &target_canon));
            path.push("__document".to_string());
        }

        let prev_event = self.variables.get("event").cloned();
        let prev_def = self.event_default_prevented;
        let prev_stop = self.active_event_stop_propagation;
        self.event_default_prevented = false;
        self.active_event_stop_propagation = false;
        let mut default_prevented = false;

        for node_ref in path {
            let listeners = self
                .dom_event_listeners
                .get(&node_ref)
                .map(|list| {
                    list.iter()
                        .filter(|(t, _)| t == &ev_type)
                        .map(|(_, cb)| cb.clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if listeners.is_empty() {
                continue;
            }
            let cur_target = if node_ref == "__document" {
                JsValue::Null
            } else {
                JsValue::ElementRef(node_ref)
            };
            ev_map.insert("currentTarget".to_string(), cur_target);
            for cb in listeners {
                self.event_default_prevented = false;
                self.active_event_stop_propagation = false;
                let ev_arg = JsValue::Object(ev_map.clone());
                self.variables.insert("event".to_string(), ev_arg.clone());
                let ret = self.invoke_callback_value(&cb, vec![ev_arg], dom);
                if cancelable && (self.event_default_prevented || matches!(ret, JsValue::Bool(false)))
                {
                    default_prevented = true;
                    ev_map.insert("defaultPrevented".to_string(), JsValue::Bool(true));
                }
                if self.active_event_stop_propagation {
                    ev_map.insert("__stopped".to_string(), JsValue::Bool(true));
                    break;
                }
            }
            if ev_map.get("__stopped").is_some_and(JsValue::is_truthy) {
                break;
            }
        }

        match prev_event {
            Some(old) => {
                self.variables.insert("event".to_string(), old);
            }
            None => {
                self.variables.remove("event");
            }
        }
        self.event_default_prevented = prev_def;
        self.active_event_stop_propagation = prev_stop;
        self.flush_mutation_observers(dom);
        JsValue::Bool(!default_prevented)
    }

    fn alloc_observer(&mut self, callback: JsValue) -> u64 {
        self.next_observer_id += 1;
        let id = self.next_observer_id;
        self.mutation_observers.push(MutationObserverEntry {
            id,
            callback,
            active: false,
            observations: Vec::new(),
            queue: Vec::new(),
        });
        id
    }

    fn observe_target(
        &mut self,
        dom: &mut DomNode,
        obs_id: u64,
        target_id: &str,
        opts: Option<&JsValue>,
    ) {
        let target_ref = self.canonical_node_ref(dom, target_id);
        let (child_list, attributes, attribute_old_value, subtree) = match opts {
            Some(JsValue::Object(map)) => (
                map.get("childList").is_some_and(JsValue::is_truthy),
                map.get("attributes").is_some_and(JsValue::is_truthy)
                    || map.get("attributeOldValue").is_some_and(JsValue::is_truthy),
                map.get("attributeOldValue").is_some_and(JsValue::is_truthy),
                map.get("subtree").is_some_and(JsValue::is_truthy),
            ),
            _ => (true, false, false, false),
        };
        if let Some(entry) = self.mutation_observers.iter_mut().find(|o| o.id == obs_id) {
            entry.active = true;
            entry
                .observations
                .retain(|ob| ob.target_ref != target_ref);
            entry.observations.push(MutationObservation {
                target_ref,
                child_list,
                attributes,
                attribute_old_value,
                subtree,
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn record_dom_mutation(
        &mut self,
        dom: &mut DomNode,
        target_id: &str,
        mut_type: &str,
        added: Vec<JsValue>,
        removed: Vec<JsValue>,
        attr_name: Option<String>,
        old_value: Option<String>,
    ) {
        if !self.mutation_observers.iter().any(|o| o.active) {
            return;
        }
        let target_canon = self.canonical_node_ref(dom, target_id);
        let need_ancestors = self
            .mutation_observers
            .iter()
            .any(|o| o.active && o.observations.iter().any(|ob| ob.subtree));
        let ancestors = if need_ancestors {
            self.collect_ancestor_refs(dom, &target_canon)
        } else {
            Vec::new()
        };

        for entry in &mut self.mutation_observers {
            if !entry.active {
                continue;
            }
            let matching_ob = entry.observations.iter().find(|ob| {
                let target_ok = ob.target_ref == target_canon
                    || (ob.subtree && ancestors.iter().any(|a| a == &ob.target_ref));
                let type_ok = match mut_type {
                    "childList" => ob.child_list,
                    "attributes" => ob.attributes,
                    _ => false,
                };
                target_ok && type_ok
            });
            let Some(ob) = matching_ob else {
                continue;
            };
            let mut rec = BTreeMap::new();
            rec.insert("type".to_string(), JsValue::Str(mut_type.to_string()));
            rec.insert(
                "target".to_string(),
                JsValue::ElementRef(target_canon.clone()),
            );
            rec.insert("addedNodes".to_string(), JsValue::Array(added.clone()));
            rec.insert("removedNodes".to_string(), JsValue::Array(removed.clone()));
            rec.insert(
                "attributeName".to_string(),
                attr_name.clone().map_or(JsValue::Null, JsValue::Str),
            );
            rec.insert(
                "oldValue".to_string(),
                if ob.attribute_old_value {
                    old_value.clone().map_or(JsValue::Null, JsValue::Str)
                } else {
                    JsValue::Null
                },
            );
            entry.queue.push(JsValue::Object(rec));
        }
    }

    pub fn flush_mutation_observers(&mut self, dom: &mut DomNode) {
        for _ in 0..16 {
            let mut work: Vec<(u64, JsValue, Vec<JsValue>)> = Vec::new();
            for entry in &mut self.mutation_observers {
                if entry.active && !entry.queue.is_empty() {
                    let recs = std::mem::take(&mut entry.queue);
                    work.push((entry.id, entry.callback.clone(), recs));
                }
            }
            if work.is_empty() {
                break;
            }
            for (obs_id, cb, recs) in work {
                let mut obs_obj = BTreeMap::new();
                obs_obj.insert(
                    "__mutation_observer_id".to_string(),
                    JsValue::Number(obs_id as f64),
                );
                let _ = self.invoke_callback_value(
                    &cb,
                    vec![JsValue::Array(recs), JsValue::Object(obs_obj)],
                    dom,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_special_object_call(
        &mut self,
        map: &BTreeMap<String, JsValue>,
        prop: &str,
        tokens: &[Token],
        pos: &mut usize,
        dom: &mut DomNode,
        steps: &mut usize,
        var_name_opt: Option<&str>,
    ) -> Option<JsValue> {
        if map.contains_key("__event_obj") || map.contains_key("type") {
            match prop {
                "preventDefault" if matches!(tokens.get(*pos), Some(Token::LParen)) => {
                    *pos += 1;
                    let _ = self.parse_call_args(tokens, pos, dom, steps);
                    let cancelable = map.get("cancelable").is_none_or(JsValue::is_truthy);
                    if cancelable {
                        self.event_default_prevented = true;
                        if let Some(vn) = var_name_opt {
                            let mut updated = map.clone();
                            updated.insert("defaultPrevented".to_string(), JsValue::Bool(true));
                            self.assign_var(vn.to_string(), JsValue::Object(updated));
                        }
                    }
                    return Some(JsValue::Undefined);
                }
                "stopPropagation" | "stopImmediatePropagation"
                    if matches!(tokens.get(*pos), Some(Token::LParen)) =>
                {
                    *pos += 1;
                    let _ = self.parse_call_args(tokens, pos, dom, steps);
                    self.active_event_stop_propagation = true;
                    if let Some(vn) = var_name_opt {
                        let mut updated = map.clone();
                        updated.insert("__stopped".to_string(), JsValue::Bool(true));
                        self.assign_var(vn.to_string(), JsValue::Object(updated));
                    }
                    return Some(JsValue::Undefined);
                }
                _ => {}
            }
        }
        if let Some(JsValue::Number(id_f)) = map.get("__mutation_observer_id")
            && matches!(tokens.get(*pos), Some(Token::LParen))
        {
            let obs_id = *id_f as u64;
            *pos += 1;
            let args = self.parse_call_args(tokens, pos, dom, steps);
            match prop {
                "observe" => {
                    if let Some(JsValue::ElementRef(tid)) = args.first() {
                        self.observe_target(dom, obs_id, tid, args.get(1));
                    }
                    return Some(JsValue::Undefined);
                }
                "disconnect" => {
                    if let Some(entry) =
                        self.mutation_observers.iter_mut().find(|o| o.id == obs_id)
                    {
                        entry.active = false;
                        entry.observations.clear();
                        entry.queue.clear();
                    }
                    return Some(JsValue::Undefined);
                }
                "takeRecords" => {
                    let recs = self
                        .mutation_observers
                        .iter_mut()
                        .find(|o| o.id == obs_id)
                        .map(|o| std::mem::take(&mut o.queue))
                        .unwrap_or_default();
                    return Some(JsValue::Array(recs));
                }
                _ => {}
            }
        }
        if let Some(JsValue::Number(ws_id_f)) = map.get("__ws_id")
            && matches!(tokens.get(*pos), Some(Token::LParen))
        {
            let ws_id = *ws_id_f as u64;
            *pos += 1;
            let args = self.parse_call_args(tokens, pos, dom, steps);
            match prop {
                "send" => {
                    let txt = args.first().map_or_else(String::new, JsValue::to_js_string);
                    let bid = self
                        .realtime_handles
                        .iter()
                        .find(|h| {
                            h.kind == realtime::RealtimeKind::WebSocket && h.js_id == ws_id
                        })
                        .map_or(0, |h| h.bridge_id);
                    if bid != 0
                        && let Some(ref b) = self.realtime_bridge.0
                        && let Ok(mut g) = b.lock()
                    {
                        let _ = g.ws_send(bid, &txt);
                    }
                    return Some(JsValue::Undefined);
                }
                "close" => {
                    let code = args
                        .first()
                        .filter(|v| !matches!(v, JsValue::Undefined))
                        .map(|v| v.to_number() as u16);
                    let reason = args.get(1).map_or_else(String::new, JsValue::to_js_string);
                    let bid = if let Some(h) = self.realtime_handles.iter_mut().find(|h| {
                        h.kind == realtime::RealtimeKind::WebSocket && h.js_id == ws_id
                    }) {
                        h.ready_state = 2;
                        h.bridge_id
                    } else {
                        0
                    };
                    if bid != 0
                        && let Some(ref b) = self.realtime_bridge.0
                        && let Ok(mut g) = b.lock()
                    {
                        g.ws_close(bid, code, &reason);
                    }
                    return Some(JsValue::Undefined);
                }
                "addEventListener" => {
                    if args.len() >= 2 {
                        let ev_t = args[0].to_js_string().trim().to_ascii_lowercase();
                        let cb = args[1].clone();
                        if let Some(h) = self.realtime_handles.iter_mut().find(|h| {
                            h.kind == realtime::RealtimeKind::WebSocket && h.js_id == ws_id
                        }) {
                            h.listeners.push((ev_t, cb));
                        }
                    }
                    return Some(JsValue::Undefined);
                }
                "removeEventListener" => {
                    if args.len() >= 2 {
                        let ev_t = args[0].to_js_string().trim().to_ascii_lowercase();
                        let cb_s = args[1].to_js_string();
                        if let Some(h) = self.realtime_handles.iter_mut().find(|h| {
                            h.kind == realtime::RealtimeKind::WebSocket && h.js_id == ws_id
                        }) {
                            h.listeners
                                .retain(|(t, c)| !(t == &ev_t && c.to_js_string() == cb_s));
                        }
                    }
                    return Some(JsValue::Undefined);
                }
                _ => {}
            }
        }
        if let Some(JsValue::Number(sse_id_f)) = map.get("__sse_id")
            && matches!(tokens.get(*pos), Some(Token::LParen))
        {
            let sse_id = *sse_id_f as u64;
            *pos += 1;
            let args = self.parse_call_args(tokens, pos, dom, steps);
            match prop {
                "close" => {
                    let bid = if let Some(h) = self.realtime_handles.iter_mut().find(|h| {
                        h.kind == realtime::RealtimeKind::EventSource && h.js_id == sse_id
                    }) {
                        h.ready_state = 2;
                        h.bridge_id
                    } else {
                        0
                    };
                    if bid != 0
                        && let Some(ref b) = self.realtime_bridge.0
                        && let Ok(mut g) = b.lock()
                    {
                        g.sse_close(bid);
                    }
                    return Some(JsValue::Undefined);
                }
                "addEventListener" => {
                    if args.len() >= 2 {
                        let ev_t = args[0].to_js_string().trim().to_string();
                        let cb = args[1].clone();
                        if let Some(h) = self.realtime_handles.iter_mut().find(|h| {
                            h.kind == realtime::RealtimeKind::EventSource && h.js_id == sse_id
                        }) {
                            h.listeners.push((ev_t, cb));
                        }
                    }
                    return Some(JsValue::Undefined);
                }
                "removeEventListener" => {
                    if args.len() >= 2 {
                        let ev_t = args[0].to_js_string().trim().to_string();
                        let cb_s = args[1].to_js_string();
                        if let Some(h) = self.realtime_handles.iter_mut().find(|h| {
                            h.kind == realtime::RealtimeKind::EventSource && h.js_id == sse_id
                        }) {
                            h.listeners
                                .retain(|(t, c)| !(t == &ev_t && c.to_js_string() == cb_s));
                        }
                    }
                    return Some(JsValue::Undefined);
                }
                _ => {}
            }
        }
        if let Some(JsValue::Number(gid_f)) = map.get("__canvas_grad_id")
            && prop == "addColorStop"
            && matches!(tokens.get(*pos), Some(Token::LParen))
        {
            let gid = *gid_f as u64;
            *pos += 1;
            let args = self.parse_call_args(tokens, pos, dom, steps);
            if args.len() >= 2 {
                let offset = args[0].to_number().clamp(0.0, 1.0);
                if let Some(col) = canvas2d::parse_canvas_color(&args[1].to_js_string())
                    && let Some((_, _, _, _, stops)) = self.canvas_gradients.get_mut(&gid)
                {
                    stops.push((offset, col));
                    stops.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
                }
            }
            return Some(JsValue::Undefined);
        }
        if let Some(JsValue::Str(cid)) = map.get("__canvas2d_ref")
            && matches!(tokens.get(*pos), Some(Token::LParen))
        {
            *pos += 1;
            let args = self.parse_call_args(tokens, pos, dom, steps);
            if prop == "createLinearGradient" {
                let x0 = args.first().map_or(0.0, JsValue::to_number);
                let y0 = args.get(1).map_or(0.0, JsValue::to_number);
                let x1 = args.get(2).map_or(0.0, JsValue::to_number);
                let y1 = args.get(3).map_or(0.0, JsValue::to_number);
                self.next_canvas_grad_id += 1;
                let gid = self.next_canvas_grad_id;
                self.canvas_gradients
                    .insert(gid, (x0, y0, x1, y1, Vec::new()));
                let mut gmap = BTreeMap::new();
                gmap.insert(
                    "__canvas_grad_id".to_string(),
                    JsValue::Number(gid as f64),
                );
                return Some(JsValue::Object(gmap));
            }
            if prop == "drawImage" {
                let n = |idx: usize, def: f64| args.get(idx).map_or(def, JsValue::to_number);
                let src_rgba = args
                    .first()
                    .and_then(|v| self.extract_draw_image_source(dom, v));
                if let Some((sw_u, sh_u, rgba)) = src_rgba
                    && let Some(surf) = self.canvases.get_mut(cid)
                {
                    let fw = sw_u as f64;
                    let fh = sh_u as f64;
                    if args.len() >= 9 {
                        surf.draw_rgba_image(
                            sw_u,
                            sh_u,
                            &rgba,
                            n(1, 0.0),
                            n(2, 0.0),
                            n(3, fw),
                            n(4, fh),
                            n(5, 0.0),
                            n(6, 0.0),
                            n(7, fw),
                            n(8, fh),
                        );
                    } else if args.len() >= 5 {
                        surf.draw_rgba_image(
                            sw_u,
                            sh_u,
                            &rgba,
                            0.0,
                            0.0,
                            fw,
                            fh,
                            n(1, 0.0),
                            n(2, 0.0),
                            n(3, fw),
                            n(4, fh),
                        );
                    } else if args.len() >= 3 {
                        surf.draw_rgba_image(
                            sw_u,
                            sh_u,
                            &rgba,
                            0.0,
                            0.0,
                            fw,
                            fh,
                            n(1, 0.0),
                            n(2, 0.0),
                            fw,
                            fh,
                        );
                    }
                }
                return Some(JsValue::Undefined);
            }
            if let Some(surf) = self.canvases.get_mut(cid) {
                let n = |idx: usize, def: f64| args.get(idx).map_or(def, JsValue::to_number);
                match prop {
                    "save" => surf.save(),
                    "restore" => surf.restore(),
                    "translate" => surf.translate(n(0, 0.0), n(1, 0.0)),
                    "scale" => surf.scale(n(0, 1.0), n(1, 1.0)),
                    "rotate" => surf.rotate(n(0, 0.0)),
                    "setTransform" => surf.set_transform(
                        n(0, 1.0),
                        n(1, 0.0),
                        n(2, 0.0),
                        n(3, 1.0),
                        n(4, 0.0),
                        n(5, 0.0),
                    ),
                    "resetTransform" => surf.reset_transform(),
                    "fillRect" => surf.fill_rect(n(0, 0.0), n(1, 0.0), n(2, 0.0), n(3, 0.0)),
                    "strokeRect" => surf.stroke_rect(n(0, 0.0), n(1, 0.0), n(2, 0.0), n(3, 0.0)),
                    "clearRect" => surf.clear_rect(n(0, 0.0), n(1, 0.0), n(2, 0.0), n(3, 0.0)),
                    "beginPath" => surf.begin_path(),
                    "closePath" => surf.close_path(),
                    "moveTo" => surf.move_to(n(0, 0.0), n(1, 0.0)),
                    "lineTo" => surf.line_to(n(0, 0.0), n(1, 0.0)),
                    "rect" => surf.rect(n(0, 0.0), n(1, 0.0), n(2, 0.0), n(3, 0.0)),
                    "arc" => surf.arc(
                        n(0, 0.0),
                        n(1, 0.0),
                        n(2, 0.0),
                        n(3, 0.0),
                        n(4, std::f64::consts::PI * 2.0),
                        args.get(5).is_some_and(JsValue::is_truthy),
                    ),
                    "ellipse" => surf.ellipse(
                        n(0, 0.0),
                        n(1, 0.0),
                        n(2, 0.0),
                        n(3, 0.0),
                        n(4, 0.0),
                        n(5, 0.0),
                        n(6, std::f64::consts::PI * 2.0),
                        args.get(7).is_some_and(JsValue::is_truthy),
                    ),
                    "quadraticCurveTo" => {
                        surf.quadratic_curve_to(n(0, 0.0), n(1, 0.0), n(2, 0.0), n(3, 0.0));
                    }
                    "fill" => surf.fill(),
                    "stroke" => surf.stroke(),
                    "fillText" => {
                        let txt = args.first().map_or_else(String::new, JsValue::to_js_string);
                        surf.draw_text(&txt, n(1, 0.0), n(2, 0.0), true);
                    }
                    "strokeText" => {
                        let txt = args.first().map_or_else(String::new, JsValue::to_js_string);
                        surf.draw_text(&txt, n(1, 0.0), n(2, 0.0), false);
                    }
                    _ => {}
                }
                return Some(JsValue::Undefined);
            }
        }
        if map.contains_key("__dom_parser") && matches!(tokens.get(*pos), Some(Token::LParen)) {
            *pos += 1;
            let args = self.parse_call_args(tokens, pos, dom, steps);
            if prop == "parseFromString" {
                let raw = args.first().map_or_else(String::new, JsValue::to_js_string);
                let parsed = anka_html::parse_html(&raw);
                self.next_created_id += 1;
                let uid = format!("__anka_dp_{}", self.next_created_id);
                self.created_nodes.insert(uid.clone(), parsed);
                return Some(JsValue::ElementRef(format!("created:{uid}")));
            }
            return Some(JsValue::Undefined);
        }
        if map.contains_key("__text_encoder") && matches!(tokens.get(*pos), Some(Token::LParen)) {
            *pos += 1;
            let args = self.parse_call_args(tokens, pos, dom, steps);
            if prop == "encode" {
                let text = args.first().map_or_else(String::new, JsValue::to_js_string);
                let out = text
                    .as_bytes()
                    .iter()
                    .map(|&b| JsValue::Number(f64::from(b)))
                    .collect();
                return Some(JsValue::Array(out));
            }
            if prop == "encodeInto" {
                let text = args.first().map_or_else(String::new, JsValue::to_js_string);
                let written = text.len();
                let read = text.chars().count();
                let mut res = BTreeMap::new();
                res.insert("read".to_string(), JsValue::Number(read as f64));
                res.insert("written".to_string(), JsValue::Number(written as f64));
                return Some(JsValue::Object(res));
            }
            return Some(JsValue::Undefined);
        }
        if map.contains_key("__text_decoder") && matches!(tokens.get(*pos), Some(Token::LParen)) {
            *pos += 1;
            let args = self.parse_call_args(tokens, pos, dom, steps);
            if prop == "decode" {
                let bytes: Vec<u8> = match args.first() {
                    Some(JsValue::Array(items)) => items
                        .iter()
                        .map(|v| (v.to_number() as i64).rem_euclid(256) as u8)
                        .collect(),
                    _ => Vec::new(),
                };
                let enc = map
                    .get("encoding")
                    .map_or_else(|| "utf-8".to_string(), JsValue::to_js_string)
                    .to_ascii_lowercase();
                let decoded = if enc == "latin1" || enc == "iso-8859-1" {
                    bytes.into_iter().map(|b| b as char).collect()
                } else {
                    String::from_utf8_lossy(&bytes).into_owned()
                };
                return Some(JsValue::Str(decoded));
            }
            return Some(JsValue::Undefined);
        }
        if let Some(JsValue::Number(bc_f)) = map.get("__bc_id")
            && matches!(tokens.get(*pos), Some(Token::LParen))
        {
            let bc_id = *bc_f as u64;
            *pos += 1;
            let args = self.parse_call_args(tokens, pos, dom, steps);
            match prop {
                "postMessage" => {
                    let meta = self
                        .broadcast_handles
                        .iter()
                        .find(|h| h.id == bc_id && !h.closed)
                        .map(|h| h.name.clone());
                    if let Some(ch_name) = meta {
                        let payload_val = args.first().cloned().unwrap_or(JsValue::Null);
                        let encoded = if matches!(payload_val, JsValue::Undefined) {
                            "null".to_string()
                        } else {
                            stringify_js_value(&payload_val)
                        };
                        self.pending_broadcasts
                            .push((ch_name.clone(), encoded.clone()));
                        let origin = url_origin_str(&self.page_url);
                        self.dispatch_broadcast_to_handles(
                            Some(bc_id),
                            &ch_name,
                            &encoded,
                            &origin,
                            dom,
                        );
                    }
                    return Some(JsValue::Undefined);
                }
                "addEventListener" => {
                    let ev_t = args.first().map_or_else(String::new, JsValue::to_js_string);
                    if ev_t == "message"
                        && let Some(cb) = args.get(1)
                        && let Some(h) =
                            self.broadcast_handles.iter_mut().find(|h| h.id == bc_id && !h.closed)
                    {
                        h.listeners.push(cb.clone());
                    }
                    return Some(JsValue::Undefined);
                }
                "removeEventListener" => {
                    let ev_t = args.first().map_or_else(String::new, JsValue::to_js_string);
                    if ev_t == "message"
                        && let Some(cb) = args.get(1)
                        && let Some(h) = self.broadcast_handles.iter_mut().find(|h| h.id == bc_id)
                    {
                        let target_s = cb.to_js_string();
                        h.listeners.retain(|l| l.to_js_string() != target_s);
                    }
                    return Some(JsValue::Undefined);
                }
                "close" => {
                    if let Some(h) = self.broadcast_handles.iter_mut().find(|h| h.id == bc_id) {
                        h.closed = true;
                    }
                    return Some(JsValue::Undefined);
                }
                _ => return Some(JsValue::Undefined),
            }
        }
        None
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
                            return read_select_value(n);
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
            "body" | "documentElement" => {
                let want_tag = if prop == "body" { "body" } else { "html" };
                let mut next_id = self.next_created_id;
                let found = self
                    .with_target_node_mut(dom, target_id, |root| {
                        find_tag_descendant_mut(root, want_tag)
                            .map(|found| found.ensure_element_ref(&mut next_id))
                    })
                    .flatten();
                self.next_created_id = next_id;
                Some(found.map_or(JsValue::Null, JsValue::ElementRef))
            }
            "paused" => {
                let is_playing = self
                    .with_target_node_mut(dom, target_id, |n| {
                        n.get_attribute("data-anka-media-playing") == Some("1")
                    })
                    .unwrap_or(false);
                Some(JsValue::Bool(!is_playing))
            }
            "muted" => {
                let is_muted = self
                    .with_target_node_mut(dom, target_id, |n| {
                        n.get_attribute("muted").is_some()
                            || n.get_attribute("data-anka-media-muted") == Some("1")
                    })
                    .unwrap_or(false);
                Some(JsValue::Bool(is_muted))
            }
            "ended" => {
                let is_ended = self
                    .with_target_node_mut(dom, target_id, |n| {
                        let playing = n.get_attribute("data-anka-media-playing") == Some("1");
                        let cur = n
                            .get_attribute("data-anka-media-cur")
                            .and_then(|s| s.parse::<u64>().ok())
                            .unwrap_or(0);
                        let dur = n
                            .get_attribute("data-anka-media-dur")
                            .and_then(|s| s.parse::<u64>().ok())
                            .unwrap_or(0);
                        !playing && dur > 0 && cur >= dur
                    })
                    .unwrap_or(false);
                Some(JsValue::Bool(is_ended))
            }
            "currentTime" => {
                let cur_s = self
                    .with_target_node_mut(dom, target_id, |n| {
                        n.get_attribute("data-anka-media-cur")
                            .and_then(|s| s.parse::<f64>().ok())
                            .unwrap_or(0.0)
                            / 1000.0
                    })
                    .unwrap_or(0.0);
                Some(JsValue::Number(cur_s))
            }
            "duration" => {
                let dur_s = self
                    .with_target_node_mut(dom, target_id, |n| {
                        let d = n
                            .get_attribute("data-anka-media-dur")
                            .and_then(|s| s.parse::<f64>().ok())
                            .unwrap_or(0.0);
                        if d > 0.0 { d / 1000.0 } else { f64::NAN }
                    })
                    .unwrap_or(f64::NAN);
                Some(JsValue::Number(dur_s))
            }
            "volume" => {
                let vol = self
                    .with_target_node_mut(dom, target_id, |n| {
                        n.get_attribute("data-anka-media-vol")
                            .and_then(|s| s.parse::<f64>().ok())
                            .unwrap_or(1.0)
                            .clamp(0.0, 1.0)
                    })
                    .unwrap_or(1.0);
                Some(JsValue::Number(vol))
            }
            "src" | "currentSrc" => {
                let src = self
                    .with_target_node_mut(dom, target_id, |node| resolve_node_media_or_src(node))
                    .unwrap_or_default();
                Some(JsValue::Str(src))
            }
            "width" | "height" => {
                let meta = self.with_target_node_mut(dom, target_id, |n| {
                    let attr = n
                        .get_attribute(prop)
                        .and_then(|raw| raw.trim().parse::<u32>().ok())
                        .map(|v| v as f64);
                    let tag = match &n.node_type {
                        NodeType::Element(t) => t.to_ascii_lowercase(),
                        _ => String::new(),
                    };
                    let img_src = if tag == "img" {
                        n.get_attribute("src").map(str::to_string)
                    } else if tag == "video" {
                        n.get_attribute("poster").map(str::to_string)
                    } else {
                        None
                    };
                    (attr, tag, img_src)
                });
                let dim = match meta {
                    Some((Some(v), _, _)) => v,
                    Some((None, tag, img_src)) => {
                        if let Some(src) = img_src
                            && let Some((iw, ih, _)) = self.lookup_registered_image(&src)
                        {
                            if prop == "width" { iw as f64 } else { ih as f64 }
                        } else if tag == "canvas" {
                            if prop == "width" { 300.0 } else { 150.0 }
                        } else if tag == "video" {
                            if prop == "width" { 320.0 } else { 180.0 }
                        } else {
                            0.0
                        }
                    }
                    None => 0.0,
                };
                Some(JsValue::Number(dim))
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
        let out = self.exec_block(&tokens, dom, &mut steps);
        self.flush_mutation_observers(dom);
        out
    }

    /// Bir token bloğunu sırayla çalıştırır. `steps` sayacı sonsuz döngülere karşı güvenlik sınırıdır.
    fn exec_block(&mut self, tokens: &[Token], dom: &mut DomNode, steps: &mut usize) -> JsValue {
        match self.exec_block_flow(tokens, dom, steps) {
            LoopFlow::Normal(v) | LoopFlow::Return(v) => v,
            LoopFlow::Throw(err) => {
                let msg = format_thrown_message(&err);
                self.logs.push(format!("[Hata] {msg}"));
                self.last_error = Some(msg);
                self.pending_throw = Some(err);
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

                // 1. `let x = ...;` / `const { a, b } = ...;` / `var [x, y] = ...;`
                Token::Let | Token::Const | Token::Var => {
                    pos += 1;
                    while let Some(pat) = parse_binding_pattern(tokens, &mut pos) {
                        let val = if matches!(tokens.get(pos), Some(Token::Eq)) {
                            pos += 1;
                            self.eval_expr(tokens, &mut pos, dom, steps)
                        } else {
                            JsValue::Undefined
                        };
                        if let Some(err) = self.pending_throw.take() {
                            return LoopFlow::Throw(err);
                        }
                        self.bind_pattern(&pat, val.clone(), dom, steps);
                        if let Some(err) = self.pending_throw.take() {
                            return LoopFlow::Throw(err);
                        }
                        last_val = val;
                        if matches!(tokens.get(pos), Some(Token::Comma)) {
                            pos += 1;
                        } else {
                            break;
                        }
                    }
                    if matches!(tokens.get(pos), Some(Token::Semicolon)) {
                        pos += 1;
                    }
                }

                // 1.5. `class Ad [extends Ust] { constructor(...) { ... } metot(...) { ... } }`
                Token::Class => {
                    pos += 1;
                    if let Some(Token::Ident(cls_name)) = tokens.get(pos).cloned() {
                        pos += 1;
                        let parent = if matches!(tokens.get(pos), Some(Token::Extends)) {
                            pos += 1;
                            if let Some(Token::Ident(p_name)) = tokens.get(pos).cloned() {
                                pos += 1;
                                Some(p_name)
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        let cls_body = extract_brace_block(tokens, &mut pos);
                        let mut constructor: Option<JsFunction> = None;
                        let mut methods: HashMap<String, JsFunction> = HashMap::new();
                        let mut mpos = 0usize;
                        while mpos < cls_body.len() {
                            if matches!(cls_body[mpos], Token::Semicolon) {
                                mpos += 1;
                                continue;
                            }
                            let is_async = if matches!(cls_body[mpos], Token::Async) {
                                mpos += 1;
                                true
                            } else {
                                false
                            };
                            let Some(mname) = token_prop_name(cls_body.get(mpos)) else {
                                mpos += 1;
                                continue;
                            };
                            mpos += 1;
                            let (params, mut full_body) =
                                parse_fn_params_with_prelude(&cls_body, &mut mpos);
                            if matches!(cls_body.get(mpos), Some(Token::LBrace)) {
                                full_body.extend(extract_brace_block(&cls_body, &mut mpos));
                                let jfn = JsFunction {
                                    params,
                                    body: full_body,
                                    is_async,
                                    captured_env: self.active_closure.clone(),
                                };
                                if mname == "constructor" {
                                    constructor = Some(jfn);
                                } else {
                                    methods.insert(mname, jfn);
                                }
                            }
                        }
                        self.classes.insert(
                            cls_name,
                            JsClassDef {
                                parent,
                                constructor,
                                methods,
                            },
                        );
                    }
                }

                // 2. `function ad(p1, p2) { ... }` veya `async function ad(p1, p2) { ... }`
                Token::Async if matches!(tokens.get(pos + 1), Some(Token::Function)) => {
                    pos += 2;
                    if let Some(Token::Ident(fn_name)) = tokens.get(pos).cloned() {
                        pos += 1;
                        let (params, mut full_body) = parse_fn_params_with_prelude(tokens, &mut pos);
                        if matches!(tokens.get(pos), Some(Token::LBrace)) {
                            full_body.extend(extract_brace_block(tokens, &mut pos));
                            let jfn = JsFunction {
                                params,
                                body: full_body,
                                is_async: true,
                                captured_env: self.active_closure.clone(),
                            };
                            if self.active_closure.is_some() {
                                let slot = format!("__anka_fn_{}", self.functions.len());
                                self.functions.insert(slot.clone(), jfn);
                                self.declare_var(fn_name, JsValue::Str(format!("{slot}()")));
                            } else {
                                self.functions.insert(fn_name, jfn);
                            }
                        }
                    }
                }
                Token::Function => {
                    pos += 1;
                    if let Some(Token::Ident(fn_name)) = tokens.get(pos).cloned() {
                        pos += 1;
                        let (params, mut full_body) = parse_fn_params_with_prelude(tokens, &mut pos);
                        if matches!(tokens.get(pos), Some(Token::LBrace)) {
                            full_body.extend(extract_brace_block(tokens, &mut pos));
                            let jfn = JsFunction {
                                params,
                                body: full_body,
                                is_async: false,
                                captured_env: self.active_closure.clone(),
                            };
                            if self.active_closure.is_some() {
                                let slot = format!("__anka_fn_{}", self.functions.len());
                                self.functions.insert(slot.clone(), jfn);
                                self.declare_var(fn_name, JsValue::Str(format!("{slot}()")));
                            } else {
                                self.functions.insert(fn_name, jfn);
                            }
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

                // 3.6. `for (baslangic; kosul; artis) { ... }`, `for (x of iter) { ... }`, `for (k in obj) { ... }`
                Token::For => {
                    pos += 1;
                    let header_tokens = extract_paren_block(tokens, &mut pos);
                    let body = extract_brace_block(tokens, &mut pos);
                    if let Some((lhs_toks, is_of, rhs_toks)) = split_for_in_of_header(&header_tokens) {
                        let mut lpos = 0usize;
                        if matches!(lhs_toks.get(lpos), Some(Token::Let | Token::Const | Token::Var)) {
                            lpos += 1;
                        }
                        if let Some(pat) = parse_binding_pattern(&lhs_toks, &mut lpos) {
                            let mut rpos = 0usize;
                            let rhs_val = self.eval_expr(&rhs_toks, &mut rpos, dom, steps);
                            if let Some(err) = self.pending_throw.take() {
                                return LoopFlow::Throw(err);
                            }
                            let items = if is_of {
                                js_value_to_iterable(&rhs_val)
                            } else {
                                js_value_for_in_keys(&rhs_val)
                            };
                            for item in items {
                                if *steps >= 10_000 {
                                    break;
                                }
                                *steps += 1;
                                self.bind_pattern(&pat, item, dom, steps);
                                if let Some(err) = self.pending_throw.take() {
                                    return LoopFlow::Throw(err);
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
                    } else {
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
                        let prev = catch_param.as_ref().map(|p| {
                            let old = self.get_var(p);
                            self.declare_var(
                                p.clone(),
                                wrap_error_object_with_stack(err_val.clone(), &self.call_stack),
                            );
                            (p.clone(), old)
                        });
                        flow_res = self.exec_block_flow(&catch_body, dom, steps);
                        if let Some(pending) = self.pending_throw.take() {
                            flow_res = LoopFlow::Throw(pending);
                        }
                        if let Some((k, old_opt)) = prev {
                            if let Some(old) = old_opt {
                                self.declare_var(k, old);
                            } else {
                                self.remove_active_var(&k);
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
        // 0. Parçalayarak atama (`[a, b] = [b, a]` / `({ a, b } = obj)`)
        if matches!(tokens.get(*pos), Some(Token::LBracket | Token::LBrace)) {
            let save_pat = *pos;
            if let Some(pat) = parse_binding_pattern(tokens, pos)
                && matches!(tokens.get(*pos), Some(Token::Eq))
            {
                *pos += 1;
                let rhs = self.eval_expr(tokens, pos, dom, steps);
                self.bind_pattern(&pat, rhs.clone(), dom, steps);
                return rhs;
            }
            *pos = save_pat;
        }
        if matches!(tokens.get(*pos), Some(Token::LParen))
            && matches!(tokens.get(*pos + 1), Some(Token::LBrace | Token::LBracket))
        {
            let save_pat = *pos;
            *pos += 1;
            if let Some(pat) = parse_binding_pattern(tokens, pos)
                && matches!(tokens.get(*pos), Some(Token::Eq))
            {
                *pos += 1;
                let rhs = self.eval_expr(tokens, pos, dom, steps);
                if matches!(tokens.get(*pos), Some(Token::RParen)) {
                    *pos += 1;
                }
                self.bind_pattern(&pat, rhs.clone(), dom, steps);
                return rhs;
            }
            *pos = save_pat;
        }

        // 0.5. `location.hash = ...` / `window.location.hash = ...` / `document.location.hash = ...`
        if let Some(new_val_res) = self.try_exec_location_assignment(tokens, pos, dom, steps) {
            return new_val_res;
        }

        // A) Basit değişken artırma/azaltma veya atama: `sayac++`, `sayac--`, `sayac = ...`
        // ve değişken dizi/nesne mutasyonları: `arr.push(...)`, `arr[i] = ...`, `obj.k = ...`
        if let Some(Token::Ident(var_name)) = tokens.get(*pos).cloned() {
            match tokens.get(*pos + 1) {
                Some(Token::PlusPlus) => {
                    *pos += 2;
                    let next_num = self
                        .get_var(&var_name)
                        .as_ref()
                        .map_or(0.0, JsValue::to_number)
                        + 1.0;
                    let val = JsValue::Number(next_num);
                    self.assign_var(var_name, val.clone());
                    return val;
                }
                Some(Token::MinusMinus) => {
                    *pos += 2;
                    let next_num = self
                        .get_var(&var_name)
                        .as_ref()
                        .map_or(0.0, JsValue::to_number)
                        - 1.0;
                    let val = JsValue::Number(next_num);
                    self.assign_var(var_name, val.clone());
                    return val;
                }
                Some(Token::Eq) => {
                    *pos += 2;
                    let val = self.eval_expr(tokens, pos, dom, steps);
                    self.assign_var(var_name, val.clone());
                    return val;
                }
                Some(Token::Dot) => {
                    let mut cursor = *pos + 1;
                    let mut path: Vec<String> = Vec::new();
                    while matches!(tokens.get(cursor), Some(Token::Dot))
                        && let Some(field) = token_prop_name(tokens.get(cursor + 1))
                    {
                        path.push(field);
                        cursor += 2;
                    }
                    if !path.is_empty()
                        && matches!(tokens.get(cursor), Some(Token::Eq))
                        && matches!(self.get_var(&var_name), Some(JsValue::Object(_)))
                    {
                        *pos = cursor + 1;
                        let val = self.eval_expr(tokens, pos, dom, steps);
                        let mut ds_target: Option<String> = None;
                        let mut canvas_sync: Option<(String, String)> = None;
                        let mut rt_sync: Option<(BTreeMap<String, JsValue>, String)> = None;
                        self.with_var_mut(&var_name, |v| {
                            let mut cur = v;
                            for seg in &path[..path.len() - 1] {
                                if let JsValue::Object(map) = cur
                                    && let Some(next_v) = map.get_mut(seg)
                                {
                                    cur = next_v;
                                } else {
                                    return;
                                }
                            }
                            if let JsValue::Object(map) = cur {
                                let last_k = path[path.len() - 1].clone();
                                if path.len() == 1
                                    && let Some(JsValue::ElementRef(tid)) =
                                        map.get("__dataset_target")
                                {
                                    ds_target = Some(tid.clone());
                                }
                                if let Some(JsValue::Str(cid)) = map.get("__canvas2d_ref") {
                                    canvas_sync = Some((cid.clone(), last_k.clone()));
                                }
                                map.insert(last_k.clone(), val.clone());
                                if map.contains_key("__ws_id")
                                    || map.contains_key("__sse_id")
                                    || map.contains_key("__bc_id")
                                {
                                    rt_sync = Some((map.clone(), last_k));
                                }
                            }
                        });
                        if let Some((cid, cprop)) = canvas_sync {
                            self.sync_canvas_prop(&cid, &cprop, &val);
                        }
                        if let Some((rmap, rprop)) = rt_sync {
                            self.sync_realtime_prop(&rmap, &rprop, &val);
                        }
                        if let Some(tid) = ds_target {
                            let attr = dataset_key_to_attr(&path[0]);
                            let s = val.to_js_string();
                            self.with_target_node_mut(dom, &tid, |node| {
                                node.set_attribute(&attr, &s);
                            });
                        }
                        return val;
                    }
                    if path.len() >= 2
                        && matches!(tokens.get(cursor), Some(Token::LParen))
                        && matches!(
                            path.last().map(String::as_str),
                            Some("push" | "pop")
                        )
                        && matches!(self.get_var(&var_name), Some(JsValue::Object(_)))
                    {
                        *pos = cursor + 1;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        let method = path.last().unwrap().clone();
                        let out = self
                            .with_var_mut(&var_name, |v| {
                                let mut cur = v;
                                for seg in &path[..path.len() - 1] {
                                    if let JsValue::Object(map) = cur
                                        && let Some(next_v) = map.get_mut(seg)
                                    {
                                        cur = next_v;
                                    } else {
                                        return JsValue::Undefined;
                                    }
                                }
                                if let JsValue::Array(items) = cur {
                                    if method == "push" {
                                        for a in args {
                                            items.push(a);
                                        }
                                        return JsValue::Number(items.len() as f64);
                                    }
                                    return items.pop().unwrap_or(JsValue::Undefined);
                                }
                                JsValue::Undefined
                            })
                            .unwrap_or(JsValue::Undefined);
                        return out;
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
                        let mut ds_target: Option<String> = None;
                        let key_str = key_val.to_js_string();
                        if self
                            .with_var_mut(&var_name, |v| match v {
                                JsValue::Array(items) => {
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
                                    true
                                }
                                JsValue::Object(map) => {
                                    if let Some(JsValue::ElementRef(tid)) =
                                        map.get("__dataset_target")
                                    {
                                        ds_target = Some(tid.clone());
                                    }
                                    map.insert(key_str.clone(), rhs.clone());
                                    true
                                }
                                _ => false,
                            })
                            .unwrap_or(false)
                        {
                            if let Some(tid) = ds_target {
                                let attr = dataset_key_to_attr(&key_str);
                                let s = rhs.to_js_string();
                                self.with_target_node_mut(dom, &tid, |node| {
                                    node.set_attribute(&attr, &s);
                                });
                            }
                            return rhs;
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
                let prev_attr = if prop_name == "className" {
                    self.with_target_node_mut(dom, &target_id, |node| {
                        node.get_attribute("class").map(str::to_string)
                    })
                    .flatten()
                } else {
                    None
                };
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
                if prop_name == "className" {
                    self.record_dom_mutation(
                        dom,
                        &target_id,
                        "attributes",
                        Vec::new(),
                        Vec::new(),
                        Some("class".to_string()),
                        prev_attr,
                    );
                } else {
                    self.record_dom_mutation(
                        dom,
                        &target_id,
                        "childList",
                        Vec::new(),
                        Vec::new(),
                        None,
                        None,
                    );
                }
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

            // `.width = ...` / `.height = ...` (`<canvas>` / `<img>` boyutu + tuval yüzeyi sıfırlama)
            if let (Some(Token::Dot), Some(Token::Ident(prop)), Some(Token::Eq)) = (
                tokens.get(*pos),
                tokens.get(*pos + 1),
                tokens.get(*pos + 2),
            ) && (prop == "width" || prop == "height")
            {
                let is_w = prop == "width";
                *pos += 3;
                let val = self.eval_expr(tokens, pos, dom, steps);
                let num = (val.to_number().round().max(1.0) as u32).clamp(1, 2048);
                let resize_info = self.with_target_node_mut(dom, &target_id, |node| {
                    node.set_attribute(if is_w { "width" } else { "height" }, &num.to_string());
                    let cid = node
                        .get_attribute("data-anka-canvas")
                        .map(str::to_string);
                    let w = node
                        .get_attribute("width")
                        .and_then(|s| s.trim().parse::<u32>().ok())
                        .unwrap_or(300);
                    let h = node
                        .get_attribute("height")
                        .and_then(|s| s.trim().parse::<u32>().ok())
                        .unwrap_or(150);
                    (cid, w, h)
                });
                if let Some((Some(cid), w, h)) = resize_info
                    && let Some(surf) = self.canvases.get_mut(&cid)
                {
                    surf.resize(w, h);
                }
                return val;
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
                let prev_chk = self
                    .with_target_node_mut(dom, &target_id, |node| {
                        node.get_attribute("checked").map(str::to_string)
                    })
                    .flatten();
                self.with_target_node_mut(dom, &target_id, |node| {
                    if is_chk {
                        node.set_attribute("checked", "checked");
                    } else {
                        node.remove_attribute("checked");
                    }
                });
                self.record_dom_mutation(
                    dom,
                    &target_id,
                    "attributes",
                    Vec::new(),
                    Vec::new(),
                    Some("checked".to_string()),
                    prev_chk,
                );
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

            // `<audio>` / `<video>` özellikleri (`currentTime`, `muted`, `volume`, `src`)
            if let (Some(Token::Dot), Some(Token::Ident(prop)), Some(Token::Eq)) = (
                tokens.get(*pos),
                tokens.get(*pos + 1),
                tokens.get(*pos + 2),
            ) && matches!(
                prop.as_str(),
                "currentTime" | "muted" | "volume" | "src"
            ) {
                let prop_name = prop.clone();
                *pos += 3;
                let val = self.eval_expr(tokens, pos, dom, steps);
                match prop_name.as_str() {
                    "currentTime" => {
                        let target_ms = (val.to_number().max(0.0) * 1000.0).round() as u64;
                        self.with_target_node_mut(dom, &target_id, |node| {
                            let dur = node
                                .get_attribute("data-anka-media-dur")
                                .and_then(|s| s.parse::<u64>().ok())
                                .unwrap_or(0);
                            let clamped = if dur > 0 {
                                target_ms.min(dur)
                            } else {
                                target_ms
                            };
                            node.set_attribute("data-anka-media-cur", &clamped.to_string());
                        });
                    }
                    "muted" => {
                        let m = val.is_truthy();
                        self.with_target_node_mut(dom, &target_id, |node| {
                            node.set_attribute("data-anka-media-muted", if m { "1" } else { "0" });
                            if m {
                                node.set_attribute("muted", "");
                            } else {
                                node.remove_attribute("muted");
                            }
                        });
                    }
                    "volume" => {
                        let v = val.to_number().clamp(0.0, 1.0);
                        self.with_target_node_mut(dom, &target_id, |node| {
                            node.set_attribute("data-anka-media-vol", &format!("{v:.3}"));
                        });
                    }
                    "src" => {
                        let s = val.to_js_string();
                        self.with_target_node_mut(dom, &target_id, |node| {
                            node.set_attribute("src", &s);
                            node.set_attribute("data-anka-media-cur", "0");
                            node.set_attribute("data-anka-media-playing", "0");
                        });
                        self.has_active_media = Self::has_playing_media(dom);
                    }
                    _ => {}
                }
                return val;
            }

            // `.dataset.fooBar = ...` veya `.dataset["fooBar"] = ...`
            if let (Some(Token::Dot), Some(Token::Ident(ds_kw))) =
                (tokens.get(*pos), tokens.get(*pos + 1))
                && ds_kw == "dataset"
            {
                if let (Some(Token::Dot), Some(Token::Ident(ds_prop)), Some(Token::Eq)) =
                    (tokens.get(*pos + 2), tokens.get(*pos + 3).cloned(), tokens.get(*pos + 4))
                {
                    *pos += 5;
                    let val = self.eval_expr(tokens, pos, dom, steps);
                    let attr = dataset_key_to_attr(&ds_prop);
                    let s = val.to_js_string();
                    self.with_target_node_mut(dom, &target_id, |node| {
                        node.set_attribute(&attr, &s);
                    });
                    return val;
                }
                if matches!(tokens.get(*pos + 2), Some(Token::LBracket)) {
                    let save_ds = *pos;
                    *pos += 3;
                    let key_val = self.eval_expr(tokens, pos, dom, steps);
                    if matches!(tokens.get(*pos), Some(Token::RBracket))
                        && matches!(tokens.get(*pos + 1), Some(Token::Eq))
                    {
                        *pos += 2;
                        let val = self.eval_expr(tokens, pos, dom, steps);
                        let attr = dataset_key_to_attr(&key_val.to_js_string());
                        let s = val.to_js_string();
                        self.with_target_node_mut(dom, &target_id, |node| {
                            node.set_attribute(&attr, &s);
                        });
                        return val;
                    }
                    *pos = save_ds;
                }
            }

            // `.appendChild`, `.remove`, `.addEventListener`, `.setAttribute`, `.getAttribute`,
            // `.removeAttribute`, `.hasAttribute`, `.classList`, `.dataset` ve okunabilir özellikler:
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
            if let Some(JsValue::ElementRef(id)) = self.get_var(&var_name) {
                *pos += 1;
                return Some(id);
            }
            if matches!(tokens.get(*pos + 1), Some(Token::LBracket))
                && let Some(JsValue::Array(items)) = self.get_var(&var_name)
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
        let cond = self.eval_nullish(tokens, pos, dom, steps);
        if matches!(tokens.get(*pos), Some(Token::Question)) {
            *pos += 1;
            if cond.is_truthy() {
                let then_val = self.eval_expr(tokens, pos, dom, steps);
                if matches!(tokens.get(*pos), Some(Token::Colon)) {
                    *pos += 1;
                    skip_ternary_branch(tokens, pos, false);
                }
                return then_val;
            }
            skip_ternary_branch(tokens, pos, true);
            if matches!(tokens.get(*pos), Some(Token::Colon)) {
                *pos += 1;
                return self.eval_expr(tokens, pos, dom, steps);
            }
            return JsValue::Undefined;
        }
        cond
    }

    fn eval_nullish(
        &mut self,
        tokens: &[Token],
        pos: &mut usize,
        dom: &mut DomNode,
        steps: &mut usize,
    ) -> JsValue {
        let mut left = self.eval_or(tokens, pos, dom, steps);
        while matches!(tokens.get(*pos), Some(Token::Nullish)) {
            *pos += 1;
            if !matches!(left, JsValue::Null | JsValue::Undefined) {
                skip_logical_operand(tokens, pos, false);
            } else {
                left = self.eval_or(tokens, pos, dom, steps);
            }
        }
        left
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
                && let Some(prop) = token_prop_name(tokens.get(*pos + 1))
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
                    JsValue::Array(items) if prop == "findIndex" && matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        let cb_code = args.first().map_or_else(String::new, JsValue::to_js_string);
                        let items_owned = items.clone();
                        let mut found_idx = -1.0f64;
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
                                found_idx = idx as f64;
                                break;
                            }
                        }
                        val = JsValue::Number(found_idx);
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
                    JsValue::Array(items) if prop == "indexOf" && matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        let needle = args.first().cloned().unwrap_or(JsValue::Undefined);
                        let len = items.len() as isize;
                        let mut from = args
                            .get(1)
                            .map_or(0isize, |v| v.to_number().trunc() as isize);
                        if from < 0 {
                            from = (len + from).max(0);
                        }
                        let found = (from as usize..items.len())
                            .find(|&idx| js_values_equal(&items[idx], &needle))
                            .map_or(-1.0, |idx| idx as f64);
                        val = JsValue::Number(found);
                        continue;
                    }
                    JsValue::Array(items) if prop == "lastIndexOf" && matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        let needle = args.first().cloned().unwrap_or(JsValue::Undefined);
                        let len = items.len();
                        let found = if len == 0 {
                            -1.0
                        } else {
                            let max_idx = match args.get(1) {
                                Some(v) if !matches!(v, JsValue::Undefined) => {
                                    let raw = v.to_number().trunc() as isize;
                                    let norm = if raw < 0 {
                                        (len as isize) + raw
                                    } else {
                                        raw.min((len as isize) - 1)
                                    };
                                    if norm < 0 { None } else { Some(norm as usize) }
                                }
                                _ => Some(len - 1),
                            };
                            match max_idx {
                                Some(end_i) => (0..=end_i)
                                    .rev()
                                    .find(|&idx| js_values_equal(&items[idx], &needle))
                                    .map_or(-1.0, |idx| idx as f64),
                                None => -1.0,
                            }
                        };
                        val = JsValue::Number(found);
                        continue;
                    }
                    JsValue::Array(items) if prop == "reduce" && matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        let cb_code = args.first().map_or_else(String::new, JsValue::to_js_string);
                        let items_owned = items.clone();
                        let (mut acc, start_idx) = if args.len() >= 2 {
                            (args[1].clone(), 0usize)
                        } else if !items_owned.is_empty() {
                            (items_owned[0].clone(), 1usize)
                        } else {
                            (JsValue::Undefined, 0usize)
                        };
                        for (idx, item) in items_owned.iter().enumerate().skip(start_idx) {
                            if !cb_code.trim().is_empty() {
                                acc = self.invoke_callback(
                                    &cb_code,
                                    vec![
                                        acc,
                                        item.clone(),
                                        JsValue::Number(idx as f64),
                                        JsValue::Array(items_owned.clone()),
                                    ],
                                    dom,
                                );
                            }
                        }
                        val = acc;
                        continue;
                    }
                    JsValue::Array(items) if prop == "slice" && matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        let len = items.len() as isize;
                        let start = args.first().map_or(0isize, |v| {
                            if matches!(v, JsValue::Undefined) {
                                0
                            } else {
                                let s = v.to_number().trunc() as isize;
                                if s < 0 { (len + s).max(0) } else { s.min(len) }
                            }
                        }) as usize;
                        let end = args.get(1).map_or(len, |v| {
                            if matches!(v, JsValue::Undefined) {
                                len
                            } else {
                                let e = v.to_number().trunc() as isize;
                                if e < 0 { (len + e).max(0) } else { e.min(len) }
                            }
                        }) as usize;
                        let sliced = if start < end {
                            items[start..end].to_vec()
                        } else {
                            Vec::new()
                        };
                        val = JsValue::Array(sliced);
                        continue;
                    }
                    JsValue::Array(items) if prop == "concat" && matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        let mut combined = items.clone();
                        for a in args {
                            match a {
                                JsValue::Array(other) => combined.extend(other),
                                single => combined.push(single),
                            }
                        }
                        val = JsValue::Array(combined);
                        continue;
                    }
                    JsValue::Array(items) if prop == "reverse" && matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        *pos += 3;
                        let _ = self.parse_call_args(tokens, pos, dom, steps);
                        let mut rev = items.clone();
                        rev.reverse();
                        val = JsValue::Array(rev);
                        continue;
                    }
                    JsValue::Array(items) if prop == "splice" && matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        let mut clone_vec = items.clone();
                        val = JsValue::Array(apply_array_splice(&mut clone_vec, &args));
                        continue;
                    }
                    JsValue::Array(items) if prop == "sort" && matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        let cmp_cb = args
                            .first()
                            .filter(|v| !matches!(v, JsValue::Undefined))
                            .map(JsValue::to_js_string);
                        let mut sorted = items.clone();
                        self.sort_js_array(&mut sorted, cmp_cb.as_deref(), dom);
                        val = JsValue::Array(sorted);
                        continue;
                    }
                    JsValue::Array(items) if prop == "flat" && matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        let depth = args
                            .first()
                            .filter(|v| !matches!(v, JsValue::Undefined))
                            .map_or(1usize, |v| {
                                let n = v.to_number();
                                if n.is_infinite() && n > 0.0 {
                                    64
                                } else {
                                    n.clamp(0.0, 64.0) as usize
                                }
                            });
                        val = JsValue::Array(flatten_js_array(items, depth));
                        continue;
                    }
                    JsValue::Array(items) if prop == "flatMap" && matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        let cb_code = args.first().map_or_else(String::new, JsValue::to_js_string);
                        let items_owned = items.clone();
                        let mut out = Vec::new();
                        for (idx, item) in items_owned.into_iter().enumerate() {
                            let res = if cb_code.trim().is_empty() {
                                item
                            } else {
                                self.invoke_callback(
                                    &cb_code,
                                    vec![item, JsValue::Number(idx as f64)],
                                    dom,
                                )
                            };
                            match res {
                                JsValue::Array(inner) => out.extend(inner),
                                other => out.push(other),
                            }
                        }
                        val = JsValue::Array(out);
                        continue;
                    }
                    JsValue::Promise(pid) if prop == "then" && matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        let promise_id = *pid;
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        let ok_cb = args.first().map(JsValue::to_js_string);
                        let err_cb = args.get(1).map(JsValue::to_js_string);
                        let next_pid =
                            self.attach_promise_link(promise_id, ok_cb, err_cb, false, dom);
                        val = JsValue::Promise(next_pid);
                        continue;
                    }
                    JsValue::Promise(pid) if prop == "catch" && matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        let promise_id = *pid;
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        let err_cb = args.first().map(JsValue::to_js_string);
                        let next_pid =
                            self.attach_promise_link(promise_id, None, err_cb, false, dom);
                        val = JsValue::Promise(next_pid);
                        continue;
                    }
                    JsValue::Promise(pid) if prop == "finally" && matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        let promise_id = *pid;
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        let fin_cb = args.first().map(JsValue::to_js_string);
                        let next_pid =
                            self.attach_promise_link(promise_id, fin_cb, None, true, dom);
                        val = JsValue::Promise(next_pid);
                        continue;
                    }
                    JsValue::Str(s) if prop == "length" && !matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        *pos += 2;
                        val = JsValue::Number(s.chars().count() as f64);
                        continue;
                    }
                    JsValue::Str(s) if matches!(tokens.get(*pos + 2), Some(Token::LParen)) => {
                        let s_owned = s.clone();
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        if let Some(res) = eval_string_method(&s_owned, &prop, &args) {
                            val = res;
                            continue;
                        }
                        val = JsValue::Undefined;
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
                    JsValue::Object(map)
                        if map.contains_key("__date_ms")
                            && matches!(tokens.get(*pos + 2), Some(Token::LParen)) =>
                    {
                        let ms = map.get("__date_ms").map_or(f64::NAN, JsValue::to_number);
                        *pos += 3;
                        let _args = self.parse_call_args(tokens, pos, dom, steps);
                        val = eval_date_method(ms, &prop);
                        continue;
                    }
                    JsValue::Object(map) if map.contains_key("__url_href") => {
                        let map_cloned = map.clone();
                        if matches!(tokens.get(*pos + 2), Some(Token::LParen)) {
                            *pos += 3;
                            let _ = self.parse_call_args(tokens, pos, dom, steps);
                            val = if prop == "toString" || prop == "toJSON" {
                                map_cloned.get("__url_href").cloned().unwrap_or(JsValue::Undefined)
                            } else {
                                JsValue::Undefined
                            };
                            continue;
                        }
                        *pos += 2;
                        val = eval_url_prop(&map_cloned, &prop);
                        continue;
                    }
                    JsValue::Object(map) if is_collection_map(map) => {
                        let mut map_cloned = map.clone();
                        if matches!(tokens.get(*pos + 2), Some(Token::LParen)) {
                            *pos += 3;
                            let args = self.parse_call_args(tokens, pos, dom, steps);
                            val = self.eval_collection_call(&mut map_cloned, &prop, &args, dom);
                            continue;
                        }
                        *pos += 2;
                        if prop == "size" {
                            val = JsValue::Number(collection_size(&map_cloned) as f64);
                        } else {
                            val = map_cloned.get(&prop).cloned().unwrap_or(JsValue::Undefined);
                        }
                        continue;
                    }
                    JsValue::Object(map)
                        if map.contains_key("__regex_pattern") =>
                    {
                        let pat = map
                            .get("__regex_pattern")
                            .map_or_else(String::new, JsValue::to_js_string);
                        let flags = map
                            .get("__regex_flags")
                            .map_or_else(String::new, JsValue::to_js_string);
                        if matches!(tokens.get(*pos + 2), Some(Token::LParen)) {
                            *pos += 3;
                            let args = self.parse_call_args(tokens, pos, dom, steps);
                            let input = args.first().map_or_else(String::new, JsValue::to_js_string);
                            val = match prop.as_str() {
                                "test" => JsValue::Bool(regex_test(&pat, &flags, &input)),
                                "exec" => match regex_exec(&pat, &flags, &input) {
                                    Some((_, _, caps)) => caps_to_js_array(caps),
                                    None => JsValue::Null,
                                },
                                "toString" => JsValue::Str(format!("/{pat}/{flags}")),
                                _ => JsValue::Undefined,
                            };
                            continue;
                        }
                        *pos += 2;
                        val = match prop.as_str() {
                            "source" => JsValue::Str(pat),
                            "flags" => JsValue::Str(flags),
                            "global" => JsValue::Bool(flags.contains('g')),
                            "ignoreCase" => JsValue::Bool(flags.contains('i')),
                            "multiline" => JsValue::Bool(flags.contains('m')),
                            _ => map.get(&prop).cloned().unwrap_or(JsValue::Undefined),
                        };
                        continue;
                    }
                    JsValue::Object(map)
                        if map.contains_key("__abort_signal_id") =>
                    {
                        let sid = match map.get("__abort_signal_id") {
                            Some(JsValue::Number(n)) => *n as u64,
                            _ => 0,
                        };
                        *pos += 2;
                        if prop == "aborted" {
                            val = JsValue::Bool(self.aborted_signals.contains(&sid));
                        } else if prop == "reason" {
                            val = self
                                .signal_reasons
                                .get(&sid)
                                .cloned()
                                .unwrap_or(JsValue::Undefined);
                        } else {
                            val = map.get(&prop).cloned().unwrap_or(JsValue::Undefined);
                        }
                        continue;
                    }
                    JsValue::Object(map)
                        if (map.contains_key("__event_obj")
                            || map.contains_key("type")
                            || map.contains_key("__mutation_observer_id")
                            || map.contains_key("__ws_id")
                            || map.contains_key("__sse_id")
                            || map.contains_key("__bc_id")
                            || map.contains_key("__dom_parser")
                            || map.contains_key("__text_encoder")
                            || map.contains_key("__text_decoder")
                            || map.contains_key("__canvas2d_ref")
                            || map.contains_key("__canvas_grad_id"))
                            && matches!(tokens.get(*pos + 2), Some(Token::LParen)) =>
                    {
                        let map_cloned = map.clone();
                        let saved_pos = *pos;
                        *pos += 2;
                        if let Some(res) = self.eval_special_object_call(
                            &map_cloned,
                            &prop,
                            tokens,
                            pos,
                            dom,
                            steps,
                            None,
                        ) {
                            val = res;
                            continue;
                        }
                        *pos = saved_pos;
                    }
                    JsValue::Object(map)
                        if map.contains_key("__abort_ctrl_id")
                            && prop == "abort"
                            && matches!(tokens.get(*pos + 2), Some(Token::LParen)) =>
                    {
                        let sid = match map.get("__abort_ctrl_id") {
                            Some(JsValue::Number(n)) => *n as u64,
                            _ => 0,
                        };
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        self.trigger_abort(sid, args.into_iter().next(), dom);
                        val = JsValue::Undefined;
                        continue;
                    }
                    JsValue::Object(map)
                        if map.contains_key("__class")
                            && matches!(tokens.get(*pos + 2), Some(Token::LParen)) =>
                    {
                        let cls_name = map
                            .get("__class")
                            .map_or_else(String::new, JsValue::to_js_string);
                        let obj_clone = JsValue::Object(map.clone());
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        if let Some((owner_cls, func)) = self.resolve_class_method(&cls_name, &prop)
                        {
                            let (ret, _) = self.call_method_with_this(
                                &owner_cls,
                                obj_clone,
                                &func,
                                args,
                                dom,
                                steps,
                            );
                            val = ret;
                        } else {
                            val = JsValue::Undefined;
                        }
                        continue;
                    }
                    JsValue::Object(map) => {
                        *pos += 2;
                        if let Some(live) = self.read_realtime_prop(map, &prop) {
                            val = live;
                        } else {
                            val = map.get(&prop).cloned().unwrap_or(JsValue::Undefined);
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            if matches!(tokens.get(*pos), Some(Token::LParen))
                && let JsValue::Str(ref fn_ref) = val
                && let Some(fn_name) = fn_ref.strip_suffix("()")
                && self.functions.contains_key(fn_name)
            {
                let fn_name = fn_name.to_string();
                *pos += 1;
                let args = self.parse_call_args(tokens, pos, dom, steps);
                val = self.call_function_by_name(&fn_name, args, dom, steps);
                continue;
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
            Token::Regex(pat, flags) => {
                *pos += 1;
                build_regex_object(&pat, &flags)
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
                let v = self.eval_postfix(tokens, pos, dom, steps);
                JsValue::Bool(!v.is_truthy())
            }
            Token::Minus => {
                *pos += 1;
                let v = self.eval_postfix(tokens, pos, dom, steps);
                JsValue::Number(-v.to_number())
            }
            Token::LParen => {
                if let Some((params, prelude, after_arrow)) =
                    try_parse_arrow_params_after_lparen(tokens, *pos)
                {
                    *pos = after_arrow;
                    return self.register_arrow_fn(params, prelude, tokens, pos, false);
                }
                *pos += 1;
                let v = self.eval_expr(tokens, pos, dom, steps);
                if matches!(tokens.get(*pos), Some(Token::RParen)) {
                    *pos += 1;
                }
                v
            }
            Token::Async => {
                *pos += 1;
                if matches!(tokens.get(*pos), Some(Token::Function)) {
                    *pos += 1;
                    if matches!(tokens.get(*pos), Some(Token::Ident(_))) {
                        *pos += 1;
                    }
                    let (params, mut full_body) = parse_fn_params_with_prelude(tokens, pos);
                    full_body.extend(extract_brace_block(tokens, pos));
                    let anon_name = format!("__anka_cb_{}", self.functions.len());
                    self.functions.insert(
                        anon_name.clone(),
                        JsFunction {
                            params,
                            body: full_body,
                            is_async: true,
                            captured_env: self.active_closure.clone(),
                        },
                    );
                    return JsValue::Str(format!("{anon_name}()"));
                }
                if matches!(tokens.get(*pos), Some(Token::LParen))
                    && let Some((params, prelude, after_arrow)) =
                        try_parse_arrow_params_after_lparen(tokens, *pos)
                {
                    *pos = after_arrow;
                    return self.register_arrow_fn(params, prelude, tokens, pos, true);
                }
                if let Some(Token::Ident(p)) = tokens.get(*pos).cloned()
                    && matches!(tokens.get(*pos + 1), Some(Token::Arrow))
                {
                    *pos += 2;
                    return self.register_arrow_fn(vec![p], Vec::new(), tokens, pos, true);
                }
                self.eval_primary(tokens, pos, dom, steps)
            }
            Token::Await => {
                *pos += 1;
                let v = self.eval_postfix(tokens, pos, dom, steps);
                match v {
                    JsValue::Promise(pid) => match self.resolved_promises.get(&pid).cloned() {
                        Some(PromiseOutcome::Fulfilled(inner)) => inner,
                        Some(PromiseOutcome::Rejected(err)) => {
                            self.pending_throw = Some(err);
                            JsValue::Undefined
                        }
                        None => JsValue::Promise(pid),
                    },
                    other => other,
                }
            }
            Token::Function => {
                // Anonim veya isimlendirilmiş fonksiyon ifadesi: `function(veri) { ... }` / `function ad(veri) { ... }`
                *pos += 1;
                if matches!(tokens.get(*pos), Some(Token::Ident(_))) {
                    *pos += 1;
                }
                let (params, mut full_body) = parse_fn_params_with_prelude(tokens, pos);
                full_body.extend(extract_brace_block(tokens, pos));
                let anon_name = format!("__anka_cb_{}", self.functions.len());
                self.functions.insert(
                    anon_name.clone(),
                    JsFunction {
                        params,
                        body: full_body,
                        is_async: false,
                        captured_env: self.active_closure.clone(),
                    },
                );
                JsValue::Str(format!("{anon_name}()"))
            }
            Token::LBracket => {
                // Dizi sabiti: `[10, ...diger, "anka", true]`
                *pos += 1;
                let mut items = Vec::new();
                while *pos < tokens.len() && !matches!(tokens[*pos], Token::RBracket) {
                    if matches!(tokens.get(*pos), Some(Token::DotDotDot)) {
                        *pos += 1;
                        let spread_val = self.eval_expr(tokens, pos, dom, steps);
                        items.extend(js_value_to_iterable(&spread_val));
                    } else {
                        items.push(self.eval_expr(tokens, pos, dom, steps));
                    }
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
                // Nesne sabiti: `{ ad: "Anka", ...ek, kisaltma, "surum": 3 }`
                *pos += 1;
                let mut map = BTreeMap::new();
                while *pos < tokens.len() && !matches!(tokens[*pos], Token::RBrace) {
                    if matches!(tokens.get(*pos), Some(Token::DotDotDot)) {
                        *pos += 1;
                        let spread_src = self.eval_expr(tokens, pos, dom, steps);
                        if let JsValue::Object(src_map) = spread_src {
                            for (k, v) in src_map {
                                if !is_internal_obj_key(&k) {
                                    map.insert(k, v);
                                }
                            }
                        }
                        if matches!(tokens.get(*pos), Some(Token::Comma)) {
                            *pos += 1;
                            continue;
                        }
                        break;
                    }
                    let (key, key_is_ident) = match tokens.get(*pos).cloned() {
                        Some(Token::Str(k)) => {
                            *pos += 1;
                            (k, false)
                        }
                        Some(tok) if token_prop_name(Some(&tok)).is_some() => {
                            *pos += 1;
                            (token_prop_name(Some(&tok)).unwrap_or_default(), true)
                        }
                        _ => break,
                    };
                    if matches!(tokens.get(*pos), Some(Token::Colon)) {
                        *pos += 1;
                        let val = self.eval_expr(tokens, pos, dom, steps);
                        map.insert(key, val);
                    } else if key_is_ident {
                        let val = self.get_var(&key).unwrap_or(JsValue::Undefined);
                        map.insert(key, val);
                    }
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
                    return self.register_arrow_fn(vec![name], Vec::new(), tokens, pos, false);
                }

                // 0. `new Error(...)`, `new Date(...)`, `new URL(...)`, `new Set(...)`, `new Map(...)`,
                // `new FormData(...)`, `new Headers(...)`, `new Request(...)`, `new Response(...)`, `new Sinif(...)`
                if name == "new" {
                    if let Some(Token::Ident(ctor)) = tokens.get(*pos).cloned()
                        && matches!(tokens.get(*pos + 1), Some(Token::LParen))
                    {
                        match ctor.as_str() {
                            "Date" => {
                                *pos += 2;
                                let args = self.parse_call_args(tokens, pos, dom, steps);
                                return build_date_object(parse_date_args(&args));
                            }
                            "Error" => {
                                *pos += 2;
                                let args = self.parse_call_args(tokens, pos, dom, steps);
                                let msg = args.first().map_or_else(String::new, JsValue::to_js_string);
                                return wrap_error_object_with_stack(JsValue::Str(msg), &self.call_stack);
                            }
                            "Event" | "CustomEvent" => {
                                let is_custom = ctor == "CustomEvent";
                                *pos += 2;
                                let args = self.parse_call_args(tokens, pos, dom, steps);
                                let ev_type =
                                    args.first().map_or_else(String::new, JsValue::to_js_string);
                                return build_event_object(&ev_type, args.get(1), is_custom);
                            }
                            "MutationObserver" => {
                                *pos += 2;
                                let args = self.parse_call_args(tokens, pos, dom, steps);
                                let cb = args.into_iter().next().unwrap_or(JsValue::Undefined);
                                let id = self.alloc_observer(cb);
                                let mut map = BTreeMap::new();
                                map.insert(
                                    "__mutation_observer_id".to_string(),
                                    JsValue::Number(id as f64),
                                );
                                return JsValue::Object(map);
                            }
                            "WebSocket" => {
                                *pos += 2;
                                let args = self.parse_call_args(tokens, pos, dom, steps);
                                let raw_url =
                                    args.first().map_or_else(String::new, JsValue::to_js_string);
                                let protocols = match args.get(1) {
                                    Some(JsValue::Str(p)) => vec![p.clone()],
                                    Some(JsValue::Array(arr)) => {
                                        arr.iter().map(JsValue::to_js_string).collect()
                                    }
                                    _ => Vec::new(),
                                };
                                return self.create_websocket(&raw_url, &protocols);
                            }
                            "EventSource" => {
                                *pos += 2;
                                let args = self.parse_call_args(tokens, pos, dom, steps);
                                let raw_url =
                                    args.first().map_or_else(String::new, JsValue::to_js_string);
                                return self.create_eventsource(&raw_url, None);
                            }
                            "DOMParser" => {
                                *pos += 2;
                                let _ = self.parse_call_args(tokens, pos, dom, steps);
                                let mut map = BTreeMap::new();
                                map.insert("__dom_parser".to_string(), JsValue::Bool(true));
                                return JsValue::Object(map);
                            }
                            "TextEncoder" => {
                                *pos += 2;
                                let _ = self.parse_call_args(tokens, pos, dom, steps);
                                let mut map = BTreeMap::new();
                                map.insert("__text_encoder".to_string(), JsValue::Bool(true));
                                map.insert("encoding".to_string(), JsValue::Str("utf-8".to_string()));
                                return JsValue::Object(map);
                            }
                            "TextDecoder" => {
                                *pos += 2;
                                let args = self.parse_call_args(tokens, pos, dom, steps);
                                let label = args
                                    .first()
                                    .filter(|v| !matches!(v, JsValue::Undefined))
                                    .map_or_else(|| "utf-8".to_string(), JsValue::to_js_string);
                                let mut map = BTreeMap::new();
                                map.insert("__text_decoder".to_string(), JsValue::Bool(true));
                                map.insert("encoding".to_string(), JsValue::Str(label.to_ascii_lowercase()));
                                return JsValue::Object(map);
                            }
                            "BroadcastChannel" => {
                                *pos += 2;
                                let args = self.parse_call_args(tokens, pos, dom, steps);
                                let ch_name =
                                    args.first().map_or_else(String::new, JsValue::to_js_string);
                                self.next_broadcast_id += 1;
                                let bc_id = self.next_broadcast_id;
                                self.broadcast_handles.push(BroadcastHandle {
                                    id: bc_id,
                                    name: ch_name.clone(),
                                    closed: false,
                                    onmessage: None,
                                    listeners: Vec::new(),
                                });
                                let mut map = BTreeMap::new();
                                map.insert("__bc_id".to_string(), JsValue::Number(bc_id as f64));
                                map.insert("name".to_string(), JsValue::Str(ch_name));
                                map.insert("onmessage".to_string(), JsValue::Null);
                                return JsValue::Object(map);
                            }
                            "Uint8Array" => {
                                *pos += 2;
                                let args = self.parse_call_args(tokens, pos, dom, steps);
                                let arr = match args.first() {
                                    Some(JsValue::Number(n)) => {
                                        let len = (n.max(0.0) as usize).min(65536);
                                        vec![JsValue::Number(0.0); len]
                                    }
                                    Some(JsValue::Array(items)) => items
                                        .iter()
                                        .map(|v| {
                                            JsValue::Number(f64::from(
                                                (v.to_number() as i64).rem_euclid(256) as u8,
                                            ))
                                        })
                                        .collect(),
                                    _ => Vec::new(),
                                };
                                return JsValue::Array(arr);
                            }
                            "AbortController" => {
                                *pos += 2;
                                let _args = self.parse_call_args(tokens, pos, dom, steps);
                                let sid = self.alloc_signal();
                                let mut sig_map = BTreeMap::new();
                                sig_map.insert("__abort_signal_id".to_string(), JsValue::Number(sid as f64));
                                sig_map.insert("aborted".to_string(), JsValue::Bool(false));
                                sig_map.insert("reason".to_string(), JsValue::Undefined);
                                let mut ctrl_map = BTreeMap::new();
                                ctrl_map.insert("__abort_ctrl_id".to_string(), JsValue::Number(sid as f64));
                                ctrl_map.insert("signal".to_string(), JsValue::Object(sig_map));
                                return JsValue::Object(ctrl_map);
                            }
                            "URL" => {
                                *pos += 2;
                                let args = self.parse_call_args(tokens, pos, dom, steps);
                                let raw =
                                    args.first().map_or_else(String::new, JsValue::to_js_string);
                                let base = args
                                    .get(1)
                                    .filter(|v| !matches!(v, JsValue::Undefined))
                                    .map(JsValue::to_js_string);
                                return build_url_object(&raw, base.as_deref());
                            }
                            "URLSearchParams" => {
                                *pos += 2;
                                let args = self.parse_call_args(tokens, pos, dom, steps);
                                return build_usp_object(args.first());
                            }
                            "Set" => {
                                *pos += 2;
                                let args = self.parse_call_args(tokens, pos, dom, steps);
                                return build_set_object(args.first());
                            }
                            "Map" => {
                                *pos += 2;
                                let args = self.parse_call_args(tokens, pos, dom, steps);
                                return build_map_object(args.first());
                            }
                            "FormData" => {
                                *pos += 2;
                                let args = self.parse_call_args(tokens, pos, dom, steps);
                                return self.build_form_data_object(args.first(), dom);
                            }
                            "Headers" => {
                                *pos += 2;
                                let args = self.parse_call_args(tokens, pos, dom, steps);
                                return build_headers_object(args.first());
                            }
                            "Request" => {
                                *pos += 2;
                                let args = self.parse_call_args(tokens, pos, dom, steps);
                                return build_request_object(&args);
                            }
                            "Response" => {
                                *pos += 2;
                                let args = self.parse_call_args(tokens, pos, dom, steps);
                                return build_response_value(&args);
                            }
                            "RegExp" => {
                                *pos += 2;
                                let args = self.parse_call_args(tokens, pos, dom, steps);
                                return build_regex_from_args(&args);
                            }
                            _ if self.classes.contains_key(&ctor) => {
                                *pos += 2;
                                let args = self.parse_call_args(tokens, pos, dom, steps);
                                return self.instantiate_class(&ctor, args, dom, steps);
                            }
                            _ => {}
                        }
                    }
                    return self.eval_primary(tokens, pos, dom, steps);
                }
                if name == "super" && matches!(tokens.get(*pos), Some(Token::LParen)) {
                    *pos += 1;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    let cur_cls = self.get_var("__super_class").map(|v| v.to_js_string());
                    if let Some(cls_n) = cur_cls
                        && let Some(parent_name) =
                            self.classes.get(&cls_n).and_then(|c| c.parent.clone())
                        && let Some(parent_ctor) = self
                            .classes
                            .get(&parent_name)
                            .and_then(|c| c.constructor.clone())
                    {
                        let cur_this = self.get_var("this").unwrap_or(JsValue::Undefined);
                        let (_, updated) = self.call_method_with_this(
                            &parent_name,
                            cur_this,
                            &parent_ctor,
                            args,
                            dom,
                            steps,
                        );
                        self.assign_var("this".to_string(), updated);
                    }
                    return self.get_var("this").unwrap_or(JsValue::Undefined);
                }
                if name == "URL" && matches!(tokens.get(*pos), Some(Token::LParen)) {
                    *pos += 1;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    let raw = args.first().map_or_else(String::new, JsValue::to_js_string);
                    let base = args
                        .get(1)
                        .filter(|v| !matches!(v, JsValue::Undefined))
                        .map(JsValue::to_js_string);
                    return build_url_object(&raw, base.as_deref());
                }
                if name == "URLSearchParams" && matches!(tokens.get(*pos), Some(Token::LParen)) {
                    *pos += 1;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    return build_usp_object(args.first());
                }
                if name == "WebSocket"
                    && matches!(tokens.get(*pos), Some(Token::Dot))
                    && let Some(Token::Ident(c)) = tokens.get(*pos + 1).cloned()
                {
                    let val = match c.as_str() {
                        "CONNECTING" => Some(0.0),
                        "OPEN" => Some(1.0),
                        "CLOSING" => Some(2.0),
                        "CLOSED" => Some(3.0),
                        _ => None,
                    };
                    if let Some(num) = val {
                        *pos += 2;
                        return JsValue::Number(num);
                    }
                }
                if name == "EventSource"
                    && matches!(tokens.get(*pos), Some(Token::Dot))
                    && let Some(Token::Ident(c)) = tokens.get(*pos + 1).cloned()
                {
                    let val = match c.as_str() {
                        "CONNECTING" => Some(0.0),
                        "OPEN" => Some(1.0),
                        "CLOSED" => Some(2.0),
                        _ => None,
                    };
                    if let Some(num) = val {
                        *pos += 2;
                        return JsValue::Number(num);
                    }
                }
                if name == "Response"
                    && matches!(tokens.get(*pos), Some(Token::Dot))
                    && let Some(Token::Ident(m)) = tokens.get(*pos + 1).cloned()
                    && m == "json"
                    && matches!(tokens.get(*pos + 2), Some(Token::LParen))
                {
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    let body = args
                        .first()
                        .map_or_else(|| "null".to_string(), stringify_js_value);
                    let mut r_args = vec![JsValue::Str(body)];
                    if let Some(init) = args.get(1) {
                        r_args.push(init.clone());
                    }
                    return build_response_value(&r_args);
                }
                if name == "Object"
                    && matches!(tokens.get(*pos), Some(Token::Dot))
                    && let Some(Token::Ident(m)) = tokens.get(*pos + 1).cloned()
                    && matches!(tokens.get(*pos + 2), Some(Token::LParen))
                {
                    *pos += 3;
                    let assign_target_var = if m == "assign"
                        && let Some(Token::Ident(vname)) = tokens.get(*pos).cloned()
                        && matches!(tokens.get(*pos + 1), Some(Token::Comma | Token::RParen))
                    {
                        Some(vname)
                    } else {
                        None
                    };
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    let res = eval_object_static(&m, &args);
                    if let Some(target_var) = assign_target_var
                        && matches!(self.get_var(&target_var), Some(JsValue::Object(_)))
                    {
                        self.assign_var(target_var, res.clone());
                    }
                    return res;
                }
                if name == "Array"
                    && matches!(tokens.get(*pos), Some(Token::Dot))
                    && let Some(Token::Ident(m)) = tokens.get(*pos + 1).cloned()
                    && matches!(tokens.get(*pos + 2), Some(Token::LParen))
                {
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    return eval_array_static(&m, &args);
                }
                if matches!(
                    name.as_str(),
                    "parseInt"
                        | "parseFloat"
                        | "isNaN"
                        | "isFinite"
                        | "Number"
                        | "String"
                        | "Boolean"
                        | "encodeURIComponent"
                        | "decodeURIComponent"
                        | "structuredClone"
                ) && matches!(tokens.get(*pos), Some(Token::LParen))
                {
                    *pos += 1;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    return eval_global_builtin(&name, &args);
                }
                if name == "Error" && matches!(tokens.get(*pos), Some(Token::LParen)) {
                    *pos += 1;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    let msg = args.first().map_or_else(String::new, JsValue::to_js_string);
                    return wrap_error_object_with_stack(JsValue::Str(msg), &self.call_stack);
                }
                if name == "Date" {
                    if matches!(tokens.get(*pos), Some(Token::Dot))
                        && let Some(Token::Ident(m)) = tokens.get(*pos + 1).cloned()
                        && matches!(tokens.get(*pos + 2), Some(Token::LParen))
                    {
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        return match m.as_str() {
                            "now" => JsValue::Number(now_unix_ms() as f64),
                            "parse" => {
                                let raw =
                                    args.first().map_or_else(String::new, JsValue::to_js_string);
                                JsValue::Number(parse_date_str_ms(&raw).unwrap_or(f64::NAN))
                            }
                            "UTC" => JsValue::Number(parse_date_utc_tuple(&args)),
                            _ => JsValue::Undefined,
                        };
                    }
                    if matches!(tokens.get(*pos), Some(Token::LParen)) {
                        *pos += 1;
                        let _args = self.parse_call_args(tokens, pos, dom, steps);
                        return JsValue::Str(format_js_date_utc(now_unix_ms() as f64));
                    }
                    return JsValue::Undefined;
                }
                if name == "Math"
                    && matches!(tokens.get(*pos), Some(Token::Dot))
                    && let Some(Token::Ident(m)) = tokens.get(*pos + 1).cloned()
                {
                    if matches!(tokens.get(*pos + 2), Some(Token::LParen)) {
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        return eval_math_method(&m, &args);
                    }
                    *pos += 2;
                    return eval_math_prop(&m);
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
                        if prop == "createDocumentFragment"
                            && matches!(tokens.get(*pos), Some(Token::LParen))
                        {
                            *pos += 1;
                            let _ = self.parse_call_args(tokens, pos, dom, steps);
                            self.next_created_id += 1;
                            let uid = format!("__anka_frag_{}", self.next_created_id);
                            let mut node = DomNode::element("__anka_fragment");
                            node.set_attribute("data-anka-ref", &uid);
                            self.created_nodes.insert(uid.clone(), node);
                            return JsValue::ElementRef(format!("created:{uid}"));
                        }
                        if prop == "title" {
                            return JsValue::Str(
                                self.document_title.clone().unwrap_or_default(),
                            );
                        }
                        if prop == "location" {
                            return build_url_object(&self.page_url, None);
                        }
                        if matches!(
                            prop.as_str(),
                            "addEventListener" | "removeEventListener" | "dispatchEvent"
                        ) && matches!(tokens.get(*pos), Some(Token::LParen))
                        {
                            *pos += 1;
                            let args = self.parse_call_args(tokens, pos, dom, steps);
                            return match prop.as_str() {
                                "addEventListener" => {
                                    let ev_t =
                                        args.first().map_or_else(String::new, JsValue::to_js_string);
                                    if let Some(cb) = args.get(1) {
                                        self.register_dom_listener(dom, "__document", &ev_t, cb.clone());
                                    }
                                    JsValue::Undefined
                                }
                                "removeEventListener" => {
                                    let ev_t =
                                        args.first().map_or_else(String::new, JsValue::to_js_string);
                                    if let Some(cb) = args.get(1) {
                                        self.unregister_dom_listener(dom, "__document", &ev_t, cb);
                                    }
                                    JsValue::Undefined
                                }
                                _ => {
                                    let ev = args.into_iter().next().unwrap_or(JsValue::Undefined);
                                    self.dispatch_dom_event(dom, "__document", ev)
                                }
                            };
                        }
                    }
                    return JsValue::Undefined;
                }

                if name == "RegExp" && matches!(tokens.get(*pos), Some(Token::LParen)) {
                    *pos += 1;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    return build_regex_from_args(&args);
                }
                if name == "performance"
                    && matches!(tokens.get(*pos), Some(Token::Dot))
                    && matches!(tokens.get(*pos + 1), Some(Token::Ident(m)) if m == "now")
                    && matches!(tokens.get(*pos + 2), Some(Token::LParen))
                {
                    *pos += 3;
                    let _ = self.parse_call_args(tokens, pos, dom, steps);
                    return JsValue::Number(self.performance_now_ms());
                }

                // 2.5. `setTimeout`, `setInterval`, `requestAnimationFrame` ve temizleyiciler
                if (name == "setTimeout"
                    || name == "setInterval"
                    || name == "requestAnimationFrame")
                    && matches!(tokens.get(*pos), Some(Token::LParen))
                {
                    let is_interval = name == "setInterval";
                    let is_raf = name == "requestAnimationFrame";
                    *pos += 1;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    let delay_ms = if is_raf {
                        16
                    } else {
                        args.get(1).map_or(0, |v| v.to_number().max(0.0) as u64)
                    };
                    let id = self.schedule_timer_callback(
                        args.first(),
                        delay_ms,
                        is_interval,
                        is_raf,
                    );
                    return JsValue::Number(id as f64);
                }
                if (name == "clearTimeout"
                    || name == "clearInterval"
                    || name == "cancelAnimationFrame")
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
                if name == "queueMicrotask"
                    && matches!(tokens.get(*pos), Some(Token::LParen))
                {
                    *pos += 1;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    let _ = self.schedule_timer_callback(args.first(), 0, false, false);
                    return JsValue::Undefined;
                }

                // 2.6. `Promise.resolve(v)`, `Promise.reject(e)`, `Promise.all/allSettled/race([...])`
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
                        self.resolved_promises
                            .insert(pid, PromiseOutcome::Fulfilled(v));
                        return JsValue::Promise(pid);
                    }
                    if m == "reject" {
                        let reason = args.first().cloned().unwrap_or(JsValue::Undefined);
                        let pid = self.alloc_promise();
                        self.resolved_promises
                            .insert(pid, PromiseOutcome::Rejected(reason));
                        return JsValue::Promise(pid);
                    }
                    let kind_opt = match m.as_str() {
                        "all" => Some(PromiseGroupKind::All),
                        "allSettled" => Some(PromiseGroupKind::AllSettled),
                        "race" => Some(PromiseGroupKind::Race),
                        _ => None,
                    };
                    if let Some(kind) = kind_opt {
                        let items = match args.first() {
                            Some(JsValue::Array(list)) => list.clone(),
                            Some(other) => js_value_to_iterable(other),
                            None => Vec::new(),
                        };
                        return JsValue::Promise(self.create_promise_group(kind, items));
                    }
                    return JsValue::Undefined;
                }

                if name == "fetch" && matches!(tokens.get(*pos), Some(Token::LParen)) {
                    *pos += 1;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    let mut method = "GET".to_string();
                    let mut headers: Vec<(String, String)> = Vec::new();
                    let mut body: Option<String> = None;
                    let mut callback = String::new();
                    let mut signal_id: Option<u64> = None;
                    let url = if let Some(JsValue::Object(req_map)) = args.first()
                        && req_map.contains_key("__request_obj")
                    {
                        if let Some(m) = req_map.get("method") {
                            let ms = m.to_js_string().trim().to_ascii_uppercase();
                            if !ms.is_empty() {
                                method = ms;
                            }
                        }
                        if let Some(hval) = req_map.get("headers") {
                            extract_fetch_headers(hval, &mut headers);
                        }
                        if let Some(bval) = req_map.get("body") {
                            body = extract_fetch_body(bval, &mut headers);
                        }
                        req_map
                            .get("url")
                            .map_or_else(String::new, JsValue::to_js_string)
                    } else {
                        args.first().map_or_else(String::new, JsValue::to_js_string)
                    };
                    match args.get(1) {
                        Some(JsValue::Object(opts)) => {
                            if let Some(m) = opts.get("method") {
                                let ms = m.to_js_string().trim().to_ascii_uppercase();
                                if !ms.is_empty() {
                                    method = ms;
                                }
                            }
                            if let Some(hval) = opts.get("headers") {
                                extract_fetch_headers(hval, &mut headers);
                            }
                            if let Some(bval) = opts.get("body")
                                && !matches!(bval, JsValue::Null | JsValue::Undefined)
                            {
                                body = extract_fetch_body(bval, &mut headers);
                            }
                            if let Some(JsValue::Object(sig_map)) = opts.get("signal")
                                && let Some(JsValue::Number(sid)) = sig_map.get("__abort_signal_id")
                            {
                                signal_id = Some(*sid as u64);
                            }
                        }
                        Some(other) => callback = other.to_js_string(),
                        None => {}
                    }
                    let promise_id = self.alloc_promise();
                    if let Some(sid) = signal_id
                        && self.aborted_signals.contains(&sid)
                    {
                        let err = self
                            .signal_reasons
                            .get(&sid)
                            .cloned()
                            .unwrap_or_else(|| make_abort_error(None));
                        self.reject_promise(promise_id, err, dom);
                        return JsValue::Promise(promise_id);
                    }
                    if !url.trim().is_empty() {
                        self.pending_fetches.push(JsFetchTask {
                            promise_id,
                            url: url.trim().to_string(),
                            method,
                            headers,
                            body,
                            callback: callback.trim().to_string(),
                            signal_id,
                        });
                    } else {
                        self.resolved_promises
                            .insert(promise_id, PromiseOutcome::Fulfilled(JsValue::Undefined));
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
                if name == "window" && matches!(tokens.get(*pos), Some(Token::Dot)) {
                    *pos += 1;
                    if let Some(res) = self.eval_window_member(tokens, pos, dom, steps) {
                        return res;
                    }
                    return JsValue::Undefined;
                }
                if (name == "location"
                    || name == "history"
                    || name == "scrollTo"
                    || name == "crypto")
                    && !self.has_var(&name)
                {
                    *pos -= 1;
                    if let Some(res) = self.eval_window_member(tokens, pos, dom, steps) {
                        return res;
                    }
                    *pos += 1;
                }

                // 3. Kullanıcı tanımlı fonksiyon çağrısı: `artir()` veya `topla(3, 5)`
                if matches!(tokens.get(*pos), Some(Token::LParen)) {
                    *pos += 1;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    return self.call_function_by_name(&name, args, dom, steps);
                }

                // 3.5. Dizi / Set / Map / FormData / Headers / URLSearchParams / URL değişkeni mutasyon metodları
                if matches!(tokens.get(*pos), Some(Token::Dot))
                    && let Some(Token::Ident(method)) = tokens.get(*pos + 1).cloned()
                {
                    if matches!(
                        method.as_str(),
                        "push" | "pop" | "shift" | "unshift" | "reverse" | "splice" | "sort"
                    ) && matches!(tokens.get(*pos + 2), Some(Token::LParen))
                        && matches!(self.get_var(&name), Some(JsValue::Array(_)))
                    {
                        *pos += 3;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        if method == "sort" {
                            let cmp_cb = args
                                .first()
                                .filter(|v| !matches!(v, JsValue::Undefined))
                                .map(JsValue::to_js_string);
                            if let Some(JsValue::Array(mut owned)) = self.get_var(&name) {
                                self.sort_js_array(&mut owned, cmp_cb.as_deref(), dom);
                                self.assign_var(name, JsValue::Array(owned.clone()));
                                return JsValue::Array(owned);
                            }
                            return JsValue::Undefined;
                        }
                        if let Some(res) = self.with_var_mut(&name, |v| {
                            let JsValue::Array(items) = v else {
                                return JsValue::Undefined;
                            };
                            match method.as_str() {
                                "push" => {
                                    items.extend(args);
                                    JsValue::Number(items.len() as f64)
                                }
                                "pop" => items.pop().unwrap_or(JsValue::Undefined),
                                "shift" => {
                                    if items.is_empty() {
                                        JsValue::Undefined
                                    } else {
                                        items.remove(0)
                                    }
                                }
                                "unshift" => {
                                    for (i, a) in args.into_iter().enumerate() {
                                        items.insert(i, a);
                                    }
                                    JsValue::Number(items.len() as f64)
                                }
                                "reverse" => {
                                    items.reverse();
                                    JsValue::Array(items.clone())
                                }
                                "splice" => JsValue::Array(apply_array_splice(items, &args)),
                                _ => JsValue::Undefined,
                            }
                        }) {
                            return res;
                        }
                    }
                    if matches!(
                        method.as_str(),
                        "add" | "set" | "append" | "delete" | "clear"
                    ) && matches!(tokens.get(*pos + 2), Some(Token::LParen))
                        && matches!(self.get_var(&name), Some(JsValue::Object(m)) if is_collection_map(&m))
                    {
                        let mut cur_res = JsValue::Undefined;
                        while matches!(tokens.get(*pos), Some(Token::Dot))
                            && let Some(Token::Ident(m_step)) = tokens.get(*pos + 1).cloned()
                            && matches!(tokens.get(*pos + 2), Some(Token::LParen))
                            && matches!(
                                m_step.as_str(),
                                "add" | "set" | "append" | "delete" | "clear"
                            )
                        {
                            *pos += 3;
                            let args = self.parse_call_args(tokens, pos, dom, steps);
                            if let Some(JsValue::Object(mut map)) = self.get_var(&name) {
                                let (step_val, returns_self) =
                                    self.eval_collection_step(&mut map, &m_step, &args, dom);
                                self.assign_var(name.clone(), JsValue::Object(map));
                                cur_res = step_val;
                                if !returns_self {
                                    return cur_res;
                                }
                            } else {
                                break;
                            }
                        }
                        if matches!(tokens.get(*pos), Some(Token::Dot)) {
                            // Zincir devam ediyorsa (`.size`, `.has(...)`, `.get(...)` gibi) güncel değişken üzerinden postfix devam etsin
                            if let Some(updated_var) = self.get_var(&name) {
                                return updated_var;
                            }
                        }
                        return cur_res;
                    }
                    if method == "searchParams"
                        && matches!(tokens.get(*pos + 2), Some(Token::Dot))
                        && let Some(Token::Ident(sub)) = tokens.get(*pos + 3).cloned()
                        && matches!(sub.as_str(), "set" | "append" | "delete")
                        && matches!(tokens.get(*pos + 4), Some(Token::LParen))
                        && matches!(self.get_var(&name), Some(JsValue::Object(m)) if m.contains_key("__url_href"))
                    {
                        *pos += 5;
                        let args = self.parse_call_args(tokens, pos, dom, steps);
                        if let Some(res) = self.with_var_mut(&name, |v| {
                            let JsValue::Object(url_map) = v else {
                                return JsValue::Undefined;
                            };
                            let search_str = url_map
                                .get("__url_search")
                                .map_or_else(String::new, JsValue::to_js_string);
                            let mut usp_map = build_usp_map_from_query(&search_str);
                            let res = eval_usp_method(&mut usp_map, &sub, &args);
                            url_sync_search(url_map, &usp_map);
                            res
                        }) {
                            return res;
                        }
                    }
                }

                // 4. Değişken veya fonksiyon referansı okuması (`event.preventDefault()`, sınıf metotları, DOM metod/özellikleri)
                if let Some(val) = self.get_var(&name) {
                    if let JsValue::Object(ref map) = val
                        && matches!(tokens.get(*pos), Some(Token::Dot))
                        && let Some(Token::Ident(m)) = tokens.get(*pos + 1).cloned()
                        && matches!(tokens.get(*pos + 2), Some(Token::LParen))
                    {
                        if map.contains_key("__event_obj")
                            || map.contains_key("type")
                            || map.contains_key("__mutation_observer_id")
                            || map.contains_key("__ws_id")
                            || map.contains_key("__sse_id")
                            || map.contains_key("__bc_id")
                            || map.contains_key("__dom_parser")
                            || map.contains_key("__text_encoder")
                            || map.contains_key("__text_decoder")
                            || map.contains_key("__canvas2d_ref")
                            || map.contains_key("__canvas_grad_id")
                        {
                            let saved_pos = *pos;
                            *pos += 2;
                            if let Some(res) = self.eval_special_object_call(
                                map,
                                &m,
                                tokens,
                                pos,
                                dom,
                                steps,
                                Some(&name),
                            ) {
                                return res;
                            }
                            *pos = saved_pos;
                        }
                        if map.contains_key("__abort_ctrl_id") && m == "abort" {
                            let sid = match map.get("__abort_ctrl_id") {
                                Some(JsValue::Number(n)) => *n as u64,
                                _ => 0,
                            };
                            *pos += 3;
                            let args = self.parse_call_args(tokens, pos, dom, steps);
                            self.trigger_abort(sid, args.into_iter().next(), dom);
                            return JsValue::Undefined;
                        }
                        if let Some(cls_val) = map.get("__class") {
                            let cls_name = cls_val.to_js_string();
                            if let Some((owner_cls, func)) =
                                self.resolve_class_method(&cls_name, &m)
                            {
                                *pos += 3;
                                let args = self.parse_call_args(tokens, pos, dom, steps);
                                let (ret, updated_this) = self.call_method_with_this(
                                    &owner_cls,
                                    val,
                                    &func,
                                    args,
                                    dom,
                                    steps,
                                );
                                self.assign_var(name, updated_this);
                                return ret;
                            }
                        }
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

    /// Parantez içindeki virgülle ayrılmış fonksiyon argümanlarını değerlendirir (`(a, ...b, c + 1)`).
    fn parse_call_args(
        &mut self,
        tokens: &[Token],
        pos: &mut usize,
        dom: &mut DomNode,
        steps: &mut usize,
    ) -> Vec<JsValue> {
        let mut args = Vec::new();
        while *pos < tokens.len() && !matches!(tokens[*pos], Token::RParen) {
            if matches!(tokens.get(*pos), Some(Token::DotDotDot)) {
                *pos += 1;
                let spread_val = self.eval_expr(tokens, pos, dom, steps);
                args.extend(js_value_to_iterable(&spread_val));
            } else {
                args.push(self.eval_expr(tokens, pos, dom, steps));
            }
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
                "getContext" => {
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    let kind = args.first().map_or_else(String::new, JsValue::to_js_string);
                    if kind.trim() == "2d" {
                        let (cid, w, h) = self.ensure_canvas_surface(dom, target_id);
                        return Some(canvas2d::build_canvas_context_js(&cid, w, h));
                    }
                    return Some(JsValue::Null);
                }
                "toDataURL" => {
                    *pos += 3;
                    let _ = self.parse_call_args(tokens, pos, dom, steps);
                    let (cid, _, _) = self.ensure_canvas_surface(dom, target_id);
                    let uri = self
                        .canvases
                        .get(&cid)
                        .map_or_else(String::new, canvas2d::CanvasSurface::to_data_url);
                    return Some(JsValue::Str(uri));
                }
                "play" => {
                    *pos += 3;
                    let _ = self.parse_call_args(tokens, pos, dom, steps);
                    self.with_target_node_mut(dom, target_id, |node| {
                        let cur = node
                            .get_attribute("data-anka-media-cur")
                            .and_then(|s| s.parse::<u64>().ok())
                            .unwrap_or(0);
                        let dur = node
                            .get_attribute("data-anka-media-dur")
                            .and_then(|s| s.parse::<u64>().ok())
                            .unwrap_or(0);
                        if dur > 0 && cur >= dur {
                            node.set_attribute("data-anka-media-cur", "0");
                        }
                        node.set_attribute("data-anka-media-playing", "1");
                    });
                    self.has_active_media = true;
                    self.dispatch_dom_event(dom, target_id, JsValue::Str("play".to_string()));
                    let pid = self.alloc_promise();
                    self.settle_promise(pid, PromiseOutcome::Fulfilled(JsValue::Undefined), dom);
                    return Some(JsValue::Promise(pid));
                }
                "pause" => {
                    *pos += 3;
                    let _ = self.parse_call_args(tokens, pos, dom, steps);
                    self.with_target_node_mut(dom, target_id, |node| {
                        node.set_attribute("data-anka-media-playing", "0");
                    });
                    self.has_active_media = Self::has_playing_media(dom);
                    self.dispatch_dom_event(dom, target_id, JsValue::Str("pause".to_string()));
                    return Some(JsValue::Undefined);
                }
                "load" => {
                    *pos += 3;
                    let _ = self.parse_call_args(tokens, pos, dom, steps);
                    self.with_target_node_mut(dom, target_id, |node| {
                        node.set_attribute("data-anka-media-playing", "0");
                        node.set_attribute("data-anka-media-cur", "0");
                    });
                    self.has_active_media = Self::has_playing_media(dom);
                    return Some(JsValue::Undefined);
                }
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
                        let old_val = self
                            .with_target_node_mut(dom, target_id, |node| {
                                let prev = node.get_attribute(&attr).map(str::to_string);
                                node.set_attribute(&attr, &val_s);
                                prev
                            })
                            .flatten();
                        self.record_dom_mutation(
                            dom,
                            target_id,
                            "attributes",
                            Vec::new(),
                            Vec::new(),
                            Some(attr),
                            old_val,
                        );
                    }
                    return Some(JsValue::Undefined);
                }
                "removeAttribute" => {
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    if let Some(attr_val) = args.first() {
                        let attr = attr_val.to_js_string();
                        let old_val = self
                            .with_target_node_mut(dom, target_id, |node| {
                                let prev = node.get_attribute(&attr).map(str::to_string);
                                node.remove_attribute(&attr);
                                prev
                            })
                            .flatten();
                        self.record_dom_mutation(
                            dom,
                            target_id,
                            "attributes",
                            Vec::new(),
                            Vec::new(),
                            Some(attr),
                            old_val,
                        );
                    }
                    return Some(JsValue::Undefined);
                }
                "addEventListener" => {
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    let event_type = args.first().map_or_else(String::new, JsValue::to_js_string);
                    if let Some(listener_val) = args.get(1) {
                        self.register_dom_listener(dom, target_id, &event_type, listener_val.clone());
                        let raw_handler = listener_val.to_js_string();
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
                    }
                    return Some(JsValue::Undefined);
                }
                "removeEventListener" => {
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    let event_type = args.first().map_or_else(String::new, JsValue::to_js_string);
                    if let Some(listener_val) = args.get(1) {
                        self.unregister_dom_listener(dom, target_id, &event_type, listener_val);
                    }
                    return Some(JsValue::Undefined);
                }
                "dispatchEvent" => {
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    let ev = args.into_iter().next().unwrap_or(JsValue::Undefined);
                    return Some(self.dispatch_dom_event(dom, target_id, ev));
                }
                "appendChild" => {
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    if let Some(JsValue::ElementRef(child_ref)) = args.first().cloned() {
                        let mut added_refs = Vec::new();
                        if let Some(mut child_node) = self.take_node_by_ref(dom, &child_ref) {
                            if matches!(&child_node.node_type, NodeType::Element(t) if t == "__anka_fragment")
                            {
                                let mut frag_children = std::mem::take(&mut child_node.children);
                                for fc in &mut frag_children {
                                    if matches!(fc.node_type, NodeType::Element(_)) {
                                        let r = fc.ensure_element_ref(&mut self.next_created_id);
                                        added_refs.push(JsValue::ElementRef(r));
                                    }
                                }
                                if let Some(uid) = child_ref.strip_prefix("created:") {
                                    self.created_nodes.insert(uid.to_string(), child_node);
                                }
                                self.with_target_node_mut(dom, target_id, |parent| {
                                    parent.children.extend(frag_children);
                                });
                            } else {
                                if matches!(child_node.node_type, NodeType::Element(_)) {
                                    let r = child_node.ensure_element_ref(&mut self.next_created_id);
                                    added_refs.push(JsValue::ElementRef(r));
                                }
                                self.with_target_node_mut(dom, target_id, |parent| {
                                    parent.children.push(child_node);
                                });
                            }
                        }
                        self.record_dom_mutation(
                            dom,
                            target_id,
                            "childList",
                            added_refs,
                            Vec::new(),
                            None,
                            None,
                        );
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
                        let mut added_refs = Vec::new();
                        if let Some(mut new_node) = self.take_node_by_ref(dom, &new_ref) {
                            if matches!(&new_node.node_type, NodeType::Element(t) if t == "__anka_fragment")
                            {
                                let mut frag_children = std::mem::take(&mut new_node.children);
                                for fc in &mut frag_children {
                                    if matches!(fc.node_type, NodeType::Element(_)) {
                                        let r = fc.ensure_element_ref(&mut self.next_created_id);
                                        added_refs.push(JsValue::ElementRef(r));
                                    }
                                }
                                if let Some(uid) = new_ref.strip_prefix("created:") {
                                    self.created_nodes.insert(uid.to_string(), new_node);
                                }
                                self.with_target_node_mut(dom, target_id, |parent| {
                                    if let Some(ref ref_id) = ref_opt
                                        && let Some(idx) = parent
                                            .children
                                            .iter()
                                            .position(|c| c.matches_target(ref_id))
                                    {
                                        parent.children.splice(idx..idx, frag_children);
                                    } else {
                                        parent.children.extend(frag_children);
                                    }
                                });
                            } else {
                                if matches!(new_node.node_type, NodeType::Element(_)) {
                                    let r = new_node.ensure_element_ref(&mut self.next_created_id);
                                    added_refs.push(JsValue::ElementRef(r));
                                }
                                self.with_target_node_mut(dom, target_id, |parent| {
                                    if let Some(ref ref_id) = ref_opt
                                        && let Some(idx) = parent
                                            .children
                                            .iter()
                                            .position(|c| c.matches_target(ref_id))
                                    {
                                        parent.children.insert(idx, new_node);
                                    } else {
                                        parent.children.push(new_node);
                                    }
                                });
                            }
                        }
                        self.record_dom_mutation(
                            dom,
                            target_id,
                            "childList",
                            added_refs,
                            Vec::new(),
                            None,
                            None,
                        );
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
                        if has_old && let Some(mut new_node) = self.take_node_by_ref(dom, &new_ref) {
                            let added_r = if matches!(new_node.node_type, NodeType::Element(_)) {
                                vec![JsValue::ElementRef(
                                    new_node.ensure_element_ref(&mut self.next_created_id),
                                )]
                            } else {
                                Vec::new()
                            };
                            self.with_target_node_mut(dom, target_id, |parent| {
                                if let Some(idx) =
                                    parent.children.iter().position(|c| c.matches_target(&old_ref))
                                {
                                    parent.children[idx] = new_node;
                                }
                            });
                            self.record_dom_mutation(
                                dom,
                                target_id,
                                "childList",
                                added_r,
                                vec![JsValue::ElementRef(old_ref.clone())],
                                None,
                                None,
                            );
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
                            let rm_ref = format!("created:{uid}");
                            self.created_nodes.insert(uid, node);
                            self.record_dom_mutation(
                                dom,
                                target_id,
                                "childList",
                                Vec::new(),
                                vec![JsValue::ElementRef(rm_ref.clone())],
                                None,
                                None,
                            );
                            return Some(JsValue::ElementRef(rm_ref));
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
                    let canon_self = self.canonical_node_ref(dom, target_id);
                    let mut next_id = self.next_created_id;
                    let parent_opt = dom.parent_ref(&canon_self, &mut next_id);
                    self.next_created_id = next_id;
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
                    if let Some(parent_ref) = parent_opt {
                        self.record_dom_mutation(
                            dom,
                            &parent_ref,
                            "childList",
                            Vec::new(),
                            vec![JsValue::ElementRef(canon_self)],
                            None,
                            None,
                        );
                    }
                    return Some(JsValue::Undefined);
                }
                "scrollIntoView" => {
                    *pos += 3;
                    let _ = self.parse_call_args(tokens, pos, dom, steps);
                    let id_opt = self
                        .with_target_node_mut(dom, target_id, |node| {
                            node.get_attribute("id")
                                .map(str::to_string)
                                .or_else(|| node.get_attribute("data-anka-ref").map(str::to_string))
                        })
                        .flatten();
                    self.pending_scroll_target = Some(id_opt.unwrap_or_else(|| target_id.to_string()));
                    return Some(JsValue::Undefined);
                }
                "querySelector" | "getElementById" => {
                    let by_id = member == "getElementById";
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    let raw = args.first().map_or_else(String::new, JsValue::to_js_string);
                    let mut next_id = self.next_created_id;
                    let found = self
                        .with_target_node_mut(dom, target_id, |root| {
                            let hit = if by_id {
                                root.find_by_id_mut(&raw)
                            } else {
                                root.find_by_selector_mut(&raw)
                            };
                            hit.map(|n| n.ensure_element_ref(&mut next_id))
                        })
                        .flatten();
                    self.next_created_id = next_id;
                    return Some(found.map_or(JsValue::Null, JsValue::ElementRef));
                }
                "querySelectorAll" | "getElementsByTagName" => {
                    let by_tag = member == "getElementsByTagName";
                    *pos += 3;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    let raw = args.first().map_or_else(String::new, JsValue::to_js_string);
                    let mut next_id = self.next_created_id;
                    let refs = self
                        .with_target_node_mut(dom, target_id, |root| {
                            let mut out = Vec::new();
                            if by_tag {
                                collect_tag_descendant_refs(root, &raw, &mut next_id, &mut out);
                            } else {
                                root.collect_selector_refs(&raw, &mut next_id, &mut out);
                            }
                            out
                        })
                        .unwrap_or_default();
                    self.next_created_id = next_id;
                    return Some(JsValue::Array(
                        refs.into_iter().map(JsValue::ElementRef).collect(),
                    ));
                }
                _ => return None,
            }
        }

        if member == "classList" {
            *pos += 2;
            return Some(self.eval_classlist_access(dom, target_id, tokens, pos, steps));
        }

        if member == "dataset" {
            if matches!(tokens.get(*pos + 2), Some(Token::Dot))
                && !matches!(tokens.get(*pos + 4), Some(Token::Eq))
                && let Some(prop) = token_prop_name(tokens.get(*pos + 3))
            {
                *pos += 4;
                let attr = dataset_key_to_attr(&prop);
                let val = self
                    .with_target_node_mut(dom, target_id, |node| {
                        node.get_attribute(&attr).map(str::to_string)
                    })
                    .flatten();
                return Some(val.map_or(JsValue::Undefined, JsValue::Str));
            }
            *pos += 2;
            return Some(self.build_element_dataset_object(dom, target_id));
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

        let prev_class = self
            .with_target_node_mut(dom, target_id, |node| {
                node.get_attribute("class").map(str::to_string)
            })
            .flatten();
        let res = self.with_target_node_mut(dom, target_id, |node| {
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
        });
        if matches!(member.as_str(), "add" | "remove" | "toggle") {
            self.record_dom_mutation(
                dom,
                target_id,
                "attributes",
                Vec::new(),
                Vec::new(),
                Some("class".to_string()),
                prev_class,
            );
        }
        res.unwrap_or(JsValue::Undefined)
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
        prelude: Vec<Token>,
        tokens: &[Token],
        pos: &mut usize,
        is_async: bool,
    ) -> JsValue {
        let mut body = prelude;
        if matches!(tokens.get(*pos), Some(Token::LBrace)) {
            body.extend(extract_brace_block(tokens, pos));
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
            body.push(Token::Return);
            body.extend(expr_toks);
        }
        let anon_name = format!("__anka_cb_{}", self.functions.len());
        self.functions.insert(
            anon_name.clone(),
            JsFunction {
                params,
                body,
                is_async,
                captured_env: self.active_closure.clone(),
            },
        );
        JsValue::Str(format!("{anon_name}()"))
    }

    fn bind_pattern(
        &mut self,
        pat: &BindingPattern,
        val: JsValue,
        dom: &mut DomNode,
        steps: &mut usize,
    ) {
        match pat {
            BindingPattern::Ident(name) => {
                self.declare_var(name.clone(), val);
            }
            BindingPattern::Array(elems, rest_opt) => {
                let items = js_value_to_iterable(&val);
                for (idx, elem) in elems.iter().enumerate() {
                    let mut v = items.get(idx).cloned().unwrap_or(JsValue::Undefined);
                    if matches!(v, JsValue::Undefined)
                        && let Some(def_toks) = elem.default_tokens.as_ref()
                    {
                        let mut dpos = 0;
                        v = self.eval_expr(def_toks, &mut dpos, dom, steps);
                    }
                    if let Some(sub_pat) = elem.pattern.as_ref() {
                        self.bind_pattern(sub_pat, v, dom, steps);
                    }
                }
                if let Some(rest_name) = rest_opt {
                    let tail = if elems.len() < items.len() {
                        items[elems.len()..].to_vec()
                    } else {
                        Vec::new()
                    };
                    self.declare_var(rest_name.clone(), JsValue::Array(tail));
                }
            }
            BindingPattern::Object(entries, rest_opt) => {
                let mut used = Vec::with_capacity(entries.len());
                for field in entries {
                    used.push(field.key.as_str());
                    let mut v = extract_object_like_prop(&val, &field.key);
                    if matches!(v, JsValue::Undefined)
                        && let Some(def_toks) = field.default_tokens.as_ref()
                    {
                        let mut dpos = 0;
                        v = self.eval_expr(def_toks, &mut dpos, dom, steps);
                    }
                    self.bind_pattern(&field.pattern, v, dom, steps);
                }
                if let Some(rest_name) = rest_opt {
                    let mut rest_map = BTreeMap::new();
                    if let JsValue::Object(map) = val {
                        for (k, v) in map {
                            if !is_internal_obj_key(&k) && !used.contains(&k.as_str()) {
                                rest_map.insert(k, v);
                            }
                        }
                    }
                    self.declare_var(rest_name.clone(), JsValue::Object(rest_map));
                }
            }
        }
    }

    fn build_element_dataset_object(&mut self, dom: &mut DomNode, target_id: &str) -> JsValue {
        let mut map = BTreeMap::new();
        map.insert(
            "__dataset_target".to_string(),
            JsValue::ElementRef(target_id.to_string()),
        );
        self.with_target_node_mut(dom, target_id, |node| {
            for (k, v) in &node.attributes {
                if let Some(ds_key) = attr_to_dataset_key(k) {
                    map.insert(ds_key, JsValue::Str(v.clone()));
                }
            }
        });
        JsValue::Object(map)
    }

    fn build_form_data_object(&mut self, init: Option<&JsValue>, dom: &mut DomNode) -> JsValue {
        let mut pairs = Vec::new();
        if let Some(JsValue::ElementRef(tid)) = init {
            self.with_target_node_mut(dom, tid, |node| {
                collect_form_element_entries(node, &mut pairs);
            });
        } else if let Some(src) = init {
            for entry in js_value_to_iterable(src) {
                if let JsValue::Array(kv) = entry
                    && !kv.is_empty()
                {
                    pairs.push(JsValue::Array(vec![
                        JsValue::Str(kv[0].to_js_string()),
                        JsValue::Str(kv.get(1).map_or_else(String::new, JsValue::to_js_string)),
                    ]));
                }
            }
        }
        let mut map = BTreeMap::new();
        map.insert("__form_entries".to_string(), JsValue::Array(pairs));
        JsValue::Object(map)
    }

    fn apply_location_update(&mut self, field: &str, raw_val: &str) {
        if field == "hash" {
            let trimmed = raw_val.trim();
            let normalized = if trimmed.is_empty() || trimmed == "#" {
                String::new()
            } else if trimmed.starts_with('#') {
                trimmed.to_string()
            } else {
                format!("#{trimmed}")
            };
            let base = self
                .page_url
                .split('#')
                .next()
                .unwrap_or(self.page_url.as_str());
            let new_url = format!("{base}{normalized}");
            self.page_url = new_url.clone();
            self.pending_history_url = Some(new_url);
            let frag = normalized.strip_prefix('#').unwrap_or("").to_string();
            if !frag.is_empty() {
                self.pending_scroll_target = Some(frag);
            }
        } else if field == "href" {
            let resolved = resolve_url_raw_string(
                raw_val,
                (!self.page_url.is_empty()).then_some(self.page_url.as_str()),
            );
            self.page_url = resolved.clone();
            self.pending_history_url = Some(resolved);
        }
    }

    fn try_exec_location_assignment(
        &mut self,
        tokens: &[Token],
        pos: &mut usize,
        dom: &mut DomNode,
        steps: &mut usize,
    ) -> Option<JsValue> {
        let (field, adv) = if matches!(tokens.get(*pos), Some(Token::Ident(a)) if a == "location")
            && !self.has_var("location")
            && matches!(tokens.get(*pos + 1), Some(Token::Dot))
            && let Some(Token::Ident(f)) = tokens.get(*pos + 2)
            && (f == "hash" || f == "href")
            && matches!(tokens.get(*pos + 3), Some(Token::Eq))
        {
            (f.clone(), 4usize)
        } else if matches!(tokens.get(*pos), Some(Token::Ident(w)) if w == "window" || w == "document")
            && matches!(tokens.get(*pos + 1), Some(Token::Dot))
            && matches!(tokens.get(*pos + 2), Some(Token::Ident(l)) if l == "location")
            && matches!(tokens.get(*pos + 3), Some(Token::Dot))
            && let Some(Token::Ident(f)) = tokens.get(*pos + 4)
            && (f == "hash" || f == "href")
            && matches!(tokens.get(*pos + 5), Some(Token::Eq))
        {
            (f.clone(), 6usize)
        } else {
            return None;
        };
        *pos += adv;
        let val = self.eval_expr(tokens, pos, dom, steps);
        self.apply_location_update(&field, &val.to_js_string());
        Some(val)
    }

    fn eval_window_member(
        &mut self,
        tokens: &[Token],
        pos: &mut usize,
        dom: &mut DomNode,
        steps: &mut usize,
    ) -> Option<JsValue> {
        let Some(Token::Ident(member)) = tokens.get(*pos).cloned() else {
            return None;
        };
        match member.as_str() {
            "localStorage" | "sessionStorage" if matches!(tokens.get(*pos + 1), Some(Token::Dot)) => {
                *pos += 2;
                Some(self.eval_storage_access(
                    member == "localStorage",
                    tokens,
                    pos,
                    dom,
                    steps,
                ))
            }
            "location" => {
                *pos += 1;
                Some(build_url_object(&self.page_url, None))
            }
            "history" => {
                if matches!(tokens.get(*pos + 1), Some(Token::Dot))
                    && let Some(Token::Ident(h_method)) = tokens.get(*pos + 2).cloned()
                    && matches!(tokens.get(*pos + 3), Some(Token::LParen))
                {
                    *pos += 4;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    if (h_method == "pushState" || h_method == "replaceState")
                        && let Some(raw_url) = args
                            .get(2)
                            .filter(|v| !matches!(v, JsValue::Null | JsValue::Undefined))
                            .map(JsValue::to_js_string)
                    {
                        let base_opt =
                            (!self.page_url.is_empty()).then_some(self.page_url.as_str());
                        let resolved = resolve_url_raw_string(&raw_url, base_opt);
                        self.page_url = resolved.clone();
                        self.pending_history_url = Some(resolved);
                    }
                    return Some(JsValue::Undefined);
                }
                *pos += 1;
                Some(JsValue::Object(BTreeMap::new()))
            }
            "scrollTo" if matches!(tokens.get(*pos + 1), Some(Token::LParen)) => {
                *pos += 2;
                let args = self.parse_call_args(tokens, pos, dom, steps);
                let y = match args.first() {
                    Some(JsValue::Object(opts)) => {
                        opts.get("top").map_or(0.0, JsValue::to_number)
                    }
                    _ => args.get(1).map_or(0.0, JsValue::to_number),
                };
                self.pending_scroll_y = Some(y.max(0.0) as i32);
                Some(JsValue::Undefined)
            }
            "performance"
                if matches!(tokens.get(*pos + 1), Some(Token::Dot))
                    && matches!(tokens.get(*pos + 2), Some(Token::Ident(m)) if m == "now")
                    && matches!(tokens.get(*pos + 3), Some(Token::LParen)) =>
            {
                *pos += 4;
                let _ = self.parse_call_args(tokens, pos, dom, steps);
                Some(JsValue::Number(self.performance_now_ms()))
            }
            "requestAnimationFrame" if matches!(tokens.get(*pos + 1), Some(Token::LParen)) => {
                *pos += 2;
                let args = self.parse_call_args(tokens, pos, dom, steps);
                let id = self.schedule_timer_callback(args.first(), 16, false, true);
                Some(JsValue::Number(id as f64))
            }
            "cancelAnimationFrame" if matches!(tokens.get(*pos + 1), Some(Token::LParen)) => {
                *pos += 2;
                let args = self.parse_call_args(tokens, pos, dom, steps);
                let id = args.first().map_or(0, |v| v.to_number().max(0.0) as u64);
                if id > 0 {
                    self.pending_timers.retain(|t| t.id != id);
                }
                Some(JsValue::Undefined)
            }
            "crypto"
                if matches!(tokens.get(*pos + 1), Some(Token::Dot))
                    && let Some(Token::Ident(m)) = tokens.get(*pos + 2).cloned()
                    && matches!(tokens.get(*pos + 3), Some(Token::LParen)) =>
            {
                if m == "randomUUID" {
                    *pos += 4;
                    let _ = self.parse_call_args(tokens, pos, dom, steps);
                    return Some(JsValue::Str(generate_uuid_v4()));
                }
                if m == "getRandomValues" {
                    let var_name = if let (Some(Token::Ident(vn)), Some(Token::RParen)) =
                        (tokens.get(*pos + 4), tokens.get(*pos + 5))
                    {
                        Some(vn.clone())
                    } else {
                        None
                    };
                    *pos += 4;
                    let args = self.parse_call_args(tokens, pos, dom, steps);
                    let len = match args.first() {
                        Some(JsValue::Array(items)) => items.len().min(65536),
                        Some(JsValue::Number(n)) => (n.max(0.0) as usize).min(65536),
                        _ => 0,
                    };
                    let mut bytes = vec![0u8; len];
                    fill_crypto_random_bytes(&mut bytes);
                    let out = JsValue::Array(
                        bytes
                            .into_iter()
                            .map(|b| JsValue::Number(f64::from(b)))
                            .collect(),
                    );
                    if let Some(vn) = var_name {
                        self.assign_var(vn, out.clone());
                    }
                    return Some(out);
                }
                None
            }
            _ => None,
        }
    }

    fn eval_collection_call(
        &mut self,
        map: &mut BTreeMap<String, JsValue>,
        prop: &str,
        args: &[JsValue],
        dom: &mut DomNode,
    ) -> JsValue {
        self.eval_collection_step(map, prop, args, dom).0
    }

    fn eval_collection_step(
        &mut self,
        map: &mut BTreeMap<String, JsValue>,
        prop: &str,
        args: &[JsValue],
        dom: &mut DomNode,
    ) -> (JsValue, bool) {
        if prop == "forEach" {
            let cb_code = args.first().map_or_else(String::new, JsValue::to_js_string);
            if cb_code.trim().is_empty() {
                return (JsValue::Undefined, false);
            }
            if let Some(JsValue::Array(items)) = map.get("__set_items").cloned() {
                for item in items {
                    self.invoke_callback(&cb_code, vec![item.clone(), item], dom);
                }
            } else {
                let dummy = JsValue::Object(map.clone());
                for pair in js_value_to_iterable(&dummy) {
                    if let JsValue::Array(kv) = pair
                        && kv.len() >= 2
                    {
                        self.invoke_callback(&cb_code, vec![kv[1].clone(), kv[0].clone()], dom);
                    }
                }
            }
            return (JsValue::Undefined, false);
        }

        if let Some(JsValue::Array(items)) = map.get_mut("__set_items") {
            match prop {
                "add" => {
                    let val = args.first().cloned().unwrap_or(JsValue::Undefined);
                    if !items.iter().any(|existing| js_values_equal(existing, &val)) {
                        items.push(val);
                    }
                    return (JsValue::Object(map.clone()), true);
                }
                "has" => {
                    let needle = args.first().cloned().unwrap_or(JsValue::Undefined);
                    return (
                        JsValue::Bool(items.iter().any(|x| js_values_equal(x, &needle))),
                        false,
                    );
                }
                "delete" => {
                    let needle = args.first().cloned().unwrap_or(JsValue::Undefined);
                    let before = items.len();
                    items.retain(|x| !js_values_equal(x, &needle));
                    return (JsValue::Bool(items.len() != before), false);
                }
                "clear" => {
                    items.clear();
                    return (JsValue::Undefined, false);
                }
                "keys" | "values" => return (JsValue::Array(items.clone()), false),
                "entries" => {
                    return (
                        JsValue::Array(
                            items
                                .iter()
                                .map(|v| JsValue::Array(vec![v.clone(), v.clone()]))
                                .collect(),
                        ),
                        false,
                    );
                }
                _ => return (JsValue::Undefined, false),
            }
        }

        if let Some(JsValue::Array(entries)) = map.get_mut("__map_entries") {
            match prop {
                "set" => {
                    let key = args.first().cloned().unwrap_or(JsValue::Undefined);
                    let val = args.get(1).cloned().unwrap_or(JsValue::Undefined);
                    let mut updated = false;
                    for pair in entries.iter_mut() {
                        if let JsValue::Array(kv) = pair
                            && kv.first().is_some_and(|k| js_values_equal(k, &key))
                        {
                            *kv = vec![key.clone(), val.clone()];
                            updated = true;
                            break;
                        }
                    }
                    if !updated {
                        entries.push(JsValue::Array(vec![key, val]));
                    }
                    return (JsValue::Object(map.clone()), true);
                }
                "get" => {
                    let needle = args.first().cloned().unwrap_or(JsValue::Undefined);
                    for pair in entries.iter() {
                        if let JsValue::Array(kv) = pair
                            && kv.first().is_some_and(|k| js_values_equal(k, &needle))
                        {
                            return (kv.get(1).cloned().unwrap_or(JsValue::Undefined), false);
                        }
                    }
                    return (JsValue::Undefined, false);
                }
                "has" => {
                    let needle = args.first().cloned().unwrap_or(JsValue::Undefined);
                    let found = entries.iter().any(|p| {
                        matches!(p, JsValue::Array(kv) if kv.first().is_some_and(|k| js_values_equal(k, &needle)))
                    });
                    return (JsValue::Bool(found), false);
                }
                "delete" => {
                    let needle = args.first().cloned().unwrap_or(JsValue::Undefined);
                    let before = entries.len();
                    entries.retain(|p| {
                        !matches!(p, JsValue::Array(kv) if kv.first().is_some_and(|k| js_values_equal(k, &needle)))
                    });
                    return (JsValue::Bool(entries.len() != before), false);
                }
                "clear" => {
                    entries.clear();
                    return (JsValue::Undefined, false);
                }
                "keys" => {
                    return (
                        JsValue::Array(
                            entries
                                .iter()
                                .filter_map(|p| {
                                    let JsValue::Array(kv) = p else {
                                        return None;
                                    };
                                    kv.first().cloned()
                                })
                                .collect(),
                        ),
                        false,
                    );
                }
                "values" => {
                    return (
                        JsValue::Array(
                            entries
                                .iter()
                                .filter_map(|p| {
                                    let JsValue::Array(kv) = p else {
                                        return None;
                                    };
                                    Some(kv.get(1).cloned().unwrap_or(JsValue::Undefined))
                                })
                                .collect(),
                        ),
                        false,
                    );
                }
                "entries" => return (JsValue::Array(entries.clone()), false),
                _ => return (JsValue::Undefined, false),
            }
        }

        if map.contains_key("__usp_pairs") {
            return (eval_usp_method(map, prop, args), false);
        }
        if let Some(JsValue::Array(pairs)) = map.get_mut("__form_entries") {
            return (eval_kv_pairs_method(pairs, prop, args, false, false), false);
        }
        if let Some(JsValue::Array(pairs)) = map.get_mut("__headers_entries") {
            return (eval_kv_pairs_method(pairs, prop, args, true, true), false);
        }
        (JsValue::Undefined, false)
    }

    fn schedule_timer_callback(
        &mut self,
        cb_val: Option<&JsValue>,
        delay_ms: u64,
        is_interval: bool,
        pass_timestamp: bool,
    ) -> u64 {
        self.next_timer_id += 1;
        let id = self.next_timer_id;
        if let Some(cb) = cb_val {
            let raw_cb = cb.to_js_string();
            let h = raw_cb.trim();
            if !h.is_empty() {
                let code = if h.contains('(') || h.contains(';') {
                    h.to_string()
                } else {
                    format!("{h}()")
                };
                self.pending_timers.push(JsTimer {
                    id,
                    delay_ms: if is_interval { delay_ms.max(16) } else { delay_ms },
                    code,
                    repeat_ms: is_interval.then(|| delay_ms.max(16)),
                    pass_timestamp,
                });
            }
        }
        id
    }

    fn create_promise_group(&mut self, kind: PromiseGroupKind, items: Vec<JsValue>) -> u64 {
        let group_pid = self.alloc_promise();
        if items.is_empty() {
            if kind != PromiseGroupKind::Race {
                self.resolved_promises
                    .insert(group_pid, PromiseOutcome::Fulfilled(JsValue::Array(Vec::new())));
            }
            return group_pid;
        }
        let mut slots = vec![None; items.len()];
        let mut member_ids = vec![None; items.len()];
        let mut first_rejected: Option<JsValue> = None;

        for (i, item) in items.into_iter().enumerate() {
            if let JsValue::Promise(cpid) = item {
                match self.resolved_promises.get(&cpid).cloned() {
                    Some(outcome) => match kind {
                        PromiseGroupKind::Race => {
                            self.resolved_promises.insert(group_pid, outcome);
                            return group_pid;
                        }
                        PromiseGroupKind::All => match outcome {
                            PromiseOutcome::Fulfilled(val) => slots[i] = Some(val),
                            PromiseOutcome::Rejected(err) => {
                                if first_rejected.is_none() {
                                    first_rejected = Some(err);
                                }
                            }
                        },
                        PromiseGroupKind::AllSettled => {
                            slots[i] = Some(make_settled_outcome_obj(&outcome));
                        }
                    },
                    None => member_ids[i] = Some(cpid),
                }
            } else {
                let outcome = PromiseOutcome::Fulfilled(item);
                match kind {
                    PromiseGroupKind::Race => {
                        self.resolved_promises.insert(group_pid, outcome);
                        return group_pid;
                    }
                    PromiseGroupKind::All => {
                        if let PromiseOutcome::Fulfilled(v) = outcome {
                            slots[i] = Some(v);
                        }
                    }
                    PromiseGroupKind::AllSettled => {
                        slots[i] = Some(make_settled_outcome_obj(&outcome));
                    }
                }
            }
        }

        if kind == PromiseGroupKind::All
            && let Some(err) = first_rejected
        {
            self.resolved_promises
                .insert(group_pid, PromiseOutcome::Rejected(err));
        } else if kind != PromiseGroupKind::Race && slots.iter().all(Option::is_some) {
            let collected = slots.into_iter().flatten().collect();
            self.resolved_promises
                .insert(group_pid, PromiseOutcome::Fulfilled(JsValue::Array(collected)));
        } else {
            self.promise_all_waiters.push(JsPromiseAllWaiter {
                kind,
                target_promise_id: group_pid,
                slots,
                member_ids,
            });
        }
        group_pid
    }

    fn compare_js_sort_items(
        &mut self,
        a: &JsValue,
        b: &JsValue,
        cmp_cb: Option<&str>,
        dom: &mut DomNode,
    ) -> std::cmp::Ordering {
        if matches!(a, JsValue::Undefined) && matches!(b, JsValue::Undefined) {
            return std::cmp::Ordering::Equal;
        }
        if matches!(a, JsValue::Undefined) {
            return std::cmp::Ordering::Greater;
        }
        if matches!(b, JsValue::Undefined) {
            return std::cmp::Ordering::Less;
        }
        if let Some(cb) = cmp_cb
            && !cb.trim().is_empty()
        {
            let res = self.invoke_callback(cb, vec![a.clone(), b.clone()], dom).to_number();
            if res < 0.0 {
                return std::cmp::Ordering::Less;
            }
            if res > 0.0 {
                return std::cmp::Ordering::Greater;
            }
            return std::cmp::Ordering::Equal;
        }
        a.to_js_string().cmp(&b.to_js_string())
    }

    fn sort_js_array(&mut self, items: &mut [JsValue], cmp_cb: Option<&str>, dom: &mut DomNode) {
        if items.len() <= 1 {
            return;
        }
        let mid = items.len() / 2;
        self.sort_js_array(&mut items[..mid], cmp_cb, dom);
        self.sort_js_array(&mut items[mid..], cmp_cb, dom);
        let left = items[..mid].to_vec();
        let right = items[mid..].to_vec();
        let mut merged = Vec::with_capacity(items.len());
        let (mut li, mut ri) = (0usize, 0usize);
        while li < left.len() && ri < right.len() {
            if self.compare_js_sort_items(&left[li], &right[ri], cmp_cb, dom)
                != std::cmp::Ordering::Greater
            {
                merged.push(left[li].clone());
                li += 1;
            } else {
                merged.push(right[ri].clone());
                ri += 1;
            }
        }
        merged.extend(left[li..].iter().cloned());
        merged.extend(right[ri..].iter().cloned());
        items.clone_from_slice(&merged);
    }
}

fn try_parse_arrow_params_after_lparen(
    tokens: &[Token],
    lparen_pos: usize,
) -> Option<(Vec<String>, Vec<Token>, usize)> {
    let mut scan = lparen_pos;
    let _ = extract_paren_block(tokens, &mut scan);
    if !matches!(tokens.get(scan), Some(Token::Arrow)) {
        return None;
    }
    let mut parse_pos = lparen_pos;
    let (params, prelude) = parse_fn_params_with_prelude(tokens, &mut parse_pos);
    Some((params, prelude, scan + 1))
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

/// RIFF/WAVE ses verisinden toplam süreyi milisaniye cinsinden saf Rust ile ayrıştırır.
pub fn parse_wav_duration_ms(bytes: &[u8]) -> Option<u32> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut byte_rate: Option<u32> = None;
    let mut data_size: Option<u64> = None;
    let mut pos = 12usize;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let sz = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().ok()?) as usize;
        let payload_start = pos + 8;
        let payload_end = payload_start.saturating_add(sz).min(bytes.len());
        if id == b"fmt " && payload_end >= payload_start + 12 {
            byte_rate = u32::from_le_bytes(
                bytes[payload_start + 8..payload_start + 12]
                    .try_into()
                    .ok()?,
            )
            .into();
        } else if id == b"data" {
            data_size = Some(sz as u64);
        }
        let step = sz.saturating_add(sz & 1);
        pos = payload_start.saturating_add(step);
    }
    let br = byte_rate.filter(|&v| v > 0)?;
    let ds = data_size?;
    let ms = ds.saturating_mul(1000) / u64::from(br);
    Some(ms.min(u64::from(u32::MAX)) as u32)
}

fn resolve_node_media_or_src(node: &DomNode) -> String {
    if let Some(src) = node.get_attribute("src").filter(|v| !v.trim().is_empty()) {
        return src.trim().to_string();
    }
    for ch in &node.children {
        if let NodeType::Element(ct) = &ch.node_type
            && ct.eq_ignore_ascii_case("source")
            && let Some(src) = ch.get_attribute("src").filter(|v| !v.trim().is_empty())
        {
            return src.trim().to_string();
        }
    }
    String::new()
}

fn advance_playing_media_tree(
    dom: &mut DomNode,
    elapsed_ms: u64,
    next_created_id: &mut usize,
) -> (bool, bool, Vec<(String, &'static str)>) {
    fn walk(
        n: &mut DomNode,
        elapsed_ms: u64,
        next_created_id: &mut usize,
        changed: &mut bool,
        still_playing: &mut bool,
        evs: &mut Vec<(String, &'static str)>,
    ) {
        if let NodeType::Element(tag) = &n.node_type
            && (tag.eq_ignore_ascii_case("audio") || tag.eq_ignore_ascii_case("video"))
            && n.get_attribute("data-anka-media-playing") == Some("1")
        {
            let cur = n
                .get_attribute("data-anka-media-cur")
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            let dur = n
                .get_attribute("data-anka-media-dur")
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            let next_cur = cur.saturating_add(elapsed_ms.max(1));
            *changed = true;
            let did = if let Some(id) = n.get_attribute("id").filter(|v| !v.trim().is_empty()) {
                id.to_string()
            } else if let Some(r) = n.get_attribute("data-anka-ref") {
                format!("created:{r}")
            } else {
                *next_created_id += 1;
                let fresh = format!("media_{}", *next_created_id);
                n.set_attribute("data-anka-ref", &fresh);
                format!("created:{fresh}")
            };
            if dur > 0 && next_cur >= dur {
                if n.get_attribute("loop").is_some() {
                    n.set_attribute("data-anka-media-cur", &(next_cur % dur).to_string());
                    *still_playing = true;
                    evs.push((did, "timeupdate"));
                } else {
                    n.set_attribute("data-anka-media-cur", &dur.to_string());
                    n.set_attribute("data-anka-media-playing", "0");
                    evs.push((did.clone(), "timeupdate"));
                    evs.push((did, "ended"));
                }
            } else {
                n.set_attribute("data-anka-media-cur", &next_cur.to_string());
                *still_playing = true;
                evs.push((did, "timeupdate"));
            }
        }
        for ch in &mut n.children {
            walk(ch, elapsed_ms, next_created_id, changed, still_playing, evs);
        }
    }
    let mut changed = false;
    let mut still_playing = false;
    let mut evs = Vec::new();
    walk(
        dom,
        elapsed_ms,
        next_created_id,
        &mut changed,
        &mut still_playing,
        &mut evs,
    );
    (changed, still_playing, evs)
}

fn find_tag_descendant_mut<'a>(node: &'a mut DomNode, want_tag: &str) -> Option<&'a mut DomNode> {
    if let NodeType::Element(tag) = &node.node_type
        && tag.eq_ignore_ascii_case(want_tag)
    {
        return Some(node);
    }
    for ch in &mut node.children {
        if let Some(found) = find_tag_descendant_mut(ch, want_tag) {
            return Some(found);
        }
    }
    None
}

fn collect_tag_descendant_refs(
    node: &mut DomNode,
    want_tag: &str,
    counter: &mut usize,
    out: &mut Vec<String>,
) {
    let any = want_tag.trim() == "*";
    for ch in &mut node.children {
        if let NodeType::Element(tag) = &ch.node_type {
            if any || tag.eq_ignore_ascii_case(want_tag) {
                out.push(ch.ensure_element_ref(counter));
            }
            collect_tag_descendant_refs(ch, want_tag, counter, out);
        }
    }
}

fn url_origin_str(raw: &str) -> String {
    if let Some((scheme, rest)) = raw.split_once("://") {
        let host_port = rest.split('/').next().unwrap_or("");
        if !host_port.is_empty() {
            return format!("{scheme}://{host_port}");
        }
    }
    String::new()
}

fn fill_crypto_random_bytes(out: &mut [u8]) {
    use std::io::Read;
    use std::sync::atomic::{AtomicU64, Ordering};
    if out.is_empty() {
        return;
    }
    if let Ok(mut f) = std::fs::File::open("/dev/urandom")
        && f.read_exact(out).is_ok()
    {
        return;
    }
    static ENTROPY_SEQ: AtomicU64 = AtomicU64::new(0x9e37_79b9_7f4a_7c15);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_nanos() as u64);
    let mut state = nanos ^ ENTROPY_SEQ.fetch_add(1, Ordering::Relaxed).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    for chunk in out.chunks_mut(8) {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        let bytes = z.to_le_bytes();
        for (dst, src) in chunk.iter_mut().zip(bytes.iter()) {
            *dst = *src;
        }
    }
}

fn generate_uuid_v4() -> String {
    let mut b = [0u8; 16];
    fill_crypto_random_bytes(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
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
            Token::OrOr | Token::Nullish if paren == 0 && bracket == 0 && brace == 0 => break,
            Token::AndAnd if stop_at_and && paren == 0 && bracket == 0 && brace == 0 => break,
            Token::Question | Token::Semicolon | Token::Comma | Token::Colon
                if paren == 0 && bracket == 0 && brace == 0 =>
            {
                break;
            }
            _ => {}
        }
        *pos += 1;
    }
}

fn skip_ternary_branch(tokens: &[Token], pos: &mut usize, stop_at_colon: bool) {
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut nested_q = 0usize;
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
            Token::Question if paren == 0 && bracket == 0 && brace == 0 && stop_at_colon => {
                nested_q += 1;
            }
            Token::Colon if paren == 0 && bracket == 0 && brace == 0 && stop_at_colon => {
                if nested_q == 0 {
                    break;
                }
                nested_q -= 1;
            }
            Token::Semicolon | Token::Comma if paren == 0 && bracket == 0 && brace == 0 => break,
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
            if let Some(JsValue::Number(ms)) = map.get("__date_ms") {
                return format!("\"{}\"", escape_json_str(&format_iso_date_utc(*ms)));
            }
            if let Some(JsValue::Str(href)) = map.get("__url_href") {
                return format!("\"{}\"", escape_json_str(href));
            }
            let parts: Vec<String> = map
                .iter()
                .filter(|(k, v)| !is_internal_obj_key(k) && !matches!(v, JsValue::Undefined))
                .map(|(k, v)| format!("\"{}\":{}", escape_json_str(k), stringify_js_value(v)))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
    }
}

fn build_event_object(event_type: &str, opts: Option<&JsValue>, is_custom: bool) -> JsValue {
    let mut map = BTreeMap::new();
    map.insert("__event_obj".to_string(), JsValue::Bool(true));
    map.insert("type".to_string(), JsValue::Str(event_type.to_string()));
    let (bubbles, cancelable, detail) = match opts {
        Some(JsValue::Object(m)) => (
            m.get("bubbles").is_some_and(JsValue::is_truthy),
            m.get("cancelable").is_some_and(JsValue::is_truthy),
            m.get("detail").cloned().unwrap_or(JsValue::Null),
        ),
        _ => (false, false, JsValue::Null),
    };
    map.insert("bubbles".to_string(), JsValue::Bool(bubbles));
    map.insert("cancelable".to_string(), JsValue::Bool(cancelable));
    map.insert("defaultPrevented".to_string(), JsValue::Bool(false));
    map.insert("target".to_string(), JsValue::Null);
    map.insert("currentTarget".to_string(), JsValue::Null);
    map.insert("__stopped".to_string(), JsValue::Bool(false));
    if is_custom {
        map.insert("detail".to_string(), detail);
    }
    JsValue::Object(map)
}

fn make_abort_error(reason: Option<JsValue>) -> JsValue {
    if let Some(r) = reason
        && !matches!(r, JsValue::Undefined | JsValue::Null)
    {
        return wrap_error_object(r);
    }
    let mut err_map = BTreeMap::new();
    err_map.insert("name".to_string(), JsValue::Str("AbortError".to_string()));
    err_map.insert(
        "message".to_string(),
        JsValue::Str("AbortError: The operation was aborted".to_string()),
    );
    JsValue::Object(err_map)
}

fn is_internal_obj_key(k: &str) -> bool {
    matches!(
        k,
        "__date_ms"
            | "__regex_pattern"
            | "__regex_flags"
            | "__usp_pairs"
            | "__set_items"
            | "__map_entries"
            | "__form_entries"
            | "__headers_entries"
            | "__request_obj"
            | "__dataset_target"
            | "__class"
            | "__abort_ctrl_id"
            | "__abort_signal_id"
            | "__super_class"
            | "__event_obj"
            | "__stopped"
            | "__mutation_observer_id"
    ) || k.starts_with("__url_")
}

fn token_prop_name(tok: Option<&Token>) -> Option<String> {
    match tok {
        Some(Token::Ident(s)) => Some(s.clone()),
        Some(Token::Catch) => Some("catch".to_string()),
        Some(Token::Finally) => Some("finally".to_string()),
        Some(Token::Default) => Some("default".to_string()),
        Some(Token::Async) => Some("async".to_string()),
        Some(Token::Await) => Some("await".to_string()),
        Some(Token::Class) => Some("class".to_string()),
        Some(Token::Extends) => Some("extends".to_string()),
        Some(Token::Null) => Some("null".to_string()),
        Some(Token::True) => Some("true".to_string()),
        Some(Token::False) => Some("false".to_string()),
        _ => None,
    }
}

fn tokens_contain_await_shallow(toks: &[Token]) -> bool {
    let mut fn_head = false;
    let mut fn_depth = 0usize;
    for t in toks {
        match t {
            Token::Function => fn_head = true,
            Token::LBrace if fn_head => {
                fn_head = false;
                fn_depth += 1;
            }
            Token::LBrace if fn_depth > 0 => fn_depth += 1,
            Token::RBrace if fn_depth > 0 => fn_depth -= 1,
            Token::Await if fn_depth == 0 => return true,
            _ => {}
        }
    }
    false
}

fn next_statement_end(tokens: &[Token], start: usize) -> usize {
    if start >= tokens.len() {
        return tokens.len();
    }
    match &tokens[start] {
        Token::Semicolon => return start + 1,
        Token::If | Token::While | Token::For | Token::Switch => {
            let mut p = start + 1;
            let _ = extract_paren_block(tokens, &mut p);
            if matches!(tokens.get(p), Some(Token::LBrace)) {
                let _ = extract_brace_block(tokens, &mut p);
            }
            if matches!(tokens.get(start), Some(Token::If))
                && matches!(tokens.get(p), Some(Token::Else))
            {
                p += 1;
                if matches!(tokens.get(p), Some(Token::LBrace)) {
                    let _ = extract_brace_block(tokens, &mut p);
                } else {
                    p = next_statement_end(tokens, p);
                }
            }
            return p;
        }
        Token::Try => {
            let mut p = start + 1;
            let _ = extract_brace_block(tokens, &mut p);
            if matches!(tokens.get(p), Some(Token::Catch)) {
                p += 1;
                if matches!(tokens.get(p), Some(Token::LParen)) {
                    let _ = extract_paren_block(tokens, &mut p);
                }
                if matches!(tokens.get(p), Some(Token::LBrace)) {
                    let _ = extract_brace_block(tokens, &mut p);
                }
            }
            if matches!(tokens.get(p), Some(Token::Finally)) {
                p += 1;
                if matches!(tokens.get(p), Some(Token::LBrace)) {
                    let _ = extract_brace_block(tokens, &mut p);
                }
            }
            return p;
        }
        Token::Async if matches!(tokens.get(start + 1), Some(Token::Function)) => {
            let mut p = start + 2;
            if matches!(tokens.get(p), Some(Token::Ident(_))) {
                p += 1;
            }
            if matches!(tokens.get(p), Some(Token::LParen)) {
                let _ = extract_paren_block(tokens, &mut p);
            }
            if matches!(tokens.get(p), Some(Token::LBrace)) {
                let _ = extract_brace_block(tokens, &mut p);
            }
            return p;
        }
        Token::Function => {
            let mut p = start + 1;
            if matches!(tokens.get(p), Some(Token::Ident(_))) {
                p += 1;
            }
            if matches!(tokens.get(p), Some(Token::LParen)) {
                let _ = extract_paren_block(tokens, &mut p);
            }
            if matches!(tokens.get(p), Some(Token::LBrace)) {
                let _ = extract_brace_block(tokens, &mut p);
            }
            return p;
        }
        _ => {}
    }

    let mut p = start;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    while p < tokens.len() {
        let tok = &tokens[p];
        if paren == 0 && bracket == 0 && brace == 0 {
            if matches!(tok, Token::Semicolon) {
                return p + 1;
            }
            if p > start
                && matches!(
                    tok,
                    Token::Let
                        | Token::Const
                        | Token::Var
                        | Token::If
                        | Token::While
                        | Token::For
                        | Token::Try
                        | Token::Switch
                        | Token::Return
                        | Token::Throw
                        | Token::Break
                        | Token::Continue
                )
            {
                return p;
            }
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
        p += 1;
    }
    p
}

fn await_operand_end(tokens: &[Token], start: usize) -> usize {
    let mut p = start;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    while p < tokens.len() {
        let tok = &tokens[p];
        if paren == 0
            && bracket == 0
            && brace == 0
            && matches!(
                tok,
                Token::Semicolon
                    | Token::Comma
                    | Token::RParen
                    | Token::RBracket
                    | Token::RBrace
                    | Token::Plus
                    | Token::Minus
                    | Token::Star
                    | Token::Slash
                    | Token::EqEq
                    | Token::NotEq
                    | Token::AndAnd
                    | Token::OrOr
                    | Token::Lt
                    | Token::Le
                    | Token::Gt
                    | Token::Ge
            )
            && p > start
        {
            return p;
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
        p += 1;
    }
    p
}

fn js_coerce_number(val: &JsValue) -> f64 {
    match val {
        JsValue::Number(n) => *n,
        JsValue::Bool(true) => 1.0,
        JsValue::Bool(false) | JsValue::Null => 0.0,
        JsValue::Undefined => f64::NAN,
        JsValue::Str(s) => {
            let t = s.trim();
            if t.is_empty() {
                0.0
            } else {
                t.parse::<f64>().unwrap_or(f64::NAN)
            }
        }
        JsValue::Array(items) if items.is_empty() => 0.0,
        JsValue::Array(items) if items.len() == 1 => js_coerce_number(&items[0]),
        _ => f64::NAN,
    }
}

fn js_parse_int(raw: &str, radix_opt: Option<i64>) -> f64 {
    let mut s = raw.trim_start();
    if s.is_empty() {
        return f64::NAN;
    }
    let mut neg = false;
    if let Some(rest) = s.strip_prefix('-') {
        neg = true;
        s = rest;
    } else if let Some(rest) = s.strip_prefix('+') {
        s = rest;
    }
    let radix = match radix_opt {
        Some(0) | None => {
            if let Some(rest) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                s = rest;
                16u32
            } else {
                10u32
            }
        }
        Some(r) if (2..=36).contains(&r) => {
            if r == 16 && (s.starts_with("0x") || s.starts_with("0X")) {
                s = &s[2..];
            }
            r as u32
        }
        _ => return f64::NAN,
    };
    let mut digits = String::new();
    for ch in s.chars() {
        if ch.is_digit(radix) {
            digits.push(ch);
        } else {
            break;
        }
    }
    if digits.is_empty() {
        return f64::NAN;
    }
    let mag = i128::from_str_radix(&digits, radix).unwrap_or(0) as f64;
    if neg { -mag } else { mag }
}

fn js_parse_float(raw: &str) -> f64 {
    let s = raw.trim_start();
    let bytes = s.as_bytes();
    let mut i = 0usize;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    let mut saw_digit = false;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        saw_digit = true;
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            saw_digit = true;
            i += 1;
        }
    }
    if !saw_digit {
        return f64::NAN;
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        let save = i;
        i += 1;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        let exp_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == exp_start {
            i = save;
        }
    }
    s[..i].parse::<f64>().unwrap_or(f64::NAN)
}

fn percent_encode_js(input: &str, plus_space: bool) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b == b' ' && plus_space {
            out.push('+');
        } else if b.is_ascii_alphanumeric()
            || matches!(b, b'-' | b'_' | b'.' | b'*')
            || (!plus_space && matches!(b, b'!' | b'~' | b'\'' | b'(' | b')'))
        {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn percent_decode_js(input: &str, plus_space: bool) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'+' && plus_space {
            out.push(b' ');
            i += 1;
        } else if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(byte) = u8::from_str_radix(hex, 16) {
                out.push(byte);
                i += 3;
            } else {
                out.push(b'%');
                i += 1;
            }
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn eval_global_builtin(name: &str, args: &[JsValue]) -> JsValue {
    match name {
        "parseInt" => {
            let raw = args.first().map_or_else(String::new, JsValue::to_js_string);
            let radix = args
                .get(1)
                .filter(|v| !matches!(v, JsValue::Undefined))
                .map(|v| v.to_number().trunc() as i64);
            JsValue::Number(js_parse_int(&raw, radix))
        }
        "parseFloat" => {
            let raw = args.first().map_or_else(String::new, JsValue::to_js_string);
            JsValue::Number(js_parse_float(&raw))
        }
        "isNaN" => {
            let n = args.first().map_or(f64::NAN, js_coerce_number);
            JsValue::Bool(n.is_nan())
        }
        "isFinite" => {
            let n = args.first().map_or(f64::NAN, js_coerce_number);
            JsValue::Bool(n.is_finite())
        }
        "Number" => {
            let n = args.first().map_or(0.0, js_coerce_number);
            JsValue::Number(n)
        }
        "String" => {
            let s = args.first().map_or_else(String::new, JsValue::to_js_string);
            JsValue::Str(s)
        }
        "Boolean" => {
            let b = args.first().is_some_and(JsValue::is_truthy);
            JsValue::Bool(b)
        }
        "encodeURIComponent" => {
            let raw = args.first().map_or_else(String::new, JsValue::to_js_string);
            JsValue::Str(percent_encode_js(&raw, false))
        }
        "decodeURIComponent" => {
            let raw = args.first().map_or_else(String::new, JsValue::to_js_string);
            JsValue::Str(percent_decode_js(&raw, false))
        }
        "structuredClone" => js_structured_clone(args.first().unwrap_or(&JsValue::Undefined), 0),
        _ => JsValue::Undefined,
    }
}

fn js_structured_clone(val: &JsValue, depth: usize) -> JsValue {
    if depth > 32 {
        return JsValue::Null;
    }
    match val {
        JsValue::Number(n) => JsValue::Number(*n),
        JsValue::Str(s) => JsValue::Str(s.clone()),
        JsValue::Bool(b) => JsValue::Bool(*b),
        JsValue::Null => JsValue::Null,
        JsValue::Undefined => JsValue::Undefined,
        JsValue::Array(items) => JsValue::Array(
            items
                .iter()
                .map(|it| js_structured_clone(it, depth + 1))
                .collect(),
        ),
        JsValue::Object(map) => {
            let mut out = BTreeMap::new();
            for (k, v) in map {
                if k == "__set_items"
                    && let JsValue::Array(items) = v
                {
                    out.insert(
                        k.clone(),
                        JsValue::Array(
                            items
                                .iter()
                                .map(|it| js_structured_clone(it, depth + 1))
                                .collect(),
                        ),
                    );
                } else if k == "__map_entries"
                    && let JsValue::Array(pairs) = v
                {
                    let cloned_pairs = pairs
                        .iter()
                        .map(|p| js_structured_clone(p, depth + 1))
                        .collect();
                    out.insert(k.clone(), JsValue::Array(cloned_pairs));
                } else {
                    out.insert(k.clone(), js_structured_clone(v, depth + 1));
                }
            }
            JsValue::Object(out)
        }
        JsValue::ElementRef(_) | JsValue::FetchResponse { .. } | JsValue::Promise(_) => {
            JsValue::Null
        }
    }
}

fn eval_object_static(method: &str, args: &[JsValue]) -> JsValue {
    if method == "assign" {
        let mut out = match args.first() {
            Some(JsValue::Object(m)) => m.clone(),
            _ => BTreeMap::new(),
        };
        for src in args.iter().skip(1) {
            if let JsValue::Object(src_map) = src {
                for (k, v) in src_map {
                    if !is_internal_obj_key(k) {
                        out.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        return JsValue::Object(out);
    }
    if method == "fromEntries" {
        let Some(first) = args.first() else {
            return JsValue::Object(BTreeMap::new());
        };
        let mut out = BTreeMap::new();
        for pair in js_value_to_iterable(first) {
            if let JsValue::Array(kv) = pair
                && !kv.is_empty()
            {
                let key = kv[0].to_js_string();
                let val = kv.get(1).cloned().unwrap_or(JsValue::Undefined);
                out.insert(key, val);
            }
        }
        return JsValue::Object(out);
    }
    match args.first() {
        Some(JsValue::Object(map)) => match method {
            "keys" => JsValue::Array(
                map.keys()
                    .filter(|k| !is_internal_obj_key(k))
                    .map(|k| JsValue::Str(k.clone()))
                    .collect(),
            ),
            "values" => JsValue::Array(
                map.iter()
                    .filter(|(k, _)| !is_internal_obj_key(k))
                    .map(|(_, v)| v.clone())
                    .collect(),
            ),
            "entries" => JsValue::Array(
                map.iter()
                    .filter(|(k, _)| !is_internal_obj_key(k))
                    .map(|(k, v)| JsValue::Array(vec![JsValue::Str(k.clone()), v.clone()]))
                    .collect(),
            ),
            _ => JsValue::Undefined,
        },
        Some(JsValue::Array(items)) => match method {
            "keys" => JsValue::Array((0..items.len()).map(|i| JsValue::Str(i.to_string())).collect()),
            "values" => JsValue::Array(items.clone()),
            "entries" => JsValue::Array(
                items
                    .iter()
                    .enumerate()
                    .map(|(i, v)| JsValue::Array(vec![JsValue::Str(i.to_string()), v.clone()]))
                    .collect(),
            ),
            _ => JsValue::Undefined,
        },
        _ => JsValue::Array(Vec::new()),
    }
}

fn eval_array_static(method: &str, args: &[JsValue]) -> JsValue {
    match method {
        "isArray" => JsValue::Bool(matches!(args.first(), Some(JsValue::Array(_)))),
        "from" => args
            .first()
            .map_or_else(|| JsValue::Array(Vec::new()), |v| JsValue::Array(js_value_to_iterable(v))),
        _ => JsValue::Undefined,
    }
}

struct ArrayPatternElem {
    pattern: Option<BindingPattern>,
    default_tokens: Option<Vec<Token>>,
}

struct ObjectPatternField {
    key: String,
    pattern: BindingPattern,
    default_tokens: Option<Vec<Token>>,
}

enum BindingPattern {
    Ident(String),
    Array(Vec<ArrayPatternElem>, Option<String>),
    Object(Vec<ObjectPatternField>, Option<String>),
}

fn collect_default_expr_until(
    tokens: &[Token],
    pos: &mut usize,
    closing: &Token,
) -> Option<Vec<Token>> {
    if !matches!(tokens.get(*pos), Some(Token::Eq)) {
        return None;
    }
    *pos += 1;
    let start = *pos;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    while *pos < tokens.len() {
        let t = &tokens[*pos];
        if paren == 0
            && bracket == 0
            && brace == 0
            && (matches!(t, Token::Comma)
                || (matches!(closing, Token::RBracket) && matches!(t, Token::RBracket))
                || (matches!(closing, Token::RBrace) && matches!(t, Token::RBrace)))
        {
            break;
        }
        match t {
            Token::LParen => paren += 1,
            Token::RParen => paren = paren.saturating_sub(1),
            Token::LBracket => bracket += 1,
            Token::RBracket => bracket = bracket.saturating_sub(1),
            Token::LBrace => brace += 1,
            Token::RBrace => brace = brace.saturating_sub(1),
            _ => {}
        }
        *pos += 1;
    }
    let slice = tokens[start..*pos].to_vec();
    (!slice.is_empty()).then_some(slice)
}

fn parse_binding_pattern(tokens: &[Token], pos: &mut usize) -> Option<BindingPattern> {
    match tokens.get(*pos).cloned()? {
        Token::Ident(name) => {
            *pos += 1;
            Some(BindingPattern::Ident(name))
        }
        Token::LBracket => {
            *pos += 1;
            let mut elems = Vec::new();
            let mut rest = None;
            while *pos < tokens.len() && !matches!(tokens[*pos], Token::RBracket) {
                if matches!(tokens.get(*pos), Some(Token::Comma)) {
                    elems.push(ArrayPatternElem {
                        pattern: None,
                        default_tokens: None,
                    });
                    *pos += 1;
                    continue;
                }
                if matches!(tokens.get(*pos), Some(Token::DotDotDot))
                    && let Some(Token::Ident(r)) = tokens.get(*pos + 1).cloned()
                {
                    *pos += 2;
                    rest = Some(r);
                    if matches!(tokens.get(*pos), Some(Token::Comma)) {
                        *pos += 1;
                    }
                    break;
                }
                let sub = parse_binding_pattern(tokens, pos)?;
                let def = collect_default_expr_until(tokens, pos, &Token::RBracket);
                elems.push(ArrayPatternElem {
                    pattern: Some(sub),
                    default_tokens: def,
                });
                if matches!(tokens.get(*pos), Some(Token::Comma)) {
                    *pos += 1;
                } else {
                    break;
                }
            }
            if matches!(tokens.get(*pos), Some(Token::RBracket)) {
                *pos += 1;
            }
            Some(BindingPattern::Array(elems, rest))
        }
        Token::LBrace => {
            *pos += 1;
            let mut fields = Vec::new();
            let mut rest = None;
            while *pos < tokens.len() && !matches!(tokens[*pos], Token::RBrace) {
                if matches!(tokens.get(*pos), Some(Token::DotDotDot))
                    && let Some(Token::Ident(r)) = tokens.get(*pos + 1).cloned()
                {
                    *pos += 2;
                    rest = Some(r);
                    if matches!(tokens.get(*pos), Some(Token::Comma)) {
                        *pos += 1;
                    }
                    break;
                }
                let key = match tokens.get(*pos).cloned() {
                    Some(Token::Str(s)) => {
                        *pos += 1;
                        s
                    }
                    Some(tok) if token_prop_name(Some(&tok)).is_some() => {
                        *pos += 1;
                        token_prop_name(Some(&tok)).unwrap_or_default()
                    }
                    _ => break,
                };
                let target_pat = if matches!(tokens.get(*pos), Some(Token::Colon)) {
                    *pos += 1;
                    parse_binding_pattern(tokens, pos)?
                } else {
                    BindingPattern::Ident(key.clone())
                };
                let def = collect_default_expr_until(tokens, pos, &Token::RBrace);
                fields.push(ObjectPatternField {
                    key,
                    pattern: target_pat,
                    default_tokens: def,
                });
                if matches!(tokens.get(*pos), Some(Token::Comma)) {
                    *pos += 1;
                } else {
                    break;
                }
            }
            if matches!(tokens.get(*pos), Some(Token::RBrace)) {
                *pos += 1;
            }
            Some(BindingPattern::Object(fields, rest))
        }
        _ => None,
    }
}

fn parse_fn_params_with_prelude(tokens: &[Token], pos: &mut usize) -> (Vec<String>, Vec<Token>) {
    let mut params = Vec::new();
    let mut prelude = Vec::new();
    if !matches!(tokens.get(*pos), Some(Token::LParen)) {
        return (params, prelude);
    }
    let raw_params = extract_paren_block(tokens, pos);
    let mut param_slices: Vec<Vec<Token>> = Vec::new();
    let mut cur = Vec::new();
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    for tok in raw_params {
        match tok {
            Token::LParen => paren += 1,
            Token::RParen => paren = paren.saturating_sub(1),
            Token::LBracket => bracket += 1,
            Token::RBracket => bracket = bracket.saturating_sub(1),
            Token::LBrace => brace += 1,
            Token::RBrace => brace = brace.saturating_sub(1),
            Token::Comma if paren == 0 && bracket == 0 && brace == 0 => {
                if !cur.is_empty() {
                    param_slices.push(std::mem::take(&mut cur));
                }
                continue;
            }
            _ => {}
        }
        cur.push(tok);
    }
    if !cur.is_empty() {
        param_slices.push(cur);
    }
    for (idx, slice) in param_slices.into_iter().enumerate() {
        if let [Token::Ident(name)] = slice.as_slice() {
            params.push(name.clone());
        } else if let [Token::DotDotDot, Token::Ident(rest)] = slice.as_slice() {
            params.push(format!("...{rest}"));
        } else {
            let synth = format!("__anka_p_{idx}");
            params.push(synth.clone());
            prelude.push(Token::Const);
            prelude.push(Token::LBracket);
            prelude.extend(slice);
            prelude.push(Token::RBracket);
            prelude.push(Token::Eq);
            prelude.push(Token::LBracket);
            prelude.push(Token::Ident(synth));
            prelude.push(Token::RBracket);
            prelude.push(Token::Semicolon);
        }
    }
    (params, prelude)
}

fn resolve_fn_param_values(params: &[String], args: &[JsValue]) -> Vec<(String, JsValue)> {
    let mut out = Vec::with_capacity(params.len());
    for (idx, p) in params.iter().enumerate() {
        if let Some(rest_name) = p.strip_prefix("...") {
            let tail = if idx < args.len() {
                args[idx..].to_vec()
            } else {
                Vec::new()
            };
            out.push((rest_name.to_string(), JsValue::Array(tail)));
        } else {
            let arg_val = args.get(idx).cloned().unwrap_or(JsValue::Undefined);
            out.push((p.clone(), arg_val));
        }
    }
    out
}

fn split_for_in_of_header(tokens: &[Token]) -> Option<(Vec<Token>, bool, Vec<Token>)> {
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut split_idx: Option<(usize, bool)> = None;
    for (idx, tok) in tokens.iter().enumerate() {
        match tok {
            Token::LParen => paren += 1,
            Token::RParen => paren = paren.saturating_sub(1),
            Token::LBracket => bracket += 1,
            Token::RBracket => bracket = bracket.saturating_sub(1),
            Token::LBrace => brace += 1,
            Token::RBrace => brace = brace.saturating_sub(1),
            Token::Semicolon if paren == 0 && bracket == 0 && brace == 0 => return None,
            Token::Ident(kw)
                if paren == 0
                    && bracket == 0
                    && brace == 0
                    && split_idx.is_none()
                    && (kw == "of" || kw == "in") =>
            {
                split_idx = Some((idx, kw == "of"));
            }
            _ => {}
        }
    }
    let (idx, is_of) = split_idx?;
    let lhs = tokens[..idx].to_vec();
    let rhs = tokens[idx + 1..].to_vec();
    (!lhs.is_empty() && !rhs.is_empty()).then_some((lhs, is_of, rhs))
}

fn is_collection_map(map: &BTreeMap<String, JsValue>) -> bool {
    map.contains_key("__usp_pairs")
        || map.contains_key("__set_items")
        || map.contains_key("__map_entries")
        || map.contains_key("__form_entries")
        || map.contains_key("__headers_entries")
}

fn collection_size(map: &BTreeMap<String, JsValue>) -> usize {
    for k in [
        "__set_items",
        "__map_entries",
        "__form_entries",
        "__headers_entries",
        "__usp_pairs",
    ] {
        if let Some(JsValue::Array(items)) = map.get(k) {
            return items.len();
        }
    }
    0
}

fn js_value_to_iterable(val: &JsValue) -> Vec<JsValue> {
    match val {
        JsValue::Array(items) => items.clone(),
        JsValue::Str(s) => s.chars().map(|c| JsValue::Str(c.to_string())).collect(),
        JsValue::Object(map) => {
            for k in [
                "__set_items",
                "__map_entries",
                "__form_entries",
                "__headers_entries",
                "__usp_pairs",
            ] {
                if let Some(JsValue::Array(items)) = map.get(k) {
                    return items.clone();
                }
            }
            Vec::new()
        }
        _ => Vec::new(),
    }
}

fn js_value_for_in_keys(val: &JsValue) -> Vec<JsValue> {
    match val {
        JsValue::Object(map) => map
            .keys()
            .filter(|k| !is_internal_obj_key(k))
            .map(|k| JsValue::Str(k.clone()))
            .collect(),
        JsValue::Array(items) => (0..items.len()).map(|i| JsValue::Str(i.to_string())).collect(),
        JsValue::Str(s) => (0..s.chars().count())
            .map(|i| JsValue::Str(i.to_string()))
            .collect(),
        _ => Vec::new(),
    }
}

fn extract_object_like_prop(val: &JsValue, key: &str) -> JsValue {
    match val {
        JsValue::Object(map) => {
            if map.contains_key("__url_href") && !map.contains_key(key) {
                return eval_url_prop(map, key);
            }
            if key == "size" && is_collection_map(map) {
                return JsValue::Number(collection_size(map) as f64);
            }
            map.get(key).cloned().unwrap_or(JsValue::Undefined)
        }
        JsValue::Array(items) if key == "length" => JsValue::Number(items.len() as f64),
        JsValue::Str(s) if key == "length" => JsValue::Number(s.chars().count() as f64),
        JsValue::FetchResponse {
            body,
            status,
            status_text,
            ok,
        } => match key {
            "status" => JsValue::Number(f64::from(*status)),
            "ok" => JsValue::Bool(*ok),
            "statusText" => JsValue::Str(status_text.clone()),
            "body" => JsValue::Str(body.clone()),
            _ => JsValue::Undefined,
        },
        _ => JsValue::Undefined,
    }
}

fn dataset_key_to_attr(prop: &str) -> String {
    let mut out = String::from("data-");
    for ch in prop.chars() {
        if ch.is_ascii_uppercase() {
            out.push('-');
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn attr_to_dataset_key(attr: &str) -> Option<String> {
    let rest = attr.strip_prefix("data-")?;
    if rest == "anka-ref" || rest == "anka-qsa" {
        return None;
    }
    let mut out = String::with_capacity(rest.len());
    let mut upper_next = false;
    for ch in rest.chars() {
        if ch == '-' {
            upper_next = true;
        } else if upper_next && ch.is_ascii_lowercase() {
            out.push(ch.to_ascii_uppercase());
            upper_next = false;
        } else {
            if upper_next {
                out.push('-');
                upper_next = false;
            }
            out.push(ch);
        }
    }
    if upper_next {
        out.push('-');
    }
    Some(out)
}

fn read_select_value(node: &DomNode) -> String {
    fn read_sel(n: &DomNode) -> Option<String> {
        if let NodeType::Element(t) = &n.node_type
            && t.eq_ignore_ascii_case("option")
            && n.get_attribute("selected").is_some()
        {
            return Some(
                n.get_attribute("value")
                    .map(str::to_string)
                    .unwrap_or_else(|| n.get_text().trim().to_string()),
            );
        }
        n.children.iter().find_map(read_sel)
    }
    fn read_first(n: &DomNode) -> Option<String> {
        if let NodeType::Element(t) = &n.node_type
            && t.eq_ignore_ascii_case("option")
        {
            return Some(
                n.get_attribute("value")
                    .map(str::to_string)
                    .unwrap_or_else(|| n.get_text().trim().to_string()),
            );
        }
        n.children.iter().find_map(read_first)
    }
    read_sel(node).or_else(|| read_first(node)).unwrap_or_default()
}

fn collect_form_element_entries(node: &DomNode, out: &mut Vec<JsValue>) {
    if let NodeType::Element(tag) = &node.node_type
        && let Some(field_name) = node.get_attribute("name").map(str::trim)
        && !field_name.is_empty()
    {
        if tag.eq_ignore_ascii_case("input") {
            let ty = node.get_attribute("type").unwrap_or("text");
            let is_checkable = ty.eq_ignore_ascii_case("checkbox") || ty.eq_ignore_ascii_case("radio");
            if !is_checkable || node.get_attribute("checked").is_some() {
                let val = node.get_attribute("value").unwrap_or("on").to_string();
                out.push(JsValue::Array(vec![
                    JsValue::Str(field_name.to_string()),
                    JsValue::Str(val),
                ]));
            }
        } else if tag.eq_ignore_ascii_case("textarea") {
            out.push(JsValue::Array(vec![
                JsValue::Str(field_name.to_string()),
                JsValue::Str(node.get_text()),
            ]));
        } else if tag.eq_ignore_ascii_case("select") {
            out.push(JsValue::Array(vec![
                JsValue::Str(field_name.to_string()),
                JsValue::Str(read_select_value(node)),
            ]));
            return;
        }
    }
    for ch in &node.children {
        collect_form_element_entries(ch, out);
    }
}

fn build_set_object(init: Option<&JsValue>) -> JsValue {
    let mut items = Vec::new();
    if let Some(src) = init {
        for v in js_value_to_iterable(src) {
            if !items.iter().any(|existing| js_values_equal(existing, &v)) {
                items.push(v);
            }
        }
    }
    let mut map = BTreeMap::new();
    map.insert("__set_items".to_string(), JsValue::Array(items));
    JsValue::Object(map)
}

fn build_map_object(init: Option<&JsValue>) -> JsValue {
    let mut entries: Vec<JsValue> = Vec::new();
    if let Some(src) = init {
        for pair in js_value_to_iterable(src) {
            if let JsValue::Array(kv) = pair {
                let k = kv.first().cloned().unwrap_or(JsValue::Undefined);
                let v = kv.get(1).cloned().unwrap_or(JsValue::Undefined);
                let mut replaced = false;
                for existing in entries.iter_mut() {
                    if let JsValue::Array(ekv) = existing
                        && ekv.first().is_some_and(|ek| js_values_equal(ek, &k))
                    {
                        *ekv = vec![k.clone(), v.clone()];
                        replaced = true;
                        break;
                    }
                }
                if !replaced {
                    entries.push(JsValue::Array(vec![k, v]));
                }
            }
        }
    }
    let mut map = BTreeMap::new();
    map.insert("__map_entries".to_string(), JsValue::Array(entries));
    JsValue::Object(map)
}

fn build_headers_object(init: Option<&JsValue>) -> JsValue {
    let mut pairs = Vec::new();
    match init {
        None | Some(JsValue::Undefined) => {}
        Some(JsValue::Object(obj)) => {
            if let Some(JsValue::Array(existing)) = obj.get("__headers_entries") {
                pairs = existing.clone();
            } else {
                for (k, v) in obj {
                    if !is_internal_obj_key(k) {
                        pairs.push(JsValue::Array(vec![
                            JsValue::Str(k.to_ascii_lowercase()),
                            JsValue::Str(v.to_js_string()),
                        ]));
                    }
                }
            }
        }
        Some(other) => {
            for entry in js_value_to_iterable(other) {
                if let JsValue::Array(kv) = entry
                    && !kv.is_empty()
                {
                    pairs.push(JsValue::Array(vec![
                        JsValue::Str(kv[0].to_js_string().to_ascii_lowercase()),
                        JsValue::Str(kv.get(1).map_or_else(String::new, JsValue::to_js_string)),
                    ]));
                }
            }
        }
    }
    let mut map = BTreeMap::new();
    map.insert("__headers_entries".to_string(), JsValue::Array(pairs));
    JsValue::Object(map)
}

fn build_request_object(args: &[JsValue]) -> JsValue {
    let mut url = String::new();
    let mut method = "GET".to_string();
    let mut headers_init: Option<JsValue> = None;
    let mut body = JsValue::Null;

    match args.first() {
        Some(JsValue::Object(req_map)) if req_map.contains_key("__request_obj") => {
            url = req_map
                .get("url")
                .map_or_else(String::new, JsValue::to_js_string);
            if let Some(m) = req_map.get("method") {
                method = m.to_js_string().to_ascii_uppercase();
            }
            headers_init = req_map.get("headers").cloned();
            body = req_map.get("body").cloned().unwrap_or(JsValue::Null);
        }
        Some(other) => url = other.to_js_string(),
        None => {}
    }

    if let Some(JsValue::Object(opts)) = args.get(1) {
        if let Some(m) = opts.get("method") {
            let ms = m.to_js_string().trim().to_ascii_uppercase();
            if !ms.is_empty() {
                method = ms;
            }
        }
        if let Some(h) = opts.get("headers") {
            headers_init = Some(h.clone());
        }
        if let Some(b) = opts.get("body") {
            body = b.clone();
        }
    }

    let mut map = BTreeMap::new();
    map.insert("__request_obj".to_string(), JsValue::Bool(true));
    map.insert("url".to_string(), JsValue::Str(url));
    map.insert("method".to_string(), JsValue::Str(method));
    map.insert(
        "headers".to_string(),
        build_headers_object(headers_init.as_ref()),
    );
    map.insert("body".to_string(), body);
    JsValue::Object(map)
}

fn build_response_value(args: &[JsValue]) -> JsValue {
    let body = match args.first() {
        None | Some(JsValue::Null | JsValue::Undefined) => String::new(),
        Some(v) => v.to_js_string(),
    };
    let mut status: u16 = 200;
    let mut status_text: Option<String> = None;
    if let Some(JsValue::Object(init)) = args.get(1) {
        if let Some(st) = init.get("status") {
            let n = st.to_number();
            if n.is_finite() && (100.0..=599.0).contains(&n) {
                status = n as u16;
            }
        }
        if let Some(st_txt) = init.get("statusText")
            && !matches!(st_txt, JsValue::Undefined | JsValue::Null)
        {
            status_text = Some(st_txt.to_js_string());
        }
    }
    let ok = (200..=299).contains(&status);
    let default_text = if status == 200 {
        "OK".to_string()
    } else if status == 201 {
        "Created".to_string()
    } else if status == 404 {
        "Not Found".to_string()
    } else {
        String::new()
    };
    JsValue::FetchResponse {
        body,
        status,
        status_text: status_text.unwrap_or(default_text),
        ok,
    }
}

fn extract_fetch_headers(val: &JsValue, headers: &mut Vec<(String, String)>) {
    let JsValue::Object(hmap) = val else {
        return;
    };
    if let Some(JsValue::Array(entries)) = hmap.get("__headers_entries") {
        for p in entries {
            if let JsValue::Array(kv) = p
                && let Some(k) = kv.first()
            {
                headers.push((
                    k.to_js_string(),
                    kv.get(1).map_or_else(String::new, JsValue::to_js_string),
                ));
            }
        }
    } else {
        for (k, v) in hmap {
            if !is_internal_obj_key(k) {
                headers.push((k.clone(), v.to_js_string()));
            }
        }
    }
}

fn extract_fetch_body(val: &JsValue, headers: &mut Vec<(String, String)>) -> Option<String> {
    if matches!(val, JsValue::Null | JsValue::Undefined) {
        return None;
    }
    if let JsValue::Object(bmap) = val
        && let Some(JsValue::Array(pairs)) = bmap
            .get("__form_entries")
            .or_else(|| bmap.get("__usp_pairs"))
    {
        if !headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("content-type"))
        {
            headers.push((
                "Content-Type".to_string(),
                "application/x-www-form-urlencoded".to_string(),
            ));
        }
        return Some(serialize_kv_pairs(pairs, true));
    }
    Some(val.to_js_string())
}

fn apply_array_splice(items: &mut Vec<JsValue>, args: &[JsValue]) -> Vec<JsValue> {
    let len = items.len() as isize;
    let raw_start = args.first().map_or(0isize, |v| v.to_number().trunc() as isize);
    let start = if raw_start < 0 {
        (len + raw_start).max(0) as usize
    } else {
        (raw_start.min(len)) as usize
    };
    let rem_len = items.len() - start;
    let del_count = match args.get(1) {
        Some(v) if !matches!(v, JsValue::Undefined) => {
            (v.to_number().trunc() as isize).max(0).min(rem_len as isize) as usize
        }
        _ => rem_len,
    };
    let removed: Vec<JsValue> = items.drain(start..start + del_count).collect();
    for (offset, item) in args.iter().skip(2).enumerate() {
        items.insert(start + offset, item.clone());
    }
    removed
}

fn normalize_url_path(raw_path: &str) -> String {
    let trailing_slash = raw_path.ends_with('/') && raw_path.len() > 1;
    let mut stack: Vec<&str> = Vec::new();
    for seg in raw_path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                stack.pop();
            }
            other => stack.push(other),
        }
    }
    let mut out = format!("/{}", stack.join("/"));
    if trailing_slash && !out.ends_with('/') {
        out.push('/');
    }
    out
}

fn resolve_url_raw_string(raw: &str, base_opt: Option<&str>) -> String {
    let r = raw.trim();
    if r.contains("://") {
        return r.to_string();
    }
    let Some(base) = base_opt.map(str::trim).filter(|b| !b.is_empty()) else {
        return r.to_string();
    };
    let (base_before_hash, _) = base.split_once('#').unwrap_or((base, ""));
    let (base_no_q, _) = base_before_hash.split_once('?').unwrap_or((base_before_hash, ""));
    let Some((scheme, rest)) = base_no_q.split_once("://") else {
        return r.to_string();
    };
    let authority = rest.split('/').next().unwrap_or("");
    if r.starts_with("//") {
        return format!("{scheme}:{r}");
    }
    if r.starts_with('/') {
        return format!("{scheme}://{authority}{r}");
    }
    if r.starts_with('?') {
        let base_path = rest.find('/').map_or("/", |idx| &rest[idx..]);
        return format!("{scheme}://{authority}{base_path}{r}");
    }
    if r.starts_with('#') {
        return format!("{base_before_hash}{r}");
    }
    let base_path = rest.find('/').map_or("/", |idx| &rest[idx..]);
    let dir = match base_path.rfind('/') {
        Some(idx) => &base_path[..=idx],
        None => "/",
    };
    format!("{scheme}://{authority}{dir}{r}")
}

fn build_url_object(raw: &str, base_opt: Option<&str>) -> JsValue {
    let full = resolve_url_raw_string(raw, base_opt);
    let (before_hash, hash) = match full.split_once('#') {
        Some((l, h)) if !h.is_empty() => (l, format!("#{h}")),
        Some((l, _)) => (l, String::new()),
        None => (full.as_str(), String::new()),
    };
    let (before_q, search) = match before_hash.split_once('?') {
        Some((l, q)) if !q.is_empty() => (l, format!("?{q}")),
        Some((l, _)) => (l, String::new()),
        None => (before_hash, String::new()),
    };
    let (protocol, after_scheme) = match before_q.split_once("://") {
        Some((s, rest)) => (format!("{}:", s.to_ascii_lowercase()), rest),
        None => ("https:".to_string(), before_q),
    };
    let (raw_host, raw_path) = match after_scheme.find('/') {
        Some(idx) => (&after_scheme[..idx], &after_scheme[idx..]),
        None => (after_scheme, "/"),
    };
    let host_no_auth = raw_host.rsplit_once('@').map_or(raw_host, |(_, h)| h);
    let (hostname, raw_port) = if host_no_auth.starts_with('[') {
        if let Some(end_b) = host_no_auth.find(']') {
            let after_b = &host_no_auth[end_b + 1..];
            (
                &host_no_auth[..=end_b],
                after_b.strip_prefix(':').unwrap_or(""),
            )
        } else {
            (host_no_auth, "")
        }
    } else if let Some((h, p)) = host_no_auth.rsplit_once(':') {
        (h, p)
    } else {
        (host_no_auth, "")
    };
    let hostname_lc = hostname.to_ascii_lowercase();
    let eff_port = if (protocol == "http:" && raw_port == "80")
        || (protocol == "https:" && raw_port == "443")
    {
        ""
    } else {
        raw_port
    };
    let host = if eff_port.is_empty() {
        hostname_lc.clone()
    } else {
        format!("{hostname_lc}:{eff_port}")
    };
    let origin = if hostname_lc.is_empty() {
        "null".to_string()
    } else {
        format!("{protocol}//{host}")
    };
    let pathname = normalize_url_path(raw_path);
    let href = format!("{origin}{pathname}{search}{hash}");

    let mut map = BTreeMap::new();
    map.insert("__url_href".to_string(), JsValue::Str(href));
    map.insert("__url_origin".to_string(), JsValue::Str(origin));
    map.insert("__url_protocol".to_string(), JsValue::Str(protocol));
    map.insert("__url_host".to_string(), JsValue::Str(host));
    map.insert("__url_hostname".to_string(), JsValue::Str(hostname_lc));
    map.insert("__url_port".to_string(), JsValue::Str(eff_port.to_string()));
    map.insert("__url_pathname".to_string(), JsValue::Str(pathname));
    map.insert("__url_search".to_string(), JsValue::Str(search));
    map.insert("__url_hash".to_string(), JsValue::Str(hash));
    JsValue::Object(map)
}

fn eval_url_prop(map: &BTreeMap<String, JsValue>, prop: &str) -> JsValue {
    match prop {
        "href" => map.get("__url_href").cloned().unwrap_or(JsValue::Undefined),
        "origin" => map.get("__url_origin").cloned().unwrap_or(JsValue::Undefined),
        "protocol" => map.get("__url_protocol").cloned().unwrap_or(JsValue::Undefined),
        "host" => map.get("__url_host").cloned().unwrap_or(JsValue::Undefined),
        "hostname" => map.get("__url_hostname").cloned().unwrap_or(JsValue::Undefined),
        "port" => map.get("__url_port").cloned().unwrap_or(JsValue::Undefined),
        "pathname" => map.get("__url_pathname").cloned().unwrap_or(JsValue::Undefined),
        "search" => map.get("__url_search").cloned().unwrap_or(JsValue::Undefined),
        "hash" => map.get("__url_hash").cloned().unwrap_or(JsValue::Undefined),
        "searchParams" => {
            let s = map
                .get("__url_search")
                .map_or_else(String::new, JsValue::to_js_string);
            JsValue::Object(build_usp_map_from_query(&s))
        }
        _ => JsValue::Undefined,
    }
}

fn url_sync_search(url_map: &mut BTreeMap<String, JsValue>, usp_map: &BTreeMap<String, JsValue>) {
    let encoded = serialize_usp_pairs(usp_map);
    let search = if encoded.is_empty() {
        String::new()
    } else {
        format!("?{encoded}")
    };
    let origin = url_map
        .get("__url_origin")
        .map_or_else(String::new, JsValue::to_js_string);
    let pathname = url_map
        .get("__url_pathname")
        .map_or_else(|| "/".to_string(), JsValue::to_js_string);
    let hash = url_map
        .get("__url_hash")
        .map_or_else(String::new, JsValue::to_js_string);
    let href = format!("{origin}{pathname}{search}{hash}");
    url_map.insert("__url_search".to_string(), JsValue::Str(search));
    url_map.insert("__url_href".to_string(), JsValue::Str(href));
}

fn build_usp_map_from_query(raw: &str) -> BTreeMap<String, JsValue> {
    let trimmed = raw.strip_prefix('?').unwrap_or(raw);
    let mut pairs: Vec<JsValue> = Vec::new();
    if !trimmed.is_empty() {
        for part in trimmed.split('&') {
            if part.is_empty() {
                continue;
            }
            let (rk, rv) = part.split_once('=').unwrap_or((part, ""));
            pairs.push(JsValue::Array(vec![
                JsValue::Str(percent_decode_js(rk, true)),
                JsValue::Str(percent_decode_js(rv, true)),
            ]));
        }
    }
    let mut map = BTreeMap::new();
    map.insert("__usp_pairs".to_string(), JsValue::Array(pairs));
    map
}

fn build_usp_object(init: Option<&JsValue>) -> JsValue {
    let map = match init {
        None | Some(JsValue::Undefined) => build_usp_map_from_query(""),
        Some(JsValue::Object(obj)) => {
            if obj.contains_key("__usp_pairs") {
                obj.clone()
            } else {
                let mut pairs = Vec::new();
                for (k, v) in obj {
                    if !is_internal_obj_key(k) {
                        pairs.push(JsValue::Array(vec![
                            JsValue::Str(k.clone()),
                            JsValue::Str(v.to_js_string()),
                        ]));
                    }
                }
                let mut m = BTreeMap::new();
                m.insert("__usp_pairs".to_string(), JsValue::Array(pairs));
                m
            }
        }
        Some(JsValue::Array(items)) => {
            let mut pairs = Vec::new();
            for it in items {
                if let JsValue::Array(kv) = it
                    && kv.len() >= 2
                {
                    pairs.push(JsValue::Array(vec![
                        JsValue::Str(kv[0].to_js_string()),
                        JsValue::Str(kv[1].to_js_string()),
                    ]));
                }
            }
            let mut m = BTreeMap::new();
            m.insert("__usp_pairs".to_string(), JsValue::Array(pairs));
            m
        }
        Some(other) => build_usp_map_from_query(&other.to_js_string()),
    };
    JsValue::Object(map)
}

fn serialize_kv_pairs(pairs: &[JsValue], plus_space: bool) -> String {
    pairs
        .iter()
        .filter_map(|p| {
            let JsValue::Array(kv) = p else {
                return None;
            };
            let k = kv.first()?.to_js_string();
            let v = kv.get(1).map_or_else(String::new, JsValue::to_js_string);
            Some(format!(
                "{}={}",
                percent_encode_js(&k, plus_space),
                percent_encode_js(&v, plus_space)
            ))
        })
        .collect::<Vec<_>>()
        .join("&")
}

fn serialize_usp_pairs(map: &BTreeMap<String, JsValue>) -> String {
    let Some(JsValue::Array(pairs)) = map.get("__usp_pairs") else {
        return String::new();
    };
    serialize_kv_pairs(pairs, true)
}

fn eval_kv_pairs_method(
    pairs: &mut Vec<JsValue>,
    prop: &str,
    args: &[JsValue],
    case_insensitive: bool,
    append_joins: bool,
) -> JsValue {
    let norm_key = |s: String| {
        if case_insensitive {
            s.to_ascii_lowercase()
        } else {
            s
        }
    };
    match prop {
        "get" => {
            let needle = norm_key(args.first().map_or_else(String::new, JsValue::to_js_string));
            for p in pairs.iter() {
                if let JsValue::Array(kv) = p
                    && kv.first().is_some_and(|k| norm_key(k.to_js_string()) == needle)
                {
                    return kv.get(1).cloned().unwrap_or(JsValue::Str(String::new()));
                }
            }
            JsValue::Null
        }
        "getAll" => {
            let needle = norm_key(args.first().map_or_else(String::new, JsValue::to_js_string));
            let matched: Vec<JsValue> = pairs
                .iter()
                .filter_map(|p| {
                    let JsValue::Array(kv) = p else {
                        return None;
                    };
                    (norm_key(kv.first()?.to_js_string()) == needle)
                        .then(|| kv.get(1).cloned().unwrap_or(JsValue::Str(String::new())))
                })
                .collect();
            JsValue::Array(matched)
        }
        "has" => {
            let needle = norm_key(args.first().map_or_else(String::new, JsValue::to_js_string));
            let val_opt = args
                .get(1)
                .filter(|v| !matches!(v, JsValue::Undefined))
                .map(JsValue::to_js_string);
            let ok = pairs.iter().any(|p| {
                let JsValue::Array(kv) = p else {
                    return false;
                };
                kv.first().is_some_and(|k| norm_key(k.to_js_string()) == needle)
                    && val_opt
                        .as_ref()
                        .is_none_or(|exp| kv.get(1).map_or_else(String::new, JsValue::to_js_string) == *exp)
            });
            JsValue::Bool(ok)
        }
        "set" => {
            let key = norm_key(args.first().map_or_else(String::new, JsValue::to_js_string));
            let val = args.get(1).map_or_else(String::new, JsValue::to_js_string);
            let mut replaced = false;
            pairs.retain_mut(|p| {
                if let JsValue::Array(kv) = p
                    && kv.first().is_some_and(|k| norm_key(k.to_js_string()) == key)
                {
                    if !replaced {
                        *kv = vec![JsValue::Str(key.clone()), JsValue::Str(val.clone())];
                        replaced = true;
                        true
                    } else {
                        false
                    }
                } else {
                    true
                }
            });
            if !replaced {
                pairs.push(JsValue::Array(vec![JsValue::Str(key), JsValue::Str(val)]));
            }
            JsValue::Undefined
        }
        "append" => {
            let key = norm_key(args.first().map_or_else(String::new, JsValue::to_js_string));
            let val = args.get(1).map_or_else(String::new, JsValue::to_js_string);
            if append_joins {
                for p in pairs.iter_mut() {
                    if let JsValue::Array(kv) = p
                        && kv.first().is_some_and(|k| norm_key(k.to_js_string()) == key)
                    {
                        let existing = kv.get(1).map_or_else(String::new, JsValue::to_js_string);
                        let joined = if existing.is_empty() {
                            val
                        } else {
                            format!("{existing}, {val}")
                        };
                        *kv = vec![JsValue::Str(key), JsValue::Str(joined)];
                        return JsValue::Undefined;
                    }
                }
            }
            pairs.push(JsValue::Array(vec![JsValue::Str(key), JsValue::Str(val)]));
            JsValue::Undefined
        }
        "delete" => {
            let key = norm_key(args.first().map_or_else(String::new, JsValue::to_js_string));
            let val_opt = args
                .get(1)
                .filter(|v| !matches!(v, JsValue::Undefined))
                .map(JsValue::to_js_string);
            pairs.retain(|p| {
                let JsValue::Array(kv) = p else {
                    return true;
                };
                if kv.first().is_none_or(|k| norm_key(k.to_js_string()) != key) {
                    return true;
                }
                if let Some(ref exp) = val_opt {
                    kv.get(1).map_or_else(String::new, JsValue::to_js_string) != *exp
                } else {
                    false
                }
            });
            JsValue::Undefined
        }
        "keys" => JsValue::Array(
            pairs
                .iter()
                .filter_map(|p| {
                    let JsValue::Array(kv) = p else {
                        return None;
                    };
                    Some(kv.first()?.clone())
                })
                .collect(),
        ),
        "values" => JsValue::Array(
            pairs
                .iter()
                .filter_map(|p| {
                    let JsValue::Array(kv) = p else {
                        return None;
                    };
                    Some(kv.get(1).cloned().unwrap_or(JsValue::Str(String::new())))
                })
                .collect(),
        ),
        "entries" => JsValue::Array(pairs.clone()),
        _ => JsValue::Undefined,
    }
}

fn eval_usp_method(map: &mut BTreeMap<String, JsValue>, prop: &str, args: &[JsValue]) -> JsValue {
    if prop == "toString" {
        return JsValue::Str(serialize_usp_pairs(map));
    }
    let Some(JsValue::Array(pairs)) = map.get_mut("__usp_pairs") else {
        return JsValue::Undefined;
    };
    eval_kv_pairs_method(pairs, prop, args, false, false)
}

fn eval_string_method(s: &str, prop: &str, args: &[JsValue]) -> Option<JsValue> {
    let chars: Vec<char> = s.chars().collect();
    let len = chars.len();
    match prop {
        "trim" => Some(JsValue::Str(s.trim().to_string())),
        "trimStart" | "trimLeft" => Some(JsValue::Str(s.trim_start().to_string())),
        "trimEnd" | "trimRight" => Some(JsValue::Str(s.trim_end().to_string())),
        "toLowerCase" | "toLocaleLowerCase" => Some(JsValue::Str(s.to_lowercase())),
        "toUpperCase" | "toLocaleUpperCase" => Some(JsValue::Str(s.to_uppercase())),
        "includes" => {
            let needle = args.first().map_or_else(String::new, JsValue::to_js_string);
            let start = args
                .get(1)
                .map_or(0usize, |v| (v.to_number().max(0.0) as usize).min(len));
            let hay: String = chars[start..].iter().collect();
            Some(JsValue::Bool(hay.contains(&needle)))
        }
        "startsWith" => {
            let needle = args.first().map_or_else(String::new, JsValue::to_js_string);
            let start = args
                .get(1)
                .map_or(0usize, |v| (v.to_number().max(0.0) as usize).min(len));
            let hay: String = chars[start..].iter().collect();
            Some(JsValue::Bool(hay.starts_with(&needle)))
        }
        "endsWith" => {
            let needle = args.first().map_or_else(String::new, JsValue::to_js_string);
            let end_len = args
                .get(1)
                .map_or(len, |v| (v.to_number().max(0.0) as usize).min(len));
            let hay: String = chars[..end_len].iter().collect();
            Some(JsValue::Bool(hay.ends_with(&needle)))
        }
        "indexOf" => {
            let needle: Vec<char> = args
                .first()
                .map_or_else(String::new, JsValue::to_js_string)
                .chars()
                .collect();
            let start = args
                .get(1)
                .map_or(0usize, |v| (v.to_number().max(0.0) as usize).min(len));
            if needle.is_empty() {
                return Some(JsValue::Number(start as f64));
            }
            if needle.len() > len {
                return Some(JsValue::Number(-1.0));
            }
            for i in start..=(len - needle.len()) {
                if chars[i..i + needle.len()] == needle[..] {
                    return Some(JsValue::Number(i as f64));
                }
            }
            Some(JsValue::Number(-1.0))
        }
        "lastIndexOf" => {
            let needle: Vec<char> = args
                .first()
                .map_or_else(String::new, JsValue::to_js_string)
                .chars()
                .collect();
            let max_pos = args
                .get(1)
                .map_or(len, |v| (v.to_number().max(0.0) as usize).min(len));
            if needle.is_empty() {
                return Some(JsValue::Number(max_pos as f64));
            }
            if needle.len() > len {
                return Some(JsValue::Number(-1.0));
            }
            let hi = max_pos.min(len - needle.len());
            for i in (0..=hi).rev() {
                if chars[i..i + needle.len()] == needle[..] {
                    return Some(JsValue::Number(i as f64));
                }
            }
            Some(JsValue::Number(-1.0))
        }
        "slice" => {
            let resolve_idx = |raw: f64| -> usize {
                let i = raw as isize;
                if i < 0 {
                    (len as isize + i).max(0) as usize
                } else {
                    (i as usize).min(len)
                }
            };
            let start = args.first().map_or(0, |v| resolve_idx(v.to_number()));
            let end = args
                .get(1)
                .filter(|v| !matches!(v, JsValue::Undefined))
                .map_or(len, |v| resolve_idx(v.to_number()));
            let out: String = if end > start {
                chars[start..end].iter().collect()
            } else {
                String::new()
            };
            Some(JsValue::Str(out))
        }
        "substring" => {
            let clamp_idx = |v: &JsValue| -> usize { (v.to_number().max(0.0) as usize).min(len) };
            let a = args.first().map_or(0, clamp_idx);
            let b = args
                .get(1)
                .filter(|v| !matches!(v, JsValue::Undefined))
                .map_or(len, clamp_idx);
            let (start, end) = if a <= b { (a, b) } else { (b, a) };
            Some(JsValue::Str(chars[start..end].iter().collect()))
        }
        "substr" => {
            let raw_start = args.first().map_or(0isize, |v| v.to_number() as isize);
            let start = if raw_start < 0 {
                (len as isize + raw_start).max(0) as usize
            } else {
                (raw_start as usize).min(len)
            };
            let count = args
                .get(1)
                .filter(|v| !matches!(v, JsValue::Undefined))
                .map_or(len - start, |v| v.to_number().max(0.0) as usize);
            let end = (start + count).min(len);
            Some(JsValue::Str(chars[start..end].iter().collect()))
        }
        "charAt" => {
            let raw = args.first().map_or(0.0, JsValue::to_number);
            let ch = if raw >= 0.0 && (raw as usize) < len {
                chars[raw as usize].to_string()
            } else {
                String::new()
            };
            Some(JsValue::Str(ch))
        }
        "charCodeAt" => {
            let raw = args.first().map_or(0.0, JsValue::to_number);
            if raw >= 0.0 && (raw as usize) < len {
                Some(JsValue::Number(chars[raw as usize] as u32 as f64))
            } else {
                Some(JsValue::Number(f64::NAN))
            }
        }
        "at" => {
            let raw = args.first().map_or(0isize, |v| v.to_number() as isize);
            let idx = if raw < 0 {
                len as isize + raw
            } else {
                raw
            };
            if idx >= 0 && (idx as usize) < len {
                Some(JsValue::Str(chars[idx as usize].to_string()))
            } else {
                Some(JsValue::Undefined)
            }
        }
        "split" => {
            let Some(sep_val) = args.first().filter(|v| !matches!(v, JsValue::Undefined)) else {
                return Some(JsValue::Array(vec![JsValue::Str(s.to_string())]));
            };
            let limit = args
                .get(1)
                .filter(|v| !matches!(v, JsValue::Undefined))
                .map(|v| v.to_number().max(0.0) as usize);
            let mut parts: Vec<JsValue> = if let Some((pat, flags)) = extract_regex_parts(sep_val) {
                regex_split(s, &pat, &flags)
                    .into_iter()
                    .map(JsValue::Str)
                    .collect()
            } else {
                let sep = sep_val.to_js_string();
                if sep.is_empty() {
                    chars.iter().map(|c| JsValue::Str(c.to_string())).collect()
                } else {
                    s.split(&sep)
                        .map(|p| JsValue::Str(p.to_string()))
                        .collect()
                }
            };
            if let Some(lim) = limit {
                parts.truncate(lim);
            }
            Some(JsValue::Array(parts))
        }
        "match" => {
            let Some(arg0) = args.first() else {
                return Some(JsValue::Null);
            };
            let (pat, flags) = if let Some(pair) = extract_regex_parts(arg0) {
                pair
            } else {
                (regex_escape_literal(&arg0.to_js_string()), String::new())
            };
            if flags.contains('g') {
                let matches = regex_find_all(&pat, &flags, s);
                if matches.is_empty() {
                    Some(JsValue::Null)
                } else {
                    Some(JsValue::Array(
                        matches
                            .into_iter()
                            .filter_map(|(_, _, caps)| caps.into_iter().next().flatten())
                            .map(JsValue::Str)
                            .collect(),
                    ))
                }
            } else {
                Some(match regex_exec(&pat, &flags, s) {
                    Some((_, _, caps)) => caps_to_js_array(caps),
                    None => JsValue::Null,
                })
            }
        }
        "search" => {
            let Some(arg0) = args.first() else {
                return Some(JsValue::Number(0.0));
            };
            let (pat, flags) = if let Some(pair) = extract_regex_parts(arg0) {
                pair
            } else {
                (regex_escape_literal(&arg0.to_js_string()), String::new())
            };
            let idx = regex_exec(&pat, &flags, s).map_or(-1.0, |(st, _, _)| st as f64);
            Some(JsValue::Number(idx))
        }
        "replace" => {
            let repl = args.get(1).map_or_else(String::new, JsValue::to_js_string);
            if let Some(arg0) = args.first()
                && let Some((pat, flags)) = extract_regex_parts(arg0)
            {
                return Some(JsValue::Str(regex_replace(
                    s,
                    &pat,
                    &flags,
                    &repl,
                    flags.contains('g'),
                )));
            }
            let search = args.first().map_or_else(String::new, JsValue::to_js_string);
            if search.is_empty() {
                Some(JsValue::Str(format!("{repl}{s}")))
            } else {
                Some(JsValue::Str(s.replacen(&search, &repl, 1)))
            }
        }
        "replaceAll" => {
            let repl = args.get(1).map_or_else(String::new, JsValue::to_js_string);
            if let Some(arg0) = args.first()
                && let Some((pat, flags)) = extract_regex_parts(arg0)
            {
                return Some(JsValue::Str(regex_replace(s, &pat, &flags, &repl, true)));
            }
            let search = args.first().map_or_else(String::new, JsValue::to_js_string);
            if search.is_empty() {
                let mut out = String::from(&repl);
                for ch in chars {
                    out.push(ch);
                    out.push_str(&repl);
                }
                Some(JsValue::Str(out))
            } else {
                Some(JsValue::Str(s.replace(&search, &repl)))
            }
        }
        "repeat" => {
            let count = args
                .first()
                .map_or(0usize, |v| v.to_number().clamp(0.0, 10_000.0) as usize);
            Some(JsValue::Str(s.repeat(count)))
        }
        "padStart" | "padEnd" => {
            let target = args.first().map_or(0usize, |v| v.to_number().max(0.0) as usize);
            if target <= len {
                return Some(JsValue::Str(s.to_string()));
            }
            let pad_src: Vec<char> = args
                .get(1)
                .filter(|v| !matches!(v, JsValue::Undefined))
                .map_or_else(|| " ".to_string(), JsValue::to_js_string)
                .chars()
                .collect();
            if pad_src.is_empty() {
                return Some(JsValue::Str(s.to_string()));
            }
            let need = target - len;
            let mut pad = String::with_capacity(need);
            for i in 0..need {
                pad.push(pad_src[i % pad_src.len()]);
            }
            if prop == "padStart" {
                Some(JsValue::Str(format!("{pad}{s}")))
            } else {
                Some(JsValue::Str(format!("{s}{pad}")))
            }
        }
        "concat" => {
            let mut out = s.to_string();
            for a in args {
                out.push_str(&a.to_js_string());
            }
            Some(JsValue::Str(out))
        }
        _ => None,
    }
}

fn eval_math_prop(prop: &str) -> JsValue {
    let val = match prop {
        "PI" => std::f64::consts::PI,
        "E" => std::f64::consts::E,
        "LN2" => std::f64::consts::LN_2,
        "LN10" => std::f64::consts::LN_10,
        "LOG2E" => std::f64::consts::LOG2_E,
        "LOG10E" => std::f64::consts::LOG10_E,
        "SQRT2" => std::f64::consts::SQRT_2,
        "SQRT1_2" => std::f64::consts::FRAC_1_SQRT_2,
        _ => return JsValue::Undefined,
    };
    JsValue::Number(val)
}

fn eval_math_method(method: &str, args: &[JsValue]) -> JsValue {
    static RAND_STATE: std::sync::atomic::AtomicU64 =
        std::sync::atomic::AtomicU64::new(0x9e37_79b9_7f4a_7c15);

    let a0 = args.first().map_or(f64::NAN, JsValue::to_number);
    let a1 = args.get(1).map_or(f64::NAN, JsValue::to_number);
    let num = match method {
        "round" => {
            if a0.is_finite() {
                (a0 + 0.5).floor()
            } else {
                a0
            }
        }
        "floor" => a0.floor(),
        "ceil" => a0.ceil(),
        "trunc" => a0.trunc(),
        "abs" => a0.abs(),
        "sqrt" => a0.sqrt(),
        "cbrt" => a0.cbrt(),
        "sin" => a0.sin(),
        "cos" => a0.cos(),
        "tan" => a0.tan(),
        "asin" => a0.asin(),
        "acos" => a0.acos(),
        "atan" => a0.atan(),
        "atan2" => a0.atan2(a1),
        "log" => a0.ln(),
        "log10" => a0.log10(),
        "log2" => a0.log2(),
        "exp" => a0.exp(),
        "pow" => a0.powf(a1),
        "sign" => {
            if a0 == 0.0 || a0.is_nan() {
                a0
            } else if a0 > 0.0 {
                1.0
            } else {
                -1.0
            }
        }
        "min" => args.iter().map(JsValue::to_number).fold(f64::INFINITY, f64::min),
        "max" => args
            .iter()
            .map(JsValue::to_number)
            .fold(f64::NEG_INFINITY, f64::max),
        "random" => {
            let ns = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0u64, |d| d.as_nanos() as u64);
            let prev = RAND_STATE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let mut x = prev.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407) ^ ns;
            x ^= x >> 30;
            x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
            x ^= x >> 27;
            x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
            x ^= x >> 31;
            ((x >> 11) as f64) / ((1u64 << 53) as f64)
        }
        _ => return JsValue::Undefined,
    };
    JsValue::Number(num)
}

fn now_unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn unix_ms_to_utc_parts(ms: i64) -> (i64, u32, u32, u32, u32, u32, u32, u32) {
    let days = ms.div_euclid(86_400_000);
    let rem_ms = ms.rem_euclid(86_400_000) as u32;
    let hour = rem_ms / 3_600_000;
    let min = (rem_ms % 3_600_000) / 60_000;
    let sec = (rem_ms % 60_000) / 1000;
    let millis = rem_ms % 1000;
    let weekday = (days + 4).rem_euclid(7) as u32;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let year = y + if m <= 2 { 1 } else { 0 };
    (year, m - 1, d, weekday, hour, min, sec, millis)
}

fn utc_parts_to_unix_ms(
    year: i64,
    month_0: i64,
    day: i64,
    hour: i64,
    min: i64,
    sec: i64,
    ms: i64,
) -> i64 {
    let total_months = year * 12 + month_0;
    let norm_year = total_months.div_euclid(12);
    let norm_month = total_months.rem_euclid(12) + 1;
    let y = norm_year - i64::from(norm_month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m_adj = norm_month + if norm_month > 2 { -3 } else { 9 };
    let doy = (153 * m_adj + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    days * 86_400_000 + hour * 3_600_000 + min * 60_000 + sec * 1000 + ms
}

fn parse_date_utc_tuple(args: &[JsValue]) -> f64 {
    let Some(y_val) = args.first() else {
        return f64::NAN;
    };
    let raw_y = y_val.to_number();
    if !raw_y.is_finite() {
        return f64::NAN;
    }
    let yi = raw_y.trunc() as i64;
    let year = if (0..=99).contains(&yi) { 1900 + yi } else { yi };
    let month_0 = args.get(1).map_or(0, |v| v.to_number().trunc() as i64);
    let day = args.get(2).map_or(1, |v| v.to_number().trunc() as i64);
    let hour = args.get(3).map_or(0, |v| v.to_number().trunc() as i64);
    let min = args.get(4).map_or(0, |v| v.to_number().trunc() as i64);
    let sec = args.get(5).map_or(0, |v| v.to_number().trunc() as i64);
    let ms = args.get(6).map_or(0, |v| v.to_number().trunc() as i64);
    utc_parts_to_unix_ms(year, month_0, day, hour, min, sec, ms) as f64
}

fn parse_date_str_ms(raw: &str) -> Option<f64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(n) = s.parse::<f64>()
        && n.is_finite()
    {
        return Some(n);
    }
    let sep_pos = s.find(['T', ' ']);
    let (date_part, time_part_opt) = match sep_pos {
        Some(idx) => (&s[..idx], Some(s[idx + 1..].trim())),
        None => (s, None),
    };
    let d_nums: Vec<i64> = date_part
        .split(['-', '/'])
        .filter_map(|p| p.trim().parse::<i64>().ok())
        .collect();
    if d_nums.len() < 3 {
        return None;
    }
    let (year, month, day) = (d_nums[0], d_nums[1], d_nums[2]);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }

    let mut hour = 0i64;
    let mut min = 0i64;
    let mut sec = 0i64;
    let mut ms = 0i64;
    let mut tz_offset_ms = 0i64;

    if let Some(mut tp) = time_part_opt {
        tp = tp.strip_suffix("UTC").or_else(|| tp.strip_suffix("GMT")).unwrap_or(tp).trim();
        if let Some(stripped) = tp.strip_suffix('Z').or_else(|| tp.strip_suffix('z')) {
            tp = stripped;
        } else if let Some(sign_pos) = tp.rfind(['+', '-'])
            && sign_pos > 0
        {
            let sign = if &tp[sign_pos..=sign_pos] == "-" { -1i64 } else { 1i64 };
            let off = &tp[sign_pos + 1..];
            let mut off_parts = off.split(':').filter_map(|v| v.parse::<i64>().ok());
            let oh = off_parts.next().unwrap_or(0);
            let om = off_parts.next().unwrap_or(0);
            tz_offset_ms = sign * (oh * 3_600_000 + om * 60_000);
            tp = &tp[..sign_pos];
        }
        let (hms, frac_opt) = match tp.split_once('.') {
            Some((a, b)) => (a, Some(b)),
            None => (tp, None),
        };
        let t_nums: Vec<i64> = hms
            .split(':')
            .filter_map(|v| v.trim().parse::<i64>().ok())
            .collect();
        hour = *t_nums.first().unwrap_or(&0);
        min = *t_nums.get(1).unwrap_or(&0);
        sec = *t_nums.get(2).unwrap_or(&0);
        if let Some(frac) = frac_opt {
            let digits: String = frac.chars().take(3).collect();
            let padded = format!("{digits:0<3}");
            ms = padded.parse::<i64>().unwrap_or(0);
        }
    }

    let utc_ms = utc_parts_to_unix_ms(year, month - 1, day, hour, min, sec, ms) - tz_offset_ms;
    Some(utc_ms as f64)
}

fn parse_date_args(args: &[JsValue]) -> f64 {
    if args.is_empty() {
        return now_unix_ms() as f64;
    }
    if args.len() == 1 {
        return match &args[0] {
            JsValue::Number(n) => *n,
            JsValue::Str(s) => parse_date_str_ms(s).unwrap_or(f64::NAN),
            JsValue::Object(map) => map.get("__date_ms").map_or(f64::NAN, JsValue::to_number),
            other => other.to_number(),
        };
    }
    parse_date_utc_tuple(args)
}

fn build_date_object(ms: f64) -> JsValue {
    let mut map = BTreeMap::new();
    map.insert("__date_ms".to_string(), JsValue::Number(ms));
    JsValue::Object(map)
}

fn format_iso_date_utc(ms: f64) -> String {
    if !ms.is_finite() {
        return "Invalid Date".to_string();
    }
    let (y, m0, d, _, hh, mm, ss, mil) = unix_ms_to_utc_parts(ms.trunc() as i64);
    format!(
        "{y:04}-{:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}.{mil:03}Z",
        m0 + 1
    )
}

fn format_js_date_utc(ms: f64) -> String {
    if !ms.is_finite() {
        return "Invalid Date".to_string();
    }
    let (y, m0, d, _, hh, mm, ss, _) = unix_ms_to_utc_parts(ms.trunc() as i64);
    format!("{y:04}-{:02}-{d:02} {hh:02}:{mm:02}:{ss:02} UTC", m0 + 1)
}

fn eval_date_method(ms: f64, prop: &str) -> JsValue {
    if !ms.is_finite() {
        return match prop {
            "toISOString" | "toJSON" | "toString" | "toDateString" | "toTimeString"
            | "toUTCString" => JsValue::Str("Invalid Date".to_string()),
            _ => JsValue::Number(f64::NAN),
        };
    }
    let (y, m0, d, wd, hh, mm, ss, mil) = unix_ms_to_utc_parts(ms.trunc() as i64);
    match prop {
        "getTime" | "valueOf" => JsValue::Number(ms.trunc()),
        "getFullYear" | "getUTCFullYear" => JsValue::Number(y as f64),
        "getMonth" | "getUTCMonth" => JsValue::Number(f64::from(m0)),
        "getDate" | "getUTCDate" => JsValue::Number(f64::from(d)),
        "getDay" | "getUTCDay" => JsValue::Number(f64::from(wd)),
        "getHours" | "getUTCHours" => JsValue::Number(f64::from(hh)),
        "getMinutes" | "getUTCMinutes" => JsValue::Number(f64::from(mm)),
        "getSeconds" | "getUTCSeconds" => JsValue::Number(f64::from(ss)),
        "getMilliseconds" | "getUTCMilliseconds" => JsValue::Number(f64::from(mil)),
        "getTimezoneOffset" => JsValue::Number(0.0),
        "toISOString" | "toJSON" => JsValue::Str(format_iso_date_utc(ms)),
        "toDateString" => JsValue::Str(format!("{y:04}-{:02}-{d:02}", m0 + 1)),
        "toTimeString" => JsValue::Str(format!("{hh:02}:{mm:02}:{ss:02} GMT")),
        "toString" | "toUTCString" => JsValue::Str(format_js_date_utc(ms)),
        _ => JsValue::Undefined,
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

fn try_lex_regex_literal(chars: &[char], slash_idx: usize) -> Option<(String, String, usize)> {
    let len = chars.len();
    let mut i = slash_idx + 1;
    if i >= len || chars[i] == '\n' || chars[i] == '\r' {
        return None;
    }
    let mut pat = String::new();
    let mut in_class = false;
    while i < len {
        let c = chars[i];
        if c == '\n' || c == '\r' {
            return None;
        }
        if c == '\\' {
            pat.push(c);
            i += 1;
            if i < len && chars[i] != '\n' && chars[i] != '\r' {
                pat.push(chars[i]);
                i += 1;
                continue;
            }
            return None;
        }
        if c == '[' {
            in_class = true;
            pat.push(c);
            i += 1;
            continue;
        }
        if c == ']' && in_class {
            in_class = false;
            pat.push(c);
            i += 1;
            continue;
        }
        if c == '/' && !in_class {
            i += 1;
            let mut flags = String::new();
            while i < len && chars[i].is_ascii_alphabetic() {
                flags.push(chars[i]);
                i += 1;
            }
            return Some((pat, flags, i));
        }
        pat.push(c);
        i += 1;
    }
    None
}

fn make_settled_outcome_obj(outcome: &PromiseOutcome) -> JsValue {
    let mut map = BTreeMap::new();
    match outcome {
        PromiseOutcome::Fulfilled(val) => {
            map.insert("status".to_string(), JsValue::Str("fulfilled".to_string()));
            map.insert("value".to_string(), val.clone());
        }
        PromiseOutcome::Rejected(err) => {
            map.insert("status".to_string(), JsValue::Str("rejected".to_string()));
            map.insert("reason".to_string(), err.clone());
        }
    }
    JsValue::Object(map)
}

fn flatten_js_array(items: &[JsValue], depth: usize) -> Vec<JsValue> {
    if depth == 0 {
        return items.to_vec();
    }
    let mut out = Vec::new();
    for item in items {
        if let JsValue::Array(sub) = item {
            out.extend(flatten_js_array(sub, depth - 1));
        } else {
            out.push(item.clone());
        }
    }
    out
}

fn extract_regex_parts(val: &JsValue) -> Option<(String, String)> {
    if let JsValue::Object(map) = val
        && let Some(JsValue::Str(pat)) = map.get("__regex_pattern")
    {
        let flags = map
            .get("__regex_flags")
            .map_or_else(String::new, JsValue::to_js_string);
        return Some((pat.clone(), flags));
    }
    None
}

fn build_regex_object(pattern: &str, flags: &str) -> JsValue {
    let mut map = BTreeMap::new();
    map.insert("__regex_pattern".to_string(), JsValue::Str(pattern.to_string()));
    map.insert("__regex_flags".to_string(), JsValue::Str(flags.to_string()));
    map.insert("source".to_string(), JsValue::Str(pattern.to_string()));
    map.insert("flags".to_string(), JsValue::Str(flags.to_string()));
    map.insert("global".to_string(), JsValue::Bool(flags.contains('g')));
    map.insert("ignoreCase".to_string(), JsValue::Bool(flags.contains('i')));
    map.insert("multiline".to_string(), JsValue::Bool(flags.contains('m')));
    JsValue::Object(map)
}

fn build_regex_from_args(args: &[JsValue]) -> JsValue {
    let Some(first) = args.first() else {
        return build_regex_object("", "");
    };
    if let Some((pat, old_flags)) = extract_regex_parts(first) {
        let flags = args
            .get(1)
            .filter(|v| !matches!(v, JsValue::Undefined))
            .map_or(old_flags, JsValue::to_js_string);
        return build_regex_object(&pat, &flags);
    }
    let pat = if matches!(first, JsValue::Undefined) {
        String::new()
    } else {
        first.to_js_string()
    };
    let flags = args
        .get(1)
        .filter(|v| !matches!(v, JsValue::Undefined))
        .map_or_else(String::new, JsValue::to_js_string);
    build_regex_object(&pat, &flags)
}

fn caps_to_js_array(caps: Vec<Option<String>>) -> JsValue {
    JsValue::Array(
        caps.into_iter()
            .map(|c| c.map_or(JsValue::Undefined, JsValue::Str))
            .collect(),
    )
}

fn regex_escape_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if matches!(
            ch,
            '\\' | '^' | '$' | '.' | '|' | '?' | '*' | '+' | '(' | ')' | '[' | ']' | '{' | '}'
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

#[derive(Clone)]
enum RxClassItem {
    Single(char),
    Range(char, char),
    Digit,
    NonDigit,
    Word,
    NonWord,
    Space,
    NonSpace,
}

#[derive(Clone)]
enum RxMatcher {
    AnchorStart,
    AnchorEnd,
    WordBoundary(bool),
    AnyChar,
    Char(RxClassItem),
    Class {
        items: Vec<RxClassItem>,
        negated: bool,
    },
    Group {
        cap_idx: Option<usize>,
        branches: Vec<Vec<RxAtom>>,
    },
}

#[derive(Clone)]
struct RxAtom {
    kind: RxMatcher,
    min: usize,
    max: Option<usize>,
    lazy: bool,
}

#[derive(Clone, Copy)]
struct RxFlags {
    icase: bool,
    multiline: bool,
    dotall: bool,
}

impl RxFlags {
    fn parse(flags: &str) -> Self {
        Self {
            icase: flags.contains('i'),
            multiline: flags.contains('m'),
            dotall: flags.contains('s'),
        }
    }
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn chars_eq(a: char, b: char, icase: bool) -> bool {
    if a == b {
        return true;
    }
    if icase {
        a.eq_ignore_ascii_case(&b)
    } else {
        false
    }
}

fn match_class_item(c: char, item: &RxClassItem, icase: bool) -> bool {
    match *item {
        RxClassItem::Single(target) => chars_eq(c, target, icase),
        RxClassItem::Range(lo, hi) => {
            if !icase {
                c >= lo && c <= hi
            } else {
                let lc = c.to_ascii_lowercase();
                lc >= lo.to_ascii_lowercase() && lc <= hi.to_ascii_lowercase()
            }
        }
        RxClassItem::Digit => c.is_ascii_digit(),
        RxClassItem::NonDigit => !c.is_ascii_digit(),
        RxClassItem::Word => is_word_char(c),
        RxClassItem::NonWord => !is_word_char(c),
        RxClassItem::Space => c.is_whitespace(),
        RxClassItem::NonSpace => !c.is_whitespace(),
    }
}

fn parse_rx_escape(chars: &[char], idx: &mut usize) -> RxClassItem {
    if *idx >= chars.len() {
        return RxClassItem::Single('\\');
    }
    let esc = chars[*idx];
    *idx += 1;
    match esc {
        'd' => RxClassItem::Digit,
        'D' => RxClassItem::NonDigit,
        'w' => RxClassItem::Word,
        'W' => RxClassItem::NonWord,
        's' => RxClassItem::Space,
        'S' => RxClassItem::NonSpace,
        'n' => RxClassItem::Single('\n'),
        'r' => RxClassItem::Single('\r'),
        't' => RxClassItem::Single('\t'),
        other => RxClassItem::Single(other),
    }
}

fn parse_rx_class(chars: &[char], idx: &mut usize) -> RxMatcher {
    let mut negated = false;
    if *idx < chars.len() && chars[*idx] == '^' {
        negated = true;
        *idx += 1;
    }
    let mut items = Vec::new();
    let mut first = true;
    while *idx < chars.len() {
        let ch = chars[*idx];
        if ch == ']' && !first {
            *idx += 1;
            return RxMatcher::Class { items, negated };
        }
        first = false;
        if ch == '\\' {
            *idx += 1;
            let esc_item = parse_rx_escape(chars, idx);
            if let RxClassItem::Single(lo) = esc_item
                && *idx + 1 < chars.len()
                && chars[*idx] == '-'
                && chars[*idx + 1] != ']'
            {
                *idx += 1;
                let hi = if chars[*idx] == '\\' {
                    *idx += 1;
                    match parse_rx_escape(chars, idx) {
                        RxClassItem::Single(c) => c,
                        _ => '-',
                    }
                } else {
                    let c = chars[*idx];
                    *idx += 1;
                    c
                };
                items.push(RxClassItem::Range(lo, hi));
            } else {
                items.push(esc_item);
            }
            continue;
        }
        *idx += 1;
        if *idx + 1 < chars.len() && chars[*idx] == '-' && chars[*idx + 1] != ']' {
            *idx += 1;
            let hi = if chars[*idx] == '\\' {
                *idx += 1;
                match parse_rx_escape(chars, idx) {
                    RxClassItem::Single(c) => c,
                    _ => '-',
                }
            } else {
                let c = chars[*idx];
                *idx += 1;
                c
            };
            items.push(RxClassItem::Range(ch, hi));
        } else {
            items.push(RxClassItem::Single(ch));
        }
    }
    RxMatcher::Class { items, negated }
}

fn parse_rx_quantifier(chars: &[char], idx: &mut usize) -> (usize, Option<usize>, bool) {
    if *idx >= chars.len() {
        return (1, Some(1), false);
    }
    let (min, max) = match chars[*idx] {
        '*' => {
            *idx += 1;
            (0, None)
        }
        '+' => {
            *idx += 1;
            (1, None)
        }
        '?' => {
            *idx += 1;
            (0, Some(1))
        }
        '{' => {
            let save = *idx;
            *idx += 1;
            let s0 = *idx;
            while *idx < chars.len() && chars[*idx].is_ascii_digit() {
                *idx += 1;
            }
            let min_opt = std::str::from_utf8(
                &chars[s0..*idx]
                    .iter()
                    .map(|c| *c as u8)
                    .collect::<Vec<_>>(),
            )
            .ok()
            .and_then(|s| s.parse::<usize>().ok());
            if let Some(m) = min_opt.filter(|_| s0 < *idx) {
                if *idx < chars.len() && chars[*idx] == '}' {
                    *idx += 1;
                    (m.min(1000), Some(m.min(1000)))
                } else if *idx < chars.len() && chars[*idx] == ',' {
                    *idx += 1;
                    if *idx < chars.len() && chars[*idx] == '}' {
                        *idx += 1;
                        (m.min(1000), None)
                    } else {
                        let s1 = *idx;
                        while *idx < chars.len() && chars[*idx].is_ascii_digit() {
                            *idx += 1;
                        }
                        let max_opt = chars[s1..*idx]
                            .iter()
                            .collect::<String>()
                            .parse::<usize>()
                            .ok();
                        if *idx < chars.len()
                            && chars[*idx] == '}'
                            && let Some(mx) = max_opt
                        {
                            *idx += 1;
                            (m.min(1000), Some(mx.max(m).min(1000)))
                        } else {
                            *idx = save;
                            return (1, Some(1), false);
                        }
                    }
                } else {
                    *idx = save;
                    return (1, Some(1), false);
                }
            } else {
                *idx = save;
                return (1, Some(1), false);
            }
        }
        _ => return (1, Some(1), false),
    };
    let mut lazy = false;
    if *idx < chars.len() && chars[*idx] == '?' {
        lazy = true;
        *idx += 1;
    }
    (min, max, lazy)
}

fn parse_rx_branches(
    chars: &[char],
    idx: &mut usize,
    stop_rparen: bool,
    cap_count: &mut usize,
) -> Vec<Vec<RxAtom>> {
    let mut branches = Vec::new();
    let mut cur = Vec::new();
    while *idx < chars.len() {
        let ch = chars[*idx];
        if stop_rparen && ch == ')' {
            *idx += 1;
            branches.push(cur);
            return branches;
        }
        if ch == '|' {
            *idx += 1;
            branches.push(std::mem::take(&mut cur));
            continue;
        }
        let kind = match ch {
            '^' => {
                *idx += 1;
                cur.push(RxAtom {
                    kind: RxMatcher::AnchorStart,
                    min: 1,
                    max: Some(1),
                    lazy: false,
                });
                continue;
            }
            '$' => {
                *idx += 1;
                cur.push(RxAtom {
                    kind: RxMatcher::AnchorEnd,
                    min: 1,
                    max: Some(1),
                    lazy: false,
                });
                continue;
            }
            '.' => {
                *idx += 1;
                RxMatcher::AnyChar
            }
            '[' => {
                *idx += 1;
                parse_rx_class(chars, idx)
            }
            '(' => {
                *idx += 1;
                let cap_idx = if *idx + 1 < chars.len()
                    && chars[*idx] == '?'
                    && chars[*idx + 1] == ':'
                {
                    *idx += 2;
                    None
                } else {
                    *cap_count += 1;
                    Some(*cap_count)
                };
                let sub_branches = parse_rx_branches(chars, idx, true, cap_count);
                RxMatcher::Group {
                    cap_idx,
                    branches: sub_branches,
                }
            }
            '\\' => {
                *idx += 1;
                if *idx < chars.len() && chars[*idx] == 'b' {
                    *idx += 1;
                    cur.push(RxAtom {
                        kind: RxMatcher::WordBoundary(true),
                        min: 1,
                        max: Some(1),
                        lazy: false,
                    });
                    continue;
                }
                if *idx < chars.len() && chars[*idx] == 'B' {
                    *idx += 1;
                    cur.push(RxAtom {
                        kind: RxMatcher::WordBoundary(false),
                        min: 1,
                        max: Some(1),
                        lazy: false,
                    });
                    continue;
                }
                RxMatcher::Char(parse_rx_escape(chars, idx))
            }
            other => {
                *idx += 1;
                RxMatcher::Char(RxClassItem::Single(other))
            }
        };
        let (min, max, lazy) = parse_rx_quantifier(chars, idx);
        cur.push(RxAtom {
            kind,
            min,
            max,
            lazy,
        });
    }
    branches.push(cur);
    branches
}

struct CompiledRx {
    branches: Vec<Vec<RxAtom>>,
    cap_count: usize,
    flags: RxFlags,
}

fn compile_rx(pattern: &str, flags: &str) -> CompiledRx {
    let chars: Vec<char> = pattern.chars().collect();
    let mut idx = 0;
    let mut cap_count = 0;
    let branches = parse_rx_branches(&chars, &mut idx, false, &mut cap_count);
    CompiledRx {
        branches,
        cap_count,
        flags: RxFlags::parse(flags),
    }
}

fn rx_eval_seq(
    seq: &[RxAtom],
    atom_idx: usize,
    pos: usize,
    input: &[char],
    flags: RxFlags,
    caps: &mut Vec<Option<String>>,
    budget: &mut usize,
) -> Option<usize> {
    if *budget == 0 {
        return None;
    }
    *budget -= 1;

    let Some(atom) = seq.get(atom_idx) else {
        return Some(pos);
    };

    if matches!(
        atom.kind,
        RxMatcher::AnchorStart | RxMatcher::AnchorEnd | RxMatcher::WordBoundary(_)
    ) {
        let ok = match atom.kind {
            RxMatcher::AnchorStart => {
                pos == 0 || (flags.multiline && pos > 0 && input[pos - 1] == '\n')
            }
            RxMatcher::AnchorEnd => {
                pos == input.len() || (flags.multiline && pos < input.len() && input[pos] == '\n')
            }
            RxMatcher::WordBoundary(expect_boundary) => {
                let left_w = pos > 0 && is_word_char(input[pos - 1]);
                let right_w = pos < input.len() && is_word_char(input[pos]);
                (left_w != right_w) == expect_boundary
            }
            _ => false,
        };
        return if ok {
            rx_eval_seq(seq, atom_idx + 1, pos, input, flags, caps, budget)
        } else {
            None
        };
    }

    rx_eval_repeat(
        seq,
        atom_idx,
        atom,
        0,
        pos,
        input,
        flags,
        caps,
        budget,
    )
}

#[allow(clippy::too_many_arguments)]
fn rx_eval_repeat(
    seq: &[RxAtom],
    atom_idx: usize,
    atom: &RxAtom,
    rep_count: usize,
    pos: usize,
    input: &[char],
    flags: RxFlags,
    caps: &mut Vec<Option<String>>,
    budget: &mut usize,
) -> Option<usize> {
    if *budget == 0 {
        return None;
    }

    if atom.lazy && rep_count >= atom.min {
        let saved_caps = caps.clone();
        if let Some(end_p) = rx_eval_seq(seq, atom_idx + 1, pos, input, flags, caps, budget) {
            return Some(end_p);
        }
        *caps = saved_caps;
    }

    let can_more = atom.max.is_none_or(|mx| rep_count < mx);
    if can_more {
        let saved_caps = caps.clone();
        match &atom.kind {
            RxMatcher::AnyChar | RxMatcher::Char(_) | RxMatcher::Class { .. } => {
                if pos < input.len() {
                    let ch = input[pos];
                    let matched = match &atom.kind {
                        RxMatcher::AnyChar => flags.dotall || (ch != '\n' && ch != '\r'),
                        RxMatcher::Char(item) => match_class_item(ch, item, flags.icase),
                        RxMatcher::Class { items, negated } => {
                            let any = items
                                .iter()
                                .any(|it| match_class_item(ch, it, flags.icase));
                            any != *negated
                        }
                        _ => false,
                    };
                    if matched
                        && let Some(end_p) = rx_eval_repeat(
                            seq,
                            atom_idx,
                            atom,
                            rep_count + 1,
                            pos + 1,
                            input,
                            flags,
                            caps,
                            budget,
                        )
                    {
                        return Some(end_p);
                    }
                }
            }
            RxMatcher::Group { cap_idx, branches } => {
                for br in branches {
                    let br_caps = caps.clone();
                    if let Some(mid_pos) = rx_eval_seq(br, 0, pos, input, flags, caps, budget) {
                        if let Some(ci) = cap_idx
                            && *ci < caps.len()
                        {
                            caps[*ci] = Some(input[pos..mid_pos].iter().collect());
                        }
                        // Sıfır genişlikte sonsuz döngüyü önle (`(?:)*` vb.)
                        if mid_pos == pos && rep_count >= atom.min {
                            *caps = br_caps;
                            continue;
                        }
                        if let Some(end_p) = rx_eval_repeat(
                            seq,
                            atom_idx,
                            atom,
                            rep_count + 1,
                            mid_pos,
                            input,
                            flags,
                            caps,
                            budget,
                        ) {
                            return Some(end_p);
                        }
                    }
                    *caps = br_caps;
                }
            }
            _ => {}
        }
        *caps = saved_caps;
    }

    if !atom.lazy && rep_count >= atom.min {
        return rx_eval_seq(seq, atom_idx + 1, pos, input, flags, caps, budget);
    }
    None
}

fn rx_match_at(
    rx: &CompiledRx,
    input: &[char],
    start: usize,
) -> Option<(usize, Vec<Option<String>>)> {
    for br in &rx.branches {
        let mut caps = vec![None; rx.cap_count + 1];
        let mut budget = 200_000usize;
        if let Some(end_pos) = rx_eval_seq(br, 0, start, input, rx.flags, &mut caps, &mut budget) {
            caps[0] = Some(input[start..end_pos].iter().collect());
            return Some((end_pos, caps));
        }
    }
    None
}

fn regex_exec(pattern: &str, flags: &str, input: &str) -> Option<(usize, usize, Vec<Option<String>>)> {
    let rx = compile_rx(pattern, flags);
    let chars: Vec<char> = input.chars().collect();
    for start in 0..=chars.len() {
        if let Some((end, caps)) = rx_match_at(&rx, &chars, start) {
            return Some((start, end, caps));
        }
    }
    None
}

fn regex_test(pattern: &str, flags: &str, input: &str) -> bool {
    regex_exec(pattern, flags, input).is_some()
}

fn regex_find_all(
    pattern: &str,
    flags: &str,
    input: &str,
) -> Vec<(usize, usize, Vec<Option<String>>)> {
    let rx = compile_rx(pattern, flags);
    let chars: Vec<char> = input.chars().collect();
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos <= chars.len() {
        let mut found = None;
        for start in pos..=chars.len() {
            if let Some((end, caps)) = rx_match_at(&rx, &chars, start) {
                found = Some((start, end, caps));
                break;
            }
        }
        let Some((st, en, caps)) = found else {
            break;
        };
        out.push((st, en, caps));
        pos = if en > st { en } else { en + 1 };
    }
    out
}

fn expand_regex_replacement(repl: &str, caps: &[Option<String>]) -> String {
    let chars: Vec<char> = repl.chars().collect();
    let mut out = String::with_capacity(repl.len());
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '$' && i + 1 < chars.len() {
            match chars[i + 1] {
                '$' => {
                    out.push('$');
                    i += 2;
                    continue;
                }
                '&' => {
                    if let Some(full) = caps.first().and_then(|c| c.as_deref()) {
                        out.push_str(full);
                    }
                    i += 2;
                    continue;
                }
                d @ '1'..='9' => {
                    let gi = (d as usize) - ('0' as usize);
                    if let Some(val) = caps.get(gi).and_then(|c| c.as_deref()) {
                        out.push_str(val);
                    }
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn regex_replace(input: &str, pattern: &str, flags: &str, repl: &str, global: bool) -> String {
    let matches = if global {
        regex_find_all(pattern, flags, input)
    } else {
        regex_exec(pattern, flags, input).into_iter().collect()
    };
    if matches.is_empty() {
        return input.to_string();
    }
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::new();
    let mut cursor = 0usize;
    for (st, en, caps) in matches {
        if st >= cursor {
            out.extend(&chars[cursor..st]);
            out.push_str(&expand_regex_replacement(repl, &caps));
            cursor = en;
        }
    }
    if cursor < chars.len() {
        out.extend(&chars[cursor..]);
    }
    out
}

fn regex_split(input: &str, pattern: &str, flags: &str) -> Vec<String> {
    let matches = regex_find_all(pattern, flags, input);
    if matches.is_empty() {
        return vec![input.to_string()];
    }
    let chars: Vec<char> = input.chars().collect();
    let mut out = Vec::new();
    let mut cursor = 0usize;
    for (st, en, _) in matches {
        if st >= cursor {
            out.push(chars[cursor..st].iter().collect());
            cursor = en;
        }
    }
    out.push(chars[cursor..].iter().collect());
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

    #[test]
    fn test_v049_promise_catch_finally_date_math_ve_string() {
        let mut dom = anka_html::parse_html(
            r#"<body>
                <p id="p1"></p>
                <p id="p2"></p>
                <p id="p3"></p>
                <p id="iz"></p>
                <p id="net"></p>
                <p id="math"></p>
                <p id="date"></p>
                <p id="str"></p>
            </body>"#,
        );
        let mut js = JsRuntime::new();

        js.eval(
            r##"
            let iz = "";
            Promise.reject("AgReddi")
                .catch(e => "Y:" + e)
                .finally(() => { iz = iz + "F1"; })
                .then(v => { document.getElementById("p1").innerText = v; });

            Promise.resolve(5)
                .then(x => { throw new Error("Pat"); })
                .then(x => "atma")
                .catch(e => "H:" + e.message)
                .finally(() => { iz = iz + "|F2"; })
                .then(v => { document.getElementById("p2").innerText = v; });

            Promise.all([Promise.resolve(1), Promise.reject("Dur")])
                .then(x => "atma2", e => "T2:" + e)
                .then(v => { document.getElementById("p3").innerText = v; });

            fetch("http://127.0.0.1:1/yok")
                .then(r => r.text())
                .catch(e => "FNet:" + e.message)
                .finally(() => { iz = iz + "|F3"; document.getElementById("iz").innerText = iz; })
                .then(v => { document.getElementById("net").innerText = v; });

            let rnd = Math.random();
            let mathOk = (rnd >= 0 && rnd < 1)
                && Math.round(-1.5) == -1
                && Math.floor(4.9) == 4
                && Math.ceil(4.1) == 5
                && Math.abs(-9) == 9
                && Math.min(7, 2, 9) == 2
                && Math.max(7, 2, 9) == 9
                && Math.pow(2, 5) == 32
                && Math.sqrt(81) == 9
                && Math.sign(-42) == -1
                && Math.PI > 3.14;
            document.getElementById("math").innerText = "" + mathOk;

            let d = new Date("2026-06-15T14:30:45.250Z");
            let d0 = new Date(Date.UTC(2026, 0, 1, 0, 0, 0));
            let dateOk = Date.now() > 1700000000000
                && d.getUTCFullYear() == 2026
                && d.getUTCMonth() == 5
                && d.getUTCDate() == 15
                && d.getUTCHours() == 14
                && d.getUTCMinutes() == 30
                && d.getUTCSeconds() == 45
                && d.getUTCMilliseconds() == 250
                && d0.getUTCDay() == 4;
            document.getElementById("date").innerText = dateOk + "|" + d.toISOString() + "|" + JSON.stringify(d);

            let s1 = "  Merhaba Anka  ".trim().toLowerCase().replace("anka", "dunya");
            let s2 = "foo-bar-foo".replaceAll("foo", "baz");
            let s3 = "a,b,c".split(",").join("|");
            let s4 = "Telek";
            let strOk = s4.includes("el")
                && s4.startsWith("Te")
                && s4.endsWith("ek")
                && s4.indexOf("e") == 1
                && s4.lastIndexOf("e") == 3
                && s4.slice(1, 4) == "ele"
                && s4.slice(-2) == "ek"
                && s4.substring(4, 1) == "ele"
                && s4.charAt(0) == "T"
                && "42".padStart(4, "0") == "0042"
                && "a".repeat(3) == "aaa";
            document.getElementById("str").innerText = strOk + "|" + s1 + "|" + s2 + "|" + s3;
            "##,
            &mut dom,
        );

        assert_eq!(dom.find_by_id_mut("p1").unwrap().get_text(), "Y:AgReddi");
        assert_eq!(dom.find_by_id_mut("p2").unwrap().get_text(), "H:Pat");
        assert_eq!(dom.find_by_id_mut("p3").unwrap().get_text(), "T2:Dur");
        assert_eq!(dom.find_by_id_mut("math").unwrap().get_text(), "true");
        assert_eq!(
            dom.find_by_id_mut("date").unwrap().get_text(),
            "true|2026-06-15T14:30:45.250Z|\"2026-06-15T14:30:45.250Z\""
        );
        assert_eq!(
            dom.find_by_id_mut("str").unwrap().get_text(),
            "true|merhaba dunya|baz-bar-baz|a|b|c"
        );

        assert_eq!(js.pending_fetches.len(), 1);
        let t = js.pending_fetches.remove(0);
        let err_obj = JsValue::Object(BTreeMap::from([
            ("name".to_string(), JsValue::Str("TypeError".to_string())),
            ("message".to_string(), JsValue::Str("Baglanti yok".to_string())),
        ]));
        js.reject_fetch_task(&t, err_obj, &mut dom);
        assert_eq!(
            dom.find_by_id_mut("net").unwrap().get_text(),
            "FNet:Baglanti yok"
        );
        assert_eq!(dom.find_by_id_mut("iz").unwrap().get_text(), "F1|F2|F3");
    }

    #[test]
    fn test_v050_url_search_params_array_object_globals_ve_async_await() {
        let mut dom = parse_html(
            "<body><div id=\"glob\"></div><div id=\"arr\"></div><div id=\"obj\"></div><div id=\"url\"></div><div id=\"aw1\"></div><div id=\"aw2\"></div><div id=\"aw3\"></div></body>",
        );
        let mut js = JsRuntime::new();

        js.eval(
            r##"
            let enc = encodeURIComponent("Anka Tarayıcı=0.5");
            let globOk = parseInt("0xff") == 255
                && parseInt("42px", 10) == 42
                && parseFloat("3.25rem") == 3.25
                && isNaN("abc")
                && !isNaN("12")
                && isFinite(100)
                && Number("77") == 77
                && String(123) == "123"
                && !Boolean("")
                && decodeURIComponent(enc) == "Anka Tarayıcı=0.5";
            document.getElementById("glob").innerText = "" + globOk;

            let d = [10, 20, 30, 40, 20];
            let sum = d.reduce((acc, x) => acc + x, 0);
            let sl = d.slice(1, -1).join(",");
            let rem = d.splice(1, 2, 99);
            d.reverse();
            let arrOk = Array.isArray(d)
                && Array.from("ok").join("-") == "o-k"
                && sum == 120
                && sl == "20,30,40"
                && rem.join(",") == "20,30"
                && d.indexOf(99) == 2
                && [1, 2, 1].lastIndexOf(1) == 2
                && [1].concat([2, 3], 4).join("-") == "1-2-3-4";
            document.getElementById("arr").innerText = arrOk + "|" + d.join(",");

            let cfg = { surum: "0.5", aktif: true };
            let keys = Object.keys(cfg).join(",");
            let vals = Object.values(cfg).join(",");
            let ents = Object.entries(cfg).map(e => e[0] + "=" + e[1]).join(";");
            document.getElementById("obj").innerText = keys + "|" + vals + "|" + ents;

            let u = new URL("/ara?q=anka+v5&t=a&t=b#ust", "https://Ornek.COM:443/v1/x");
            let q1 = u.searchParams.get("q");
            let tall = u.searchParams.getAll("t").join(",");
            let hasT = u.searchParams.has("t");
            u.searchParams.set("sayfa", "2");
            u.searchParams.delete("t");
            let p2 = new URLSearchParams({ lang: "tr", mode: "oku" });
            document.getElementById("url").innerText =
                u.protocol + "|" + u.hostname + "|" + u.pathname + "|" + u.hash + "|" + q1 + "|" + tall + "|" + hasT + "|" + u.href + "|" + p2.toString();

            async function hizliKat(n) {
                let x = await Promise.resolve(n);
                return x * 2;
            }
            hizliKat(21).then(v => { document.getElementById("aw1").innerText = "" + v; });

            async function veriGetir(adres) {
                try {
                    let yanit = await (await fetch(adres)).json();
                    return "OK:" + yanit.ad;
                } catch (err) {
                    return "ERR:" + err.message;
                }
            }
            veriGetir("http://127.0.0.1:1/ok").then(v => { document.getElementById("aw2").innerText = v; });
            veriGetir("http://127.0.0.1:1/fail").then(v => { document.getElementById("aw3").innerText = v; });
            "##,
            &mut dom,
        );

        assert_eq!(dom.find_by_id_mut("glob").unwrap().get_text(), "true");
        assert_eq!(
            dom.find_by_id_mut("arr").unwrap().get_text(),
            "true|20,40,99,10"
        );
        assert_eq!(
            dom.find_by_id_mut("obj").unwrap().get_text(),
            "aktif,surum|true,0.5|aktif=true;surum=0.5"
        );
        assert_eq!(
            dom.find_by_id_mut("url").unwrap().get_text(),
            "https:|ornek.com|/ara|#ust|anka v5|a,b|true|https://ornek.com/ara?q=anka+v5&sayfa=2#ust|lang=tr&mode=oku"
        );
        assert_eq!(dom.find_by_id_mut("aw1").unwrap().get_text(), "42");

        assert_eq!(js.pending_fetches.len(), 2);
        let t_ok = js.pending_fetches.remove(0);
        let t_fail = js.pending_fetches.remove(0);
        js.resolve_promise(
            t_ok.promise_id,
            JsValue::FetchResponse {
                body: "{\"ad\":\"AnkaV5\"}".to_string(),
                status: 200,
                status_text: "OK".to_string(),
                ok: true,
            },
            &mut dom,
        );
        js.reject_fetch_task(&t_fail, JsValue::Str("Zaman asimi".to_string()), &mut dom);

        assert_eq!(dom.find_by_id_mut("aw2").unwrap().get_text(), "OK:AnkaV5");
        assert_eq!(
            dom.find_by_id_mut("aw3").unwrap().get_text(),
            "ERR:Zaman asimi"
        );
    }

    #[test]
    fn test_v051_template_literals_class_new_this_ve_abort_controller() {
        let mut dom = parse_html(
            "<body><div id=\"tpl\"></div><div id=\"cls\"></div><div id=\"abt1\"></div><div id=\"abt2\"></div></body>",
        );
        let mut js = JsRuntime::new();

        js.eval(
            r##"
            let isim = "Anka";
            let ver = 5 + 1;
            let mesaj = `Merhaba ${isim} v0.${ver} (${2 * 3})`;
            let tek = `${10 + 20}`;
            document.getElementById("tpl").innerText = mesaj + "|" + tek;

            class Arac {
                constructor(marka) {
                    this.marka = marka;
                }
                kimlik() {
                    return this.marka;
                }
            }
            class Tarayici extends Arac {
                constructor(marka, sayac) {
                    super(marka);
                    this.sayac = sayac;
                }
                artir(d) {
                    this.sayac = this.sayac + d;
                    return `${this.kimlik()}#${this.sayac}`;
                }
            }
            let t = new Tarayici("Telek", 10);
            let out1 = t.artir(5);
            let out2 = t.artir(2);
            document.getElementById("cls").innerText = out1 + "|" + out2 + "|" + t.marka + "|" + t.sayac;

            let c1 = new AbortController();
            let s1 = c1.signal;
            fetch("http://127.0.0.1:1/iptal-edilecek", { signal: s1 })
                .catch(e => { document.getElementById("abt1").innerText = e.name + ":" + s1.aborted; });
            c1.abort();

            let c2 = new AbortController();
            c2.abort("OzelIptal");
            fetch("http://127.0.0.1:1/zaten-iptal", { signal: c2.signal })
                .catch(e => { document.getElementById("abt2").innerText = c2.signal.aborted + "|" + e.message; });
            "##,
            &mut dom,
        );

        assert_eq!(
            dom.find_by_id_mut("tpl").unwrap().get_text(),
            "Merhaba Anka v0.6 (6)|30"
        );
        assert_eq!(
            dom.find_by_id_mut("cls").unwrap().get_text(),
            "Telek#15|Telek#17|Telek|17"
        );
        assert_eq!(
            dom.find_by_id_mut("abt1").unwrap().get_text(),
            "AbortError:true"
        );
        assert_eq!(
            dom.find_by_id_mut("abt2").unwrap().get_text(),
            "true|OzelIptal"
        );
        assert!(js.pending_fetches.is_empty());
    }

    #[test]
    fn test_v052_for_of_destructuring_spread_dataset_ve_web_api() {
        let mut dom = parse_html(
            r##"<body>
                <div id="kutu" data-user-id="7" data-card-theme="koyu"></div>
                <form id="frm"><input name="ad" value="Anka"><select name="mod"><option value="hizli" selected>Hizli</option></select></form>
                <section id="hedef">Hedef</section>
                <div id="out1"></div>
                <div id="out2"></div>
                <div id="out3"></div>
                <div id="out4"></div>
            </body>"##,
        );
        let mut js = JsRuntime::new();
        js.page_url = "https://anka.local/sayfa?v=1#bas".to_string();

        js.eval(
            r##"
            const kutu = document.getElementById("kutu");
            const ds = kutu.dataset;
            ds.aktifMod = "evet";
            kutu.dataset.userId = "42";
            const dsAnahtarlar = Object.keys(kutu.dataset).join(",");

            const { userId: uid, cardTheme, eksik = "varsayilan", ...digerDs } = kutu.dataset;
            let [a, b, ...kalan] = [10, 20, 30, 40];
            [a, b] = [b, a];

            function birlestir({ on = "Anka", surum }, ...parcalar) {
                return `${on}-${surum}:${parcalar.join("+")}`;
            }
            const kisim = { surum: "0.5.2" };
            const temel = { on: "Motor", mod: "eski" };
            const birlesik = { ...temel, ...kisim, mod: "yeni" };

            const s = new Set([1, 2, 2]);
            s.add(3).add(4);
            s.delete(1);
            const setDizi = [...s, 9];

            const m = new Map([["tr", "Turkce"]]);
            m.set("en", "Ingilizce").set("tr", "TR");
            let mTop = [];
            for (const [k, v] of m) {
                mTop.push(`${k}=${v}`);
            }
            const ob = Object.fromEntries(m);

            let inKeys = [];
            for (const anahtar in { alpha: 1, beta: 2 }) {
                inKeys.push(anahtar);
            }

            const fd = new FormData(document.getElementById("frm"));
            fd.append("surum", "052");
            const hdr = new Headers({ "Content-Type": "application/json" });
            hdr.append("Accept", "application/json");
            hdr.append("accept", "text/plain");
            const req = new Request("https://anka.local/api", {
                method: "POST",
                headers: hdr,
                body: fd,
            });
            fetch(req);
            const resp = Response.json({ tamam: true }, { status: 201 });
            const respJson = resp.json();

            const urlYolu = `${document.location.pathname}|${location.hash}`;
            history.pushState({}, "", "/yeni-yol?ok=1#son");
            const yeniYol = `${window.location.pathname}|${location.hash}`;
            window.scrollTo({ top: 320 });
            document.getElementById("hedef").scrollIntoView({ behavior: "smooth" });

            document.getElementById("out1").innerText =
                `${uid}|${cardTheme}|${eksik}|${a},${b}|${kalan.join(",")}|${dsAnahtarlar}`;
            document.getElementById("out2").innerText =
                `${birlestir(birlesik, ...setDizi)}|${birlesik.mod}`;
            document.getElementById("out3").innerText =
                `${m.size}|${mTop.join(";")}|${ob.tr}|${inKeys.join(",")}|${Array.from(s).join(",")}`;
            document.getElementById("out4").innerText =
                `${fd.get("ad")}|${fd.get("mod")}|${hdr.get("Accept")}|${resp.status}|${resp.ok}|${respJson.tamam}|${urlYolu}->${yeniYol}`;
            "##,
            &mut dom,
        );

        assert_eq!(
            dom.find_by_id_mut("kutu").unwrap().get_attribute("data-user-id"),
            Some("42")
        );
        assert_eq!(
            dom.find_by_id_mut("kutu").unwrap().get_attribute("data-aktif-mod"),
            Some("evet")
        );
        assert_eq!(
            dom.find_by_id_mut("out1").unwrap().get_text(),
            "42|koyu|varsayilan|20,10|30,40|aktifMod,cardTheme,userId"
        );
        assert_eq!(
            dom.find_by_id_mut("out2").unwrap().get_text(),
            "Motor-0.5.2:2+3+4+9|yeni"
        );
        assert_eq!(
            dom.find_by_id_mut("out3").unwrap().get_text(),
            "2|tr=TR;en=Ingilizce|TR|alpha,beta|2,3,4"
        );
        assert_eq!(
            dom.find_by_id_mut("out4").unwrap().get_text(),
            "Anka|hizli|application/json, text/plain|201|true|true|/sayfa|#bas->/yeni-yol|#son"
        );
        assert_eq!(js.pending_fetches.len(), 1);
        assert_eq!(js.pending_fetches[0].url, "https://anka.local/api");
        assert_eq!(js.pending_fetches[0].method, "POST");
        assert_eq!(
            js.pending_fetches[0].body.as_deref(),
            Some("ad=Anka&mod=hizli&surum=052")
        );
        assert_eq!(
            js.pending_history_url.as_deref(),
            Some("https://anka.local/yeni-yol?ok=1#son")
        );
        assert_eq!(js.pending_scroll_y, Some(320));
        assert_eq!(js.pending_scroll_target.as_deref(), Some("hedef"));
    }

    #[test]
    fn test_v053_promise_race_allsettled_sort_flat_regex_ve_raf() {
        let mut js = JsRuntime::new();
        let mut dom = parse_html(
            "<html><body><p id=\"p\">-</p><p id=\"a\">-</p><p id=\"r\">-</p><p id=\"f\">-</p></body></html>",
        );

        let p_fast = js.alloc_promise();
        let p_slow = js.alloc_promise();
        let p_fail = js.alloc_promise();
        js.variables.insert("pFast".to_string(), JsValue::Promise(p_fast));
        js.variables.insert("pSlow".to_string(), JsValue::Promise(p_slow));
        js.variables.insert("pFail".to_string(), JsValue::Promise(p_fail));

        js.eval(
            r##"
            Promise.race([pFast, pSlow]).then(v => {
                document.getElementById("p").innerText = "race:" + v;
            });
            Promise.allSettled([Promise.resolve("ok"), pFail]).then(sonuclar => {
                document.getElementById("a").innerText =
                    sonuclar.map(r => r.status == "fulfilled" ? r.value : r.reason).join("|");
            });

            const sayilar = [10, 2, 30, 5];
            sayilar.sort((a, b) => a - b);
            const lex = [10, 2, 30].sort().join(",");
            const icice = [1, [2, [3, 4]]].flat(2);
            const cift = [1, 2, 3].flatMap(x => [x, x * 10]);

            const bol = 20 / 4;
            const re = /anka-(\d+)/gi;
            const tarihRe = new RegExp("^(\\d{4})-(\\d{2})$");
            const metin = "Anka-10 ve ANKA-25";
            const eslesen = metin.match(re);
            const degisen = "2026-12".replace(tarihRe, "$2/$1");
            const parcali = "a,  b , c".split(/\s*,\s*/).join("+");
            const testOk = re.test("anka-99") && !re.test("tarayici");

            const rafId = requestAnimationFrame(ts => {
                document.getElementById("f").innerText = "raf:" + (ts > 0 && performance.now() >= ts);
            });
            const iptalId = requestAnimationFrame(() => {
                document.getElementById("f").innerText = "IPTAL_EDILMELIYDI";
            });
            cancelAnimationFrame(iptalId);

            document.getElementById("r").innerText =
                `${sayilar.join(",")}|${lex}|${icice.join(",")}|${cift.join(",")}|${bol}|${eslesen.join("+")}|${degisen}|${parcali}|${testOk}|${rafId > 0}`;
            "##,
            &mut dom,
        );

        js.resolve_promise(p_fast, JsValue::Str("birinci".to_string()), &mut dom);
        js.resolve_promise(p_slow, JsValue::Str("ikinci".to_string()), &mut dom);
        js.reject_promise(p_fail, JsValue::Str("hata42".to_string()), &mut dom);
        js.tick_timers(&mut dom, 16);

        assert_eq!(
            dom.find_by_id_mut("p").unwrap().get_text(),
            "race:birinci"
        );
        assert_eq!(
            dom.find_by_id_mut("a").unwrap().get_text(),
            "ok|hata42"
        );
        assert_eq!(
            dom.find_by_id_mut("r").unwrap().get_text(),
            "2,5,10,30|10,2,30|1,2,3,4|1,10,2,20,3,30|5|Anka-10+ANKA-25|12/2026|a+b+c|true|true"
        );
        assert_eq!(
            dom.find_by_id_mut("f").unwrap().get_text(),
            "raf:true"
        );
    }

    #[test]
    fn test_v054_iife_closure_fragment_assign_ve_findindex() {
        let mut js = JsRuntime::new();
        let mut dom = parse_html(
            "<html><body><ul id=\"liste\"><li id=\"eski\">Eski</li></ul><p id=\"out\">-</p></body></html>",
        );

        js.eval(
            r##"
            const iife1 = (function(x) {
                let y = x * 3;
                return y + 1;
            })(4);
            const iife2 = (function adli(v) {
                return v + "!";
            })("Anka");
            const iife3 = (function(k) { return k - 1; }(10));
            const iifeArrow = ((a, b) => a * b)(6, 7);

            function sayacYap(baslangic) {
                let n = baslangic;
                return function(artis) {
                    n = n + (artis || 1);
                    return n;
                };
            }
            const s1 = sayacYap(10);
            const s2 = sayacYap(100);
            const c1a = s1(1);
            const c1b = s1(5);
            const c2a = s2(2);
            const c1c = s1();

            const cfg = { port: 8080, mod: "eski" };
            const retCfg = Object.assign(cfg, { mod: "yeni", tls: true }, { versiyon: "0.5.4" });
            const clonedCfg = Object.assign({}, { a: 1 }, { b: 2, a: 9 });

            const liste = document.getElementById("liste");
            const frag = document.createDocumentFragment();
            const liA = document.createElement("li");
            liA.innerText = "A";
            const liB = document.createElement("li");
            liB.innerText = "B";
            frag.appendChild(liA);
            frag.appendChild(liB);
            liste.appendChild(frag);

            const fragBas = document.createDocumentFragment();
            const liSifir = document.createElement("li");
            liSifir.innerText = "0";
            fragBas.appendChild(liSifir);
            liste.insertBefore(fragBas, document.getElementById("eski"));

            const arr = [10, 25, 30, 25, 40];
            const fi = arr.findIndex(x => x > 26);
            const fiYok = arr.findIndex(x => x > 99);
            const li = arr.lastIndexOf(25);

            document.getElementById("out").innerText =
                `${iife1}|${iife2}|${iife3}|${iifeArrow}|${c1a},${c1b},${c2a},${c1c}|${cfg.mod}-${retCfg.tls}-${cfg.versiyon}-${clonedCfg.a}:${clonedCfg.b}|${fi}/${fiYok}/${li}`;
            "##,
            &mut dom,
        );

        assert_eq!(
            dom.find_by_id_mut("out").unwrap().get_text(),
            "13|Anka!|9|42|11,16,102,17|yeni-true-0.5.4-9:2|2/-1/3"
        );
        let items: Vec<String> = dom
            .find_by_id_mut("liste")
            .unwrap()
            .children
            .iter()
            .map(|c| c.get_text())
            .collect();
        assert_eq!(items, vec!["0", "Eski", "A", "B"]);
    }

    #[test]
    fn test_v055_custom_event_bubbling_mutation_observer_ve_structured_clone() {
        let mut dom = DomNode::element("body");
        let mut container = DomNode::element("div");
        container.set_attribute("id", "kapsayici");
        let mut child = DomNode::element("button");
        child.set_attribute("id", "dugme");
        container.children.push(child);
        let mut out = DomNode::element("p");
        out.set_attribute("id", "cikti");
        dom.children.push(container);
        dom.children.push(out);

        let mut js = JsRuntime::new();
        js.eval(
            r##"
            const kapsayici = document.getElementById("kapsayici");
            const dugme = document.getElementById("dugme");
            const izler = [];

            const ilkDinleyici = e => {
                izler.push("dugme1:" + e.detail.kod);
                e.preventDefault();
            };
            const silinen = e => izler.push("SILINMIS_OLMALI");
            dugme.addEventListener("ozel", ilkDinleyici);
            dugme.addEventListener("ozel", silinen);
            dugme.removeEventListener("ozel", silinen);

            kapsayici.addEventListener("ozel", e => {
                izler.push("bubble:" + e.detail.kod + ":" + e.defaultPrevented);
            });
            document.addEventListener("ozel", () => izler.push("doc"));

            const ev = new CustomEvent("ozel", {
                detail: { kod: 55 },
                bubbles: true,
                cancelable: true
            });
            const varsayilanDevam = dugme.dispatchEvent(ev);

            // stopPropagation alt agactan dokumana kabarciklanmayi kesmeli:
            const durBtn = document.createElement("span");
            kapsayici.appendChild(durBtn);
            durBtn.addEventListener("dur", e => {
                izler.push("dur_hedef");
                e.stopPropagation();
            });
            kapsayici.addEventListener("dur", () => izler.push("KABARCIK_DURMALI"));
            durBtn.dispatchEvent(new Event("dur", { bubbles: true }));

            // MutationObserver (childList + attributes + attributeOldValue + subtree + takeRecords):
            const mutKayit = [];
            const obs = new MutationObserver((records) => {
                records.forEach(r => {
                    mutKayit.push(r.type + ":" + (r.attributeName || r.addedNodes.length) + ":" + (r.oldValue || ""));
                });
            });
            obs.observe(kapsayici, {
                childList: true,
                attributes: true,
                attributeOldValue: true,
                subtree: true
            });

            dugme.setAttribute("data-durum", "aktif");
            dugme.setAttribute("data-durum", "guncel");
            const yeniP = document.createElement("p");
            kapsayici.appendChild(yeniP);
            const elleAlinan = obs.takeRecords();
            elleAlinan.forEach(r => {
                mutKayit.push("take:" + r.type + ":" + (r.attributeName || r.addedNodes.length) + ":" + (r.oldValue || ""));
            });
            yeniP.remove();
            obs.disconnect();
            dugme.setAttribute("data-durum", "yoksay");

            // structuredClone & Error.stack:
            const orij = { ic: { dizi: [1, 2], etiket: "a" } };
            const kopya = structuredClone(orij);
            kopya.ic.dizi.push(3);
            kopya.ic.etiket = "b";

            function icHata() {
                return new Error("YiginTesti");
            }
            function disCagir() {
                return icHata();
            }
            const err = disCagir();

            document.getElementById("cikti").innerText =
                izler.join(">")
                + "|" + varsayilanDevam
                + "|" + (orij.ic.dizi.length == 2 && kopya.ic.dizi.length == 3 && orij.ic.etiket == "a")
                + "|" + err.message
                + "|" + (err.stack.includes("icHata") && err.stack.includes("disCagir"))
                + "|" + mutKayit.join(",");
            "##,
            &mut dom,
        );

        let cikti = dom.find_by_id_mut("cikti").unwrap().get_text();
        assert!(
            cikti.starts_with("dugme1:55>bubble:55:true>doc>dur_hedef|false|true|YiginTesti|true|"),
            "beklenmeyen cikti: {cikti}"
        );
        assert!(
            cikti.contains("take:attributes:data-durum:")
                && cikti.contains("take:attributes:data-durum:aktif")
                && cikti.contains("take:childList:1:")
                && !cikti.contains("SILINMIS_OLMALI")
                && !cikti.contains("KABARCIK_DURMALI")
                && !cikti.contains("yoksay"),
            "mutasyon kayitlari beklenenden farkli: {cikti}"
        );
        // disconnect oncesi flush bekleyen silme kaydinin da temiz oldugunu dogrula (disconnect temizlemis olmali)
    }

    #[test]
    fn test_v060_canvas_2d_ve_websocket_eventsource() {
        use crate::realtime::{JsRealtimeBridge, RealtimeEventKind};

        struct MockRtBridge {
            sent: Arc<Mutex<Vec<String>>>,
            ws_ev: Vec<(u64, RealtimeEventKind)>,
            sse_ev: Vec<(u64, RealtimeEventKind)>,
            ws_state: u16,
            sse_state: u16,
        }
        impl JsRealtimeBridge for MockRtBridge {
            fn ws_connect(&mut self, _url: &str, _protocols: &[String]) -> Result<u64, String> {
                self.ws_state = 1;
                self.ws_ev.push((
                    10,
                    RealtimeEventKind::Open {
                        protocol: "anka-ws".to_string(),
                    },
                ));
                Ok(10)
            }
            fn ws_send(&mut self, _id: u64, text: &str) -> bool {
                self.sent.lock().unwrap().push(text.to_string());
                self.ws_ev.push((
                    10,
                    RealtimeEventKind::Message {
                        event_type: "message".to_string(),
                        data: format!("echo:{text}"),
                        last_event_id: String::new(),
                    },
                ));
                true
            }
            fn ws_close(&mut self, _id: u64, code: Option<u16>, reason: &str) {
                self.ws_state = 3;
                self.ws_ev.push((
                    10,
                    RealtimeEventKind::Close {
                        code: code.unwrap_or(1000),
                        reason: reason.to_string(),
                    },
                ));
            }
            fn ws_ready_state(&self, _id: u64) -> u16 {
                self.ws_state
            }
            fn ws_drain(&mut self) -> Vec<(u64, RealtimeEventKind)> {
                std::mem::take(&mut self.ws_ev)
            }
            fn sse_connect(&mut self, _url: &str, _last_id: Option<&str>) -> Result<u64, String> {
                self.sse_state = 1;
                self.sse_ev.push((
                    20,
                    RealtimeEventKind::Message {
                        event_type: "skor".to_string(),
                        data: "99".to_string(),
                        last_event_id: "7".to_string(),
                    },
                ));
                self.sse_ev.push((
                    20,
                    RealtimeEventKind::Message {
                        event_type: "message".to_string(),
                        data: "hazir".to_string(),
                        last_event_id: "8".to_string(),
                    },
                ));
                Ok(20)
            }
            fn sse_close(&mut self, _id: u64) {
                self.sse_state = 2;
            }
            fn sse_ready_state(&self, _id: u64) -> u16 {
                self.sse_state
            }
            fn sse_drain(&mut self) -> Vec<(u64, RealtimeEventKind)> {
                std::mem::take(&mut self.sse_ev)
            }
        }

        let sent_log = Arc::new(Mutex::new(Vec::new()));
        let mut dom = anka_html::parse_html(
            r#"<html><body><canvas id="tuval" width="120" height="80">Desteklenmiyor</canvas><p id="cikti"></p></body></html>"#,
        );
        let mut js = JsRuntime::new();
        js.set_realtime_bridge(Box::new(MockRtBridge {
            sent: Arc::clone(&sent_log),
            ws_ev: Vec::new(),
            sse_ev: Vec::new(),
            ws_state: 0,
            sse_state: 0,
        }));

        js.eval(
            r##"
            const c = document.getElementById("tuval");
            const ctx = c.getContext("2d");
            const grd = ctx.createLinearGradient(0, 0, 120, 0);
            grd.addColorStop(0, "#2563eb");
            grd.addColorStop(1, "#16a34a");
            ctx.fillStyle = grd;
            ctx.fillRect(0, 0, 100, 50);

            ctx.save();
            ctx.translate(60, 40);
            ctx.rotate(0.5);
            ctx.fillStyle = "#ef4444";
            ctx.fillRect(-10, -10, 20, 20);
            ctx.restore();

            ctx.beginPath();
            ctx.strokeStyle = "#0f172a";
            ctx.lineWidth = 2;
            ctx.arc(90, 60, 14, 0, 6.28, false);
            ctx.stroke();

            ctx.font = "14px sans-serif";
            ctx.fillStyle = "#ffffff";
            ctx.fillText("ANKA", 12, 30);

            const dataUri = c.toDataURL();
            const durum = [];

            const ws = new WebSocket("ws://anka.local/live", "anka-ws");
            ws.onopen = function(ev) {
                durum.push("ws_open:" + ws.readyState + ":" + ws.protocol);
                ws.send("selam");
            };
            ws.addEventListener("message", function(ev) {
                durum.push("ws_msg:" + ev.data);
                ws.close(1000, "tamam");
            });
            ws.onclose = function(ev) {
                durum.push("ws_close:" + ev.code + ":" + ev.wasClean + ":" + WebSocket.CLOSED);
            };

            const sse = new EventSource("http://anka.local/olaylar");
            sse.addEventListener("skor", function(ev) {
                durum.push("sse_skor:" + ev.data + "#" + ev.lastEventId);
            });
            sse.onmessage = function(ev) {
                durum.push("sse_msg:" + ev.data);
            };
            document.getElementById("cikti").innerText = (dataUri.startsWith("data:image/bmp;base64,")) + "|" + c.width + "x" + c.height;
            "##,
            &mut dom,
        );

        // BMP Data URI ve piksel çizimlerini kontrol et:
        let init_out = dom.find_by_id_mut("cikti").unwrap().get_text();
        assert_eq!(init_out, "true|120x80");
        let snaps = js.snapshot_canvases();
        let (cw, ch, rgba) = snaps.values().next().unwrap();
        assert_eq!((*cw, *ch), (120, 80));
        // (2, 2) gradyanın sol başlangıcı maviye yakın ve opak olmalı, (118, 78) şeffaf (0) kalmalı:
        let idx_top = (2 * 120 + 2) * 4;
        assert_eq!(rgba[idx_top + 3], 255);
        assert!(rgba[idx_top + 2] > rgba[idx_top]);
        let idx_empty = (78 * 120 + 118) * 4;
        assert_eq!(rgba[idx_empty + 3], 0);

        // Gerçek zamanlı WebSocket & EventSource olay turları:
        js.tick_timers(&mut dom, 10);
        js.tick_timers(&mut dom, 10);
        js.tick_timers(&mut dom, 10);
        js.eval(
            r#"document.getElementById("cikti").innerText = durum.join("|");"#,
            &mut dom,
        );
        let rt_out = dom.find_by_id_mut("cikti").unwrap().get_text();
        assert!(rt_out.contains("ws_open:1:anka-ws"), "cikti: {rt_out}");
        assert!(rt_out.contains("ws_msg:echo:selam"), "cikti: {rt_out}");
        assert!(rt_out.contains("ws_close:1000:true:3"), "cikti: {rt_out}");
        assert!(rt_out.contains("sse_skor:99#7"), "cikti: {rt_out}");
        assert!(rt_out.contains("sse_msg:hazir"), "cikti: {rt_out}");
        assert_eq!(sent_log.lock().unwrap().as_slice(), ["selam"]);

        // Resize (<canvas>.width = 64) yüzeyi sıfırlamalı:
        js.eval(r#"document.getElementById("tuval").width = 64;"#, &mut dom);
        let snaps2 = js.snapshot_canvases();
        let (cw2, ch2, rgba2) = snaps2.values().next().unwrap();
        assert_eq!((*cw2, *ch2), (64, 80));
        assert!(rgba2.iter().all(|&b| b == 0));
    }

    #[test]
    fn test_v070_canvas_ellipse_drawimage_ve_media_api() {
        // 1) WAV süre ayrıştırıcı (byte_rate = 16000 B/s, data = 8000 B => 500 ms)
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36u32 + 8000).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // mono
        wav.extend_from_slice(&8000u32.to_le_bytes()); // sample rate
        wav.extend_from_slice(&16000u32.to_le_bytes()); // byte rate
        wav.extend_from_slice(&2u16.to_le_bytes()); // block align
        wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&8000u32.to_le_bytes());
        assert_eq!(parse_wav_duration_ms(&wav), Some(500));

        // 2) Canvas 2D: globalAlpha + ellipse + drawImage(canvas & img) + <audio> JS API
        let mut dom = parse_html(
            r##"
            <html><body>
                <canvas id="kaynak" width="20" height="20"></canvas>
                <canvas id="hedef" width="80" height="80"></canvas>
                <img id="simge" src="http://anka.local/ikon.png" width="4" height="4">
                <audio id="ses" src="http://anka.local/bip.wav" data-anka-media-dur="500"></audio>
                <div id="rapor"></div>
            </body></html>
            "##,
        );
        let mut js = JsRuntime::new();
        // 4x4 yeşil simge pikseli kaydet:
        let green_img = [16u8, 185, 129, 255].repeat(16);
        js.register_image_pixels("http://anka.local/ikon.png", 4, 4, green_img);

        js.eval(
            r##"
            const s = document.getElementById("kaynak");
            const sctx = s.getContext("2d");
            sctx.fillStyle = "#2563eb";
            sctx.fillRect(0, 0, 20, 20);

            const d = document.getElementById("hedef");
            const dctx = d.getContext("2d");
            dctx.globalAlpha = 0.5;
            dctx.drawImage(s, 0, 0, 10, 10, 4, 4, 16, 16);
            dctx.drawImage(document.getElementById("simge"), 30, 4, 8, 8);
            dctx.globalAlpha = 1.0;
            dctx.beginPath();
            dctx.fillStyle = "#dc2626";
            dctx.ellipse(55, 55, 16, 8, 0.25, 0, 6.283, false);
            dctx.fill();

            const a = document.getElementById("ses");
            const evs = [];
            a.addEventListener("play", function() { evs.push("play"); });
            a.addEventListener("timeupdate", function() { evs.push("t=" + Math.round(a.currentTime * 1000)); });
            a.addEventListener("ended", function() { evs.push("ended"); });
            a.volume = 0.4;
            a.muted = true;
            a.play();
            document.getElementById("rapor").innerText = a.paused + "|" + a.muted + "|" + a.duration + "|" + a.volume + "|" + document.getElementById("simge").width;
            "##,
            &mut dom,
        );

        assert_eq!(
            dom.find_by_id_mut("rapor").unwrap().get_text(),
            "false|true|0.5|0.4|4"
        );
        assert!(js.has_pending_async());

        // Hedef tuval piksellerini doğrula:
        let hedef_cid = dom
            .find_by_id_mut("hedef")
            .unwrap()
            .get_attribute("data-anka-canvas")
            .unwrap()
            .to_string();
        let (hw, _, rgba) = js.get_canvas_bitmap(&hedef_cid).unwrap();
        // (10, 10) globalAlpha = 0.5 ile drawImage(kaynak): alfa ~128 ve mavi kanal baskın
        let px_draw = ((10 * hw + 10) * 4) as usize;
        assert!(rgba[px_draw + 3] > 100 && rgba[px_draw + 3] < 160);
        assert!(rgba[px_draw + 2] > rgba[px_draw]);
        // (34, 8) img'den drawImage: yeşil kanal baskın
        let px_img = ((8 * hw + 34) * 4) as usize;
        assert!(rgba[px_img + 1] > rgba[px_img] && rgba[px_img + 3] > 100);
        // (55, 55) ellipse içi: kırmızı kanal baskın ve opak
        let px_el = ((55 * hw + 55) * 4) as usize;
        assert!(rgba[px_el] > 180 && rgba[px_el + 3] == 255);

        // Zamanlayıcı ilerlet -> timeupdate & ended
        js.tick_timers(&mut dom, 300);
        js.tick_timers(&mut dom, 250);
        js.eval(
            r#"document.getElementById("rapor").innerText = document.getElementById("ses").ended + "|" + document.getElementById("ses").paused + "|" + evs.join(",");"#,
            &mut dom,
        );
        let r2 = dom.find_by_id_mut("rapor").unwrap().get_text();
        assert!(r2.starts_with("true|true|"), "rapor: {r2}");
        assert!(r2.contains("ended"), "rapor: {r2}");

        // Arayüz kontrol çubuğu toggle testi:
        let media_ref = dom
            .find_by_id_mut("ses")
            .unwrap()
            .get_attribute("id")
            .unwrap()
            .to_string();
        assert!(js.toggle_media_play(&mut dom, &media_ref));
        assert!(!js.toggle_media_mute(&mut dom, &media_ref));
    }

    #[test]
    fn test_v070_domparser_textcodec_crypto_ve_broadcast_channel() {
        let mut dom = parse_html(r##"<html><body><div id="out"></div></body></html>"##);
        let mut js = JsRuntime::new();
        js.page_url = "http://anka.local/sekme-a".to_string();

        js.eval(
            r##"
            // 1) DOMParser
            const parser = new DOMParser();
            const doc = parser.parseFromString("<section><h2 id='baslik'>Anka Veri</h2><p class='ozet'>Saf Rust</p></section>", "text/html");
            const baslik = doc.getElementById("baslik").innerText;
            const ozet = doc.querySelector(".ozet").innerText;
            const toplamP = doc.getElementsByTagName("p").length;

            // 2) TextEncoder / TextDecoder (Türkçe UTF-8 gidiş-dönüş)
            const enc = new TextEncoder();
            const bytes = enc.encode("Şişli Güneş");
            const dec = new TextDecoder("utf-8");
            const geri = dec.decode(bytes);

            // 3) crypto.getRandomValues & crypto.randomUUID
            const nonce = new Uint8Array(16);
            crypto.getRandomValues(nonce);
            const uuid = crypto.randomUUID();
            const uuidValid = uuid.length === 36 && uuid.split("-").length === 5;

            // 4) BroadcastChannel aynı sekme + bekleyen sekmeler arası yayın
            const bc1 = new BroadcastChannel("anka_senkron");
            const bc2 = new BroadcastChannel("anka_senkron");
            const alinan = [];
            bc2.onmessage = function(ev) {
                alinan.push("on:" + ev.data.konu);
            };
            bc2.addEventListener("message", function(ev) {
                alinan.push("ev:" + ev.data.sayi);
            });
            bc1.postMessage({ konu: "guncelle", sayi: 7 });

            document.getElementById("out").innerText =
                baslik + "|" + ozet + "|" + toplamP + "|" + geri + "|" + bytes.length + "|" + nonce.length + "|" + uuidValid + "|" + bc1.name + "|" + alinan.join(",");
            "##,
            &mut dom,
        );

        let txt = dom.find_by_id_mut("out").unwrap().get_text();
        assert!(txt.starts_with("Anka Veri|Saf Rust|1|Şişli Güneş|"), "txt: {txt}");
        assert!(txt.contains("|16|true|anka_senkron|on:guncelle,ev:7"), "txt: {txt}");

        // Çıkış kuyruğu başka bir sekmenin JsRuntime'ına teslim edilebilmeli:
        let queued = js.drain_outgoing_broadcasts();
        assert_eq!(queued.len(), 1);
        assert_eq!(queued[0].0, "anka_senkron");

        let mut dom_b = parse_html(r##"<html><body><div id="b_out"></div></body></html>"##);
        let mut js_b = JsRuntime::new();
        js_b.page_url = "http://anka.local/sekme-b".to_string();
        js_b.eval(
            r##"
            const rx = new BroadcastChannel("anka_senkron");
            rx.onmessage = function(ev) {
                document.getElementById("b_out").innerText = ev.data.konu + "#" + ev.data.sayi + "@" + ev.origin;
            };
            "##,
            &mut dom_b,
        );
        let delivered = js_b.deliver_broadcast(
            &queued[0].0,
            &queued[0].1,
            "http://anka.local",
            &mut dom_b,
        );
        assert_eq!(delivered, 1);
        assert_eq!(
            dom_b.find_by_id_mut("b_out").unwrap().get_text(),
            "guncelle#7@http://anka.local"
        );
    }

    #[test]
    fn test_queue_microtask_yurutme() {
        let mut dom = parse_html(r##"<html><body><div id="out"></div></body></html>"##);
        let mut js = JsRuntime::new();
        js.eval(
            r##"
            const el = document.getElementById("out");
            const ret = queueMicrotask(function() {
                el.innerText = el.innerText + "mikro:" + typeof ret;
            });
            el.innerText = "senkron-";
            "##,
            &mut dom,
        );
        assert!(js.has_pending_async());
        js.tick_timers(&mut dom, 0);
        assert_eq!(
            dom.find_by_id_mut("out").unwrap().get_text(),
            "senkron-mikro:undefined"
        );
    }
}
