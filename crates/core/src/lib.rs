//! Pure catalogue, protocol and inference rules shared by every entry point.
use anyhow::{anyhow, bail, ensure, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

mod engine;
pub mod lifecycle;
pub use engine::*;

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub schema: u8,
    pub paths: BTreeMap<String, String>,
    pub server: Server,
    pub translation: Translation,
    pub probe: Probe,
    pub assets: Assets,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Server {
    pub host: String,
    pub port: u16,
    pub credential_file: String,
    pub allow_lan: bool,
    pub ready_timeout_s: u64,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Translation {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub python: String,
    // Preserve the serialized identity of an existing plan. The proxy is embedded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_dir: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Probe {
    pub interval_ms: u64,
    pub timeout_ms: u64,
    pub stale_ms: u64,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Assets {
    pub source: String,
}

impl Settings {
    pub fn local_only(&self) -> bool {
        self.server.host == "127.0.0.1"
            && (!self.translation.enabled || self.translation.host == "127.0.0.1")
    }

    pub fn validate(&self) -> Result<()> {
        let s = &self.server;
        ensure!(
            self.schema == 2 && s.port > 0 && (1..=540).contains(&s.ready_timeout_s),
            "INVALID_SERVER"
        );
        let valid_host = |host: &str| host == "127.0.0.1" || (s.allow_lan && host == "0.0.0.0");
        ensure!(valid_host(&s.host), "INVALID_BIND");
        ensure!(!s.credential_file.is_empty(), "INVALID_CREDENTIAL_PATH");
        let t = &self.translation;
        ensure!(
            valid_host(&t.host) && t.port != 0 && (!t.enabled || t.port != s.port),
            "INVALID_TRANSLATION"
        );
        let p = &self.probe;
        ensure!(
            (500..=30000).contains(&p.interval_ms)
                && (100..p.interval_ms).contains(&p.timeout_ms)
                && (p.interval_ms * 2..=120000).contains(&p.stale_ms),
            "INVALID_PROBE"
        );
        for (name, value) in &self.paths {
            ensure!(
                valid_id(name)
                    && !value.contains('$')
                    && (value.starts_with('/') || value.starts_with("~/")),
                "INVALID_PATH"
            );
        }
        Ok(())
    }

    pub fn expand(&self, input: &str, home: &str) -> Result<String> {
        let mut path = input.to_string();
        for (name, base) in &self.paths {
            path = path.replace(&format!("${{{name}}}"), base);
        }
        if let Some(rest) = path.strip_prefix("~/") {
            path = format!("{home}/{rest}");
        }
        ensure!(
            path.starts_with('/')
                && !path.contains('$')
                && !path.chars().any(char::is_control)
                && !path.split('/').any(|c| c == ".."),
            "INVALID_PATH"
        );
        Ok(path)
    }
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub model: String,
    pub context: String,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Registry {
    pub schema: u8,
    pub frameworks: Vec<Framework>,
    pub models: Vec<Model>,
    pub contexts: Vec<Context>,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Framework {
    pub id: String,
    pub label: String,
    pub adapter: String,
    pub executable: String,
    pub cwd: String,
    #[serde(default)]
    pub default_model: Option<String>,
    #[serde(default)]
    pub extra_args: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Model {
    pub id: String,
    pub label: String,
    pub framework: String,
    pub alias: Option<String>,
    pub config: Option<String>,
    pub pack: Option<String>,
    pub contexts: Option<Vec<String>>,
    pub default_context: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Context {
    pub id: String,
    pub label: String,
    pub max_context: u32,
}

pub fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|x| x.is_ascii_alphanumeric() || b"-_.".contains(&x))
}

fn unique<'a>(ids: impl Iterator<Item = &'a str>) -> Result<()> {
    let mut seen = HashSet::new();
    for id in ids {
        ensure!(
            valid_id(id) && seen.insert(id.to_ascii_lowercase()),
            "INVALID_OR_DUPLICATE_ID"
        );
    }
    ensure!(!seen.is_empty(), "EMPTY_CATALOG");
    Ok(())
}

impl Model {
    pub fn supports(&self, id: &str) -> bool {
        self.contexts
            .as_ref()
            .is_none_or(|xs| xs.iter().any(|x| x == id))
    }
}

impl Registry {
    pub fn framework(&self, id: &str) -> Result<&Framework> {
        self.frameworks
            .iter()
            .find(|x| x.id == id)
            .ok_or_else(|| anyhow!("UNKNOWN_FRAMEWORK"))
    }

    pub fn model(&self, id: &str) -> Result<&Model> {
        self.models
            .iter()
            .find(|x| x.id == id)
            .ok_or_else(|| anyhow!("UNKNOWN_MODEL"))
    }

    pub fn context(&self, id: &str) -> Result<&Context> {
        self.contexts
            .iter()
            .find(|x| x.id == id)
            .ok_or_else(|| anyhow!("UNKNOWN_CONTEXT"))
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(self.schema == 2, "UNSUPPORTED_SCHEMA");
        unique(self.frameworks.iter().map(|f| f.id.as_str()))?;
        unique(self.models.iter().map(|m| m.id.as_str()))?;
        unique(self.contexts.iter().map(|c| c.id.as_str()))?;
        ensure!(
            self.contexts
                .iter()
                .all(|c| c.max_context > 0 && !c.label.is_empty()),
            "INVALID_CONTEXT"
        );
        for f in &self.frameworks {
            ensure!(
                !f.label.is_empty() && !f.executable.is_empty() && !f.cwd.is_empty(),
                "INVALID_FRAMEWORK"
            );
            validate_args(&f.adapter, &f.extra_args)?;
            if let Some(id) = &f.default_model {
                ensure!(self.model(id)?.framework == f.id, "INVALID_DEFAULT_MODEL");
            }
        }
        let mut aliases = HashSet::new();
        for m in &self.models {
            let f = self.framework(&m.framework)?;
            ensure!(!m.label.is_empty(), "INVALID_LABEL");
            if f.adapter == "basalt-v1" {
                let alias = m.alias.as_deref().unwrap_or_default();
                ensure!(
                    !alias.is_empty()
                        && !alias.starts_with('-')
                        && !alias.chars().any(char::is_control)
                        && aliases.insert((&m.framework, alias))
                        && m.pack.is_some()
                        && m.config.is_none(),
                    "INVALID_PACK"
                );
            } else {
                ensure!(
                    m.config.is_some() && m.pack.is_none() && m.alias.is_none(),
                    "INVALID_CONFIG"
                );
            }
            if let Some(ids) = &m.contexts {
                unique(ids.iter().map(String::as_str))?;
                for id in ids {
                    self.context(id)?;
                }
            }
            if let Some(id) = &m.default_context {
                self.context(id)?;
                ensure!(m.supports(id), "INVALID_DEFAULT_CONTEXT");
            }
        }
        Ok(())
    }

    pub fn check(&self, sel: &Selection) -> Result<()> {
        self.context(&sel.context)?;
        ensure!(
            self.model(&sel.model)?.supports(&sel.context),
            "INCOMPATIBLE_CONTEXT"
        );
        Ok(())
    }

    pub fn select(&self, current: &Selection, kind: &str, id: &str) -> Result<Selection> {
        let model = match kind {
            "model" => self.model(id)?,
            "framework" => {
                let f = self.framework(id)?;
                let old = self.model(&current.model)?;
                if old.framework == id {
                    old
                } else if let Some(default) = &f.default_model {
                    self.model(default)?
                } else {
                    let mut options = self.models.iter().filter(|m| m.framework == id);
                    let candidate = options
                        .next()
                        .ok_or_else(|| anyhow!("NO_COMPATIBLE_MODEL"))?;
                    ensure!(options.next().is_none(), "AMBIGUOUS_MODEL");
                    candidate
                }
            }
            "context" => {
                let sel = Selection {
                    model: current.model.clone(),
                    context: id.into(),
                };
                self.check(&sel)?;
                return Ok(sel);
            }
            _ => bail!("INVALID_KIND"),
        };
        let context = if model.supports(&current.context) && self.context(&current.context).is_ok()
        {
            current.context.clone()
        } else if let Some(default) = &model.default_context {
            default.clone()
        } else {
            self.contexts
                .iter()
                .filter(|c| model.supports(&c.id))
                .max_by_key(|c| c.max_context)
                .ok_or_else(|| anyhow!("NO_COMPATIBLE_CONTEXT"))?
                .id
                .clone()
        };
        Ok(Selection {
            model: model.id.clone(),
            context,
        })
    }

    pub fn display(&self, sel: &Selection) -> Value {
        json!({"framework":self.model(&sel.model).ok().map(|m| &m.framework),
            "model":sel.model, "context":sel.context})
    }

    pub fn catalog(&self) -> Value {
        json!({"schema":2,
            "frameworks": self.frameworks.iter().map(|f| json!({"id":f.id,"label":f.label})).collect::<Vec<_>>(),
            "models":self.models.iter().map(|m| json!({"id":m.id,"label":m.label,
                "framework":m.framework,"contexts":m.contexts})).collect::<Vec<_>>(),
            "contexts":self.contexts})
    }
}

pub fn resolve(catalog: &Value, filter: Option<&str>, q: &str) -> Result<(String, String)> {
    ensure!(!q.is_empty(), "EMPTY_QUERY");
    let q = q.to_lowercase();
    let mut best = 3;
    let mut hits = Vec::new();
    for kind in ["framework", "model", "context"] {
        if filter.is_some_and(|k| k != kind) {
            continue;
        }
        let key = format!("{kind}s");
        for item in catalog[&key].as_array().into_iter().flatten() {
            let id = item["id"].as_str().unwrap_or_default();
            let key = id.to_lowercase();
            let label = item["label"].as_str().unwrap_or_default().to_lowercase();
            let score = if key == q {
                0
            } else if label == q {
                1
            } else if key.contains(&q) || label.contains(&q) {
                2
            } else {
                continue;
            };
            if score < best {
                hits.clear();
                best = score;
            }
            if score == best {
                hits.push((kind.to_owned(), id.to_owned()));
            }
        }
    }
    ensure!(!hits.is_empty(), "NOT_FOUND");
    ensure!(hits.len() == 1, "AMBIGUOUS: {hits:?}");
    Ok(hits.remove(0))
}

#[cfg(test)]
mod registry_tests {
    use super::*;
    const DATA: &str = include_str!("../../../defaults/registry.dual.json");

    #[test]
    fn registry_and_switching() -> Result<()> {
        let r: Registry = serde_json::from_str(DATA)?;
        r.validate()?;
        let s = Selection {
            model: "qwen4-35b-basalt".into(),
            context: "1M".into(),
        };
        r.check(&s)?;
        assert_eq!(s.context, "1M");
        assert_eq!(
            r.framework("basalt")?.executable,
            "${PROJECT_DIR}/basalt/bin/basalt"
        );
        assert_eq!(
            r.models
                .iter()
                .flat_map(|m| r.contexts.iter().filter(move |c| m.supports(&c.id)))
                .count(),
            4
        );
        let a = r.select(&s, "model", "qwen38-flash-udq4k")?;
        assert_eq!(a.context, "512K");
        let b = r.select(&a, "context", "256K")?;
        assert_eq!(b.context, "256K");
        assert!(r.select(&b, "context", "128K").is_err());
        assert_eq!(r.select(&b, "framework", "basalt")?, s);
        assert!(resolve(&r.catalog(), None, "qwen4").is_err());
        assert_eq!(resolve(&r.catalog(), None, "basalt")?.0, "framework");
        Ok(())
    }

    #[test]
    fn invalid_inputs_rejected() -> Result<()> {
        let mut r: Registry = serde_json::from_str(DATA)?;
        r.models[0].contexts = Some(vec![]);
        assert!(r.validate().is_err());
        assert!(validate_args("basalt-v1", &["--host=example".to_string()]).is_err());
        assert!(validate_args("strata-v1", &["--api-key".to_string()]).is_err());
        Ok(())
    }
}
