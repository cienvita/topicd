# topicd

A small git server in Rust where all collaboration happens in topics, driven over MCP.
The design, with what is agreed and what is only proposed, is in [`docs/DESIGN.md`](docs/DESIGN.md).
Read it before changing anything, and keep it current when a decision is made or changed.

## Rules

- **Agent first.** Judge every design choice by what it costs an AI agent: number of calls, tokens
  returned, whether plain git alone is enough, whether untrusted text is labelled. Say so when
  proposing a choice.
- **The event format is permanent once frozen.** Topic IDs and signatures are computed from it.
  Version 0 is provisional (see "Event format v0" in the design): it may still change, but only
  with the owner's agreement, and not at all after the owner freezes it.
- **Do not reimplement git transport.** Use the system `sshd` and stock git.
- **No database.** State lives in git refs and objects; anything else is a rebuildable cache.
- Licence is `MIT OR Apache-2.0`, matching the other `cienvita` projects.
