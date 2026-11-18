//! Turns a request plus retrieved source passages into model input.

use crate::protocol::GenerateRequest;

pub const SYSTEM: &str = "You are inferN's local assistant. When SOURCES are provided and relevant, answer from them and cite the source title in brackets. Only cite titles that appear in SOURCES; with no SOURCES, use no brackets. If the sources do not cover the question, say so in one short sentence, then answer from general knowledge and label it as such. Do not claim any action was executed. Be concise.";

/// Reasoning is opt-in: without it, instruct the model to emit only the answer.
pub fn system(req: &GenerateRequest) -> String {
    if let Some(custom) = &req.system {
        return custom.clone();
    }
    if req.reasoning {
        format!("{SYSTEM} You may think step by step before answering, then give the final answer.")
    } else {
        format!("{SYSTEM} Respond with the final answer only. Start immediately with the answer. Never narrate your reasoning, restate the question, or write phrases such as \"Okay\", \"I need to\", \"Let me check\", or \"First\".")
    }
}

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
            out.push_str("SOURCES:\n");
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
    format!("{}\n\n{}", system(req), user_message(req, max_chars))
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
            reasoning: false,
            privacy: Privacy::Mesh,
            ..Default::default()
        }
    }

    #[test]
    fn reasoning_is_opt_in() {
        let mut direct = req(vec![], "why?");
        assert!(!system(&direct).contains("think step by step"));
        direct.reasoning = true;
        assert!(system(&direct).contains("think step by step"));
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

/// Remove bracketed citations that name no source the model was given, such
/// as "[FIFA World Cup 2018]" on an answer with no sources at all. Small models
/// imitate the citation style whatever the instructions say. Numbered
/// citations within range, source titles, Markdown links and code are kept.
pub fn strip_unknown_citations(answer: &str, context: &[crate::protocol::ContextItem]) -> String {
    let titles: Vec<String> = context.iter().map(|c| c.title.to_lowercase()).collect();
    let known = |inside: &str| {
        let inside = inside.trim().to_lowercase();
        if let Ok(n) = inside.parse::<usize>() {
            return n >= 1 && n <= context.len();
        }
        titles.iter().any(|t| t.contains(&inside) || inside.contains(t.as_str()))
    };
    let mut out = String::with_capacity(answer.len());
    let mut in_code = false;
    for (index, line) in answer.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
        }
        if in_code {
            out.push_str(line);
            continue;
        }
        // Inline `code` spans (odd segments) are left alone.
        for (segment_index, segment) in line.split('`').enumerate() {
            if segment_index > 0 {
                out.push('`');
            }
            if segment_index % 2 == 1 {
                out.push_str(segment);
            } else {
                out.push_str(&strip_segment(segment, &known));
            }
        }
    }
    out
}

fn strip_segment(text: &str, known: &impl Fn(&str) -> bool) -> String {
    let mut rest = text;
    let mut kept = String::new();
    while let Some(open) = rest.find('[') {
        let Some(close) = rest[open..].find(']').map(|c| open + c) else { break };
        let inside = &rest[open + 1..close];
        let after = &rest[close + 1..];
        let citation_like = !inside.is_empty()
            && inside.len() <= 80
            && !inside.contains(['[', '(', ')'])
            && inside.chars().any(char::is_alphanumeric)
            && !after.starts_with('(');
        if citation_like && !known(inside) {
            kept.push_str(rest[..open].trim_end_matches(' '));
        } else {
            kept.push_str(&rest[..=close]);
        }
        rest = after;
    }
    kept.push_str(rest);
    kept
}

#[cfg(test)]
mod citation_tests {
    use super::strip_unknown_citations;
    use crate::protocol::ContextItem;

    #[test]
    fn strips_only_invented_citations() {
        let none: Vec<ContextItem> = vec![];
        assert_eq!(strip_unknown_citations("France won. [FIFA World Cup 2018]", &none), "France won.");
        let ctx = vec![ContextItem { title: "Cold chain SOP".into(), body: String::new(), score: 0.5 }];
        assert_eq!(
            strip_unknown_citations("Move doses [Cold chain SOP] [1] [Made Up] see [docs](http://x) and `a[0]`.", &ctx),
            "Move doses [Cold chain SOP] [1] see [docs](http://x) and `a[0]`."
        );
    }
}
