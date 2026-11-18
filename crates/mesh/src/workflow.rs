//! Deterministic workflows: typed inputs, fixed rules, retrieval, and model
//! calls constrained to a JSON schema.
//!
//! The same inputs against the same library produce the same output:
//! * inputs are validated and normalised before anything runs;
//! * `rules` steps are plain data lookups, no model involved;
//! * `llm` steps decode greedily (temperature 0, fixed seed) against a JSON
//!   Schema, and a reply that does not conform is retried, never returned;
//! * a run is keyed by a digest of the workflow, the inputs and (when it
//!   retrieves) the library, so repeating it returns the recorded result.

use crate::{
    protocol::{ContextItem, Privacy},
    util::now_ms,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, path::PathBuf, sync::Mutex};

const MAX_STEPS: usize = 12;
const DEFAULT_TEXT_LIMIT: usize = 8_000;

fn one() -> u32 { 1 }
fn yes() -> bool { true }
fn three() -> usize { 3 }
fn two() -> u32 { 2 }
fn device() -> Privacy { Privacy::Device }
fn seed() -> i64 { 42 }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldKind {
    String,
    Number,
    Integer,
    Boolean,
    Enum,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Field {
    pub name: String,
    #[serde(default)]
    pub label: String,
    #[serde(rename = "type", default = "default_kind")]
    pub kind: FieldKind,
    #[serde(default = "yes")]
    pub required: bool,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub default: Option<Value>,
    #[serde(default)]
    pub help: String,
    #[serde(default)]
    pub multiline: bool,
    #[serde(default)]
    pub max_length: Option<usize>,
}

fn default_kind() -> FieldKind { FieldKind::String }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cond {
    pub path: String,
    pub op: String,
    #[serde(default)]
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    /// All conditions must hold. An empty list always matches.
    #[serde(default)]
    pub when: Vec<Cond>,
    pub set: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Step {
    /// The first rule whose conditions hold decides the outputs.
    Rules {
        id: String,
        #[serde(default)]
        when: Vec<Cond>,
        rules: Vec<Rule>,
        #[serde(default)]
        default: Map<String, Value>,
    },
    Retrieve {
        id: String,
        #[serde(default)]
        when: Vec<Cond>,
        query: String,
        #[serde(default = "three")]
        limit: usize,
    },
    Llm {
        id: String,
        #[serde(default)]
        when: Vec<Cond>,
        prompt: String,
        #[serde(default)]
        system: Option<String>,
        schema: Value,
        #[serde(default)]
        max_tokens: Option<u32>,
        #[serde(default = "two")]
        retries: u32,
    },
}

impl Step {
    pub fn id(&self) -> &str {
        match self {
            Step::Rules { id, .. } | Step::Retrieve { id, .. } | Step::Llm { id, .. } => id,
        }
    }
    fn kind(&self) -> &'static str {
        match self {
            Step::Rules { .. } => "rules",
            Step::Retrieve { .. } => "retrieve",
            Step::Llm { .. } => "llm",
        }
    }
    fn when(&self) -> &[Cond] {
        match self {
            Step::Rules { when, .. } | Step::Retrieve { when, .. } | Step::Llm { when, .. } => when,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Workflow {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "one")]
    pub version: u32,
    #[serde(default)]
    pub inputs: Vec<Field>,
    pub steps: Vec<Step>,
    /// Name to value or `{{path}}` template. Empty means the last step's output.
    #[serde(default)]
    pub output: Map<String, Value>,
    /// How far model calls may travel. Defaults to this device.
    #[serde(default = "device")]
    pub privacy: Privacy,
    #[serde(default = "seed")]
    pub seed: i64,
    #[serde(default)]
    pub builtin: bool,
}

// ---- context lookup and templates ---------------------------------------------

fn lookup<'a>(ctx: &'a Value, path: &str) -> &'a Value {
    let mut current = ctx;
    for part in path.trim().split('.') {
        current = match current {
            Value::Object(map) => map.get(part).unwrap_or(&Value::Null),
            Value::Array(items) => part.parse::<usize>().ok().and_then(|i| items.get(i)).unwrap_or(&Value::Null),
            _ => &Value::Null,
        };
    }
    current
}

fn display(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Array(items) if items.iter().all(Value::is_string) => items.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    }
}

/// `{{path}}` tokens in `template`, as paths.
fn tokens(template: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        let Some(end) = rest[start..].find("}}") else { break };
        out.push(rest[start + 2..start + end].trim().to_string());
        rest = &rest[start + end + 2..];
    }
    out
}

/// A string that is exactly one token keeps the referenced value's type.
fn render(template: &Value, ctx: &Value) -> Value {
    match template {
        Value::String(text) => {
            let found = tokens(text);
            if found.len() == 1 && text.trim() == format!("{{{{{}}}}}", found[0]) {
                return lookup(ctx, &found[0]).clone();
            }
            let mut out = text.clone();
            for path in found {
                out = out.replace(&format!("{{{{{path}}}}}"), &display(lookup(ctx, &path)));
            }
            Value::String(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(|item| render(item, ctx)).collect()),
        Value::Object(map) => Value::Object(map.iter().map(|(k, v)| (k.clone(), render(v, ctx))).collect()),
        other => other.clone(),
    }
}

fn as_number(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| value.as_str().and_then(|s| s.trim().parse().ok()))
}

fn holds(cond: &Cond, ctx: &Value) -> bool {
    let left = lookup(ctx, &cond.path);
    let right = &cond.value;
    match cond.op.as_str() {
        "==" => left == right || matches!((as_number(left), as_number(right)), (Some(a), Some(b)) if left.is_number() && a == b),
        "!=" => !holds(&Cond { op: "==".into(), ..cond.clone() }, ctx),
        ">" | ">=" | "<" | "<=" => match (as_number(left), as_number(right)) {
            (Some(a), Some(b)) => match cond.op.as_str() {
                ">" => a > b,
                ">=" => a >= b,
                "<" => a < b,
                _ => a <= b,
            },
            _ => false,
        },
        "in" => right.as_array().is_some_and(|items| items.contains(left)),
        "not_in" => right.as_array().is_some_and(|items| !items.contains(left)),
        "contains" => match left {
            Value::String(text) => right.as_str().is_some_and(|needle| text.to_lowercase().contains(&needle.to_lowercase())),
            Value::Array(items) => items.contains(right),
            _ => false,
        },
        _ => false,
    }
}

const OPS: &[&str] = &["==", "!=", ">", ">=", "<", "<=", "in", "not_in", "contains"];

// ---- definition checks ----------------------------------------------------------

impl Workflow {
    /// Reject definitions that cannot run, before they are stored.
    pub fn validate(&self) -> Result<(), String> {
        let id_ok = |id: &str| !id.is_empty() && id.len() <= 48 && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
        if !id_ok(&self.id) {
            return Err("The workflow id must be 1-48 characters of a-z, 0-9, - or _.".into());
        }
        if self.name.trim().is_empty() {
            return Err("A workflow needs a name.".into());
        }
        if self.steps.is_empty() || self.steps.len() > MAX_STEPS {
            return Err(format!("A workflow needs 1-{MAX_STEPS} steps."));
        }
        let mut known: Vec<String> = Vec::new();
        for field in &self.inputs {
            if !id_ok(&field.name) || known.contains(&field.name) {
                return Err(format!("Input “{}” has an invalid or repeated name.", field.name));
            }
            if field.kind == FieldKind::Enum && field.options.is_empty() {
                return Err(format!("Input “{}” is an enum with no options.", field.name));
            }
            known.push(field.name.clone());
        }
        let roots = |known: &[String], template: &str| -> Result<(), String> {
            for path in tokens(template) {
                let root = path.split('.').next().unwrap_or_default();
                if !known.iter().any(|k| k == root) {
                    return Err(format!("“{{{{{path}}}}}” refers to “{root}”, which is not an input or an earlier step."));
                }
            }
            Ok(())
        };
        fn walk(value: &Value, visit: &mut dyn FnMut(&str) -> Result<(), String>) -> Result<(), String> {
            match value {
                Value::String(text) => visit(text),
                Value::Array(items) => items.iter().try_for_each(|item| walk(item, visit)),
                Value::Object(map) => map.values().try_for_each(|item| walk(item, visit)),
                _ => Ok(()),
            }
        }
        for step in &self.steps {
            if !id_ok(step.id()) || known.iter().any(|k| k == step.id()) {
                return Err(format!("Step id “{}” is invalid or already used.", step.id()));
            }
            for cond in step.when().iter().chain(match step {
                Step::Rules { rules, .. } => rules.iter().flat_map(|r| r.when.iter()).collect::<Vec<_>>(),
                _ => vec![],
            }) {
                if !OPS.contains(&cond.op.as_str()) {
                    return Err(format!("Unknown condition operator “{}”. Use one of {}.", cond.op, OPS.join(" ")));
                }
                roots(&known, &format!("{{{{{}}}}}", cond.path))?;
            }
            match step {
                Step::Rules { rules, default, .. } => {
                    for set in rules.iter().map(|r| &r.set).chain(std::iter::once(default)) {
                        walk(&Value::Object(set.clone()), &mut |text| roots(&known, text))?;
                    }
                }
                Step::Retrieve { query, limit, .. } => {
                    roots(&known, query)?;
                    if *limit == 0 || *limit > 8 {
                        return Err("A retrieve step returns 1-8 passages.".into());
                    }
                }
                Step::Llm { prompt, system, schema, .. } => {
                    roots(&known, prompt)?;
                    if let Some(system) = system {
                        roots(&known, system)?;
                    }
                    if schema.get("type").and_then(Value::as_str) != Some("object") || !schema.get("properties").is_some_and(Value::is_object) {
                        return Err(format!("The schema of step “{}” must be an object schema with properties.", step.id()));
                    }
                }
            }
            known.push(step.id().to_string());
        }
        walk(&Value::Object(self.output.clone()), &mut |text| roots(&known, text))
    }

    fn retrieves(&self) -> bool {
        self.steps.iter().any(|s| matches!(s, Step::Retrieve { .. }))
    }

    /// Check and coerce raw form or JSON inputs into the declared types.
    pub fn normalize_inputs(&self, raw: &Value) -> Result<Map<String, Value>, String> {
        let given = match raw {
            Value::Object(map) => map.clone(),
            Value::Null => Map::new(),
            _ => return Err("Inputs must be an object.".into()),
        };
        if let Some(unknown) = given.keys().find(|key| !self.inputs.iter().any(|f| &f.name == *key)) {
            return Err(format!("“{unknown}” is not an input of this workflow."));
        }
        let mut out = Map::new();
        for field in &self.inputs {
            let label = if field.label.is_empty() { &field.name } else { &field.label };
            let value = match given.get(&field.name).filter(|v| !v.is_null() && v.as_str().map_or(true, |s| !s.trim().is_empty())) {
                Some(value) => value.clone(),
                None => match &field.default {
                    Some(default) => default.clone(),
                    None if field.required => return Err(format!("{label} is required.")),
                    None => continue,
                },
            };
            let number = |value: &Value| as_number(value).filter(|n| n.is_finite()).ok_or_else(|| format!("{label} must be a number."));
            let normalized = match field.kind {
                FieldKind::String => {
                    let text = value.as_str().map(str::trim).ok_or_else(|| format!("{label} must be text."))?;
                    let limit = field.max_length.unwrap_or(DEFAULT_TEXT_LIMIT);
                    if text.chars().count() > limit {
                        return Err(format!("{label} is longer than {limit} characters."));
                    }
                    Value::String(text.to_string())
                }
                FieldKind::Number | FieldKind::Integer => {
                    let n = number(&value)?;
                    if field.kind == FieldKind::Integer && n.fract() != 0.0 {
                        return Err(format!("{label} must be a whole number."));
                    }
                    if field.min.is_some_and(|min| n < min) || field.max.is_some_and(|max| n > max) {
                        return Err(format!("{label} must be between {} and {}.", field.min.map_or("-∞".into(), |m| m.to_string()), field.max.map_or("∞".into(), |m| m.to_string())));
                    }
                    if n.fract() == 0.0 && n.abs() < 1e15 { json!(n as i64) } else { json!(n) }
                }
                FieldKind::Boolean => match &value {
                    Value::Bool(b) => json!(b),
                    Value::String(s) if s == "true" => json!(true),
                    Value::String(s) if s == "false" => json!(false),
                    _ => return Err(format!("{label} must be true or false.")),
                },
                FieldKind::Enum => {
                    let choice = value.as_str().ok_or_else(|| format!("{label} must be one of the options."))?;
                    if !field.options.iter().any(|o| o == choice) {
                        return Err(format!("{label} must be one of: {}.", field.options.join(", ")));
                    }
                    Value::String(choice.to_string())
                }
            };
            out.insert(field.name.clone(), normalized);
        }
        Ok(out)
    }
}

// ---- JSON Schema subset -----------------------------------------------------------

/// Check `value` against the schema keywords workflows use. Returns every problem.
pub fn schema_errors(schema: &Value, value: &Value) -> Vec<String> {
    fn walk(schema: &Value, value: &Value, path: &str, out: &mut Vec<String>) {
        let here = if path.is_empty() { "the reply".to_string() } else { path.to_string() };
        if let Some(kind) = schema.get("type").and_then(Value::as_str) {
            let ok = match kind {
                "string" => value.is_string(),
                "number" => value.is_number(),
                "integer" => value.is_i64() || value.is_u64() || value.as_f64().is_some_and(|n| n.fract() == 0.0),
                "boolean" => value.is_boolean(),
                "array" => value.is_array(),
                "object" => value.is_object(),
                "null" => value.is_null(),
                _ => true,
            };
            if !ok {
                out.push(format!("{here} must be {kind}"));
                return;
            }
        }
        if let Some(options) = schema.get("enum").and_then(Value::as_array) {
            if !options.contains(value) {
                out.push(format!("{here} must be one of {}", options.iter().map(|o| o.to_string()).collect::<Vec<_>>().join(", ")));
            }
        }
        if let (Some(text), Some(max)) = (value.as_str(), schema.get("maxLength").and_then(Value::as_u64)) {
            if text.chars().count() as u64 > max {
                out.push(format!("{here} is longer than {max} characters"));
            }
        }
        if let (Some(text), Some(min)) = (value.as_str(), schema.get("minLength").and_then(Value::as_u64)) {
            if (text.chars().count() as u64) < min {
                out.push(format!("{here} is shorter than {min} characters"));
            }
        }
        if let Some(n) = value.as_f64() {
            if schema.get("minimum").and_then(Value::as_f64).is_some_and(|min| n < min) {
                out.push(format!("{here} is below the minimum"));
            }
            if schema.get("maximum").and_then(Value::as_f64).is_some_and(|max| n > max) {
                out.push(format!("{here} is above the maximum"));
            }
        }
        if let Some(items) = value.as_array() {
            if schema.get("maxItems").and_then(Value::as_u64).is_some_and(|max| items.len() as u64 > max) {
                out.push(format!("{here} has too many items"));
            }
            if schema.get("minItems").and_then(Value::as_u64).is_some_and(|min| (items.len() as u64) < min) {
                out.push(format!("{here} has too few items"));
            }
            if let Some(item_schema) = schema.get("items") {
                for (index, item) in items.iter().enumerate() {
                    walk(item_schema, item, &format!("{path}[{index}]"), out);
                }
            }
        }
        if let Some(map) = value.as_object() {
            let properties = schema.get("properties").and_then(Value::as_object);
            for required in schema.get("required").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                if !map.contains_key(required) {
                    out.push(format!("{here} is missing “{required}”"));
                }
            }
            for (key, item) in map {
                match properties.and_then(|p| p.get(key)) {
                    Some(sub) => walk(sub, item, &if path.is_empty() { key.clone() } else { format!("{path}.{key}") }, out),
                    None if schema.get("additionalProperties") == Some(&Value::Bool(false)) => out.push(format!("{here} has an unexpected field “{key}”")),
                    None => {}
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(schema, value, "", &mut out);
    out
}

/// Which writing systems a text uses, as a bit set.
fn scripts(text: &str) -> u8 {
    text.chars().fold(0, |mask, c| {
        mask | match c as u32 {
            0x3400..=0x4DBF | 0x4E00..=0x9FFF => 1,
            0x3040..=0x30FF => 2,
            0xAC00..=0xD7AF => 4,
            0x0400..=0x04FF => 8,
            0x0600..=0x06FF => 16,
            0x0900..=0x097F => 32,
            0x0E00..=0x0E7F => 64,
            _ => 0,
        }
    })
}

/// Small models sometimes slip a few characters of another language into an
/// answer. A reply that uses a script absent from the input is rejected.
fn script_drift(input: &str, reply: &str) -> bool {
    scripts(reply) & !scripts(input) != 0
}

/// Parse a model reply as a JSON object, tolerating fences and surrounding prose.
pub fn parse_json(text: &str) -> Result<Value, String> {
    let trimmed = text.trim().trim_start_matches("```json").trim_start_matches("```").trim_end_matches("```").trim();
    serde_json::from_str(trimmed).or_else(|first| {
        let (start, end) = (trimmed.find('{'), trimmed.rfind('}'));
        match (start, end) {
            (Some(s), Some(e)) if e > s => serde_json::from_str(&trimmed[s..=e]).map_err(|e| e.to_string()),
            _ => Err(first.to_string()),
        }
    })
}

// ---- running ------------------------------------------------------------------------

pub struct LlmCall {
    pub system: String,
    pub prompt: String,
    pub schema: Value,
    pub max_tokens: u32,
    pub seed: i64,
    pub privacy: Privacy,
}

/// What a workflow needs from the node that runs it.
pub trait Env {
    fn retrieve(&self, query: &str, limit: usize) -> Vec<ContextItem>;
    /// Returns the reply text and a label of what produced it.
    fn generate(&self, call: &LlmCall) -> Result<(String, String), String>;
    fn library_digest(&self) -> String;
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StepTrace {
    pub id: String,
    pub kind: String,
    pub skipped: bool,
    pub output: Value,
    pub ms: u64,
    /// Model used and attempts for `llm` steps.
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Run {
    pub workflow: String,
    pub version: u32,
    pub inputs: Value,
    pub output: Value,
    pub trace: Vec<StepTrace>,
    /// Identifies the question: workflow, inputs and (if it retrieves) library.
    pub digest: String,
    /// Identifies the answer.
    pub output_hash: String,
    pub cached: bool,
    pub ran_at: u64,
    pub took_ms: u64,
}

fn short_hash(value: &Value) -> String {
    hex::encode(&Sha256::digest(value.to_string().as_bytes())[..8])
}

/// `serde_json` keeps keys sorted, so equal values always hash equally.
pub fn run_digest(workflow: &Workflow, inputs: &Map<String, Value>, library: &str) -> String {
    let mut definition = workflow.clone();
    definition.builtin = false;
    short_hash(&json!({
        "workflow": definition,
        "inputs": inputs,
        "library": if workflow.retrieves() { library } else { "" },
    }))
}

pub fn run(workflow: &Workflow, raw_inputs: &Value, env: &dyn Env) -> Result<Run, String> {
    let started = std::time::Instant::now();
    let inputs = workflow.normalize_inputs(raw_inputs)?;
    let digest = run_digest(workflow, &inputs, &env.library_digest());
    let mut ctx = Value::Object(inputs.clone());
    let mut trace = Vec::new();

    for step in &workflow.steps {
        let step_started = std::time::Instant::now();
        let mut note = None;
        let skipped = !step.when().iter().all(|cond| holds(cond, &ctx));
        let output = if skipped {
            Value::Null
        } else {
            match step {
                Step::Rules { rules, default, .. } => {
                    let chosen = rules.iter().find(|rule| rule.when.iter().all(|cond| holds(cond, &ctx))).map_or(default, |rule| &rule.set);
                    render(&Value::Object(chosen.clone()), &ctx)
                }
                Step::Retrieve { query, limit, .. } => {
                    let query = display(&render(&Value::String(query.clone()), &ctx));
                    let found = env.retrieve(&query, *limit);
                    let text = found.iter().enumerate().map(|(i, c)| format!("[{}] {}\n{}", i + 1, c.title, c.body)).collect::<Vec<_>>().join("\n\n");
                    json!({
                        "count": found.len(),
                        "titles": found.iter().map(|c| c.title.clone()).collect::<Vec<_>>(),
                        "text": if text.is_empty() { "(no matching sources)".to_string() } else { text },
                    })
                }
                Step::Llm { id, prompt, system, schema, max_tokens, retries, .. } => {
                    let base = display(&render(&Value::String(prompt.clone()), &ctx));
                    let system = system.as_ref().map(|s| display(&render(&Value::String(s.clone()), &ctx))).unwrap_or_else(|| {
                        "You complete one step of a deterministic workflow. Use only the inputs and evidence you are given. Reply with a single JSON object that matches the schema, with no commentary.".into()
                    });
                    let mut feedback = String::new();
                    let mut result = Err(String::new());
                    for attempt in 0..=*retries {
                        let call = LlmCall {
                            system: system.clone(),
                            prompt: format!("{base}\n\nReply with JSON matching this schema:\n{}{feedback}", schema),
                            schema: schema.clone(),
                            max_tokens: max_tokens.unwrap_or(500),
                            seed: workflow.seed,
                            privacy: workflow.privacy,
                        };
                        let (text, served) = env.generate(&call).map_err(|e| format!("Step “{id}” could not run a model: {e}"))?;
                        let verdict = parse_json(&text).and_then(|value| {
                            let problems = schema_errors(schema, &value);
                            if !problems.is_empty() {
                                Err(problems.join("; "))
                            } else if script_drift(&format!("{system}{base}"), &text) {
                                Err("it contains characters from a writing system that the input does not use; write in the language of the input".to_string())
                            } else {
                                Ok(value)
                            }
                        });
                        match verdict {
                            Ok(value) => {
                                note = Some(format!("{served}{}", if attempt > 0 { format!(" · {} attempts", attempt + 1) } else { String::new() }));
                                result = Ok(value);
                                break;
                            }
                            Err(problem) => {
                                feedback = format!("\n\nYour previous reply was rejected: {problem}. Reply again with valid JSON only.");
                                result = Err(problem);
                            }
                        }
                    }
                    result.map_err(|problem| format!("Step “{id}” did not produce a valid reply after {} attempts: {problem}", retries + 1))?
                }
            }
        };
        if let Value::Object(map) = &mut ctx {
            map.insert(step.id().to_string(), output.clone());
        }
        trace.push(StepTrace {
            id: step.id().to_string(),
            kind: step.kind().to_string(),
            skipped,
            output,
            ms: step_started.elapsed().as_millis() as u64,
            note,
        });
    }

    let output = if workflow.output.is_empty() {
        trace.last().map(|t| t.output.clone()).unwrap_or(Value::Null)
    } else {
        render(&Value::Object(workflow.output.clone()), &ctx)
    };
    Ok(Run {
        workflow: workflow.id.clone(),
        version: workflow.version,
        inputs: Value::Object(inputs),
        output_hash: short_hash(&output),
        output,
        trace,
        digest,
        cached: false,
        ran_at: now_ms(),
        took_ms: started.elapsed().as_millis() as u64,
    })
}

// ---- storage ------------------------------------------------------------------------

const BUILTIN: &[&str] = &[
    include_str!("../workflows/cold-chain-triage.json"),
    include_str!("../workflows/equipment-fault-intake.json"),
    include_str!("../workflows/document-abstract.json"),
];

pub fn builtin() -> Vec<Workflow> {
    BUILTIN
        .iter()
        .map(|text| {
            let mut workflow: Workflow = serde_json::from_str(text).expect("built-in workflow parses");
            workflow.builtin = true;
            workflow
        })
        .collect()
}

/// Built-in workflows ship with the app; custom ones live on this device, and
/// finished runs are kept so a repeated question returns the recorded answer.
pub struct WorkflowStore {
    dir: PathBuf,
    custom: Mutex<HashMap<String, Workflow>>,
}

const MAX_CACHED_RUNS: usize = 400;

impl WorkflowStore {
    pub fn open(dir: PathBuf) -> Self {
        let mut custom = HashMap::new();
        for entry in std::fs::read_dir(dir.join("custom")).into_iter().flatten().flatten() {
            let workflow = std::fs::read_to_string(entry.path()).ok().and_then(|t| serde_json::from_str::<Workflow>(&t).ok());
            if let Some(mut workflow) = workflow.filter(|w| w.validate().is_ok()) {
                workflow.builtin = false;
                custom.insert(workflow.id.clone(), workflow);
            }
        }
        Self { dir, custom: Mutex::new(custom) }
    }

    pub fn list(&self) -> Vec<Workflow> {
        let mut all = builtin();
        let custom = self.custom.lock().unwrap_or_else(|p| p.into_inner());
        all.retain(|w| !custom.contains_key(&w.id));
        all.extend(custom.values().cloned());
        all.sort_by(|a, b| b.builtin.cmp(&a.builtin).then(a.name.cmp(&b.name)));
        all
    }

    pub fn get(&self, id: &str) -> Option<Workflow> {
        self.list().into_iter().find(|w| w.id == id)
    }

    pub fn put(&self, mut workflow: Workflow) -> Result<Workflow, String> {
        workflow.validate()?;
        if builtin().iter().any(|b| b.id == workflow.id) {
            return Err("That id belongs to a built-in workflow. Choose another.".into());
        }
        workflow.builtin = false;
        let dir = self.dir.join("custom");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::fs::write(dir.join(format!("{}.json", workflow.id)), serde_json::to_string_pretty(&workflow).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        self.custom.lock().unwrap_or_else(|p| p.into_inner()).insert(workflow.id.clone(), workflow.clone());
        Ok(workflow)
    }

    pub fn remove(&self, id: &str) -> Result<bool, String> {
        let removed = self.custom.lock().unwrap_or_else(|p| p.into_inner()).remove(id).is_some();
        if removed {
            let _ = std::fs::remove_file(self.dir.join("custom").join(format!("{id}.json")));
        }
        Ok(removed)
    }

    fn run_path(&self, digest: &str) -> PathBuf {
        self.dir.join("runs").join(format!("{digest}.json"))
    }

    pub fn recorded(&self, digest: &str) -> Option<Run> {
        let run: Run = serde_json::from_str(&std::fs::read_to_string(self.run_path(digest)).ok()?).ok()?;
        Some(Run { cached: true, ..run })
    }

    pub fn record(&self, run: &Run) {
        let dir = self.dir.join("runs");
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        if let Ok(text) = serde_json::to_string(run) {
            let _ = std::fs::write(self.run_path(&run.digest), text);
        }
        // Keep the newest runs only.
        let mut files: Vec<_> = std::fs::read_dir(&dir).into_iter().flatten().flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
        if files.len() > MAX_CACHED_RUNS {
            files.sort();
            for (_, path) in files.iter().take(files.len() - MAX_CACHED_RUNS) {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Fake {
        replies: Vec<&'static str>,
        calls: AtomicUsize,
    }

    impl Env for Fake {
        fn retrieve(&self, query: &str, _limit: usize) -> Vec<ContextItem> {
            vec![ContextItem { title: "Cold chain SOP".into(), body: format!("Check seals. (query: {query})"), score: 0.9 }]
        }
        fn generate(&self, _call: &LlmCall) -> Result<(String, String), String> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            Ok((self.replies[n.min(self.replies.len() - 1)].to_string(), "fake-model".into()))
        }
        fn library_digest(&self) -> String {
            "lib1".into()
        }
    }

    fn cold_chain() -> Workflow {
        builtin().into_iter().find(|w| w.id == "cold-chain-triage").unwrap()
    }

    #[test]
    fn every_built_in_workflow_is_valid() {
        for workflow in builtin() {
            workflow.validate().unwrap_or_else(|e| panic!("{}: {e}", workflow.id));
        }
    }

    #[test]
    fn inputs_are_coerced_checked_and_defaulted() {
        let wf = cold_chain();
        let ok = wf.normalize_inputs(&json!({"temp_c": "6.5", "minutes_above_limit": "30"})).unwrap();
        assert_eq!(ok["temp_c"], json!(6.5));
        assert_eq!(ok["minutes_above_limit"], json!(30));
        assert_eq!(ok["product"], json!("dairy"));
        assert_eq!(wf.normalize_inputs(&json!({"temp_c": 5, "product": "lava"})).unwrap_err(), "Product must be one of: dairy, meat, produce, frozen, pharma, other.");
        assert!(wf.normalize_inputs(&json!({})).unwrap_err().contains("required"));
        assert!(wf.normalize_inputs(&json!({"temp_c": 5, "extra": 1})).unwrap_err().contains("not an input"));
        assert!(wf.normalize_inputs(&json!({"temp_c": 500})).unwrap_err().contains("between"));
        assert!(wf.normalize_inputs(&json!({"temp_c": 4, "minutes_above_limit": 1.5})).unwrap_err().contains("whole number"));
    }

    #[test]
    fn severity_comes_from_rules_and_never_from_the_model() {
        let wf = cold_chain();
        // A model that tries to downgrade the severity cannot: the field is not in its schema.
        let env = Fake { replies: vec![r#"{"corrective_actions":["Check door seals"],"log_entry":"Logged."}"#], calls: AtomicUsize::new(0) };
        let severity = |temp: f64, minutes: i64, product: &str| {
            run(&wf, &json!({"temp_c": temp, "minutes_above_limit": minutes, "product": product}), &env).unwrap().output["severity"].clone()
        };
        assert_eq!(severity(3.0, 0, "dairy"), "ok");
        assert_eq!(severity(5.0, 20, "dairy"), "warning");
        assert_eq!(severity(5.0, 121, "dairy"), "critical");
        assert_eq!(severity(9.0, 1, "meat"), "critical");
        assert_eq!(severity(-17.0, 0, "frozen"), "warning");
        assert_eq!(severity(-10.0, 0, "frozen"), "critical");
        assert_eq!(severity(1.0, 5, "pharma"), "critical");
        assert_eq!(severity(5.0, 0, "pharma"), "ok");
    }

    #[test]
    fn identical_inputs_give_identical_output_and_digest() {
        let wf = cold_chain();
        let reply = r#"{"corrective_actions":["Check door seals","Inspect compressor relay"],"log_entry":"Cold room 1 at 6 C for 30 min."}"#;
        let (a, b) = (
            run(&wf, &json!({"temp_c": 6, "minutes_above_limit": 30}), &Fake { replies: vec![reply], calls: AtomicUsize::new(0) }).unwrap(),
            run(&wf, &json!({"minutes_above_limit": 30, "temp_c": 6.0}), &Fake { replies: vec![reply], calls: AtomicUsize::new(0) }).unwrap(),
        );
        assert_eq!(a.output, b.output);
        assert_eq!(a.digest, b.digest);
        assert_eq!(a.output_hash, b.output_hash);
        assert_eq!(a.output["reading_c"], json!(6));
        assert_eq!(a.output["sources"], json!(["Cold chain SOP"]));
        let other = run(&wf, &json!({"temp_c": 7, "minutes_above_limit": 30}), &Fake { replies: vec![reply], calls: AtomicUsize::new(0) }).unwrap();
        assert_ne!(a.digest, other.digest);
    }

    #[test]
    fn a_reply_that_breaks_the_schema_is_retried_then_refused() {
        let wf = cold_chain();
        let input = json!({"temp_c": 6});
        let flaky = Fake { replies: vec!["Sure! Here you go", r#"{"corrective_actions":["a"],"log_entry":"ok","severity":"ok"}"#, r#"{"corrective_actions":["Check seals"],"log_entry":"Logged."}"#], calls: AtomicUsize::new(0) };
        let run_ok = run(&wf, &input, &flaky).unwrap();
        assert_eq!(run_ok.output["corrective_actions"], json!(["Check seals"]));
        assert!(run_ok.trace.iter().find(|t| t.id == "advice").unwrap().note.as_ref().unwrap().contains("3 attempts"));
        let broken = Fake { replies: vec!["nonsense"], calls: AtomicUsize::new(0) };
        assert!(run(&wf, &input, &broken).unwrap_err().contains("did not produce a valid reply"));
    }

    #[test]
    fn steps_can_be_skipped_and_outputs_keep_their_types() {
        let wf = Workflow {
            id: "t".into(), name: "t".into(), description: String::new(), version: 1, builtin: false, seed: 1, privacy: Privacy::Device,
            inputs: vec![Field { name: "n".into(), label: String::new(), kind: FieldKind::Integer, required: true, options: vec![], min: None, max: None, default: None, help: String::new(), multiline: false, max_length: None }],
            steps: serde_json::from_value(json!([
                {"id":"r","kind":"rules","rules":[{"when":[{"path":"n","op":">","value":10}],"set":{"big":true,"label":"n={{n}}"}}],"default":{"big":false,"label":"small"}},
                {"id":"m","kind":"llm","when":[{"path":"r.big","op":"==","value":true}],"prompt":"x","schema":{"type":"object","properties":{}}}
            ])).unwrap(),
            output: serde_json::from_value(json!({"big":"{{r.big}}","label":"{{r.label}}","model":"{{m.x}}"})).unwrap(),
        };
        wf.validate().unwrap();
        let env = Fake { replies: vec!["{}"], calls: AtomicUsize::new(0) };
        let small = run(&wf, &json!({"n": 3}), &env).unwrap();
        assert_eq!(small.output, json!({"big": false, "label": "small", "model": null}));
        assert!(small.trace[1].skipped);
        assert_eq!(env.calls.load(Ordering::SeqCst), 0);
        let big = run(&wf, &json!({"n": 30}), &env).unwrap();
        assert_eq!(big.output["big"], json!(true));
        assert_eq!(big.output["label"], json!("n=30"));
    }

    #[test]
    fn broken_definitions_are_explained() {
        let mut wf = cold_chain();
        if let Step::Retrieve { query, .. } = &mut wf.steps[1] {
            *query = "{{zoen}} cold".into();
        }
        assert!(wf.validate().unwrap_err().contains("zoen"));
        let mut wf = cold_chain();
        wf.output.insert("x".into(), json!("{{advice.a}} {{later.b}}"));
        assert!(wf.validate().unwrap_err().contains("later"));
        let mut wf = cold_chain();
        if let Step::Rules { rules, .. } = &mut wf.steps[0] {
            rules[0].when[0].op = "~=".into();
        }
        assert!(wf.validate().unwrap_err().contains("operator"));
    }

    #[test]
    fn a_reply_that_drifts_into_another_script_is_retried() {
        assert!(script_drift("Cold room notes", r#"{"a":"check the 食品 seals"}"#));
        assert!(!script_drift("Cold room notes", r#"{"a":"check the seals — 4 °C"}"#));
        assert!(!script_drift("कर्कश शब्द notes", r#"{"a":"शब्द"}"#));
        let wf = cold_chain();
        let drifting = Fake { replies: vec![r#"{"corrective_actions":["Check 泵 seals"],"log_entry":"ok"}"#, r#"{"corrective_actions":["Check seals"],"log_entry":"ok"}"#], calls: AtomicUsize::new(0) };
        let outcome = run(&wf, &json!({"temp_c": 6}), &drifting).unwrap();
        assert_eq!(outcome.output["corrective_actions"], json!(["Check seals"]));
    }

    #[test]
    fn the_schema_subset_reports_every_problem() {
        let schema = json!({"type":"object","required":["a","b"],"additionalProperties":false,"properties":{
            "a":{"type":"string","enum":["x","y"]},"b":{"type":"array","maxItems":1,"items":{"type":"integer","maximum":5}}}});
        assert!(schema_errors(&schema, &json!({"a":"x","b":[3]})).is_empty());
        let errors = schema_errors(&schema, &json!({"a":"z","b":[9, 1],"c":1}));
        assert_eq!(errors.len(), 4, "{errors:?}");
    }

    #[test]
    fn runs_are_recorded_and_replayed() {
        let dir = std::env::temp_dir().join(format!("aetherion-wf-{}", crate::pairing::random_session()));
        let store = WorkflowStore::open(dir);
        let wf = cold_chain();
        let reply = r#"{"corrective_actions":["Check seals"],"log_entry":"Logged."}"#;
        let first = run(&wf, &json!({"temp_c": 6}), &Fake { replies: vec![reply], calls: AtomicUsize::new(0) }).unwrap();
        assert!(store.recorded(&first.digest).is_none());
        store.record(&first);
        let replay = store.recorded(&first.digest).unwrap();
        assert!(replay.cached && replay.output == first.output);
        let mut custom = wf.clone();
        custom.id = "my-flow".into();
        store.put(custom).unwrap();
        assert!(store.get("my-flow").is_some());
        assert!(store.put(wf).unwrap_err().contains("built-in"));
        assert!(store.remove("my-flow").unwrap());
    }
}
