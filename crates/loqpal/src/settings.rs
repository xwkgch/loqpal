//! CLI configuration. Only the controller starts or stops a running model.
use crate::{bus, control::Request, runtime::*, storage::*, submit, Cli};
use anyhow::{anyhow, bail, ensure, Context, Result};
use clap::{Args, Subcommand, ValueEnum};
use loqpal_core::Settings;
use serde_json::{json, Value};
use std::{
    fs,
    io::{IsTerminal, Read},
    path::PathBuf,
    process::{Command, Stdio},
};
use toml_edit::DocumentMut;
use zbus::Connection;

#[derive(Args)]
#[command(
    after_help = "不带参数时查看配置。示例\n  loqpal set remote on\n  loqpal set port 8571 --apply\n  loqpal set api-key"
)]
pub struct Options {
    /// 应用监听设置。运行中按需重启一次，已停止时保持停止
    #[arg(long, global = true)]
    apply: bool,
    #[command(subcommand)]
    change: Option<Change>,
}

#[derive(Subcommand)]
enum Change {
    /// 同时控制推理服务和翻译代理的远程监听
    Remote { mode: Mode },
    /// 仅设置推理服务的远程监听
    ServerRemote { mode: Mode },
    /// 仅设置翻译代理的远程监听。开放后客户端可借助代理调用推理
    MtRemote { mode: Mode },
    /// 推理服务端口
    Port { port: std::num::NonZeroU16 },
    /// 翻译代理端口
    MtPort { port: std::num::NonZeroU16 },
    /// 热更新 API Key，终端隐藏输入或从标准输入读取一行
    #[command(visible_alias = "apikey")]
    ApiKey {
        /// 仅在本机监听时允许清空密钥
        #[arg(long)]
        clear: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Mode {
    On,
    Off,
}

impl Mode {
    fn host(self) -> &'static str {
        match self {
            Self::On => "0.0.0.0",
            Self::Off => "127.0.0.1",
        }
    }
}

// Preserve users' TOML comments and the formatting of untouched fields.
fn replace(item: &mut toml_edit::Item, value: impl Into<toml_edit::Value>) -> Result<()> {
    let old = item.as_value_mut().context("INVALID_SETTINGS")?;
    let mut new = value.into();
    *new.decor_mut() = old.decor().clone();
    *old = new;
    Ok(())
}

fn edit(original: &str, change: &Change) -> Result<(String, Settings)> {
    let mut doc: DocumentMut = original.parse().map_err(|_| anyhow!("INVALID_SETTINGS"))?;
    match change {
        Change::Remote { mode } => {
            replace(&mut doc["server"]["host"], mode.host())?;
            replace(&mut doc["translation"]["host"], mode.host())?;
        }
        Change::ServerRemote { mode } => replace(&mut doc["server"]["host"], mode.host())?,
        Change::MtRemote { mode } => replace(&mut doc["translation"]["host"], mode.host())?,
        Change::Port { port } => replace(&mut doc["server"]["port"], i64::from(port.get()))?,
        Change::MtPort { port } => replace(&mut doc["translation"]["port"], i64::from(port.get()))?,
        Change::ApiKey { .. } => bail!("INVALID_ARGUMENTS"),
    }
    if matches!(
        change,
        Change::Remote { .. } | Change::ServerRemote { .. } | Change::MtRemote { .. }
    ) {
        let lan = ["server", "translation"]
            .iter()
            .any(|section| doc[*section]["host"].as_str() == Some("0.0.0.0"));
        replace(&mut doc["server"]["allow_lan"], lan)?;
    }
    let text = doc.to_string();
    let settings: Settings = toml::from_str(&text).map_err(|_| anyhow!("INVALID_SETTINGS"))?;
    ensure!(
        !settings.translation.enabled || settings.server.port != settings.translation.port,
        "PORT_CONFLICT"
    );
    settings.validate()?;
    Ok((text, settings))
}

fn endpoints(s: &Settings) -> Value {
    let t = &s.translation;
    json!({
        "server": {"remote":s.server.host=="0.0.0.0","host":s.server.host,"port":s.server.port},
        "translation":{"enabled":t.enabled,"remote":t.host=="0.0.0.0","host":t.host,"port":t.port}
    })
}

fn running_plan(p: &Paths) -> Option<Plan> {
    let unit = Unit::read(UNIT).ok()?;
    if !unit.same(&unit.invocation) {
        return None;
    }
    let plan = Plan::active(p).ok()?;
    plan.ready(p, &unit.invocation).then_some(plan)
}

fn summary(p: &Paths, s: &Settings) -> Value {
    let mut value = endpoints(s);
    value["ok"] = json!(true);
    value["changed"] = json!(false);
    value["status"] = json!("configured");
    value["active"] = json!(running_plan(p).map(|a| endpoints(&a.settings)));
    value["apiKeyConfigured"] = json!(credential_path(p, s)
        .and_then(|path| secret(&path))
        .ok()
        .map(|k| !k.is_empty()));
    value
}

fn update_api_key(p: &Paths, clear: bool) -> Result<Value> {
    let cfg = p.settings()?;
    let path = PathBuf::from(credential_path(p, &cfg)?);
    if path.try_exists()? || path.is_symlink() {
        use std::os::unix::fs::MetadataExt;
        let meta = fs::symlink_metadata(&path)?;
        ensure!(meta.is_file() && meta.uid() == uid(), "AUTH_CONFIG_INVALID");
    }
    let key = if clear {
        ensure!(cfg.local_only(), "LAN_AUTH_REQUIRED");
        // A saved local-only configuration may still have a live LAN listener.
        ensure!(
            !running_plan(p).is_some_and(
                |a| !a.settings.local_only() && std::path::Path::new(&a.credential) == path
            ),
            "LAN_AUTH_REQUIRED"
        );
        String::new()
    } else {
        let mut raw = String::new();
        if std::io::stdin().is_terminal() {
            let result = Command::new("systemd-ask-password")
                .args(["--echo=no", "新的 loqpal API Key"])
                .stdin(Stdio::inherit())
                .stderr(Stdio::inherit())
                .output()
                .context("KEY_PROMPT_UNAVAILABLE")?;
            ensure!(result.status.success(), "KEY_PROMPT_CANCELLED");
            raw = String::from_utf8(result.stdout).context("AUTH_CONFIG_INVALID")?;
        } else {
            std::io::stdin()
                .take(4097)
                .read_to_string(&mut raw)
                .context("AUTH_CONFIG_INVALID")?;
        }
        let key = parse_key(&raw)?;
        // An empty pipe or cancelled prompt should not open an existing server.
        ensure!(!key.is_empty(), "USE_EXPLICIT_CLEAR");
        key
    };
    atomic(&path, key.as_bytes())?;
    Ok(json!({"ok":true,"apiKeyRequired":!key.is_empty()}))
}

pub async fn execute(cli: &Cli, p: &Paths, options: &Options) -> Result<Value> {
    if options.change.is_none() && !options.apply {
        return Ok(summary(p, &p.settings()?));
    }
    if let Some(Change::ApiKey { clear }) = options.change {
        ensure!(!options.apply, "INVALID_ARGUMENTS");
        return update_api_key(p, clear);
    }

    let conn = Connection::session().await.ok();
    let online = if let Some(conn) = &conn {
        let snapshot = bus::call(conn, "GetSnapshot", None).await;
        match snapshot {
            Ok(s) => Some((conn, s)),
            Err(_) if options.apply => {
                output("systemctl", &["--user", "start", BACKEND])
                    .context("BACKEND_UNAVAILABLE")?;
                Some((
                    conn,
                    bus::call(conn, "GetSnapshot", None)
                        .await
                        .context("BACKEND_UNAVAILABLE")?,
                ))
            }
            Err(_) => None,
        }
    } else {
        None
    };
    configure(cli, p, options, online).await
}

pub(crate) async fn configure(
    cli: &Cli,
    p: &Paths,
    options: &Options,
    online: Option<(&Connection, Value)>,
) -> Result<Value> {
    ensure!(!options.apply || online.is_some(), "BACKEND_UNAVAILABLE");
    ensure!(
        cli.expected_revision.is_none() || online.is_some(),
        "BACKEND_UNAVAILABLE"
    );
    ensure!(cli.request_id.is_none(), "INVALID_ARGUMENTS");
    private_dir(&p.cfg)?;
    let _guard = lock(&p.cfg.join(".settings.lock"))?;
    let path = p.cfg.join("settings.toml");
    ensure!(fs::symlink_metadata(&path)?.is_file(), "INVALID_SETTINGS");
    let original = fs::read_to_string(&path)?;
    let mut config = p.load()?;
    let old_version = config.version();
    if let Some((_, state)) = &online {
        ensure!(state["schema"] == 2, "INCOMPATIBLE_SCHEMA");
        ensure!(
            cli.expected_revision.is_none_or(|r| state["revision"] == r),
            "STALE_REVISION"
        );
        ensure!(state["operation"].is_null(), "OP_IN_PROGRESS");
        if options.apply && state["phase"] != "stopped" {
            ensure!(
                state["phase"] == "ready" && state["owner"] == "managed",
                "INVALID_STATE"
            );
            // Do not activate a model saved earlier with 'use --next'.
            for field in ["framework", "model", "context"] {
                ensure!(
                    state["selected"][field] == state["running"][field],
                    "PENDING_SELECTION"
                );
            }
        }
    }
    if let Some(change) = &options.change {
        let (text, settings) = edit(&original, change)?;
        if config.settings.local_only() && !settings.local_only() {
            ensure!(
                !secret(&credential_path(p, &settings)?)?.is_empty(),
                "LAN_AUTH_REQUIRED"
            );
        }
        config.settings = settings;
        config.validate(p)?;
        if config.version() != old_version {
            ensure!(fs::read_to_string(&path)? == original, "INPUT_CHANGED");
            atomic(&path, text.as_bytes())?;
        }
    }
    let version = config.version();
    let mut result = summary(p, &config.settings);
    result["changed"] = json!(version != old_version);
    let Some((conn, state)) = online else {
        result["status"] = json!("saved_offline");
        result["reloadRequired"] = json!(true);
        return Ok(result);
    };
    let mut revision = state["revision"].as_u64().context("MISSING_REVISION")?;
    let mut steps = Vec::new();
    if state["catalogVersion"] != version {
        steps.push("reload");
    }
    if options.apply && state["phase"] != "stopped" {
        steps.push("apply");
    }
    result["status"] = json!(if state["phase"] == "stopped" {
        "next_start"
    } else {
        "saved"
    });
    for step in steps {
        ensure!(p.load()?.version() == version, "INPUT_CHANGED");
        let req = Request {
            request_id: id(),
            expected_revision: revision,
            command: step.into(),
            kind: String::new(),
            id: String::new(),
            policy: String::new(),
            interrupt: step == "apply" && cli.interrupt,
        };
        let response = submit(conn, &req, cli.no_wait).await?;
        if response["ok"] != true || step == "apply" {
            result["ok"] = response["ok"].clone();
            result["status"] = response["status"].clone();
            result["operationId"] = response["operationId"].clone();
            result["code"] = response["code"].clone();
            result["active"] = json!(running_plan(p).map(|a| endpoints(&a.settings)));
            result["reloadRequired"] = json!(step == "reload");
            return Ok(result);
        }
        revision = response["revision"].as_u64().context("MISSING_REVISION")?;
    }
    Ok(result)
}

pub fn print(value: &Value) {
    if let Some(required) = value["apiKeyRequired"].as_bool() {
        println!("API Key 已{}", if required { "更新" } else { "清空" });
        return;
    }
    for (name, label) in [("server", "推理服务"), ("translation", "翻译代理")] {
        let item = &value[name];
        let scope = if item["enabled"] == false {
            "未启用"
        } else if item["remote"] == true {
            "允许远程"
        } else {
            "仅本机"
        };
        print!(
            "{label}  {}:{}  {scope}",
            item["host"].as_str().unwrap_or_default(),
            item["port"]
        );
        let active = &value["active"][name];
        if !active.is_null() && active != item && active["enabled"] != false {
            print!(
                "    当前运行 {}:{}",
                active["host"].as_str().unwrap_or_default(),
                active["port"]
            );
        }
        println!();
    }
    println!(
        "API Key   {}",
        match value["apiKeyConfigured"].as_bool() {
            Some(true) => "已设置",
            Some(false) => "已清空",
            None => "缺失或不可用",
        }
    );
    match value["status"].as_str() {
        Some("saved_offline") => println!("已保存。控制器离线，恢复后运行 loqpal set --apply。"),
        Some("saved") => println!("配置已保存。运行 loqpal set --apply 可应用到当前服务。"),
        Some("next_start") => println!("配置已保存，下次启动时生效。"),
        Some("applied") => println!("已应用。"),
        Some("unchanged") => println!("当前服务已使用此配置。"),
        Some("accepted") => println!("正在应用，操作 ID {}", value["operationId"]),
        _ => {}
    }
}
