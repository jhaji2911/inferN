//! Devices on a node: commands gated by each control's permission, values from
//! drivers, network feeds and the simulator, and the watches those values feed.
//! The data and the simulator live in `device.rs`.

use super::*;
use crate::device::{self, Attribute, Command, CommandStatus, Control, Device, Permission, Target};
use crate::watch::{self, Watch};
use serde_json::{Map, Value};

impl Node {
    pub fn devices(&self) -> &device::DeviceStore {
        &self.devices
    }

    /// Add a device, from a module or a driver's manifest.
    pub fn add_device(&self, device: Device) -> Result<Device, String> {
        let device = self.devices.put(device, now_ms())?;
        self.emit("device", format!("{} added", device.name));
        self.audit_device(&device, "added", json!({ "module": device.module }));
        Ok(device)
    }

    /// Remove a device and the watches its attributes fed.
    pub fn remove_device(&self, id: &str) -> Option<Device> {
        let device = self.devices.remove(id)?;
        for watch_id in device.attributes.iter().filter_map(|a| a.watch.as_deref()) {
            self.watches.remove(watch_id);
        }
        self.emit("device", format!("{} removed", device.name));
        self.audit_device(&device, "removed", Value::Null);
        Some(device)
    }

    pub fn set_device_permission(&self, id: &str, key: &str, permission: Permission) -> Result<Control, String> {
        let control = self.devices.set_permission(id, key, permission)?;
        if let Some(device) = self.devices.get(id) {
            self.audit_device(&device, "permission", json!({ "control": key, "permission": permission }));
        }
        Ok(control)
    }

    /// Values from a driver or a person. Attributes that feed a watch pass the
    /// new value on at once.
    pub async fn device_values(self: &Arc<Self>, id: &str, updates: Map<String, Value>, source: &str) -> Result<usize, String> {
        let source = if source.trim().is_empty() { "driver" } else { source.trim() };
        let changed = self.devices.record(id, &updates, source, now_ms())?;
        let count = changed.len();
        self.feed_watches(changed, source, true).await;
        Ok(count)
    }

    /// Pass attribute values to the watches they feed. Unless `now` is set, a
    /// watch gets at most one reading per its interval.
    async fn feed_watches(self: &Arc<Self>, changed: Vec<(Attribute, Value)>, source: &str, now: bool) {
        for (attribute, value) in changed {
            let Some(watch_id) = attribute.watch.as_deref() else { continue };
            let Some(watch) = self.watches.get(watch_id) else {
                // The watch was deleted on the Watch screen.
                self.devices.unlink_watch(watch_id);
                continue;
            };
            let number = match &value {
                Value::Bool(on) => Some(if *on { 1.0 } else { 0.0 }),
                other => other.as_f64(),
            };
            let Some(number) = number else { continue };
            let due = self.watches.last_reading_at(watch_id).map_or(true, |at| now_ms().saturating_sub(at) + 500 >= watch.interval_s as u64 * 1000);
            if watch.enabled && (now || due) {
                let _ = self.watch_value(watch_id, number, 0.99, source).await;
            }
        }
    }

    /// Start a watch on a numeric attribute, so its values climb the ladder.
    pub fn watch_attribute(&self, id: &str, key: &str, min: Option<f64>, max: Option<f64>) -> Result<Watch, String> {
        let device = self.devices.get(id).ok_or("There is no device with that id.")?;
        let attribute = device.attribute(key).ok_or("That device has no such attribute.")?;
        if attribute.kind != device::Kind::Number {
            return Err(format!("{} is not a number, so it cannot be watched.", attribute.label));
        }
        if let Some(existing) = attribute.watch.as_deref().and_then(|w| self.watches.get(w)) {
            return Ok(existing);
        }
        let watch = Watch {
            name: format!("{} · {}", device.name, attribute.label),
            zone: device.zone.clone(),
            kind: if attribute.measure.is_empty() { "level".into() } else { attribute.measure.clone() },
            product: "other".into(),
            min,
            max,
            sustain_minutes: 5,
            interval_s: device.interval_s.max(10),
            workflow: None,
            source: watch::Source::Push,
            ..Default::default()
        };
        let watch = self.watches.put(watch, now_ms())?;
        self.devices.link_watch(id, key, Some(watch.id.clone()))?;
        self.emit("device", format!("Watching {}", watch.name));
        Ok(watch)
    }

    /// Ask a control to do something. Blocked controls refuse; ask controls
    /// wait for a person unless `confirmed`; the rest run now.
    pub async fn actuate(self: &Arc<Self>, id: &str, key: &str, value: Value, by: &str, confirmed: bool) -> Result<Command, String> {
        let device = self.devices.get(id).ok_or("There is no device with that id.")?;
        if !device.enabled {
            return Err(format!("{} is switched off in inferN.", device.name));
        }
        let control = device.control(key).ok_or("That device has no such control.")?.clone();
        let value = device::coerce(control.kind, &control.options, control.min, control.max, &value).map_err(|e| format!("{}: {e}", control.label))?;
        let mut command = Command {
            id: format!("c{}", &pairing::random_session()[..12]),
            device_id: device.id.clone(),
            device_name: device.name.clone(),
            control: control.key.clone(),
            label: control.label.clone(),
            value,
            by: by.to_string(),
            at: now_ms(),
            status: CommandStatus::Pending,
            detail: String::new(),
            decided_by: None,
        };
        match control.permission {
            Permission::Blocked => {
                command.status = CommandStatus::Denied;
                command.detail = format!("{} is blocked for {}.", control.label, device.name);
                self.record_command(&command);
                return Ok(command);
            }
            Permission::Ask if !confirmed => {
                command.detail = "Waiting for a person to confirm.".into();
                self.record_command(&command);
                self.emit("device", format!("{}: {} needs a confirmation", device.name, control.label));
                return Ok(command);
            }
            Permission::Ask => command.decided_by = Some(by.to_string()),
            Permission::Allowed => {}
        }
        Ok(self.run_command(&device, &control, command).await)
    }

    /// Approve or deny a command waiting for a person.
    pub async fn decide_command(self: &Arc<Self>, id: &str, approve: bool, by: &str) -> Result<Command, String> {
        let mut command = self.devices.command(id).ok_or("There is no command with that id.")?;
        if command.status != CommandStatus::Pending {
            return Err("That command was already decided.".into());
        }
        command.decided_by = Some(by.to_string());
        let device = self.devices.get(&command.device_id);
        let control = device.as_ref().and_then(|d| d.control(&command.control)).cloned();
        let (Some(device), Some(control)) = (device, control) else {
            command.status = CommandStatus::Failed;
            command.detail = "The device or control no longer exists.".into();
            self.record_command(&command);
            return Ok(command);
        };
        if !approve || control.permission == Permission::Blocked {
            command.status = CommandStatus::Denied;
            command.detail = if approve { format!("{} was blocked since it was asked for.", control.label) } else { format!("Denied by {by}.") };
            self.record_command(&command);
            return Ok(command);
        }
        Ok(self.run_command(&device, &control, command).await)
    }

    async fn run_command(self: &Arc<Self>, device: &Device, control: &Control, mut command: Command) -> Command {
        match &control.target {
            Target::Simulated => match self.devices.apply_simulated(device, &control.key, &command.value, &command.by, now_ms()) {
                Ok((detail, changed)) => {
                    command.status = CommandStatus::Done;
                    command.detail = detail;
                    self.feed_watches(changed, "simulator", true).await;
                }
                Err(reason) => {
                    command.status = CommandStatus::Failed;
                    command.detail = reason;
                }
            },
            Target::Driver => {
                command.status = CommandStatus::Queued;
                command.detail = "Waiting for the device's driver to collect it.".into();
            }
            Target::Http { url, method, body, token } => {
                let (url, method, body, token, value) = (url.clone(), method.clone(), body.clone(), token.clone(), command.value.clone());
                let result = tokio::task::spawn_blocking(move || call_target(&url, &method, &body, token.as_deref(), &value)).await.unwrap_or_else(|e| Err(e.to_string()));
                match result {
                    Ok(status) => {
                        command.status = CommandStatus::Done;
                        command.detail = format!("The device answered {status}");
                        self.devices.set_control_value(&device.id, &control.key, command.value.clone(), &command.by, now_ms());
                    }
                    Err(reason) => {
                        command.status = CommandStatus::Failed;
                        command.detail = reason;
                    }
                }
            }
        }
        self.record_command(&command);
        let outcome = match command.status {
            CommandStatus::Done => command.detail.clone(),
            CommandStatus::Queued => "queued for its driver".into(),
            _ => format!("failed: {}", command.detail),
        };
        self.emit("device", format!("{}: {} · {outcome}", device.name, control.label));
        command
    }

    fn record_command(&self, command: &Command) {
        self.devices.push_command(command.clone());
        self.audit.append(&json!({
            "ts": now_ms(),
            "role": "device_command",
            "command_id": command.id,
            "device_id": command.device_id,
            "control": command.control,
            "value": command.value,
            "by": command.by,
            "decided_by": command.decided_by,
            "status": command.status,
            "detail": command.detail,
        }));
    }

    fn audit_device(&self, device: &Device, action: &str, detail: Value) {
        self.audit.append(&json!({
            "ts": now_ms(),
            "role": "device",
            "action": action,
            "device_id": device.id,
            "name": device.name,
            "detail": detail,
        }));
    }

    /// From the refresh loop: run the simulator, read network feeds that are
    /// due, and keep each watch a device feeds supplied even when nothing changes.
    pub fn check_devices(self: &Arc<Self>) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else { return };
        let now = now_ms();
        let simulated = self.devices.tick(now);
        let node = self.clone();
        handle.spawn(async move {
            for (_, changed) in simulated {
                node.feed_watches(changed, "simulator", false).await;
            }
            // Steady values still count as readings: a docked vacuum at 100% is not a stopped feed.
            for view in node.devices.list() {
                let current: Vec<(Attribute, Value)> = view.device.attributes.iter().filter(|a| a.watch.is_some()).filter_map(|a| Some((a.clone(), view.values.get(&a.key)?.value.clone()))).collect();
                if !current.is_empty() {
                    let source = view.values.values().map(|s| s.source.clone()).next().unwrap_or_else(|| "device".into());
                    node.feed_watches(current, &source, false).await;
                }
            }
        });
        for device in self.devices.due_polls(now) {
            let node = self.clone();
            handle.spawn(async move {
                let id = device.id.clone();
                let read = device.clone();
                let values = tokio::task::spawn_blocking(move || read_feeds(&read)).await.unwrap_or_default();
                if !values.is_empty() {
                    let host = values.values().next().map(|(host, _)| host.clone()).unwrap_or_default();
                    let updates: Map<String, Value> = values.into_iter().map(|(key, (_, value))| (key, value)).collect();
                    if let Err(reason) = node.device_values(&id, updates, &format!("network · {host}")).await {
                        node.emit("device", format!("{}: {reason}", device.name));
                    }
                }
                node.devices.end_poll(&id);
            });
        }
    }
}

/// Read every network feed of a device once, each URL at most once. Returns
/// key → (host, value) for the feeds that answered. Blocking.
fn read_feeds(device: &Device) -> HashMap<String, (String, Value)> {
    let mut replies: HashMap<String, Option<Value>> = HashMap::new();
    let mut out = HashMap::new();
    for attribute in &device.attributes {
        let device::Feed::Http { url, path, token } = &attribute.feed else { continue };
        let reply = replies.entry(url.clone()).or_insert_with(|| fetch(url, token.as_deref()).ok());
        let Some(reply) = reply else { continue };
        let value = device::at_path(reply, path);
        if value.is_null() {
            continue;
        }
        let host = url.split('/').nth(2).unwrap_or(url).to_string();
        out.insert(attribute.key.clone(), (host, value.clone()));
    }
    out
}

/// GET a URL; JSON if it is JSON, otherwise the text. Blocking.
fn fetch(url: &str, token: Option<&str>) -> Result<Value, String> {
    let mut request = agent(Duration::from_secs(5)).get(url);
    if let Some(token) = token.filter(|t| !t.is_empty()) {
        request = request.set("Authorization", &format!("Bearer {token}"));
    }
    let body = request.call().map_err(http_err)?.into_string().map_err(|e| e.to_string())?;
    Ok(serde_json::from_str(&body).unwrap_or_else(|_| Value::String(body.trim().to_string())))
}

/// Call a control's URL. `{value}` in the body becomes the value as JSON; an
/// empty body sends `{"value": …}`. Blocking.
fn call_target(url: &str, method: &str, body: &str, token: Option<&str>, value: &Value) -> Result<u16, String> {
    let mut request = agent(Duration::from_secs(8)).request(method, url);
    if let Some(token) = token.filter(|t| !t.is_empty()) {
        request = request.set("Authorization", &format!("Bearer {token}"));
    }
    let response = if method == "GET" {
        request.call()
    } else {
        let body = if body.trim().is_empty() { json!({ "value": value }).to_string() } else { body.replace("{value}", &value.to_string()) };
        request.set("Content-Type", "application/json").send_string(&body)
    };
    response.map(|r| r.status()).map_err(http_err)
}
