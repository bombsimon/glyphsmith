<!-- markdownlint-disable MD033 MD041 -->
<div align="center">

<img src="crates/glyphsmith/assets/icon@2x.png" alt="" width="112">

# Glyphsmith

**Pixel-perfect bitmap fonts for watches, handhelds and games.**

[![CI][ci-badge]][ci]
[![License: MIT][license-badge]][MIT]

Turn any TrueType or OpenType font into a bitmap font and see it on the exact
screen it's for before you build. Export for Garmin Connect IQ, Playdate, or
any game engine that reads BMFont.

![The Glyphsmith studio previewing a heart rate font on a Forerunner 965][screenshot]

</div>

## Features

- **Studio app** (`glyphsmith`): pick a font, size, characters and stroke,
  and see the result on a watch from your Connect IQ SDK, a Playdate or a
  screen of any size, with your own text dragged into place.
- **Command line** (`gsmith`): regenerate fonts from saved settings, for example
  after adding a character or for another screen size.
- **snowb-bmf compatible**: settings are stored as [snowb-bmf] `.sbf` files,
  so projects open in both tools. A readable TOML form is also available.
- **Icons in the same font**: replace any character with a glyph from
  another font, such as a Font Awesome heart under `#`.
- **Every screen size**: sizes can follow the screen, so one project builds
  matching fonts for each device.

Try the [examples] to see it in action.

## Targets

| Target            | Files                            | Page                       |
| ----------------- | -------------------------------- | -------------------------- |
| Garmin Connect IQ | `name.fnt`, `name.png`           | White on opaque black      |
| BMFont            | `name.fnt`, `name.png`           | White on transparent       |
| Playdate          | `name.fnt`, `name-table-W-H.png` | 1-bit black on transparent |

Pick the target in the studio's font panel or with `--target connect-iq`,
`--target bmfont` or `--target playdate`. Picking a screen in the preview sets
it too: the Playdate to Playdate, a watch to Connect IQ and a custom size to
BMFont. The target is saved with the project, so opening a project keeps it.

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

## Studio

```sh
glyphsmith                    # start with an empty project
glyphsmith heart_rate.sbf     # open a project
```

- **Toolbar**: pick the screen to preview on, zoom, and export.
- **Sidebar** (left): where devices come from and the background, the texts
  on the screen, every glyph, and the exported page.
- **Preview** (middle): drag texts around the screen.
- **Inspector** (right): the font, the selected glyph or the selected text.
  Font sets the target, fonts, size, characters, stroke and spacing. The
  first font is the main font, the rest are fallbacks or icon sources.
  Installed fonts are picked by family and switched with a Style menu, and
  variable fonts get a slider for each axis, such as weight. Glyph
  nudges a glyph or draws it from another font. Selecting something shows it.
- **File** menu: New, Open, Save, Save As (the readable `.toml` form), Save as
  snowb Project (`.sbf`) and Export, which writes the target's files. Save
  keeps the format of the file you opened.
- **View** menu: zoom, and an Appearance choice of System, Light or Dark.

## Command line

Build a font from flags, the way you would with `fontbm`:

```sh
gsmith build --font-file ComicRelief-Regular.ttf --font-size 110 \
  --chars 48-58 --output comic_relief_time
```

This writes `comic_relief_time.fnt` and `comic_relief_time.png`. Add
`--save-project comic_relief_time.sbf` to keep the settings, then rebuild
from them, overriding any setting with a flag:

```sh
gsmith build comic_relief_time.sbf --font-size 80 --output comic_relief_small
gsmith build comic_relief_time.sbf --text "0123456789:%"
```

Convert between `.sbf` and the readable form, and inspect a project:

```sh
gsmith convert heart_rate.sbf heart_rate.sbf.toml
gsmith info heart_rate.sbf
```

A `.sbf` holds its fonts, so it's the file to share or open in snowb. The
readable form only refers to them, as a font file relative to the project or
an installed font by its PostScript name, and fonts are never copied next to
it. A font that can't be found is listed as missing, and an installed
sans-serif stands in for it until it's back.

### Several screen sizes

Tell a project which screen its sizes were chosen for, and build it for any
other screen. The font size, stroke and glyph nudges scale by the screens'
shorter sides and are rounded to whole pixels:

```sh
gsmith build time.sbf --reference-screen 454 --save-project time.sbf
gsmith build time.sbf --screen 260 --output resources-round-260x260/time
gsmith build time.sbf --screen 400x240 --target playdate --output time
```

In the studio, tick **Scale with screen** to set the size as a share of the
screen. **Designed for** shows the screen the sizes are for, which the project
opens on. To make another watch the default, preview on it, click **Design for
This Screen** and save. Sizes are rescaled to it and rounded to whole pixels.

### Exporting every size at once

A project can list the other screens it's exported for. In the studio, tick
them under **Other sizes** in the Export section, which lists every screen
size among your devices. On the command line, name each screen as its Connect
IQ resource folder does, shape first, and save them with the project:

```sh
gsmith build time.sbf --reference-screen 454 \
  --export-screen round-260x260 --export-screen round-390x390 \
  --export-screen semiround-215x180 \
  --output resources/fonts/time --save-project time.sbf
```

The shapes are `round`, `semiround`, `semioctagon` and `rectangle`. Passing
`--export-screen` replaces the project's list rather than adding to it. Once
the sizes are saved, from either place, rebuilding exports all of them:

```sh
gsmith build time.sbf --output resources/fonts/time
```

Pass `--screen` instead to build a single size and skip the list. Each size
goes into its own Connect IQ resource folder beside `resources`, created when
missing:

```text
resources/fonts/time.fnt                   the size it was designed for
resources-round-260x260/fonts/time.fnt
resources-round-390x390/fonts/time.fnt
resources-semiround-215x180/fonts/time.fnt
```

Outside a `resources` folder, the size folders are made next to the font.
Connect IQ picks the font from the folder matching each device's screen, so
declare it with the same id in each folder's `fonts.xml` once. Exports then
keep each declaration up to date. A size you don't need can be unticked, and
its folder deleted.

### Saving where a project exports

A project can also remember where it exports to, so building it needs no
flags. Each output is a path without extension, with an optional font id for
`fonts.xml`. One project can export under several names, for a watch face that
loads the same font under two ids:

```sh
gsmith build fonts/date_small.toml --reference-screen round-240x240 \
  --export-output resources/fonts/date=Date \
  --export-output resources/fonts/date_large=DateLarge \
  --design-size-in-screen-folder --save-project fonts/date_small.toml
gsmith build fonts/date_small.toml
```

Outputs are saved relative to the project file. `--output` and `--font-id`
still build a single output instead, so existing commands keep working.

By default the design size goes in the folder an output names, here
`resources/fonts`, as the fallback for every other screen.
`--design-size-in-screen-folder` writes it into the design screen's own
folder instead, here `resources-round-240x240/fonts`. That needs the design
screen's shape, which `--reference-screen round-240x240` gives. Projects
designed for different screens can then share `resources/fonts/date`, each
landing in its own folder.

In the studio, both are in the Export section: **Add…** under **Outputs**
adds a place to export to, and **Design size** picks **Output folder** or
**Screen folder**. With outputs saved, **Export** writes them all without
asking where.

### Patching in an icon

In the readable form, add the icon font to `fonts` and point a glyph at the
character to draw:

```toml
[[fonts]]
installed = "ComicRelief"

[[fonts]]
file = "fa-solid-900.ttf"

[project]
text = "0123456789-#"

[project.glyphs."#".source]
font_index = 1          # fa-solid-900.ttf
letter = "U+F004"       # the heart
scale = 0.85            # relative to the font size
flip_horizontal = true  # mirror it, also flip_vertical
rotation = 90           # clockwise, in quarter turns

[project.glyphs."#".adjust_metric]
y_offset = -1
```

The studio does the same from the glyph panel with **Draw from another font**,
where the icon can also be mirrored and turned. To give other glyphs the same
settings, copy and paste them between glyphs, or type the characters under **Use
for Other Glyphs**, like `!@#$%^&*`, and click **Apply**.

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
`HeartRate`. Pass `--font-id` to `gsmith build` to choose the id instead.
Comments and formatting in the file are kept.

Connect IQ bitmap fonts have a single colour, set with `dc.setColor` when
drawing. For a differently coloured outline, export a second font with a
stroke and the same metrics and draw it underneath.

## Playdate

Playdate fonts are 1-bit, so every pixel is either ink or empty. Build into
your game's `source` folder and load the font by its name:

```sh
gsmith build time.sbf --target playdate --screen 400x240 \
  --output source/fonts/time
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

See [DESIGN.md] for how it works and how it's structured.

## Thanks

A big thank you to [snowb-bmf]. Glyphsmith's project format is snowb-bmf's
`.sbf` format, built on its protobuf schema, and its rendering follows
snowb-bmf's so fonts come out the same in both tools. Without that groundwork
there would be no shared format to build on.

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
