//! End-to-end flow against a local instance. Pushes go over git's local transport, with the
//! environment `topicd serve` would set, so the real `pre-receive` hook judges every push.

use std::path::{Path, PathBuf};
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_topicd");

struct Who<'a> {
    name: &'a str,
    role: &'a str,
    key: PathBuf,
}

struct World {
    dir: PathBuf,
}

impl World {
    fn new(name: &str) -> World {
        let dir = std::env::temp_dir().join(format!("topicd-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        World { dir }
    }

    fn key(&self, name: &str) -> PathBuf {
        let path = self.dir.join(format!("key-{name}"));
        let ok = Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-C", name, "-f"]).arg(&path).status().unwrap();
        assert!(ok.success());
        path
    }

    /// Runs a shell script in `dir` as `who` pushing to `repo`. Returns (success, output).
    fn sh(&self, dir: &Path, who: &Who, repo: &str, script: &str) -> (bool, String) {
        let out = Command::new("sh")
            .arg("-c")
            .arg(script)
            .current_dir(dir)
            .env("PATH", format!("{}:{}", Path::new(BIN).parent().unwrap().display(), std::env::var("PATH").unwrap()))
            .env("TOPICD_ROOT", self.dir.join("root"))
            .env("TOPICD_NAME", who.name)
            .env("TOPICD_REPO", repo)
            .env("TOPICD_KEY", &who.key)
            .env("TOPICD_ROLE", who.role)
            .env("GIT_AUTHOR_NAME", who.name)
            .env("GIT_AUTHOR_EMAIL", "test@invalid")
            .env("GIT_COMMITTER_NAME", who.name)
            .env("GIT_COMMITTER_EMAIL", "test@invalid")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env_remove("SSH_ORIGINAL_COMMAND")
            .output()
            .unwrap();
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        (out.status.success(), text)
    }

    fn ok(&self, dir: &Path, who: &Who, repo: &str, script: &str) -> String {
        let (ok, text) = self.sh(dir, who, repo, script);
        assert!(ok, "expected success: {script}\n{text}");
        text
    }

    fn refused(&self, dir: &Path, who: &Who, repo: &str, script: &str, because: &str) {
        let (ok, text) = self.sh(dir, who, repo, script);
        assert!(!ok, "expected refusal: {script}\n{text}");
        assert!(text.contains(because), "expected '{because}' in:\n{text}");
    }
}

fn topic_id(listing: &str) -> String {
    listing.split_whitespace().find(|w| w.starts_with("t-")).expect("a topic ID").to_string()
}

#[test]
fn topics_from_open_to_merge() {
    let w = World::new("flow");
    let root = w.dir.join("root");
    let alice = Who { name: "alice", role: "admin", key: w.key("alice") };
    let bot = Who { name: "bot", role: "contributor", key: w.key("bot") };
    let mallory_key = w.key("mallory");
    let d = &w.dir;

    // An instance with alice as admin, then a policy change that adds an agent key.
    w.ok(d, &alice, "", &format!("topicd server init --root {} --name alice --key {}.pub", root.display(), alice.key.display()));
    w.ok(d, &alice, "admin", "git clone -q root/admin.git admin");
    let admin = d.join("admin");
    let bot_pub = std::fs::read_to_string(bot.key.with_extension("pub")).unwrap();
    std::fs::write(admin.join("keys/bot"), format!("key {bot_pub}kind agent\nfor alice\n")).unwrap();
    w.ok(&admin, &alice, "admin", "echo 'team/ bot contributor' >> rules && git add -A && git commit -qm 'Add bot' && git push -q origin main");

    // A policy that would lock everyone out is refused.
    w.refused(
        &admin,
        &alice,
        "admin",
        "grep -v '^\\* alice admin' rules > r && mv r rules && git commit -qam lockout && git push -q origin main",
        "no working admin key",
    );
    w.ok(&admin, &alice, "admin", "git reset -q --hard origin/main");

    // sshd would get one forced-command line per key.
    let keys = w.ok(d, &alice, "", &format!("topicd server authorized-keys --root {}", root.display()));
    assert_eq!(keys.lines().count(), 2);
    assert!(keys.lines().all(|l| l.starts_with("command=\"") && l.contains("\",restrict ssh-ed25519 ")));

    // The forced command creates a repository for a maintainer, and refuses a shell.
    let serve = format!("topicd serve --root {}", root.display());
    w.ok(d, &alice, "", &format!("SSH_ORIGINAL_COMMAND='create team/proj' {serve} alice"));
    w.refused(d, &bot, "", &format!("SSH_ORIGINAL_COMMAND='create team/other' {serve} bot"), "maintainer");
    w.refused(d, &bot, "", &format!("SSH_ORIGINAL_COMMAND='sh -c id' {serve} bot"), "no shell here");
    w.refused(d, &bot, "", &format!("SSH_ORIGINAL_COMMAND=\"git-upload-pack '../admin'\" {serve} bot"), "not a repository path");
    let me = w.ok(d, &bot, "", &format!("SSH_ORIGINAL_COMMAND='whoami team/proj' {serve} bot"));
    assert!(me.contains("kind agent") && me.contains("role contributor"), "{me}");

    // alice starts the project.
    w.ok(d, &alice, "team/proj", "git clone -q root/team/proj.git alice-proj 2>/dev/null");
    let ap = d.join("alice-proj");
    w.ok(&ap, &alice, "team/proj", "echo one > file && git add file && git commit -qm first && git push -q origin main");

    // The agent opens a topic, comments, and attaches a commit.
    w.ok(d, &bot, "team/proj", "git clone -q root/team/proj.git bot-proj");
    let bp = d.join("bot-proj");
    let opened = w.ok(&bp, &bot, "team/proj", "topicd open 'Fix the file' -m 'It says one.\nIt should say two.'");
    let t = topic_id(&opened);
    w.ok(&bp, &bot, "team/proj", &format!("topicd comment {t} -m 'Working on it.'"));
    assert!(w.ok(&bp, &bot, "team/proj", "topicd list").contains("[open] \"Fix the file\""));
    w.ok(&bp, &bot, "team/proj", &format!("echo two > file && git commit -qam fix && topicd attach {t} -m 'Says two now.'"));
    assert!(w.ok(&bp, &bot, "team/proj", "topicd list").contains("[in progress]"));

    // What the agent may not do.
    w.refused(&bp, &bot, "team/proj", "git push -q origin HEAD:refs/heads/feature", "member role");
    w.refused(&bp, &bot, "team/proj", &format!("topicd merge {t}"), "refused");
    w.refused(&bp, &bot, "team/proj", &format!("TOPICD_ROLE=maintainer topicd comment {t} -m hi"), "is contributor here");
    w.refused(
        &bp,
        &bot,
        "team/proj",
        &format!("TOPICD_KEY={} topicd comment {t} -m 'from a stranger'", mallory_key.display()),
        "does not know",
    );
    w.refused(&bp, &bot, "team/proj", &format!("git push -q origin :refs/topics/$(git for-each-ref --format='%(refname:lstrip=2)' refs/topics)"), "never deleted");
    w.refused(
        &bp,
        &bot,
        "team/proj",
        "r=$(git for-each-ref --format='%(refname)' refs/topics) && git push -q -f origin \"$r~1:$r\"",
        "append-only",
    );
    // A refused event is undone locally: three events remain (open, comment, code).
    assert!(w.ok(&bp, &bot, "team/proj", &format!("topicd read {t}")).contains("events 3"));

    // alice reads the topic with plain git, then merges it.
    w.ok(&ap, &alice, "team/proj", "topicd sync");
    let log = w.ok(&ap, &alice, "team/proj", "git log --format=%s --glob=refs/topics/");
    assert!(log.contains("topicd open: Fix the file") && log.contains("topicd comment: Working on it."), "{log}");
    let read = w.ok(&ap, &alice, "team/proj", &format!("topicd read {t}"));
    assert!(read.contains("| It should say two.") && read.contains("signature ok") && !read.contains("DOES NOT VERIFY"), "{read}");
    w.ok(&ap, &alice, "team/proj", &format!("topicd merge {t} -m 'Looks right.'"));
    assert!(w.ok(&ap, &alice, "team/proj", "topicd list merged").contains("[merged]"));
    assert_eq!(w.ok(&ap, &alice, "team/proj", "git fetch -q origin && git show origin/main:file").trim(), "two");

    // The agent sees the result over MCP.
    let requests = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"topic_list","arguments":{"state":"all"}}}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"topic_read","arguments":{"topic":"nope"}}}"#,
    ];
    std::fs::write(d.join("requests"), requests.join("\n") + "\n").unwrap();
    let replies = w.ok(&bp, &bot, "team/proj", "topicd mcp < ../requests");
    let lines: Vec<&str> = replies.lines().collect();
    assert_eq!(lines.len(), 4, "{replies}");
    assert!(lines[1].contains("\"topic_open\"") && lines[1].matches("\"inputSchema\"").count() == 7);
    assert!(lines[2].contains("[merged]") && lines[2].contains("\"isError\":false"), "{}", lines[2]);
    assert!(lines[3].contains("\"isError\":true"), "{}", lines[3]);

    let _ = std::fs::remove_dir_all(&w.dir);
}
