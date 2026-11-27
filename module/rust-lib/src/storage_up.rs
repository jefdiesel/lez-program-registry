//! Uploads for the `+ Add` flow (PLAN-APP-REGISTRY-v2 §5.1 Screen 3, step 2): the app's
//! `lezreg-app/1` descriptor and its stub site, put on Logos Storage through Basecamp's own
//! `storage_module`, the way other Logos modules reach it (`logos-rust-sdk`'s plugin proxy).
//!
//! `storage_module`'s manual upload is `uploadInit(filename, chunkSize, advertise)` → session,
//! `uploadChunk(session, text)` per chunk (asynchronous; `storageUploadProgress` reports each),
//! then `uploadFinalize(session)` → the CID. The module waits for the progress events of its
//! session (bounded), finalizes, and then checks `manifests()` (synchronous) says the CID holds
//! exactly as many bytes as were sent: a CID for anything else is refused, the session is
//! cancelled, and nothing is signed.

/// What an upload needs from Storage. The module uses [`StorageModule`]; tests a fake.
pub trait Storage {
    /// Uploads `text` (UTF-8) as `filename`, returning the CID as text.
    fn upload(&mut self, filename: &str, text: &str) -> Result<String, String>;
    /// The node's peer id (base58), for the entry's `peer_hint`, when it can say.
    fn peer_id(&mut self) -> Option<String>;
}

/// Chunks of at most this many bytes (the size `storage_module` is told, too).
pub const CHUNK: usize = 64 * 1024;

/// `text` cut into chunks of at most [`CHUNK`] bytes, never inside a character.
pub fn chunks(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let mut cut = rest.len().min(CHUNK);
        while !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        let (a, b) = rest.split_at(cut);
        out.push(a);
        rest = b;
    }
    out
}

/// A `StdLogosResult` (`{success, value, error}`) or a bare value, as the value.
pub fn unwrap_result(reply: serde_json::Value, method: &str) -> Result<serde_json::Value, String> {
    if reply.get("success").and_then(serde_json::Value::as_bool) == Some(false) {
        let why = reply["error"].as_str().or_else(|| reply["message"].as_str()).map_or_else(|| reply.to_string(), str::to_owned);
        return Err(format!("storage_module.{method} refused: {}", crate::clean(&why)));
    }
    if reply.get("success").and_then(serde_json::Value::as_bool) == Some(true) {
        if let Some(v) = reply.get("value") {
            return Ok(v.clone());
        }
    }
    Ok(reply)
}

/// An upload event's payload: the event's first argument, JSON text or an object.
pub fn event_payload(data: &serde_json::Value) -> serde_json::Value {
    let first = data.as_array().and_then(|a| a.first()).unwrap_or(data);
    match first {
        serde_json::Value::String(s) => serde_json::from_str(s).unwrap_or(serde_json::Value::Null),
        other => other.clone(),
    }
}

/// Whether `manifests()`'s answer lists `cid` holding exactly `size` bytes; `Err` says why not.
pub fn manifest_matches(list: &serde_json::Value, cid: &str, size: usize) -> Result<(), String> {
    let items = list.as_array().ok_or("storage_module.manifests did not answer a list")?;
    let Some(m) = items.iter().find(|m| m["cid"].as_str() == Some(cid)) else {
        return Err(format!("Storage does not list {cid} after the upload"));
    };
    match m["datasetSize"].as_u64() {
        Some(n) if usize::try_from(n).ok() == Some(size) => Ok(()),
        Some(n) => Err(format!("Storage holds {n} bytes under {cid}, but {size} were sent")),
        None => Err(format!("Storage lists {cid} without a size")),
    }
}

#[cfg(not(test))]
pub use real::StorageModule;

#[cfg(not(test))]
mod real {
    use std::time::{Duration, Instant};

    use serde_json::{Value, json};

    use super::{CHUNK, Storage, chunks, event_payload, manifest_matches, unwrap_result};

    const CALL: Duration = Duration::from_secs(20);
    const FINALIZE: Duration = Duration::from_secs(30);
    /// How long to wait for `storageUploadProgress` of the last chunk.
    const PROGRESS: Duration = Duration::from_secs(15);

    /// Basecamp's `storage_module`, through `logos-rust-sdk`.
    pub struct StorageModule {
        proxy: logos_rust_sdk::PluginProxy,
    }

    impl Default for StorageModule {
        fn default() -> Self {
            Self { proxy: logos_rust_sdk::LogosModuleSDK::new().plugin("storage_module") }
        }
    }

    impl StorageModule {
        fn call(&self, method: &str, args: &Value, timeout: Duration) -> Result<Value, String> {
            let reply = self
                .proxy
                .call_json_with_timeout(method, args, timeout)
                .map_err(|e| format!("storage_module.{method}: {e} (is Basecamp's Storage module installed and started?)"))?;
            unwrap_result(reply, method)
        }

        fn cancel(&self, session: &str) {
            let _ = self.call("uploadCancel", &json!([session]), CALL);
        }
    }

    impl Storage for StorageModule {
        fn upload(&mut self, filename: &str, text: &str) -> Result<String, String> {
            // Subscribed before the first chunk so no progress event can be missed.
            let events = self.proxy.on("storageUploadProgress").ok();
            let session = match self.call("uploadInit", &json!([filename, CHUNK as i64, true]), CALL)? {
                Value::String(s) if !s.trim().is_empty() => s.trim().to_owned(),
                other => return Err(format!("storage_module.uploadInit gave no session: {}", crate::clean(&other.to_string()))),
            };
            let parts = chunks(text);
            for part in &parts {
                if let Err(e) = self.call("uploadChunk", &json!([session, part]), CALL) {
                    self.cancel(&session);
                    return Err(e);
                }
            }
            // Each chunk reports once it is stored; finalize after the last (bounded wait: if
            // no event comes, finalize anyway and let the size check below decide).
            if let Some(sub) = events.as_ref() {
                let deadline = Instant::now() + PROGRESS;
                let mut done = 0usize;
                while done < parts.len() {
                    let Some(left) = deadline.checked_duration_since(Instant::now()) else { break };
                    let Ok(ev) = sub.receiver().recv_timeout(left) else { break };
                    let p = event_payload(&ev.data);
                    if p["sessionId"].as_str() != Some(session.as_str()) {
                        continue;
                    }
                    if p["success"].as_bool() == Some(false) {
                        self.cancel(&session);
                        return Err(format!("Storage refused the upload: {}", crate::clean(p["error"].as_str().unwrap_or("unknown error"))));
                    }
                    done += 1;
                    if p["bytes"].as_u64().zip(p["total"].as_u64()).is_some_and(|(b, t)| t > 0 && b >= t) {
                        break;
                    }
                }
            } else {
                std::thread::sleep(Duration::from_millis(500));
            }
            let cid = match self.call("uploadFinalize", &json!([session]), FINALIZE) {
                Ok(Value::String(s)) if !s.trim().is_empty() => s.trim().to_owned(),
                Ok(other) => {
                    self.cancel(&session);
                    return Err(format!("storage_module.uploadFinalize gave no CID: {}", crate::clean(&other.to_string())));
                }
                Err(e) => {
                    self.cancel(&session);
                    return Err(e);
                }
            };
            let list = self.call("manifests", &json!([]), CALL)?;
            manifest_matches(&list, &cid, text.len())?;
            Ok(cid)
        }

        fn peer_id(&mut self) -> Option<String> {
            match self.call("peerId", &json!([]), CALL).ok()? {
                Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
                _ => None,
            }
        }
    }
}

#[cfg(test)]
pub mod fake {
    use super::Storage;

    /// Records uploads and answers a CID made from the bytes (or fails when told to).
    #[derive(Default)]
    pub struct FakeStorage {
        pub uploads: Vec<(String, String)>,
        pub fail: Option<String>,
    }

    impl FakeStorage {
        /// A CIDv1 (codec 0xcd01, sha2-256 of the text), as a Storage manifest CID looks.
        pub fn cid_of(text: &str) -> String {
            let mut c = vec![0x01, 0xCD, 0x01, 0x12, 0x20];
            c.extend_from_slice(&lezreg_sdk::types::pda::sha256(text.as_bytes()));
            lezreg_sdk::cid::to_string(&c)
        }
    }

    impl Storage for FakeStorage {
        fn upload(&mut self, filename: &str, text: &str) -> Result<String, String> {
            if let Some(why) = &self.fail {
                return Err(why.clone());
            }
            self.uploads.push((filename.to_owned(), text.to_owned()));
            Ok(Self::cid_of(text))
        }

        fn peer_id(&mut self) -> Option<String> {
            // A libp2p peer id (base58), 38 bytes decoded.
            Some("16Uiu2HAmPLe7Mzm8TsYUubgCAW1aJoeFScxrLj8ppHFivPo97bUZ".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn chunks_never_split_a_character() {
        assert!(chunks("").is_empty());
        let s = "é".repeat(CHUNK); // 2 bytes each
        let parts = chunks(&s);
        assert_eq!(parts.concat(), s);
        assert!(parts.iter().all(|p| p.len() <= CHUNK));
        assert_eq!(parts.len(), 2);
    }

    #[test]
    fn results_events_and_manifests() {
        assert_eq!(unwrap_result(json!({"success": true, "value": "sid"}), "uploadInit").unwrap(), json!("sid"));
        assert!(unwrap_result(json!({"success": false, "error": "no node"}), "uploadInit").unwrap_err().contains("no node"));
        assert_eq!(unwrap_result(json!("zDv"), "uploadFinalize").unwrap(), json!("zDv"));
        assert_eq!(event_payload(&json!([r#"{"sessionId":"s","success":true}"#]))["sessionId"], "s");
        assert_eq!(event_payload(&json!({"sessionId": "s"}))["sessionId"], "s");
        let list = json!([{"cid": "zA", "datasetSize": 10}, {"cid": "zB", "datasetSize": 7}]);
        assert!(manifest_matches(&list, "zB", 7).is_ok());
        assert!(manifest_matches(&list, "zB", 8).unwrap_err().contains("7 bytes"));
        assert!(manifest_matches(&list, "zC", 7).is_err());
        assert!(manifest_matches(&json!({}), "zA", 10).is_err());
    }
}
