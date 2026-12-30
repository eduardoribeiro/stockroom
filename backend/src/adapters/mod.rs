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

#[derive(Clone, Copy, Debug)]
pub enum Command { Pause, Resume, Cancel }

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
}

impl AdapterManager {
    pub fn new() -> Self { Self { sink: EventSink::new(1024), handles: Default::default() } }

    /// Build the adapter for a machine row's `adapter_kind` + `connection`.
    pub fn build(kind: &str, connection: &serde_json::Value) -> Option<Arc<dyn PrinterAdapter>> {
        match kind {
            "mock" => Some(Arc::new(mock::MockAdapter)),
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
        self.sink.forget(machine_id);
    }

    pub fn start(&self, machine_id: String, adapter: Arc<dyn PrinterAdapter>) {
        self.stop(&machine_id);
        let h = self.spawn(machine_id.clone(), adapter);
        self.handles.lock().unwrap().insert(machine_id, h);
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
