//! In-memory file staging for transfers (M5). Holds chunks between the socket
//! event loop and the disk writer so large transfers never block the runtime.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct FileStore {
    inner: Arc<Mutex<HashMap<String, Vec<u8>>>>,
}

impl Default for FileStore {
    fn default() -> Self {
        Self::new()
    }
}

impl FileStore {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(HashMap::new())),
        }
    }
    pub fn put(&self, id: &str, data: Vec<u8>) {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.to_string(), data);
    }
    pub fn get(&self, id: &str) -> Option<Vec<u8>> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned()
    }
    pub fn take(&self, id: &str) -> Option<Vec<u8>> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id)
    }
    pub fn len(&self) -> usize {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn put_get_take_round_trip() {
        let store = FileStore::new();
        assert!(store.is_empty());
        store.put("a", vec![1, 2, 3]);
        assert_eq!(store.get("a"), Some(vec![1, 2, 3]));
        assert_eq!(store.len(), 1);
        assert_eq!(store.take("a"), Some(vec![1, 2, 3]));
        assert!(store.is_empty());
        assert_eq!(store.take("a"), None);
    }
}
