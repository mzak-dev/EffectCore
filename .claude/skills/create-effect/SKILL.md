---
name: create-effect
description: Makes or changes a smoke, fire, dust, spark or explosion effect for a game with EffectCore, checks it, looks at it and exports it as a flipbook or volume. Use when someone asks for a visual effect, wants an effect file changed, or asks what an effect looks like.
---

# Make an effect

An effect is a JSON file. You write it, `check` finds mistakes, `preview` draws it into an image, and you look at that
image and improve the file until it shows what was asked for.

The program is `target/release/effectcore-engine.exe`. If it is missing, run `cargo build --release` (several minutes).
Below it is called `engine`.

## Steps

1. **Pick the nearest example.** `engine examples` lists them; `engine examples maly_wybuch > effects/mine.json` writes one
   to start from. `meaning` in the list is the name in English.
2. **Read about the nodes you touch**: `engine nodes emitter combustion`. It tells what every value does, with its
   range, unit and default. Values that are left out get the default.
3. **Change the file.** Keep what already works in the example.
4. **Check**: `engine check effects/mine.json`. Fix every note. It takes no time and needs no graphics card.
5. **Draw**: `engine preview effects/mine.json --to out/mine.png --draft`. **Open the image and look at it.** The pictures
   go from left to right and from top to bottom; the output has the time of each, how high and wide the smoke is, and
   `notes` about what is cut off or left over.
6. **Improve and draw again**, one idea at a time. `--at 0,2,4,8` looks closely at a quick beginning. `--view 34,12,5`
   turns the camera: yaw and pitch in degrees, and the distance, which grows with the box; without it, it is 7.6.
7. **Draw without `--draft`** at the end. A draft has 64 cells along a side, so the smoke can look thicker in it than it
   is; correct `density` if needed. The whole picture can take a few minutes on a busy card, so run it in the background.
   Then tell what you made, with the image.

Someone can watch meanwhile: `target/release/effectcore.exe effects/mine.json` opens the editor, which follows the file.

For a game: `engine export --project effects/mine.json --flipbook 8x8 --size 2048 --to out/game`. The files are described
in `docs/export.md`.

## The file

```json
{
  "format": "effectcore",
  "version": 1,
  "timeline": { "frames": 90, "rate": 30, "loops": false },
  "graph": {
    "nodes": [
      { "id": 0, "kind": "shape", "values": { "radius": 0.4, "position_y": 0.3 } },
      { "id": 1, "kind": "emitter", "values": {
        "smoke": 12, "heat": 900,
        "strength": { "keys": [{ "frame": 0, "value": 1 }, { "frame": 12, "value": 0 }] } } },
      { "id": 2, "kind": "simulation", "values": { "width": 6, "height": 6, "dissipation": 0.8 } },
      { "id": 3, "kind": "light" },
      { "id": 4, "kind": "render" }
    ],
    "links": [
      { "from": 0, "to": 1, "input": 0 },
      { "from": 1, "to": 2, "input": 0 },
      { "from": 2, "to": 4, "input": 0 },
      { "from": 3, "to": 4, "input": 1 }
    ]
  }
}
```

- The usual chain: `shape` → `noise` → `emitter` → `combustion` → `simulation` → `render`. `noise` and `combustion` may be
  left out. `particles` take a `shape`; they, `ground` and emitters without fuel go straight to the `simulation`.
  `turbulence` goes to its input 1, `light` to input 1 of `render`.
- A value is a number, or `{ "keys": [...] }` when it changes. The `interpolation` of a key is `linear`, `smooth`,
  `bezier` or `constant` and tells how it goes on to the next key; without one it is `smooth`.
- There is exactly one `render` and one `simulation`.

## What makes it look right

- **There are only smoke, fire, dust and particles**, no solid objects: a barrel or a car comes from the game. Put the
  fire where it would be on top of it.
- `top_meters` is the highest place with smoke that can still be seen. When a height is asked for, compare it with this.
- **Sizes are in meters and seconds**, and speeds are real: a grenade throws at tens of meters per second, a campfire
  rises with one or two. The box (`width`, `height`) should be about a third larger than the cloud. A box that is far
  too large wastes the detail.
- **Smoke dissolves near the walls and in the upper part of the box.** When `notes` mention it, make the box larger.
- **An explosion** is a burst: `strength` 1 for two to six frames, then 0, with much `fuel`, high `heat` (2000 K and
  more) and `spread`. Fire without `combustion` does nothing. `expansion` makes the ball swell.
- **Fire that burns on** has constant fuel and moderate `lift`, and turbulence so that it does not stand still.
- **Dirt and dust** are `dust` with its own color, heavier than smoke (`dust_weight`, `dust_fall`).
- **Dark or light smoke** is `brightness` of `render`; how solid it looks is `density`.
- **It has to end.** An effect that plays once needs `dissipation` and `dust_fade` that rise towards the end, or the
  cloud disappears at once in the last frame.
- **It has to loop.** With `loops`, `warmup` (2 s or more) starts in the middle of the movement and `seam` (0.5 to 1 s)
  mixes the end into the beginning. Keys must have the same value in the first and the last frame.
- **Edges** look like a ball until a `noise` breaks them up; `scale` is how fine it is, `amount` how far it goes.
- `resolution` 0, 1 and 2 are 64, 128 and 192 cells. 1 is right nearly always.
