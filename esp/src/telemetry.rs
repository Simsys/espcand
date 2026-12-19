//! Shared telemetry state; never hold the RefCell borrow across an await.
use core::cell::RefCell;
use corelib::{mqtt_config::MqttConfig, telemetry::Engine};
use embassy_sync::blocking_mutex::{raw::NoopRawMutex, Mutex};
pub struct Telemetry(Mutex<NoopRawMutex, RefCell<Engine>>);
impl Telemetry {
    pub fn new() -> Self { Self(Mutex::new(RefCell::new(Engine::default()))) }
    pub fn with<R>(&self, f: impl FnOnce(&mut Engine) -> R) -> R {
        self.0.lock(|cell| f(&mut *cell.borrow_mut()))
    }
    pub fn configure(&self, cfg: &MqttConfig) {
        self.with(|e| e.configure(cfg.mode,cfg.host.own_id,&cfg.points));
    }
}
