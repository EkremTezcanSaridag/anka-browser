// Anka Browser - Gerçek Zamanlı Ağ API'leri Köprüsü (`WebSocket` & `EventSource`)
// `anka-js` üçüncü parti crate veya `anka-net` döngüsel bağımlılığı olmadan soyut
// `JsRealtimeBridge` üzerinden `anka-net`'in `WsClient` / `SseClient` motoruna bağlanır.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use crate::JsValue;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RealtimeEventKind {
    Open {
        protocol: String,
    },
    Message {
        event_type: String,
        data: String,
        last_event_id: String,
    },
    Close {
        code: u16,
        reason: String,
    },
    Error(String),
}

pub trait JsRealtimeBridge: Send {
    fn ws_connect(&mut self, url: &str, protocols: &[String]) -> Result<u64, String>;
    fn ws_send(&mut self, conn_id: u64, text: &str) -> bool;
    fn ws_close(&mut self, conn_id: u64, code: Option<u16>, reason: &str);
    fn ws_ready_state(&self, conn_id: u64) -> u16;
    fn ws_drain(&mut self) -> Vec<(u64, RealtimeEventKind)>;

    fn sse_connect(&mut self, url: &str, last_event_id: Option<&str>) -> Result<u64, String>;
    fn sse_close(&mut self, conn_id: u64);
    fn sse_ready_state(&self, conn_id: u64) -> u16;
    fn sse_drain(&mut self) -> Vec<(u64, RealtimeEventKind)>;
}

#[derive(Clone, Default)]
pub(crate) struct RealtimeBridgeSlot(pub Option<Arc<Mutex<Box<dyn JsRealtimeBridge>>>>);

impl std::fmt::Debug for RealtimeBridgeSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RealtimeBridgeSlot")
            .field("connected", &self.0.is_some())
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RealtimeKind {
    WebSocket,
    EventSource,
}

#[derive(Debug, Clone)]
pub(crate) struct RealtimeHandle {
    pub js_id: u64,
    pub bridge_id: u64,
    pub kind: RealtimeKind,
    pub url: String,
    pub protocol: String,
    pub ready_state: u16,
    pub onopen: Option<JsValue>,
    pub onmessage: Option<JsValue>,
    pub onclose: Option<JsValue>,
    pub onerror: Option<JsValue>,
    pub listeners: Vec<(String, JsValue)>,
}

impl RealtimeHandle {
    pub fn build_js_object(&self) -> JsValue {
        let mut m = BTreeMap::new();
        match self.kind {
            RealtimeKind::WebSocket => {
                m.insert("__ws_id".to_string(), JsValue::Number(self.js_id as f64));
                m.insert("protocol".to_string(), JsValue::Str(self.protocol.clone()));
                m.insert("bufferedAmount".to_string(), JsValue::Number(0.0));
                m.insert("binaryType".to_string(), JsValue::Str("blob".to_string()));
                m.insert("CONNECTING".to_string(), JsValue::Number(0.0));
                m.insert("OPEN".to_string(), JsValue::Number(1.0));
                m.insert("CLOSING".to_string(), JsValue::Number(2.0));
                m.insert("CLOSED".to_string(), JsValue::Number(3.0));
            }
            RealtimeKind::EventSource => {
                m.insert("__sse_id".to_string(), JsValue::Number(self.js_id as f64));
                m.insert("withCredentials".to_string(), JsValue::Bool(false));
                m.insert("CONNECTING".to_string(), JsValue::Number(0.0));
                m.insert("OPEN".to_string(), JsValue::Number(1.0));
                m.insert("CLOSED".to_string(), JsValue::Number(2.0));
            }
        }
        m.insert("url".to_string(), JsValue::Str(self.url.clone()));
        m.insert(
            "readyState".to_string(),
            JsValue::Number(self.ready_state as f64),
        );
        if let Some(cb) = &self.onopen {
            m.insert("onopen".to_string(), cb.clone());
        }
        if let Some(cb) = &self.onmessage {
            m.insert("onmessage".to_string(), cb.clone());
        }
        if let Some(cb) = &self.onclose {
            m.insert("onclose".to_string(), cb.clone());
        }
        if let Some(cb) = &self.onerror {
            m.insert("onerror".to_string(), cb.clone());
        }
        JsValue::Object(m)
    }
}

pub(crate) fn build_realtime_event_js(kind: &RealtimeEventKind, origin_url: &str) -> JsValue {
    let mut ev = BTreeMap::new();
    ev.insert("__event_obj".to_string(), JsValue::Bool(true));
    ev.insert("bubbles".to_string(), JsValue::Bool(false));
    ev.insert("cancelable".to_string(), JsValue::Bool(false));
    ev.insert("defaultPrevented".to_string(), JsValue::Bool(false));
    match kind {
        RealtimeEventKind::Open { .. } => {
            ev.insert("type".to_string(), JsValue::Str("open".to_string()));
        }
        RealtimeEventKind::Message {
            event_type,
            data,
            last_event_id,
        } => {
            ev.insert("type".to_string(), JsValue::Str(event_type.clone()));
            ev.insert("data".to_string(), JsValue::Str(data.clone()));
            ev.insert("origin".to_string(), JsValue::Str(origin_url.to_string()));
            ev.insert(
                "lastEventId".to_string(),
                JsValue::Str(last_event_id.clone()),
            );
        }
        RealtimeEventKind::Close { code, reason } => {
            ev.insert("type".to_string(), JsValue::Str("close".to_string()));
            ev.insert("code".to_string(), JsValue::Number(*code as f64));
            ev.insert("reason".to_string(), JsValue::Str(reason.clone()));
            ev.insert("wasClean".to_string(), JsValue::Bool(*code == 1000));
        }
        RealtimeEventKind::Error(msg) => {
            ev.insert("type".to_string(), JsValue::Str("error".to_string()));
            ev.insert("message".to_string(), JsValue::Str(msg.clone()));
        }
    }
    JsValue::Object(ev)
}
