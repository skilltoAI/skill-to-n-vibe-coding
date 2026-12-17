//! Only a socket opened by the authenticated outer business channel can admit a session.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};
static PORTS: LazyLock<Mutex<HashMap<u16, bool>>> = LazyLock::new(Default::default);
static SESSIONS: LazyLock<Mutex<HashMap<u64, bool>>> = LazyLock::new(Default::default);
pub struct Admission(u16);
impl Drop for Admission {
    fn drop(&mut self) {
        PORTS.lock().unwrap().remove(&self.0);
    }
}
pub fn grant(port: u16, terminal: bool) -> Admission {
    PORTS.lock().unwrap().insert(port, terminal);
    Admission(port)
}
pub fn register(id: u64, port: u16) {
    if let Some(mode) = PORTS.lock().unwrap().get(&port).copied() {
        SESSIONS.lock().unwrap().insert(id, mode);
    }
}
pub fn consume(id: u64) -> Option<bool> {
    SESSIONS.lock().unwrap().remove(&id)
}
