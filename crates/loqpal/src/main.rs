mod assets;
mod bus;
mod control;
mod mt;
mod runtime;
mod settings;
mod storage;

use anyhow::{anyhow, bail, ensure, Context, Result};
use clap::{Parser, Subcommand};
use loqpal_core::resolve;
use runtime::*;
use serde_json::{json, Value};
use std::{
    fs,
    os::unix::process::CommandExt,
    path::PathBuf,
    process::{Command, ExitCode},
    time::{Duration, Instant},
};
use storage::*;

#[derive(Parser)]
#[command(name = "loqpal", version, about = "本地推理服务与桌面伙伴")]
struct Cli {
    /// 使用 JSON 输出
    #[arg(long, global = true)]
    json: bool,
    /// 提交后返回操作 ID，不等待执行结果
    #[arg(long, global = true)]
    no_wait: bool,
    /// 即使有活动请求或活动状态未知也允许中断
    #[arg(long, global = true)]
    interrupt: bool,
    /// 要求控制器版本与快照一致
    #[arg(long, global = true)]
    expected_revision: Option<u64>,
    /// 控制请求的幂等标识
    #[arg(long, global = true)]
    request_id: Option<String>,
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// 查看运行状态和实际模型
    Status {
        /// 仅读取保存的选项，不连接控制器
        #[arg(long)]
        offline: bool,
    },
    /// 列出框架、模型和可选上下文
    List,
    /// 读取后端当前发布的动作清单
    Scene,
    /// 订阅服务状态，每行输出一个 JSON 快照
    Watch {
        /// 每行输出一个 JSON 快照（默认）
        #[arg(long)]
        jsonl: bool,
    },
    /// 按操作 ID 查询结果
    Op { id: String },
    /// 按精确 ID、名称、子串匹配
    #[command(alias = "switch")]
    Use {
        /// fw、model、ctx 或唯一匹配的名称
        first: String,
        /// 指定类型时对应的目标 ID 或名称
        second: Option<String>,
        /// 保存为下次启动选项，保留当前实例
        #[arg(long)]
        next: bool,
    },
    /// 启动已选档位
    On,
    /// 停止受管实例并中断未完成请求
    Off,
    /// 让模型睡眠并释放显存，服务保持存活（Basalt 驱动检查点 / Strata 卸载引擎）
    Sleep,
    /// 唤醒睡眠的模型并恢复显存（Basalt 检查点恢复 / Strata 重新加载）
    Wake,
    /// 结束引擎进程释放显存并保留服务（Basalt /v1/unload，Strata 同 sleep）
    Unload,
    /// 重新加载模型（Basalt /v1/load，Strata 同 wake）
    Load,
    /// 重启受管实例
    Restart,
    /// 恢复最近一次可重建的成功档位
    Restore,
    /// 应用已保存的档位变更
    Apply,
    /// 校验并接受新配置，保留当前实例
    Reload,
    /// 查看或修改远程监听、端口和 API Key
    Set(settings::Options),
    /// 跟踪推理服务日志
    Log,
    /// 创建示例配置和独立的随机 API Key
    Init(Init),
    /// 校验注册表、设置与动作配置
    Validate,
    /// 诊断本机依赖、凭据和可用档位
    Doctor,
    /// 扫描模型候选文件或列出模型
    Model {
        #[command(subcommand)]
        command: ModelCmd,
    },
    /// 构建、校验或回滚桌面素材
    Acts {
        #[command(subcommand)]
        command: assets::Action,
    },
    /// 启动用户控制器和托盘
    Serve {
        /// 只提供总线服务，不创建托盘
        #[arg(long)]
        no_tray: bool,
    },
    #[command(hide = true)]
    Launch,
    #[command(hide = true)]
    LaunchMt,
    #[command(hide = true)]
    WaitReady,
    #[command(hide = true)]
    CleanupRun,
}

#[derive(Subcommand)]
enum ModelCmd {
    /// 输出配置中的模型目录
    List,
    /// 列出目录首层的候选文件，不修改配置
    Scan { directory: PathBuf },
}

fn offline(p: &Paths) -> Result<Value> {
    let c = p.load()?;
    let sel = if p.control().try_exists()? {
        let v: Value = read(&p.control())?;
        serde_json::from_value(v["selected"].clone())?
    } else {
        p.initial()?
    };
    Ok(
        json!({"schema":2,"source":"offline","phase":"unknown","running":null,"selected":c.reg.display(&sel)}),
    )
}

fn doctor(p: &Paths) -> Value {
    let mut checks = vec![];
    for cmd in [
        "systemctl",
        "ss",
        "timeout",
        "ffmpeg",
        "nvidia-smi",
        "kpackagetool6",
        "quickshell",
    ] {
        let installed = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .any(|d| d.join(cmd).is_file());
        checks.push(json!({"tool":cmd,"installed":installed}));
    }
    let mut slots = vec![];
    let mut port = "unknown";
    let mut proxy_port = None;
    let mut linked = None;
    let server = Unit::read(UNIT).ok();
    let proxy = Unit::read(MT).ok();
    let port_owner = |port, unit: &Option<Unit>| {
        owner(port, unit.as_ref().unwrap_or(&Unit::default())).unwrap_or("unknown")
    };
    let cfg = p.load();
    if let Ok(c) = &cfg {
        port = port_owner(c.settings.server.port, &server);
        if c.settings.translation.enabled {
            proxy_port = Some(port_owner(c.settings.translation.port, &proxy));
            if server.is_some() {
                linked = proxy_linked().ok();
            }
        }
        for m in &c.reg.models {
            for ctx in &c.reg.contexts {
                if !m.supports(&ctx.id) {
                    continue;
                }
                let sel = loqpal_core::Selection {
                    model: m.id.clone(),
                    context: ctx.id.clone(),
                };
                let error = Plan::build(p, c, &sel)
                    .and_then(|a| a.verify())
                    .err()
                    .map(|e| e.to_string());
                slots.push(json!({"selection":sel,"error":error}));
            }
        }
    }
    json!({"config":cfg.is_ok(),"runtime":p.runtime().is_ok(),"tools":checks,"slots":slots,"portOwner":port,
        "serverUnit":server,"backend":Unit::read(BACKEND).ok(),"proxy":proxy,
        "proxyPortOwner":proxy_port,"proxyLinked":linked,
        "sceneInstalled":assets::scene(p).is_ok()})
}

fn local(cli: &Cli, p: &Paths) -> Result<Option<Value>> {
    let Some(command) = &cli.command else {
        return Ok(None);
    };
    let value = match command {
        Cmd::Init(options) => initialize(p, options)?,
        Cmd::Status { offline: true } => offline(p)?,
        Cmd::Validate => {
            let c = p.load()?;
            c.reg.check(&p.initial()?)?;
            assets::validate(p)?;
            json!({"ok":true,"catalogVersion":c.version(),"models":c.reg.models.len()})
        }
        Cmd::Doctor => doctor(p),
        Cmd::Model {
            command: ModelCmd::Scan { directory },
        } => {
            let mut candidates = Vec::new();
            for entry in fs::read_dir(directory)? {
                let path = entry?.path();
                if path.is_file()
                    && matches!(
                        path.extension().and_then(|x| x.to_str()),
                        Some("basalt" | "json" | "gguf")
                    )
                {
                    let m = fs::metadata(&path)?;
                    candidates.push(json!({"path":path.canonicalize()?,"bytes":m.len(),"modified":m.modified().ok()}));
                }
            }
            json!(candidates)
        }
        Cmd::Log => {
            return Err(Command::new("journalctl")
                .args(["--user", "-u", UNIT, "-n", "60", "-f"])
                .exec()
                .into())
        }
        Cmd::Acts { command } => assets::execute(p, command)?,
        Cmd::Launch => Plan::active(p)?.launch(p).map(|_| Value::Null)?,
        Cmd::LaunchMt => Plan::active(p)?.launch_mt(p).map(|_| Value::Null)?,
        Cmd::WaitReady => {
            Plan::active(p)?.wait_ready(p)?;
            Value::Null
        }
        Cmd::CleanupRun => {
            cleanup(p)?;
            Value::Null
        }
        _ => return Ok(None),
    };
    Ok(Some(value))
}

async fn remote(cli: &Cli, p: &Paths) -> Result<Value> {
    use bus::call;
    if let Some(Cmd::Serve { no_tray }) = &cli.command {
        bus::serve(p.clone(), *no_tray).await?;
        return Ok(Value::Null);
    }
    if let Some(Cmd::Set(options)) = &cli.command {
        return settings::execute(cli, p, options).await;
    }
    let list = matches!(
        cli.command,
        Some(
            Cmd::List
                | Cmd::Model {
                    command: ModelCmd::List
                }
        )
    );
    let offline_catalog = || -> Result<Value> {
        let mut cat = p.load()?.reg.catalog();
        cat["source"] = json!("offline");
        Ok(cat)
    };
    let conn = match zbus::Connection::session().await {
        Ok(c) => c,
        Err(_) if list => return offline_catalog(),
        Err(_) => bail!("BACKEND_UNAVAILABLE"),
    };
    if list {
        return match call(&conn, "GetCatalog", None).await {
            Ok(v) => Ok(v),
            Err(_) => offline_catalog(),
        };
    }
    match &cli.command {
        Some(Cmd::Watch { .. }) => {
            bus::stream(&conn).await?;
            return Ok(Value::Null);
        }
        Some(Cmd::Scene) => return call(&conn, "GetScene", None).await,
        Some(Cmd::Op { id }) => return call(&conn, "GetOperation", Some(id)).await,
        _ => {}
    }
    let read_only = matches!(cli.command, None | Some(Cmd::Status { .. }));
    let snapshot = match call(&conn, "GetSnapshot", None).await {
        Ok(v) => v,
        Err(_) if !read_only => {
            output("systemctl", &["--user", "start", BACKEND]).context("BACKEND_UNAVAILABLE")?;
            call(&conn, "GetSnapshot", None)
                .await
                .context("BACKEND_UNAVAILABLE")?
        }
        Err(_) => bail!("BACKEND_UNAVAILABLE"),
    };
    dispatch(cli, &conn, snapshot).await
}

async fn dispatch(cli: &Cli, conn: &zbus::Connection, snapshot: Value) -> Result<Value> {
    use bus::call;
    let read_only = matches!(cli.command, None | Some(Cmd::Status { .. }));
    ensure!(snapshot["schema"] == 2, "INCOMPATIBLE_SCHEMA");
    if read_only {
        return Ok(snapshot);
    }
    let mut req = control::Request {
        request_id: cli.request_id.clone().unwrap_or_else(id),
        expected_revision: cli
            .expected_revision
            .or_else(|| snapshot["revision"].as_u64())
            .context("MISSING_REVISION")?,
        command: String::new(),
        kind: String::new(),
        id: String::new(),
        policy: String::new(),
        interrupt: cli.interrupt,
    };
    req.command = match &cli.command {
        Some(Cmd::Use {
            first,
            second,
            next,
        }) => {
            let (kind, target) = if let Some(q) = second {
                (
                    Some(match first.as_str() {
                        "fw" => "framework",
                        "ctx" => "context",
                        x => x,
                    }),
                    q,
                )
            } else {
                (None, first)
            };
            let catalog = call(conn, "GetCatalog", None).await?;
            ensure!(
                catalog["catalogVersion"] == snapshot["catalogVersion"],
                "STALE_REVISION"
            );
            (req.kind, req.id) = resolve(&catalog, kind, target)?;
            req.policy = if *next { "next" } else { "if-running" }.into();
            "use"
        }
        Some(Cmd::On) => "on",
        Some(Cmd::Off) => "off",
        Some(Cmd::Sleep) => "sleep",
        Some(Cmd::Wake) => "wake",
        Some(Cmd::Unload) => "unload",
        Some(Cmd::Load) => "load",
        Some(Cmd::Restart) => "restart",
        Some(Cmd::Apply) => "apply",
        Some(Cmd::Restore) => "restore",
        Some(Cmd::Reload) => "reload",
        _ => bail!("INVALID_COMMAND"),
    }
    .into();
    submit(conn, &req, cli.no_wait).await
}

async fn submit(conn: &zbus::Connection, req: &control::Request, no_wait: bool) -> Result<Value> {
    use bus::call;
    let response = call(conn, "Submit", Some(&serde_json::to_string(req)?))
        .await
        .map_err(|_| anyhow!("RESULT_UNKNOWN requestId={}", req.request_id))?;
    if no_wait || response["status"] != "accepted" {
        return Ok(response);
    }
    let op = response["operationId"]
        .as_str()
        .context("INVALID_OPERATION")?;
    let start = Instant::now();
    loop {
        tokio::time::sleep(Duration::from_millis(350)).await;
        let result = call(conn, "GetOperation", Some(op))
            .await
            .map_err(|_| anyhow!("RESULT_UNKNOWN operationId={op}"))?;
        if result["status"] != "accepted" {
            return Ok(result);
        }
        ensure!(
            start.elapsed() < Duration::from_secs(990),
            "WAIT_TIMEOUT operationId={op}"
        );
    }
}

fn run(cli: &Cli) -> Result<Value> {
    let p = Paths::new()?;
    if let Some(v) = local(cli, &p)? {
        return Ok(v);
    }
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?
        .block_on(remote(cli, &p))
}

/// A remedy for the failure codes an operator is likely to hit, printed next to the
/// code so a refusal says what to do about it.
fn hint(code: &str) -> Option<&'static str> {
    if code.starts_with("ENGINE_REFUSED") {
        return Some("引擎拒绝了控制请求（如恢复时显存不足，或模型经 sleep 让卡、需 loqpal wake 恢复）。loqpal status 查看占用，稍后重试");
    }
    if code.starts_with("ENGINE_UNREACHABLE") {
        return Some("引擎服务不可达。检查 journalctl --user -u loqpal-server.service 与引擎日志，或 loqpal restart 重启实例");
    }
    Some(match code {
        "LAUNCH_FAILED" => "引擎进程在就绪前退出。原因看 journalctl --user -u loqpal-server.service -n 50，以及引擎自己的日志",
        "READY_TIMEOUT" => "引擎在限时内未就绪。看服务日志与引擎日志；GPU 被外部进程占用时先释放，再 loqpal restart 重试",
        "PORT_CONFLICT" => "端口被 loqpal 之外的进程占用。停止那个进程后重试，或用 loqpal set 修改端口",
        "INVALID_STATE" => "服务单元处于未完成或异常的状态，命令被状态机拒绝。systemctl --user list-jobs 查看，卡住的作业用 systemctl --user cancel <JOB> 取消，或 loqpal restore 回滚",
        "RELOAD_REQUIRED" => "registry/settings 配置已变更。先运行 loqpal reload 接受新配置，再重试原命令",
        "OP_IN_PROGRESS" | "BUSY" => "有操作正在进行或服务繁忙。loqpal status 查看；确认可中断时给命令加 --interrupt",
        "INPUT_CHANGED" => "启动输入与已接受的记录不一致。运行 loqpal restart 重新接受当前状态",
        "RESTORE_INPUT_CHANGED" => "上次成功启动以来输入已变化，无法原样回滚。用 loqpal on 启动当前状态",
        "NOT_RUNNING" => "服务未运行。用 loqpal on 启动",
        "NO_RESTORE_PLAN" => "没有可回滚的成功记录。用 loqpal on 启动当前状态",
        "ACTIVITY_UNKNOWN" => "活动状态未知（指标缺失或陈旧）。loqpal status 查看；确认可中断时给命令加 --interrupt",
        "ENGINE_TIMEOUT" => "引擎恢复超时（重新加载未在限时内完成）。loqpal status 查看；GPU 被外部占用时先释放再重试",
        "ENGINE_UNSUPPORTED" => "引擎或驱动不支持该操作（Basalt 睡眠需要 Linux 与支持检查点的 CUDA 驱动）。改用 loqpal unload/load，或 loqpal off 停止服务",
        "MODEL_ASLEEP" => "模型正在睡眠。先用 loqpal wake 唤醒（推理与翻译代理都需要清醒的模型），或用 loqpal off 停止服务",
        _ => return None,
    })
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        // clap normally echoes unexpected arguments. Do not repeat a pasted key.
        Err(e)
            if e.use_stderr()
                && std::env::args_os().any(|arg| arg == "api-key" || arg == "apikey") =>
        {
            let hint = "请运行 loqpal set api-key，通过隐藏提示或标准输入设置密钥。";
            if std::env::args_os().any(|arg| arg == "--json") {
                println!(
                    "{}",
                    json!({"ok":false,"code":"INVALID_ARGUMENTS","message":hint})
                );
            } else {
                eprintln!("{hint}");
            }
            return ExitCode::from(2);
        }
        Err(e) if e.use_stderr() && std::env::args_os().any(|arg| arg == "--json") => {
            println!(
                "{}",
                json!({"ok":false,"code":"INVALID_ARGUMENTS","message":e.to_string()})
            );
            return ExitCode::from(2);
        }
        Err(e) => e.exit(),
    };
    let result = run(&cli);
    let value = match result {
        Ok(v) => {
            // Controller-side refusals arrive as ok=false values over D-Bus; give them
            // the same remedy hints a local failure gets.
            if v["ok"] == false {
                let code = v["code"].as_str().unwrap_or_default();
                match hint(code) {
                    Some(h) if v["message"].is_null() => {
                        let mut v = v;
                        v["message"] = json!(h);
                        v
                    }
                    _ => v,
                }
            } else {
                v
            }
        }
        Err(e) => {
            let code = e.to_string();
            match hint(&code) {
                Some(h) => json!({"ok":false,"code":code,"message":h}),
                None => json!({"ok":false,"code":code}),
            }
        }
    };
    let failed = value["ok"] == false;
    if cli.json {
        println!("{value}");
    } else if failed {
        eprintln!("{value:#}");
    } else if matches!(cli.command, Some(Cmd::Set(_))) {
        settings::print(&value);
    } else if !value.is_null() {
        if value.get("phase").is_some() {
            println!(
                "服务 {}  ·  档位 {} / {} / {}",
                value["phase"],
                value["selected"]["framework"],
                value["selected"]["model"],
                value["selected"]["context"]
            );
            println!(
                "实际 {}\n指标 {}\n诊断 {}",
                value["running"], value["metrics"], value["degraded"]
            );
        } else {
            println!("{value:#}");
        }
    }
    if !failed {
        return ExitCode::SUCCESS;
    }
    let code = value["code"].as_str().unwrap_or_default();
    ExitCode::from(if matches!(cli.command, Some(Cmd::Launch)) {
        78
    } else if code.starts_with("RESULT_UNKNOWN") || code.starts_with("WAIT_TIMEOUT") {
        6
    } else if code.contains("BACKEND_UNAVAILABLE") {
        4
    } else if matches!(
        code,
        "OP_IN_PROGRESS"
            | "BUSY"
            | "INVALID_STATE"
            | "PORT_CONFLICT"
            | "ACTIVITY_UNKNOWN"
            | "STALE_REVISION"
    ) {
        3
    } else if code.starts_with("INVALID")
        || code.starts_with("AMBIGUOUS")
        || matches!(code, "INCOMPATIBLE_CONTEXT" | "NOT_FOUND")
    {
        2
    } else {
        5
    })
}
