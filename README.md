# topicd

A small git server where all collaboration happens in **topics**, driven over MCP.

- No issues and no pull requests: a topic is a discussion that may have code attached.
- Built for AI agents first. Little or no web UI.
- All state is stored in git. There is no database.
- Written in Rust. Transport is the system `sshd` and stock git.

**Status: first working version, not for real use yet.** The event format is provisional and may
change. See [`docs/DESIGN.md`](docs/DESIGN.md), section "What is built".

## Try it

```sh
cargo build && cargo test

# server: create an instance with one admin key
topicd server init --root /srv/topicd --name alice --key ~/.ssh/id_ed25519.pub

# in a clone of a repo on that instance
topicd open "Fix the parser" -m "It drops the last line."
topicd list
topicd attach t-3fa9c1d2          # attach HEAD for review
topicd merge t-3fa9c1d2           # a human maintainer key
topicd mcp                        # MCP server on stdio, for an agent
```

## Licence

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT licence](LICENSE-MIT),
at your option.
