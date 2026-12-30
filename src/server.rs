//! The server side: setting up an instance, the `sshd` key lookup, and the forced command.
//! Transport stays with the system `sshd` and stock git.

use crate::git::{Git, Res};
use crate::policy::{ADMIN_REPO, Policy, Role, valid_name};
use crate::sign;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn repo_dir(root: &Path, repo: &str) -> PathBuf {
    root.join(format!("{repo}.git"))
}

/// Turns the path a git client sent into a repository name, or refuses it.
/// Accepts `/cienvita/topicd.git` and `cienvita/topicd`; each part is letters, digits, `.`, `_`, `-`.
pub fn repo_name(path: &str) -> Res<String> {
    let p = path.trim().trim_matches('\'').trim_start_matches('/');
    let p = p.strip_suffix(".git").unwrap_or(p).trim_end_matches('/');
    let part_ok = |s: &str| {
        !s.is_empty()
            && !s.starts_with('.')
            && !s.ends_with(".git")
            && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
    };
    if p.is_empty() || p.len() > 200 || !p.split('/').all(part_ok) {
        return Err(format!("'{path}' is not a repository path. Use names like 'team/project' made of letters, digits, '.', '_' and '-'."));
    }
    Ok(p.to_string())
}

fn exe() -> Res<String> {
    let path = std::env::current_exe().map_err(|e| format!("cannot find the topicd binary: {e}"))?;
    let s = path.to_string_lossy().to_string();
    if s.contains(['"', '\'', '\n', ' ']) {
        return Err(format!("the path of the topicd binary ({s}) must not contain quotes or spaces"));
    }
    Ok(s)
}

fn path_arg(root: &Path) -> Res<String> {
    let s = root.to_string_lossy().to_string();
    if s.contains(['"', '\'', '\n', ' ']) {
        return Err(format!("the root path ({s}) must not contain quotes or spaces"));
    }
    Ok(s)
}

/// Creates a bare repository with the settings every topicd repository gets.
fn create_repo(root: &Path, repo: &str, sha1: bool) -> Res<Git> {
    let dir = repo_dir(root, repo);
    if dir.exists() {
        return Err(format!("repository '{repo}' already exists"));
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let format = if sha1 { "--object-format=sha1" } else { "--object-format=sha256" };
    let out = Command::new("git")
        .args(["init", "-q", "--bare", format, "-b", "main"])
        .arg(&dir)
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if !out.status.success() {
        return Err(format!("git init failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let git = Git::at(&dir);
    let hooks = root.join("hooks").to_string_lossy().to_string();
    for (key, value) in [
        ("core.hooksPath", hooks.as_str()),
        // An acknowledged push must survive a power cut.
        ("core.fsync", "all"),
        ("receive.fsckObjects", "true"),
        // Every ref change is recorded: an audit trail and a way back.
        ("core.logAllRefUpdates", "always"),
        // Nothing becomes unreachable by design, so nothing is ever pruned.
        ("gc.pruneExpire", "never"),
        ("uploadpack.allowFilter", "true"),
    ] {
        git.run(&["config", key, value])?;
    }
    Ok(git)
}

/// `topicd server init`: a new instance with its `admin` repository and first admin key.
pub fn init(root: &Path, name: &str, key_file: &Path) -> Res<String> {
    if !valid_name(name) {
        return Err("the admin name may hold only a-z, 0-9, '-' and '_'".into());
    }
    let key = sign::public_key(key_file)?;
    std::fs::create_dir_all(root).map_err(|e| format!("cannot create {}: {e}", root.display()))?;
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let root_arg = path_arg(&root)?;
    let exe = exe()?;

    let hooks = root.join("hooks");
    std::fs::create_dir_all(&hooks).map_err(|e| e.to_string())?;
    let hook = hooks.join("pre-receive");
    std::fs::write(&hook, format!("#!/bin/sh\nexec {exe} hook pre-receive\n")).map_err(|e| e.to_string())?;
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;

    let git = create_repo(&root, ADMIN_REPO, false)?;
    let key_blob = git.write_blob(format!("key {key}\nkind human\n").as_bytes())?;
    let keys_tree = mktree(&git, &format!("100644 blob {key_blob}\t{name}\n"))?;
    let rules = "# <prefix> <name> <role>\n# prefix: * (every repository), team/ (everything under it), or an exact path\n# role: reader, contributor, member, maintainer, admin\n";
    let rules_blob = git.write_blob(format!("{rules}* {name} admin\n").as_bytes())?;
    let tree = mktree(&git, &format!("040000 tree {keys_tree}\tkeys\n100644 blob {rules_blob}\trules\n"))?;
    let env = [
        ("GIT_AUTHOR_NAME", "topicd"),
        ("GIT_AUTHOR_EMAIL", "topicd@invalid"),
        ("GIT_COMMITTER_NAME", "topicd"),
        ("GIT_COMMITTER_EMAIL", "topicd@invalid"),
    ];
    let commit = git.run_env(&["commit-tree", &tree], Some(b"Create the instance policy\n"), &env)?;
    let commit = String::from_utf8_lossy(&commit).trim().to_string();
    git.run(&["update-ref", "refs/heads/main", &commit])?;

    Ok(format!(
        "Created a topicd instance in {root_arg} with admin '{name}'.\n\
         \n\
         To serve it, add to sshd_config for the user that owns {root_arg}:\n\
         \n\
         \x20   AuthorizedKeysCommand {exe} server authorized-keys --root {root_arg}\n\
         \x20   AuthorizedKeysCommandUser <that user>\n\
         \x20   AcceptEnv GIT_PROTOCOL\n\
         \n\
         AcceptEnv lets git use protocol v2, so a fetch asks only for the refs it needs.\n\
         sshd runs an AuthorizedKeysCommand only if the binary and its directories are owned by root.\n\
         \n\
         Then, as the admin:  git clone <user>@<host>:admin\n"
    ))
}

fn mktree(git: &Git, input: &str) -> Res<String> {
    Ok(String::from_utf8_lossy(&git.run_env(&["mktree"], Some(input.as_bytes()), &[])?).trim().to_string())
}

pub fn load_policy(root: &Path) -> Res<Policy> {
    Policy::load(&Git::at(&repo_dir(root, ADMIN_REPO)), "refs/heads/main")
        .map_err(|e| format!("cannot read the instance policy: {e}"))
}

/// `topicd server authorized-keys`: what `sshd` asks for through `AuthorizedKeysCommand`.
/// Every key is tied to the forced command, with no shell, forwarding or agent.
pub fn authorized_keys(root: &Path) -> Res<String> {
    let root = root.canonicalize().map_err(|e| format!("{}: {e}", root.display()))?;
    let (exe, root_arg) = (exe()?, path_arg(&root)?);
    let policy = load_policy(&root)?;
    let mut out = String::new();
    for k in policy.keys.iter().filter(|k| k.revoked.is_empty()) {
        out.push_str(&format!("command=\"{exe} serve --root {root_arg} {}\",restrict {}\n", k.name, k.key));
    }
    Ok(out)
}

/// `topicd serve <name>`: the forced command. Decides what this key may start.
pub fn serve(root: &Path, name: &str) -> Res<String> {
    let policy = load_policy(root)?;
    let entry = policy.by_name(name).filter(|k| k.revoked.is_empty()).ok_or("this key is not allowed here")?;
    let original = std::env::var("SSH_ORIGINAL_COMMAND").unwrap_or_default();
    let (command, rest) = original.trim().split_once(' ').unwrap_or((original.trim(), ""));
    match command {
        "git-upload-pack" | "git-receive-pack" => {
            let repo = repo_name(rest)?;
            let mut role = policy.role(name, &repo);
            // Every known key may read the policy: checking an event's signature needs the keys.
            if repo == ADMIN_REPO {
                role = role.max(Role::Reader);
            }
            let push = command == "git-receive-pack";
            let dir = repo_dir(root, &repo);
            // The same answer for "no such repository" and "no access", so names do not leak.
            if role < Role::Reader || !dir.is_dir() {
                return Err(format!("no repository '{repo}' that you may read. Run 'whoami' over ssh to see your rules."));
            }
            if push && role < Role::Contributor {
                return Err(format!("you may read '{repo}' but not write to it: your role there is {}", role.name()));
            }
            let err = Command::new("git")
                .arg(if push { "receive-pack" } else { "upload-pack" })
                .arg(&dir)
                .env("TOPICD_ROOT", root)
                .env("TOPICD_NAME", name)
                .env("TOPICD_REPO", &repo)
                .exec();
            Err(format!("cannot start git: {err}"))
        }
        "whoami" => {
            let mut out = format!("name {name}\nkind {}\n", entry.kind);
            if !entry.acts_for.is_empty() {
                out.push_str(&format!("for {}\n", entry.acts_for));
            }
            if !rest.trim().is_empty() {
                let repo = repo_name(rest)?;
                out.push_str(&format!("role {}\n", policy.role(name, &repo).name()));
            }
            for (prefix, role) in policy.rules_for(name) {
                out.push_str(&format!("rule {prefix} {}\n", role.name()));
            }
            Ok(out)
        }
        "create" => {
            let sha1 = rest.split_whitespace().any(|a| a == "--sha1");
            let path = rest.split_whitespace().find(|a| !a.starts_with("--")).unwrap_or("");
            let repo = repo_name(path)?;
            if repo == ADMIN_REPO {
                return Err("'admin' is reserved for the instance policy".into());
            }
            if policy.role(name, &repo) < Role::Maintainer {
                return Err(format!("creating '{repo}' needs the maintainer role on that path"));
            }
            create_repo(root, &repo, sha1)?;
            Ok(format!("created {repo} ({})\n", if sha1 { "sha1" } else { "sha256" }))
        }
        "repos" => {
            let mut found = Vec::new();
            find_repos(root, root, &mut found);
            found.sort();
            let visible: Vec<String> = found.into_iter().filter(|r| policy.role(name, r) >= Role::Reader).collect();
            Ok(visible.iter().map(|r| format!("{r} {}\n", policy.role(name, r).name())).collect())
        }
        _ => Err("no shell here. Use git clone, fetch or push, or one of: whoami [repo], repos, create <repo> [--sha1]".into()),
    }
}

fn find_repos(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if let Some(stem) = name.strip_suffix(".git") {
            let rel = path.parent().and_then(|p| p.strip_prefix(root).ok()).map(|p| p.join(stem));
            if let Some(rel) = rel {
                out.push(rel.to_string_lossy().to_string());
            }
        } else if name != "hooks" {
            find_repos(root, &path, out);
        }
    }
}
