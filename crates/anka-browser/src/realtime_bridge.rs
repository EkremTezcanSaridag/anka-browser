// Anka Browser - `anka-js` Gerçek Zamanlı Ağ API'leri Köprüsü (`WebSocket` & `EventSource`)
// `AnkaNetRealtimeBridge`, `anka_net::websocket::WsClient` ve `anka_net::sse::SseClient`
// istemcilerini CSP (`connect-src`) ve Anka Kalkan denetimleriyle `anka-js` motoruna bağlar.

use std::collections::HashMap;

use anka_js::realtime::{JsRealtimeBridge, RealtimeEventKind};
use anka_net::csp::{CspDirective, CspPolicy};
use anka_net::shield;
use anka_net::sse::{SSE_CLOSED, SSE_OPEN, SseClient, SseClientEvent};
use anka_net::websocket::{
    WS_STATE_CLOSED, WS_STATE_OPEN, WsClient, WsEvent,
};
use anka_url::Url;

enum WsSlot {
    Live(WsClient),
    LocalEcho { ready_state: u16 },
}

enum SseSlot {
    Live(SseClient),
    LocalDemo { ready_state: u16 },
}

/// Sayfa başına `WebSocket` (`ws://` / `wss://`) ve `EventSource` (`http://` / `https://`)
/// bağlantılarını yöneten ve `anka.local` dahili canlı demolarını destekleyen köprü.
pub struct AnkaNetRealtimeBridge {
    doc_url: Url,
    csp_policy: CspPolicy,
    shield_enabled: bool,
    next_id: u64,
    ws_conns: HashMap<u64, WsSlot>,
    local_ws_events: Vec<(u64, RealtimeEventKind)>,
    sse_conns: HashMap<u64, SseSlot>,
    local_sse_events: Vec<(u64, RealtimeEventKind)>,
}

impl AnkaNetRealtimeBridge {
    pub fn new(doc_url: Url, csp_policy: CspPolicy, shield_enabled: bool) -> Self {
        Self {
            doc_url,
            csp_policy,
            shield_enabled,
            next_id: 1,
            ws_conns: HashMap::new(),
            local_ws_events: Vec::new(),
            sse_conns: HashMap::new(),
            local_sse_events: Vec::new(),
        }
    }

    fn resolve_target(&self, raw_url: &str) -> Result<Url, String> {
        let trimmed = raw_url.trim();
        if trimmed.contains("://") {
            Url::parse(trimmed).map_err(|e| format!("Geçersiz URL '{trimmed}': {e:?}"))
        } else {
            self.doc_url
                .resolve(trimmed)
                .map_err(|e| format!("URL çözümlenemedi '{trimmed}': {e:?}"))
        }
    }

    fn doc_origin_header(&self) -> String {
        let port_part = self.doc_url.port.map_or_else(String::new, |p| format!(":{p}"));
        format!("{}://{}{}", self.doc_url.scheme, self.doc_url.host, port_part)
    }

    fn check_policy(&self, target: &Url) -> Result<(), String> {
        if target.host != "anka.local"
            && !self
                .csp_policy
                .allows_url(CspDirective::ConnectSrc, target, &self.doc_url)
        {
            return Err(format!("CSP connect-src engelledi: {}", target.host));
        }
        if self.shield_enabled && target.host != "anka.local" && shield::is_blocked_url(target) {
            return Err(format!("Anka Kalkan engelledi: {}", target.host));
        }
        Ok(())
    }
}

impl Drop for AnkaNetRealtimeBridge {
    fn drop(&mut self) {
        for slot in self.ws_conns.values() {
            if let WsSlot::Live(client) = slot {
                client.close(Some(1001), "page unloaded");
            }
        }
        for slot in self.sse_conns.values() {
            if let SseSlot::Live(client) = slot {
                client.close();
            }
        }
    }
}

impl JsRealtimeBridge for AnkaNetRealtimeBridge {
    fn ws_connect(&mut self, url: &str, protocols: &[String]) -> Result<u64, String> {
        let target = self.resolve_target(url)?;
        if !matches!(target.scheme.as_str(), "ws" | "wss") {
            return Err(format!("Desteklenmeyen WebSocket şeması: {}", target.scheme));
        }
        self.check_policy(&target)?;

        let id = self.next_id;
        self.next_id += 1;

        if target.host == "anka.local" {
            let proto = protocols
                .first()
                .cloned()
                .unwrap_or_else(|| "anka-yanki-v1".to_string());
            self.ws_conns.insert(
                id,
                WsSlot::LocalEcho {
                    ready_state: WS_STATE_OPEN,
                },
            );
            self.local_ws_events
                .push((id, RealtimeEventKind::Open { protocol: proto }));
            return Ok(id);
        }

        let origin = self.doc_origin_header();
        let client = WsClient::connect(&target, Some(&origin), protocols)
            .map_err(|e| format!("WebSocket bağlantı hatası: {e:?}"))?;
        self.ws_conns.insert(id, WsSlot::Live(client));
        Ok(id)
    }

    fn ws_send(&mut self, conn_id: u64, text: &str) -> bool {
        match self.ws_conns.get(&conn_id) {
            Some(WsSlot::Live(client)) => client.send_text(text),
            Some(WsSlot::LocalEcho { ready_state, .. }) if *ready_state == WS_STATE_OPEN => {
                self.local_ws_events.push((
                    conn_id,
                    RealtimeEventKind::Message {
                        event_type: "message".to_string(),
                        data: format!("Yankı: {text}"),
                        last_event_id: String::new(),
                    },
                ));
                true
            }
            _ => false,
        }
    }

    fn ws_close(&mut self, conn_id: u64, code: Option<u16>, reason: &str) {
        if let Some(slot) = self.ws_conns.get_mut(&conn_id) {
            match slot {
                WsSlot::Live(client) => client.close(code, reason),
                WsSlot::LocalEcho { ready_state, .. } => {
                    if *ready_state != WS_STATE_CLOSED {
                        *ready_state = WS_STATE_CLOSED;
                        self.local_ws_events.push((
                            conn_id,
                            RealtimeEventKind::Close {
                                code: code.unwrap_or(1000),
                                reason: reason.to_string(),
                            },
                        ));
                    }
                }
            }
        }
    }

    fn ws_ready_state(&self, conn_id: u64) -> u16 {
        match self.ws_conns.get(&conn_id) {
            Some(WsSlot::Live(client)) => client.ready_state(),
            Some(WsSlot::LocalEcho { ready_state, .. }) => *ready_state,
            None => WS_STATE_CLOSED,
        }
    }

    fn ws_drain(&mut self) -> Vec<(u64, RealtimeEventKind)> {
        let mut out = std::mem::take(&mut self.local_ws_events);
        for (&id, slot) in &self.ws_conns {
            if let WsSlot::Live(client) = slot {
                for ev in client.drain_events() {
                    let mapped = match ev {
                        WsEvent::Open { protocol } => RealtimeEventKind::Open { protocol },
                        WsEvent::Message(data) => RealtimeEventKind::Message {
                            event_type: "message".to_string(),
                            data,
                            last_event_id: String::new(),
                        },
                        WsEvent::Binary(bytes) => RealtimeEventKind::Message {
                            event_type: "message".to_string(),
                            data: format!("[Binary {} bayt]", bytes.len()),
                            last_event_id: String::new(),
                        },
                        WsEvent::Close { code, reason } => {
                            RealtimeEventKind::Close { code, reason }
                        }
                        WsEvent::Error(e) => RealtimeEventKind::Error(e),
                    };
                    out.push((id, mapped));
                }
            }
        }
        out
    }

    fn sse_connect(&mut self, url: &str, last_event_id: Option<&str>) -> Result<u64, String> {
        let target = self.resolve_target(url)?;
        if !matches!(target.scheme.as_str(), "http" | "https") {
            return Err(format!("Desteklenmeyen EventSource şeması: {}", target.scheme));
        }
        self.check_policy(&target)?;

        let id = self.next_id;
        self.next_id += 1;

        if target.host == "anka.local" {
            self.sse_conns
                .insert(id, SseSlot::LocalDemo { ready_state: SSE_OPEN });
            self.local_sse_events.push((
                id,
                RealtimeEventKind::Open {
                    protocol: String::new(),
                },
            ));
            self.local_sse_events.push((
                id,
                RealtimeEventKind::Message {
                    event_type: "durum".to_string(),
                    data: "HTTP/2 + HPACK + Brotli + Canvas 2D hazir".to_string(),
                    last_event_id: "1".to_string(),
                },
            ));
            self.local_sse_events.push((
                id,
                RealtimeEventKind::Message {
                    event_type: "message".to_string(),
                    data: "Telek SSE akisi canli".to_string(),
                    last_event_id: "2".to_string(),
                },
            ));
            return Ok(id);
        }

        let client = SseClient::connect(&target, last_event_id)
            .map_err(|e| format!("EventSource bağlantı hatası: {e:?}"))?;
        self.sse_conns.insert(id, SseSlot::Live(client));
        Ok(id)
    }

    fn sse_close(&mut self, conn_id: u64) {
        if let Some(slot) = self.sse_conns.get_mut(&conn_id) {
            match slot {
                SseSlot::Live(client) => client.close(),
                SseSlot::LocalDemo { ready_state } => *ready_state = SSE_CLOSED,
            }
        }
    }

    fn sse_ready_state(&self, conn_id: u64) -> u16 {
        match self.sse_conns.get(&conn_id) {
            Some(SseSlot::Live(client)) => client.ready_state(),
            Some(SseSlot::LocalDemo { ready_state }) => *ready_state,
            None => SSE_CLOSED,
        }
    }

    fn sse_drain(&mut self) -> Vec<(u64, RealtimeEventKind)> {
        let mut out = std::mem::take(&mut self.local_sse_events);
        for (&id, slot) in &self.sse_conns {
            if let SseSlot::Live(client) = slot {
                for ev in client.drain_events() {
                    let mapped = match ev {
                        SseClientEvent::Open => RealtimeEventKind::Open {
                            protocol: String::new(),
                        },
                        SseClientEvent::Message(msg) => RealtimeEventKind::Message {
                            event_type: msg.event_type,
                            data: msg.data,
                            last_event_id: msg.last_event_id,
                        },
                        SseClientEvent::Error(e) => RealtimeEventKind::Error(e),
                    };
                    out.push((id, mapped));
                }
            }
        }
        out
    }
}
