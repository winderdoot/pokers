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
}

impl ModelTier {
    pub fn badge(self) -> &'static str {
        match self {
            Self::AutoRouter => "Auto",
            Self::SmallFast => "Small / Fast",
            Self::Medium => "Medium",
            Self::OtherFree => "Free",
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
            id: "nvidia/nemotron-3-nano-omni-30b-a3b-reasoning:free".to_string(),
            display_name: "Nemotron 3 Nano 30B (Free)".to_string(),
            tier: ModelTier::SmallFast,
        },
        FreeModelEntry {
            id: "nvidia/nemotron-3.5-lightning:free".to_string(),
            display_name: "Nemotron 3.5 Lightning (Free)".to_string(),
            tier: ModelTier::SmallFast,
        },
        FreeModelEntry {
            id: "google/gemma-3-12b-it:free".to_string(),
            display_name: "Gemma 3 12B (Free)".to_string(),
            tier: ModelTier::SmallFast,
        },
        FreeModelEntry {
            id: "google/gemma-3-27b-it:free".to_string(),
            display_name: "Gemma 3 27B (Free)".to_string(),
            tier: ModelTier::Medium,
        },
        FreeModelEntry {
            id: "meta-llama/llama-3.2-3b-instruct:free".to_string(),
            display_name: "Llama 3.2 3B (Free)".to_string(),
            tier: ModelTier::SmallFast,
        },
    ]
}

#[derive(Debug, Deserialize)]
struct ModelsResponse {
    data: Vec<RawModel>,
}

#[derive(Debug, Deserialize)]
struct RawModel {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    pricing: Option<RawPricing>,
}

#[derive(Debug, Deserialize)]
struct RawPricing {
    #[serde(default)]
    prompt: String,
    #[serde(default)]
    completion: String,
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

    for m in parsed.data {
        if m.id == OPENROUTER_FREE_ROUTER {
            continue;
        }
        let is_free = m.id.ends_with(":free")
            || m.pricing.as_ref().is_some_and(|p| {
                p.prompt.parse::<f64>().ok() == Some(0.0)
                    && p.completion.parse::<f64>().ok() == Some(0.0)
            });
        if !is_free {
            continue;
        }
        let display_name = if m.name.trim().is_empty() {
            m.id.clone()
        } else {
            m.name.trim().to_string()
        };
        let tier = classify_model_tier(&m.id, &display_name);
        entries.push(FreeModelEntry {
            id: m.id,
            display_name,
            tier,
        });
    }

    // Keep auto-router first, then sort by tier (SmallFast -> Medium -> OtherFree), then name.
    entries[1..].sort_by(|a, b| {
        a.tier
            .cmp(&b.tier)
            .then_with(|| a.display_name.cmp(&b.display_name))
    });
    // Cap to a clean UI-friendly size while keeping all small/medium hits near the top.
    entries.truncate(24);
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
    if tokens.iter().any(|t| small_tokens.contains(t)) {
        return ModelTier::SmallFast;
    }

    // Medium indicators (20b..35b, medium, small)
    let medium_tokens = ["20b", "22b", "24b", "27b", "30b", "32b", "medium", "small"];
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
}
