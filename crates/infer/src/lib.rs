//! The swappable inference boundary between the cell and whatever produces
//! recommendations. The MVP ships a deterministic stub; a real local model
//! implements the same [`Inference`] trait later.

use serde::{Deserialize, Serialize};

/// What the cell asks the inference layer to do.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InferenceRequest {
    /// A short statement of the detected condition.
    pub task: String,
    /// The structured evidence behind the task.
    pub evidence: String,
    /// The id of the governing procedure.
    pub procedure_id: String,
    /// The body of the governing procedure.
    pub procedure: String,
    /// The allowlisted action this procedure authorizes, if any.
    pub allowed_action: Option<String>,
    /// Policy / privacy constraints the response must respect.
    pub constraints: Vec<String>,
}

/// The action the inference layer proposes. A recommendation is either an
/// allowlisted action, a request to escalate, or a safe abstention.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    Allowlist(String),
    Escalate,
    Abstain,
}

/// The structured result the inference layer returns. Never free prose.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InferenceResult {
    pub recommendation: String,
    pub action: Action,
    pub citations: Vec<String>,
    pub reasoning: String,
    pub model: String,
}

/// The swappable inference boundary.
pub trait Inference: Send + Sync {
    fn model_id(&self) -> &str;
    fn infer(&self, request: &InferenceRequest) -> InferenceResult;
}

/// Deterministic, rule-based stub. Produces the allowlisted action named in the
/// request when present, otherwise escalates. No model download; it stands in
/// for a real local model during the proof.
#[derive(Debug, Clone, Copy, Default)]
pub struct DeterministicInfer;

impl Inference for DeterministicInfer {
    fn model_id(&self) -> &str {
        "deterministic-stub"
    }

    fn infer(&self, request: &InferenceRequest) -> InferenceResult {
        let action = request
            .allowed_action
            .clone()
            .map(Action::Allowlist)
            .unwrap_or(Action::Escalate);

        let action_label = match &action {
            Action::Allowlist(a) => a.as_str(),
            Action::Escalate => "escalate to operator",
            Action::Abstain => "abstain",
        };

        InferenceResult {
            recommendation: format!(
                "{} — per procedure '{}', recommended action: {}.",
                request.task, request.procedure_id, action_label
            ),
            action,
            citations: vec![format!("procedure:{}", request.procedure_id)],
            reasoning: "deterministic rule match (stub inference)".into(),
            model: self.model_id().into(),
        }
    }
}

/// Models a downed model or network: always abstains. Demonstrates safe
/// degradation when local inference is unavailable.
#[derive(Debug, Clone, Copy, Default)]
pub struct UnavailableInfer;

impl Inference for UnavailableInfer {
    fn model_id(&self) -> &str {
        "unavailable"
    }

    fn infer(&self, _request: &InferenceRequest) -> InferenceResult {
        InferenceResult {
            recommendation: "inference unavailable — abstaining safely".into(),
            action: Action::Abstain,
            citations: vec![],
            reasoning: "model/network down".into(),
            model: self.model_id().into(),
        }
    }
}
