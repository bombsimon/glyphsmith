# Design

Glyphsmith makes bitmap fonts for Garmin Connect IQ, Playdate and BMFont game
engines. A GUI previews text on a chosen screen and a CLI regenerates fonts
from saved settings.

## Decisions

- **Own engine in Rust.** Rendering, packing and export live in
  `glyphsmith-core` and are shared by the CLI and the GUI, so both always
  produce the same output.
- **egui** for the GUI.
- **A project is one TOML file describing the fonts a watch face loads.**
  You edit fonts, and Glyphsmith works out which file each watch gets. It's
  the only document format: readable, diffable and easy for an agent to
  change. See [Projects](#projects).
- **snowb-bmf `.sbf` is imported and exported, never edited.** We read every
  released version (1.0.0 to 1.3.0) and write 1.3.0. Files we write decode
  identically with snowb's own protobuf code. Internally a font is built as
  an `sbf::Project`, so rendering and export share snowb's model.
- **The preview never runs a compiler or simulator.** It draws the exported
  page onto the screen, which is what the device does with a bitmap font.
- **The export target is explicit.** A project names it with `target`, and
  it's never inferred from a screen's size.

## Crates

- `glyphsmith-core`
  - `font_set`: projects, editing them, importing `.sbf` and `.fnt`, and
    exporting `.sbf`
  - `sbf`: the format and legacy upgrades
  - `render`, `pack`, `bmfont`: rasterising, packing and BMFont export
  - `kerning`: the font's own kerning pairs
  - `target`, `playdate`: export targets and the Playdate font format
  - `export`: writing fonts, and the folders other screen sizes go in
  - `project`: defaults for new projects
  - `screen_scale`: scaling a project to other screen sizes
  - `fonts_xml`: declaring built fonts in a Connect IQ `fonts.xml`
  - `device`: the Connect IQ SDK device catalog and generic screens
  - `font_file`, `installed_fonts`: system fonts and font collections
- `glyphsmith-cli`: the `gsmith` binary with `build`, `info`, `import` and
  `export`
- `glyphsmith`: the `glyphsmith` app with font settings, a screen preview
  with draggable text, the page view and glyph patching

## Projects

A project lists fonts by name, each turned into one or more `.fnt` files.
Settings a font doesn't list come from the font it `extends`, then
`[defaults]`, then Glyphsmith's own defaults, so a variant only lists what it
changes. One file holds every font, so a face's fonts are built with one
command and previewed together.

```toml
output = "resources/fonts"      # where fonts go, relative to the file
target = "connect-iq"           # or "bmfont" or "playdate"
preview_device = "fr965"        # the watch the studio previews on
background = { color = "#102030", image = "art/face.png" }

[defaults]                      # under every font
sources = [{ installed = "Oswald-Regular" }]
spacing = 2

[screens.large]                 # a preset fonts pick by name
design = "round-454x454"        # the screen sizes are chosen for
sizes = ["round-390x390", "fr965"]
include = ["other_preset"]      # optional: its sizes too

[screens.small]
design = "round-240x240"
fallback = false                # design size in its own folder, not the fallback
sizes = ["semiround-215x180"]

[fonts.date]
screens = "large"               # or { use = "large", design = "…" }
text = "0123456789MONTUE"
size = 24

[fonts.date.glyphs.colon]       # a named group of characters
characters = ":"
y_offset = 4

[fonts.date_small]
extends = "date"                # takes every setting but outputs
screens = "small"
size = 17
outputs = ["date", { file = "date_large", id = "DateLarge" }]

[[preview]]                     # a text on the face mockup
font = "Date"                   # a fonts.xml id
text = "TUE 6"
x = 0.5                         # share of the screen's width and height
y = 0.7
```

A font's settings are `sources` (`{ installed = … }` or `{ file = … }`),
`text`, `size`, `line_height`, `sharpness`, `color`, `gradient` (`{ type,
angle, stops }` or `false`), `pattern` (`{ image, scale, repeat }` or
`false`), `stroke` (`{ color, width, placement, join, gradient, pattern }` or
`false`), `shadow` and `inner_shadow` (`{ color, blur, x_offset, y_offset }`
or `false`), `spacing`, `padding`, `page_size` (`{ width, height, fixed }` or
`false`), `grid_columns`, `pages`, `advance_fraction_bits`, `trim`,
`x_offset`, `y_offset`, `x_advance`, `variations` and `glyphs`. Without
`page_size` the page is packed as small as it goes. With one it's at most that
size, or exactly that with `fixed = true`, like snowb's Fixed Size, and a
build fails when the glyphs don't fit. It's the same on every screen, since
it's usually a limit of the engine loading the page. `grid_columns` lays
glyphs out in order in equal cells, that many to a row, like snowb's Ordered
Grid, and 0 packs them. `pages` spreads the glyphs over that many pages,
numbered `name_0.png` and on, like snowb's Page: a grid in order, a run on
each page, and otherwise each glyph to the page with the least area so far,
the tallest first. A `.fnt` gives one size for every page, so each is as large
as the largest. Connect IQ reads several pages, while a Playdate font is one
image, so a Playdate build warns and has one. `advance_fraction_bits` (0 to 7)
writes advances and kerning in fractions of a pixel, times 2 to that power
with `xFpBits` on the `common` line, like snowb's xFractional. That isn't part
of the AngelCode format, so only engines that read it should get it, and only
BMFont fonts do. `trim = false` keeps each glyph in a box an em wide and from
the ascender to the descender, with room for the stroke, like snowb's No Trim.
A stroke's `join` is `round` unless set to `miter` or `bevel`, and has no cap,
since glyph outlines are closed. A gradient takes the place of a colour:
`type` is `linear` (the default), running towards `angle` degrees clockwise
from pointing right, or `radial`, and `stops` lists colours by where they
fall, like `[{ at = 0, color = "#ffffff" }, { at = 1, color = "#606060" }]`.
As in snowb, it spans each glyph's box, an advance wide and from the ascender
to the descender. A pattern takes the place of a colour too: a PNG named from
the project file, drawn `scale` times its size from the pen and the top of the
line, and repeating as canvas names it, `repeat` (the default), `repeat-x`,
`repeat-y` or `no-repeat`. A snowb file's PNG patterns are written beside the
project when imported. A shadow is a blurred copy beneath each glyph, like
snowb's, and since a page keeps only brightness, a black one adds nothing. An
inner shadow shades the fill from its edges, beneath the stroke, which like
snowb's gives way to it inside the glyph. A glyph group has `characters`
(defaulting to its name when that's one character), offsets, `kerning` (pixels
before each character named, like `{ V = -2 }`, with 0 dropping an earlier
pair), and optionally `font` and `letters` to draw from another source, one
letter per character. `source = false` draws them from the font itself again.
`image` names a PNG to draw them from instead, as snowb's glyph images do:
placed from the pen and the top of the line at its own size, cut to its ink
unless `trim` is off, its brightness the glyph's, and none of the font's
styling applied. `image = false` drops an earlier one. A snowb file's selected
PNG glyph images are written beside the project when imported, with their
offsets and kerning. Groups apply in order, so a later one wins.

A font writes `<output>/<name>.fnt`, declared in `fonts.xml` under its name in
PascalCase, unless `outputs` names other files or ids. `outputs` is never
inherited, so a variant writes its own file instead of over its base's.
Building refuses two fonts writing the same file, and an id with no font in
the plain output folder, which watches without a folder of their own fall
back to. The studio shows these as problems instead of refusing to open.

Screens are written like their resource folders, `round-454x454`, or as an
SDK device id. A BMFont or Playdate font needs no `screens`: it's built once,
at its size.

### Editing

The file is the source of truth, kept as a `toml_edit` document so comments
and order survive. Core reads each font as typed settings where every value
is either set in that font or inherited, and knows where an inherited value
comes from. The studio edits those settings directly:

- Changing a value writes that key into the font's own table. Resetting it
  removes the key, and the inherited value shows again.
- Every setting shows whether it's the font's own and where an inherited one
  comes from.
- A glyph in a group edits that group. Editing a glyph that isn't in one
  makes a group named after the character. Renaming a group keeps its
  characters, and fonts extending this one follow.
- What a font's project can't show, like the font it extends, its screens and
  outputs, and the project's own keys, is written as the value itself.
- An edit that leaves a font unreadable, like `extends` looping, is refused
  and the file stays as it was.
- A font is turned into an `sbf::Project` only to render, build and export.

Undo keeps the whole file as it was before each change, up to 200 of them. A
change becomes a step once the pointer, arrow key or text field it's made with
is let go, so a drag is one step. Steps made before saving in another folder
get their paths moved along. The first save of an import starts over, since
its temporary folder goes away.

The studio looks at the file's modified time every second. When the text
changed and nothing is unsaved, it reloads as a step to undo. With unsaved
changes it only warns, since reloading would lose them and saving would
overwrite the other edit.

The inspector is about the font being edited: how it looks in its Font tab,
and where it's built for and written to in its Export tab. What every font
shares, the format, output folder, screen presets and `[defaults]`, is in a
Project Settings window. `[defaults]` is read as a font of its own there, so
it's edited with the same controls. Clicking a text on the face edits the
font that text is drawn in.

So a setting the file can't hold has no control in the studio, and an edit
can't be lost on the way back to the file.

Fonts are added, duplicated, extended, renamed and removed from their tabs.
A tab shows `date_small` as "Date small", and a typed name becomes a key the
same way. Renaming keeps the font's outputs, so the face finds it under the
same id.

What helps while editing but doesn't describe the face, like a grid,
snapping and centre lines, is a studio preference and never in the file.

### Import and export

**Import** turns `.sbf` files into fonts of a project, one font per file.
Embedded font files are written next to the project and listed as `sources`.
Settings the format can't hold, like gradients, shadows and page layout, are
dropped and listed. snowb's preview text becomes texts on the face.

Import also reads BMFont `.fnt` files, in the text or XML format, to rebuild
fonts made elsewhere. A `.fnt` names its font but doesn't hold it, so the font
is looked for beside the file and then among installed fonts, matching bold
and italic, and is listed as missing when neither has it. The characters,
padding, spacing and outline carry over. A positive BMFont size is the cell
height, so it becomes an em size through the font's Windows metrics, and the
line height and baseline are kept so text stays where the face put it.
The file's kerning pairs and binary `.fnt` files aren't read, though fonts
built for BMFont or Playdate get kerning from the font again.

The studio imports into an unsaved project. Embedded fonts wait in a
temporary folder until the first save copies them next to the project.

**Export** writes one `.sbf` per font at its design size, which snowb opens
as designed.

## The .sbf format

A 16-byte header (`SnowBambooBMF` and three version bytes), then a protobuf
`Project`. The schema is vendored in
`crates/glyphsmith-core/proto/project.proto`.

Older versions mostly added fields, which decode as defaults. Three changes
altered the wire encoding and are rewritten before decoding:

- gradient offsets became floats in 1.0.2
- the font message became a list of font files in 1.1.0
- the line height became a float in 1.1.2

snowb's default-filling migrations are then applied.

snowb loads its glyph list exactly as stored, so every character of the
project's text gets a complete glyph entry in memory and in `.sbf` files.

### Extensions

Fields numbered 1000 and up are ours. snowb skips them when reading and drops
them when saving.

- `GlyphFont.source` (1000): draw a glyph from another embedded font. This is
  how an icon from Font Awesome (U+F004, the heart) is exported under `#` in
  the same font. The glyph's existing `adjustMetric` positions it, and it gets
  the same stroke as other glyphs. Removing or reordering fonts keeps sources
  pointing at the same font.
- `Font.referenceScreen` (1000): the screen the size and other pixel values
  were chosen for, as a device id, width, height and shape. The device id
  tells a particular watch, a generic screen such as `round-454x454`,
  `custom` and `playdate` apart. Building for another screen scales the size,
  stroke, shadows, glyph nudges and kerning by the ratio of the shorter sides
  and rounds them, keeping strokes at least 1px. `size` stays the value at the
  reference screen, so snowb shows it as designed.
- `Project.target` (1000): `connect-iq`, `bmfont` or `playdate`. Empty means
  Connect IQ, so projects without one stay as snowb wrote them.
- `Project.exportScreens` (1001), `exportOutputs` (1005) and
  `designSizeInScreenFolder` (1006): where a font built from a project goes.
  Only set while building, and cleared in exported `.sbf` files.

## Fonts

A project embeds whole font files and renders their first face. A face picked
from a collection (`.ttc`, common on macOS) is copied out with only its own
tables, so projects stay self-contained and readable by snowb. Installed fonts
are found with `fontdb` on macOS, Windows and Linux.

Glyphs are drawn from their outlines and trimmed to the pixels they cover.
Advances are measured unhinted and rounded up, like snowb. The line height is
`round(size × lineHeight)` and the base is the rounded `hhea` ascender, as
snowb exports them.

Kerning comes from the font: GPOS pair adjustments under the `kern` feature,
or the older `kern` table when there's no GPOS kerning. A pair is kept when
both characters are drawn from the same font and neither is patched in from
another, and its amount is rounded to whole pixels. A glyph group's own
`kerning` is added on top, as snowb adds a glyph's kerning to the font's.
The preview lays text out with it, so it matches what's exported.

## Targets

### Garmin Connect IQ

- BMFont text `.fnt` with one PNG page, `chnl=15` and
  `alphaChnl=0 redChnl=4 greenChnl=4 blueChnl=4`.
- The page is **white glyphs on opaque black**. The compiler reads coverage
  from brightness, not alpha.
- Colour comes from `dc.setColor` at draw time, so a font has one colour.
  snowb's fill and stroke colours only set brightness. A differently coloured
  outline is a second font, rendered with the stroke and laid out with the
  first font's advances and line metrics, drawn underneath.
- Padding is only needed for GPU texture filtering, which the watch doesn't
  do, so 0 is fine.
- No kerning pairs are written. It isn't documented whether the watch
  applies them, so leaving them out keeps the preview true to the device.
- One reference resolution, scaled to every size the project lists under
  `exportScreens` (field 1001 on `Project`). Each size goes into a folder
  named the way Connect IQ qualifies a resource folder by shape and size,
  like `resources-round-260x260` or `resources-semiround-215x180`. Inside a
  `resources` folder, that folder is swapped for the size's own, keeping the
  path below it. Elsewhere the size folder is made next to the font. Folders
  are created when missing, so ticking five sizes always gives five fonts,
  but a `fonts.xml` is only ever updated, never created, since device
  folders like `resources-fr965` take precedence and can't be told apart by
  size.
- A `fonts.xml` declares each font with `filter` set to its characters and
  `antialias="true"`. An existing `fonts.xml` next to a built font is
  streamed through `quick-xml`: the `<font>` in `<fonts>` with the same file,
  or else the same id, gets the new file and filter, otherwise a new `<font>`
  is added before `</fonts>`. Everything else is written back as it was read.

### BMFont

The same `.fnt` and page, but white glyphs on a transparent page with
coverage in alpha, which is what game engines expect. The font's kerning is
written as `kerning` lines.

### Playdate

- Coverage is reduced to 1 bit: at least half covered becomes black ink, the
  rest stays transparent.
- `name.fnt` lists each glyph as `space`, `U+xxxx` for unprintable
  characters, or itself, followed by its advance. Kerning pairs follow as
  their two characters and the amount, for characters written as themselves.
- `name-table-W-H.png` holds one glyph per cell, 16 cells to a row, in the
  `.fnt`'s order. A cell spans the widest advance or ink and the full line,
  and each glyph sits at its offset from the pen position. Ink outside its
  cell is clipped.
- The format is described under Fonts in Inside Playdate, and the SDK's `pdc`
  compiles these files into `.pft` fonts.

## Screens

Connect IQ devices are read at runtime from the local Connect IQ SDK, or a
folder chosen in the studio. On macOS the SDK keeps them in:

```text
~/Library/Application Support/Garmin/ConnectIQ/Devices
```

`compiler.json` gives the resolution, display type and bits per pixel, and
`simulator.json` the screen shape and its position inside the device image.
The device image's screen is transparent, so the preview draws text first and
the device on top. Device images are Garmin's and are never bundled.

Generic round and square screens are always offered ahead of the SDK's
devices, so a project designed for one opens on it with or without an SDK. A
custom size and the Playdate's 400×240 screen are always offered too.

The Playdate SDK has no artwork, so its frame is a bundled simulator
screenshot at twice the screen's resolution, with the screen cleared.
Selecting it switches colours still at the defaults to the Playdate's light
screen and dark ink.

## Distribution

[cargo-packager] builds a `.dmg` on macOS, an NSIS installer on Windows and
a `.deb` on Linux, where other distributions build from source. Every
package puts `gsmith` next to the app's own binary, which is where **Install
Command Line Tool** looks for it:

- macOS links it from `/usr/local/bin`. If that needs root, `osascript` asks
  for an administrator password, with the paths passed as arguments rather
  than written into the script. The folders in `/etc/paths` count as being
  on the PATH, since apps opened from the Dock get a shorter PATH than
  terminals.
- Linux links it from `~/.local/bin`.
- Windows appends the folder to the user's `Path` in the registry, keeping
  the value's type so entries like `%USERPROFILE%` stay unexpanded, and
  announces the change so new terminals see it.

Links are used where possible so the tool stays the same version as the app.
An existing file that isn't a link is never replaced.

The release workflow builds every package on each `v*` tag and drafts a
GitHub release with them and `gsmith` archives. Nothing is signed yet.

[cargo-packager]: https://docs.crabnebula.dev/packager/
