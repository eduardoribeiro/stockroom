//! Printer adapters: translate vendor protocols into normalized [`CockpitEvent`]s.
pub mod events;
pub mod mock;
pub mod moonraker;

use std::{collections::HashMap, sync::{Arc, RwLock}, time::Duration};

use async_trait::async_trait;
use tokio::sync::broadcast;

pub use events::*;

#[derive(Debug, thiserror::Error)]
pub enum AdapterError {
    #[error("not implemented: {0}")]
    NotImplemented(&'static str),
    #[error("connection failed: {0}")]
    Connection(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Command { Pause, Resume, Cancel }

impl Command {
    /// Job states (as in [`JobProgress::state`]) in which this command makes sense.
    pub fn allowed_in(self, job_state: &str) -> bool {
        match self {
            Command::Pause => job_state == "running",
            Command::Resume => job_state == "paused",
            Command::Cancel => matches!(job_state, "running" | "paused"),
        }
    }
}

/// Minimum time between two commands to the same machine. Some printers (SparkX i7) take about a
/// minute to act on pause/resume and never answer, and a second command meanwhile is unsafe.
pub const COMMAND_COOLDOWN: Duration = Duration::from_secs(10);

#[derive(Debug, thiserror::Error)]
pub enum CommandError {
    #[error("unknown machine or adapter not running")]
    NoAdapter,
    #[error("no job is in a state where {0:?} applies")]
    NotApplicable(Command),
    #[error("another command was sent {0} s ago; wait before sending the next")]
    TooSoon(u64),
    #[error(transparent)]
    Adapter(#[from] AdapterError),
}

/// Publishes events to all websocket subscribers and remembers the latest of
/// each kind per machine so new subscribers get an immediate snapshot.
#[derive(Clone)]
pub struct EventSink {
    tx: broadcast::Sender<CockpitEvent>,
    latest: Arc<RwLock<HashMap<(String, &'static str), CockpitEvent>>>,
}

impl EventSink {
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity);
        Self { tx, latest: Default::default() }
    }
    pub fn emit(&self, ev: CockpitEvent) {
        self.latest.write().unwrap().insert((ev.machine_id().to_owned(), ev.kind()), ev.clone());
        let _ = self.tx.send(ev); // no subscribers is fine
    }
    pub fn forget(&self, machine_id: &str) {
        self.latest.write().unwrap().retain(|(m, _), _| m != machine_id);
    }
    pub fn subscribe(&self) -> broadcast::Receiver<CockpitEvent> { self.tx.subscribe() }
    pub fn snapshot(&self, machine_id: Option<&str>) -> Vec<CockpitEvent> {
        let mut v: Vec<_> = self.latest.read().unwrap().values()
            .filter(|e| machine_id.is_none_or(|m| e.machine_id() == m)).cloned().collect();
        v.sort_by(|a, b| (a.machine_id(), a.kind()).cmp(&(b.machine_id(), b.kind())));
        v
    }
}

#[async_trait]
pub trait PrinterAdapter: Send + Sync {
    fn kind(&self) -> &'static str;
    /// Long-running: connect, poll/subscribe, and emit events until an error occurs
    /// (the manager restarts it with backoff) or the task is dropped.
    async fn run(&self, machine_id: &str, sink: &EventSink) -> Result<(), AdapterError>;
    async fn send_command(&self, _machine_id: &str, _cmd: Command) -> Result<(), AdapterError> {
        Err(AdapterError::NotImplemented("send_command"))
    }
}

/// Spawns one supervised task per machine.
#[derive(Clone)]
pub struct AdapterManager {
    pub sink: EventSink,
    handles: Arc<std::sync::Mutex<HashMap<String, tokio::task::JoinHandle<()>>>>,
    adapters: Arc<std::sync::Mutex<HashMap<String, Arc<dyn PrinterAdapter>>>>,
    last_command: Arc<std::sync::Mutex<HashMap<String, tokio::time::Instant>>>,
    cooldown: Duration,
}

impl AdapterManager {
    pub fn new() -> Self { Self { sink: EventSink::new(1024), handles: Default::default(), adapters: Default::default(), last_command: Default::default(), cooldown: COMMAND_COOLDOWN } }

    pub fn with_cooldown(mut self, cooldown: Duration) -> Self { self.cooldown = cooldown; self }

    /// Build the adapter for a machine row's `adapter_kind` + `connection`.
    pub fn build(kind: &str, connection: &serde_json::Value) -> Option<Arc<dyn PrinterAdapter>> {
        match kind {
            "mock" => Some(Arc::new(mock::MockAdapter::default())),
            "moonraker" => Some(Arc::new(moonraker::MoonrakerAdapter::new(moonraker::MoonrakerConfig {
                host: connection.get("host").and_then(|v| v.as_str()).unwrap_or("localhost").to_owned(),
                port: connection.get("port").and_then(|v| v.as_u64()).unwrap_or(7125) as u16,
                api_key: connection.get("api_key").and_then(|v| v.as_str()).map(str::to_owned),
            }))),
            _ => None,
        }
    }

    pub fn stop(&self, machine_id: &str) {
        if let Some(h) = self.handles.lock().unwrap().remove(machine_id) { h.abort(); }
        self.adapters.lock().unwrap().remove(machine_id);
        self.last_command.lock().unwrap().remove(machine_id);
        self.sink.forget(machine_id);
    }

    pub fn start(&self, machine_id: String, adapter: Arc<dyn PrinterAdapter>) {
        self.stop(&machine_id);
        self.adapters.lock().unwrap().insert(machine_id.clone(), adapter.clone());
        let h = self.spawn(machine_id.clone(), adapter);
        self.handles.lock().unwrap().insert(machine_id, h);
    }

    /// Validate against the machine's current job state, apply the cooldown, then hand the command to its adapter.
    /// Returns once the command is *queued*; the printer's own state change arrives later as events.
    pub async fn command(&self, machine_id: &str, cmd: Command) -> Result<(), CommandError> {
        let adapter = self.adapters.lock().unwrap().get(machine_id).cloned().ok_or(CommandError::NoAdapter)?;
        let job_state = self.sink.snapshot(Some(machine_id)).into_iter().find_map(|e| match e { CockpitEvent::JobProgress(j) => Some(j.state), _ => None });
        if !job_state.as_deref().is_some_and(|s| cmd.allowed_in(s)) { return Err(CommandError::NotApplicable(cmd)); }
        {
            let mut last = self.last_command.lock().unwrap();
            if let Some(t) = last.get(machine_id) {
                if t.elapsed() < self.cooldown { return Err(CommandError::TooSoon(t.elapsed().as_secs())); }
            }
            last.insert(machine_id.to_owned(), tokio::time::Instant::now());
        }
        if let Err(e) = adapter.send_command(machine_id, cmd).await {
            self.last_command.lock().unwrap().remove(machine_id); // nothing was sent: do not block a retry
            return Err(e.into());
        }
        tracing::info!(machine = machine_id, ?cmd, "command sent");
        Ok(())
    }

    fn spawn(&self, machine_id: String, adapter: Arc<dyn PrinterAdapter>) -> tokio::task::JoinHandle<()> {
        let sink = self.sink.clone();
        tokio::spawn(async move {
            let mut backoff = Duration::from_secs(1);
            loop {
                sink.emit(CockpitEvent::Connection(ConnectionEvent {
                    machine_id: machine_id.clone(), status: ConnectionStatus::Connecting, message: None, ts: now(),
                }));
                let started = tokio::time::Instant::now();
                let res = adapter.run(&machine_id, &sink).await;
                if started.elapsed() > Duration::from_secs(60) { backoff = Duration::from_secs(1); } // it was healthy for a while
                let msg = match &res { Ok(()) => "adapter exited".to_owned(), Err(e) => e.to_string() };
                tracing::warn!(machine = %machine_id, kind = adapter.kind(), "adapter stopped: {msg}");
                sink.emit(CockpitEvent::Connection(ConnectionEvent {
                    machine_id: machine_id.clone(), status: ConnectionStatus::Disconnected, message: Some(msg), ts: now(),
                }));
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(Duration::from_secs(30));
            }
        })
    }
}

impl Default for AdapterManager { fn default() -> Self { Self::new() } }
