mod client;
mod event;
mod git;
mod hook;
mod mcp;
mod policy;
mod server;
mod sign;
mod store;

use git::Res;
use std::path::PathBuf;

const USAGE: &str = "topicd: a git server where all collaboration happens in topics

In a clone:
  topicd list [active|open|in-progress|merged|closed|all]
  topicd read <topic> [--limit N]
  topicd open <title> [-m <details>]
  topicd comment <topic> -m <text>
  topicd attach <topic> [<commit>] [-m <note>]     attach a commit (default HEAD) for review
  topicd close <topic> [-m <why>]
  topicd reopen <topic> [-m <why>]
  topicd merge <topic> [--into <branch>]           merge the code and record it (default main)
  topicd sync                                      exchange topics with the remote
  topicd whoami
  topicd mcp                                       MCP server on stdio

On the server:
  topicd server init --root <dir> --name <admin name> --key <public key file>
  topicd server authorized-keys --root <dir>       for sshd's AuthorizedKeysCommand
  topicd serve --root <dir> <name>                 the forced command
  topicd hook pre-receive
";

struct Args {
    positional: Vec<String>,
    flags: Vec<(String, String)>,
}

impl Args {
    fn parse(raw: &[String]) -> Res<Args> {
        let mut args = Args { positional: Vec::new(), flags: Vec::new() };
        let mut it = raw.iter();
        while let Some(a) = it.next() {
            if a.starts_with('-') && a.len() > 1 {
                let value = it.next().ok_or_else(|| format!("{a} needs a value"))?;
                args.flags.push((a.clone(), value.clone()));
            } else {
                args.positional.push(a.clone());
            }
        }
        Ok(args)
    }

    fn flag(&self, name: &str) -> String {
        self.flags.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()).unwrap_or_default()
    }

    fn need_flag(&self, name: &str) -> Res<String> {
        Some(self.flag(name)).filter(|v| !v.is_empty()).ok_or_else(|| format!("missing {name}\n\n{USAGE}"))
    }

    fn pos(&self, n: usize) -> String {
        self.positional.get(n).cloned().unwrap_or_default()
    }

    fn need_pos(&self, n: usize, what: &str) -> Res<String> {
        self.positional.get(n).cloned().ok_or_else(|| format!("missing {what}\n\n{USAGE}"))
    }
}

fn run(raw: &[String]) -> Res<String> {
    let command = raw.first().map(String::as_str).unwrap_or("");
    let a = Args::parse(&raw[1.min(raw.len())..])?;
    let root = || a.need_flag("--root").map(PathBuf::from);
    match command {
        "list" => client::Client::new()?.list(&a.pos(0), 50),
        "read" => client::Client::new()?.read(&a.need_pos(0, "topic")?, a.flag("--limit").parse().unwrap_or(20)),
        "open" => client::Client::new()?.open(&a.need_pos(0, "title")?, &a.flag("-m")),
        "comment" => {
            let body = if a.flag("-m").is_empty() { a.pos(1) } else { a.flag("-m") };
            client::Client::new()?.comment(&a.need_pos(0, "topic")?, &body)
        }
        "attach" => client::Client::new()?.attach(&a.need_pos(0, "topic")?, &a.pos(1), &a.flag("-m")),
        "close" | "reopen" => client::Client::new()?.set_state(&a.need_pos(0, "topic")?, command, &a.flag("-m"), ""),
        "merge" => client::Client::new()?.set_state(&a.need_pos(0, "topic")?, "merged", &a.flag("-m"), &a.flag("--into")),
        "sync" => client::Client::new()?.sync(),
        "whoami" => client::Client::new()?.whoami(),
        "mcp" => mcp::serve().map(|_| String::new()),
        "server" => match a.pos(0).as_str() {
            "init" => server::init(&root()?, &a.need_flag("--name")?, &PathBuf::from(a.need_flag("--key")?)),
            "authorized-keys" => server::authorized_keys(&root()?),
            _ => Err(USAGE.into()),
        },
        "serve" => server::serve(&root()?, &a.need_pos(0, "name")?),
        "hook" if a.pos(0) == "pre-receive" => hook::pre_receive().map(|_| String::new()),
        _ => Err(USAGE.into()),
    }
}

fn main() {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    match run(&raw) {
        Ok(out) => print!("{out}"),
        Err(e) => {
            // Git shows a hook's stderr to the pusher behind "remote: ", so the prefix
            // lets a client pick the reason out of git's own chatter.
            for line in e.lines() {
                eprintln!("topicd: {line}");
            }
            std::process::exit(1);
        }
    }
}
