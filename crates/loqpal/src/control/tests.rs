use super::*;

fn controller(root: &std::path::Path) -> Result<Controller<Simulation>> {
    let mut cfg = Config {
        reg: serde_json::from_str(include_str!("../../../../defaults/registry.dual.json"))?,
        settings: toml::from_str(include_str!("../../../../defaults/settings.toml"))?,
    };
    let p = Paths::fixture(root);
    // Local binding lets these tests cover both keyed and anonymous requests.
    cfg.settings.server.host = "127.0.0.1".into();
    cfg.settings.server.allow_lan = false;
    cfg.settings.translation.host = "127.0.0.1".into();
    fs::set_permissions(root, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    for framework in &mut cfg.reg.frameworks {
        framework.cwd = "~/.local".into();
        framework.executable = "/bin/true".into();
    }
    fs::create_dir_all(root.join(".local"))?;
    for model in &mut cfg.reg.models {
        if model.config.is_some() {
            model.config = Some("~/strata.json".into());
        } else {
            model.pack = Some("~/model.basalt".into());
        }
    }
    fs::write(root.join("model.basalt"), "fixture")?;
    save(
        &root.join("strata.json"),
        &json!({"model_name":"simulated","args":[]}),
    )?;
    atomic(&p.cfg.join("apikey"), b"fixture-only")?;
    save(&p.cfg.join("registry.json"), &cfg.reg)?;
    atomic(
        &p.cfg.join("settings.toml"),
        toml::to_string(&cfg.settings)?.as_bytes(),
    )?;
    let state = State {
        selected: Selection {
            model: "qwen4-35b-basalt".into(),
            context: "1M".into(),
        },
        revision: 1,
        version: cfg.version(),
        accepted: cfg.clone(),
        entries: vec![],
        last_good: None,
    };
    let (snapshot, _) = watch::channel(String::new());
    Ok(Controller {
        manager: Simulation::default(),

        p,
        cfg,
        state,
        snapshot,
        epoch: id(),
        seq: 0,
        view: Arc::new(RwLock::new(View {
            catalog: Value::Null,
            scene: Value::Null,
            results: vec![],
        })),
        last_identity: String::new(),
        gpu_at: Instant::now(),
        gpus: Value::Null,
        hold: None,
    })
}

#[test]
fn persist_once_and_reject_stale() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut ctl = controller(tmp.path())?;
    let observed = Observed {
        phase: "stopped".into(),
        owner: "none".into(),
        unit: Unit {
            active_state: "inactive".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let mut req = Request {
        request_id: "a".into(),
        expected_revision: 1,
        command: "use".into(),
        kind: "framework".into(),
        id: "strata".into(),
        policy: String::new(),
        interrupt: false,
    };
    let reply = ctl.submit(req.clone(), &observed)?;
    assert_eq!(reply["status"], "deferred");
    assert_eq!(ctl.submit(req.clone(), &observed)?, reply);
    req.id = "basalt".into();
    assert_eq!(
        ctl.submit(req.clone(), &observed).unwrap_err().to_string(),
        "ID_REUSED"
    );
    req.request_id = "b".into();
    assert_eq!(
        ctl.submit(req.clone(), &observed).unwrap_err().to_string(),
        "STALE_REVISION"
    );
    req.expected_revision = 2;
    req.kind = "context".into();
    req.id = "128K".into();
    assert!(ctl.submit(req.clone(), &observed).is_err());
    let disk: State = read(&ctl.p.control())?;
    assert_eq!(disk.revision, 2);
    assert_eq!(disk.selected.context, "512K");
    Ok(())
}

use crate::{bus, Cli};
use clap::Parser;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex,
};

#[derive(Default)]
struct Simulation {
    run: String,
    active_port: std::cell::Cell<u16>,
    busy: Arc<AtomicBool>,
    asleep: Arc<AtomicBool>,
    jobs: Arc<Mutex<Vec<String>>>,
}

impl Supervisor for Simulation {
    fn unit(&self) -> Result<Unit> {
        Ok(if self.run.is_empty() {
            Unit {
                active_state: "inactive".into(),
                ..Default::default()
            }
        } else {
            Unit {
                active_state: "active".into(),
                invocation: self.run.clone(),
                control_group: "/simulation".into(),
                main_pid: 1,
                ..Default::default()
            }
        })
    }
    fn port_free(&self, port: u16) -> Result<bool> {
        Ok(self.run.is_empty() || port != self.active_port.get())
    }
    fn group_empty(&self, _: &str) -> bool {
        self.run.is_empty()
    }
    fn job(&mut self, action: &str) -> Result<()> {
        self.jobs.lock().unwrap().push(action.into());
        match action {
            "start" => {
                assert!(self.run.is_empty());
                self.run = id();
                // A freshly started engine is never asleep.
                self.asleep.store(false, Ordering::SeqCst);
            }
            "stop" => self.run.clear(),
            _ => panic!("unexpected job"),
        }
        Ok(())
    }
    fn gpu(&self) -> Value {
        Value::Null
    }
    fn engine_action(&self, _plan: &Plan, _run: &str, verb: &str) -> Result<&'static str> {
        match verb {
            "sleep" | "unload" => {
                assert!(!self.asleep.load(Ordering::SeqCst), "release from released");
                self.asleep.store(true, Ordering::SeqCst);
                Ok("applied")
            }
            "wake" | "load" => {
                assert!(self.asleep.load(Ordering::SeqCst), "restore from awake");
                self.asleep.store(false, Ordering::SeqCst);
                Ok("applied")
            }
            _ => panic!("unexpected verb {verb}"),
        }
    }
    fn observe(&self, p: &Paths, cfg: &Config, state: &State) -> Observed {
        let mut o = Observed {
            unit: self.unit().unwrap(),
            port: cfg.settings.server.port,
            phase: "stopped".into(),
            owner: "none".into(),
            ..Default::default()
        };
        if !self.run.is_empty() {
            let plan = Plan::active(p).unwrap();
            plan.verify().unwrap();
            o.port = plan.port();
            self.active_port.set(o.port);
            o.owner = "managed".into();
            o.pending = Plan::build(p, cfg, &state.selected).unwrap().token() != plan.token();
            o.sampled = Some(wall_ms());
            o.sampled_uptime = Some(uptime_ms().unwrap());
            if self.asleep.load(Ordering::SeqCst) {
                o.phase = "asleep".into();
                let mut running = cfg.reg.display(&plan.selected);
                running["sleepKind"] = json!("checkpoint");
                o.running = running;
                o.metrics = Metrics {
                    running_requests: Some(0),
                    queued_requests: Some(0),
                    ..Default::default()
                };
            } else {
                o.phase = "ready".into();
                o.running = cfg.reg.display(&plan.selected);
                o.metrics.running_requests = Some(u64::from(self.busy.load(Ordering::SeqCst)));
                o.metrics.queued_requests = Some(0);
            }
        }
        o
    }
}

async fn command(client: &zbus::Connection, args: &str) -> Result<Value> {
    let cli = Cli::try_parse_from(std::iter::once("loqpal").chain(args.split_whitespace()))?;
    let snap = bus::call(client, "GetSnapshot", None).await?;
    crate::dispatch(&cli, client, snap).await
}

async fn set_command(client: &zbus::Connection, p: &Paths, args: &str) -> Result<Value> {
    let cli = Cli::try_parse_from(["loqpal", "set"].into_iter().chain(args.split_whitespace()))?;
    let Some(crate::Cmd::Set(options)) = &cli.command else {
        unreachable!()
    };
    let snap = bus::call(client, "GetSnapshot", None).await?;
    crate::settings::configure(&cli, p, options, Some((client, snap))).await
}

#[tokio::test]
async fn network_changes_reload_then_apply_once() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(15), async {
        let tmp = tempfile::tempdir()?;
        let mut ctl = controller(tmp.path())?;
        let p = ctl.p.clone();
        let jobs = ctl.manager.jobs.clone();
        let busy = ctl.manager.busy.clone();
        let view = ctl.view.clone();
        let mut snapshots = ctl.snapshot.subscribe();
        let (tx, rx) = mpsc::sync_channel(8);
        let worker = std::thread::spawn(move || ctl.run(rx));
        snapshots.changed().await?;
        let (server, client) = bus::channel_pair(view, snapshots, tx).await?;
        assert_eq!(
            set_command(&client, &p, "port 18571 --apply").await?["status"],
            "next_start"
        );
        assert!(jobs.lock().unwrap().is_empty());
        assert_eq!(command(&client, "on").await?["status"], "applied");
        let old = Plan::active(&p)?;
        assert_eq!(old.port(), 18571);
        assert_eq!(
            set_command(&client, &p, "remote on").await?["status"],
            "saved"
        );
        assert_eq!(
            set_command(&client, &p, "port 18572").await?["status"],
            "saved"
        );
        assert_eq!(Plan::active(&p)?.token(), old.token());
        busy.store(true, Ordering::SeqCst);
        assert_eq!(set_command(&client, &p, "--apply").await?["code"], "BUSY");
        assert_eq!(*jobs.lock().unwrap(), ["start"]);
        busy.store(false, Ordering::SeqCst);
        assert_eq!(
            set_command(&client, &p, "--apply").await?["status"],
            "applied"
        );
        let plan = Plan::active(&p)?;
        assert_eq!(plan.port(), 18572);
        assert_eq!(plan.settings.server.host, "0.0.0.0");
        assert_eq!(plan.selected, old.selected);
        assert_eq!(
            set_command(&client, &p, "port 18572 --apply").await?["status"],
            "unchanged"
        );
        assert_eq!(*jobs.lock().unwrap(), ["start", "stop", "start"]);
        command(&client, "use fw strata --next").await?;
        let error = set_command(&client, &p, "remote off --apply")
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "PENDING_SELECTION");
        assert_eq!(p.settings()?.server.host, "0.0.0.0");
        drop((client, server));
        tokio::task::spawn_blocking(move || worker.join().unwrap()).await??;
        Ok::<_, anyhow::Error>(())
    })
    .await?
}

#[tokio::test]
async fn cli_and_widget_share_one_controller() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(15), async {
        let tmp = tempfile::tempdir()?;
        let mut ctl = controller(tmp.path())?;
        let jobs = ctl.manager.jobs.clone();
        let busy = ctl.manager.busy.clone();
        let view = ctl.view.clone();
        let mut snapshots = ctl.snapshot.subscribe();
        let (tx, rx) = mpsc::sync_channel(8);
        let worker = std::thread::spawn(move || ctl.run(rx));
        snapshots.changed().await?;
        let (server, client) = bus::channel_pair(view, snapshots, tx).await?;
        let xml: String = client
            .call_method(
                Some(bus::NAME),
                bus::PATH,
                Some("org.freedesktop.DBus.Introspectable"),
                "Introspect",
                &(),
            )
            .await?
            .body()
            .deserialize()?;
        for name in [
            "GetSnapshot",
            "GetCatalog",
            "GetScene",
            "Submit",
            "GetOperation",
            "Changed",
        ] {
            assert!(xml.contains(&format!("name=\"{name}\"")), "{xml}");
        }
        let catalog = bus::call(&client, "GetCatalog", None).await?;
        assert!(!catalog.to_string().contains("executable"));
        assert_eq!(command(&client, "on").await?["status"], "applied");
        assert_eq!(
            command(&client, "status").await?["running"]["context"],
            "1M"
        );
        busy.store(true, Ordering::SeqCst);
        assert_eq!(command(&client, "use fw strata").await?["code"], "BUSY");
        busy.store(false, Ordering::SeqCst);
        let revision = command(&client, "status").await?["revision"].clone();
        let widget = json!({"command":"use","kind":"framework","id":"strata",
            "requestId":"widget-1","expectedRevision":revision,"policy":"if-running"})
        .to_string();
        let accepted = bus::call(&client, "Submit", Some(&widget)).await?;
        assert_eq!(accepted["status"], "accepted");
        let op = accepted["operationId"].as_str().unwrap();
        loop {
            let status = bus::call(&client, "GetOperation", Some(op)).await?;
            if status["status"] != "accepted" {
                assert_eq!(status["status"], "applied");
                assert_eq!(bus::call(&client, "Submit", Some(&widget)).await?, status);
                break;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        assert_eq!(
            command(&client, "status").await?["running"]["context"],
            "512K"
        );
        assert_eq!(command(&client, "use ctx 256K").await?["status"], "applied");
        assert_eq!(
            command(&client, "status").await?["running"]["context"],
            "256K"
        );
        assert_eq!(
            command(&client, "use ctx 128K").await?["code"],
            "INCOMPATIBLE_CONTEXT"
        );
        assert_eq!(
            command(&client, "use ctx 512K --next").await?["status"],
            "deferred"
        );
        assert_eq!(
            command(&client, "status").await?["running"]["context"],
            "256K"
        );
        assert_eq!(command(&client, "off").await?["status"], "applied");
        assert_eq!(command(&client, "status").await?["phase"], "stopped");
        assert_eq!(
            *jobs.lock().unwrap(),
            ["start", "stop", "start", "stop", "start", "stop"]
        );
        assert!(
            !fs::read_to_string(tmp.path().join("state/control.json"))?.contains("fixture-only")
        );
        drop((client, server));
        tokio::task::spawn_blocking(move || worker.join().unwrap()).await??;
        Ok::<_, anyhow::Error>(())
    })
    .await?
}

impl Controller<Simulation> {
    fn observed(&self) -> Observed {
        self.manager.observe(&self.p, &self.cfg, &self.state)
    }

    fn request(&self, cmd: &str) -> Request {
        Request {
            request_id: id(),
            expected_revision: self.state.revision,
            command: cmd.into(),
            kind: if cmd == "use" { "framework" } else { "" }.into(),
            id: if cmd == "use" { "strata" } else { "" }.into(),
            policy: String::new(),
            interrupt: false,
        }
    }

    fn start_basalt(&mut self) -> Result<()> {
        self.submit(self.request("on"), &self.observed())?;
        self.advance(&self.observed(), false)?;
        self.advance(&self.observed(), false)?;
        assert_eq!(self.state.last_good.as_ref().unwrap().framework, "basalt");
        Ok(())
    }
}

#[test]
fn restoring_lan_restarts_once_and_keeps_selection() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut ctl = controller(tmp.path())?;
    ctl.start_basalt()?;
    let before = Plan::active(&ctl.p)?;
    let mut settings = ctl.cfg.settings.clone();
    settings.server.host = "0.0.0.0".into();
    settings.server.allow_lan = true;
    settings.translation.host = "0.0.0.0".into();
    atomic(
        &ctl.p.cfg.join("settings.toml"),
        toml::to_string(&settings)?.as_bytes(),
    )?;
    ctl.submit(ctl.request("reload"), &ctl.observed())?;
    assert!(ctl.observed().pending);
    assert_eq!(Plan::active(&ctl.p)?.token(), before.token());
    ctl.manager.busy.store(true, Ordering::SeqCst);
    assert_eq!(
        ctl.submit(ctl.request("apply"), &ctl.observed())
            .unwrap_err()
            .to_string(),
        "BUSY"
    );
    ctl.manager.busy.store(false, Ordering::SeqCst);
    ctl.submit(ctl.request("apply"), &ctl.observed())?;
    for _ in 0..4 {
        ctl.advance(&ctl.observed(), false)?;
    }
    let after = Plan::active(&ctl.p)?;
    assert_eq!(after.selected, before.selected);
    assert_eq!(after.credential, before.credential);
    assert_eq!(after.settings.server.host, "0.0.0.0");
    assert!(!ctl.observed().pending);
    assert_eq!(
        ctl.submit(ctl.request("apply"), &ctl.observed())?["status"],
        "unchanged"
    );
    assert_eq!(
        *ctl.manager.jobs.lock().unwrap(),
        ["start", "stop", "start"]
    );
    Ok(())
}

#[test]
fn key_rotation_does_not_change_model_or_restart_engine() -> Result<()> {
    for key in ["key", "none", "changeme", ""] {
        let tmp = tempfile::tempdir()?;
        let mut ctl = controller(tmp.path())?;
        let file = ctl.p.cfg.join("apikey");
        atomic(&file, key.as_bytes())?;
        ctl.start_basalt()?;
        let plan = Plan::active(&ctl.p)?;
        let mut health = json!({"service":"basalt","loaded":true,"status":"ok",
            "loading":false,"model":plan.alias,"max_context":plan.tokens,"api_key":!key.is_empty()});
        let HealthReport::Ready(running) = plan.report(&health)? else {
            panic!("unexpected model mismatch");
        };
        assert_eq!(running["apiKeyRequired"], !key.is_empty());
        atomic(&file, if key.is_empty() { b"replacement" } else { b"" })?;
        plan.verify()?;
        assert!(plan.report(&health).is_err());
        health["api_key"] = json!(key.is_empty());
        assert!(plan.report(&health).is_ok());
        let updated = Plan::build(&ctl.p, &ctl.cfg, &ctl.state.selected)?;
        assert_eq!(updated.token(), plan.token());
        assert_eq!(*ctl.manager.jobs.lock().unwrap(), ["start"]);
    }
    Ok(())
}

#[test]
fn an_unhealthy_current_engine_invalidates_an_earlier_switch() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut ctl = controller(tmp.path())?;
    ctl.start_basalt()?;
    let mut observed = ctl.observed();
    ctl.publish(&observed)?;
    let switch = ctl.request("use");
    // A new metrics sample is not a new control state.
    observed.metrics.decode_tok_s = Some(12.5);
    ctl.publish(&observed)?;
    assert_eq!(ctl.state.revision, switch.expected_revision);

    // This is what a loading response from the already-ready instance means.
    observed.phase = "unhealthy".into();
    observed.running = Value::Null;
    observed.metrics = Metrics::default();
    ctl.publish(&observed)?;
    assert_eq!(
        ctl.submit(switch, &observed).unwrap_err().to_string(),
        "STALE_REVISION"
    );
    assert!(ctl.state.active().is_none());
    assert_eq!(ctl.state.selected.context, "1M");
    assert_eq!(*ctl.manager.jobs.lock().unwrap(), ["start"]);
    Ok(())
}

#[test]
fn recovery_does_not_start_a_new_service_after_a_stop() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut ctl = controller(tmp.path())?;
    ctl.start_basalt()?;
    let req = ctl.request("use");
    ctl.submit(req.clone(), &ctl.observed())?;
    let old = ctl.observed();
    ctl.advance(&old, false)?;
    ctl.state = read(&ctl.p.control())?;
    ctl.advance(&old, true)?;
    assert_eq!(ctl.state.active().unwrap().stage, "stopping");
    ctl.advance(&ctl.observed(), true)?;
    assert_eq!(ctl.submit(req, &ctl.observed())?["status"], "interrupted");
    assert_eq!(ctl.state.selected.context, "512K");
    assert_eq!(ctl.state.last_good.as_ref().unwrap().selected.context, "1M");
    assert_eq!(*ctl.manager.jobs.lock().unwrap(), ["start", "stop"]);
    Ok(())
}

#[test]
fn recovery_reconciles_a_completed_start_and_detects_reboot() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut ctl = controller(tmp.path())?;
    let req = ctl.request("on");
    ctl.submit(req.clone(), &ctl.observed())?;
    ctl.advance(&ctl.observed(), false)?;
    ctl.state = read(&ctl.p.control())?;
    ctl.advance(&ctl.observed(), true)?;
    assert_eq!(ctl.submit(req, &ctl.observed())?["status"], "applied");
    let second = ctl.request("use");
    ctl.submit(second.clone(), &ctl.observed())?;
    ctl.state.entries.last_mut().unwrap().boot_id = "previous-boot".into();
    ctl.advance(&ctl.observed(), true)?;
    assert_eq!(
        ctl.submit(second, &ctl.observed())?["code"],
        "SYSTEM_REBOOTED"
    );
    assert_eq!(*ctl.manager.jobs.lock().unwrap(), ["start"]);
    Ok(())
}

#[test]
fn off_cancels_switch_and_preserves_last_good() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut ctl = controller(tmp.path())?;
    ctl.start_basalt()?;
    let req = ctl.request("use");
    ctl.submit(req.clone(), &ctl.observed())?;
    assert_eq!(
        ctl.submit(ctl.request("on"), &ctl.observed())
            .unwrap_err()
            .to_string(),
        "OP_IN_PROGRESS"
    );
    ctl.submit(ctl.request("off"), &ctl.observed())?;
    ctl.advance(&ctl.observed(), false)?;
    ctl.advance(&ctl.observed(), false)?;
    assert_eq!(ctl.submit(req, &ctl.observed())?["status"], "cancelled");
    assert_eq!(*ctl.manager.jobs.lock().unwrap(), ["start", "stop"]);
    ctl.submit(ctl.request("restore"), &ctl.observed())?;
    ctl.advance(&ctl.observed(), false)?;
    ctl.advance(&ctl.observed(), false)?;
    assert_eq!(ctl.state.selected.context, "1M");
    Ok(())
}

#[test]
fn sleep_and_wake_release_and_restore_the_vram() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut ctl = controller(tmp.path())?;
    ctl.start_basalt()?;
    let asleep = ctl.manager.asleep.clone();
    assert!(!asleep.load(Ordering::SeqCst));

    // Releasing a ready model applies and flips the observed phase; the engine is idle.
    let reply = ctl.submit(ctl.request("sleep"), &ctl.observed())?;
    assert_eq!(reply["status"], "applied");
    assert!(asleep.load(Ordering::SeqCst));
    let observed = ctl.observed();
    assert_eq!(observed.phase, "asleep");
    assert_eq!(observed.running["sleepKind"], "checkpoint");
    assert_eq!(observed.metrics.busy(), Some(false));

    // Releasing an already released instance is a no-op, for both vocabularies.
    assert_eq!(
        ctl.submit(ctl.request("sleep"), &ctl.observed())?["status"],
        "unchanged"
    );
    assert_eq!(
        ctl.submit(ctl.request("unload"), &ctl.observed())?["status"],
        "unchanged"
    );

    // Restoring works from asleep; waking an awake instance is a no-op.
    assert_eq!(
        ctl.submit(ctl.request("wake"), &ctl.observed())?["status"],
        "applied"
    );
    assert!(!asleep.load(Ordering::SeqCst));
    assert_eq!(ctl.observed().phase, "ready");
    assert_eq!(
        ctl.submit(ctl.request("wake"), &ctl.observed())?["status"],
        "unchanged"
    );

    // `on` on a sleeping instance wakes it instead of restarting the unit.
    ctl.submit(ctl.request("sleep"), &ctl.observed())?;
    assert_eq!(
        ctl.submit(ctl.request("on"), &ctl.observed())?["status"],
        "applied"
    );
    assert!(!asleep.load(Ordering::SeqCst));
    assert_eq!(*ctl.manager.jobs.lock().unwrap(), ["start"]);

    // A busy engine refuses release unless interrupted.
    ctl.manager.busy.store(true, Ordering::SeqCst);
    assert_eq!(
        ctl.submit(ctl.request("sleep"), &ctl.observed())
            .unwrap_err()
            .to_string(),
        "BUSY"
    );
    ctl.manager.busy.store(false, Ordering::SeqCst);
    assert_eq!(
        ctl.submit(ctl.request("sleep"), &ctl.observed())?["status"],
        "applied"
    );

    // A sleeping instance accepts lifecycle operations like a ready one: restart
    // stops the unit and starts the plan afresh, waking the engine.
    let restart = ctl.request("restart");
    assert_eq!(
        ctl.submit(restart.clone(), &ctl.observed())?["status"],
        "accepted"
    );
    for _ in 0..4 {
        ctl.advance(&ctl.observed(), false)?;
    }
    assert!(!asleep.load(Ordering::SeqCst));
    assert_eq!(ctl.observed().phase, "ready");

    // A stopped instance refuses both directions.
    ctl.submit(ctl.request("off"), &ctl.observed())?;
    ctl.advance(&ctl.observed(), false)?;
    ctl.advance(&ctl.observed(), false)?;
    assert_eq!(ctl.observed().phase, "stopped");
    assert_eq!(
        ctl.submit(ctl.request("wake"), &ctl.observed())
            .unwrap_err()
            .to_string(),
        "INVALID_STATE"
    );
    assert_eq!(
        ctl.submit(ctl.request("sleep"), &ctl.observed())
            .unwrap_err()
            .to_string(),
        "INVALID_STATE"
    );
    assert_eq!(
        *ctl.manager.jobs.lock().unwrap(),
        ["start", "stop", "start", "stop"]
    );
    Ok(())
}

#[test]
fn preflight_never_stops_on_missing_input_or_unknown_activity() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut ctl = controller(tmp.path())?;
    ctl.start_basalt()?;
    let req = ctl.request("use");
    for stale in [false, true] {
        let mut o = ctl.observed();
        if stale {
            o.sampled_uptime = None;
        } else {
            o.metrics.running_requests = None;
        }
        assert_eq!(
            ctl.submit(req.clone(), &o).unwrap_err().to_string(),
            "ACTIVITY_UNKNOWN"
        );
    }
    fs::remove_file(tmp.path().join("strata.json"))?;
    assert_eq!(
        ctl.submit(req, &ctl.observed()).unwrap_err().to_string(),
        "PREFLIGHT_FAILED"
    );
    assert_eq!(ctl.state.selected.context, "1M");
    let mut conflict = ctl.observed();
    conflict.owner = "external".into();
    conflict.phase = "conflict".into();
    assert_eq!(
        ctl.submit(ctl.request("restart"), &conflict)
            .unwrap_err()
            .to_string(),
        "PORT_CONFLICT"
    );
    assert_eq!(*ctl.manager.jobs.lock().unwrap(), ["start"]);
    Ok(())
}

#[test]
fn observed_model_is_never_filled_from_the_selection_on_mismatch() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let ctl = controller(tmp.path())?;
    let mut plan = Plan::build(&ctl.p, &ctl.cfg, &ctl.state.selected)?;
    let h = json!({"service":"basalt","loaded":true,"status":"ok","api_key":true,
        "loading":false,"model":"unplanned","max_context":777});
    let HealthReport::Mismatch(actual) = plan.report(&h)? else {
        panic!("unplanned model")
    };
    assert_eq!(actual["alias"], "unplanned");
    assert_eq!(actual["maxContext"], 777);
    assert!(actual["model"].is_null() && actual["context"].is_null());
    let token = plan.token();
    plan.settings.assets.source = "~/other".into();
    assert_eq!(plan.token(), token);
    plan.settings.server.port += 1;
    assert_ne!(plan.token(), token);
    Ok(())
}

#[test]
fn a_rebuilt_engine_binary_does_not_block_verify() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut ctl = controller(tmp.path())?;
    let program = tmp.path().join("engine");
    fs::write(&program, b"first build")?;
    fs::set_permissions(
        &program,
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )?;
    for f in &mut ctl.cfg.reg.frameworks {
        if f.id == "basalt" {
            f.executable = program.display().to_string();
        }
    }
    let plan = Plan::build(&ctl.p, &ctl.cfg, &ctl.state.selected)?;
    plan.verify()?;
    // A rebuild replaces the binary: different bytes, size and mtime.
    fs::write(&program, b"a different, longer build")?;
    plan.verify()?;
    let rebuilt = Plan::build(&ctl.p, &ctl.cfg, &ctl.state.selected)?;
    assert_ne!(rebuilt.token(), plan.token());
    // The sanity checks stay: a missing program still fails verification.
    fs::remove_file(&program)?;
    assert!(plan.verify().is_err());
    Ok(())
}

#[test]
fn control_ops_publish_in_flight_phases() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut ctl = controller(tmp.path())?;
    ctl.start_basalt()?;
    let rx = ctl.snapshot.subscribe();
    let phase = |rx: &watch::Receiver<String>| -> String {
        serde_json::from_str::<Value>(rx.borrow().as_str()).unwrap()["phase"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    ctl.submit(ctl.request("sleep"), &ctl.observed())?;
    assert_eq!(phase(&rx), "sleeping");
    ctl.submit(ctl.request("wake"), &ctl.observed())?;
    assert_eq!(phase(&rx), "waking");
    // The hold keeps a tearing-down engine reporting its in-flight phase.
    ctl.hold = Some((
        "hibernating".into(),
        Instant::now() + Duration::from_secs(5),
    ));
    let ready = Observed {
        phase: "ready".into(),
        ..Default::default()
    };
    assert_eq!(ctl.settled(&ready).phase, "hibernating");
    let asleep = Observed {
        phase: "asleep".into(),
        ..Default::default()
    };
    assert_eq!(ctl.settled(&asleep).phase, "asleep");
    Ok(())
}
