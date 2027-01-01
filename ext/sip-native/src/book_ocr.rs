//! [INPUT]: macOS Vision OCR C ABI (`sip_macos_ocr_pdf_page`) and SipState `book_db` file paths.
//! [OUTPUT]: `ocr_pdf_page` with incremental LRU cache (120 pages), 2-slot Vision semaphore, in-flight `(file_path, page)` singleflight dedup, and non-blocking next-page prefetch for scanned PDFs.
//! [POS]: Shared OCR backend exposed via loopback `GET /ocr` in `book_server.rs` and `POST /books/ocr-page` in `router.rs`.
//! [PROTOCOL]: Update this header on change, then check AGENTS.md
use crate::state::SipState;
use anyhow::{Result, anyhow};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use tokio::sync::{Semaphore, watch};

const MAX_OCR_CACHE_PAGES: usize = 120;

#[derive(Default)]
struct OcrCache {
    next_stamp: u64,
    entries: HashMap<(String, usize), (u64, Value)>,
}

impl OcrCache {
    fn get(&mut self, book_id: &str, page_num: usize) -> Option<Value> {
        let key = (book_id.to_string(), page_num);
        if let Some((stamp, val)) = self.entries.get_mut(&key) {
            self.next_stamp = self.next_stamp.wrapping_add(1);
            *stamp = self.next_stamp;
            return Some(val.clone());
        }
        None
    }

    fn put(&mut self, book_id: &str, page_num: usize, val: Value) {
        let key = (book_id.to_string(), page_num);
        self.next_stamp = self.next_stamp.wrapping_add(1);
        let stamp = self.next_stamp;
        if let Some(slot) = self.entries.get_mut(&key) {
            *slot = (stamp, val);
            return;
        }
        if self.entries.len() >= MAX_OCR_CACHE_PAGES {
            if let Some(lru_key) = self
                .entries
                .iter()
                .min_by_key(|(_, (s, _))| *s)
                .map(|(k, _)| k.clone())
            {
                self.entries.remove(&lru_key);
            }
        }
        self.entries.insert(key, (stamp, val));
    }

    #[cfg(test)]
    fn contains(&self, book_id: &str, page_num: usize) -> bool {
        self.entries.contains_key(&(book_id.to_string(), page_num))
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }
}

static OCR_CACHE: LazyLock<Mutex<OcrCache>> = LazyLock::new(|| Mutex::new(OcrCache::default()));
static OCR_SEMAPHORE: Semaphore = Semaphore::const_new(2);
static OCR_IN_FLIGHT: LazyLock<Mutex<HashMap<(String, usize), watch::Receiver<Option<Value>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

struct InFlightGuard {
    key: (String, usize),
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = OCR_IN_FLIGHT.lock() {
            map.remove(&self.key);
        }
    }
}

enum FlightSlot {
    Leader(watch::Sender<Option<Value>>, InFlightGuard),
    Follower(watch::Receiver<Option<Value>>),
}

fn acquire_flight(key: (String, usize)) -> FlightSlot {
    let mut map = OCR_IN_FLIGHT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(rx) = map.get(&key) {
        return FlightSlot::Follower(rx.clone());
    }
    let (tx, rx) = watch::channel(None);
    map.insert(key.clone(), rx);
    FlightSlot::Leader(tx, InFlightGuard { key })
}

async fn run_with_singleflight<F, Fut>(key: (String, usize), work: F) -> Result<Value>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<Value>>,
{
    loop {
        match acquire_flight(key.clone()) {
            FlightSlot::Leader(tx, _guard) => {
                let res = work().await?;
                let _ = tx.send(Some(res.clone()));
                return Ok(res);
            }
            FlightSlot::Follower(mut rx) => {
                if let Some(val) = rx.borrow().clone() {
                    return Ok(val);
                }
                while rx.changed().await.is_ok() {
                    if let Some(val) = rx.borrow().clone() {
                        return Ok(val);
                    }
                }
                // Leader exited without publishing a value (e.g. cancelled); retry as leader.
            }
        }
    }
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn sip_macos_ocr_pdf_page(
        pdf_path_utf8: *const std::ffi::c_char,
        page_index_zero_based: std::ffi::c_int,
        max_dim: std::ffi::c_int,
    ) -> *mut std::ffi::c_char;
    fn sip_free_cstr(ptr: *mut std::ffi::c_char);
}

#[cfg(target_os = "macos")]
fn run_pdf_ocr_sync(pdf_path: &str, page_num: usize, max_dim: i32) -> Value {
    use std::ffi::{CStr, CString};
    if page_num == 0 {
        return json!({ "supported": true, "text": "", "lines": [] });
    }
    let Ok(cpath) = CString::new(pdf_path) else {
        return json!({ "supported": true, "text": "", "lines": [] });
    };
    let raw = unsafe { sip_macos_ocr_pdf_page(cpath.as_ptr(), (page_num - 1) as i32, max_dim) };
    if raw.is_null() {
        return json!({ "supported": true, "text": "", "lines": [] });
    }
    let text = unsafe { CStr::from_ptr(raw).to_string_lossy().into_owned() };
    unsafe { sip_free_cstr(raw) };
    serde_json::from_str::<Value>(&text)
        .unwrap_or_else(|_| json!({ "supported": true, "text": "", "lines": [] }))
}

#[cfg(not(target_os = "macos"))]
fn run_pdf_ocr_sync(_pdf_path: &str, _page_num: usize, _max_dim: i32) -> Value {
    json!({ "supported": false, "text": "", "lines": [] })
}

fn cache_get(book_id: &str, page_num: usize) -> Option<Value> {
    OCR_CACHE
        .lock()
        .ok()
        .and_then(|mut m| m.get(book_id, page_num))
}

fn cache_put(book_id: &str, page_num: usize, val: Value) {
    if let Ok(mut m) = OCR_CACHE.lock() {
        m.put(book_id, page_num, val);
    }
}

pub async fn ocr_pdf_page_by_db(
    book_db: &std::sync::Arc<parking_lot::Mutex<crate::book_db::BookDb>>,
    book_id: &str,
    page_num: usize,
    prefetch_next: bool,
) -> Result<Value> {
    let book = book_db
        .lock()
        .get_book(book_id)?
        .ok_or_else(|| anyhow!("书籍不存在"))?;
    let file_path = book.file_path.clone();
    if let Some(cached) = cache_get(book_id, page_num) {
        if prefetch_next {
            spawn_prefetch(book_id.to_string(), file_path, page_num + 1);
        }
        return Ok(cached);
    }
    let key = (file_path.clone(), page_num);
    let book_id_owned = book_id.to_string();
    let path_for_ocr = file_path.clone();
    let result = run_with_singleflight(key, || async move {
        if let Some(cached) = cache_get(&book_id_owned, page_num) {
            return Ok(cached);
        }
        let _permit = OCR_SEMAPHORE
            .acquire()
            .await
            .map_err(|_| anyhow!("OCR 并发信号量已关闭"))?;
        let val = tokio::task::spawn_blocking(move || run_pdf_ocr_sync(&path_for_ocr, page_num, 1800))
            .await
            .map_err(|e| anyhow!("OCR 任务中断：{e}"))?;
        if val.get("supported").and_then(Value::as_bool) != Some(false) {
            cache_put(&book_id_owned, page_num, val.clone());
        }
        Ok(val)
    })
    .await?;
    if result.get("supported").and_then(Value::as_bool) != Some(false) {
        cache_put(book_id, page_num, result.clone());
    }
    if prefetch_next {
        spawn_prefetch(book_id.to_string(), file_path, page_num + 1);
    }
    Ok(result)
}

pub async fn ocr_pdf_page(
    state: &SipState,
    book_id: &str,
    page_num: usize,
    prefetch_next: bool,
) -> Result<Value> {
    ocr_pdf_page_by_db(&state.book_db, book_id, page_num, prefetch_next).await
}

fn spawn_prefetch(book_id: String, file_path: String, next_page: usize) {
    if next_page == 0 || cache_get(&book_id, next_page).is_some() {
        return;
    }
    tokio::spawn(async move {
        let key = (file_path.clone(), next_page);
        let Ok(permit) = OCR_SEMAPHORE.try_acquire() else {
            return;
        };
        let slot = acquire_flight(key);
        let FlightSlot::Leader(tx, _guard) = slot else {
            return;
        };
        let val = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            run_pdf_ocr_sync(&file_path, next_page, 1600)
        })
        .await
        .ok();
        if let Some(val) = val {
            if val.get("supported").and_then(Value::as_bool) != Some(false) {
                cache_put(&book_id, next_page, val.clone());
            }
            let _ = tx.send(Some(val));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn ocr_cache_roundtrip_and_missing_file_is_graceful() {
        cache_put("test-book", 1, json!({ "supported": true, "text": "hello", "lines": [] }));
        assert_eq!(cache_get("test-book", 1).unwrap()["text"], "hello");
        let missing = run_pdf_ocr_sync("/nonexistent/does-not-exist.pdf", 1, 1200);
        assert_eq!(missing["text"], "");
        assert!(missing["lines"].as_array().unwrap().is_empty());
    }

    #[test]
    fn ocr_cache_lru_evicts_least_recently_used_entry() {
        let mut cache = OcrCache::default();
        for p in 1..=MAX_OCR_CACHE_PAGES {
            cache.put("b", p, json!({ "page": p }));
        }
        assert_eq!(cache.len(), MAX_OCR_CACHE_PAGES);
        // Touch page 1 so page 2 becomes the least recently used entry.
        assert_eq!(cache.get("b", 1).unwrap()["page"], 1);
        cache.put("b", MAX_OCR_CACHE_PAGES + 1, json!({ "page": MAX_OCR_CACHE_PAGES + 1 }));
        assert_eq!(cache.len(), MAX_OCR_CACHE_PAGES);
        assert!(cache.contains("b", 1));
        assert!(!cache.contains("b", 2));
        assert!(cache.contains("b", MAX_OCR_CACHE_PAGES + 1));
    }

    #[test]
    fn ocr_singleflight_coalesces_concurrent_calls() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let runs = std::sync::Arc::new(AtomicUsize::new(0));
        let key = ("/tmp/sip-ocr-sf-test.pdf".to_string(), 7usize);
        let results = rt.block_on(async {
            let mut tasks = Vec::new();
            for _ in 0..8 {
                let k = key.clone();
                let r = std::sync::Arc::clone(&runs);
                tasks.push(tokio::spawn(async move {
                    run_with_singleflight(k, || async move {
                        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                        let n = r.fetch_add(1, Ordering::SeqCst) + 1;
                        Ok(json!({ "run": n }))
                    })
                    .await
                    .unwrap()
                }));
            }
            let mut out = Vec::new();
            for t in tasks {
                out.push(t.await.unwrap());
            }
            out
        });
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        assert!(results.iter().all(|v| v["run"] == 1));
    }
}
