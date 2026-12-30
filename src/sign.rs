//! SSH keys and signatures, done by the stock `ssh-keygen -Y`.

use crate::git::Res;
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

/// The namespace every topicd signature is made in, so a signature made for another purpose
/// (a git commit, a file) cannot be replayed as an event.
pub const NAMESPACE: &str = "topicd";

pub fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// Reduces a public key line to `<type> <base64>`, dropping options and the comment.
/// Refuses anything that is not plainly a key, because keys are written into `authorized_keys`.
pub fn normalize_key(line: &str) -> Res<String> {
    let mut parts = line.split_whitespace();
    let (kind, data) = match (parts.next(), parts.next()) {
        (Some(k), Some(d)) => (k, d),
        _ => return Err("not a public key: expected '<type> <base64>'".into()),
    };
    let kind_ok = kind.len() <= 64
        && (kind.starts_with("ssh-") || kind.starts_with("ecdsa-") || kind.starts_with("sk-"))
        && kind.chars().all(|c| c.is_ascii_alphanumeric() || "-@.".contains(c));
    if !kind_ok {
        return Err(format!("not a public key: unknown key type '{kind}'"));
    }
    if data.len() > 8192 || STANDARD.decode(data).is_err() {
        return Err("not a public key: bad base64".into());
    }
    Ok(format!("{kind} {data}"))
}

/// The `SHA256:...` fingerprint OpenSSH prints for a key.
pub fn fingerprint(key: &str) -> String {
    let data = key.split(' ').nth(1).unwrap_or("");
    match STANDARD.decode(data) {
        Ok(raw) => format!("SHA256:{}", STANDARD_NO_PAD.encode(Sha256::digest(raw))),
        Err(_) => "SHA256:?".into(),
    }
}

/// Reads the public half of a key file. Accepts a private key path or a `.pub` path.
pub fn public_key(key_file: &Path) -> Res<String> {
    let name = key_file.to_string_lossy().to_string();
    let pub_path = if name.ends_with(".pub") { key_file.to_path_buf() } else { PathBuf::from(format!("{name}.pub")) };
    if let Ok(text) = std::fs::read_to_string(&pub_path) {
        return normalize_key(&text);
    }
    let out = Command::new("ssh-keygen")
        .args(["-y", "-f", &name])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run ssh-keygen: {e}"))?;
    if !out.status.success() {
        return Err(format!("cannot read signing key {name}: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    normalize_key(&String::from_utf8_lossy(&out.stdout))
}

/// Signs `data` with the key file. With a `.pub` path the private key comes from the SSH agent.
pub fn sign(key_file: &Path, data: &[u8]) -> Res<Vec<u8>> {
    let mut child = Command::new("ssh-keygen")
        .args(["-Y", "sign", "-q", "-n", NAMESPACE, "-f"])
        .arg(key_file)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run ssh-keygen: {e}"))?;
    child.stdin.take().expect("stdin was piped").write_all(data).map_err(|e| e.to_string())?;
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() || out.stdout.is_empty() {
        return Err(format!(
            "cannot sign with {}: {}. Set the key with `git config topicd.key <path>` or TOPICD_KEY.",
            key_file.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(out.stdout)
}

static COUNTER: AtomicU32 = AtomicU32::new(0);

/// True when `sig` is a valid signature of `data` by exactly `key`.
pub fn verify(key: &str, data: &[u8], sig: &[u8]) -> bool {
    let Ok(key) = normalize_key(key) else { return false };
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("topicd-verify-{}-{n}", std::process::id()));
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let allowed = dir.join("allowed");
    let sig_file = dir.join("sig");
    let ok = std::fs::write(&allowed, format!("author {key}\n")).is_ok()
        && std::fs::write(&sig_file, sig).is_ok()
        && run_verify(&allowed, &sig_file, data);
    let _ = std::fs::remove_dir_all(&dir);
    ok
}

fn run_verify(allowed: &Path, sig_file: &Path, data: &[u8]) -> bool {
    let child = Command::new("ssh-keygen")
        .args(["-Y", "verify", "-q", "-n", NAMESPACE, "-I", "author", "-f"])
        .arg(allowed)
        .arg("-s")
        .arg(sig_file)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return false };
    if child.stdin.take().expect("stdin was piped").write_all(data).is_err() {
        return false;
    }
    child.wait().map(|s| s.success()).unwrap_or(false)
}
