//! Instance policy, read from the `admin` repository: keys and prefix rules.
//!
//! `keys/<name>` holds one key:
//!
//! ```text
//! key ssh-ed25519 AAAA...
//! kind human            # or: agent
//! for alice             # optional: the human an agent key acts for
//! revoked 2026-12-30    # optional
//! ```
//!
//! `rules` holds one rule per line, `<prefix> <name> <role>`. The prefix is `*` for every
//! repository, a path ending in `/` for everything under it, or an exact repository path.

use crate::git::{Git, Res};
use crate::sign;

pub const ADMIN_REPO: &str = "admin";

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Role {
    None,
    Reader,
    Contributor,
    Member,
    Maintainer,
    Admin,
}

impl Role {
    pub fn parse(s: &str) -> Option<Role> {
        Some(match s {
            "reader" => Role::Reader,
            "contributor" => Role::Contributor,
            "member" => Role::Member,
            "maintainer" => Role::Maintainer,
            "admin" => Role::Admin,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Role::None => "none",
            Role::Reader => "reader",
            Role::Contributor => "contributor",
            Role::Member => "member",
            Role::Maintainer => "maintainer",
            Role::Admin => "admin",
        }
    }
}

pub struct KeyEntry {
    pub name: String,
    pub key: String,
    pub kind: String,
    pub acts_for: String,
    pub revoked: String,
}

pub struct Policy {
    pub keys: Vec<KeyEntry>,
    rules: Vec<(String, String, Role)>,
}

/// Names go into `authorized_keys` and onto command lines, so they are kept very plain.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

impl Policy {
    /// Loads the policy from a commit of the admin repository.
    pub fn load(admin: &Git, rev: &str) -> Res<Policy> {
        let paths = admin.lines(&["ls-tree", "-r", "--name-only", rev])?;
        let wanted: Vec<String> = paths.into_iter().filter(|p| p == "rules" || p.starts_with("keys/")).collect();
        let names: Vec<String> = wanted.iter().map(|p| format!("{rev}:{p}")).collect();
        let blobs = admin.read_blobs(&names)?;
        let mut files = Vec::new();
        for (path, blob) in wanted.into_iter().zip(blobs) {
            let text = String::from_utf8(blob.unwrap_or_default()).map_err(|_| format!("{path} is not UTF-8"))?;
            files.push((path, text));
        }
        Policy::parse(&files)
    }

    pub fn parse(files: &[(String, String)]) -> Res<Policy> {
        let mut policy = Policy { keys: Vec::new(), rules: Vec::new() };
        for (path, text) in files {
            if let Some(name) = path.strip_prefix("keys/") {
                policy.keys.push(parse_key(name, text)?);
            }
        }
        for (path, text) in files {
            if path != "rules" {
                continue;
            }
            for (n, line) in text.lines().enumerate() {
                let line = line.split('#').next().unwrap_or("").trim();
                if line.is_empty() {
                    continue;
                }
                let parts: Vec<&str> = line.split_whitespace().collect();
                let [prefix, name, role] = parts[..] else {
                    return Err(format!("rules line {}: expected '<prefix> <name> <role>'", n + 1));
                };
                let role = Role::parse(role).ok_or_else(|| {
                    format!("rules line {}: unknown role '{role}' (reader, contributor, member, maintainer, admin)", n + 1)
                })?;
                if policy.by_name(name).is_none() {
                    return Err(format!("rules line {}: no key file keys/{name}", n + 1));
                }
                policy.rules.push((prefix.to_string(), name.to_string(), role));
            }
        }
        let has_admin = policy
            .keys
            .iter()
            .any(|k| k.revoked.is_empty() && policy.role(&k.name, ADMIN_REPO) == Role::Admin);
        if !has_admin {
            return Err("the policy would leave no working admin key: keep one rule '* <name> admin' for a key that is not revoked".into());
        }
        Ok(policy)
    }

    pub fn by_name(&self, name: &str) -> Option<&KeyEntry> {
        self.keys.iter().find(|k| k.name == name)
    }

    pub fn by_key(&self, key: &str) -> Option<&KeyEntry> {
        self.keys.iter().find(|k| k.key == key)
    }

    /// The highest role any rule gives `name` on the repository at `repo`.
    pub fn role(&self, name: &str, repo: &str) -> Role {
        self.rules
            .iter()
            .filter(|(prefix, who, _)| who == name && prefix_matches(prefix, repo))
            .map(|(_, _, role)| *role)
            .max()
            .unwrap_or(Role::None)
    }

    /// The rules that name `name`, as written.
    pub fn rules_for(&self, name: &str) -> Vec<(String, Role)> {
        self.rules.iter().filter(|(_, who, _)| who == name).map(|(p, _, r)| (p.clone(), *r)).collect()
    }
}

fn prefix_matches(prefix: &str, repo: &str) -> bool {
    prefix == "*" || (prefix.ends_with('/') && repo.starts_with(prefix)) || prefix == repo
}

fn parse_key(name: &str, text: &str) -> Res<KeyEntry> {
    if !valid_name(name) {
        return Err(format!("keys/{name}: a key name may hold only a-z, 0-9, '-' and '_'"));
    }
    let mut entry = KeyEntry {
        name: name.to_string(),
        key: String::new(),
        kind: "human".into(),
        acts_for: String::new(),
        revoked: String::new(),
    };
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        let Some((word, rest)) = line.split_once(' ').or(if line.is_empty() { None } else { Some((line, "")) }) else {
            continue;
        };
        let rest = rest.trim();
        match word {
            "key" => entry.key = sign::normalize_key(rest).map_err(|e| format!("keys/{name}: {e}"))?,
            "kind" if rest == "human" || rest == "agent" => entry.kind = rest.to_string(),
            "kind" => return Err(format!("keys/{name}: kind must be 'human' or 'agent'")),
            "for" => entry.acts_for = rest.to_string(),
            "revoked" => entry.revoked = if rest.is_empty() { "yes".into() } else { rest.to_string() },
            _ => return Err(format!("keys/{name}: unknown line '{word}'")),
        }
    }
    if entry.key.is_empty() {
        return Err(format!("keys/{name}: no 'key' line"));
    }
    Ok(entry)
}
