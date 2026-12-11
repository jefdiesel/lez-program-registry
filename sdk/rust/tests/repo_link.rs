//! Runs every shared vector in `sdk/js/repo-link-vectors.json` against `lezreg_sdk::repo_link`
//! with a mocked HTTP client, checking statuses, matched locations, named accounts and fetch counts.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

use lezreg_sdk::github::Http;
use lezreg_sdk::{json as sdk_json, repo_link};
use lezreg_types::{AccountId, BuildConfig, ContentRef, Entry, SourceRef};
use serde_json::Value;

#[derive(Default)]
struct MockHttp {
    files: HashMap<String, Vec<u8>>,
    asked: RefCell<Vec<String>>,
}

impl Http for MockHttp {
    fn get(&self, url: &str, cap: usize) -> Result<(u16, Vec<u8>, Option<String>), String> {
        self.asked.borrow_mut().push(url.to_owned());
        match self.files.get(url) {
            Some(b) if b.len() > cap => Err(format!("larger than {cap} bytes")),
            Some(b) => Ok((200, b.clone(), None)),
            None => Ok((404, Vec::new(), None)),
        }
    }
}

fn entry_from_vector(v: &Value) -> Entry {
    let program = AccountId::from_base58(v["program"].as_str().expect("program")).expect("program id");
    let author = AccountId::from_base58(v["author"].as_str().expect("author")).expect("author id");
    let src = &v["source"];
    let commit = src["commit"]
        .as_str()
        .and_then(|s| hex::decode(s).ok())
        .unwrap_or_default();
    Entry {
        schema: 1,
        kind: 0,
        flags: 0,
        program,
        author,
        registrant: author,
        name: v["name"].as_str().unwrap_or_default().to_owned(),
        version: "1.0.0".into(),
        author_label: String::new(),
        description: String::new(),
        tags: Vec::new(),
        idl: ContentRef::default(),
        source: SourceRef {
            repo: src["repo"].as_str().unwrap_or_default().to_owned(),
            commit,
            docker_root: src["dockerRoot"].as_str().unwrap_or(".").to_owned(),
            archive: None,
        },
        build: BuildConfig::default(),
        image_id: [0u8; 32],
        registered_at: 0,
        updated_at: 0,
        revision: 1,
    }
}

#[test]
fn shared_js_repo_link_vectors() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../js/repo-link-vectors.json");
    let text = std::fs::read_to_string(&path).expect("read repo-link-vectors.json");
    let doc: Value = serde_json::from_str(&text).expect("parse repo-link-vectors.json");
    let cases = doc["cases"].as_array().expect("cases array");
    assert!(cases.len() >= 16, "expected at least 16 shared vectors, got {}", cases.len());

    for case in cases {
        let what = case["what"].as_str().unwrap_or("<unnamed>");
        let entry = entry_from_vector(&case["entry"]);
        let mut files = HashMap::new();
        if let Some(obj) = case["files"].as_object() {
            for (url, body) in obj {
                files.insert(url.clone(), body.as_str().expect("file text").as_bytes().to_vec());
            }
        }
        let http = MockHttp {
            files,
            asked: RefCell::new(Vec::new()),
        };
        let git_on = case.get("git").and_then(Value::as_bool).unwrap_or(true);
        let got = repo_link(&entry, &http, git_on);
        let want = &case["want"];
        let want_status = want["status"].as_str().expect("want.status");

        assert_eq!(got.status(), want_status, "{what}: status mismatch (got {got:?})");
        if want_status == "unchecked" {
            assert!(
                got.reason().is_some_and(|r| !r.is_empty()),
                "{what}: unchecked should carry a reason"
            );
        } else {
            let loc = got.location();
            assert_eq!(
                loc.map(|l| l.repo.as_str()),
                want.get("repo").and_then(Value::as_str),
                "{what}: repo mismatch"
            );
            assert_eq!(
                loc.map(|l| l.git_ref.as_str()),
                want.get("ref").and_then(Value::as_str),
                "{what}: ref mismatch"
            );
            assert_eq!(
                loc.map(|l| l.path.as_str()),
                want.get("path").and_then(Value::as_str),
                "{what}: path mismatch"
            );
            assert_eq!(
                got.named(),
                want.get("named").and_then(Value::as_str),
                "{what}: named mismatch"
            );
        }

        if let Some(fetched) = case.get("fetched").and_then(Value::as_u64) {
            assert_eq!(
                http.asked.borrow().len(),
                usize::try_from(fetched).expect("fetched count"),
                "{what}: fetched count mismatch (asked: {:?})",
                http.asked.borrow()
            );
        }

        let j = sdk_json::repo_link(&got);
        assert_eq!(j["status"].as_str(), Some(want_status), "{what}: json status");
    }
}
