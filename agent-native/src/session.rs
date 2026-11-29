//! Session and stream state shared between the socket event loop, the capture
//! task and input handling.
//!
//! agent.js keeps these in module-level `let`s; the Rust capture loop runs on
//! its own task, so the same fields live behind atomics (and one mutex for the
//! current monitor, which is not a scalar).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::capture::MonitorInfo;

#[derive(Clone)]
pub struct SessionState {
    attached: Arc<AtomicBool>,
    consented: Arc<AtomicBool>,
    enabled: Arc<AtomicBool>,
    workforce: Arc<AtomicBool>,
    session_id: Arc<Mutex<Option<String>>>,
    fps: Arc<AtomicU32>,
    quality: Arc<AtomicU32>,
    max_width: Arc<AtomicU32>,
    /// Bumped whenever capture must deliver a fresh frame regardless of change
    /// detection (stream start, monitor switch, resume).
    reset: Arc<AtomicU64>,
    monitor: Arc<Mutex<MonitorInfo>>,
}

impl SessionState {
    pub fn new(monitor: MonitorInfo, fps: u32, quality: u32, max_width: u32) -> Self {
        Self {
            attached: Arc::new(AtomicBool::new(false)),
            consented: Arc::new(AtomicBool::new(false)),
            enabled: Arc::new(AtomicBool::new(false)),
            workforce: Arc::new(AtomicBool::new(false)),
            session_id: Arc::new(Mutex::new(None)),
            fps: Arc::new(AtomicU32::new(fps)),
            quality: Arc::new(AtomicU32::new(quality)),
            max_width: Arc::new(AtomicU32::new(max_width)),
            reset: Arc::new(AtomicU64::new(0)),
            monitor: Arc::new(Mutex::new(monitor)),
        }
    }

    /// Capture may run: session attached, consent granted and the viewer has
    /// enabled the stream. The capture task additionally checks transport
    /// connectivity.
    pub fn should_stream(&self) -> bool {
        self.is_attached() && self.is_consented() && self.is_enabled()
    }

    pub fn is_attached(&self) -> bool {
        self.attached.load(Ordering::SeqCst)
    }

    pub fn set_attached(&self, v: bool) {
        self.attached.store(v, Ordering::SeqCst);
    }

    pub fn is_consented(&self) -> bool {
        self.consented.load(Ordering::SeqCst)
    }

    pub fn set_consented(&self, v: bool) {
        self.consented.store(v, Ordering::SeqCst);
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::SeqCst)
    }

    pub fn set_enabled(&self, v: bool) {
        self.enabled.store(v, Ordering::SeqCst);
    }

    pub fn is_workforce(&self) -> bool {
        self.workforce.load(Ordering::SeqCst)
    }

    pub fn set_workforce(&self, v: bool) {
        self.workforce.store(v, Ordering::SeqCst);
    }

    pub fn session_id(&self) -> Option<String> {
        self.session_id
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn set_session_id(&self, id: Option<String>) {
        *self.session_id.lock().unwrap_or_else(|e| e.into_inner()) = id;
    }

    pub fn set_fps(&self, v: u32) {
        if v > 0 {
            self.fps.store(v, Ordering::SeqCst);
        }
    }

    pub fn set_quality(&self, v: u32) {
        if v > 0 {
            self.quality.store(v, Ordering::SeqCst);
        }
    }

    pub fn set_max_width(&self, v: u32) {
        if v > 0 {
            self.max_width.store(v, Ordering::SeqCst);
        }
    }

    /// Current capture source and stream settings, read atomically enough for
    /// one frame (agent.js reads the same globals per loop iteration).
    pub fn snapshot(&self) -> (MonitorInfo, u32, u32, u32) {
        let monitor = self
            .monitor
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        (
            monitor,
            self.fps.load(Ordering::SeqCst),
            self.quality.load(Ordering::SeqCst),
            self.max_width.load(Ordering::SeqCst),
        )
    }

    /// The display currently being captured — input mapping is locked to it
    /// (agent.js `input.setMonitor(currentMonitor)`).
    pub fn monitor(&self) -> MonitorInfo {
        self.monitor
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn set_monitor(&self, monitor: MonitorInfo) {
        *self.monitor.lock().unwrap_or_else(|e| e.into_inner()) = monitor;
        self.request_reset();
    }

    pub fn request_reset(&self) {
        self.reset.fetch_add(1, Ordering::SeqCst);
    }

    pub fn reset_generation(&self) -> u64 {
        self.reset.load(Ordering::SeqCst)
    }

    /// Drop the session but keep the stream settings (agent.js keeps `fps`,
    /// `quality`, `maxWidth` across sessions).
    pub fn end_session(&self) {
        self.set_attached(false);
        self.set_consented(false);
        self.set_enabled(false);
        self.set_workforce(false);
        self.set_session_id(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor() -> MonitorInfo {
        MonitorInfo {
            id: "0".into(),
            name: "Display1".into(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            primary: true,
            virtual_screen: false,
        }
    }

    #[test]
    fn streaming_requires_attach_consent_and_viewer() {
        let s = SessionState::new(monitor(), 8, 60, 1600);
        assert!(!s.should_stream());
        s.set_attached(true);
        assert!(!s.should_stream());
        s.set_consented(true);
        assert!(!s.should_stream());
        s.set_enabled(true);
        assert!(s.should_stream());
        s.set_consented(false);
        assert!(!s.should_stream());
    }

    #[test]
    fn monitor_switch_bumps_reset_generation() {
        let s = SessionState::new(monitor(), 8, 60, 1600);
        let g = s.reset_generation();
        let mut second = monitor();
        second.id = "1".into();
        s.set_monitor(second);
        assert!(s.reset_generation() > g);
        assert_eq!(s.snapshot().0.id, "1");
    }

    #[test]
    fn end_session_keeps_stream_settings() {
        let s = SessionState::new(monitor(), 8, 60, 1600);
        s.set_attached(true);
        s.set_consented(true);
        s.set_enabled(true);
        s.set_fps(12);
        s.end_session();
        assert!(!s.should_stream());
        let (_, fps, quality, max_width) = s.snapshot();
        assert_eq!((fps, quality, max_width), (12, 60, 1600));
    }
}
