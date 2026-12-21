//! Defensive parser mapping raw LLM text/JSON onto a guaranteed-legal [`PlayerAction`].

use poker_engine::{LegalActions, PlayerAction};
use serde::Deserialize;

/// Outcome of an LLM bot decision (including fallback diagnostics for the Hand Log).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmDecision {
    pub action: PlayerAction,
    pub thought: String,
    pub used_fallback: bool,
    pub fallback_note: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawLlmAction {
    #[serde(default)]
    thought: Option<String>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    action: String,
    #[serde(default)]
    amount: Option<serde_json::Value>,
}

/// Attempts to parse an LLM response into a legal [`PlayerAction`] + short thought string.
///
/// Handles `<think>...</think>` blocks, markdown code fences, extra prose around JSON,
/// and out-of-range bet/raise sizes (automatically clamped into `[min, max]`).
pub fn parse_llm_response(raw: &str, legal: LegalActions) -> Result<(PlayerAction, String), String> {
    let cleaned = strip_thinking_and_fences(raw);
    let json_slice = extract_first_json_object(&cleaned)
        .ok_or_else(|| "no JSON object found in model output".to_string())?;

    let parsed: RawLlmAction =
        serde_json::from_str(json_slice).map_err(|e| format!("JSON parse error: {e}"))?;

    let thought = parsed
        .thought
        .or(parsed.reason)
        .unwrap_or_default()
        .trim()
        .to_string();

    let amount_u64 = parsed.amount.and_then(|v| match v {
        serde_json::Value::Number(n) => n
            .as_u64()
            .or_else(|| n.as_f64().map(|f| f.max(0.0).round() as u64)),
        serde_json::Value::String(s) => s.trim().trim_start_matches('$').parse::<u64>().ok(),
        _ => None,
    });

    let action_key = parsed.action.trim().to_ascii_lowercase();
    let action = match action_key.as_str() {
        "fold" => {
            if legal.can_fold {
                PlayerAction::Fold
            } else if legal.can_check {
                PlayerAction::Check
            } else {
                PlayerAction::Call
            }
        }
        "check" => {
            if legal.can_check {
                PlayerAction::Check
            } else if legal.call_amount.is_some() {
                PlayerAction::Call
            } else {
                PlayerAction::Fold
            }
        }
        "call" => {
            if legal.call_amount.is_some() {
                PlayerAction::Call
            } else if legal.can_check {
                PlayerAction::Check
            } else {
                PlayerAction::Fold
            }
        }
        "bet" => {
            if let Some(r) = legal.bet_range {
                PlayerAction::Bet(amount_u64.unwrap_or(r.min).clamp(r.min, r.max))
            } else if let Some(r) = legal.raise_range {
                PlayerAction::Raise(amount_u64.unwrap_or(r.min).clamp(r.min, r.max))
            } else if legal.call_amount.is_some() {
                PlayerAction::Call
            } else {
                PlayerAction::Check
            }
        }
        "raise" | "all_in" | "all-in" | "allin" | "shove" => {
            let is_shove = action_key != "raise";
            if let Some(r) = legal.raise_range {
                let target = if is_shove {
                    r.max
                } else {
                    amount_u64.unwrap_or(r.min)
                };
                PlayerAction::Raise(target.clamp(r.min, r.max))
            } else if let Some(r) = legal.bet_range {
                let target = if is_shove {
                    r.max
                } else {
                    amount_u64.unwrap_or(r.min)
                };
                PlayerAction::Bet(target.clamp(r.min, r.max))
            } else if legal.call_amount.is_some() {
                PlayerAction::Call
            } else {
                PlayerAction::Check
            }
        }
        other => return Err(format!("unrecognized action '{other}'")),
    };

    Ok((action, thought))
}

/// Incrementally extracts the partial `"thought"` string from an in-progress streamed JSON buffer
/// so the UI's live thinking box can animate text as tokens arrive.
pub fn extract_streaming_thought(buffer: &str) -> Option<String> {
    let cleaned = strip_thinking_and_fences(buffer);
    let key_pos = cleaned
        .find("\"thought\"")
        .or_else(|| cleaned.find("\"reason\""))?;
    let after_key = &cleaned[key_pos..];
    let colon = after_key.find(':')?;
    let after_colon = after_key[colon + 1..].trim_start();
    let rest = after_colon.strip_prefix('"')?;

    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => match chars.next() {
                Some('n') => out.push(' '),
                Some('t') => out.push(' '),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(other) => out.push(other),
                None => break,
            },
            '"' => break,
            other => out.push(other),
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

fn strip_thinking_and_fences(raw: &str) -> String {
    let mut text = raw.to_string();
    // Remove <think>...</think> reasoning blocks emitted by some small reasoning models.
    while let Some(start) = text.find("<think>") {
        if let Some(end) = text[start..].find("</think>") {
            text.replace_range(start..start + end + "</think>".len(), "");
        } else {
            text.truncate(start);
            break;
        }
    }
    text.trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim()
        .to_string()
}

fn extract_first_json_object(s: &str) -> Option<&str> {
    let start = s.find('{')?;
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escape = false;

    for (offset, ch) in s[start..].char_indices() {
        if in_string {
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(&s[start..=start + offset]);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use poker_engine::BetRange;

    use super::*;

    fn sample_legal() -> LegalActions {
        LegalActions {
            can_fold: true,
            can_check: false,
            call_amount: Some(20),
            bet_range: None,
            raise_range: Some(BetRange { min: 40, max: 500 }),
        }
    }

    #[test]
    fn parses_fenced_and_think_wrapped_json_and_clamps_raise() {
        let raw = "<think>hmm I have Aces</think>\n```json\n{\"thought\":\"Pocket Aces, time to build the pot!\",\"action\":\"raise\",\"amount\":9999}\n```";
        let (action, thought) = parse_llm_response(raw, sample_legal()).expect("parse");
        assert_eq!(action, PlayerAction::Raise(500));
        assert_eq!(thought, "Pocket Aces, time to build the pot!");
    }

    #[test]
    fn coerces_illegal_check_to_call() {
        let raw = r#"{"thought":"Checking behind","action":"check","amount":null}"#;
        let (action, _) = parse_llm_response(raw, sample_legal()).expect("parse");
        assert_eq!(action, PlayerAction::Call);
    }

    #[test]
    fn extracts_partial_streaming_thought_before_json_closes() {
        let partial = r#"{"thought":"Hmm, facing a 3-bet with suited connectors..."#;
        assert_eq!(
            extract_streaming_thought(partial).as_deref(),
            Some("Hmm, facing a 3-bet with suited connectors...")
        );
    }
}
