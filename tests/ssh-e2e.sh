#!/bin/sh
# End-to-end test of topicd over a real sshd.
#
# Starts a private sshd as the current user on 127.0.0.1 (the system sshd is not touched),
# creates an instance, and drives it as two keys: alice (human admin) and bot (agent).
#
#   cargo build && tests/ssh-e2e.sh        (KEEP=1 keeps the work directory, PORT picks the port)
#
# sshd only runs an AuthorizedKeysCommand that is owned by root, which a build in a home
# directory is not. So this test writes the same lines to an authorized_keys file instead.
set -eu

BIN=${TOPICD_BIN:-$(cd "$(dirname "$0")/.." && pwd)/target/debug/topicd}
[ -x "$BIN" ] || { echo "build first: cargo build"; exit 1; }
PORT=${PORT:-22722}
W=$(mktemp -d "${TMPDIR:-/tmp}/topicd-e2e.XXXXXX")
ME=$(id -un)
URL="ssh://$ME@127.0.0.1:$PORT"
export PATH="$(dirname "$BIN"):$PATH" GIT_CONFIG_GLOBAL=/dev/null
unset SSH_AUTH_SOCK

say() { printf '\n== %s\n' "$*"; }
fail() { printf 'FAIL: %s\n' "$*"; exit 1; }
cleanup() { [ -f "$W/sshd.pid" ] && kill "$(cat "$W/sshd.pid")" 2>/dev/null; [ -n "${KEEP:-}" ] || rm -rf "$W"; }
trap cleanup EXIT

# as <who> <dir> <command...>: run a command with that person's key and identity.
as() {
    who=$1; dir=$2; shift 2
    ( cd "$dir" && GIT_SSH_COMMAND="ssh -F /dev/null -i $W/$who -o IdentitiesOnly=yes -o IdentityAgent=none -o UserKnownHostsFile=$W/known_hosts -o StrictHostKeyChecking=accept-new" \
        TOPICD_KEY="$W/$who" GIT_AUTHOR_NAME=$who GIT_AUTHOR_EMAIL=$who@invalid GIT_COMMITTER_NAME=$who GIT_COMMITTER_EMAIL=$who@invalid "$@" )
}
# refused <text> <who> <dir> <command...>: the command must fail and mention <text>.
refused() {
    want=$1; shift
    if out=$(as "$@" 2>&1); then fail "expected a refusal: $*"; fi
    printf '%s\n' "$out" | grep -q -- "$want" || fail "expected '$want' in: $out"
    printf 'refused as expected: %s\n' "$(printf '%s\n' "$out" | grep -- "$want" | head -1)"
}
keys() { "$BIN" server authorized-keys --root "$W/root" > "$W/authorized_keys"; }

say "keys and instance"
for k in host alice bot; do ssh-keygen -q -t ed25519 -N '' -C "$k" -f "$W/$k"; done
"$BIN" server init --root "$W/root" --name alice --key "$W/alice.pub" > /dev/null
keys

say "private sshd on 127.0.0.1:$PORT"
cat > "$W/sshd_config" <<CONF
Port $PORT
ListenAddress 127.0.0.1
HostKey $W/host
PidFile $W/sshd.pid
AuthorizedKeysFile $W/authorized_keys
PasswordAuthentication no
KbdInteractiveAuthentication no
UsePAM no
StrictModes no
AcceptEnv GIT_PROTOCOL
CONF
/usr/sbin/sshd -f "$W/sshd_config" -E "$W/sshd.log"
sleep 1

say "alice: who am I, and no shell"
as alice "$W" ssh -F /dev/null -p "$PORT" -i "$W/alice" -o IdentitiesOnly=yes -o IdentityAgent=none -o UserKnownHostsFile="$W/known_hosts" -o StrictHostKeyChecking=accept-new "$ME@127.0.0.1" whoami
refused "no shell here" alice "$W" sh -c "\$GIT_SSH_COMMAND -p $PORT $ME@127.0.0.1 'cat /etc/passwd'"
refused "no shell here" alice "$W" sh -c "\$GIT_SSH_COMMAND -p $PORT $ME@127.0.0.1"

say "alice: add the bot's key through the admin repo, create a project"
as alice "$W" git clone -q "$URL/admin" admin
printf 'key %s\nkind agent\nfor alice\n' "$(cut -d' ' -f1,2 "$W/bot.pub")" > "$W/admin/keys/bot"
echo 'team/ bot contributor' >> "$W/admin/rules"
as alice "$W/admin" sh -c 'git add -A && git commit -qm "Add bot" && git push -q origin main'
keys
as alice "$W" sh -c "\$GIT_SSH_COMMAND -p $PORT $ME@127.0.0.1 create team/proj"
as alice "$W" git clone -q "$URL/team/proj" alice-proj 2>/dev/null
as alice "$W/alice-proj" sh -c 'echo one > file && git add file && git commit -qm first && git push -q origin main'

say "bot: what it can see and do"
as bot "$W" sh -c "\$GIT_SSH_COMMAND -p $PORT $ME@127.0.0.1 repos"
as bot "$W" git clone -q "$URL/admin" bot-admin
refused "not write to it" bot "$W/bot-admin" sh -c 'echo "* bot admin" >> rules && git commit -qam takeover && git push -q origin main'
refused "no repository 'team/secret'" bot "$W" git clone -q "$URL/team/secret" x
as bot "$W" git clone -q "$URL/team/proj" bot-proj
as bot "$W/bot-proj" topicd whoami
T=$(as bot "$W/bot-proj" topicd open 'Fix the file' -m 'It says one. It should say two.' | grep -o 't-[0-9a-f]*')
as bot "$W/bot-proj" sh -c "echo two > file && git commit -qam fix && topicd attach $T -m 'Says two now.'"
refused "member role" bot "$W/bot-proj" git push -q origin HEAD:refs/heads/feature
refused "member role" bot "$W/bot-proj" topicd merge "$T"

say "alice: read it and merge it"
as alice "$W/alice-proj" topicd sync
as alice "$W/alice-proj" topicd read "$T"
as alice "$W/alice-proj" topicd merge "$T" -m 'Looks right.'
[ "$(as alice "$W/alice-proj" sh -c 'git fetch -q origin && git show origin/main:file')" = two ] || fail "main was not updated"

say "bot: sees the merge over MCP"
printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"e2e","version":"0"}}}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"topic_list","arguments":{"state":"all"}}}' > "$W/requests"
as bot "$W/bot-proj" sh -c "topicd mcp < $W/requests" | tail -1 | grep -q '\[merged\]' || fail "MCP did not show the merged topic"

say "revoking the bot's key locks it out"
echo 'revoked 2026-12-30' >> "$W/admin/keys/bot"
as alice "$W/admin" sh -c 'git commit -qam "Revoke bot" && git push -q origin main'
keys
refused "Permission denied" bot "$W/bot-proj" git fetch -q origin

printf '\nPASS\n'
