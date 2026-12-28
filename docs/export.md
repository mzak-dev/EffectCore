# Files that EffectCore writes

`effectcore-engine export` without anything lists all options. An effect is an example by its name, or a project of your
own with `--project <file>`.

## Flipbooks

"Flipbook (PNG)" in the same tab puts pictures of an effect beside each other in one image, for any engine. All pictures
are equal squares and show the same part of the world, so the sheet can be a little smaller than chosen: six columns in
1024 pixels are 6 × 170 = 1020. Nothing of the smoke and the fire is cut off; sparks that fly out of the picture fade away
at its edge, unless "Także iskry" makes room for all of them. From the command line:

```powershell
.\target\release\effectcore-engine.exe export --effect "Bomba 50 kg" --flipbook 8x8 --size 2048 --to out\flipbook
```

- `<name>_flipbook.png`: sRGB with straight alpha. Transparent pixels have the colors beside them, so there are no dark
  edges when the sheet is filtered.
- `<name>_flipbook.json`: `columns`, `rows`, `frames`, `cell` and `size` in pixels, `fps`, `loops`, `alpha`, `version`.
  `origin` is the place of the effect on the ground in a picture, from the top left corner at 0 to the bottom right one at
  1, and `meters` is the width of a picture there.
- `<name>_<frames>_frames\0000.png` and so on, when single pictures are wanted.

The pictures are finished: they have light and tone mapping in them, so materials should be unshaded.

**Godot 4.8**: a `Sprite3D` with `hframes` = `columns`, `vframes` = `rows`, `pixel_size` = `meters` / `cell` and a
`billboard` mode shows the picture `frame`, which goes up by `fps` every second. For particles, a `StandardMaterial3D` with
the billboard mode "Particle Billboard" takes the numbers as `particles_anim_h_frames` and `particles_anim_v_frames`, and
`particles_anim_loop` for loops; in the process material, an animation speed of 1 plays the sheet once in the life of a
particle, which is then `seconds` long. Leave "Premult Alpha" off when importing.

**Bevy 0.20**: `TextureAtlasLayout::from_grid(UVec2::splat(cell), columns, rows, None, None)` counts the pictures in the
same order. `Sprite::from_atlas_image(image, TextureAtlas { layout, index })` shows one, and a system raises `index` by
`fps` every second. In 3D, use a `StandardMaterial` with `unlit` and `AlphaMode::Blend`; `Premultiplied` would be wrong.

## Volumes

For a game that draws smoke itself. "Bryła 3D" in the tab "Eksport" of the editor writes the same files.

```powershell
.\target\release\effectcore-engine.exe export --effect bomba_50_kg --to out\volumes
```

Every effect becomes two files:

- `<name>.vol.gz`: one gzip stream of RGBA8 without a header. The layers go from the bottom to the top; each holds all
  frames, row by row, with z along the rows and x along the columns. The channels are smoke, fire, sunlight and skylight.
  Usually there are 8 × 8 frames of 64³ cells; `--frames` and `--cells` change that.
- `<name>.json`: `size` in meters, `frames`, `cells`, how fast the frames are `playing`, numbers for the `shader`, and
  the `particles`.

A shader that marches through the volume turns the channels back into light like this, where `noise` is anything between
0 and 1 that moves with the smoke:

```glsl
float edge = noise * rough;
float density = smoothstep(0.0, 0.45, (min(smoke * gain, 1.0) - edge) / (1.0 - edge)); // times `thick`: loss per meter
float glowing = fire * burn;
float emission = 2.0 * glow * glowing * glowing; // light per meter
```

With `playing.rate` above 0 the frames follow each other at that rate. An effect that plays once has more frames where
more happens: it goes from frame 0 to frame `mid` in `quick` seconds, and from there to the last one in `slow` seconds.

What the format cannot hold: an effect has a single color of smoke, the mean of dust and soot, and sparks and clods are
only described.
