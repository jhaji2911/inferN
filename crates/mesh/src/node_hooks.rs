//! Webhooks on a node, and following up on alerts: every paired device gets
//! each alert (and its acknowledgement) once it is reachable, and an alert
//! nobody answers in time goes out again as `alert.unacknowledged`.

use super::*;
use crate::hooks::{Delivery, Event as HookEvent};
use crate::watch::Alert;

/// Alerts older than this are left alone.
const FOLLOW_UP_FOR_MS: u64 = 24 * 3600 * 1000;

impl Node {
    pub fn hooks(&self) -> &crate::hooks::HookStore {
        &self.hooks
    }

    /// Send an event to every webhook that wants it: now, and again until it lands.
    pub(crate) fn publish(&self, kind: &str, data: serde_json::Value) {
        let event = HookEvent { id: format!("e{}", crate::hooks::random_hex(8)), kind: kind.into(), at: now_ms(), device: self.cfg.name.clone(), data };
        if self.hooks.enqueue(&event, now_ms()) > 0 {
            let hooks = self.hooks.clone();
            std::thread::spawn(move || hooks.deliver_due(now_ms()));
        }
    }

    /// Deliveries that are due, from the refresh loop. Blocking.
    pub fn deliver_hooks(&self) {
        self.hooks.deliver_due(now_ms());
    }

    /// Send a sample event to one webhook straight away. Blocking.
    pub fn test_hook(&self, id: &str) -> Result<Delivery, String> {
        let hook = self.hooks.get(id).ok_or("There is no webhook with that id.")?;
        let event = HookEvent {
            id: format!("e{}", crate::hooks::random_hex(8)),
            kind: "hook.test".into(),
            at: now_ms(),
            device: self.cfg.name.clone(),
            data: json!({ "message": format!("Test from {}. If you can read this, the webhook works.", self.cfg.name) }),
        };
        let result = crate::hooks::send(&hook.url, &hook.secret, &event, now_ms() / 1000);
        Ok(self.hooks.log_test(&hook, &event, &result, now_ms()))
    }

    /// An alert as webhooks see it.
    pub(crate) fn alert_event(&self, alert: &Alert) -> serde_json::Value {
        let mut data = serde_json::to_value(alert).unwrap_or_default();
        if let Some(map) = data.as_object_mut() {
            map.remove("delivered_to");
            map.insert("acknowledge".into(), json!(format!("/watches/alerts/{}/ack", alert.id)));
        }
        data
    }

    /// Send an op to the online peers among `ids`; returns those that took it. Blocking.
    pub(crate) fn send_to(&self, ids: &[String], op: &Op) -> Vec<String> {
        std::thread::scope(|scope| {
            let handles: Vec<_> = ids.iter().map(|id| (id, scope.spawn(move || self.rpc(id, op, Duration::from_secs(4)).is_ok()))).collect();
            handles.into_iter().filter_map(|(id, h)| h.join().ok().filter(|ok| *ok).map(|_| id.clone())).collect()
        })
    }

    pub(crate) fn online_peers(&self) -> Vec<String> {
        self.peers.lock().unwrap_or_else(|p| p.into_inner()).iter().filter(|(_, s)| s.online).map(|(id, _)| id.clone()).collect()
    }

    /// From the refresh loop: bring every reachable device up to date on the
    /// alerts raised or answered here, and escalate the ones nobody answers. Blocking.
    pub fn follow_up_alerts(&self) {
        let now = now_ms();
        let me = self.id().to_string();
        let online = self.online_peers();
        let escalate_after = self.cfg.escalate_after.as_millis() as u64;
        for alert in self.watches.alerts() {
            if now.saturating_sub(alert.created_at) > FOLLOW_UP_FOR_MS {
                continue;
            }
            if alert.origin_node == me {
                let missing: Vec<String> = online.iter().filter(|p| !alert.delivered_to.contains(p)).cloned().collect();
                if !missing.is_empty() {
                    let reached = self.send_to(&missing, &Op::Alert { alert: alert.clone() });
                    self.watches.mark_delivered(&alert.id, &reached);
                }
                if alert.acked_at.is_none() && alert.escalated_at.is_none() && now.saturating_sub(alert.created_at) >= escalate_after {
                    self.watches.mark_escalated(&alert.id, now);
                    let minutes = now.saturating_sub(alert.created_at) / 60_000;
                    self.emit("alert", format!("{}: nobody has answered for {minutes} min", alert.title));
                    let mut data = self.alert_event(&alert);
                    data["open_minutes"] = json!(minutes);
                    self.publish("alert.unacknowledged", data);
                }
            } else if alert.acked_by.as_deref() == Some(self.cfg.name.as_str())
                && !alert.delivered_to.contains(&alert.origin_node)
                && online.contains(&alert.origin_node)
            {
                // Answered here: make sure the device that raised it hears so.
                let op = Op::AlertAck { id: alert.id.clone(), by: self.cfg.name.clone() };
                let reached = self.send_to(&[alert.origin_node.clone()], &op);
                self.watches.mark_delivered(&alert.id, &reached);
            }
        }
    }
}
