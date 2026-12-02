# Design

A cross-platform tool for making bitmap fonts for Garmin Connect IQ, with a
GUI that previews text on a chosen device and a CLI that regenerates fonts
from saved settings.

## Decisions

- **Own engine in Rust.** Rendering, packing and export live in `glyphsmith-core`
  and are shared by the CLI and the GUI, so both always produce the same
  output.
- **egui** for the GUI (`glyphsmith`, binary `glyphsmith`).
- **snowb-bmf `.sbf` is the settings format.** We read every released
  version (1.0.0 to 1.3.0) and write 1.3.0. Files we write decode identically
  with snowb's own protobuf code. A readable TOML form (`*.sbf.toml`) mirrors
  the project, with embedded fonts written as files next to it.
- **The preview never runs the Connect IQ compiler or simulator.** It draws
  the exported atlas onto the device screen, which is what the watch does
  with a bitmap font.

## Crates

- `glyphsmith-core`
  - `sbf`: the format, legacy upgrades and the readable form
  - `render`, `pack`, `bmfont`: rasterising, packing and BMFont export
  - `project`: defaults for new projects
  - `screen_scale`: scaling a project to other screen sizes
  - `fonts_xml`: declaring built fonts in a Connect IQ `fonts.xml`
  - `device`: the Connect IQ SDK device catalog
  - `font_file`, `installed_fonts`: system fonts and font collections
- `glyphsmith-cli`: the `gsmith` binary with `convert`, `info` and `build`
- `glyphsmith`: the `glyphsmith` binary with font settings, a device preview
  with draggable text, the page view and glyph patching

## The .sbf format

A 16-byte header (`SnowBambooBMF` and three version bytes), then a protobuf
`Project`. The schema is vendored in `crates/glyphsmith-core/proto/project.proto`.

Older versions mostly added fields, which decode as defaults. Three changes
altered the wire encoding and are rewritten before decoding:

- gradient offsets became floats in 1.0.2
- the font message became a list of font files in 1.1.0
- the line height became a float in 1.1.2

snowb's default-filling migrations are then applied.

snowb loads its glyph list exactly as stored, so every character of the
project's text gets a complete glyph entry in memory and in `.sbf` files. The
readable form only lists glyphs that have a setting and fills the rest back
in when read.

### Extensions

Fields numbered 1000 and up are ours. snowb skips them when reading and drops
them when saving.

- `GlyphFont.source` (1000): draw a glyph from another embedded font. This is
  how an icon from Font Awesome (U+F004, the heart) is exported under `#` in
  the same font. The glyph's existing `adjustMetric` positions it, and it gets
  the same stroke as other glyphs. Removing or reordering fonts keeps sources
  pointing at the same font.
- `Font.referenceScreen` (1000): the shorter screen side, in pixels, that the
  size and other pixel values were chosen for. Building for another screen
  scales the size, stroke, shadows, glyph nudges and kerning by the ratio and
  rounds them, keeping strokes at least 1px. `size` stays the value at the
  reference screen, so snowb shows it as designed.

## Fonts

A project embeds whole font files and renders their first face. A face picked
from a collection (`.ttc`, common on macOS) is copied out with only its own
tables, so projects stay self-contained and readable by snowb. Installed fonts
are found with `fontdb` on macOS, Windows and Linux.

## Garmin output

What the Connect IQ compiler expects from a bitmap font:

- BMFont text `.fnt` with one PNG page, `chnl=15` and
  `alphaChnl=0 redChnl=4 greenChnl=4 blueChnl=4`.
- The page is **white glyphs on opaque black**. The compiler reads coverage
  from brightness, not alpha.
- Colour comes from `dc.setColor` at draw time, so a font has one colour.
  snowb's fill and stroke colours only set brightness. A differently coloured
  outline is a second font, rendered with the stroke and laid out with the
  first font's advances and line metrics, drawn underneath.
- Advances are measured unhinted and rounded up, like snowb. The line height
  is `round(size × lineHeight)` and the base is the rounded `hhea` ascender,
  as snowb exports them.
- Glyphs are trimmed to the pixels they cover. Padding is only needed for GPU
  texture filtering, which the watch doesn't do, so 0 is fine.
- One reference resolution, scaled per `resources-round-<n>x<n>` folder with
  `gsmith build --screen`. Strokes scale too but never drop below 1px.
- A `fonts.xml` declares each font with `filter` set to its characters and
  `antialias="true"`. An existing `fonts.xml` next to a built font is
  streamed through `quick-xml`: the `<font>` in `<fonts>` with the same file,
  or else the same id, gets the new file and filter, otherwise a new `<font>`
  is added before `</fonts>`. Everything else is written back as it was read.

## Devices

Read at runtime from the local Connect IQ SDK. On macOS that is:

```text
~/Library/Application Support/Garmin/ConnectIQ/Devices
```

`compiler.json` gives the resolution, display type and bits per pixel, and
`simulator.json` the screen shape and its position inside the device image.
The device image's screen is transparent, so the preview draws text first and
the device on top. Device images are Garmin's and are never bundled. Without
an SDK the preview offers plain round screens.
