use crate::{mt, storage::*};
use anyhow::{anyhow, bail, ensure, Context, Result};
use loqpal_core::{self as core, Metrics, Selection, Settings};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    env,
    fs::{self, OpenOptions},
    io::Read,
    os::unix::{
        fs::{MetadataExt, OpenOptionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

pub const UNIT: &str = "loqpal-server.service";
// Strata's /metrics/prometheus uses a separate llama.cpp schema without model labels.
const METRICS_PATH: &str = "/metrics?format=prometheus";
pub const MT: &str = "loqpal-mt.service";
pub const BACKEND: &str = "loqpal-backend.service";

pub fn output(cmd: &str, args: &[&str]) -> Result<String> {
    let out = Command::new("timeout")
        .args(["-k", "1", "2", cmd])
        .args(args)
        .output()?;
    ensure!(out.status.success(), "COMMAND_FAILED {cmd}");
    // ss can exit successfully after a denied netlink query with empty stdout.
    ensure!(cmd != "ss" || out.stderr.is_empty(), "OWNER_UNKNOWN");
    Ok(String::from_utf8(out.stdout)?)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Unit {
    pub active_state: String,
    pub sub_state: String,
    pub invocation: String,
    pub control_group: String,
    pub main_pid: u32,
    pub result: String,
    pub job: String,
}

impl Unit {
    pub fn read(name: &str) -> Result<Self> {
        let s=output("systemctl",&["--user","show",name,
            "--property=LoadState,ActiveState,SubState,InvocationID,ControlGroup,MainPID,Result,Job"])?;
        let field = |key: &str| {
            s.lines()
                .find_map(|x| x.strip_prefix(key))
                .unwrap_or("")
                .to_owned()
        };
        ensure!(field("LoadState=") == "loaded", "UNIT_UNAVAILABLE");
        Ok(Self {
            active_state: field("ActiveState="),
            sub_state: field("SubState="),
            invocation: field("InvocationID="),
            control_group: field("ControlGroup="),
            main_pid: field("MainPID=").parse().unwrap_or(0),
            result: field("Result="),
            job: field("Job="),
        })
    }
    pub fn stopped(&self) -> bool {
        matches!(self.active_state.as_str(), "inactive" | "failed")
            && self.main_pid == 0
            && (self.job.is_empty() || self.job == "0")
    }
    pub fn same(&self, run: &str) -> bool {
        !run.is_empty()
            && self.invocation == run
            && self.main_pid > 0
            && matches!(self.active_state.as_str(), "active" | "activating")
    }
}

pub fn job(action: &str) -> Result<()> {
    output("systemctl", &["--user", "--no-block", action, UNIT])?;
    Ok(())
}

pub fn proxy_linked() -> Result<bool> {
    Ok(output(
        "systemctl",
        &["--user", "show", UNIT, "-p", "Wants", "--value"],
    )?
    .split_whitespace()
    .any(|name| name == MT))
}

pub fn owner(port: u16, u: &Unit) -> Result<&'static str> {
    let filter = format!("sport = :{port}");
    let rows = output("ss", &["-H", "-ltnp", &filter])?;
    if rows.trim().is_empty() {
        return Ok("none");
    }
    for line in rows.lines() {
        let mut count = 0;
        for seg in line.split("pid=").skip(1) {
            let pid = seg
                .split(',')
                .next()
                .context("PID_UNKNOWN")?
                .parse::<u32>()?;
            let groups = fs::read_to_string(format!("/proc/{pid}/cgroup"))?;
            let path = groups
                .lines()
                .find_map(|l| l.strip_prefix("0::"))
                .context("NO_CGROUP_V2")?;
            if u.control_group.is_empty()
                || u.main_pid == 0
                || !(path == u.control_group || path.starts_with(&format!("{}/", u.control_group)))
            {
                return Ok("external");
            }
            count += 1;
        }
        ensure!(count > 0, "OWNER_UNKNOWN");
    }
    Ok("managed")
}

pub fn empty_group(path: &str) -> bool {
    #[cfg(all(debug_assertions, feature = "fixture-manager"))]
    if let Some(root) = env::var_os("TEST_ROOT") {
        // The mock manager and child share the runner's cgroup.
        return !Path::new(&root).join("pid").exists();
    }
    if !path.starts_with('/') || path.contains("..") || path == "/" {
        return false;
    }
    match fs::read_to_string(format!("/sys/fs/cgroup{path}/cgroup.events")) {
        Ok(s) => s.lines().any(|l| l == "populated 0"),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Plan {
    pub selected: Selection,
    pub framework: String,
    pub adapter: String,
    pub alias: String,
    pub tokens: u32,
    pub program: String,
    pub cwd: String,
    pub input: String,
    pub args: Vec<String>,
    pub settings: Settings,
    pub credential: String,
    stamps: Vec<String>,
}

pub enum HealthReport {
    Ready(Value),
    Mismatch(Value),
    /// The server is alive but the model let its VRAM go: a Basalt driver checkpoint
    /// ("checkpoint") or a stopped engine process ("process"), Strata's unload.
    Asleep(Value),
    /// A load or restore is in flight (Basalt reports loading=true while it reloads
    /// or wakes the model); the unit's own boot is "starting" instead.
    Loading(Value),
}

fn stamp(path: &str) -> Result<String> {
    let m = fs::metadata(path).context("MISSING_INPUT")?;
    ensure!(m.is_file(), "INVALID_INPUT");
    Ok(format!(
        "{}:{}:{}:{}:{}",
        m.dev(),
        m.ino(),
        m.len(),
        m.mtime(),
        m.mtime_nsec()
    ))
}

pub fn secret(path: &str) -> Result<String> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .context("AUTH_CONFIG_INVALID")?;
    let meta = f.metadata()?;
    ensure!(
        meta.is_file() && meta.uid() == uid() && meta.mode() & 0o077 == 0 && meta.len() <= 4096,
        "AUTH_CONFIG_INVALID"
    );
    let mut raw = String::new();
    f.take(4097)
        .read_to_string(&mut raw)
        .context("AUTH_CONFIG_INVALID")?;
    parse_key(&raw)
}

pub fn parse_key(raw: &str) -> Result<String> {
    ensure!(raw.len() <= 4096, "AUTH_CONFIG_INVALID");
    let key = raw.strip_suffix('\n').unwrap_or(raw).trim_end_matches('\r');
    ensure!(
        key.bytes().all(|x| x.is_ascii_graphic() && x != b','),
        "AUTH_CONFIG_INVALID"
    );
    Ok(key.into())
}

pub fn credential_path(p: &Paths, s: &Settings) -> Result<String> {
    let path = &s.server.credential_file;
    if path.starts_with('~') || path.starts_with('/') || path.starts_with('$') {
        s.expand(path, &p.home)
    } else {
        ensure!(core::valid_id(path), "INVALID_CREDENTIAL_PATH");
        Ok(p.cfg
            .join(path)
            .to_str()
            .context("INVALID_PATH")?
            .to_owned())
    }
}

impl Plan {
    pub fn build(p: &Paths, c: &Config, selected: &Selection) -> Result<Self> {
        c.reg.check(selected)?;
        let m = c.reg.model(&selected.model)?;
        let f = c.reg.framework(&m.framework)?;
        let s = &c.settings;
        let expand = |path: &str| s.expand(path, &p.home);
        let program = expand(&f.executable)?;
        let cwd = expand(&f.cwd)?;
        let tokens = c.reg.context(&selected.context)?.max_context;
        let input = expand(
            m.pack
                .as_deref()
                .or(m.config.as_deref())
                .context("MISSING_INPUT")?,
        )?;
        let alias = if let Some(a) = &m.alias {
            a.clone()
        } else {
            let mut cfg: Value = read(Path::new(&input))?;
            core::patch_strata(&mut cfg, tokens)?
        };
        let credential = credential_path(p, s)?;
        let mut settings = s.clone();
        settings.translation.python = expand(&s.translation.python)?;

        let mut plan = Self {
            selected: selected.clone(),
            framework: f.id.clone(),
            adapter: f.adapter.clone(),
            tokens,
            alias,
            program,
            cwd,
            input,
            args: f.extra_args.clone(),
            settings,
            credential,
            stamps: vec![],
        };
        plan.stamps = plan.fingerprints()?;
        Ok(plan)
    }

    fn fingerprints(&self) -> Result<Vec<String>> {
        ensure!(
            Path::new(&self.cwd).is_dir() && fs::metadata(&self.program)?.mode() & 0o111 != 0,
            "BAD_EXECUTABLE"
        );
        let mut values = vec![
            stamp(&self.program)?,
            stamp(&self.input)?,
            "request-key-v1".into(),
        ];
        if self.adapter == "strata-v1" {
            let cfg: Value = read(Path::new(&self.input))?;
            let base = Path::new(&self.cwd).join(cfg["cwd"].as_str().unwrap_or("."));
            ensure!(base.is_dir(), "INVALID_ENGINE_CWD");
            if let Some(engine) = cfg["exe"].as_str() {
                let engine = base.join(engine);
                ensure!(fs::metadata(&engine)?.mode() & 0o111 != 0, "BAD_EXECUTABLE");
                values.push(stamp(engine.to_str().context("INVALID_PATH")?)?);
            }
            if let Some(tokenizer) = cfg["tokenizer"].as_str() {
                ensure!(base.join(tokenizer).exists(), "MISSING_TOKENIZER");
            }
            if let Some(args) = cfg["args"].as_array() {
                for (i, arg) in args.iter().enumerate() {
                    if arg == "--pack" {
                        let pack = base.join(
                            args.get(i + 1)
                                .and_then(Value::as_str)
                                .filter(|x| !x.is_empty() && !x.starts_with('-'))
                                .context("INVALID_PACK")?,
                        );
                        let metadata = fs::metadata(&pack).context("MISSING_PACK")?;
                        ensure!(metadata.is_file() || metadata.is_dir(), "INVALID_PACK");
                        values.push(format!(
                            "{}:{}:{}:{}",
                            metadata.dev(),
                            metadata.ino(),
                            metadata.mtime(),
                            metadata.mtime_nsec()
                        ));
                    }
                }
            }
        }
        if self.settings.translation.enabled {
            // The proxy is now native; anchor a version so logic changes force a re-stamp.
            values.push("mt-native-v1".into());
        }
        Ok(values)
    }
    fn api_key(&self) -> Result<String> {
        let key = secret(&self.credential)?;
        if key.is_empty() {
            ensure!(self.settings.local_only(), "LAN_AUTH_REQUIRED");
        }
        Ok(key)
    }
    pub fn verify(&self) -> Result<()> {
        self.settings.validate()?;
        // Inputs must exist and the program must be executable; their stamps are no
        // longer compared, so rebuilding the engine never blocks a start. A restart
        // runs whatever is on disk now.
        self.fingerprints()?;
        self.api_key()?;
        fs::File::open(&self.input)?;
        core::validate_args(&self.adapter, &self.args)?;
        Ok(())
    }
    pub fn token(&self) -> String {
        // Compare resolved launch inputs. Editing the animation source cannot require a restart.
        digest(
            &serde_json::to_vec(&(
                &self.selected,
                &self.framework,
                &self.adapter,
                &self.alias,
                self.tokens,
                &self.program,
                &self.cwd,
                &self.input,
                &self.args,
                &self.settings.server,
                self.settings
                    .translation
                    .enabled
                    .then_some(&self.settings.translation),
                &self.credential,
                &self.stamps,
            ))
            .expect("plan"),
        )
    }
    pub fn active(p: &Paths) -> Result<Self> {
        read(&p.runtime()?.join("active-plan"))
    }
    pub fn activate(&self, p: &Paths) -> Result<()> {
        self.verify()?;
        save(&p.runtime()?.join("active-plan"), self)
    }
    pub fn port(&self) -> u16 {
        self.settings.server.port
    }

    fn stratum(&self, dir: &Path) -> Result<PathBuf> {
        let mut cfg: Value = read(Path::new(&self.input))?;
        let alias = core::patch_strata(&mut cfg, self.tokens)?;
        ensure!(alias == self.alias, "INPUT_CHANGED");
        cfg["host"] = json!(self.settings.server.host);
        cfg["port"] = json!(self.port());
        // A bootstrap value would remain in the private copy after key rotation.
        cfg.as_object_mut()
            .context("INVALID_ENGINE_CONFIG")?
            .remove("api_key");
        let path = dir.join("engine.json");
        save(&path, &cfg)?;
        Ok(path)
    }

    pub fn launch(&self, p: &Paths) -> Result<()> {
        let run = invocation()?;
        let dir = run_dir(p, &run)?;
        self.verify()?;
        ensure!(
            owner(self.port(), &Unit::default())? == "none",
            "PORT_CONFLICT"
        );
        let mut cmd = self.engine_command(&dir)?;
        save(&dir.join("launch.json"), &self.token())?;
        Err(cmd.exec().into())
    }

    fn auth_env(&self, cmd: &mut Command) {
        cmd.env("LOQPAL_KEY_FILE", &self.credential)
            .env(
                "LOQPAL_LOCAL_ONLY",
                if self.settings.local_only() { "1" } else { "0" },
            )
            .env_remove("LLM_API_KEY")
            .env_remove("STRATA_API_KEY")
            .env_remove("STRATA_TELEMETRY_KEY");
    }

    fn engine_command(&self, dir: &Path) -> Result<Command> {
        let adapter = dir.join("loqpal_auth.py");
        atomic(&adapter, include_bytes!("../../../adapters/loqpal_auth.py"))?;
        let basalt = self.adapter == "basalt-v1";
        // Match basalt serve's interpreter selection and positional pack expansion.
        let python = if basalt {
            let venv = Path::new(&self.cwd).join(".venv/bin/python");
            if venv.is_file() {
                venv
            } else {
                PathBuf::from("python3")
            }
        } else {
            PathBuf::from(&self.program)
        };
        let mut cmd = Command::new(python);
        self.auth_env(&mut cmd);
        cmd.current_dir(&self.cwd)
            .args(["-I", "-B"])
            .arg(adapter)
            .arg(&self.adapter);
        if basalt {
            cmd.arg("--engine-bin")
                .arg(&self.program)
                .arg("--model")
                .arg(&self.input)
                .arg("--alias")
                .arg(&self.alias)
                .arg("--max-context")
                .arg(self.tokens.to_string());
        } else {
            cmd.args(["--engine", "strata", "--config"])
                .arg(self.stratum(dir)?);
        }
        cmd.arg("--host")
            .arg(&self.settings.server.host)
            .arg("--port")
            .arg(self.port().to_string())
            .args(&self.args);
        Ok(cmd)
    }

    fn get(&self, run: &str, path: &str, auth: bool) -> Result<String> {
        let timeout = Duration::from_millis(self.settings.probe.timeout_ms);
        let agent = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout(timeout)
            .build();
        let url = format!("http://127.0.0.1:{}{path}", self.port());
        let mut req = agent.get(&url);
        if auth {
            let current = Unit::read(UNIT)?;
            ensure!(
                current.same(run) && owner(self.port(), &current)? == "managed",
                "OWNER_CHANGED"
            );
            let key = self.api_key()?;
            if !key.is_empty() {
                req = req.set("Authorization", &format!("Bearer {key}"));
            }
        }
        let response = req.call().map_err(|e| match e {
            ureq::Error::Status(401 | 403, _) => anyhow!("AUTH_REJECTED"),
            ureq::Error::Status(503, _) => anyhow!("LOADING"),
            _ => anyhow!("HTTP_UNAVAILABLE"),
        })?;
        ensure!(response.status() == 200, "HTTP_STATUS");
        let mut body = String::new();
        response
            .into_reader()
            .take(2_097_153)
            .read_to_string(&mut body)?;
        ensure!(body.len() <= 2_097_152, "RESPONSE_TOO_LARGE");
        Ok(body)
    }

    pub fn inspect(&self, run: &str) -> Result<HealthReport> {
        let unit = Unit::read(UNIT)?;
        ensure!(
            unit.same(run) && owner(self.port(), &unit)? == "managed",
            "NOT_LISTENING"
        );
        let health: Value = serde_json::from_str(&self.get(run, "/health", false)?)?;
        ensure!(Unit::read(UNIT)?.same(run), "OWNER_CHANGED");
        // An unloaded model answers loaded=false on /health itself: Strata's engine,
        // or a Basalt whose engine process was stopped. A (re)load in flight reports
        // loading=true and stays a failed health check instead.
        if health["status"] == "ok" && health["loaded"] == false && health["loading"] != true {
            return Ok(HealthReport::Asleep(self.sleeping(&health, "process")?));
        }
        // A load in flight: basalt reports loading=true while it (re)loads or wakes
        // the model, e.g. an idle-sleep model answering an incoming request.
        if health["status"] == "ok" && health["loading"] == true {
            return Ok(HealthReport::Loading(self.sleeping(&health, "loading")?));
        }
        match self.report(&health)? {
            // Basalt keeps /health loaded while the driver checkpoint holds the model
            // asleep; only its /v1/models row carries the flag (and the unloaded status
            // after a process unload). A failed models fetch must not flip a ready model
            // unhealthy: fail open to Ready, and the next probe re-checks.
            HealthReport::Ready(running) if self.adapter == "basalt-v1" => {
                let row = self
                    .get(run, "/v1/models", true)
                    .ok()
                    .and_then(|body| serde_json::from_str::<Value>(&body).ok())
                    .and_then(|v| v["data"].as_array().cloned())
                    .and_then(|rows| rows.into_iter().find(|m| m["id"] == self.alias));
                match row {
                    Some(row) if row["asleep"] == true => {
                        Ok(HealthReport::Asleep(self.sleeping(&health, "checkpoint")?))
                    }
                    Some(row)
                        if row["status"]["value"] == "unloaded" || row["status"] == "unloaded" =>
                    {
                        Ok(HealthReport::Asleep(self.sleeping(&health, "process")?))
                    }
                    _ => Ok(HealthReport::Ready(running)),
                }
            }
            other => Ok(other),
        }
    }

    fn sleeping(&self, _health: &Value, kind: &str) -> Result<Value> {
        let require_key = !self.api_key()?.is_empty();
        Ok(
            json!({"framework":self.framework,"model":self.selected.model,"alias":self.alias,
            "maxContext":self.tokens,"context":self.selected.context,"mismatch":false,
            "apiKeyRequired":require_key,"sleepKind":kind}),
        )
    }

    /// POST to an engine control endpoint (sleep/wake/unload/load). The engines decide
    /// admission; loqpal gated busy activity before calling. Generous timeouts cover the
    /// engines' own grace periods: a driver checkpoint or an engine stop on the way out,
    /// a full reload on the way back.
    pub fn post_control(
        &self,
        run: &str,
        path: &str,
        body: &Value,
        timeout: Duration,
    ) -> Result<Value> {
        let agent = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout(timeout)
            .build();
        let url = format!("http://127.0.0.1:{}{path}", self.port());
        let current = Unit::read(UNIT)?;
        ensure!(
            current.same(run) && owner(self.port(), &current)? == "managed",
            "OWNER_CHANGED"
        );
        let key = self.api_key()?;
        let payload = serde_json::to_vec(body)?;
        let mut req = agent.post(&url).set("Content-Type", "application/json");
        if !key.is_empty() {
            req = req.set("Authorization", &format!("Bearer {key}"));
        }
        let response = match req.send_bytes(&payload) {
            Ok(response) => response,
            Err(ureq::Error::Status(code, response)) => {
                let mut text = String::new();
                let _ = response.into_reader().take(4096).read_to_string(&mut text);
                let reason = serde_json::from_str::<Value>(text.trim())
                    .ok()
                    .and_then(|v| {
                        v["error"]["message"]
                            .as_str()
                            .or(v["reason"].as_str())
                            .or(v["message"].as_str())
                            .or(v["status"].as_str())
                            .map(str::to_owned)
                    })
                    .unwrap_or_default();
                match code {
                    401 | 403 => bail!("AUTH_REJECTED"),
                    409 | 429 => bail!("BUSY"),
                    501 => bail!("ENGINE_UNSUPPORTED"),
                    503 if reason.is_empty() => bail!("ENGINE_REFUSED"),
                    503 => bail!("ENGINE_REFUSED: {reason}"),
                    _ => bail!("ENGINE_ERROR_{code}"),
                }
            }
            // Stable codes for the transport failures a long control call can hit:
            // the restore timeout (a cold reload outlasting the budget) and anything
            // that makes the engine unreachable mid-operation. ureq carries the io
            // error as the transport's source.
            Err(ureq::Error::Transport(e)) => {
                use std::error::Error as StdError;
                let timed_out = e
                    .source()
                    .and_then(|s| s.downcast_ref::<std::io::Error>())
                    .is_some_and(|io| io.kind() == std::io::ErrorKind::TimedOut);
                if timed_out {
                    bail!("ENGINE_TIMEOUT")
                }
                bail!("ENGINE_UNREACHABLE")
            }
        };
        ensure!(
            response.status() == 200,
            "ENGINE_ERROR_{}",
            response.status()
        );
        let mut body = String::new();
        response
            .into_reader()
            .take(65_537)
            .read_to_string(&mut body)?;
        ensure!(body.len() <= 65_536, "RESPONSE_TOO_LARGE");
        serde_json::from_str(&body).context("INVALID_ENGINE_REPLY")
    }

    pub(super) fn report(&self, h: &Value) -> Result<HealthReport> {
        let require_key = !self.api_key()?.is_empty();
        match core::health(&self.adapter, h, &self.alias, self.tokens, require_key) {
            Ok(()) => Ok(HealthReport::Ready(json!({
                "framework":self.framework,"model":self.selected.model,"alias":self.alias,
                "maxContext":self.tokens,"context":self.selected.context,"mismatch":false,
                "apiKeyRequired":require_key
            }))),
            Err(e) if e.to_string() == "MODEL_MISMATCH" => {
                let alias = h["model"]
                    .as_str()
                    .filter(|s| s.len() <= 256 && !s.chars().any(char::is_control));
                Ok(HealthReport::Mismatch(json!({
                    "framework":self.framework,"model":null,"alias":alias,
                    "maxContext":h["max_context"].as_u64(),"context":null,"mismatch":true
                })))
            }
            Err(e) => Err(e),
        }
    }

    fn check_health(&self, run: &str) -> Result<()> {
        match self.inspect(run)? {
            HealthReport::Ready(_) => {}
            // A released model is not a wrong model: report it distinctly so a failed
            // proxy start says "wake the model", not "the instance is wrong".
            HealthReport::Asleep(_) => bail!("MODEL_ASLEEP"),
            HealthReport::Loading(_) => bail!("LOADING"),
            HealthReport::Mismatch(_) => bail!("MODEL_MISMATCH"),
        }
        let v: Value = serde_json::from_str(&self.get(run, "/v1/models", true)?)?;
        ensure!(core::listed(&v, &self.alias), "MODEL_NOT_AVAILABLE");
        ensure!(Unit::read(UNIT)?.same(run), "OWNER_CHANGED");
        Ok(())
    }

    pub fn stats(&self, run: &str) -> Result<Metrics> {
        let body = self.get(run, METRICS_PATH, true)?;
        Ok(core::metrics(&self.adapter, &self.alias, &body))
    }

    pub fn ready(&self, p: &Paths, run: &str) -> bool {
        run_dir(p, run)
            .ok()
            .and_then(|dir| read::<Value>(&dir.join("ready.json")).ok())
            .is_some_and(|v| v["invocation"] == run && v["plan"] == self.token())
    }

    pub fn wait_ready(&self, p: &Paths) -> Result<()> {
        let run = invocation()?;
        let dir = run_dir(p, &run)?;
        let begin = Instant::now();
        while begin.elapsed() < Duration::from_secs(self.settings.server.ready_timeout_s) {
            // The process that should become the server is gone (a launch that died
            // before exec, an engine that crashed while loading): waiting cannot make
            // it ready, so fail now and let systemd's restart policy retry instead of
            // holding this start job for the whole ready timeout.
            if let Ok(u) = Unit::read(UNIT) {
                ensure!(u.invocation == run, "OWNER_CHANGED");
                let gone = u.main_pid > 0 && !Path::new(&format!("/proc/{}", u.main_pid)).exists();
                let never_started = u.main_pid == 0 && begin.elapsed() > Duration::from_secs(5);
                if gone || never_started {
                    bail!("LAUNCH_FAILED");
                }
            }
            if read::<String>(&dir.join("launch.json")).ok().as_deref()
                == Some(self.token().as_str())
            {
                match self.check_health(&run) {
                    Ok(_) => {
                        return save(
                            &dir.join("ready.json"),
                            &json!({"plan":self.token(),"invocation":run,
                        "local_model":self.alias,"local_api_port":self.port()}),
                        )
                    }
                    Err(e)
                        if matches!(
                            e.to_string().as_str(),
                            "AUTH_DISABLED"
                                | "AUTH_UNEXPECTED"
                                | "SERVICE_MISMATCH"
                                | "AUTH_REJECTED"
                        ) =>
                    {
                        return Err(e)
                    }
                    _ => {}
                }
            }
            thread::sleep(Duration::from_secs(1));
        }
        bail!("READY_TIMEOUT")
    }

    pub fn launch_mt(&self, p: &Paths) -> Result<()> {
        let t = &self.settings.translation;
        let u = Unit::read(UNIT)?;
        ensure!(
            t.enabled && u.active_state == "active" && self.ready(p, &u.invocation),
            "PROXY_DISABLED_OR_NOT_READY"
        );
        self.verify()?;
        self.check_health(&u.invocation)?;
        let cfg = mt::Config {
            host: t.host.clone(),
            port: t.port,
            model: self.alias.clone(),
            credential: self.credential.clone(),
            upstream: format!("http://127.0.0.1:{}", self.port()),
        };
        // Run the native proxy in-process; the service main process is the server.
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        rt.block_on(mt::serve(cfg))
    }
}

fn invocation() -> Result<String> {
    env::var("INVOCATION_ID").context("SYSTEMD_ONLY")
}
fn run_dir(p: &Paths, run: &str) -> Result<PathBuf> {
    ensure!(
        run.len() == 32 && run.bytes().all(|c| c.is_ascii_hexdigit()),
        "INVALID_INVOCATION"
    );
    Ok(p.runtime()?.join("runs").join(run))
}

pub fn cleanup(p: &Paths) -> Result<()> {
    let dir = run_dir(p, &invocation()?)?;
    if dir.exists() {
        fs::remove_dir_all(dir)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};
    #[test]
    fn credential_values_and_file_safety() -> Result<()> {
        let d = tempfile::tempdir()?;
        fs::set_permissions(d.path(), fs::Permissions::from_mode(0o700))?;
        let path = d.path().join("key-file");
        let name = path.to_str().unwrap();
        for key in [
            "",
            "key",
            "KEY",
            "none",
            "NoNe",
            "changeme",
            "ChangeMe",
            "fixture-only",
        ] {
            for eol in ["", "\n", "\r\n"] {
                atomic(&path, format!("{key}{eol}").as_bytes())?;
                assert_eq!(secret(name)?, key);
            }
        }
        for bad in [
            "secret\nother",
            "two,keys",
            " ",
            "\n\n",
            "x\r\nother",
            "a\0b",
        ] {
            atomic(&path, bad.as_bytes())?;
            assert!(secret(name).is_err());
        }
        atomic(&path, b"fixture-only\n")?;
        assert_eq!(secret(name)?, "fixture-only");
        let link = d.path().join("link");
        symlink(&path, &link)?;
        assert!(secret(link.to_str().unwrap()).is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
        assert!(secret(name).is_err());
        Ok(())
    }
}

#[cfg(test)]
mod local_contract {
    use super::*;

    #[test]
    #[ignore = "requires local Basalt and Strata checkouts and the Strata venv"]
    fn installed_engine_handlers() -> Result<()> {
        let root = PathBuf::from(env::var("HOME")?).join("Project");
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/engine_contract.py");
        for (adapter, dir) in [("basalt-v1", "basalt"), ("strata-v1", "Strata/terminal")] {
            let output = Command::new(root.join("Strata/.venv/bin/python"))
                .arg("-B")
                .arg(&script)
                .args([adapter, METRICS_PATH])
                .env("PYTHONPATH", root.join(dir))
                .current_dir(root.join(dir))
                .output()?;
            ensure!(
                output.status.success(),
                "{adapter} {}",
                String::from_utf8_lossy(&output.stderr)
            );
            let result: Value = serde_json::from_slice(&output.stdout)?;
            let alias = "loqpal-fixture";
            core::health(adapter, &result["health"], alias, 262144, true)?;
            assert!(core::listed(&result["models"], alias));
            let m = core::metrics(adapter, alias, result["report"].as_str().unwrap());
            assert_eq!(m.running_requests, Some(1));
            assert_eq!(m.queued_requests, Some(2));
            assert_eq!(m.decode_tok_s, Some(12.5));
            assert_eq!(m.prefill_tok_s, Some(31.5));
            assert_eq!(m.busy(), Some(true));
            println!("{adapter} health, auth, model and metrics OK");
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires the sample model files and both server parsers"]
    fn configured_launch_arguments() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut p = Paths::fixture(dir.path());
        p.home = env::var("HOME")?;
        initialize(
            &p,
            &Init {
                with_strata: true,
                with_translation: true,
                ..Default::default()
            },
        )?;
        let cfg = p.load()?;
        assert!(cfg.settings.server.allow_lan && cfg.settings.translation.enabled);
        assert_eq!(cfg.settings.server.host, "0.0.0.0");
        assert_eq!(cfg.settings.translation.host, "0.0.0.0");
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/launch_contract.py");
        let mut count = 0;
        for model in &cfg.reg.models {
            for ctx in cfg.reg.contexts.iter().filter(|c| model.supports(&c.id)) {
                let selection = Selection {
                    model: model.id.clone(),
                    context: ctx.id.clone(),
                };
                for key in ["fixture-only-6594", "key", "NoNe", "changeme", ""] {
                    atomic(&p.cfg.join("apikey"), key.as_bytes())?;
                    let mut plan = Plan::build(&p, &cfg, &selection)?;
                    if key.is_empty() {
                        assert_eq!(plan.verify().unwrap_err().to_string(), "LAN_AUTH_REQUIRED");
                        plan.settings.server.host = "127.0.0.1".into();
                        assert_eq!(plan.verify().unwrap_err().to_string(), "LAN_AUTH_REQUIRED");
                        plan.settings.translation.host = "127.0.0.1".into();
                        plan.settings.server.allow_lan = false;
                    }
                    plan.verify()?;
                    let sandbox = dir.path().join(format!("slot-{count}"));
                    let command = plan.engine_command(&sandbox)?;
                    let output = Command::new(&plan.settings.translation.python)
                        .arg("-B")
                        .arg(&script)
                        .arg(p.cfg.join("apikey"))
                        .arg(&plan.adapter)
                        .arg(command.get_program())
                        .arg(&plan.alias)
                        .arg(plan.tokens.to_string())
                        .args(command.get_args())
                        .env_remove("STRATA_API_KEY")
                        .env_remove("STRATA_TELEMETRY_KEY")
                        .current_dir(&plan.cwd)
                        .env("PYTHONPATH", &plan.cwd)
                        .env("HOME", dir.path())
                        .output()?;
                    ensure!(
                        output.status.success(),
                        "{} {} {}",
                        model.id,
                        ctx.id,
                        String::from_utf8_lossy(&output.stderr)
                    );
                    println!("{} {} arguments OK", model.id, ctx.id);
                }
                count += 1;
            }
        }
        assert_eq!(count, 4);
        Ok(())
    }
}
