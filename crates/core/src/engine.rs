use super::*;

pub fn validate_args(adapter: &str, args: &[String]) -> Result<()> {
    ensure!(
        matches!(adapter, "strata-v1" | "basalt-v1"),
        "UNKNOWN_ADAPTER"
    );
    let mut flags = HashSet::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        ensure!(flags.insert(arg), "DUPLICATE_FLAG");
        if arg == "--fit-max-tokens" {
            continue;
        }
        ensure!(adapter == "basalt-v1", "INVALID_FLAG");
        let value = it.next().ok_or_else(|| anyhow!("MISSING_FLAG_VALUE"))?;
        let valid = match arg.as_str() {
            "--vision" => matches!(value.as_str(), "dynamic" | "off" | "cpu"),
            "--script-filter" => matches!(value.as_str(), "auto" | "off" | "ban-cjk"),
            "--kv" => matches!(value.as_str(), "int8" | "fp16"),
            "--max-running" => value.parse::<u32>().is_ok_and(|v| (1..=256).contains(&v)),
            "--stall-seconds" => value.parse::<u32>().is_ok_and(|v| v <= 86400),
            _ => false,
        };
        ensure!(valid, "INVALID_FLAG");
    }
    Ok(())
}

pub fn patch_strata(cfg: &mut Value, tokens: u32) -> Result<String> {
    ensure!(
        cfg.get("api_keys").is_none() && cfg.get("telemetry_read_key").is_none(),
        "CONFLICTING_AUTH"
    );
    let alias = cfg["model_name"]
        .as_str()
        .filter(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))
        .ok_or_else(|| anyhow!("INVALID_MODEL_NAME"))?
        .to_string();
    let args = cfg["args"]
        .as_array_mut()
        .ok_or_else(|| anyhow!("INVALID_ENGINE_ARGS"))?;
    let mut pos = None;
    for (i, arg) in args.iter().enumerate() {
        let arg = arg.as_str().ok_or_else(|| anyhow!("INVALID_ENGINE_ARG"))?;
        ensure!(!arg.starts_with("--max-context="), "INVALID_CONTEXT_ARG");
        if arg == "--max-context" {
            ensure!(pos.replace(i + 1).is_none(), "DUPLICATE_CONTEXT");
        }
    }
    if let Some(i) = pos {
        ensure!(
            args.get(i)
                .and_then(Value::as_str)
                .is_some_and(|x| x.parse::<u32>().is_ok()),
            "INVALID_CONTEXT_ARG"
        );
        args[i] = json!(tokens.to_string());
    } else {
        args.extend([json!("--max-context"), json!(tokens.to_string())]);
    }
    Ok(alias)
}

pub fn health(adapter: &str, h: &Value, alias: &str, tokens: u32, require_key: bool) -> Result<()> {
    let service = match adapter {
        "basalt-v1" => "basalt",
        "strata-v1" => "strata",
        _ => bail!("UNKNOWN_ADAPTER"),
    };
    ensure!(h["service"] == service, "SERVICE_MISMATCH");
    ensure!(
        h["status"] == "ok"
            && h["loaded"] == true
            && (service != "basalt" || h["loading"] == false),
        "LOADING"
    );
    if require_key {
        ensure!(h["api_key"] == true, "AUTH_DISABLED");
    } else {
        ensure!(h["api_key"] == false, "AUTH_UNEXPECTED");
    }
    ensure!(
        h["model"] == alias && h["max_context"] == tokens,
        "MODEL_MISMATCH"
    );
    Ok(())
}

pub fn listed(models: &Value, alias: &str) -> bool {
    models["data"].as_array().is_some_and(|items| {
        items.iter().any(|m| {
            m["id"] == alias
                && !matches!(
                    m["status"]["value"]
                        .as_str()
                        .or_else(|| m["status"].as_str()),
                    Some("unloaded" | "loading" | "failed")
                )
        })
    })
}

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Metrics {
    pub running_requests: Option<u64>,
    pub queued_requests: Option<u64>,
    pub decode_tok_s: Option<f64>,
    pub prefill_tok_s: Option<f64>,
}

impl Metrics {
    pub fn busy(&self) -> Option<bool> {
        match (self.running_requests, self.queued_requests) {
            (Some(0), Some(0)) => Some(false),
            (Some(1..), _) | (_, Some(1..)) => Some(true),
            _ => None,
        }
    }
}

pub fn metrics(adapter: &str, alias: &str, body: &str) -> Metrics {
    let names = match adapter {
        "basalt-v1" => [
            "basalt_requests_running",
            "basalt_requests_waiting",
            "basalt_decode_tokens_per_second",
            "basalt_prefill_tokens_per_second",
        ],
        "strata-v1" => [
            "vllm:num_requests_running",
            "vllm:num_requests_waiting",
            "strata:live_tok_s",
            "strata:live_prefill_tok_s_mean",
        ],
        _ => return Metrics::default(),
    };
    let escaped = serde_json::to_string(alias).unwrap_or_default();
    let label = format!("model_name={escaped}");
    let mut seen = [false; 4];
    let mut values = [None; 4];
    for line in body.lines() {
        let Some((key, rest)) = line.trim().split_once('{') else {
            continue;
        };
        let Some(i) = names.iter().position(|n| *n == key) else {
            continue;
        };
        let Some((labels, value)) = rest.rsplit_once('}') else {
            continue;
        };
        if labels.trim() != label {
            continue;
        }
        // Both supported exporters write one scalar and no explicit sample timestamp.
        let val = value
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v >= 0.0);
        values[i] = if seen[i] { None } else { val };
        seen[i] = true;
    }
    let count = |i: usize| {
        values[i]
            .filter(|n| n.fract() == 0.0 && *n < (1_u64 << 53) as f64)
            .map(|n| n as u64)
    };
    Metrics {
        running_requests: count(0),
        queued_requests: count(1),
        decode_tok_s: values[2],
        prefill_tok_s: values[3],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_loading_and_wrong_identity() {
        let mut h = json!({"service":"basalt","status":"ok","loaded":true,"loading":true,"api_key":true,"model":"m","max_context":256});
        assert!(health("basalt-v1", &h, "m", 256, true).is_err());
        h["loading"] = json!(false);
        assert!(health("basalt-v1", &h, "m", 256, true).is_ok());
        assert!(health("basalt-v1", &h, "m", 512, true).is_err());
        assert!(health("basalt-v1", &h, "m", 256, false).is_err());
        h["api_key"] = json!(false);
        assert!(health("basalt-v1", &h, "m", 256, true).is_err());
        assert!(health("basalt-v1", &h, "m", 256, false).is_ok());
        h["api_key"] = Value::Null;
        assert!(health("basalt-v1", &h, "m", 256, false).is_err());
    }
    #[test]
    fn reject_inactive_models_and_bad_samples() {
        for status in [
            json!("loading"),
            json!({"value":"failed"}),
            json!("unloaded"),
        ] {
            assert!(!listed(&json!({"data":[{"id":"m","status":status}]}), "m"));
        }
        for bad in ["0 trailing", "1.5", "-1", "Infinity", "1e100"] {
            let report = format!("basalt_requests_running{{model_name=\"m\"}} {bad}\nbasalt_requests_waiting{{model_name=\"m\"}} 0");
            assert_eq!(metrics("basalt-v1", "m", &report).busy(), None);
        }
    }

    #[test]
    fn unknown_is_not_idle() {
        let raw = r#"basalt_requests_running{model_name="m"} 0
basalt_requests_waiting{model_name="m"} 1
basalt_decode_tokens_per_second{model_name="m"} 8.3"#;
        let stats = metrics("basalt-v1", "m", raw);
        assert_eq!(stats.busy(), Some(true));
        assert_eq!(stats.decode_tok_s, Some(8.3));
        assert_eq!(metrics("basalt-v1", "other", raw).busy(), None);
        assert_eq!(
            metrics("basalt-v1", "m", &format!("{raw}\n{raw}")).busy(),
            None
        );
    }
}

#[cfg(test)]
mod config_tests {
    use super::*;
    #[test]
    fn patch_only_one_context() -> Result<()> {
        let mut cfg = json!({"model_name":"fixture","args":["--other","aa"]});
        patch_strata(&mut cfg, 128)?;
        patch_strata(&mut cfg, 256)?;
        assert_eq!(
            cfg["args"],
            json!(["--other", "aa", "--max-context", "256"])
        );
        cfg["args"] = json!(["--max-context", "1", "--max-context", "2"]);
        assert!(patch_strata(&mut cfg, 512).is_err());
        Ok(())
    }
    #[test]
    fn strata_metrics() {
        let report = r#"vllm:num_requests_running{model_name="m"} 0
vllm:num_requests_waiting{model_name="m"} 0
strata:live_tok_s{model_name="m"} NaN
strata:live_prefill_tok_s_mean{model_name="m"} 18.2"#;
        let result = metrics("strata-v1", "m", report);
        assert_eq!(result.busy(), Some(false));
        assert!(result.decode_tok_s.is_none());
        assert_eq!(result.prefill_tok_s, Some(18.2));
    }
}
