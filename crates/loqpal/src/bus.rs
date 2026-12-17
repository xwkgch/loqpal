use crate::{
    control::{self, Request, Sender, Shared, View},
    storage::{id, Paths},
};
use anyhow::{bail, ensure, Result};
use ksni::TrayMethods;
use serde_json::{json, Value};
use std::sync::{mpsc, Arc, RwLock};
use tokio::sync::{oneshot, watch};
use zbus::{connection::Builder, object_server::SignalEmitter, Connection};

pub const NAME: &str = "io.github.gch.loqpal";
pub const PATH: &str = "/io/github/gch/loqpal";
pub const IFACE: &str = "io.github.gch.loqpal.Control2";

#[derive(Clone)]
struct Service {
    view: Shared,
    snapshot: watch::Receiver<String>,
    tx: Sender,
}

#[zbus::interface(name = "io.github.gch.loqpal.Control2")]
impl Service {
    fn get_snapshot(&self) -> String {
        self.snapshot.borrow().clone()
    }
    fn get_catalog(&self) -> String {
        self.view.read().unwrap().catalog.to_string()
    }
    fn get_scene(&self) -> String {
        self.view.read().unwrap().scene.to_string()
    }
    fn get_operation(&self, id: &str) -> String {
        self.view
            .read()
            .unwrap()
            .results
            .iter()
            .find(|r| r["operationId"] == id)
            .map(Value::to_string)
            .unwrap_or_else(|| json!({"ok":false,"code":"NOT_FOUND"}).to_string())
    }
    async fn submit(&self, data: &str) -> String {
        let request = if data.len() <= 4096 {
            serde_json::from_str::<Request>(data).ok()
        } else {
            None
        };
        let Some(request) = request else {
            return json!({"ok":false,"code":"INVALID_REQUEST"}).to_string();
        };
        let (tx, rx) = oneshot::channel();
        if self.tx.try_send((request, tx)).is_err() {
            return json!({"ok":false,"code":"OP_IN_PROGRESS"}).to_string();
        }
        rx.await
            .unwrap_or_else(|_| json!({"ok":false,"code":"BACKEND_UNAVAILABLE"}))
            .to_string()
    }
    #[zbus(signal)]
    async fn changed(emitter: &SignalEmitter<'_>, snapshot: &str) -> zbus::Result<()>;
}

struct Tray {
    tx: Sender,
    phase: String,
    revision: u64,
}
impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "loqpal".into()
    }
    fn title(&self) -> String {
        format!("loqpal · {}", self.phase)
    }
    fn icon_name(&self) -> String {
        match self.phase.as_str() {
            "ready" => "emblem-default",
            "starting" | "stopping" => "appointment-soon",
            "stopped" => "media-playback-stop",
            _ => "dialog-warning",
        }
        .into()
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        let phase = self.phase.clone();
        let rev = self.revision;
        let command = if matches!(phase.as_str(), "ready" | "unhealthy" | "starting") {
            "off"
        } else {
            "on"
        };
        vec![
            ksni::menu::StandardItem::<Self> {
                label: format!("loqpal · {phase}"),
                enabled: false,
                ..Default::default()
            }
            .into(),
            ksni::menu::StandardItem::<Self> {
                label: if command == "off" {
                    "停止推理".into()
                } else {
                    "启动推理".into()
                },
                enabled: !matches!(phase.as_str(), "unknown" | "stopping" | "conflict"),
                activate: Box::new(move |tray| {
                    let (tx, _) = oneshot::channel();
                    let _ = tray.tx.try_send((
                        Request {
                            request_id: id(),
                            expected_revision: rev,
                            command: command.into(),
                            kind: String::new(),
                            id: String::new(),
                            policy: String::new(),
                            interrupt: false,
                        },
                        tx,
                    ));
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

async fn tray(tx: Sender, mut snapshots: watch::Receiver<String>) {
    let Ok(handle) = (Tray {
        tx,
        phase: "unknown".into(),
        revision: 0,
    })
    .spawn()
    .await
    else {
        return;
    };
    loop {
        let snap: Value = serde_json::from_str(&snapshots.borrow()).unwrap_or_default();
        let phase = snap["phase"].as_str().unwrap_or("unknown").to_owned();
        let rev = snap["revision"].as_u64().unwrap_or(0);
        handle
            .update(move |t| {
                t.phase = phase;
                t.revision = rev;
            })
            .await;
        if snapshots.changed().await.is_err() {
            break;
        }
    }
}

pub async fn serve(p: Paths, no_tray: bool) -> Result<()> {
    let (tx, rx) = mpsc::sync_channel(8);
    let (out, mut snapshots) = watch::channel(String::new());
    let view = Arc::new(RwLock::new(View {
        catalog: Value::Null,
        scene: Value::Null,
        results: vec![],
    }));
    let shared = view.clone();
    let (finished, mut done) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = finished.send(control::worker(p, shared, out, rx));
    });
    if snapshots.changed().await.is_err() {
        return done.await?;
    }
    let service = Service {
        view,
        tx: tx.clone(),
        snapshot: snapshots.clone(),
    };
    let connection = Builder::session()?
        .name(NAME)?
        .serve_at(PATH, service)?
        .build()
        .await?;
    if !no_tray {
        tokio::spawn(tray(tx, snapshots.clone()));
    }
    let emitter = SignalEmitter::new(&connection, PATH)?;
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    loop {
        tokio::select! {
            _=tokio::signal::ctrl_c()=>return Ok(()),
            _=terminate.recv()=>return Ok(()),
            result=&mut done=>return result?,
            changed=snapshots.changed()=>{
                if changed.is_err(){return done.await?}
                let data=snapshots.borrow_and_update().clone();
                Service::changed(&emitter,&data).await?;
            }
        }
    }
}

pub async fn call(conn: &Connection, method: &str, input: Option<&str>) -> Result<Value> {
    let dest = Some(NAME);
    let reply = match input {
        Some(arg) => {
            conn.call_method(dest, PATH, Some(IFACE), method, &(arg,))
                .await?
        }
        None => {
            conn.call_method(dest, PATH, Some(IFACE), method, &())
                .await?
        }
    };
    let raw: String = reply.body().deserialize()?;
    ensure!(raw.len() <= 4 * 1024 * 1024, "INVALID_RESPONSE");
    Ok(serde_json::from_str(raw.as_str())?)
}

pub async fn stream(conn: &Connection) -> Result<()> {
    use futures_util::StreamExt;
    let proxy = zbus::Proxy::new(conn, NAME, PATH, IFACE).await?;
    let mut changes = proxy.receive_signal("Changed").await?;
    let mut last = call(conn, "GetSnapshot", None).await?;
    println!("{last}");
    loop {
        let raw =
            match tokio::time::timeout(std::time::Duration::from_secs(35), changes.next()).await {
                Ok(Some(msg)) => msg.body().deserialize::<String>()?,
                Ok(None) => bail!("BACKEND_UNAVAILABLE"),
                Err(_) => call(conn, "GetSnapshot", None).await?.to_string(),
            };
        let next: Value = serde_json::from_str(raw.as_str())?;
        ensure!(last["epoch"] == next["epoch"], "BACKEND_RESTARTED");
        if next["seq"].as_u64() > last["seq"].as_u64() {
            println!("{next}");
            last = next;
        }
    }
}

#[cfg(test)]
pub async fn channel_pair(
    view: Shared,
    snapshot: watch::Receiver<String>,
    tx: Sender,
) -> Result<(Connection, Connection)> {
    let guid = zbus::Guid::generate();
    let (server, client) = zbus::connection::socket::Channel::pair();
    let service = Service { view, snapshot, tx };
    let server = Builder::authenticated_socket(server, guid.clone())?
        .p2p()
        .serve_at(PATH, service)?
        .build()
        .await?;
    let client = Builder::authenticated_socket(client, guid)?
        .p2p()
        .build()
        .await?;
    Ok((server, client))
}
