# topicd

A small git server where all collaboration happens in **topics**, driven over MCP.

- No issues and no pull requests: a topic is a discussion that may have code attached.
- Built for AI agents first. Little or no web UI.
- All state is stored in git. There is no database.
- Written in Rust. Transport is the system `sshd` and stock git.

**Status: design only.** Nothing works yet. See [`docs/DESIGN.md`](docs/DESIGN.md).

## Licence

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT licence](LICENSE-MIT),
at your option.
