# EffectCore for agents

EffectCore simulates smoke, fire and explosions on the graphics card. An effect is a JSON file with a graph of nodes and
a timeline.

**To make or change an effect**, follow [create-effect](.claude/skills/create-effect/SKILL.md). It needs the built program
and no change to the code.

## Working on the code

- `effectcore-core`: graph, nodes, keys, examples, and `review.rs`, which finds mistakes in files. No GPU.
- `effectcore-engine`: solver, renderer, exports, and `author.rs` with the commands for agents.
- `effectcore-app`: the editor. Its texts are Polish; code, comments and documents are English.
- `effectcore-protocol`: shared memory between the editor and the engine.
- `vendor/wui`: a changed copy of a toolkit, see [vendor/README.md](vendor/README.md). Leave it alone.

A new value of a node goes into `Param` and the table of its node in `node.rs`; the commands, the editor and `check` read
it from there.

Before a commit:

```sh
cargo +nightly fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
```

The tests need a graphics card with Vulkan.
