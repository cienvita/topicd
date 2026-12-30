//! The topic store: one ref per topic, `refs/topics/<id>`, pointing at a chain of event commits.
//!
//! Each event commit has a tree with two blobs, `event` and `sig`. Its first parent is the
//! previous event. A `code` event has a second parent, the head of the attached code, which
//! keeps the code reachable from the topic ref alone.

use crate::event::{self, Event};
use crate::git::{Git, Res};
use crate::sign;
use serde_json::{Map, Value, json};
use std::path::PathBuf;

pub const TOPICS: &str = "refs/topics/";

pub fn topic_ref(id: &str) -> String {
    format!("{TOPICS}{id}")
}

pub fn is_id(s: &str) -> bool {
    s.len() == 64 && s.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
}

/// Who is writing: the key that signs and what the author says about themselves.
pub struct Signer {
    pub key_file: PathBuf,
    pub key: String,
    pub name: String,
    pub role: String,
}

/// The events of a topic, oldest first, read from the first-parent chain ending at `tip`.
pub fn load(git: &Git, tip: &str) -> Res<Vec<Event>> {
    let commits = git.lines(&["rev-list", "--first-parent", "--reverse", tip])?;
    load_commits(git, &commits)
}

pub fn load_commits(git: &Git, commits: &[String]) -> Res<Vec<Event>> {
    let mut names = Vec::with_capacity(commits.len() * 2);
    for c in commits {
        names.push(format!("{c}:event"));
        names.push(format!("{c}:sig"));
    }
    let mut blobs = git.read_blobs(&names)?.into_iter();
    let mut events = Vec::with_capacity(commits.len());
    for c in commits {
        let raw = blobs.next().flatten().ok_or_else(|| format!("commit {c} is not an event: no 'event' blob"))?;
        let sig = blobs.next().flatten().ok_or_else(|| format!("commit {c} is not an event: no 'sig' blob"))?;
        events.push(Event::new(c.clone(), raw, sig)?);
    }
    Ok(events)
}

/// Every topic in the repository as `(id, tip commit)`.
pub fn topics(git: &Git) -> Res<Vec<(String, String)>> {
    let lines = git.lines(&["for-each-ref", "--format=%(refname) %(objectname)", TOPICS])?;
    Ok(lines
        .iter()
        .filter_map(|l| l.split_once(' '))
        .filter_map(|(name, tip)| name.strip_prefix(TOPICS).map(|id| (id.to_string(), tip.to_string())))
        .filter(|(id, _)| is_id(id))
        .collect())
}

/// Turns `t-3fa9c1`, `3fa9c1` or a full ID into the full ID of one existing topic.
pub fn resolve(git: &Git, name: &str) -> Res<String> {
    let prefix = name.strip_prefix("t-").unwrap_or(name).to_lowercase();
    if prefix.len() < 4 || !prefix.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("'{name}' is not a topic ID. Use the ID shown by the list, for example t-3fa9c1d2."));
    }
    let found: Vec<String> = topics(git)?.into_iter().map(|(id, _)| id).filter(|id| id.starts_with(&prefix)).collect();
    match found.len() {
        1 => Ok(found[0].clone()),
        0 => Err(format!("no topic matches '{name}'. Run a sync, then list the topics.")),
        n => Err(format!("'{name}' matches {n} topics. Give more digits of the ID.")),
    }
}

pub struct Summary {
    pub id: String,
    pub title: String,
    /// `open`, `in progress`, `merged` or `closed`.
    pub state: &'static str,
    pub events: usize,
    pub updated: i64,
    /// Head of the attached code, if any.
    pub head: Option<String>,
}

pub fn summarize(id: &str, events: &[Event]) -> Summary {
    let mut closed = false;
    let mut merged = false;
    let mut head = None;
    for e in events {
        match e.kind() {
            "code" => head = Some(e.str("head").to_string()),
            "close" => closed = true,
            "reopen" => closed = false,
            "merge" => merged = true,
            _ => {}
        }
    }
    let state = match (merged, closed, head.is_some()) {
        (true, _, _) => "merged",
        (_, true, _) => "closed",
        (_, _, true) => "in progress",
        _ => "open",
    };
    let first = events.first();
    Summary {
        id: id.to_string(),
        title: first.map(|e| e.str("title").to_string()).unwrap_or_default(),
        state,
        events: events.len(),
        updated: events.last().map(Event::time).unwrap_or(0),
        head,
    }
}

/// Builds, signs and stores one event, and moves the topic ref to it.
///
/// `topic` is `None` for the `open` event that starts a topic. `code` is the commit to attach
/// as the second parent. Returns the topic ID and the ref's previous value (empty for a new
/// topic), so a caller can undo the write if the server refuses it.
pub fn append(
    git: &Git,
    signer: &Signer,
    topic: Option<&str>,
    kind: &str,
    extra: Vec<(&str, Value)>,
    code: Option<&str>,
) -> Res<(String, String)> {
    let mut fields = Map::new();
    fields.insert("v".into(), json!(event::VERSION));
    fields.insert("type".into(), json!(kind));
    fields.insert("time".into(), json!(event::now()));
    fields.insert("key".into(), json!(signer.key));
    fields.insert("role".into(), json!(signer.role));
    if !signer.name.is_empty() {
        fields.insert("name".into(), json!(signer.name));
    }
    let mut parents: Vec<String> = Vec::new();
    let mut old = String::new();
    if let Some(id) = topic {
        old = git.text(&["rev-parse", "--verify", "-q", &topic_ref(id)])?;
        let events = load(git, &old)?;
        let last = events.last().ok_or("topic has no events")?;
        fields.insert("topic".into(), json!(id));
        fields.insert("prev".into(), json!([last.id]));
        parents.push(old.clone());
    }
    for (k, v) in extra {
        fields.insert(k.to_string(), v);
    }
    if let Some(c) = code {
        parents.push(c.to_string());
    }
    // serde_json keeps object keys sorted, so the same fields always give the same bytes.
    let raw = serde_json::to_vec(&Value::Object(fields)).map_err(|e| e.to_string())?;
    let sig = sign::sign(&signer.key_file, &raw)?;
    let id = sign::sha256_hex(&raw);
    let topic_id = topic.map(str::to_string).unwrap_or_else(|| id.clone());

    let event_blob = git.write_blob(&raw)?;
    let sig_blob = git.write_blob(&sig)?;
    let tree_in = format!("100644 blob {event_blob}\tevent\n100644 blob {sig_blob}\tsig\n");
    let tree = String::from_utf8_lossy(&git.run_env(&["mktree"], Some(tree_in.as_bytes()), &[])?).trim().to_string();

    let mut args = vec!["commit-tree".to_string(), tree];
    for p in &parents {
        args.push("-p".into());
        args.push(p.clone());
    }
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    // A fixed identity and the event's own time: the same event always gives the same commit.
    let date = format!("{} +0000", event::parse(&raw)?.get("time").and_then(Value::as_i64).unwrap_or(0));
    let env = [
        ("GIT_AUTHOR_NAME", "topicd"),
        ("GIT_AUTHOR_EMAIL", "topicd@invalid"),
        ("GIT_AUTHOR_DATE", date.as_str()),
        ("GIT_COMMITTER_NAME", "topicd"),
        ("GIT_COMMITTER_EMAIL", "topicd@invalid"),
        ("GIT_COMMITTER_DATE", date.as_str()),
    ];
    let message = event::message(&raw)?;
    let commit = String::from_utf8_lossy(&git.run_env(&arg_refs, Some(message.as_bytes()), &env)?).trim().to_string();

    let name = topic_ref(&topic_id);
    if topic.is_none() {
        // Opening the same topic twice (a retry) gives the same ID: keep the existing one.
        if git.check(&["rev-parse", "--verify", "-q", &name]) {
            return Ok((topic_id, git.text(&["rev-parse", &name])?));
        }
        git.run(&["update-ref", &name, &commit, &git.zero_oid()])?;
    } else {
        git.run(&["update-ref", &name, &commit, &old])?;
    }
    Ok((topic_id, old))
}
