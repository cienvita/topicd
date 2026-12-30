//! The `pre-receive` hook: decides what a push may change.
//!
//! Git gives each ref's old and new value on stdin, with the new objects in quarantine.
//! One refusal refuses the whole push.

use crate::event::Event;
use crate::git::{Git, Res};
use crate::policy::{ADMIN_REPO, KeyEntry, Policy, Role};
use crate::{event, server, sign, store};
use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;

const MAX_EVENT_BYTES: usize = 256 * 1024;
const PROTECTED: [&str; 2] = ["main", "master"];

fn is_zero(oid: &str) -> bool {
    oid.chars().all(|c| c == '0')
}

fn is_oid(s: &str) -> bool {
    (s.len() == 40 || s.len() == 64) && s.chars().all(|c| c.is_ascii_hexdigit())
}

struct Push<'a> {
    git: Git,
    policy: &'a Policy,
    repo: String,
    pusher: &'a KeyEntry,
    role: Role,
    /// Branch and tag values as they will be after this push.
    after: HashMap<String, String>,
}

pub fn pre_receive() -> Res<()> {
    let var = |k: &str| std::env::var(k).map_err(|_| "this repository only accepts pushes that come through topicd over ssh".to_string());
    let (root, name, repo) = (PathBuf::from(var("TOPICD_ROOT")?), var("TOPICD_NAME")?, var("TOPICD_REPO")?);
    let git = Git::here();
    // The admin repository is judged by the policy as it was before the push.
    let policy = if repo == ADMIN_REPO { Policy::load(&git, "refs/heads/main")? } else { server::load_policy(&root)? };
    let pusher = policy.by_name(&name).filter(|k| k.revoked.is_empty()).ok_or("this key is not allowed here")?;

    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input).map_err(|e| e.to_string())?;
    let mut updates = Vec::new();
    for line in input.lines() {
        let parts: Vec<&str> = line.split(' ').collect();
        let [old, new, name] = parts[..] else { return Err(format!("unexpected hook input: {line}")) };
        updates.push((old.to_string(), new.to_string(), name.to_string()));
    }
    let push = Push {
        git,
        policy: &policy,
        role: policy.role(&name, &repo),
        repo,
        pusher,
        after: updates.iter().map(|(_, new, name)| (name.clone(), new.clone())).collect(),
    };
    for (old, new, name) in &updates {
        let result = if let Some(id) = name.strip_prefix(store::TOPICS) {
            push.check_topic(id, old, new)
        } else if let Some(branch) = name.strip_prefix("refs/heads/") {
            push.check_branch(branch, old, new)
        } else if name.starts_with("refs/tags/") {
            push.check_tag(old)
        } else {
            Err("only refs/heads/*, refs/tags/* and refs/topics/* are accepted".into())
        };
        result.map_err(|e| format!("{name}: {e}"))?;
    }
    Ok(())
}

impl Push<'_> {
    fn check_branch(&self, branch: &str, old: &str, new: &str) -> Res<()> {
        if self.role < Role::Member {
            return Err(format!(
                "pushing a branch needs the member role; yours is {}. Attach your commits to a topic instead: topicd attach <topic>",
                self.role.name()
            ));
        }
        if self.repo == ADMIN_REPO {
            if self.role < Role::Admin {
                return Err("only an admin may change the instance policy".into());
            }
            if branch == "main" && !is_zero(new) {
                Policy::load(&self.git, new).map_err(|e| format!("the new policy is not valid: {e}"))?;
            }
        }
        if !PROTECTED.contains(&branch) {
            return Ok(());
        }
        if self.role < Role::Maintainer {
            return Err(format!("'{branch}' is protected: merging needs the maintainer role; yours is {}", self.role.name()));
        }
        if self.pusher.kind != "human" {
            return Err(format!("'{branch}' is protected: a human key must merge. Leave the topic for a maintainer."));
        }
        if is_zero(new) {
            return Err(format!("'{branch}' is protected and cannot be deleted"));
        }
        if !is_zero(old) && !self.git.check(&["merge-base", "--is-ancestor", old, new]) {
            return Err(format!("'{branch}' is protected: history cannot be rewritten. Fetch and merge, then push again."));
        }
        Ok(())
    }

    fn check_tag(&self, old: &str) -> Res<()> {
        let needed = if is_zero(old) { Role::Member } else { Role::Maintainer };
        if self.role < needed {
            return Err(format!("this needs the {} role; yours is {}", needed.name(), self.role.name()));
        }
        Ok(())
    }

    fn check_topic(&self, id: &str, old: &str, new: &str) -> Res<()> {
        if !store::is_id(id) {
            return Err("a topic ref is refs/topics/<64 hex digits>".into());
        }
        if self.role < Role::Contributor {
            return Err(format!("writing to topics needs the contributor role; yours is {}", self.role.name()));
        }
        if is_zero(new) {
            return Err("topics are never deleted. Close it instead: topicd close <topic>".into());
        }
        let chain = self.git.lines(&["rev-list", "--first-parent", "--reverse", new])?;
        let start = if is_zero(old) {
            0
        } else {
            // The old tip must be on the event chain itself, not merely reachable.
            1 + chain.iter().position(|c| c == old).ok_or(
                "topics are append-only and the server has events you do not. Run `topicd sync`, then repeat the change.",
            )?
        };
        let events = store::load_commits(&self.git, &chain)?;
        let opener_key = events[0].str("key").to_string();
        let mut head: Option<String> = None;
        for (i, e) in events.iter().enumerate() {
            if i >= start {
                self.check_event(id, &events, i, &opener_key, head.as_deref())
                    .map_err(|err| format!("event {} ({}): {err}", i + 1, event::short(&e.id)))?;
            }
            if e.kind() == "code" {
                head = Some(e.str("head").to_string());
            }
        }
        Ok(())
    }

    fn check_event(&self, topic: &str, events: &[Event], i: usize, opener_key: &str, head: Option<&str>) -> Res<()> {
        let e = &events[i];
        if e.raw.len() > MAX_EVENT_BYTES {
            return Err(format!("larger than the {MAX_EVENT_BYTES} byte limit for one event"));
        }
        if e.fields.get("v").and_then(|v| v.as_u64()) != Some(event::VERSION) {
            return Err(format!("this server accepts event format v{} only", event::VERSION));
        }
        if e.kind().is_empty() || !e.fields.get("time").is_some_and(|t| t.is_i64()) {
            return Err("an event needs a 'type' and an integer 'time'".into());
        }
        let key = e.str("key");
        if sign::normalize_key(key).ok().as_deref() != Some(key) {
            return Err("'key' must be the author's public key as '<type> <base64>'".into());
        }

        // Shape of the commit: two blobs, the previous event as first parent.
        let tree = self.git.lines(&["ls-tree", &e.commit])?;
        if tree.len() != 2 {
            return Err("an event commit holds exactly two files, 'event' and 'sig'".into());
        }
        let row = self.git.text(&["rev-list", "--parents", "-n", "1", &e.commit])?;
        let parents: Vec<&str> = row.split(' ').skip(1).collect();
        let is_code = e.kind() == "code";
        if i == 0 {
            if e.kind() != "open" || e.fields.contains_key("topic") || !e.prev().is_empty() || !parents.is_empty() {
                return Err("the first event of a topic must be an 'open' event with no parent".into());
            }
            if e.id != topic {
                return Err("the ref name is not the ID of the first event".into());
            }
            if e.str("title").trim().is_empty() {
                return Err("a topic needs a title".into());
            }
        } else {
            if e.kind() == "open" {
                return Err("only the first event may be 'open'".into());
            }
            if e.str("topic") != topic || e.prev() != [events[i - 1].id.as_str()] {
                return Err("'topic' and 'prev' do not match the chain. This server accepts linear topics: run `topicd sync` and repeat the change.".into());
            }
            if parents.len() != if is_code { 2 } else { 1 } || parents[0] != events[i - 1].commit {
                return Err("the commit's parents do not match the event".into());
            }
        }
        if is_code {
            let code = e.str("head");
            if !is_oid(code) || parents.get(1) != Some(&code) || self.git.text(&["cat-file", "-t", code])? != "commit" {
                return Err("a 'code' event names a commit in 'head' and has it as its second parent".into());
            }
        }

        // The readable copy in the commit message must say what the signed event says.
        let commit = String::from_utf8_lossy(&self.git.run(&["cat-file", "commit", &e.commit])?).to_string();
        let message = commit.split_once("\n\n").map(|(_, m)| m).unwrap_or("");
        if message.trim_end() != event::message(&e.raw)?.trim_end() {
            return Err("the commit message does not match the event. Write events with the topicd tool.".into());
        }

        if !sign::verify(key, &e.raw, &e.sig) {
            return Err("the signature does not verify against the event's key".into());
        }
        let author = self
            .policy
            .by_key(key)
            .ok_or_else(|| format!("signed by a key this instance does not know ({})", sign::fingerprint(key)))?;
        if !author.revoked.is_empty() {
            return Err(format!("signed by '{}', whose key is revoked", author.name));
        }
        let role = self.policy.role(&author.name, &self.repo);
        if role < Role::Contributor {
            return Err(format!("'{}' may not write to topics here", author.name));
        }
        if e.str("role") != role.name() {
            return Err(format!(
                "the event says role '{}' but '{}' is {} here. Run `topicd whoami`, then repeat the change.",
                e.str("role"),
                author.name,
                role.name()
            ));
        }

        match e.kind() {
            "close" | "reopen" if key != opener_key && role < Role::Member => {
                Err("only the topic's opener or a member may close or reopen it".into())
            }
            "merge" => self.check_merge(e, author, role, head),
            _ => Ok(()),
        }
    }

    fn check_merge(&self, e: &Event, author: &KeyEntry, role: Role, head: Option<&str>) -> Res<()> {
        if role < Role::Maintainer || author.kind != "human" {
            return Err("a merge is recorded by a human key with the maintainer role".into());
        }
        let (into, commit) = (e.str("into"), e.str("commit"));
        let branch_ok = !into.is_empty() && into.chars().all(|c| c.is_ascii_alphanumeric() || "._-/".contains(c));
        if !branch_ok || !is_oid(commit) {
            return Err("a 'merge' event names a branch in 'into' and a commit in 'commit'".into());
        }
        let name = format!("refs/heads/{into}");
        let tip = match self.after.get(&name) {
            Some(new) => new.clone(),
            None => self.git.text(&["rev-parse", "--verify", "-q", &name]).unwrap_or_default(),
        };
        if tip.is_empty() || is_zero(&tip) || !self.git.check(&["merge-base", "--is-ancestor", commit, &tip]) {
            return Err(format!("'{into}' does not contain {}. Push the branch and the topic together.", event::short(commit)));
        }
        let head = head.ok_or("the topic has no code attached, so there is nothing to merge")?;
        if !self.git.check(&["merge-base", "--is-ancestor", head, commit]) {
            return Err(format!("the merge commit does not contain the topic's code ({})", event::short(head)));
        }
        Ok(())
    }
}
