//! Turns a request plus retrieved procedure excerpts into model input.

use crate::protocol::GenerateRequest;

pub const SYSTEM: &str = "You are Aetherion's local operations assistant. Answer using the provided local procedure context when it is relevant. Separate observed evidence from interpretation, cite procedure titles, and say plainly when the context does not support a conclusion. Do not claim any action was executed. Be concise.";

/// Rough token estimate (about four characters per token).
pub fn estimate_tokens(req: &GenerateRequest) -> u32 {
    let chars = SYSTEM.len()
        + req.prompt.len()
        + req
            .context
            .iter()
            .map(|c| c.title.len() + c.body.len())
            .sum::<usize>();
    (chars / 4) as u32 + 1
}

/// Builds the user message. `max_chars` trims context (lowest-scored first)
/// so small-context on-device models do not reject the request.
pub fn user_message(req: &GenerateRequest, max_chars: Option<usize>) -> String {
    let mut context = req.context.clone();
    context.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));

    let render = |items: &[crate::protocol::ContextItem]| -> String {
        let mut out = String::new();
        if !items.is_empty() {
            out.push_str("LOCAL PROCEDURE CONTEXT:\n");
            for (i, item) in items.iter().enumerate() {
                out.push_str(&format!("[{}] {}\n{}\n\n", i + 1, item.title, item.body));
            }
        }
        out.push_str("CONVERSATION / QUESTION:\n");
        out.push_str(req.prompt.trim());
        out
    };

    let mut keep = context.len();
    let mut text = render(&context[..keep]);
    if let Some(limit) = max_chars {
        while text.len() + SYSTEM.len() > limit && keep > 0 {
            keep -= 1;
            text = render(&context[..keep]);
        }
        if text.len() + SYSTEM.len() > limit {
            let budget = limit.saturating_sub(SYSTEM.len() + 32);
            let tail: String = req.prompt.chars().rev().take(budget).collect::<Vec<_>>().into_iter().rev().collect();
            text = format!("CONVERSATION / QUESTION:\n{tail}");
        }
    }
    text
}

/// Single-message form for providers without a system role.
pub fn single_message(req: &GenerateRequest, max_chars: Option<usize>) -> String {
    format!("{SYSTEM}\n\n{}", user_message(req, max_chars))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{ContextItem, Privacy};

    fn req(ctx: Vec<ContextItem>, prompt: &str) -> GenerateRequest {
        GenerateRequest {
            request_id: "r".into(),
            prompt: prompt.into(),
            context: ctx,
            model: None,
            max_output_tokens: None,
            privacy: Privacy::Mesh,
            origin: String::new(),
        }
    }

    #[test]
    fn includes_context_and_question() {
        let r = req(vec![ContextItem { title: "T".into(), body: "B".into(), score: 1.0 }], "why?");
        let text = user_message(&r, None);
        assert!(text.contains("[1] T") && text.contains("why?"));
    }

    #[test]
    fn drops_lowest_scored_context_first() {
        let big = "x".repeat(2_000);
        let r = req(
            vec![
                ContextItem { title: "low".into(), body: big.clone(), score: 0.1 },
                ContextItem { title: "high".into(), body: "short".into(), score: 0.9 },
            ],
            "q",
        );
        let text = user_message(&r, Some(900));
        assert!(text.contains("high"));
        assert!(!text.contains("low"));
    }
}
