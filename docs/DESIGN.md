# topicd design

Status on 2026-12-30: a first working version exists. "What is built" near the end lists what it
does and what it leaves out. The owner asked for sensible choices to be made and then revised
against running code, so the choices in "Event format v0" and "What is built" are **provisional**.

Each decision below is marked **agreed** (the project owner said yes), **proposed** (suggested
in discussion, not yet confirmed) or **provisional** (chosen in order to build, expected to be
revised). Change the mark when that changes.

## What it is

A small git server, written in Rust, where all collaboration happens in one kind of object, the
**topic**. It has little or no web UI and is driven over MCP, so AI agents are its first users
and humans the second.

Goals, in order: secure, small, easy and cheap for an agent to use.

## Design rule: agent first (agreed)

Judge every choice by what it costs an agent: how many calls it takes, how many tokens come back,
whether plain git alone is enough, and whether text from untrusted authors is labelled as such.

## Topics (agreed)

- There are no issues and no pull requests, only topics.
- A topic is a subject of work: a discussion that may have code attached.
- A topic with no commits is a problem or an idea. It becomes a change when commits are attached.
- States: `open` (no commits), `in progress` (has commits), `merged`, `closed`.
- Topics link to other topics, in the same repo or another (`repo#id`). This covers one problem
  that takes several changes to fix.
- The default listing filters on state, so things awaiting review are not mixed with things nobody
  has started.

Why not issues plus pull requests: discussion gets split between the two, and many issues are a
pull request description written early. Why not "pull request" as the name: it promises a change,
which makes an empty one feel like a hack.

## Topic IDs (agreed)

- A topic's ID is the SHA-256 of the canonical bytes of its first event.
- It is shown as a short prefix, like git does, for example `t-3fa9c1`.
- No server hands out numbers, so a topic can be written offline and the ID is the same on every
  server that holds it.
- The ID is not the git commit ID of the first event (proposed), so it is the same in SHA-1 and
  SHA-256 repos and survives converting a repo between them.

## Storage: git only (proposed)

- There is no database. All state is git refs and objects.
- Each topic is one ref, `refs/topics/<id>`, pointing at an append-only chain of commits. Each
  commit is one event: opened, comment, review, state change, link, code attached.
- Each event is signed with its author's SSH key.
- The code under review is referenced from the event chain, so the topic ref alone keeps it
  reachable. Fetching or pushing that one ref carries the discussion and the code.
- Events record the head of the code each time it changes, so a force-push leaves a trail.
- Listings are computed from the refs. Any index is a cache that can be rebuilt.
- Backup and mirroring are `git fetch`.

## Event format v0 (provisional)

Implemented in `src/event.rs` and `src/store.rs`, checked by `src/hook.rs`. Not frozen: the
owner has not agreed it, and it may be rewritten after use. Once frozen it is permanent.

- **Bytes.** An event is a JSON object stored as a git blob. Its ID is the SHA-256 of the blob's
  bytes exactly as stored, and the signature covers the same bytes. Nothing is re-encoded to
  check either, so there are no canonical-JSON rules. Writers emit compact JSON with sorted keys.
- **Where it lives.** Each event is one commit whose tree holds two blobs: `event` and `sig`.
  The topic ref `refs/topics/<id>` points at the newest event, and `<id>` is the ID of the first.
- **Signature.** `sig` is an SSH signature (`ssh-keygen -Y sign`, namespace `topicd`) by the key
  named in the event. It is checked against that key alone, so it does not matter who delivered
  the event. Git's own commit signatures are not used.
- **Fields in every event.** `v` (0), `type`, `time` (seconds since 1970, from the client), `key`
  (the author's public key, `<type> <base64>`), `role` (the author's role in this repo when
  writing; the server refuses a wrong one), and optionally `name` (self-declared, unverified).
  Every event but the first also has `topic` (the topic ID) and `prev` (a list of the IDs of the
  events it follows).
- **Types.** `open` (`title`, `body`), `comment` (`body`), `code` (`head`, `body`), `close`,
  `reopen`, `merge` (`into`, `commit`, `body`), `link` (`to`). The set is open: the server
  checks the common fields of an unknown type and otherwise lets it through.
- **Order.** The first parent of an event commit is the previous event, and `prev` names it by
  event ID, not commit ID. `prev` is a list so that two diverged chains can be joined later; the
  server accepts only linear topics for now. A second writer is refused, syncs and repeats.
- **Attaching code.** A `code` event names a commit in `head` and has it as its second parent.
  That keeps the code and its history reachable from the topic ref, so one push carries both and
  a contributor needs no right to push branches.
- **Merging.** A `merge` event names the branch and the commit that contains the topic's code.
  `topicd merge` fast-forwards or makes a merge commit, then pushes the branch and the topic in
  one atomic push. The server checks that the branch contains that commit, that the commit
  contains the topic's code, and that a human maintainer key signed.
- **State** is computed: `merged` if any `merge` event, else `closed` after a `close` not followed
  by a `reopen`, else `in progress` if any `code` event, else `open`.
- **Readable with plain git.** The commit message is a readable copy of the event (`git log
  refs/topics/<id>`). It is derived from the event bytes, and the server refuses a commit whose
  message differs, so it cannot say something the signed event does not.
- **Retries.** The commit uses a fixed identity and the event's time, so one event always gives
  the same commit, and opening the same topic twice is a no-op.
- **Not solved.** `head` and `commit` are git commit IDs, so those events differ between a SHA-1
  and a SHA-256 copy of a repo. The topic ID does not, since an `open` event names no commit.

## Transport and MCP (proposed)

- The git protocol is not reimplemented. The system `sshd` and stock `git-upload-pack` and
  `git-receive-pack` do the transport.
- There is no HTTP listener, no OAuth and no tokens. Identity is the SSH key.
- **MCP runs on the agent's machine (provisional).** `topicd mcp` is a stdio server started
  inside a clone. It signs events with the agent's own key and exchanges them with `git fetch`
  and `git push`. This settles who signs an event created over MCP: the author does, end to end,
  and the server never holds anyone's private key. The server's whole surface is `sshd`, stock
  git and the `pre-receive` hook. Cost: every agent needs the `topicd` binary and a clone, and a
  listing fetches all topic refs.
- MCP on the server (`ssh git@host topicd`) is not built. It would serve agents with no clone,
  and would need an answer to who signs.
- One Rust binary is the client, the MCP server, the SSH forced command and the `pre-receive`
  policy check.
- `sshd` should have `AcceptEnv GIT_PROTOCOL`. Without it git falls back to protocol v0, which
  lists every ref on each fetch (costly with many topics) and clones an empty repo onto the wrong
  default branch. Seen in the SSH test on 2026-12-30.
- An agent that has only git can still take part: topics are refs it can fetch and push.
- Nothing on an instance is public. With no HTTP listener and `sshd` refusing unknown keys, there
  is no anonymous read: "who can read a repo" always means "which known keys". A project that
  wants the world to clone it mirrors the repo, topic refs included, to a public git host.

## Policy enforcement (proposed)

Three checkpoints, all in the one binary. `sshd` authenticates and stock git transfers.

1. **`sshd` decides who you are.**
   - Everyone connects as one Unix user, `git`. Each known key is tied to a forced command, for
     example `command="topicd serve --key <key-id>",restrict`, so no key gets a shell, port
     forwarding or an agent.
   - Keys live in the `admin` repo. `sshd` asks topicd for them live (`AuthorizedKeysCommand`),
     so there is no generated `authorized_keys` file to go stale.
   - Unknown keys are rejected by `sshd`, before topicd runs.
2. **The forced command decides what you may start.**
   - It reads `SSH_ORIGINAL_COMMAND` and accepts only `git-upload-pack <repo>`,
     `git-receive-pack <repo>` or `topicd` (MCP).
   - It checks the repo path against the prefix rules: read access to fetch, any write role to
     push.
   - It then runs stock git, passing the key ID and role to the hook through the environment.
   - Read control is per repo. Git has no hook for fetch, and hidden refs are not a security
     boundary, so there are no per-branch read rules.
3. **`pre-receive` decides what a push may change.** Git gives the hook each ref's old and new
   value, with the new objects in quarantine. One rejection refuses the whole push.
   - `refs/heads/*`: needs member; protected branches need maintainer.
   - `refs/topics/<id>`: append-only (the old tip is an ancestor of the new one, no deletion);
     every new event has a valid signature from a known key; the role written in each event
     matches the signer's real role; the ID equals the hash of the first event.
   - `refs/meta/config` and the `admin` repo: maintainer or admin only, judged by the policy as
     it was before the push.

MCP writes call the same check function, so there is one set of rules.

Still to settle:

- **Pusher and author.** SSH proves who delivered a push; the event signature proves who wrote
  it. They differ for mirrors and fetched topics, so permission to deliver and authorship are
  checked separately.
- **"Merge needs a human key."** A key alone does not show whether a human or an agent holds it.
  Hardware keys (`sk-ssh-ed25519`) carry a touch flag in each signature that the hook can
  require. Otherwise "human" is only a label in the `admin` repo.
- **Size limits.** `pre-receive` runs after the upload, so a byte cap also needs git's
  `receive.maxInputSize`.
- **The `git` user.** Anyone with a shell as that user bypasses all three checkpoints.
- **LFS, if added.** Its upload command passes through checkpoint 2 and needs its own size and
  permission check there, since `pre-receive` never sees those files.

## Repos, orgs and metadata (proposed)

- There is no org object. A repo is a path on disk and paths may contain slashes
  (`cienvita/topicd.git`), so an "org" is a path prefix. Permissions are rules on prefixes.
- There are no teams and no accounts beyond SSH keys.
- One instance is one trust domain. A group with different admins runs its own instance.
- A topic belongs to exactly one repo. Work that spans repos goes in an ordinary repo, by
  convention called `meta`, which may hold no code.
- Per-repo settings live in that repo's `refs/meta/config`: description, protected branches, who
  may merge, and which server is the repo's home (see Federation).
- Instance settings live in an `admin` repo. A policy change is then a topic, reviewed and merged
  like code. See the next section.

## The `admin` repo (proposed)

- Only the exact top-level path `admin` is reserved. `cienvita/admin` is an ordinary repo. The
  name is fixed, not configurable, so an agent never has to discover where policy lives.
- `topicd init` creates it and takes the first admin's public key.
- It holds:
  - keys, one file per key: the public key, a name, whether it is a human or an agent key, and
    whether a hardware touch is required;
  - prefix rules: which key has which role on which path prefix;
  - allowed peers, once federation exists;
  - instance limits: size and rate caps.
- It does not hold per-repo settings (those are in each repo's `refs/meta/config`) or secrets.
  The server has only public keys and issues no tokens, so there are no secrets to store.
- **Lockout.** `pre-receive` refuses a policy that does not parse or that leaves no admin. The
  last resort is a local shell on the server.
- **Removed keys.** A key is marked revoked with a date, not deleted, so old events signed by it
  still verify.
- **Read access.** Every known key may read it, because checking an event's signature needs the
  signer's public key, and a mirror or an agent with plain git must be able to do that. Security
  must not depend on its contents being hidden. An instance may also publish it by mirroring it to
  a public host; topicd itself has no anonymous access. What becomes visible: who has access and
  in which role, the peer list, the limits, and the discussion in its topics. MCP still answers
  "who am I and what may I do" in one call, so agents need not read it.
- **Delegation.** With one `admin` repo, a maintainer of `cienvita/` cannot add members without
  an instance admin merging the change. This fits "one instance is one trust domain". Reserving
  `admin` under every prefix would lift the limit and is not planned for the first versions.

## Roles (proposed)

| Role | May |
|---|---|
| contributor | create topics and append to them |
| member | also push branches |
| maintainer | also merge to protected branches |

Agents get their own keys. Merging to a protected branch needs a human key or signature.

## Forks and outside contributions (proposed)

- There are no server-side forks. A contribution is a push of one topic ref to one remote.
- A "patch" is not a separate object. It is a topic from someone with the contributor role.
- Strangers contribute by pull, not push: they publish the topic on their own instance or any git
  host, and this instance fetches it from a peer it has allowed. `sshd` never accepts unknown keys.
- A real fork, a project going its own way, is a clone hosted elsewhere. Its topics come with it.
- Every event carries its author's role, so MCP output can label text from outsiders as untrusted.

## Public mirrors

- **The model (agreed 2026-12-29).** An instance is private to its operator, the way kernel
  development keeps its own infrastructure. Anything the public needs to see is on a mirror at
  any public git host (GitHub, GitLab, Bitbucket and so on). topicd gains no anonymous access.
- **Mechanics (proposed).**
  - A repo lists its mirror URLs in `refs/meta/config`. After each accepted push, topicd pushes
    the branches, tags and `refs/topics/*` to each mirror.
  - Mirroring is one way. The instance never treats a mirror as a source, and anything pushed
    straight to a mirror is overwritten.
  - The mirror host must take the repo's hash format. For GitHub that means creating the mirror
    as SHA-256 (see SHA-256). Whether a host stores and serves `refs/topics/*` is to be tested
    per host.
  - Pushing to a mirror needs a credential for that host, such as a deploy key. This is the one
    secret the server holds. It is a file on disk, not in the `admin` repo.
  - `refs/meta/config` and the `admin` repo are mirrored only if the operator chooses to.

## Pull requests from strangers: the intake service (proposed)

How a stranger contributes when the instance is private:

1. They clone the public mirror.
2. They commit a change and create a topic in their own clone with the `topicd` tool, signed with
   their own SSH key. No server is needed, since the ID comes from the content.
3. They push the topic ref to any public repo of their own, such as a fork of the mirror.
4. They ask for a pull by sending the repo, the URL and the topic ID to the intake service.
5. A member, or a member's agent, imports it with one MCP call. The import is an event signed by
   the member, and every event from the stranger is marked as from an outsider.
6. Replies reach the stranger through the mirror. The stranger's replies are fetched again from
   their repo.

A stranger who keeps contributing gets a key in `admin` as a contributor and pushes directly.

The intake service:

- It is a small HTTP service, separate from topicd and optional. It runs as its own user with no
  access to the repos, and may run on another machine. Breaking into it gains only the ability to
  add junk to a queue. topicd itself still has no HTTP listener.
- One request with three fields: repo, URL, topic ID. Repeating a request is a no-op, since the
  queue is keyed by topic ID.
- It only queues and never fetches. topicd reads the queue and fetches at its own pace.
- Spam is limited by proof of work, which an agent can pass with no account, no email and no
  human step. The sender finds a nonce so that the hash of repo, URL, topic ID and date starts
  with enough zero bits. Checking is one hash, with no challenge round trip and nothing stored.
  The difficulty is an instance limit in `admin`.
- topicd fetches only from an allowlist of hosts, for example the hosts the repo is mirrored to.
  This stops requests aimed at internal addresses.
- The queue is a spool directory, not git. Nothing enters a repo until it is fetched and checked.
  Losing the queue loses only pending requests.
- After the fetch, a topic is shown to members only if its signature is valid, its commits build
  on a commit the repo already has, and it fits the size limits.

Limits of this:

- Proof of work caps volume, not quality. Outsider text stays labelled untrusted.
- Plain SHA-256 favours attackers with GPUs over a contributor on a laptop. A memory-hard
  function narrows the gap. Which function to use is not decided.
- An unknown key shows that one person wrote all the events, not who they are.
- Each round trip goes through the stranger's repo, the instance and the mirror, so it is slow.
- People will still open pull requests on the mirror. Its README must say how to contribute.

Considered and not chosen: an SSH user that accepts any key and can only submit a request. It
needs no HTTP or TLS code and proves the sender holds the key, but it lets unknown keys reach
`sshd` and is harder to move off the box.

## Durability (proposed)

Only the bundle step has been tested (below). The git settings are from memory.

Incremental bundles, tested 2026-12-29 with git 2.43 in a SHA-256 repo: `git bundle create
inc.bundle --all ^<tip> ^<tip> ...`, with every ref tip from the previous run excluded, gives a
bundle of only the new commits and the refs that moved or were added. Fetching the full bundle
and then the incremental into an empty bare repo restored every ref and passed `git fsck`. Git
keeps no record of the previous run, so topicd must store those tips itself. With nothing new,
git stops with "Refusing to create empty bundle", which the backup command must treat as success.

What has to survive:

- The repos, including `admin`. This is everything that matters.
- A few files outside git: the server's SSH host keys, the mirror deploy key, the `sshd` setup.
  They are small and rarely change, and need their own backup.
- Disposable: the intake queue and any index cache.

On one machine:

- `core.fsync=all`, so an acknowledged push survives a power cut. Git's default does not force
  every object and ref update to disk.
- `receive.fsckObjects`, so malformed objects are refused at push time.
- Garbage collection repacks but never prunes. Nothing becomes unreachable by design (topics are
  append-only and events record every code head), and this avoids git's race between pruning and
  a concurrent push.
- `core.logAllRefUpdates=always`, so every ref change in a bare repo is recorded: an audit trail
  and a way back from a bad update.
- Git detects a corrupted object by its hash but cannot repair it. That needs a second copy.

Beyond one machine:

The expected host is an ordinary cloud VM whose disks sit on the provider's redundant storage.
With synced writes, that covers a failed disk and a power cut. It does not cover a mistake or a
topicd bug (written to every disk at once), a break-in, the loss of the host or site, the loss of
the provider account, or silent corruption. So:

- **Required: backups off the box.** `topicd backup <dir>` writes git bundles: a full bundle of
  each repo, then incremental bundles holding only what is new since the last one. A bundle is a
  consistent, verifiable file, unlike a copy of a repo directory taken during a push. Bundles are
  never rewritten, so any file tool sends only the new ones. Run hourly, the worst case is an
  hour of loss.
- topicd does not ship the bundles. The operator sends the directory to a different provider or
  account with rsync, restic, borg or similar, which also covers encryption, retention and the
  files outside git. Example: a Hetzner Storage Box, which takes SFTP, rsync, borg and restic but
  cannot be a git remote, so it can hold backups and not a replica.
- **Optional: a replica.** After each accepted push, topicd pushes all refs to a private second
  git host. This is the mirror code pointed at a private target. It narrows the worst case from
  the backup interval to a few seconds. It copies a mistake faithfully, so it does not replace
  the backups.
- **Optional: the provider's snapshots or backup service.** They help after a mistake, but share
  the provider and the account, so they do not replace the backups either.
- **Optional: ZFS or btrfs under the repos.** An operator choice. topicd does not depend on it
  and runs on any filesystem. Not tested here.
  - Adds: checksums on every block, which catch corruption in ref files, reflogs and config that
    git's object hashes do not cover; cheap local snapshots every few minutes, a quick way back
    from a mistake or a topicd bug; a clean point-in-time copy of a repo; and with ZFS,
    `zfs send` of changed blocks to a second ZFS machine, which can serve as the replica and
    covers the files outside git.
  - Does not add: repair on a single volume (that needs a mirror of two volumes or `copies=2`);
    protection from a break-in, since root can destroy snapshots; protection from losing the
    host, site or account; space savings, since git packs are already compressed. A Storage Box
    cannot receive a `zfs send` stream, so bundles still go there.
  - Costs: ZFS is an out-of-tree kernel module (ready-built on Ubuntu, rebuilt at each kernel
    update elsewhere), and its cache wants memory on a small VM. Simplest as a separate data
    volume for the repos. btrfs is in the kernel and gives the same checksums and snapshots.
  - It does not replace the backups.
- A public mirror is not a backup: it may not hold `admin` or private repos.

Known gaps:

- **Events created over MCP.** A push from a git client is also held by the pusher and can be
  pushed again. An event created over MCP exists only on the server until the next backup, or
  for a few seconds with a replica. The first versions accept this. The alternative is for MCP
  writes to return only after a replica has them.
- **Rollback.** Signed events and IDs from content let a restored copy be checked without
  trusting the backup host: it cannot forge or alter events. It can hand back an older state, and
  detecting that is unsolved.
- **Long bundle chains.** A restore needs the full bundle and every incremental after it, so a
  new full bundle is written from time to time. How often is not decided.

Not planned: synchronous replication across several nodes. It is what large forges do, and it
conflicts with "small".

## Federation (proposed)

- There is no federation protocol. Servers exchange topics with `git fetch` and `git push`.
- The canonical name of a topic is always `refs/topics/<id>`, with no domain in it. A domain in
  the name would give one topic a different name per server and break links when a server moves.
- What a peer last said is kept on tracking refs, `refs/peers/<domain>/topics/<id>`, the way
  `refs/remotes/origin/*` works for branches. The canonical ref is the union of all peers' events.
- Trust comes from the signing key. The domain is only a label for where something came from.
- Branches need one home. Each repo names one server that may merge to its protected branches.
  Other servers are mirrors that accept topics.
- Not built in the first versions. The event format must allow it from the start: IDs from
  content, signed events, and events that merge by union.

## SHA-256 (proposed)

- topicd serves both SHA-1 and SHA-256 repos, since git does the object work.
- New repos default to SHA-256, with a per-repo switch.
- A SHA-256 repo cannot push to or fetch from a SHA-1 one, so the format is chosen once per repo.
- GitHub accepts SHA-256 repos (preview), tested on 2026-12-29 with git 2.43: push, `ls-remote`
  and clone of a private test repo all worked. The format is fixed when the GitHub repo is
  created and defaults to SHA-1: create it with `hash_algorithm=sha256`
  (`gh api -X POST user/repos -f name=NAME -f hash_algorithm=sha256`). `gh repo create` makes a
  SHA-1 repo, and pushing to that fails with "the receiving end does not support this
  repository's hash algorithm". topicd's own repo is SHA-256 (created that way on 2026-12-29).
- topicd's own GitHub repo is SHA-256, and GitHub Actions (`actions/checkout@v7`) built and tested
  it on Linux and macOS on 2026-12-30. `cargo install --git` on a SHA-256 repo is untested.
- Git 2.43 creates SHA-256 repos correctly (tested) and defaults to SHA-1.

## Large files: no LFS for now (agreed)

- Git LFS is left out of the first versions (agreed 2026-12-29).
- It could be added later without an HTTP listener: since Git LFS 3.0 the client can transfer over
  SSH (`ssh git@host git-lfs-transfer <repo> upload|download`), which the forced command would
  allow. Not tested here. The older `git-lfs-authenticate` mode needs HTTP and tokens.
- Cost if added: LFS files live outside git objects, so `git fetch` no longer backs up or mirrors
  everything, a topic ref carries only pointers, `pre-receive` cannot see file sizes, and an agent
  with plain git gets pointer files.
- Partial clone (`--filter=blob:limit=...`, needs `uploadpack.allowFilter`) keeps large files in
  git and is the suggested first answer (proposed).
- Nothing in the event format depends on this.

## Agents working together (proposed)

Agents from different vendors already share MCP, plain git and one key each. Added on top, each
as an event type:

- **Claims with an expiry.** "This key is working on this topic until 15:00." It stops two agents
  doing the same work, and a crashed agent's claim runs out by itself. Advisory.
- **Handoff summaries.** The current state: what is done, what is next, how to verify. Another
  agent picks up from the latest summary without rereading the thread, and every read costs
  fewer tokens.
- **Waiting on.** Each topic records who it waits on: a key, a role, or "a human". This replaces
  assignees, review requests and labels. The default listing is "what is waiting on me".
- **Reviews bound to a commit.** A review names the code head it looked at, so a later push
  invalidates it. Policy can require a review from a different principal than the author.
- **Who is behind a key.** The `admin` record of an agent key names the human it acts for. The
  harness and model are self-declared and shown as unverified.
- **Agents do not trust each other.** One agent's text is another's input, so text is labelled
  between agents as it is for outsiders. Keeping merges on a human key limits the damage.

## Other help for agents and harnesses (proposed)

- **Few, small tools.** Every MCP tool definition costs context in every session. At most six to
  eight.
- **Bounded reads.** Summary first, then the events after it, with a limit and a cursor. Diff
  statistics before diffs.
- **Safe retries.** IDs come from content, so repeating a write after a timeout is a no-op. The
  timestamp must then come from the client.
- **Errors that state the fix.** A rejected push names the rule and what to do in one line, since
  an agent with plain git sees only stderr.
- **Ask before working.** One call answers who am I, what may I do, and what the limits are.
- **Signed check results.** An agent or a runner attests "ran the tests at this commit: pass".
  This is a candidate answer to the CI open question.
- **Trusted repo instructions.** One call returns the repo's contribution rules from a protected
  branch, kept apart from untrusted topic text.

## Agents that can only reach HTTPS (proposed)

Many cloud agent sandboxes allow HTTPS out and not SSH, so they cannot reach an instance. How
each product behaves has not been checked.

- The first versions add no HTTP to topicd for this.
- Such an agent works through a relay on any git host it can reach over HTTPS: it reads a mirror
  (a private one for private repos), writes signed events and commits into a repo there, and the
  instance fetches them. This is the mechanism strangers and federation already use.
- If the agent's key is in `admin`, its fetched events count with its real role, because trust
  comes from the event signature and not from the connection that delivered it.
- Cost to the agent: it needs the `topicd` tool in its sandbox, has no MCP calls (it reads with
  git, which costs more tokens), and waits for the instance to fetch.
- SSH on port 443 is an operator setting that gets through firewalls, but not through an HTTP
  proxy with an allowlist.
- Possible later: a separate, optional HTTP gateway for MCP and git, like the intake service. It
  needs tokens or OAuth, which the design has avoided, so it waits for real demand.

## Open questions

- **Event encoding.** Answered provisionally in "Event format v0". It fixes topic IDs and
  signatures, so it cannot change once frozen. Requirements gathered:
  - The set of event types is open. An unknown type is kept, still verifies, and is ignored by
    older versions.
  - The only identity in an event is the author's key. Everything else about the author is
    looked up or self-declared.
  - The timestamp comes from the client, for safe retries and expiring claims.
  - The signature must be checkable without knowing who delivered the event, so that events
    fetched from a relay, a peer or a stranger are judged by their signer.
  - Reviews, checks and code heads name commits, and commit IDs differ between SHA-1 and SHA-256
    repos. This conflicts with a topic surviving conversion between the two. Unsolved.
- **Signatures.** Answered provisionally: the signature covers the event bytes, not the commit.
- **Prompt injection.** Topic text is untrusted input read by agents. Labelling by role is a
  start; what else?
- **CI.** Running code on push is the usual way a secure server stops being secure. Leave it out,
  or accept only signed results from outside runners?
- **Abuse limits.** Size and rate limits for contributors, and for topics fetched from peers.
- **Concurrent events.** On one server: refused, the writer syncs and repeats. Across servers:
  `prev` is a list so chains can be joined, but joining and ordering are not designed.

## What is built (provisional, 2026-12-30)

One binary, about 1,900 lines of Rust, with `serde_json`, `sha2` and `base64` as its only
dependencies. Git and SSH work is done by the stock `git` and `ssh-keygen`.

- **Client, in a clone:** `topicd open`, `comment`, `attach`, `close`, `reopen`, `merge`, `list`,
  `read`, `sync`, `whoami`.
- **MCP:** `topicd mcp` with seven tools: `whoami`, `topic_list`, `topic_read`, `topic_open`,
  `topic_comment`, `topic_attach`, `topic_state`.
- **Server:** `topicd server init` (creates the instance and its `admin` repo),
  `topicd server authorized-keys` (for `sshd`), `topicd serve` (the forced command: fetch, push,
  `whoami`, `repos`, `create`), and the `pre-receive` hook.
- **Policy files in `admin`:** `keys/<name>` (key, kind, for, revoked) and `rules`
  (`<prefix> <name> <role>`). Roles: reader, contributor, member, maintainer, admin.

Tested:

- `cargo test` runs the whole flow over git's local transport with the real hook: policy change,
  lockout refused, open, comment, attach, merge, MCP, and each refusal (branch push by a
  contributor, wrong role, unknown key, topic deletion, history rewrite, shell access).
- `tests/ssh-e2e.sh` runs the flow over a private `sshd` on localhost, started as the current user,
  including key revocation.

Choices made in order to build, not yet agreed:

- Protected branches are `main` and `master`. `refs/meta/config` is not read.
- Closing or reopening needs the topic's opener or a member.
- A revoked key can no longer sign new events. Its old events stay, but are not rechecked.
- Creating a repo needs maintainer on its path. New repos are SHA-256 unless `--sha1`.
- One event is at most 256 KiB.

Not built: federation, mirrors, the intake service, backups, claims, summaries, "waiting on",
reviews, checks, links between repos, hardware-key enforcement, per-repo settings, server-side
MCP.

Known weaknesses:

- `AuthorizedKeysCommand` is untested. `sshd` runs it only from a root-owned path, so the SSH
  test writes the same lines to an `authorized_keys` file.
- Each signature check starts `ssh-keygen`, and a listing starts git twice per topic. Fine for
  tens of topics, slow for thousands.
- The rule that an agent key with the maintainer role cannot merge is implemented and untested.

## First slice

Done, and passed: the topic store, the MCP server and tests, plus the SSH wiring that was planned
for later. See "What is built".

A cheap way to test the workflow before much code exists: turn issues off on a Forgejo repo and
drive it through an existing Forgejo MCP server for a couple of weeks.

## Prior art

- **Radicle** (`heartwood`, Rust): peer-to-peer, collaboration objects stored in git, per-peer
  namespaces keyed by signing key.
- **git-appraise**, **git-bug**: reviews and bugs stored as git objects.
- **Gerrit**: `refs/meta/config` for per-repo settings, and creating a change by pushing to a
  special ref.
- **gitolite**: an admin repo holding keys and access rules.
- **Scion** (Anthropic, internal): a version control system that replaced git for Anthropic's
  main monorepo, built for agents that are always online. Most operations run on the server, so
  clients download little. It answers a scale problem (reportedly over 30,000 merged changes a
  day) that topicd does not have, and gives up the offline clones topicd relies on. The idea that
  carries over: an agent should not need to download a repo to work on it. Known here only from
  press reports read on 2026-12-29 (devops.com, techspot.com, heise.de), not from Anthropic's own
  account.
- **ayllu**, **rgit**: small Rust forges and viewers. **GitArena**, **Gill**: Rust forges that
  looked stalled.
