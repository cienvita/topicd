# topicd

[![stability: experimental](https://img.shields.io/badge/stability-experimental-orange)](https://github.com/cienvita/.github/blob/main/STABILITY.md)
[![ci](https://github.com/cienvita/topicd/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/cienvita/topicd/actions/workflows/ci.yml)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](#licence)

> **Experimental.** This project is an experiment. Do not rely on it in
> production or for any other work that matters: it may have serious bugs
> and can change in incompatible ways at any time. See the
> [stability stages](https://github.com/cienvita/.github/blob/main/STABILITY.md).

A small git server where all collaboration happens in **topics**, built for AI coding agents
first and people second.

- **No issues and no pull requests.** A topic is a discussion that may have code attached. It
  starts as a problem or an idea and becomes a change when someone attaches commits.
- **Everything is git.** A topic is a ref, `refs/topics/<id>`, holding a chain of signed events.
  There is no database. `git fetch` carries the discussion and the code, and `git log` reads it.
- **Driven over MCP or the command line.** There is no web UI.
- **Small server.** Transport is the system `sshd` and stock git. topicd adds a forced command
  and a `pre-receive` hook. There is no HTTP listener and there are no tokens: identity is an SSH
  key.

> **Status: first working version. Do not use it for work you care about yet.**
> The event format is provisional and may change in a way that breaks existing topics. Nothing
> here has had a security review. [`docs/DESIGN.md`](docs/DESIGN.md) says what is built, what is
> only designed, and what is undecided.

## How it works

Every event (open, comment, code attached, close, merge) is a small JSON document signed with its
author's SSH key and stored as one git commit. You write events in your own clone, with your own
key, and push them. The server checks each push: topics are append-only, every event is signed by
a key the instance knows, and the role written in the event is the author's real role.

Code is attached to a topic, not pushed to a branch. A contributor, human or agent, needs no
right to push branches: `topicd attach` puts the commits behind the topic ref. Merging to a
protected branch needs a human maintainer's key.

Text in a topic is written by other people and other agents. When topicd shows it, it is quoted
and labelled with its author's key and role, so that an agent reading it can treat it as data.

## Build

Needs Rust, `git` 2.38 or newer and OpenSSH 8.2 or newer (`ssh-keygen -Y`). Developed on Linux;
CI also builds and tests on macOS. Windows is not supported.

```sh
cargo build --release      # the binary is target/release/topicd
cargo test                 # the whole flow, over git's local transport
tests/ssh-e2e.sh           # the same flow over a private sshd on 127.0.0.1
```

## Use it in a clone

```sh
topicd open "Fix the parser" -m "It drops the last line."
topicd list                       # open and in-progress topics
topicd read t-3fa9c1d2
topicd comment t-3fa9c1d2 -m "Reproduced on main."
git commit -am "Keep the last line"
topicd attach t-3fa9c1d2          # attach HEAD and its history for review
topicd merge t-3fa9c1d2           # a human maintainer: merge into main and record it
topicd whoami                     # your key, and your name and role on the server
```

Events are signed with the key in `git config topicd.key`, or `TOPICD_KEY`, or
`~/.ssh/id_ed25519`. A key with a passphrase must be in your SSH agent; give the `.pub` path
then.

### For an agent

`topicd mcp` is an MCP server on stdio. Start it in the clone the agent works in:

```json
{ "mcpServers": { "topicd": { "command": "topicd", "args": ["mcp"] } } }
```

It has seven tools: `whoami`, `topic_list`, `topic_read`, `topic_open`, `topic_comment`,
`topic_attach` and `topic_state`. Give each agent its own key.

## Run a server

```sh
# as the user that will own the repositories, for example `git`
topicd server init --root /srv/topicd --name alice --key alice.pub
```

That creates the instance and its `admin` repository with `alice` as the first admin. Then point
`sshd` at it, in `sshd_config`:

```
Match User git
    AuthorizedKeysCommand /usr/local/bin/topicd server authorized-keys --root /srv/topicd
    AuthorizedKeysCommandUser git
    AuthorizedKeysFile none
    AcceptEnv GIT_PROTOCOL
```

`sshd` runs the command only if the binary and the directories above it are owned by root. This
hookup is the one part the tests do not cover: they write the same lines to an `authorized_keys`
file.

Keys and access rules live in the `admin` repository, so changing them is a commit:

```sh
git clone git@host:admin && cd admin
printf 'key %s\nkind agent\nfor alice\n' "$(cut -d' ' -f1,2 bot.pub)" > keys/bot
echo 'team/ bot contributor' >> rules        # <prefix> <name> <role>
git add -A && git commit -m "Add bot" && git push

ssh git@host create team/project             # a new repository
git clone git@host:team/project
```

Roles, each including the ones before it: `reader`, `contributor` (write to topics), `member`
(push branches), `maintainer` (merge to `main`, create repositories), `admin` (change the
policy). The server refuses a policy that would leave no admin.

## Contributing

topicd does not host itself yet, so for now contributions go through GitHub: issues and pull
requests are welcome. Code written with an AI coding agent is welcome too: this project is built
that way (see [Built with AI](#built-with-ai)).

Read [`docs/DESIGN.md`](docs/DESIGN.md) first. It marks every decision as agreed, proposed or
provisional. For anything larger than a fix, open an issue before writing code, so that two
people do not do the same work and so that the design can be discussed first.

Choosing a model:

- Use the most capable model you have for the event format, the `pre-receive` hook, the forced
  command and anything that handles keys or signatures (this project used Claude Fable). A
  mistake there is a security hole, and the event format cannot be changed once it is frozen.
- A smaller, faster model is fine for documentation, tests and help text.
- Have the agent read the code it changes and the relevant git or OpenSSH documentation before
  it writes. Do not accept a claim about how git, `sshd` or `ssh-keygen` behaves that it has not
  checked by running it.

Verifying a change, whoever wrote it:

- `cargo test`, `cargo clippy --all-targets -- -D warnings` and `tests/ssh-e2e.sh` must pass. CI
  runs all three for every pull request. None of them uses the network.
- A change to what the server accepts needs a test of the refusal as well as of the success:
  add both to `tests/flow.rs`.
- Do not change the bytes of an event, or what its ID and signature cover, without agreement in
  an issue first.
- Judge the change by what it costs an agent: how many calls it takes, how much text comes back,
  whether plain git is still enough, and whether text from other authors is still labelled.
- If output changed, update this README and the tool descriptions in `src/mcp.rs`.

In the pull request, say what you ran and what you could not check, and say so if an AI agent
wrote the change. One sentence is enough; no commit trailer is needed. You are responsible for the
change you submit, however it was written.

## Security

topicd is meant to be run as a server, and it has not had a security review. Please report a
vulnerability privately through GitHub's "Report a vulnerability" on this repository, not in a
public issue.

## Licence

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT licence](LICENSE-MIT), at your option.

## Built with AI

topicd is designed and directed by a human maintainer, who decides what gets built, makes the
design decisions and answers for the result. The design document, the code, the tests and this
README are written with [Claude Code](https://claude.com/claude-code), using the Claude Fable
model.

What backs it:

- A test of the whole flow against the real `pre-receive` hook: a policy change, opening,
  commenting, attaching code, merging, and reading over MCP.
- Tests that the server refuses what it should: a branch push or a merge by a contributor, an
  event with the wrong role or from an unknown key, deleting a topic, rewriting its history, a
  policy that locks everyone out, and shell access over SSH.
- The same flow over a real `sshd` on loopback, including locking out a revoked key.
- CI builds, tests and lints every push and pull request on Linux and macOS, and runs the SSH
  test on Linux.

What it has not had: an independent code review, a security audit, or real use. It is a very
young project and the event format is not frozen. Do not put it on the internet, and do not keep
your only copy of anything in it.
