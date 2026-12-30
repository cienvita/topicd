//! Thin wrapper around the stock `git` binary. topicd never reads or writes git's storage itself.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub type Res<T> = Result<T, String>;

/// Variables `git receive-pack` sets for a hook. They must not leak into a command that
/// targets a different repository.
const HOOK_ENV: [&str; 5] = [
    "GIT_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_QUARANTINE_PATH",
    "GIT_WORK_TREE",
];

#[derive(Clone)]
pub struct Git {
    /// `None`: the repository git finds from the environment and current directory.
    dir: Option<PathBuf>,
}

pub struct Out {
    pub ok: bool,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

impl Git {
    pub fn here() -> Git {
        Git { dir: None }
    }

    pub fn at(dir: &Path) -> Git {
        Git { dir: Some(dir.to_path_buf()) }
    }

    fn command(&self) -> Command {
        let mut c = Command::new("git");
        if let Some(d) = &self.dir {
            for v in HOOK_ENV {
                c.env_remove(v);
            }
            c.arg("--git-dir").arg(d);
        }
        c
    }

    /// Runs git and returns its output whether or not it succeeded.
    pub fn try_run(&self, args: &[&str], stdin: Option<&[u8]>, env: &[(&str, &str)]) -> Res<Out> {
        let mut c = self.command();
        c.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
        c.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() });
        for (k, v) in env {
            c.env(k, v);
        }
        let mut child = c.spawn().map_err(|e| format!("cannot run git: {e}"))?;
        // Write stdin from a thread: git may fill its stdout pipe before reading all input.
        let writer = stdin.map(|data| {
            let mut pipe = child.stdin.take().expect("stdin was piped");
            let data = data.to_vec();
            std::thread::spawn(move || {
                let _ = pipe.write_all(&data);
            })
        });
        let out = child.wait_with_output().map_err(|e| format!("git failed: {e}"))?;
        if let Some(w) = writer {
            let _ = w.join();
        }
        Ok(Out {
            ok: out.status.success(),
            stdout: out.stdout,
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        })
    }

    pub fn run_env(&self, args: &[&str], stdin: Option<&[u8]>, env: &[(&str, &str)]) -> Res<Vec<u8>> {
        let out = self.try_run(args, stdin, env)?;
        if out.ok {
            Ok(out.stdout)
        } else {
            Err(format!("git {} failed: {}", args.first().unwrap_or(&""), out.stderr))
        }
    }

    pub fn run(&self, args: &[&str]) -> Res<Vec<u8>> {
        self.run_env(args, None, &[])
    }

    /// Output as text with the trailing newline removed.
    pub fn text(&self, args: &[&str]) -> Res<String> {
        Ok(String::from_utf8_lossy(&self.run(args)?).trim_end().to_string())
    }

    pub fn lines(&self, args: &[&str]) -> Res<Vec<String>> {
        Ok(self.text(args)?.lines().map(str::to_string).collect())
    }

    /// True when the command exits with 0, false on any other exit.
    pub fn check(&self, args: &[&str]) -> bool {
        self.try_run(args, None, &[]).map(|o| o.ok).unwrap_or(false)
    }

    pub fn config(&self, key: &str) -> Option<String> {
        self.text(&["config", "--get", key]).ok().filter(|s| !s.is_empty())
    }

    /// Length in hex digits of an object ID in this repository: 40 or 64.
    pub fn zero_oid(&self) -> String {
        let n = match self.text(&["rev-parse", "--show-object-format"]).as_deref() {
            Ok("sha256") => 64,
            _ => 40,
        };
        "0".repeat(n)
    }

    pub fn write_blob(&self, data: &[u8]) -> Res<String> {
        let out = self.run_env(&["hash-object", "-w", "--stdin"], Some(data), &[])?;
        Ok(String::from_utf8_lossy(&out).trim().to_string())
    }

    /// Reads several blobs named by revision expressions (`<commit>:<path>`) with one process.
    /// A missing object gives `None`.
    pub fn read_blobs(&self, names: &[String]) -> Res<Vec<Option<Vec<u8>>>> {
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let mut input = names.join("\n").into_bytes();
        input.push(b'\n');
        let out = self.run_env(&["cat-file", "--batch"], Some(&input), &[])?;
        let mut result = Vec::with_capacity(names.len());
        let mut pos = 0;
        for name in names {
            let end = out[pos..]
                .iter()
                .position(|b| *b == b'\n')
                .ok_or_else(|| format!("git cat-file: short output at {name}"))?;
            let header = String::from_utf8_lossy(&out[pos..pos + end]).to_string();
            pos += end + 1;
            if header.ends_with(" missing") {
                result.push(None);
                continue;
            }
            let mut parts = header.split(' ');
            let (_, kind, size) = (parts.next(), parts.next(), parts.next());
            let size: usize = size
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| format!("git cat-file: bad header '{header}'"))?;
            let body = out
                .get(pos..pos + size)
                .ok_or_else(|| format!("git cat-file: short body at {name}"))?;
            pos += size + 1;
            result.push(if kind == Some("blob") { Some(body.to_vec()) } else { None });
        }
        Ok(result)
    }
}
