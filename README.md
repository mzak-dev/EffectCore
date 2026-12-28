# EffectCore

[![Release](https://github.com/mzak-dev/EffectCore/actions/workflows/release.yml/badge.svg)](https://github.com/mzak-dev/EffectCore/actions/workflows/release.yml)

Smoke, fire and explosions for games, simulated on the graphics card. Build an effect from nodes in a desktop editor, or
let a coding agent such as Claude Code write it, and export it as a flipbook or a volume.

![A 125 kg bomb from the first flash to the last dust](docs/bomb.png)

- **A real simulation.** Hot gas rises, fuel burns and expands, dust falls, and air that rushes over the ground lifts more
  of it.
- **Every value can move** along a timeline, with keys and curves.
- **28 examples** in groups: explosions, weapons, hits, fires and smoke. Each is an ordinary project to change and save.
- **Agents can use it.** An effect is a small JSON file, and four commands describe, check and draw it.
- **The window never freezes.** The engine is a process of its own; when it hangs or crashes, the editor starts another.

## Start

It needs Windows and a graphics card with Vulkan. Download
[EffectCore-windows.zip](https://github.com/mzak-dev/EffectCore/releases/latest/download/EffectCore-windows.zip), unpack
it and start `effectcore.exe`.

To build it yourself, install [Rust](https://rustup.rs) first.

```powershell
cargo build --release
```

```powershell
.\target\release\effectcore.exe
```

The texts in the editor are Polish. Drag with the left button to turn the camera, use the wheel to zoom. In the graph,
drag from one port to another to connect them; only ports of the same color fit. Pull a link off the left port to remove
it.

![The editor](docs/editor.png)

## With an agent

Open the folder in Claude Code and ask for what you need:

> Make a burning oil barrel that loops, 3 meters high with thick black smoke.

![The oil barrel](docs/oil_barrel.png)

That is what came of this sentence, without any help: [effects/oil_barrel.json](effects/oil_barrel.json).

Claude Code finds the skill [create-effect](.claude/skills/create-effect/SKILL.md) by itself. Other agents find the way from
[AGENTS.md](AGENTS.md). They use the same commands as you can:

| Command | For |
|---|---|
| `effectcore-engine nodes [<kind>...]` | What nodes and values there are, with ranges and units |
| `effectcore-engine examples [<name>]` | The examples, or one of them as a file |
| `effectcore-engine check <file>` | Mistakes in a file, without a graphics card |
| `effectcore-engine preview <file> --to <file.png>` | Pictures of the whole effect in one image, and what is wrong with it |
| `effectcore-engine export` | Flipbooks and volumes for a game |

Open the same file in the editor with `effectcore.exe <file>` to watch: it follows the changes, and keeps yours if you
have any that are not saved.

## Into a game

The tab "Eksport" writes flipbooks (PNG) for any engine and volumes for a shader of your own, and so does the command:

```powershell
.\target\release\effectcore-engine.exe export --effect bomba_50_kg --flipbook 8x8 --size 2048 --to out\flipbook
```

[docs/export.md](docs/export.md) describes the files and how to show them in Godot and Bevy.

## Nodes

| Node | For |
|---|---|
| Shape, noise | Where something comes from, and how uneven its edge is |
| Emitter | Smoke, heat, fuel, dust and speed |
| Combustion | Burns the fuel, which makes fire, soot and pressure |
| Particles | Sparks, clods and drops, also in bursts, which can leave dust behind |
| Ground | Dust that fast air lifts from the floor |
| Turbulence | Stirs the air |
| Simulation | Size of the box, wind along x, and a warm-up and a seam for loops without a visible end |
| Light, render | Look of the smoke and fire, grass or a dark floor, and how much larger than simulated the effect is |

Frames that were simulated stay in the memory of the graphics card, 2 GB at most. The limit is among the details of the
engine, which a click on its state shows, and is remembered. The engine gives this memory back when the card is almost
full or the window was minimized for 30 seconds; the frames are then simulated again when they are needed.

## Keys and options

| Key | Effect |
|---|---|
| Space | Play and stop |
| Delete | Deletes the node or key that was clicked last |
| Ctrl+Z, Ctrl+Shift+Z | Undo, redo |
| Ctrl+S, Ctrl+Shift+S, Ctrl+O | Save, save as, open |

| Option | Effect |
|---|---|
| `<file>` | Opens this project and follows it when another program changes it |
| `--debug` | Buttons that make the engine hang, crash or keep the GPU busy for a second |
| `--effect <name>` | Starts with this example, for instance `--effect granat_dymny` |
| `--economical` | The engine uses the graphics card that saves power |
| `--bench <file>` | Measures how the window copes with a misbehaving engine, writes the result and quits |

## Crates

| Crate | Job |
|---|---|
| `effectcore-core` | The graph, its parameters and keys, the presets, and the plan for the engine |
| `effectcore-protocol` | Shared memory, triple buffers in both directions, heartbeat |
| `effectcore-engine` | The process that simulates and draws; its own graphics device |
| `effectcore-app` | The window, made with [WUI](vendor/README.md), and the watchdog |

## Why the window does not wait for the engine

- The thread of the window neither reads from the engine nor waits for it. The thread `effectcore-supervisor` owns the
  process and the shared memory, and hands over finished pictures.
- Both directions are triple buffers: the newest state of the editor replaces older ones, and so do pictures.
- The engine splits its work for the GPU into pieces of about 3 ms, with one in flight.
- It uses a Vulkan queue that can only compute, with low priority. Windows puts all windows on the screen with the queue
  for drawing, so a long job there stops every window, on every card. Without such a queue the engine falls back to an
  ordinary one and says so in its log.
- After two seconds without a heartbeat, or when the process ends, the window offers to start a new engine.
- WUI asks whether the screen has room for a frame instead of waiting for it. That is a change to WUI, see
  [vendor](vendor/README.md); without it a busy GPU could stop the thread of the window for up to a second.

## Checks

```powershell
cargo +nightly fmt --all -- --check
```

```powershell
cargo clippy --workspace --all-targets --all-features -- -D warnings
```

```powershell
cargo test --workspace
```

The tests need a GPU. `cargo test -p effectcore-engine --test watchdog -- --nocapture` prints the times.

## License

[Apache-2.0](LICENSE). The changed copy of WUI in `vendor` has the same license; the font Inter in it has the SIL Open Font
License. [NOTICE](NOTICE) names the work of others.
