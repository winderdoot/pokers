//! Defensive parser mapping raw LLM text/JSON onto a guaranteed-legal [`PlayerAction`].

use poker_engine::{LegalActions, PlayerAction};
use serde::Deserialize;

/// Outcome of an LLM bot decision (including full reasoning and fallback diagnostics).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmDecision {
    pub action: PlayerAction,
    /// Concise final summary emitted by the model in JSON `"thought"`.
    pub thought: String,
    /// Full, untruncated chain-of-thought reasoning (for reasoning models).
    pub reasoning: String,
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
/// out-of-range bet/raise sizes (automatically clamped into `[min, max]`), and a plain-text
/// fallback for small models that occasionally ignore JSON formatting.
pub fn parse_llm_response(raw: &str, legal: LegalActions) -> Result<(PlayerAction, String), String> {
    let cleaned = strip_thinking_and_fences(raw);
    if let Some(json_slice) = extract_first_json_object(&cleaned)
        && let Ok(parsed) = serde_json::from_str::<RawLlmAction>(json_slice)
    {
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

        let action = map_action_keyword(&parsed.action, amount_u64, legal)?;
        return Ok((action, thought));
    }

    // Plain-text fallback: scan the cleaned response for an explicit poker action word.
    if let Some(action) = parse_plain_text_action(&cleaned, legal) {
        let brief: String = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
        let thought: String = brief.chars().take(140).collect();
        return Ok((action, thought));
    }

    Err("no JSON object or action found in model output".to_string())
}

fn map_action_keyword(
    raw_action: &str,
    amount_u64: Option<u64>,
    legal: LegalActions,
) -> Result<PlayerAction, String> {
    let action_key = raw_action.trim().to_ascii_lowercase();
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
    Ok(action)
}

fn parse_plain_text_action(text: &str, legal: LegalActions) -> Option<PlayerAction> {
    let lower = text.to_ascii_lowercase();
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .filter(|t| !t.is_empty())
        .collect();

    // Scan from the end because reasoning text usually states the final decision last.
    for (idx, &tok) in tokens.iter().enumerate().rev() {
        let next_num = tokens
            .get(idx + 1)
            .and_then(|s| s.parse::<u64>().ok())
            .or_else(|| tokens.get(idx + 2).and_then(|s| s.parse::<u64>().ok()));
        let key = match tok {
            "fold" | "folds" | "folding" => "fold",
            "check" | "checks" | "checking" => "check",
            "call" | "calls" | "calling" => "call",
            "bet" | "bets" | "betting" => "bet",
            "raise" | "raises" | "raising" => "raise",
            "all-in" | "allin" | "shove" => "all-in",
            _ => continue,
        };
        if let Ok(action) = map_action_keyword(key, next_num, legal) {
            return Some(action);
        }
    }
    None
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

    #[test]
    fn falls_back_to_plain_text_action_when_model_skips_json() {
        let raw = "Good pot odds here, I should raise to 120.";
        let (action, _) = parse_llm_response(raw, sample_legal()).expect("plain text");
        assert_eq!(action, PlayerAction::Raise(120));
    }
}
