//! Moonraker (Klipper) adapter — STUB.
//!
//! Planned wiring (Phase 1.5): connect to `ws://{host}:{port}/websocket`, call
//! `printer.objects.subscribe` for `extruder`, `heater_bed`, `heater_generic chamber`,
//! `print_stats`, `virtual_sdcard`, and map notifications to [`CockpitEvent`]s.
//! Creality CFS slot data is exposed via Creality's Klipper extras and will be
//! mapped to [`BayState`].
use async_trait::async_trait;

use super::{AdapterError, Command, EventSink, PrinterAdapter};

#[derive(Clone, Debug)]
pub struct MoonrakerConfig { pub host: String, pub port: u16, pub api_key: Option<String> }

pub struct MoonrakerAdapter { pub config: MoonrakerConfig }

impl MoonrakerAdapter {
    pub fn new(config: MoonrakerConfig) -> Self { Self { config } }
}

#[async_trait]
impl PrinterAdapter for MoonrakerAdapter {
    fn kind(&self) -> &'static str { "moonraker" }
    async fn run(&self, _machine_id: &str, _sink: &EventSink) -> Result<(), AdapterError> {
        Err(AdapterError::NotImplemented("moonraker adapter (planned for Phase 1.5)"))
    }
    async fn send_command(&self, _id: &str, _cmd: Command) -> Result<(), AdapterError> {
        Err(AdapterError::NotImplemented("moonraker commands"))
    }
}
