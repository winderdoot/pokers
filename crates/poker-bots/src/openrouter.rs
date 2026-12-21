//! OpenRouter chat-completions client with SSE streaming for live LLM thoughts
//! and automatic fallback to [`TightAggressiveBot`] on errors or rate limits.

use std::io::{BufRead, BufReader};
use std::time::Duration;

use poker_engine::{Bot, PlayerAction, PlayerView};
use rand::RngCore;
use serde::Deserialize;
use serde_json::json;

use crate::basic::TightAggressiveBot;
use crate::catalog::OPENROUTER_FREE_ROUTER;
use crate::env_config::{EnvKeyConfig, resolve_api_key};
use crate::parser::{LlmDecision, extract_streaming_thought, parse_llm_response};
use crate::prompt::{LlmPersona, build_poker_prompt};

const CHAT_COMPLETIONS_URL: &str = "https://openrouter.ai/api/v1/chat/completions";

/// Request configuration for a single OpenRouter LLM poker decision.
#[derive(Debug, Clone)]
pub struct OpenRouterRequest {
    pub model_id: String,
    pub persona: LlmPersona,
    pub env_config: EnvKeyConfig,
    pub timeout: Duration,
}

impl Default for OpenRouterRequest {
    fn default() -> Self {
        Self {
            model_id: OPENROUTER_FREE_ROUTER.to_string(),
            persona: LlmPersona::Balanced,
            env_config: EnvKeyConfig::default(),
            timeout: Duration::from_secs(18),
        }
    }
}

#[derive(Debug, Deserialize)]
struct StreamChunk {
    #[serde(default)]
    choices: Vec<StreamChoice>,
}

#[derive(Debug, Deserialize)]
struct StreamChoice {
    #[serde(default)]
    delta: Option<StreamDelta>,
    #[serde(default)]
    message: Option<StreamDelta>,
}

#[derive(Debug, Deserialize)]
struct StreamDelta {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    reasoning: Option<String>,
    #[serde(default)]
    reasoning_content: Option<String>,
}

/// Incremental live update emitted while an OpenRouter LLM turn is streaming.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LlmStreamUpdate {
    /// Full append-only chain-of-thought reasoning accumulated so far (never truncated).
    Reasoning(String),
    /// Concise final `"thought"` extracted from the JSON content stream.
    FinalThought(String),
}

/// Calls OpenRouter for a poker decision, streaming both full chain-of-thought reasoning and
/// final JSON `"thought"` updates to `on_update` as SSE tokens arrive. Always returns a
/// guaranteed-legal [`LlmDecision`] (falling back to [`TightAggressiveBot`] on errors).
pub fn decide_with_openrouter<F>(
    view: &PlayerView,
    req: &OpenRouterRequest,
    rng: &mut dyn RngCore,
    mut on_update: F,
) -> LlmDecision
where
    F: FnMut(LlmStreamUpdate),
{
    let Some(legal) = view.legal_actions else {
        return LlmDecision {
            action: PlayerAction::Check,
            thought: String::new(),
            reasoning: String::new(),
            used_fallback: false,
            fallback_note: None,
        };
    };

    let (maybe_key, status) = resolve_api_key(&req.env_config);
    let Some(api_key) = maybe_key else {
        return fallback_decision(
            view,
            rng,
            format!("OpenRouter key unavailable ({})", status.label()),
        );
    };

    let model = if req.model_id.trim().is_empty() {
        OPENROUTER_FREE_ROUTER
    } else {
        req.model_id.trim()
    };

    let (system_prompt, user_prompt) = build_poker_prompt(view, req.persona);
    // When a specific `:free` model is chosen, include `openrouter/free` as an automatic
    // failover in OpenRouter's `models` array so upstream free-pool 429s seamlessly route
    // to another available free model in the same request.
    let mut payload = json!({
        "stream": true,
        "max_tokens": 800,
        "temperature": req.persona.temperature(),
        "reasoning": { "effort": "low" },
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_prompt }
        ]
    });
    if model.ends_with(":free") && model != OPENROUTER_FREE_ROUTER {
        payload["models"] = json!([model, OPENROUTER_FREE_ROUTER]);
    } else {
        payload["model"] = json!(model);
    }

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(req.timeout))
        .http_status_as_error(false)
        .build()
        .into();

    let response = match agent
        .post(CHAT_COMPLETIONS_URL)
        .header("Authorization", &format!("Bearer {api_key}"))
        .header("Content-Type", "application/json")
        .header("X-Title", "Pokers Simulator")
        .send_json(&payload)
    {
        Ok(resp) => resp,
        Err(e) => {
            return fallback_decision(view, rng, format!("OpenRouter request failed: {e}"));
        }
    };

    let status_code = response.status().as_u16();
    if status_code == 429 {
        let err_text = response
            .into_body()
            .read_to_string()
            .unwrap_or_default();
        let msg = serde_json::from_str::<serde_json::Value>(&err_text)
            .ok()
            .and_then(|v| v.get("error")?.get("message")?.as_str().map(str::to_string))
            .unwrap_or_else(|| "rate limited upstream".to_string());
        let brief: String = msg.chars().take(100).collect();
        return fallback_decision(
            view,
            rng,
            format!("OpenRouter 429 ({brief}) — local fallback"),
        );
    }
    if status_code >= 400 {
        let err_text = response
            .into_body()
            .read_to_string()
            .unwrap_or_default();
        let brief: String = err_text.chars().take(120).collect();
        return fallback_decision(
            view,
            rng,
            format!("OpenRouter HTTP {status_code}: {brief}"),
        );
    }

    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();

    let (full_text, reasoning_text) = if content_type.contains("text/event-stream") {
        let reader = BufReader::new(response.into_body().into_reader());
        let mut accumulated = String::new();
        let mut accumulated_reasoning = String::new();
        let mut last_emitted_thought = String::new();
        let mut last_emitted_reasoning_len = 0usize;

        for line in reader.lines().map_while(Result::ok) {
            let trimmed = line.trim();
            let Some(data) = trimmed.strip_prefix("data:") else {
                continue;
            };
            let data = data.trim();
            if data == "[DONE]" {
                break;
            }
            if let Ok(chunk) = serde_json::from_str::<StreamChunk>(data) {
                for choice in chunk.choices {
                    let delta = choice.delta.or(choice.message);
                    if let Some(d) = delta {
                        if let Some(c) = d.content {
                            accumulated.push_str(&c);
                        }
                        if let Some(r) = d.reasoning.or(d.reasoning_content) {
                            accumulated_reasoning.push_str(&r);
                        }
                    }
                }
                if accumulated_reasoning.len() > last_emitted_reasoning_len {
                    last_emitted_reasoning_len = accumulated_reasoning.len();
                    on_update(LlmStreamUpdate::Reasoning(accumulated_reasoning.clone()));
                }
                if let Some(thought) = extract_streaming_thought(&accumulated)
                    && thought != last_emitted_thought
                {
                    last_emitted_thought.clone_from(&thought);
                    on_update(LlmStreamUpdate::FinalThought(thought));
                }
            }
        }
        (accumulated, accumulated_reasoning)
    } else {
        // Non-streaming JSON response fallback (some providers ignore `stream: true`).
        let body = response
            .into_body()
            .read_to_string()
            .unwrap_or_default();
        let parsed = serde_json::from_str::<StreamChunk>(&body).ok();
        let delta = parsed
            .and_then(|c| c.choices.into_iter().next())
            .and_then(|ch| ch.message.or(ch.delta));
        let content = delta
            .as_ref()
            .and_then(|d| d.content.clone())
            .unwrap_or(body);
        let reasoning = delta
            .and_then(|d| d.reasoning.or(d.reasoning_content))
            .unwrap_or_default();
        if !reasoning.is_empty() {
            on_update(LlmStreamUpdate::Reasoning(reasoning.clone()));
        }
        (content, reasoning)
    };

    let parse_source = if full_text.trim().is_empty() && !reasoning_text.trim().is_empty() {
        reasoning_text.as_str()
    } else {
        full_text.as_str()
    };

    let clean_reasoning = reasoning_text.trim().to_string();

    match parse_llm_response(parse_source, legal) {
        Ok((action, thought)) => {
            if !thought.is_empty() {
                on_update(LlmStreamUpdate::FinalThought(thought.clone()));
            }
            LlmDecision {
                action,
                thought,
                reasoning: clean_reasoning,
                used_fallback: false,
                fallback_note: None,
            }
        }
        Err(parse_err) => {
            let preview: String = parse_source.trim().chars().take(80).collect();
            let detail = if preview.is_empty() {
                format!("OpenRouter output parse error ({parse_err}; empty response)")
            } else {
                format!("OpenRouter output parse error ({parse_err}; got: \"{preview}\")")
            };
            fallback_decision(view, rng, detail)
        }
    }
}

fn fallback_decision(view: &PlayerView, rng: &mut dyn RngCore, reason: String) -> LlmDecision {
    let mut fallback = TightAggressiveBot::new("Fallback");
    let action = fallback.decide(view, rng);
    LlmDecision {
        action,
        thought: String::new(),
        reasoning: String::new(),
        used_fallback: true,
        fallback_note: Some(reason),
    }
}
