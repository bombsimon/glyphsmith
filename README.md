<!-- markdownlint-disable MD033 MD041 -->
<div align="center">

<img src="crates/glyphsmith/assets/icon@2x.png" alt="" width="112">

# Glyphsmith

**Pixel-perfect bitmap fonts for watches, handhelds and games.**

[![CI][ci-badge]][ci]
[![License: MIT][license-badge]][MIT]

Turn any TrueType or OpenType font into a bitmap font and see it on the exact
screen it's for before you build. Export for [Garmin Connect IQ][ciq],
[Playdate], or any game engine that reads [BMFont].

![The Glyphsmith studio previewing a heart rate font on a Forerunner 965][screenshot]

</div>

## Features

- **Studio app** (`glyphsmith`): pick a font, size, characters and stroke,
  and see the result on a watch from your Connect IQ SDK, a Playdate or a
  screen of any size, with your own text dragged into place.
- **One project per watch face**: a readable TOML file holds every font a face
  loads, the screens they're built for and a mockup of the face, easy to diff
  and for an agent to change.
- **Command line** (`gsmith`): build every font of a project with one command,
  for example after adding a character.
- **Every screen size**: sizes follow the screen, so one font builds matching
  fonts for each device, each in its Connect IQ resource folder.
- **Icons in the same font**: replace any character with a glyph from
  another font, such as a Font Awesome heart under `#`.
- **snowb-bmf compatible**: import [snowb-bmf] `.sbf` projects, and export
  fonts as them.

Try the [examples] to see it in action.

## Targets

| Target            | Files                            | Page                       |
| ----------------- | -------------------------------- | -------------------------- |
| Garmin Connect IQ | `name.fnt`, `name.png`           | White on opaque black      |
| BMFont            | `name.fnt`, `name.png`           | White on transparent       |
| Playdate          | `name.fnt`, `name-table-W-H.png` | 1-bit black on transparent |

A project names its target with `target = "connect-iq"`, `"bmfont"` or
`"playdate"`, and Connect IQ when it doesn't. The studio sets it in Project
Settings.

## Installing

Download the app from the [releases] page:

| System                 | Download                                     |
| ---------------------- | -------------------------------------------- |
| macOS (Apple silicon)  | `.dmg`, then drag Glyphsmith to Applications |
| Windows                | `-setup.exe`                                 |
| Debian, Ubuntu and kin | `.deb`                                       |

On other Linux distributions, [build it](#building) yourself.

The app comes with the `gsmith` command line tool. Choose **Install Command
Line Tool…** in the Glyphsmith menu on macOS or the File menu elsewhere to put
it on your PATH:

- macOS links it from `/usr/local/bin`, asking for an administrator password
  when needed.
- Windows adds the app's folder to your PATH.
- Linux links it from `~/.local/bin`. The `.deb` already installs it in
  `/usr/bin`.

The releases also have `gsmith` on its own, for build servers.

The app isn't signed yet. On macOS, open it the first time from System
Settings › Privacy & Security, and on Windows choose **More info** › **Run
anyway** in SmartScreen.

## Building

You need a [Rust toolchain].

```sh
cargo build --release
```

This builds `target/release/glyphsmith` and `target/release/gsmith`. To build
the installers for your system as well, install [cargo-packager] and run:

```sh
cargo packager --release --packages glyphsmith
```

They end up in `target/packages`. Pushing a tag like `v0.2.0` builds them for
every system and drafts a GitHub release with them.

## Projects

A project is one TOML file describing the fonts a watch face loads. You edit
fonts, and Glyphsmith works out which file each watch gets. This is most of
[`examples/face.toml`](examples/face.toml):

```toml
output = "resources/fonts"

[screens.watch]
design = "round-454x454"
sizes = ["round-260x260", "round-416x416"]

[defaults]
screens = "watch"
sources = [{ file = "fonts/ComicRelief-Regular.ttf" }]
spacing = 1

[fonts.time]
text = "0123456789:"
size = 110
stroke = { width = 8, placement = "center" }

[fonts.heart_rate]
sources = [
  { file = "fonts/ComicRelief-Regular.ttf" },
  { file = "fonts/FontAwesome7Free-Solid-900.otf" },
]
text = "0123456789-#"
size = 34

[fonts.heart_rate.glyphs.heart]
characters = "#"
font = "FontAwesome7Free-Solid-900"
letters = "U+F004"
scale = 0.85
y_offset = -1

[[preview]]
font = "Time"
text = "10:42"
x = 0.5
y = 0.45
```

- `[screens.<name>]` presets name the screen sizes are chosen for, the other
  sizes scaled from it, and with `fallback = false` that the design size
  goes in its screen's own folder, not the fallback other watches load. A
  preset can `include` others. Screens are written like their folders,
  `round-454x454`, or as an SDK device id like `fr965`.
- Each `[fonts.<name>]` writes `<output>/<name>.fnt`, declared in `fonts.xml`
  as `<Name>` in PascalCase, unless `outputs` lists other files, like
  `outputs = ["date", { file = "date_large", id = "DateLarge" }]`.
- Settings a font leaves out come from the font it `extends`, then
  `[defaults]`. Tables like `stroke` merge key by key. `outputs` is never
  taken from a base, so a variant writes its own file instead of its base's.
- `[fonts.<name>.glyphs.<group>]` gives a group of characters the same
  nudges, and can draw them from another source font, one `letters`
  character each, scaled, mirrored and turned. `source = false` draws them
  from the font itself again, where a base drew them from another.
- `[[preview]]` texts, `background = { color, image }` and
  `preview_device = "fr965"` set up the face the studio previews.

See [`examples/seaside/seaside.toml`](examples/seaside/seaside.toml) for a
whole face with variants for small watches, and [DESIGN.md] for every key.

Building refuses two fonts writing the same file, and a font id with nothing
in the plain `resources` folder, which watches without a folder of their own
fall back to. The studio shows these in its status bar.

### Every screen size

Each size goes into its own Connect IQ resource folder beside `resources`,
created when missing. Font size, stroke and nudges scale by the screens'
shorter sides and are rounded to whole pixels:

```text
resources/fonts/time.fnt                   the size it was designed for
resources-round-260x260/fonts/time.fnt
resources-round-416x416/fonts/time.fnt
```

Connect IQ picks the font from the folder matching each device's screen, so
declare it with the same id in each folder's `fonts.xml` once. Builds then
keep each declaration up to date.

## Studio

```sh
glyphsmith                    # start a new project
glyphsmith face.toml          # open a project
```

- **Toolbar**: **Save**, undo and redo, pick the watch to preview on, zoom,
  **Project Settings**, and **Export**, which builds every font like `gsmith build`.
- **Font tabs**: one per font. Right-click a tab to rename, duplicate, add a
  variant extending it, copy another font's settings or remove it, or
  double-click it to rename. **+** adds a font with the sources and screens
  of the one being edited. Tabs show `date_small` as "Date small", and a new
  name is written back the same way.
- **Sidebar** (left): where devices come from and the background, the texts
  on the face, every glyph, and the exported page.
- **Preview** (middle): the whole face, each text drawn in the font the
  previewed watch would load under its id. Drag texts into place: they snap
  to the screen's centre and to the edges and centres of other texts, with a
  guide showing what they line up with. Hold ⌘ (Ctrl elsewhere) to place
  freely. The arrow keys move the selected text a pixel, or ten with Shift.
  Clicking a text edits the font it's drawn in. Scroll or pinch to zoom,
  keeping the middle of the view in place, and drag beside the texts to pan.
- **Inspector** (right), about the font being edited:
  - **Font**: how it looks. A dot marks a setting the font sets itself, and
    hovering a setting's name says where an inherited one comes from.
    Right-click to reset it, make it the default for every font, or remove it
    from `[defaults]`.
  - **Export**: the font it extends, the screen preset it's designed with,
    and the files it writes with their ids.
  - **Glyph**: the selected glyph, and the name and characters of the glyph
    group an edit goes into.
  - **Text**: the selected text on the face.
- **Project Settings**: what every font shares, in three panes. General has
  the format and output folder, Screen Presets the presets fonts pick, and
  Defaults the settings under every font, with the same controls as a font.
- **File** menu: New, Open, Open Recent, Save, Save As, Project Settings…,
  Import snowb Projects…, Export, and Export as snowb Projects….
- **Edit** menu: Undo and Redo for every change to the project, a drag or a
  typed text at a time. While typing in a field, they undo the typing instead.
- **View** menu: zoom, and an Appearance choice of System, Light or Dark.

An edit only writes the setting it changed, into the font's own table, so
comments and what each font extends stay as they are.

## Command line

```sh
gsmith build face.toml                      # every font, for every screen
gsmith info face.toml                       # fonts, ids and screens
gsmith import clock.sbf date.sbf -o face.toml
gsmith export face.toml -o snowb            # each font as a .sbf
```

Import makes a font of each `.sbf`, writes embedded fonts next to the project
and says what a project can't hold, like gradients and shadows. Each line of
snowb's preview text becomes a text on the face. In the studio, an import
opens unsaved, and its embedded fonts are written when it's first saved.
Export writes each font at its design size, which snowb opens as designed.

A font file is found relative to the project, and an installed font by its
PostScript name. A font that can't be found is listed as missing, and an
installed sans-serif stands in for it until it's back.

### Patching in an icon

Add the icon font to the font's `sources` and draw a character from it with a
glyph group:

```toml
[fonts.heart_rate]
sources = [{ installed = "ComicRelief" }, { file = "fa-solid-900.ttf" }]
text = "0123456789-#"

[fonts.heart_rate.glyphs.heart]
characters = "#"
font = "fa-solid-900"   # the source, by file or installed name
letters = "U+F004"      # the heart
scale = 0.85            # relative to the font size
flip_horizontal = true  # mirror it, also flip_vertical
rotation = 90           # clockwise, in quarter turns
y_offset = -1
```

The studio does the same from the glyph panel with **Draw from another font**,
where the icon can also be mirrored and turned. To give other glyphs the same
settings, copy and paste them between glyphs, or type the characters under
**Use for Other Glyphs**, like `!@#$%^&*`, and click **Apply**.

## Garmin Connect IQ

The preview offers every device from your Connect IQ SDK, drawn with the
device's own artwork. It reads the device definitions the
[Connect IQ SDK Manager] downloads, or a folder you choose under
**Devices…**. Plain round and square watch screens are offered too, with or
without an SDK.

Copy the `.fnt` and `.png` into your resources and declare the font with
the characters it contains:

```xml
<fonts>
    <font id="HeartRate" filename="heart_rate.fnt"
          filter="0123456789-#" antialias="true" />
</fonts>
```

When a `fonts.xml` is already in the folder you build or export to, it is
kept up to date. A `<font>` with the same file gets the new `filter`, and a new
font is added with an id made from its file name, `heart_rate.fnt` becoming
`HeartRate`. `outputs` chooses another id. Comments and formatting in the
file are kept.

Connect IQ bitmap fonts have a single colour, set with `dc.setColor` when
drawing. For a differently coloured outline, export a second font with a
stroke and the same metrics and draw it underneath.

## Playdate

Playdate fonts are 1-bit, so every pixel is either ink or empty. Build into
your game's `source` folder and load the font by its name:

```toml
target = "playdate"
output = "source/fonts"

[fonts.time]
sources = [{ installed = "ComicRelief" }]
text = "0123456789:"
size = 32
```

```lua
local time = playdate.graphics.font.new("fonts/time")
time:drawText("12:34", 10, 10)
```

The `.fnt` lists each glyph with its width, and the table holds one glyph per
cell, as described under Fonts in Inside Playdate. The preview offers the
Playdate's 400×240 screen in its simulator frame, with the screen's light
background and dark ink.

## BMFont

The BMFont target writes the AngelCode text format with white glyphs on a
transparent page, which most engines can load and tint. Use it for anything
that isn't a Garmin watch or a Playdate.

## Development

```sh
cargo test
cargo clippy --all-features --tests
cargo fmt --all
```

To check the studio's layout without a screen recorder, have it save a
screenshot of a view and quit:

```sh
GLYPHSMITH_SCREENSHOT=shot.png GLYPHSMITH_VIEW=export glyphsmith face.toml
```

The views are the inspector's tabs, `font`, `export`, `glyph` and `text`, and
`settings-general`, `settings-screenpresets` and `settings-defaults`.

See [DESIGN.md] for how it works and how it's structured.

## Thanks

A big thank you to [snowb-bmf]. Glyphsmith builds each font as a snowb-bmf
project, on its protobuf schema, and its rendering follows snowb-bmf's so fonts
come out the same in both tools. Without that groundwork there would be no
shared format to import and export.

## License

Licensed under [MIT]. The `.sbf` schema in `crates/glyphsmith-core/proto`
comes from the [snowb-bmf repository] under the MIT license. The test fixture
embeds Comic Relief, licensed under the [SIL Open Font License].

The Playdate frame in `crates/glyphsmith/assets/playdate.png` is a screenshot
of Panic's Playdate Simulator. It's Panic's artwork, used without permission,
and will be removed if they ask.

[cargo-packager]: https://docs.crabnebula.dev/packager/
[ci]: https://github.com/bombsimon/glyphsmith/actions/workflows/ci.yml
[ci-badge]: https://github.com/bombsimon/glyphsmith/actions/workflows/ci.yml/badge.svg
[license-badge]: https://img.shields.io/badge/license-MIT-blue.svg
[ciq]: https://developer.garmin.com/connect-iq/overview/
[Playdate]: https://play.date/
[BMFont]: https://www.angelcode.com/products/bmfont/
[Connect IQ SDK Manager]: https://developer.garmin.com/connect-iq/sdk/
[DESIGN.md]: docs/DESIGN.md
[examples]: examples/README.md
[MIT]: LICENSE
[Rust toolchain]: https://rustup.rs/
[SIL Open Font License]: https://openfontlicense.org/
[releases]: https://github.com/bombsimon/glyphsmith/releases
[screenshot]: docs/assets/studio.png
[snowb-bmf]: https://snowb.org/
[snowb-bmf repository]: https://github.com/SilenceLeo/snowb-bmf
