//! Only a socket opened by the authenticated outer business channel can admit a session.
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};
#[derive(Clone, Copy, Debug, Default)]
pub struct ClipboardPolicy {
    pub direct: bool,
    pub download: bool,
    pub upload: bool,
    pub extended: bool,
}
impl ClipboardPolicy {
    pub fn limit(self) -> Option<u64> {
        if !self.extended {
            Some(0)
        } else if self.direct {
            None
        } else {
            Some(80 << 20)
        }
    }
}
type Link = (bool, Arc<AtomicU64>, ClipboardPolicy);
static PORTS: LazyLock<Mutex<HashMap<u16, Link>>> = LazyLock::new(Default::default);
static SESSIONS: LazyLock<Mutex<HashMap<u64, (bool, ClipboardPolicy)>>> =
    LazyLock::new(Default::default);
pub struct Admission(u16);
impl Drop for Admission {
    fn drop(&mut self) {
        PORTS.lock().unwrap().remove(&self.0);
    }
}
pub fn grant(port: u16, terminal: bool) -> Admission {
    grant_tracked(port, terminal, Arc::default())
}
pub fn grant_tracked(port: u16, terminal: bool, session: Arc<AtomicU64>) -> Admission {
    grant_policy(port, terminal, session, ClipboardPolicy::default())
}
pub fn policy(port: u16) -> Option<ClipboardPolicy> {
    PORTS.lock().unwrap().get(&port).map(|s| s.2)
}
pub fn grant_policy(
    port: u16,
    terminal: bool,
    session: Arc<AtomicU64>,
    policy: ClipboardPolicy,
) -> Admission {
    PORTS
        .lock()
        .unwrap()
        .insert(port, (terminal, session, policy));
    Admission(port)
}
pub fn register(id: u64, port: u16) {
    if let Some((mode, live, policy)) = PORTS.lock().unwrap().get(&port).cloned() {
        live.store(id, Ordering::Release);
        SESSIONS.lock().unwrap().insert(id, (mode, policy));
    }
}
pub fn consume(id: u64) -> Option<bool> {
    take(id).map(|v| v.0)
}
pub fn take(id: u64) -> Option<(bool, ClipboardPolicy)> {
    SESSIONS.lock().unwrap().remove(&id)
}

pub fn legacy(port: u16) {
    if let Some(link) = PORTS.lock().unwrap().get_mut(&port) {
        link.2 = ClipboardPolicy::default();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clipboard_route_bound_to_admission() {
        let policy = ClipboardPolicy {
            direct: true,
            extended: true,
            ..Default::default()
        };
        assert_eq!(policy.limit(), None);
        assert_eq!(
            ClipboardPolicy {
                direct: false,
                ..policy
            }
            .limit(),
            Some(83_886_080)
        );
        let guard = grant_policy(61234, false, Arc::default(), policy);
        register(456789, 61234);
        assert_eq!(take(456789).unwrap().1.limit(), None);
        assert!(take(456789).is_none());
        legacy(61234);
        assert_eq!(super::policy(61234).unwrap().limit(), Some(0));
        drop(guard);
        assert!(super::policy(61234).is_none());
    }
}
