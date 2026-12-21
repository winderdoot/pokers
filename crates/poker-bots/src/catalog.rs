//! OpenRouter free-model catalog discovery and small/medium model classification.

use std::time::Duration;

use serde::Deserialize;

pub const OPENROUTER_FREE_ROUTER: &str = "openrouter/free";
const MODELS_ENDPOINT: &str = "https://openrouter.ai/api/v1/models";

/// Approximate size/speed tier for grouping OpenRouter models in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ModelTier {
    AutoRouter = 0,
    SmallFast = 1,
    Medium = 2,
    OtherFree = 3,
    UltraCheap = 4,
}

impl ModelTier {
    pub fn badge(self) -> &'static str {
        match self {
            Self::AutoRouter => "Auto",
            Self::SmallFast => "Small / Fast",
            Self::Medium => "Medium",
            Self::OtherFree => "Free",
            Self::UltraCheap => "Budget (~$)",
        }
    }
}

/// Entry representing a selectable OpenRouter model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FreeModelEntry {
    pub id: String,
    pub display_name: String,
    pub tier: ModelTier,
}

/// Returns the offline/default model list, anchored by `openrouter/free`.
pub fn default_free_models() -> Vec<FreeModelEntry> {
    vec![
        FreeModelEntry {
            id: OPENROUTER_FREE_ROUTER.to_string(),
            display_name: "OpenRouter Free Auto-Router".to_string(),
            tier: ModelTier::AutoRouter,
        },
        FreeModelEntry {
            id: "liquid/lfm-3-1.7b:free".to_string(),
            display_name: "LiquidAI: LFM3-1.7B (free)".to_string(),
            tier: ModelTier::SmallFast,
        },
        FreeModelEntry {
            id: "nvidia/nemotron-3.5-lightning:free".to_string(),
            display_name: "NVIDIA: Nemotron 3.5 Lightning (free)".to_string(),
            tier: ModelTier::SmallFast,
        },
        FreeModelEntry {
            id: "scaledown/toolcall-fast:free".to_string(),
            display_name: "ScaleDown: Toolcall Fast (free)".to_string(),
            tier: ModelTier::SmallFast,
        },
        FreeModelEntry {
            id: "google/gemma-4-26b-a4b-it:free".to_string(),
            display_name: "Google: Gemma 4 26B A4B (free)".to_string(),
            tier: ModelTier::Medium,
        },
        FreeModelEntry {
            id: "google/gemma-4-31b-it:free".to_string(),
            display_name: "Google: Gemma 4 31B (free)".to_string(),
            tier: ModelTier::Medium,
        },
        FreeModelEntry {
            id: "nvidia/nemotron-3-nano-omni-30b-a3b-reasoning:free".to_string(),
            display_name: "NVIDIA: Nemotron 3 Nano Omni (free)".to_string(),
            tier: ModelTier::SmallFast,
        },
    ]
}

#[derive(Debug, Deserialize)]
struct ModelsResponse {
    #[serde(default)]
    data: Vec<RawModel>,
}

#[derive(Debug, Deserialize)]
struct RawModel {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    pricing: Option<RawPricing>,
}

#[derive(Debug, Deserialize)]
struct RawPricing {
    #[serde(default)]
    prompt: Option<serde_json::Value>,
    #[serde(default)]
    completion: Option<serde_json::Value>,
}

fn parse_price(val: Option<&serde_json::Value>) -> Option<f64> {
    match val {
        Some(serde_json::Value::String(s)) => s.trim().parse::<f64>().ok(),
        Some(serde_json::Value::Number(n)) => n.as_f64(),
        _ => None,
    }
}

fn is_zero_price(val: Option<&serde_json::Value>) -> bool {
    parse_price(val) == Some(0.0)
}

/// Fetches the live list of `:free` models from OpenRouter's public `/api/v1/models` endpoint
/// (no API key required) and sorts small/medium fast models first.
pub fn fetch_free_models() -> Result<Vec<FreeModelEntry>, String> {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .build();
    let agent: ureq::Agent = config.into();

    let mut resp = agent
        .get(MODELS_ENDPOINT)
        .header("Accept", "application/json")
        .call()
        .map_err(|e| format!("failed to fetch OpenRouter models: {e}"))?;

    let body = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("failed to read OpenRouter models body: {e}"))?;

    parse_free_models_json(&body)
}

/// Parses OpenRouter `/api/v1/models` JSON into a sorted list of free models,
/// always placing `openrouter/free` first followed by small/fast and medium models.
pub fn parse_free_models_json(json_str: &str) -> Result<Vec<FreeModelEntry>, String> {
    let parsed: ModelsResponse =
        serde_json::from_str(json_str).map_err(|e| format!("invalid models JSON: {e}"))?;

    let mut entries = Vec::new();
    entries.push(FreeModelEntry {
        id: OPENROUTER_FREE_ROUTER.to_string(),
        display_name: "OpenRouter Free Auto-Router".to_string(),
        tier: ModelTier::AutoRouter,
    });

    let mut cheap_candidates: Vec<(f64, FreeModelEntry)> = Vec::new();

    for m in parsed.data {
        let Some(id) = m.id else {
            continue;
        };
        if id.is_empty() || id == OPENROUTER_FREE_ROUTER || id.starts_with('~') {
            continue;
        }
        let display_name = match m.name.as_deref().map(str::trim) {
            Some(name) if !name.is_empty() => name.to_string(),
            _ => id.clone(),
        };
        let is_free = id.ends_with(":free")
            || m.pricing.as_ref().is_some_and(|p| {
                is_zero_price(p.prompt.as_ref()) && is_zero_price(p.completion.as_ref())
            });
        if is_free {
            let tier = classify_model_tier(&id, &display_name);
            entries.push(FreeModelEntry {
                id,
                display_name,
                tier,
            });
        } else if !id.contains(":batch")
            && !id.contains(":tee")
            && let Some(prompt_price) = m.pricing.as_ref().and_then(|p| parse_price(p.prompt.as_ref()))
            && prompt_price > 0.0
            && prompt_price <= 0.00000010
        {
            // Ultra-cheap paid models (<= $0.10 per 1M input tokens) avoid shared free-pool 429s.
            cheap_candidates.push((
                prompt_price,
                FreeModelEntry {
                    id,
                    display_name,
                    tier: ModelTier::UltraCheap,
                },
            ));
        }
    }

    // Keep auto-router first, then sort free models by tier (SmallFast -> Medium -> OtherFree).
    entries[1..].sort_by(|a, b| {
        a.tier
            .cmp(&b.tier)
            .then_with(|| a.display_name.cmp(&b.display_name))
    });
    entries.truncate(18);

    // Append up to 8 cheapest paid models below the free models for zero-congestion play.
    cheap_candidates.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.display_name.cmp(&b.1.display_name))
    });
    for (_, entry) in cheap_candidates.into_iter().take(8) {
        entries.push(entry);
    }

    Ok(entries)
}

fn classify_model_tier(id: &str, name: &str) -> ModelTier {
    let lower = format!("{} {}", id.to_ascii_lowercase(), name.to_ascii_lowercase());
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();

    // Fast/small indicators (nano, mini, flash, lightning, haiku, 1b..14b)
    let small_tokens = [
        "nano",
        "mini",
        "micro",
        "flash",
        "lightning",
        "fast",
        "1b",
        "2b",
        "3b",
        "4b",
        "7b",
        "8b",
        "9b",
        "12b",
        "14b",
    ];
    if tokens.iter().any(|t| small_tokens.contains(t)) || lower.contains("1.7b") || lower.contains("1.5b") {
        return ModelTier::SmallFast;
    }

    // Medium indicators (20b..35b, medium, small)
    let medium_tokens = [
        "20b", "22b", "24b", "26b", "27b", "30b", "31b", "32b", "medium", "small",
    ];
    if tokens.iter().any(|t| medium_tokens.contains(t)) {
        return ModelTier::Medium;
    }

    ModelTier::OtherFree
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_and_sorts_free_models_with_small_and_medium_first() {
        let sample = r#"{
            "data": [
                {"id": "openai/gpt-4o", "name": "GPT-4o", "pricing": {"prompt": "0.000005", "completion": "0.000015"}},
                {"id": "acme/huge-400b:free", "name": "Huge 400B", "pricing": {"prompt": "0", "completion": "0"}},
                {"id": "google/gemma-3-27b-it:free", "name": "Gemma 3 27B", "pricing": {"prompt": "0", "completion": "0"}},
                {"id": "meta-llama/llama-3.2-3b-instruct:free", "name": "Llama 3.2 3B", "pricing": {"prompt": "0", "completion": "0"}}
            ]
        }"#;
        let models = parse_free_models_json(sample).expect("parse");
        assert_eq!(models.len(), 4);
        assert_eq!(models[0].id, OPENROUTER_FREE_ROUTER);
        assert_eq!(models[1].id, "meta-llama/llama-3.2-3b-instruct:free");
        assert_eq!(models[1].tier, ModelTier::SmallFast);
        assert_eq!(models[2].id, "google/gemma-3-27b-it:free");
        assert_eq!(models[2].tier, ModelTier::Medium);
        assert_eq!(models[3].id, "acme/huge-400b:free");
        assert_eq!(models[3].tier, ModelTier::OtherFree);
    }

    #[test]
    fn handles_null_fields_numeric_pricing_and_skips_tilde_aliases() {
        let sample = r#"{
            "data": [
                {"id": "~z-ai/glm-latest:free", "name": "Alias", "pricing": {"prompt": "0", "completion": "0"}},
                {"id": "null-price/model", "name": null, "pricing": {"prompt": null, "completion": null}},
                {"id": "liquid/lfm-3-1.7b:free", "name": "LiquidAI: LFM3-1.7B (free)", "pricing": {"prompt": 0, "completion": 0}}
            ]
        }"#;
        let models = parse_free_models_json(sample).expect("parse resiliently");
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].id, OPENROUTER_FREE_ROUTER);
        assert_eq!(models[1].id, "liquid/lfm-3-1.7b:free");
        assert_eq!(models[1].tier, ModelTier::SmallFast);
    }
}
