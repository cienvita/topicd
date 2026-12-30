//! The event format, version 0 (provisional, see docs/DESIGN.md "Event format").
//!
//! An event is a JSON object stored as a blob. Its ID is the SHA-256 of the blob's bytes exactly
//! as stored, and its signature covers the same bytes. Nothing is ever re-encoded to check either,
//! so there are no canonical-JSON rules to get wrong.

use crate::git::Res;
use crate::sign;
use serde_json::{Map, Value};

pub const VERSION: u64 = 0;

pub struct Event {
    /// SHA-256 of `raw`, in hex.
    pub id: String,
    /// The git commit that carries this event.
    pub commit: String,
    pub raw: Vec<u8>,
    pub sig: Vec<u8>,
    pub fields: Map<String, Value>,
}

impl Event {
    pub fn new(commit: String, raw: Vec<u8>, sig: Vec<u8>) -> Res<Event> {
        let fields = parse(&raw)?;
        Ok(Event { id: sign::sha256_hex(&raw), commit, raw, sig, fields })
    }

    /// A string field, or "" when absent or not a string.
    pub fn str(&self, key: &str) -> &str {
        self.fields.get(key).and_then(Value::as_str).unwrap_or("")
    }

    pub fn kind(&self) -> &str {
        self.str("type")
    }

    pub fn time(&self) -> i64 {
        self.fields.get("time").and_then(Value::as_i64).unwrap_or(0)
    }

    pub fn prev(&self) -> Vec<&str> {
        match self.fields.get("prev") {
            Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        }
    }
}

pub fn parse(raw: &[u8]) -> Res<Map<String, Value>> {
    match serde_json::from_slice::<Value>(raw) {
        Ok(Value::Object(m)) => Ok(m),
        Ok(_) => Err("event is not a JSON object".into()),
        Err(e) => Err(format!("event is not valid JSON: {e}")),
    }
}

/// One line, no control characters, at most `max` characters.
fn one_line(text: &str, max: usize) -> String {
    let line = text.lines().next().unwrap_or("");
    let clean: String = line.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    if clean.chars().count() > max {
        let cut: String = clean.chars().take(max - 1).collect();
        format!("{cut}…")
    } else {
        clean
    }
}

pub fn short(id: &str) -> &str {
    &id[..id.len().min(8)]
}

/// The commit message for an event: a readable copy for anyone using plain `git log`.
/// It is derived from the event bytes alone, and the server refuses a commit whose message
/// differs, so the readable copy cannot say something the signed event does not.
pub fn message(raw: &[u8]) -> Res<String> {
    let f = parse(raw)?;
    let get = |k: &str| f.get(k).and_then(Value::as_str).unwrap_or("");
    let kind = get("type");
    let summary = match kind {
        "open" => one_line(get("title"), 72),
        "code" => format!("{} {}", short(get("head")), one_line(get("body"), 56)),
        "merge" => format!("into {} at {}", one_line(get("into"), 40), short(get("commit"))),
        "link" => one_line(get("to"), 72),
        _ => one_line(get("body"), 72),
    };
    let mut out = format!("topicd {}: {}", one_line(kind, 24), summary.trim());
    out = out.trim_end_matches([':', ' ']).to_string();
    let body = get("body").replace('\0', " ");
    if !body.trim().is_empty() {
        out.push_str("\n\n");
        out.push_str(body.trim_end());
    }
    out.push_str(&format!(
        "\n\nEvent: {}\nKey: {}\nRole: {}\n",
        sign::sha256_hex(raw),
        sign::fingerprint(get("key")),
        one_line(get("role"), 24)
    ));
    Ok(out)
}

/// Seconds since 1970 as `YYYY-MM-DDTHH:MM:SSZ`.
pub fn format_time(secs: i64) -> String {
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    // Civil-from-days, after Howard Hinnant's algorithm.
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
