use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use tauri::Emitter;

type Key = (String, String);
static ACTIVE: Mutex<BTreeMap<Key, Arc<AtomicBool>>> = Mutex::new(BTreeMap::new());

pub(super) struct Job {
    key: Key,
    flag: Arc<AtomicBool>,
}

#[derive(Clone, Serialize)]
struct Progress<'a> {
    id: &'a str,
    stage: &'a str,
    done: usize,
    total: usize,
}

impl Job {
    pub fn start(page: &str, id: String) -> Result<Arc<Self>, String> {
        if id.is_empty() || id.len() > 128 || id.chars().any(char::is_control) {
            return Err("Invalid search request".into());
        }
        let key = (page.to_owned(), id);
        let mut jobs = ACTIVE.lock().map_err(|_| "Search unavailable")?;
        if jobs.contains_key(&key) || jobs.len() >= 16 {
            return Err("Another search is still running".into());
        }
        let flag = Arc::new(AtomicBool::new(false));
        jobs.insert(key.clone(), flag.clone());
        Ok(Arc::new(Self { key, flag }))
    }
    pub fn cancel(page: String, id: String) -> Result<(), String> {
        if let Some(flag) = ACTIVE
            .lock()
            .map_err(|_| "Search unavailable")?
            .get(&(page, id))
        {
            flag.store(true, Ordering::Release);
        }
        Ok(())
    }
    pub fn active(&self) -> bool {
        !self.flag.load(Ordering::Acquire)
    }
    pub fn check(&self) -> Result<(), String> {
        self.active()
            .then_some(())
            .ok_or_else(|| "Search cancelled".to_owned())
    }
    pub async fn stopped(&self) {
        while self.active() {
            tokio::time::sleep(std::time::Duration::from_millis(75)).await;
        }
    }
    pub fn progress<R: tauri::Runtime>(
        &self,
        webview: &tauri::Webview<R>,
        stage: &str,
        done: usize,
        total: usize,
    ) -> bool {
        if self.active() && (done == total || done % 16 == 0) {
            let _ = webview.emit_to(
                tauri::EventTarget::webview(webview.label()),
                "workspace-index-progress",
                Progress {
                    id: &self.key.1,
                    stage,
                    done,
                    total,
                },
            );
        }
        self.active()
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        if let Ok(mut jobs) = ACTIVE.lock() {
            jobs.remove(&self.key);
        }
    }
}
