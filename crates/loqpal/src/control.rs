//! Single writer. All slow OS calls are confined to this worker, never the bus executor.
use crate::{assets, runtime::*, storage::*};
use anyhow::{bail, ensure, Context, Result};
use loqpal_core::{
    control_reply, control_target,
    lifecycle::{transition, Observation, Transition},
    valid_id, Metrics, Selection,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs,
    sync::{mpsc, Arc, RwLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{oneshot, watch};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Request {
    pub request_id: String,
    pub expected_revision: u64,
    pub command: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub policy: String,
    #[serde(default)]
    pub interrupt: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    request: Request,
    result: Value,
    target: Option<Plan>,
    stage: String,
    old_run: String,
    old_group: String,
    #[serde(default)]
    old_port: u16,
    #[serde(default)]
    boot_id: String,
    deadline: u64,
}

#[derive(Clone, Serialize, Deserialize)]
struct State {
    revision: u64,
    version: String,
    accepted: Config,
    selected: Selection,
    last_good: Option<Plan>,
    entries: Vec<Entry>,
}

impl State {
    fn active(&self) -> Option<&Entry> {
        self.entries.last().filter(|e| !e.stage.is_empty())
    }
    fn finish(&mut self, status: &str, code: &str) {
        let Some(e) = self.entries.last_mut() else {
            return;
        };
        let good = matches!(status, "applied" | "deferred" | "unchanged");
        if status == "applied" && e.target.is_some() {
            self.last_good = e.target.take();
        }
        e.target = None;
        e.stage.clear();
        e.result["ok"] = json!(good);
        e.result["code"] = json!(code);
        e.result["status"] = json!(status);
        e.result["applied"] = json!(status == "applied");
        e.result["canRestore"] = json!(self.last_good.is_some());
        e.result["stage"] = Value::Null;
        if self.entries.len() > 64 {
            self.entries.remove(0);
        }
    }
}

// CLOCK_BOOTTIME includes suspend time, survives a controller restart and ignores wall clock steps.
fn uptime_ms() -> Result<u64> {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: ts is writable for the duration of the call.
    ensure!(
        unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut ts) } == 0,
        "CLOCK_UNAVAILABLE"
    );
    Ok(ts.tv_sec as u64 * 1000 + ts.tv_nsec as u64 / 1_000_000)
}

fn boot_id() -> Result<String> {
    let id = fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    ensure!(!id.trim().is_empty(), "BOOT_ID_UNAVAILABLE");
    Ok(id.trim().to_owned())
}

fn wall_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub struct View {
    pub catalog: Value,
    pub scene: Value,
    pub results: Vec<Value>,
}
pub type Shared = Arc<RwLock<View>>;
pub type Sender = mpsc::SyncSender<(Request, oneshot::Sender<Value>)>;

fn error(code: &str) -> Value {
    json!({"ok":false,"status":"failed","code":code})
}

#[derive(Default, Clone)]
struct Observed {
    unit: Unit,
    phase: String,
    owner: String,
    running: Value,
    metrics: Metrics,
    port: u16,
    degraded: Vec<String>,
    sampled: Option<u64>,
    sampled_uptime: Option<u64>,
    pending: bool,
}

impl Observed {
    fn fresh(&self, stale_ms: u64) -> bool {
        self.sampled_uptime
            .and_then(|sample| uptime_ms().ok()?.checked_sub(sample))
            .is_some_and(|age| age < stale_ms)
    }
}

fn observe(p: &Paths, c: &Config, s: &State) -> Observed {
    let mut o = Observed {
        phase: "unknown".into(),
        owner: "unknown".into(),
        port: c.settings.server.port,
        ..Default::default()
    };
    let Ok(unit) = Unit::read(UNIT) else {
        o.degraded.push("SYSTEMD_UNAVAILABLE".into());
        return o;
    };
    o.unit = unit;
    let u = &o.unit;
    let plan = if !u.stopped() {
        Plan::active(p).ok()
    } else {
        None
    };
    if let Some(a) = &plan {
        o.port = a.port();
        o.pending = Plan::build(p, c, &s.selected)
            .map(|b| a.token() != b.token())
            .unwrap_or(true);
    }
    o.owner = owner(o.port, u).unwrap_or("unknown").into();
    if u.active_state == "deactivating" {
        o.phase = "stopping".into()
    } else if o.owner == "external" {
        o.phase = "conflict".into()
    } else if o.owner == "unknown" {
        o.degraded.push("OWNER_UNKNOWN".into())
    } else if u.active_state == "failed" {
        o.phase = "failed".into()
    } else if u.stopped() {
        o.phase = "stopped".into()
    } else if u.active_state == "activating" {
        o.phase = "starting".into()
    } else if let Some(a) = plan {
        if !a.ready(p, &u.invocation) {
            o.phase = "unhealthy".into();
            o.degraded.push("NO_READY_RECORD".into());
        } else {
            match a.inspect(&u.invocation) {
                Ok(HealthReport::Mismatch(actual)) => {
                    o.phase = "unhealthy".into();
                    o.running = actual;
                    o.degraded.push("MODEL_MISMATCH".into());
                }
                Ok(HealthReport::Loading(running)) => {
                    o.phase = "waking".into();
                    o.running = running;
                    if let Ok(m) = a.stats(&u.invocation) {
                        o.metrics = m;
                        o.sampled = Some(wall_ms());
                        o.sampled_uptime = uptime_ms().ok();
                    }
                    if !Unit::read(UNIT).is_ok_and(|x| x.same(&u.invocation)) {
                        o.phase = "unknown".into();
                        o.running = Value::Null;
                        o.metrics = Metrics::default();
                    }
                }
                Ok(HealthReport::Asleep(running)) => {
                    o.phase = "asleep".into();
                    o.running = running;
                    // A released model runs nothing and its engine answers no requests:
                    // report idle activity instead of scraping Prometheus, whose counters
                    // describe the (stopped or checkpointed) engine process.
                    o.metrics = Metrics {
                        running_requests: Some(0),
                        queued_requests: Some(0),
                        ..Default::default()
                    };
                    o.sampled = Some(wall_ms());
                    o.sampled_uptime = uptime_ms().ok();
                    // Strata exposes no loading flag: queued or running activity while
                    // the engine reads unloaded means a request-triggered lazy load is
                    // in flight — report waking instead of asleep.
                    if a.adapter == "strata-v1" {
                        if let Ok(m) = a.stats(&u.invocation) {
                            let active =
                                m.running_requests.unwrap_or(0) + m.queued_requests.unwrap_or(0);
                            if active > 0 {
                                o.phase = "waking".into();
                                o.metrics = m;
                            }
                        }
                    }
                    if !Unit::read(UNIT).is_ok_and(|x| x.same(&u.invocation)) {
                        o.phase = "unknown".into();
                        o.running = Value::Null;
                        o.metrics = Metrics::default();
                    }
                }
                Ok(HealthReport::Ready(running)) => {
                    o.phase = "ready".into();
                    o.running = running;
                    if let Ok(metrics) = a.stats(&u.invocation) {
                        o.sampled = Some(wall_ms());
                        o.sampled_uptime = uptime_ms().ok();
                        o.metrics = metrics;
                    }
                    if o.metrics.busy().is_none() {
                        o.degraded.push("METRICS_UNAVAILABLE".into());
                    }
                    if a.settings.translation.enabled
                        && !Unit::read(MT).is_ok_and(|m| m.active_state == "active")
                    {
                        o.degraded.push("TRANSLATION_UNAVAILABLE".into());
                    }
                    if !Unit::read(UNIT).is_ok_and(|x| x.same(&u.invocation)) {
                        o.phase = "unknown".into();
                        o.running = Value::Null;
                        o.metrics = Metrics::default();
                    }
                }
                Err(e) => {
                    o.phase = "unhealthy".into();
                    o.degraded.push(e.to_string());
                }
            }
        }
    }
    o
}

fn resources() -> Value {
    let data = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let kib = |field: &str| {
        data.lines()
            .find_map(|s| s.strip_prefix(field))?
            .split_whitespace()
            .next()?
            .parse::<u64>()
            .ok()
    };
    json!({"memAvailKiB":kib("MemAvailable:"),"memTotalKiB":kib("MemTotal:")})
}

fn gpu() -> Value {
    let Ok(s) = output(
        "nvidia-smi",
        &[
            "--query-gpu=index,utilization.gpu,memory.used,memory.total",
            "--format=csv,noheader,nounits",
        ],
    ) else {
        return Value::Null;
    };
    Value::Array(
        s.lines()
            .filter_map(|row| {
                let n: Vec<_> = row
                    .split(',')
                    .map(|x| x.trim().parse::<u64>().ok())
                    .collect();
                (n.len() == 4).then(
                    || json!({"index":n[0],"utilization":n[1],"usedMiB":n[2],"totalMiB":n[3]}),
                )
            })
            .collect(),
    )
}

// The control journal and request policy are identical for live and simulated units.
trait Supervisor {
    fn observe(&self, p: &Paths, cfg: &Config, state: &State) -> Observed;
    fn unit(&self) -> Result<Unit>;
    fn port_free(&self, port: u16) -> Result<bool>;
    fn group_empty(&self, path: &str) -> bool;
    fn job(&mut self, action: &str) -> Result<()>;
    fn gpu(&self) -> Value;
    /// Hand a VRAM control verb (sleep/wake/unload/load) to the running engine and
    /// report the operation status it settled on ("applied" or "unchanged").
    fn engine_action(&self, plan: &Plan, run: &str, verb: &str) -> Result<&'static str>;
}

struct Systemd;

// A driver checkpoint or an engine stop needs the engines' own grace periods; a
// reload on the way back may take as long as a cold start (ready_timeout_s plus slack).
const ENGINE_RELEASE_TIMEOUT_S: u64 = 300;
const ENGINE_RESTORE_TIMEOUT_S: u64 = 660;

impl Supervisor for Systemd {
    fn observe(&self, p: &Paths, cfg: &Config, state: &State) -> Observed {
        observe(p, cfg, state)
    }
    fn unit(&self) -> Result<Unit> {
        Unit::read(UNIT)
    }
    fn port_free(&self, port: u16) -> Result<bool> {
        Ok(owner(port, &Unit::default())? == "none")
    }
    fn group_empty(&self, path: &str) -> bool {
        empty_group(path)
    }
    fn job(&mut self, action: &str) -> Result<()> {
        job(action)
    }
    fn gpu(&self) -> Value {
        gpu()
    }
    fn engine_action(&self, plan: &Plan, run: &str, verb: &str) -> Result<&'static str> {
        let (path, body) = control_target(&plan.adapter, verb, &plan.alias)?;
        let timeout = Duration::from_secs(if matches!(verb, "wake" | "load") {
            ENGINE_RESTORE_TIMEOUT_S
        } else {
            ENGINE_RELEASE_TIMEOUT_S
        });
        let reply = plan.post_control(run, &path, &body, timeout)?;
        let status = reply["status"].as_str().unwrap_or_default();
        control_reply(verb, status)
    }
}

struct Controller<M> {
    // A confirmed release keeps reporting its in-flight phase until observe sees
    // the engine released: basalt's health keeps loaded=true for a few seconds
    // while the engine tears down, which would flash "ready" between the click
    // and the settled asleep state.
    hold: Option<(String, Instant)>,
    manager: M,
    p: Paths,
    cfg: Config,
    state: State,
    snapshot: watch::Sender<String>,
    view: Shared,
    epoch: String,
    seq: u64,
    last_identity: String,
    gpu_at: Instant,
    gpus: Value,
}

impl<M: Supervisor> Controller<M> {
    fn commit(&mut self, mut next: State) -> Result<()> {
        next.revision += 1;
        save(&self.p.control(), &next).context("STATE_IO")?;
        self.state = next;
        Ok(())
    }

    // A wake returns before the engine raises its loading flag; without this the
    // next observation could flash "asleep" between the wake and the load starting.
    fn settled(&self, o: &Observed) -> Observed {
        if let Some((phase, until)) = &self.hold {
            if Instant::now() < *until && o.phase == "ready" {
                let mut o = o.clone();
                o.phase = phase.clone();
                return o;
            }
        }
        o.clone()
    }

    fn publish(&mut self, o: &Observed) -> Result<()> {
        let identity = format!(
            "{}:{}:{}:{}",
            o.unit.invocation, o.unit.active_state, o.owner, o.phase
        );
        if identity != self.last_identity {
            self.commit(self.state.clone())?;
            self.last_identity = identity;
        }
        let mut catalog = self.cfg.reg.catalog();
        catalog["catalogVersion"] = json!(self.cfg.version());
        let scene = assets::scene(&self.p).unwrap_or_else(|_| json!({"version":null,"actions":{}}));
        let s = &self.state;
        let mut degraded = o.degraded.clone();
        if s.version != self.cfg.version() || !self.p.load().is_ok_and(|c| c.version() == s.version)
        {
            degraded.push("RELOAD_REQUIRED".into());
        }
        if self.gpu_at.elapsed() >= Duration::from_secs(5) {
            self.gpus = self.manager.gpu();
            self.gpu_at = Instant::now();
        }
        if self.gpus.is_null() {
            degraded.push("GPU_UNAVAILABLE".into());
        }
        let fresh = o.fresh(self.cfg.settings.probe.stale_ms);
        let mut metrics = if fresh {
            json!(o.metrics)
        } else {
            json!(Metrics::default())
        };
        metrics["source"] = if fresh {
            json!("prometheus")
        } else {
            Value::Null
        };
        metrics["gpus"] = self.gpus.clone();
        metrics["sampledAtMs"] = json!(o.sampled);
        let busy = if fresh { o.metrics.busy() } else { None };
        self.seq += 1;
        let snap = json!({"schema":2,"seq":self.seq,"epoch":self.epoch,"revision":s.revision,
            "catalogVersion":catalog["catalogVersion"],"sceneVersion":scene["version"],"selected":self.cfg.reg.display(&s.selected),
            "running":o.running,"owner":o.owner,"phase":o.phase,"port":o.port,"unit":o.unit,"pendingApply":o.pending,
            "metrics":metrics,"busy":busy,"resources":resources(),"degraded":degraded,
            "operation":s.active().map(|e|&e.result),"lastOperation":s.entries.last().map(|e|&e.result)});
        *self.view.write().unwrap() = View {
            catalog,
            scene,
            results: s.entries.iter().map(|e| e.result.clone()).collect(),
        };
        self.snapshot.send_replace(snap.to_string());
        Ok(())
    }

    fn submit(&mut self, r: Request, o: &Observed) -> Result<Value> {
        ensure!(valid_id(&r.request_id), "INVALID_REQUEST");
        // A new operation supersedes any held in-flight phase.
        self.hold = None;
        // Owned snapshot: submit() may publish mid-arm (the waking pre-publish),
        // which needs &mut self while the arms read state.
        let s = self.state.clone();
        if let Some(e) = s
            .entries
            .iter()
            .find(|e| e.request.request_id == r.request_id)
        {
            ensure!(json!(e.request) == json!(r), "ID_REUSED");
            return Ok(e.result.clone());
        }
        ensure!(s.revision == r.expected_revision, "STALE_REVISION");
        ensure!(s.active().is_none() || r.command == "off", "OP_IN_PROGRESS");
        ensure!(
            matches!(r.policy.as_str(), "" | "if-running" | "next"),
            "INVALID_POLICY"
        );
        ensure!(
            r.command == "use" || (r.kind.is_empty() && r.id.is_empty() && r.policy.is_empty()),
            "INVALID_ARGUMENTS"
        );
        let mut next = s.clone();
        let mut replacement = None;
        let mut target = None;
        let mut stage = "";
        let mut status = "unchanged";
        let mut adjustments = vec![];
        let stopped = o.unit.stopped() && o.phase != "unknown";
        let old = self.cfg.reg.display(&s.selected);
        match r.command.as_str() {
            "off" => {
                ensure!(!o.unit.active_state.is_empty(), "SYSTEMD_UNAVAILABLE");
                if s.active().is_some() {
                    next.finish("cancelled", "STOP_REQUESTED");
                }
                if !stopped || s.active().is_some() {
                    stage = "stop";
                } else if o.owner == "external" {
                    bail!("PORT_CONFLICT")
                }
            }
            "reload" => {
                let c = self.p.load().context("INVALID_CONFIG")?;
                c.reg.check(&next.selected)?;
                next.version = c.version();
                next.accepted = c.clone();
                replacement = Some(c);
                status = "applied";
            }
            "sleep" | "wake" | "unload" | "load" => {
                ensure!(!o.unit.active_state.is_empty(), "SYSTEMD_UNAVAILABLE");
                ensure!(o.owner != "external", "PORT_CONFLICT");
                ensure!(
                    o.owner != "unknown" && o.phase != "unknown",
                    "OWNER_UNKNOWN"
                );
                let releasing = matches!(r.command.as_str(), "sleep" | "unload");
                if releasing {
                    if o.phase == "asleep" {
                        status = "unchanged";
                    } else {
                        ensure!(o.phase == "ready", "INVALID_STATE");
                        if !r.interrupt {
                            ensure!(
                                o.fresh(self.cfg.settings.probe.stale_ms),
                                "ACTIVITY_UNKNOWN"
                            );
                            match o.metrics.busy() {
                                Some(false) => {}
                                Some(true) => bail!("BUSY"),
                                None => bail!("ACTIVITY_UNKNOWN"),
                            }
                        }
                        let run = o.unit.invocation.clone();
                        let plan = Plan::active(&self.p)?;
                        // Announce the in-flight release so the UI shows the
                        // transition now, instead of flashing a wrong state later.
                        let mut in_flight = o.clone();
                        in_flight.phase = if r.command == "sleep" {
                            "sleeping"
                        } else {
                            "hibernating"
                        }
                        .into();
                        in_flight.degraded.clear();
                        let in_flight_phase = in_flight.phase.clone();
                        self.publish(&in_flight)?;
                        status = self.manager.engine_action(&plan, &run, &r.command)?;
                        if status == "applied" {
                            self.hold =
                                Some((in_flight_phase, Instant::now() + Duration::from_secs(10)));
                        }
                    }
                } else if o.phase == "ready" {
                    status = "unchanged";
                } else if o.phase == "waking" {
                    status = "unchanged"; // a restore is already in flight
                } else {
                    ensure!(o.phase == "asleep", "INVALID_STATE");
                    let run = o.unit.invocation.clone();
                    let plan = Plan::active(&self.p)?;
                    // The restore call blocks until the engine is ready; publish the
                    // waking phase first so frontend text tracks the restore instead of
                    // freezing on "asleep" for its duration.
                    let mut waking = o.clone();
                    waking.phase = "waking".into();
                    waking.degraded.clear();
                    self.publish(&waking)?;
                    status = self.manager.engine_action(&plan, &run, &r.command)?;
                }
            }
            "use" | "on" | "apply" | "restart" | "restore" => {
                ensure!(
                    self.p.load()?.version() == s.version && self.cfg.version() == s.version,
                    "RELOAD_REQUIRED"
                );
                let cmd = r.command.as_str();
                if cmd == "use" {
                    next.selected = self.cfg.reg.select(&s.selected, &r.kind, &r.id)?;
                    let selected = self.cfg.reg.display(&next.selected);
                    for field in ["framework", "model", "context"] {
                        if field != r.kind && old[field] != selected[field] {
                            adjustments.push(json!({"field":field,"to":selected[field]}));
                        }
                    }
                }
                if cmd == "use" && (r.policy == "next" || stopped) {
                    if next.selected != s.selected {
                        status = "deferred";
                    }
                } else if cmd == "on" && o.phase == "ready" {
                    status = "unchanged";
                } else if cmd == "on" && o.phase == "asleep" {
                    // Bringing a sleeping instance back is a wake, not a restart:
                    // the server, its sessions and its learned placement survive.
                    ensure!(o.owner != "external", "PORT_CONFLICT");
                    let run = o.unit.invocation.clone();
                    let plan = Plan::active(&self.p)?;
                    let mut in_flight = o.clone();
                    in_flight.phase = "waking".into();
                    in_flight.degraded.clear();
                    self.publish(&in_flight)?;
                    status = self.manager.engine_action(&plan, &run, "wake")?;
                } else if cmd == "on" && o.phase == "waking" {
                    status = "unchanged"; // restore already in flight
                } else {
                    ensure!(o.owner != "external", "PORT_CONFLICT");
                    ensure!(
                        o.owner != "unknown" && o.phase != "unknown",
                        "OWNER_UNKNOWN"
                    );
                    ensure!(
                        stopped
                            || o.phase == "ready"
                            // A sleeping instance is a valid quiescent running state:
                            // switching or restarting it stops the unit and starts the
                            // plan exactly as from ready. Its synthesized idle metrics
                            // pass the busy gate; a strata model caught mid lazy-load is
                            // interrupted like any `off` would.
                            || o.phase == "asleep"
                            || (cmd == "restore" && o.phase == "unhealthy"),
                        "INVALID_STATE"
                    );
                    ensure!(!stopped || matches!(cmd, "on" | "restore"), "NOT_RUNNING");
                    let plan = if cmd == "restore" {
                        let a = s.last_good.clone().context("NO_RESTORE_PLAN")?;
                        self.cfg.reg.check(&a.selected)?;
                        ensure!(
                            Plan::build(&self.p, &self.cfg, &a.selected)?.token() == a.token(),
                            "RESTORE_INPUT_CHANGED"
                        );
                        next.selected = a.selected.clone();
                        a
                    } else {
                        Plan::build(&self.p, &self.cfg, &next.selected)
                            .context("PREFLIGHT_FAILED")?
                    };
                    plan.verify()?;
                    let same =
                        !stopped && Plan::active(&self.p).is_ok_and(|a| a.token() == plan.token());
                    if !same || matches!(cmd, "restart" | "restore") {
                        if !stopped && !r.interrupt {
                            ensure!(
                                o.fresh(self.cfg.settings.probe.stale_ms),
                                "ACTIVITY_UNKNOWN"
                            );
                            match o.metrics.busy() {
                                Some(false) => {}
                                Some(true) => bail!("BUSY"),
                                None => bail!("ACTIVITY_UNKNOWN"),
                            }
                        }
                        if stopped || plan.port() != o.port {
                            ensure!(self.manager.port_free(plan.port())?, "PORT_CONFLICT");
                        }
                        if plan.settings.translation.enabled {
                            let proxy = Unit::read(MT).context("PROXY_UNIT_MISSING")?;
                            let port = plan.settings.translation.port;
                            ensure!(
                                matches!(owner(port, &proxy)?, "none" | "managed"),
                                "PROXY_PORT_CONFLICT"
                            );
                            ensure!(proxy_linked()?, "PROXY_NOT_LINKED");
                        }
                        stage = if stopped { "start" } else { "stop" };
                        target = Some(plan);
                    } else if s.selected != next.selected {
                        status = "applied";
                    }
                }
            }
            _ => bail!("INVALID_COMMAND"),
        }
        if !stage.is_empty() {
            status = "accepted";
        }
        let result = json!({"ok":true,"status":status,"operationId":id(),"revision":s.revision+1,
            "adjustments":adjustments,"stage":stage,"selectionSaved":s.selected!=next.selected,"applied":status=="applied"});
        next.entries.push(Entry {
            request: r,
            result: result.clone(),
            target,
            stage: stage.into(),
            old_run: o.unit.invocation.clone(),
            old_group: o.unit.control_group.clone(),
            old_port: o.port,
            boot_id: boot_id()?,
            deadline: uptime_ms()? + 185000,
        });
        if next.entries.len() > 64 + usize::from(!stage.is_empty()) {
            next.entries.remove(0);
        }
        self.commit(next)?;
        if let Some(c) = replacement {
            self.cfg = c;
        }
        self.view.write().unwrap().results = self
            .state
            .entries
            .iter()
            .map(|e| e.result.clone())
            .collect();
        Ok(result)
    }

    fn phase(&mut self, stage: &str, ms: u64) -> Result<()> {
        let mut s = self.state.clone();
        let e = s.entries.last_mut().context("MISSING_OPERATION")?;
        e.stage = stage.into();
        e.deadline = uptime_ms()? + ms;
        e.result["stage"] = json!(stage);
        self.commit(s)
    }

    fn finish(&mut self, status: &str, code: &str) -> Result<()> {
        let mut s = self.state.clone();
        s.finish(status, code);
        self.commit(s)
    }

    // Mark each externally visible side effect before sending it. Recovery only observes jobs.
    fn advance(&mut self, o: &Observed, recovering: bool) -> Result<()> {
        let Some(e) = self.state.active().cloned() else {
            return Ok(());
        };
        if recovering && e.boot_id != boot_id()? {
            return self.finish("interrupted", "SYSTEM_REBOOTED");
        }
        let stopped = o.unit.stopped();
        let check_release = stopped && e.stage == "stopping";
        let released = if check_release && o.port != e.old_port {
            self.manager.port_free(e.old_port)?
        } else {
            o.owner == "none"
        };
        let step = transition(&Observation {
            stage: &e.stage,
            recovering,
            expired: uptime_ms()? >= e.deadline,
            unit_stopped: stopped,
            group_empty: stopped
                && (e.old_group.is_empty() || self.manager.group_empty(&e.old_group)),
            port_free: released,
            needs_start: e.target.is_some(),
            new_invocation: !o.unit.invocation.is_empty() && o.unit.invocation != e.old_run,
            ready: o.phase == "ready",
            failed: o.phase == "failed",
            limited: o.unit.result == "start-limit-hit",
        });
        match step {
            Transition::Wait => Ok(()),
            Transition::DispatchStop => {
                ensure!(
                    e.request.command == "off" || self.manager.unit()?.same(&e.old_run),
                    "OWNER_CHANGED"
                );
                if let Some(candidate) = &e.target {
                    candidate.verify()?;
                }
                self.phase("stopping", 185000)?;
                self.manager.job("stop")
            }
            Transition::ScheduleStart => self.phase("start", 10000),
            Transition::DispatchStart => {
                let plan = e.target.context("MISSING_PLAN")?;
                ensure!(self.manager.unit()?.stopped(), "INVALID_STATE");
                ensure!(self.manager.port_free(plan.port())?, "PORT_CONFLICT");
                plan.activate(&self.p)?;
                self.phase("starting", 600000)?;
                self.manager.job("start")
            }
            Transition::StopOnTimeout => {
                self.phase("timeout-stop", 185000)?;
                self.manager.job("stop")
            }
            Transition::Applied => {
                if let Some(target) = e.target {
                    ensure!(
                        Plan::active(&self.p)?.token() == target.token(),
                        "PLAN_CHANGED"
                    );
                }
                self.finish("applied", "")
            }
            Transition::Failed(code) => self.finish("failed", code),
            Transition::Interrupted => self.finish("interrupted", "BACKEND_RESTARTED"),
        }
    }

    fn run(&mut self, rx: mpsc::Receiver<(Request, oneshot::Sender<Value>)>) -> Result<()> {
        // A stop may take many polls. Recovery follows that operation until it terminates
        // or a new off request supersedes it.
        let mut recovery_id = self.state.active().map(|e| e.request.request_id.clone());
        let mut pending: Option<(Request, oneshot::Sender<Value>)> = None;
        loop {
            let o = self.settled(&self.manager.observe(&self.p, &self.cfg, &self.state));
            self.publish(&o)?;
            if let Some((r, tx)) = pending.take() {
                let response = self.submit(r, &o).unwrap_or_else(|e| error(&e.to_string()));
                // The observation predates the operation; settle it again so a
                // hold set during the call is not leaked as a raw phase.
                self.publish(&self.settled(&o))?;
                let _ = tx.send(response);
            }
            let revision = self.state.revision;
            let recovering = self
                .state
                .active()
                .is_some_and(|e| recovery_id.as_ref() == Some(&e.request.request_id));
            if let Err(e) = self.advance(&o, recovering) {
                self.finish("failed", &e.to_string())?;
            }
            if !recovering || self.state.active().is_none() {
                recovery_id = None;
            }
            if self.state.revision != revision {
                self.publish(&self.settled(&o))?;
            }
            let delay = if self.state.active().is_some() {
                350
            } else {
                self.cfg.settings.probe.interval_ms
            };
            match rx.recv_timeout(Duration::from_millis(delay)) {
                Ok(msg) => pending = Some(msg),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            }
        }
    }
}

pub fn worker(
    p: Paths,
    view: Shared,
    snapshot: watch::Sender<String>,
    rx: mpsc::Receiver<(Request, oneshot::Sender<Value>)>,
) -> Result<()> {
    let _lock = lock(&p.runtime()?.join("controller.lock"))?;
    let state = if p.control().try_exists()? {
        read::<State>(&p.control())?
    } else {
        let cfg = p.load()?;
        let selected = p.initial()?;
        cfg.reg.check(&selected)?;
        State {
            revision: 0,
            version: cfg.version(),
            accepted: cfg,
            selected,
            last_good: None,
            entries: vec![],
        }
    };
    let cfg = state.accepted.clone();
    cfg.validate(&p)?;
    cfg.reg.check(&state.selected)?;
    ensure!(cfg.version() == state.version, "CORRUPT_STATE");
    let mut controller = Controller {
        manager: Systemd,
        p,
        cfg,
        state,
        view,
        snapshot,
        epoch: id(),
        seq: 0,
        last_identity: String::new(),
        gpu_at: Instant::now() - Duration::from_secs(10),
        gpus: Value::Null,
        hold: None,
    };
    controller.run(rx)
}

#[cfg(test)]
mod tests;
