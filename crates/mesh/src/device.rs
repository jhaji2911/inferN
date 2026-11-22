//! Devices: equipment a node can sense and act on, such as a robot vacuum, a
//! room's circuits or a machine on a line.
//!
//! A device is described by a manifest: its attributes (variables it reports,
//! read only) and its controls (what it accepts: a toggle, a choice, a number
//! or an action). A module is a manifest template; the built-in ones are
//! simulated so the loop can be shown without hardware, and any driver can
//! register its own manifest.
//!
//! Every control carries a permission. Allowed controls run when asked, ask
//! controls wait for a person to confirm, and blocked controls never run.
//! Attributes are fed by a driver pushing values, by the node reading a URL on
//! the local network, or by the simulator. A numeric attribute can feed a
//! watch, so its readings climb the same decision ladder as a fridge display.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

/// Commands kept for the screens.
const COMMANDS: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Number,
    /// On or off; a control of this kind is a toggle.
    Bool,
    Text,
    /// One of `options`.
    Choice,
    /// A control with no value: dock, stop, reset.
    Action,
}

/// Where an attribute's values come from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Feed {
    /// A driver posts values to `/devices/:id/values`.
    #[default]
    Push,
    /// The node reads a URL on the local network every interval.
    Http {
        url: String,
        /// Dot path to the value in the JSON; empty for a bare value.
        #[serde(default)]
        path: String,
        #[serde(default)]
        token: Option<String>,
    },
    /// The built-in simulator.
    Simulated,
}

/// Where a control's commands go.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Target {
    /// Queued for the device's driver, which collects them from `/devices/:id/commands`.
    #[default]
    Driver,
    /// The node calls a URL on the local network. `{value}` in the body is
    /// replaced by the value as JSON.
    Http {
        url: String,
        #[serde(default = "post")]
        method: String,
        #[serde(default)]
        body: String,
        #[serde(default)]
        token: Option<String>,
    },
    /// The built-in simulator.
    Simulated,
}

fn post() -> String {
    "POST".into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    /// Runs when asked.
    Allowed,
    /// Waits for a person to confirm.
    #[default]
    Ask,
    /// Never runs.
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Attribute {
    pub key: String,
    pub label: String,
    pub kind: Kind,
    pub unit: String,
    pub options: Vec<String>,
    /// What a watch on it measures (temperature, light, battery, power, ...).
    pub measure: String,
    pub feed: Feed,
    /// The watch this attribute feeds, if any.
    pub watch: Option<String>,
}

impl Default for Attribute {
    fn default() -> Self {
        Self { key: String::new(), label: String::new(), kind: Kind::Number, unit: String::new(), options: Vec::new(), measure: String::new(), feed: Feed::Push, watch: None }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Control {
    pub key: String,
    pub label: String,
    pub kind: Kind,
    pub description: String,
    pub unit: String,
    pub options: Vec<String>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub permission: Permission,
    pub target: Target,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub zone: String,
    /// The module it was made from: robot-vacuum, room-circuits, or a driver's own id.
    pub module: String,
    pub description: String,
    /// How often network feeds are read.
    pub interval_s: u32,
    pub enabled: bool,
    pub created_at: u64,
    pub attributes: Vec<Attribute>,
    pub controls: Vec<Control>,
}

impl Default for Device {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            zone: String::new(),
            module: "custom".into(),
            description: String::new(),
            interval_s: 30,
            enabled: true,
            created_at: 0,
            attributes: Vec::new(),
            controls: Vec::new(),
        }
    }
}

impl Device {
    pub fn attribute(&self, key: &str) -> Option<&Attribute> {
        self.attributes.iter().find(|a| a.key == key)
    }

    pub fn control(&self, key: &str) -> Option<&Control> {
        self.controls.iter().find(|c| c.key == key)
    }

    pub fn is_simulated(&self) -> bool {
        self.attributes.iter().any(|a| a.feed == Feed::Simulated) || self.controls.iter().any(|c| c.target == Target::Simulated)
    }

    /// Check a manifest before it is stored.
    pub fn validate(&mut self) -> Result<(), String> {
        self.name = self.name.trim().to_string();
        if self.name.is_empty() || self.name.len() > 80 {
            return Err("Give the device a name of up to 80 characters.".into());
        }
        if self.attributes.len() + self.controls.len() > 64 {
            return Err("A device can have at most 64 attributes and controls.".into());
        }
        self.interval_s = self.interval_s.clamp(5, 3600);
        let mut keys = std::collections::HashSet::new();
        let keys_ok = |key: &str| !key.is_empty() && key.len() <= 40 && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        for attribute in &mut self.attributes {
            if !keys_ok(&attribute.key) {
                return Err(format!("“{}” is not a valid key: use up to 40 letters, digits, - or _.", attribute.key));
            }
            if !keys.insert(attribute.key.clone()) {
                return Err(format!("The key “{}” is used twice.", attribute.key));
            }
            if attribute.label.trim().is_empty() {
                attribute.label = attribute.key.clone();
            }
            if attribute.kind == Kind::Action {
                return Err(format!("{} is an attribute; only controls can be actions.", attribute.label));
            }
            if let Feed::Http { url, .. } = &attribute.feed {
                if !(url.starts_with("http://") || url.starts_with("https://")) {
                    return Err(format!("The address for {} must start with http:// or https://.", attribute.label));
                }
            }
        }
        for control in &mut self.controls {
            if !keys_ok(&control.key) {
                return Err(format!("“{}” is not a valid key: use up to 40 letters, digits, - or _.", control.key));
            }
            if !keys.insert(control.key.clone()) {
                return Err(format!("The key “{}” is used twice.", control.key));
            }
            if control.label.trim().is_empty() {
                control.label = control.key.clone();
            }
            if control.kind == Kind::Choice && control.options.is_empty() {
                return Err(format!("{} is a choice with no options.", control.label));
            }
            if let Target::Http { url, method, .. } = &mut control.target {
                if !(url.starts_with("http://") || url.starts_with("https://")) {
                    return Err(format!("The address for {} must start with http:// or https://.", control.label));
                }
                *method = method.trim().to_ascii_uppercase();
                if !["POST", "PUT", "GET"].contains(&method.as_str()) {
                    return Err(format!("{} must use POST, PUT or GET.", control.label));
                }
            }
        }
        Ok(())
    }
}

/// Check a value for a control, or an attribute, and put it in its canonical form.
pub fn coerce(kind: Kind, options: &[String], min: Option<f64>, max: Option<f64>, value: &Value) -> Result<Value, String> {
    match kind {
        Kind::Action => Ok(Value::Null),
        Kind::Bool => match value {
            Value::Bool(b) => Ok(Value::Bool(*b)),
            Value::Number(n) => Ok(Value::Bool(n.as_f64().unwrap_or(0.0) != 0.0)),
            Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
                "on" | "true" | "1" | "yes" | "open" | "home" => Ok(Value::Bool(true)),
                "off" | "false" | "0" | "no" | "closed" | "not_home" => Ok(Value::Bool(false)),
                other => Err(format!("“{other}” is not on or off.")),
            },
            _ => Err("Expected on or off.".into()),
        },
        Kind::Number => {
            let number = match value {
                Value::Number(n) => n.as_f64(),
                Value::String(s) => s.trim().replace(',', ".").parse().ok(),
                Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
                _ => None,
            }
            .filter(|n| n.is_finite())
            .ok_or("Expected a number.")?;
            if min.is_some_and(|lo| number < lo) || max.is_some_and(|hi| number > hi) {
                return Err(format!("{number} is outside {} to {}.", min.map_or("–".into(), |v| v.to_string()), max.map_or("–".into(), |v| v.to_string())));
            }
            Ok(serde_json::json!(number))
        }
        Kind::Choice => {
            let text = match value {
                Value::String(s) => s.trim().to_string(),
                other => other.to_string(),
            };
            options.iter().find(|o| o.eq_ignore_ascii_case(&text)).map(|o| Value::String(o.clone())).ok_or_else(|| format!("“{text}” is not one of {}.", options.join(", ")))
        }
        Kind::Text => Ok(Value::String(
            match value {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            }
            .chars()
            .take(200)
            .collect(),
        )),
    }
}

/// The value at a dot path in some JSON (`state`, `data.0.t`).
pub fn at_path<'a>(json: &'a Value, path: &str) -> &'a Value {
    let mut at = json;
    for part in path.split('.').filter(|p| !p.is_empty()) {
        at = match part.parse::<usize>() {
            Ok(index) if at.is_array() => &at[index],
            _ => &at[part],
        };
    }
    at
}

// ---- modules -------------------------------------------------------------------

/// A template a device can be made from.
#[derive(Debug, Clone, Serialize)]
pub struct Module {
    pub id: &'static str,
    pub name: &'static str,
    pub category: &'static str,
    pub description: &'static str,
    pub device: Device,
}

fn attribute(key: &str, label: &str, kind: Kind, unit: &str, measure: &str, feed: Feed) -> Attribute {
    Attribute { key: key.into(), label: label.into(), kind, unit: unit.into(), measure: measure.into(), feed, ..Default::default() }
}

fn control(key: &str, label: &str, kind: Kind, description: &str, permission: Permission, target: Target) -> Control {
    Control { key: key.into(), label: label.into(), kind, description: description.into(), permission, target, ..Default::default() }
}

pub const VACUUM_ROOMS: [&str; 4] = ["Hall", "Kitchen", "Bedroom", "Living room"];

pub fn modules() -> Vec<Module> {
    use Kind::*;
    let sim = || Feed::Simulated;
    let rooms: Vec<String> = VACUUM_ROOMS.iter().map(|r| r.to_string()).collect();
    let mut avoid = control("avoid", "Avoid room", Choice, "Leave one room out of the round, for example while someone sleeps.", Permission::Ask, Target::Simulated);
    avoid.options = std::iter::once("None".to_string()).chain(rooms.iter().cloned()).collect();
    let mut mode = control("mode", "Suction", Choice, "", Permission::Allowed, Target::Simulated);
    mode.options = vec!["Quiet".into(), "Standard".into(), "Deep".into()];
    let mut status = attribute("status", "Status", Choice, "", "", sim());
    status.options = vec!["Docked".into(), "Cleaning".into(), "Returning".into(), "Paused".into()];
    let mut room = attribute("room", "Room", Choice, "", "", sim());
    room.options = rooms;

    let vacuum = Device {
        name: "Robot vacuum".into(),
        zone: "Home".into(),
        module: "robot-vacuum".into(),
        description: "Cleans room by room and returns to its dock. Simulated: it drains its battery while cleaning and charges on the dock.".into(),
        attributes: vec![status, room, attribute("battery", "Battery", Number, "%", "battery", sim()), attribute("bin", "Dust bin", Number, "%", "level", sim())],
        controls: vec![
            control("cleaning", "Cleaning", Bool, "Start or pause a cleaning round.", Permission::Allowed, Target::Simulated),
            mode,
            avoid,
            control("dock", "Return to dock", Action, "", Permission::Allowed, Target::Simulated),
            control("empty_bin", "Empty the dust bin", Action, "The base station empties the bin.", Permission::Ask, Target::Simulated),
        ],
        ..Default::default()
    };
    let circuits = Device {
        name: "Room circuits".into(),
        zone: "Home".into(),
        module: "room-circuits".into(),
        description: "Read-only access to which rooms have power and the total load. Simulated: switch a circuit off below to stand in for a power cut.".into(),
        attributes: vec![
            attribute("kitchen", "Kitchen", Bool, "", "", sim()),
            attribute("bedroom", "Bedroom", Bool, "", "", sim()),
            attribute("living_room", "Living room", Bool, "", "", sim()),
            attribute("load", "Load", Number, "W", "power", sim()),
        ],
        controls: Vec::new(),
        ..Default::default()
    };
    vec![
        Module { id: "robot-vacuum", name: "Robot vacuum", category: "Appliance", description: "Status, room, battery and bin; start, dock, suction and rooms to avoid.", device: vacuum },
        Module { id: "room-circuits", name: "Room circuits", category: "Power", description: "Which rooms have power and the total load, read only.", device: circuits },
    ]
}

// ---- simulator -----------------------------------------------------------------

/// One value an attribute or control holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub value: Value,
    pub ts: u64,
    /// simulator, a driver's name, network · host, or the person who set it.
    pub source: String,
}

type Values = HashMap<String, Sample>;

fn number(values: &Values, key: &str) -> f64 {
    values.get(key).and_then(|s| s.value.as_f64()).unwrap_or_default()
}

fn text<'a>(values: &'a Values, key: &str) -> &'a str {
    values.get(key).and_then(|s| s.value.as_str()).unwrap_or("")
}

/// The values a simulated module starts with.
pub fn initial_values(device: &Device, now: u64) -> Values {
    let start: Vec<(&str, Value)> = match device.module.as_str() {
        "robot-vacuum" => vec![
            ("status", "Docked".into()),
            ("room", "Hall".into()),
            ("battery", 100.0.into()),
            ("bin", 12.0.into()),
            ("cleaning", false.into()),
            ("mode", "Standard".into()),
            ("avoid", "None".into()),
        ],
        "room-circuits" => vec![("kitchen", true.into()), ("bedroom", true.into()), ("living_room", true.into()), ("load", 1370.0.into())],
        _ => Vec::new(),
    };
    start.into_iter().map(|(key, value)| (key.to_string(), Sample { value, ts: now, source: "simulator".into() })).collect()
}

fn set(values: &mut Values, key: &str, value: Value, now: u64, source: &str) -> bool {
    if values.get(key).is_some_and(|s| s.value == value) {
        return false;
    }
    values.insert(key.to_string(), Sample { value, ts: now, source: source.into() });
    true
}

/// Advance a simulated device by `dt_ms`. Returns the keys that changed.
pub fn simulate(device: &Device, values: &mut Values, dt_ms: u64, now: u64) -> Vec<String> {
    let minutes = dt_ms as f64 / 60_000.0;
    let mut changed = Vec::new();
    let mut put = |values: &mut Values, key: &str, value: Value| {
        if set(values, key, value, now, "simulator") {
            changed.push(key.to_string());
        }
    };
    let round = |v: f64| (v * 10.0).round() / 10.0;
    match device.module.as_str() {
        "robot-vacuum" => {
            let battery = number(values, "battery");
            match text(values, "status") {
                "Cleaning" => {
                    let drain = match text(values, "mode") {
                        "Quiet" => 1.5,
                        "Deep" => 3.0,
                        _ => 2.0,
                    };
                    let battery = round((battery - drain * minutes).max(0.0));
                    put(values, "battery", battery.into());
                    put(values, "bin", round((number(values, "bin") + 3.0 * minutes).min(100.0)).into());
                    // A room a minute, leaving out the one to avoid.
                    let avoid = text(values, "avoid").to_string();
                    let rooms: Vec<&str> = VACUUM_ROOMS.iter().copied().filter(|r| *r != avoid).collect();
                    let room = rooms[(now / 60_000) as usize % rooms.len()];
                    put(values, "room", room.into());
                    if battery <= 15.0 || number(values, "bin") >= 100.0 {
                        put(values, "status", "Returning".into());
                        put(values, "cleaning", false.into());
                    }
                }
                "Returning" => {
                    // Back on the dock half a minute after it set off.
                    if values.get("status").is_some_and(|s| now.saturating_sub(s.ts) >= 30_000) {
                        put(values, "status", "Docked".into());
                        put(values, "room", "Hall".into());
                    }
                }
                "Docked" => put(values, "battery", round((battery + 5.0 * minutes).min(100.0)).into()),
                _ => {}
            }
        }
        "room-circuits" => {
            let on = |values: &Values, key: &str| values.get(key).and_then(|s| s.value.as_bool()).unwrap_or(false);
            let load = [("kitchen", 900.0), ("bedroom", 120.0), ("living_room", 350.0)].iter().filter(|(key, _)| on(values, key)).map(|(_, watts)| watts).sum::<f64>();
            put(values, "load", load.into());
        }
        _ => {}
    }
    changed
}

/// Apply a command to a simulated device. Returns what happened, for the record.
pub fn apply_simulated(device: &Device, values: &mut Values, key: &str, value: &Value, now: u64, by: &str) -> Result<String, String> {
    match (device.module.as_str(), key) {
        ("robot-vacuum", "cleaning") => {
            if value.as_bool() == Some(true) {
                let battery = number(values, "battery");
                if battery < 20.0 {
                    return Err(format!("The battery is at {battery}%; it needs 20% to start."));
                }
                if number(values, "bin") >= 100.0 {
                    return Err("The dust bin is full; empty it first.".into());
                }
                set(values, "status", "Cleaning".into(), now, by);
                set(values, "cleaning", true.into(), now, by);
                Ok("Started cleaning".into())
            } else {
                set(values, "status", "Paused".into(), now, by);
                set(values, "cleaning", false.into(), now, by);
                Ok("Paused".into())
            }
        }
        ("robot-vacuum", "dock") => {
            if text(values, "status") == "Docked" {
                return Ok("Already on the dock".into());
            }
            set(values, "status", "Returning".into(), now, by);
            set(values, "cleaning", false.into(), now, by);
            Ok("Returning to the dock".into())
        }
        ("robot-vacuum", "empty_bin") => {
            if text(values, "status") != "Docked" {
                return Err("The bin can only be emptied on the dock.".into());
            }
            set(values, "bin", 0.0.into(), now, by);
            Ok("Emptied the dust bin".into())
        }
        _ => {
            set(values, key, value.clone(), now, by);
            Ok(format!("Set to {}", show(value)))
        }
    }
}

/// A value as a person reads it.
pub fn show(value: &Value) -> String {
    match value {
        Value::Bool(true) => "on".into(),
        Value::Bool(false) => "off".into(),
        Value::String(s) => s.clone(),
        Value::Null => "–".into(),
        other => other.to_string(),
    }
}

// ---- commands ------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandStatus {
    /// Waiting for a person to confirm.
    Pending,
    /// Waiting for the driver to collect it.
    Queued,
    /// Handed to the driver.
    Sent,
    Done,
    Denied,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Command {
    pub id: String,
    pub device_id: String,
    pub device_name: String,
    pub control: String,
    pub label: String,
    pub value: Value,
    /// Who asked: a person on a device, a driver, or an automation.
    pub by: String,
    pub at: u64,
    pub status: CommandStatus,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<String>,
}

// ---- store ---------------------------------------------------------------------

/// Shown instead of a stored token.
pub const MASK: &str = "••••••";

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    devices: Vec<Device>,
    #[serde(default)]
    values: HashMap<String, Values>,
    #[serde(default)]
    commands: Vec<Command>,
}

#[derive(Default)]
struct State {
    devices: Vec<Device>,
    values: HashMap<String, Values>,
    commands: Vec<Command>,
    /// When each device was last simulated or read.
    ticked: HashMap<String, u64>,
    /// Devices with a network read in flight.
    polling: std::collections::HashSet<String>,
}

pub struct DeviceStore {
    path: PathBuf,
    state: Mutex<State>,
}

/// A device as the screens show it.
#[derive(Debug, Clone, Serialize)]
pub struct DeviceView {
    #[serde(flatten)]
    pub device: Device,
    pub values: Values,
    pub simulated: bool,
}

/// What a node tells its peers about each device: enough to see what it can
/// sense and do, without its feeds or targets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceSummary {
    pub id: String,
    pub name: String,
    pub zone: String,
    pub module: String,
    pub enabled: bool,
    pub attributes: Vec<SummaryItem>,
    pub controls: Vec<SummaryItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SummaryItem {
    pub key: String,
    pub label: String,
    pub kind: Kind,
    #[serde(default)]
    pub unit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ts: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission: Option<Permission>,
}

fn mask(device: &mut Device) {
    for attribute in &mut device.attributes {
        if let Feed::Http { token: Some(token), .. } = &mut attribute.feed {
            *token = MASK.into();
        }
    }
    for control in &mut device.controls {
        if let Target::Http { token: Some(token), .. } = &mut control.target {
            *token = MASK.into();
        }
    }
}

/// Keep stored tokens where the screens sent back the mask.
fn unmask(device: &mut Device, old: &Device) {
    for attribute in &mut device.attributes {
        if let Feed::Http { token: token @ Some(_), .. } = &mut attribute.feed {
            if token.as_deref() == Some(MASK) {
                *token = match old.attribute(&attribute.key).map(|a| &a.feed) {
                    Some(Feed::Http { token, .. }) => token.clone(),
                    _ => None,
                };
            }
        }
    }
    for control in &mut device.controls {
        if let Target::Http { token: token @ Some(_), .. } = &mut control.target {
            if token.as_deref() == Some(MASK) {
                *token = match old.control(&control.key).map(|c| &c.target) {
                    Some(Target::Http { token, .. }) => token.clone(),
                    _ => None,
                };
            }
        }
    }
}

impl DeviceStore {
    pub fn open(path: PathBuf) -> Self {
        let saved: Saved = std::fs::read_to_string(&path).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        let state = State { devices: saved.devices, values: saved.values, commands: saved.commands, ..Default::default() };
        Self { path, state: Mutex::new(state) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn save(&self, state: &State) {
        let saved = Saved { devices: state.devices.clone(), values: state.values.clone(), commands: state.commands.clone() };
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string(&saved) {
            let tmp = self.path.with_extension("json.tmp");
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, &self.path);
            }
        }
    }

    pub fn list(&self) -> Vec<DeviceView> {
        let state = self.lock();
        state
            .devices
            .iter()
            .map(|device| {
                let simulated = device.is_simulated();
                let mut device = device.clone();
                mask(&mut device);
                DeviceView { values: state.values.get(&device.id).cloned().unwrap_or_default(), device, simulated }
            })
            .collect()
    }

    pub fn summaries(&self) -> Vec<DeviceSummary> {
        let state = self.lock();
        state
            .devices
            .iter()
            .map(|device| {
                let values = state.values.get(&device.id);
                let sample = |key: &str| values.and_then(|v| v.get(key));
                DeviceSummary {
                    id: device.id.clone(),
                    name: device.name.clone(),
                    zone: device.zone.clone(),
                    module: device.module.clone(),
                    enabled: device.enabled,
                    attributes: device
                        .attributes
                        .iter()
                        .map(|a| SummaryItem { key: a.key.clone(), label: a.label.clone(), kind: a.kind, unit: a.unit.clone(), value: sample(&a.key).map(|s| s.value.clone()), ts: sample(&a.key).map(|s| s.ts), permission: None })
                        .collect(),
                    controls: device
                        .controls
                        .iter()
                        .map(|c| SummaryItem { key: c.key.clone(), label: c.label.clone(), kind: c.kind, unit: c.unit.clone(), value: sample(&c.key).map(|s| s.value.clone()), ts: sample(&c.key).map(|s| s.ts), permission: Some(c.permission) })
                        .collect(),
                }
            })
            .collect()
    }

    /// The stored device, tokens included.
    pub fn get(&self, id: &str) -> Option<Device> {
        self.lock().devices.iter().find(|d| d.id == id).cloned()
    }

    /// Create (no id) or replace (with id) a device. A new simulated device
    /// starts with its module's values.
    pub fn put(&self, mut device: Device, now: u64) -> Result<Device, String> {
        device.validate()?;
        let mut state = self.lock();
        if device.id.is_empty() {
            device.id = format!("d{}", &crate::pairing::random_session()[..10]);
            device.created_at = now;
        }
        match state.devices.iter().position(|d| d.id == device.id) {
            Some(index) => {
                let old = state.devices[index].clone();
                device.created_at = old.created_at;
                unmask(&mut device, &old);
                // Watch links belong to the node, not the screens' copy.
                for attribute in &mut device.attributes {
                    if attribute.watch.is_none() {
                        attribute.watch = old.attribute(&attribute.key).and_then(|a| a.watch.clone());
                    }
                }
                state.devices[index] = device.clone();
            }
            None => {
                if device.is_simulated() {
                    state.values.insert(device.id.clone(), initial_values(&device, now));
                }
                state.devices.push(device.clone());
            }
        }
        self.save(&state);
        Ok(device)
    }

    pub fn remove(&self, id: &str) -> Option<Device> {
        let mut state = self.lock();
        let index = state.devices.iter().position(|d| d.id == id)?;
        let device = state.devices.remove(index);
        state.values.remove(id);
        state.ticked.remove(id);
        for command in state.commands.iter_mut().filter(|c| c.device_id == id && c.status == CommandStatus::Pending) {
            command.status = CommandStatus::Denied;
            command.detail = "The device was removed.".into();
        }
        self.save(&state);
        Some(device)
    }

    pub fn set_permission(&self, id: &str, key: &str, permission: Permission) -> Result<Control, String> {
        let mut state = self.lock();
        let device = state.devices.iter_mut().find(|d| d.id == id).ok_or("There is no device with that id.")?;
        let control = device.controls.iter_mut().find(|c| c.key == key).ok_or("That device has no such control.")?;
        control.permission = permission;
        let out = control.clone();
        self.save(&state);
        Ok(out)
    }

    pub fn link_watch(&self, id: &str, key: &str, watch: Option<String>) -> Result<(), String> {
        let mut state = self.lock();
        let device = state.devices.iter_mut().find(|d| d.id == id).ok_or("There is no device with that id.")?;
        let attribute = device.attributes.iter_mut().find(|a| a.key == key).ok_or("That device has no such attribute.")?;
        attribute.watch = watch;
        self.save(&state);
        Ok(())
    }

    /// Forget a watch that was deleted.
    pub fn unlink_watch(&self, watch_id: &str) {
        let mut state = self.lock();
        let mut changed = false;
        for attribute in state.devices.iter_mut().flat_map(|d| d.attributes.iter_mut()) {
            if attribute.watch.as_deref() == Some(watch_id) {
                attribute.watch = None;
                changed = true;
            }
        }
        if changed {
            self.save(&state);
        }
    }

    /// Record values for a device's attributes (or a driver reporting a
    /// control's state). Unknown keys and bad values are refused, all or
    /// nothing. Returns the attributes that changed, with their watch.
    pub fn record(&self, id: &str, updates: &serde_json::Map<String, Value>, source: &str, now: u64) -> Result<Vec<(Attribute, Value)>, String> {
        let mut state = self.lock();
        let device = state.devices.iter().find(|d| d.id == id).ok_or("There is no device with that id.")?.clone();
        let mut checked = Vec::new();
        for (key, value) in updates {
            let value = if let Some(attribute) = device.attribute(key) {
                coerce(attribute.kind, &attribute.options, None, None, value).map_err(|e| format!("{}: {e}", attribute.label))?
            } else if let Some(control) = device.control(key).filter(|c| c.kind != Kind::Action) {
                coerce(control.kind, &control.options, control.min, control.max, value).map_err(|e| format!("{}: {e}", control.label))?
            } else {
                return Err(format!("{} has no attribute “{key}”.", device.name));
            };
            checked.push((key.clone(), value));
        }
        let values = state.values.entry(id.to_string()).or_default();
        let mut changed = Vec::new();
        for (key, value) in checked {
            values.insert(key.clone(), Sample { value: value.clone(), ts: now, source: source.into() });
            if let Some(attribute) = device.attribute(&key) {
                changed.push((attribute.clone(), value));
            }
        }
        self.save(&state);
        Ok(changed)
    }

    /// Run the simulator for every simulated device. Returns, per device, the
    /// attributes that changed with their new values.
    pub fn tick(&self, now: u64) -> Vec<(Device, Vec<(Attribute, Value)>)> {
        let mut state = self.lock();
        let mut out = Vec::new();
        for device in state.devices.clone() {
            if !device.enabled || !device.is_simulated() {
                continue;
            }
            let last = *state.ticked.get(&device.id).unwrap_or(&now);
            state.ticked.insert(device.id.clone(), now);
            let values = state.values.entry(device.id.clone()).or_default();
            let changed = simulate(&device, values, now.saturating_sub(last), now);
            let changed: Vec<(Attribute, Value)> = changed.iter().filter_map(|key| Some((device.attribute(key)?.clone(), values.get(key)?.value.clone()))).collect();
            if !changed.is_empty() {
                out.push((device, changed));
            }
        }
        if !out.is_empty() {
            self.save(&state);
        }
        out
    }

    /// Apply a command to a simulated device. Returns what happened and the
    /// attributes it changed.
    pub fn apply_simulated(&self, device: &Device, key: &str, value: &Value, by: &str, now: u64) -> Result<(String, Vec<(Attribute, Value)>), String> {
        let mut state = self.lock();
        let values = state.values.entry(device.id.clone()).or_default();
        let before = values.clone();
        let detail = apply_simulated(device, values, key, value, now, by)?;
        let changed = device
            .attributes
            .iter()
            .filter_map(|a| {
                let now_value = values.get(&a.key)?;
                (before.get(&a.key) != Some(now_value)).then(|| (a.clone(), now_value.value.clone()))
            })
            .collect();
        self.save(&state);
        Ok((detail, changed))
    }

    /// Note a control's new state after a command ran on a real device.
    pub fn set_control_value(&self, id: &str, key: &str, value: Value, by: &str, now: u64) {
        let mut state = self.lock();
        if !value.is_null() {
            state.values.entry(id.to_string()).or_default().insert(key.to_string(), Sample { value, ts: now, source: by.into() });
            self.save(&state);
        }
    }

    // ---- network feeds

    /// Devices with network feeds that are due a read; claims them.
    pub fn due_polls(&self, now: u64) -> Vec<Device> {
        let mut state = self.lock();
        let due: Vec<Device> = state
            .devices
            .iter()
            .filter(|d| d.enabled && d.attributes.iter().any(|a| matches!(a.feed, Feed::Http { .. })))
            .filter(|d| !state.polling.contains(&d.id))
            .filter(|d| state.ticked.get(&d.id).map_or(true, |at| now.saturating_sub(*at) + 1000 >= d.interval_s as u64 * 1000))
            .cloned()
            .collect();
        for device in &due {
            state.polling.insert(device.id.clone());
            state.ticked.insert(device.id.clone(), now);
        }
        due
    }

    pub fn end_poll(&self, id: &str) {
        self.lock().polling.remove(id);
    }

    // ---- commands

    pub fn commands(&self) -> Vec<Command> {
        let mut list = self.lock().commands.clone();
        list.reverse();
        list
    }

    pub fn command(&self, id: &str) -> Option<Command> {
        self.lock().commands.iter().find(|c| c.id == id).cloned()
    }

    pub fn push_command(&self, command: Command) {
        let mut state = self.lock();
        match state.commands.iter_mut().find(|c| c.id == command.id) {
            Some(existing) => *existing = command,
            None => state.commands.push(command),
        }
        // Drop the oldest finished ones; never one still waiting.
        while state.commands.len() > COMMANDS {
            let Some(index) = state.commands.iter().position(|c| !matches!(c.status, CommandStatus::Pending | CommandStatus::Queued)) else { break };
            state.commands.remove(index);
        }
        self.save(&state);
    }

    /// Hand a driver its queued commands, oldest first, marking them sent.
    pub fn collect(&self, device_id: &str) -> Vec<Command> {
        let mut state = self.lock();
        let mut out = Vec::new();
        for command in state.commands.iter_mut().filter(|c| c.device_id == device_id && c.status == CommandStatus::Queued) {
            command.status = CommandStatus::Sent;
            out.push(command.clone());
        }
        if !out.is_empty() {
            self.save(&state);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn module(id: &str) -> Device {
        modules().into_iter().find(|m| m.id == id).unwrap().device
    }

    fn store() -> (DeviceStore, tempdir::Dir) {
        let dir = tempdir::Dir::new();
        (DeviceStore::open(dir.0.join("devices.json")), dir)
    }

    /// A throwaway directory, removed on drop.
    mod tempdir {
        pub struct Dir(pub std::path::PathBuf);
        impl Dir {
            pub fn new() -> Self {
                let path = std::env::temp_dir().join(format!("inferN-devices-{}", crate::pairing::random_session()));
                std::fs::create_dir_all(&path).unwrap();
                Self(path)
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    #[test]
    fn built_in_modules_are_valid() {
        for m in modules() {
            let mut device = m.device.clone();
            device.validate().unwrap_or_else(|e| panic!("{}: {e}", m.id));
            assert!(device.is_simulated());
            assert_eq!(device.module, m.id);
        }
    }

    #[test]
    fn values_are_checked_against_the_manifest() {
        let options = vec!["Quiet".to_string(), "Deep".to_string()];
        assert_eq!(coerce(Kind::Choice, &options, None, None, &json!("deep")).unwrap(), json!("Deep"));
        assert!(coerce(Kind::Choice, &options, None, None, &json!("Turbo")).is_err());
        assert_eq!(coerce(Kind::Bool, &[], None, None, &json!("on")).unwrap(), json!(true));
        assert_eq!(coerce(Kind::Number, &[], Some(0.0), Some(100.0), &json!("42,5")).unwrap(), json!(42.5));
        assert!(coerce(Kind::Number, &[], Some(0.0), Some(100.0), &json!(140)).is_err());
    }

    #[test]
    fn a_bad_manifest_is_refused() {
        let mut device = module("robot-vacuum");
        device.controls.push(Control { key: "battery".into(), ..Default::default() });
        assert!(device.validate().unwrap_err().contains("used twice"));
        let mut device = Device { name: "Pump".into(), ..Default::default() };
        device.controls.push(Control { key: "speed".into(), kind: Kind::Choice, ..Default::default() });
        assert!(device.validate().unwrap_err().contains("no options"));
    }

    #[test]
    fn the_vacuum_cleans_drains_and_returns() {
        let device = module("robot-vacuum");
        let mut values = initial_values(&device, 0);
        apply_simulated(&device, &mut values, "cleaning", &json!(true), 0, "test").unwrap();
        assert_eq!(text(&values, "status"), "Cleaning");
        // 40 minutes of standard suction: 80% of the battery, so it heads home.
        let changed = simulate(&device, &mut values, 40 * 60_000 + 1, 40 * 60_000 + 1);
        assert!(changed.contains(&"battery".to_string()));
        assert_eq!(text(&values, "status"), "Returning");
        assert_eq!(values["cleaning"].value, json!(false));
        simulate(&device, &mut values, 31_000, 40 * 60_000 + 31_002);
        assert_eq!(text(&values, "status"), "Docked");
        // Too flat to start again.
        assert!(apply_simulated(&device, &mut values, "cleaning", &json!(true), 0, "test").is_err());
    }

    #[test]
    fn an_avoided_room_is_left_out() {
        let device = module("robot-vacuum");
        let mut values = initial_values(&device, 0);
        apply_simulated(&device, &mut values, "avoid", &json!("Kitchen"), 0, "test").unwrap();
        apply_simulated(&device, &mut values, "cleaning", &json!(true), 0, "test").unwrap();
        for minute in 1..12u64 {
            simulate(&device, &mut values, 60_000, minute * 60_000);
            assert_ne!(text(&values, "room"), "Kitchen");
        }
    }

    #[test]
    fn a_power_cut_drops_the_load() {
        let (store, _dir) = store();
        let device = store.put(module("room-circuits"), 1).unwrap();
        let mut cut = serde_json::Map::new();
        cut.insert("kitchen".into(), json!("off"));
        store.record(&device.id, &cut, "test", 2).unwrap();
        let ticked = store.tick(3);
        let (_, changed) = ticked.iter().find(|(d, _)| d.id == device.id).unwrap();
        assert_eq!(changed[0].0.key, "load");
        assert_eq!(changed[0].1, json!(470.0));
    }

    #[test]
    fn unknown_keys_change_nothing() {
        let (store, _dir) = store();
        let device = store.put(module("room-circuits"), 1).unwrap();
        let mut update = serde_json::Map::new();
        update.insert("kitchen".into(), json!(false));
        update.insert("garage".into(), json!(true));
        assert!(store.record(&device.id, &update, "test", 2).is_err());
        assert_eq!(store.list()[0].values["kitchen"].value, json!(true));
    }

    #[test]
    fn tokens_are_masked_and_kept() {
        let (store, _dir) = store();
        let mut device = Device { name: "Pump".into(), ..Default::default() };
        device.attributes.push(Attribute { key: "flow".into(), feed: Feed::Http { url: "http://pump.local/state".into(), path: "flow".into(), token: Some("secret".into()) }, ..Default::default() });
        let saved = store.put(device, 1).unwrap();
        let shown = store.list().remove(0).device;
        assert!(matches!(&shown.attributes[0].feed, Feed::Http { token: Some(t), .. } if t == MASK));
        store.put(shown, 2).unwrap();
        assert!(matches!(&store.get(&saved.id).unwrap().attributes[0].feed, Feed::Http { token: Some(t), .. } if t == "secret"));
    }

    #[test]
    fn a_driver_collects_its_commands_once() {
        let (store, _dir) = store();
        let command = |id: &str, status| Command { id: id.into(), device_id: "d1".into(), device_name: "Pump".into(), control: "run".into(), label: "Run".into(), value: json!(true), by: "test".into(), at: 1, status, detail: String::new(), decided_by: None };
        store.push_command(command("c1", CommandStatus::Queued));
        store.push_command(command("c2", CommandStatus::Pending));
        assert_eq!(store.collect("d1").len(), 1);
        assert!(store.collect("d1").is_empty());
        assert_eq!(store.command("c1").unwrap().status, CommandStatus::Sent);
    }
}
