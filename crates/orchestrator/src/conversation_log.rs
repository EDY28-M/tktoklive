//! Append-only conversation journal.
//!
//! Every public comment, every turn (what Valentina said and the actions sent to the portal), every silence and every
//! error is appended as one JSON line. The journal is deliberately dependency-free: the orchestrator only writes the
//! NDJSON file; the demo mirror tails it into a local SQLite database (`.valentina/conversations.db`) for the
//! monitoring page and exports. If the mirror is stopped, no event is lost: the file keeps growing and the mirror
//! imports it when it restarts.
//!
//! Nothing here is sent outside the machine. Public comments are stored verbatim because the whole point is reviewing
//! what the audience asked, what the system answered and what failed.

use serde_json::{json, Value};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub struct ConversationLog {
    path: Option<PathBuf>,
    session: String,
    seq: AtomicU64,
}

impl ConversationLog {
    /// Opens (creating if needed) the journal at `path` and stamps the session id.
    pub fn new(path: PathBuf) -> Self {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let session = format!("{}-{}", unix_ms(), std::process::id());
        let log = Self {
            path: Some(path),
            session,
            seq: AtomicU64::new(0),
        };
        log.event(
            "session_start",
            json!({
                "pid": std::process::id(),
                "journal_version": 1,
            }),
        );
        log
    }

    /// Journal disabled (unit tests that do not exercise persistence).
    pub fn disabled() -> Self {
        Self {
            path: None,
            session: "disabled".to_string(),
            seq: AtomicU64::new(0),
        }
    }

    pub fn session(&self) -> &str {
        &self.session
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Appends one typed event. I/O failures never break the show: the file is best-effort.
    pub fn event(&self, kind: &str, payload: Value) {
        let Some(path) = self.path.as_ref() else {
            return;
        };
        let seq = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let mut event = match payload {
            Value::Object(map) => Value::Object(map),
            other => json!({ "payload": other }),
        };
        if let Value::Object(map) = &mut event {
            map.insert(
                "event_id".into(),
                json!(format!("{}:{}", self.session, seq)),
            );
            map.insert("session".into(), json!(self.session));
            map.insert("kind".into(), json!(kind));
            map.insert("ts_ms".into(), json!(unix_ms()));
        }
        let Ok(line) = serde_json::to_string(&event) else {
            return;
        };
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(file, "{line}");
        }
    }
}

impl ConversationLog {
    /// Last `limit` events from the NDJSON tail (used by /api/conversations when the mirror is unavailable).
    pub fn recent(&self, limit: usize) -> Vec<Value> {
        let Some(path) = self.path.as_ref() else {
            return Vec::new();
        };
        let Ok(metadata) = std::fs::metadata(path) else {
            return Vec::new();
        };
        let limit = limit.clamp(1, 500);
        let start = metadata.len().saturating_sub(2 * 1024 * 1024);
        let Ok(mut file) = File::open(path) else {
            return Vec::new();
        };
        if file.seek(SeekFrom::Start(start)).is_err() {
            return Vec::new();
        }
        let mut text = String::new();
        if file.read_to_string(&mut text).is_err() {
            return Vec::new();
        }
        let mut lines: Vec<&str> = text.lines().collect();
        if start > 0 && !lines.is_empty() {
            lines.remove(0); // first line of the window may be truncated
        }
        lines
            .iter()
            .rev()
            .take(limit)
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect()
    }

    /// Full NDJSON for download/export (local file only).
    pub fn export_text(&self) -> String {
        let Some(path) = self.path.as_ref() else {
            return String::new();
        };
        std::fs::read_to_string(path).unwrap_or_default()
    }
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_one_json_line_per_event_with_session_and_sequence() {
        let path = std::env::temp_dir().join(format!(
            "valentina-journal-test-{}.jsonl",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let log = ConversationLog::new(path.clone());
        log.event("comment", json!({ "user": "Rosa", "text": "hola" }));
        log.event("error", json!({ "message": "boom" }));
        let content = std::fs::read_to_string(&path).expect("journal file");
        let lines: Vec<Value> = content
            .lines()
            .map(|line| serde_json::from_str(line).expect("valid json line"))
            .collect();
        assert_eq!(lines.len(), 3); // session_start + two events
        assert_eq!(lines[0]["kind"], "session_start");
        assert_eq!(lines[1]["kind"], "comment");
        assert_eq!(lines[1]["user"], "Rosa");
        assert_eq!(lines[2]["kind"], "error");
        assert!(lines[1]["event_id"]
            .as_str()
            .is_some_and(|id| id.ends_with(":2")));
        let _ = std::fs::remove_file(path);
    }
}
