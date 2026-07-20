//! Dynamic Codex model discovery.
//!
//! Codex hardcoding goes stale the moment OpenAI ships a new model name (and a
//! ChatGPT-account login rejects any `-m` it doesn't recognise). Instead of a
//! baked-in list, read the models Codex itself caches at
//! `~/.codex/models_cache.json` and surface exactly those the account can use.
//! Missing/unparseable cache -> `None`, and the caller falls back to the
//! curated list.

use crate::config::AgentOptions;
use serde_json::Value;

/// Reasoning efforts in ascending order. The picker offers the intersection of
/// what every surfaced model supports, walked in this order, so any
/// (model, effort) pair it allows is valid for all of them.
const EFFORT_ORDER: [&str; 6] = ["low", "medium", "high", "xhigh", "max", "ultra"];

/// Discover Codex's usable models from its on-disk cache, or `None` if the
/// cache is absent or yields nothing selectable.
pub fn discover() -> Option<AgentOptions> {
    let path = dirs::home_dir()?.join(".codex").join("models_cache.json");
    let raw = std::fs::read_to_string(path).ok()?;
    parse_cache(&raw)
}

/// Parse a `models_cache.json` body into `AgentOptions`. Only models Codex
/// marks visible (`visibility != "hide"`) are surfaced, in file order. Efforts
/// are the intersection of each surfaced model's supported reasoning levels.
/// Model and effort defaults are left unset so a session defers to the user's
/// own `~/.codex/config.toml` unless they pick explicitly.
fn parse_cache(raw: &str) -> Option<AgentOptions> {
    let root: Value = serde_json::from_str(raw).ok()?;
    let entries = root.get("models")?.as_array()?;

    let mut models: Vec<String> = Vec::new();
    let mut effort_sets: Vec<Vec<String>> = Vec::new();
    for entry in entries {
        if entry.get("visibility").and_then(Value::as_str) == Some("hide") {
            continue;
        }
        let Some(slug) = entry.get("slug").and_then(Value::as_str) else {
            continue;
        };
        models.push(slug.to_string());
        let efforts: Vec<String> = entry
            .get("supported_reasoning_levels")
            .and_then(Value::as_array)
            .map(|levels| {
                levels
                    .iter()
                    .filter_map(|l| l.get("effort").and_then(Value::as_str))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        effort_sets.push(efforts);
    }

    if models.is_empty() {
        return None;
    }

    // Intersection across surfaced models, in canonical ascending order.
    let efforts: Vec<String> = EFFORT_ORDER
        .iter()
        .filter(|e| effort_sets.iter().all(|set| set.iter().any(|x| x == *e)))
        .map(|e| e.to_string())
        .collect();

    Some(AgentOptions {
        models,
        efforts,
        default_model: None,
        default_effort: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Mirrors the real cache shape: visible + hidden models, differing effort
    // sets, and an entry missing a slug.
    const SAMPLE: &str = r#"{
      "fetched_at": "2026-07-20",
      "models": [
        {
          "slug": "gpt-5.6-terra",
          "visibility": "list",
          "supported_reasoning_levels": [
            {"effort": "low"}, {"effort": "medium"}, {"effort": "high"},
            {"effort": "xhigh"}, {"effort": "max"}, {"effort": "ultra"}
          ]
        },
        {
          "slug": "gpt-5.5",
          "visibility": "list",
          "supported_reasoning_levels": [
            {"effort": "low"}, {"effort": "medium"}, {"effort": "high"}, {"effort": "xhigh"}
          ]
        },
        {
          "slug": "gpt-5.4-mini",
          "visibility": "hide",
          "supported_reasoning_levels": [{"effort": "low"}]
        },
        { "visibility": "list", "supported_reasoning_levels": [] }
      ]
    }"#;

    #[test]
    fn surfaces_visible_models_and_effort_intersection() {
        let opts = parse_cache(SAMPLE).unwrap();
        // Hidden model dropped; slug-less entry dropped; visible ones kept in order.
        assert_eq!(opts.models, vec!["gpt-5.6-terra", "gpt-5.5"]);
        // Intersection of terra (all six) and 5.5 (up to xhigh) => no max/ultra.
        assert_eq!(opts.efforts, vec!["low", "medium", "high", "xhigh"]);
        // Defaults deferred to the user's own codex config.
        assert_eq!(opts.default_model, None);
        assert_eq!(opts.default_effort, None);
    }

    #[test]
    fn malformed_or_empty_cache_yields_none() {
        assert!(parse_cache("not json").is_none());
        assert!(parse_cache(r#"{"models": []}"#).is_none());
        assert!(parse_cache(r#"{"nope": 1}"#).is_none());
        // Every model hidden -> nothing selectable.
        assert!(parse_cache(r#"{"models":[{"slug":"x","visibility":"hide"}]}"#).is_none());
    }
}
