//! The model registry (`.cae/models.toml`).
//!
//! Models are user-configurable; nothing about specific providers, models or
//! quantization formats is hardcoded in the core beyond the example seed
//! registry written by `cae init`. The registry maps a simple alias to a
//! client-specific provider/model identifier pair.

use std::fs;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use cae_protocol::messages::{ModelInfo, ModelRef};

use crate::store::Store;

/// Availability status of a registry entry.
///
/// The controller refreshes this at runtime from the connected client's model
/// list when the client supports it; the stored value is a hint that survives
/// restarts and can be set by users or `cae doctor`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Availability {
    /// Never checked yet.
    #[default]
    Unverified,
    /// The connected client reported this model as available.
    Verified,
    /// The connected client reported it missing, or the user marked it so.
    Unavailable,
}

impl Availability {
    pub fn as_str(&self) -> &'static str {
        match self {
            Availability::Unverified => "unverified",
            Availability::Verified => "verified",
            Availability::Unavailable => "unavailable",
        }
    }
}

/// One registry entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelEntry {
    /// Simple identifier used in commands (`CAE SWITCH Qwen4_Q8`).
    pub alias: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub display_name: Option<String>,
    /// Client-specific provider namespace (e.g. "ai-box" for OpenCode).
    pub provider: String,
    /// Client-specific model identifier. Verified against the live client
    /// configuration, never assumed.
    pub model_id: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub context_capacity: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub output_capacity: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub capabilities: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub availability: Option<Availability>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub notes: Option<String>,
}

impl ModelEntry {
    pub fn model_ref(&self) -> ModelRef {
        ModelRef {
            provider_id: self.provider.clone(),
            model_id: self.model_id.clone(),
            alias: Some(self.alias.clone()),
            display_name: self
                .display_name
                .clone()
                .or_else(|| Some(self.alias.clone())),
        }
    }

    /// Aliases are simple identifiers (letters, digits, `_`, `.`, `-`) so they
    /// cannot carry payloads into shells or paths.
    pub fn validate_alias(alias: &str) -> Result<()> {
        if alias.is_empty() {
            anyhow::bail!("model alias must not be empty");
        }
        if let Some(bad) = alias
            .chars()
            .find(|c| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '.' | '-'))
        {
            anyhow::bail!("model alias {alias:?} contains invalid character {bad:?}");
        }
        Ok(())
    }
}

/// The registry file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelRegistry {
    #[serde(default)]
    pub models: Vec<ModelEntry>,
}

impl ModelRegistry {
    /// Exact-match lookup.
    pub fn get(&self, alias: &str) -> Option<&ModelEntry> {
        self.models.iter().find(|m| m.alias == alias)
    }

    /// Case-insensitive fallback lookup (convenience for humans).
    pub fn get_fuzzy(&self, alias: &str) -> Option<&ModelEntry> {
        self.get(alias).or_else(|| {
            self.models
                .iter()
                .find(|m| m.alias.eq_ignore_ascii_case(alias))
        })
    }

    /// Validate the whole registry: unique aliases, valid characters,
    /// non-empty provider/model_id.
    pub fn validate(&self) -> Result<()> {
        let mut seen: Vec<&str> = Vec::new();
        for m in &self.models {
            ModelEntry::validate_alias(&m.alias)?;
            if seen.contains(&m.alias.as_str()) {
                anyhow::bail!("duplicate model alias {:?}", m.alias);
            }
            if m.provider.trim().is_empty() {
                anyhow::bail!("model {:?} has empty provider", m.alias);
            }
            if m.model_id.trim().is_empty() {
                anyhow::bail!("model {:?} has empty model_id", m.alias);
            }
            seen.push(&m.alias);
        }
        Ok(())
    }

    /// The example seed registry written by `cae init`. These identifiers were
    /// verified against the local OpenCode configuration on 2026-12-10 and are
    /// examples only — users must adapt them; `cae doctor` verifies against
    /// the live client.
    pub fn example_defaults() -> Self {
        Self {
            models: vec![
                ModelEntry {
                    alias: "Qwen4_Q4".into(),
                    display_name: Some("Qwen4 35B A3B (Q4)".into()),
                    provider: "ai-box".into(),
                    model_id: "Qwen4-35B-A3B".into(),
                    context_capacity: Some(1_048_576),
                    output_capacity: Some(32_768),
                    capabilities: Some(vec!["tools".into(), "reasoning".into()]),
                    availability: None,
                    notes: Some("Example identifier — verify with `cae doctor`.".into()),
                },
                ModelEntry {
                    alias: "Qwen4_Q8".into(),
                    display_name: Some("Qwen4 35B A3B (Q8 XL)".into()),
                    provider: "ai-box".into(),
                    model_id: "Qwen4-35B-A3B-UD-Q8_K_XL".into(),
                    context_capacity: Some(1_048_576),
                    output_capacity: Some(32_768),
                    capabilities: Some(vec!["tools".into(), "reasoning".into()]),
                    availability: None,
                    notes: Some("Example identifier — verify with `cae doctor`.".into()),
                },
                ModelEntry {
                    alias: "Qwen4_BF16".into(),
                    display_name: Some("Qwen4 35B A3B (BF16)".into()),
                    provider: "ai-box".into(),
                    model_id: "Qwen4-35B-A3B-BF16".into(),
                    context_capacity: Some(1_048_576),
                    output_capacity: Some(32_768),
                    capabilities: Some(vec!["tools".into(), "reasoning".into()]),
                    availability: None,
                    notes: Some("Example identifier — verify with `cae doctor`.".into()),
                },
            ],
        }
    }
}

/// Map a registry entry onto the wire type reported by `ctl.models` and
/// rendered by `cae models`.
///
/// `available` follows the documented contract: `Some(true)` when the client
/// reported the model as available, `Some(false)` when the client reported it
/// missing, `None` when availability was never checked (unverified).
pub fn model_info(entry: &ModelEntry) -> ModelInfo {
    ModelInfo {
        model: entry.model_ref(),
        available: entry.availability.and_then(|a| match a {
            Availability::Verified => Some(true),
            Availability::Unavailable => Some(false),
            Availability::Unverified => None,
        }),
        context_capacity: entry.context_capacity,
        output_capacity: entry.output_capacity,
        capabilities: entry.capabilities.clone(),
    }
}

/// Load the registry. `None` when the file does not exist.
pub fn load_registry(store: &Store) -> Result<Option<ModelRegistry>> {
    let path = store.models_path();
    if !path.exists() {
        return Ok(None);
    }
    let text = fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let reg: ModelRegistry =
        toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    reg.validate()?;
    Ok(Some(reg))
}

/// Load registry, seeding and writing the example defaults when absent.
pub fn load_registry_or_seed(store: &Store) -> Result<ModelRegistry> {
    if let Some(reg) = load_registry(store)? {
        return Ok(reg);
    }
    let reg = ModelRegistry::example_defaults();
    save_registry(store, &reg)?;
    Ok(reg)
}

/// Persist the registry (atomically).
pub fn save_registry(store: &Store, reg: &ModelRegistry) -> Result<()> {
    reg.validate()?;
    let header = "# CAE model registry.\n\
        # Aliases are used in commands (CAE SWITCH <alias>); provider/model_id are\n\
        # client-specific identifiers. Verify availability with `cae doctor`.\n";
    let body = toml::to_string_pretty(reg)?;
    crate::store::atomic_write(
        store.models_path().as_path(),
        format!("{header}\n{body}").as_bytes(),
    )
    .context("writing models.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_defaults_validate() {
        let reg = ModelRegistry::example_defaults();
        reg.validate().unwrap();
        assert!(reg.get("Qwen4_Q8").is_some());
        assert_eq!(
            reg.get("Qwen4_Q8").unwrap().model_id,
            "Qwen4-35B-A3B-UD-Q8_K_XL"
        );
        assert_eq!(
            reg.get("Qwen4_BF16").unwrap().model_id,
            "Qwen4-35B-A3B-BF16"
        );
    }

    #[test]
    fn fuzzy_lookup_is_case_insensitive() {
        let reg = ModelRegistry::example_defaults();
        assert!(reg.get("qwen4_q8").is_none());
        assert_eq!(reg.get_fuzzy("qwen4_q8").unwrap().alias, "Qwen4_Q8");
        assert_eq!(reg.get_fuzzy("QWEN4_BF16").unwrap().alias, "Qwen4_BF16");
    }

    #[test]
    fn model_info_maps_availability() {
        let mut entry = ModelEntry {
            alias: "x".into(),
            display_name: None,
            provider: "p".into(),
            model_id: "i".into(),
            context_capacity: None,
            output_capacity: None,
            capabilities: None,
            availability: None,
            notes: None,
        };
        // Never checked: availability is unknown (None), not "false".
        assert_eq!(model_info(&entry).available, None);

        entry.availability = Some(Availability::Verified);
        assert_eq!(model_info(&entry).available, Some(true));

        entry.availability = Some(Availability::Unavailable);
        assert_eq!(model_info(&entry).available, Some(false));

        // Unverified stored explicitly also maps to unknown.
        entry.availability = Some(Availability::Unverified);
        assert_eq!(model_info(&entry).available, None);
    }

    #[test]
    fn rejects_duplicate_aliases() {
        let mut reg = ModelRegistry::example_defaults();
        reg.models.push(ModelEntry {
            alias: "Qwen4_Q8".into(),
            display_name: None,
            provider: "p".into(),
            model_id: "m".into(),
            context_capacity: None,
            output_capacity: None,
            capabilities: None,
            availability: None,
            notes: None,
        });
        assert!(reg.validate().is_err());
    }

    #[test]
    fn rejects_bad_alias_characters() {
        assert!(ModelEntry::validate_alias("a b").is_err());
        assert!(ModelEntry::validate_alias("a;b").is_err());
        assert!(ModelEntry::validate_alias("").is_err());
        assert!(ModelEntry::validate_alias("Qwen4_Q8.x-1").is_ok());
    }

    #[test]
    fn registry_toml_round_trip() {
        let dir = std::env::temp_dir().join(format!("cae-models-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::open(&dir);
        store.ensure_layout().unwrap();
        assert!(load_registry(&store).unwrap().is_none());

        let seeded = load_registry_or_seed(&store).unwrap();
        assert_eq!(seeded.models.len(), 3);
        // Second load reads the file, no re-seed.
        let again = load_registry_or_seed(&store).unwrap();
        assert_eq!(again, seeded);

        let text = std::fs::read_to_string(store.models_path()).unwrap();
        assert!(text.starts_with("# CAE model registry"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn availability_serializes_snake_case() {
        let e = ModelEntry {
            alias: "m".into(),
            display_name: None,
            provider: "p".into(),
            model_id: "i".into(),
            context_capacity: None,
            output_capacity: None,
            capabilities: None,
            availability: Some(Availability::Unverified),
            notes: None,
        };
        let t = toml::to_string(&e).unwrap();
        assert!(t.contains("availability = \"unverified\""), "{t}");
    }
}
