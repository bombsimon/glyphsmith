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

![The Glyphsmith studio previewing a watch face on a Forerunner 965][screenshot]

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
- **Every screen size**: design for one screen and build matching fonts for the
  others, each in its Connect IQ resource folder.
- **Icons in the same font**: replace any character with a glyph from
  another font, such as a Font Awesome heart under `#`.
- **Strokes and variable fonts**: outline glyphs, and set the weight and other
  axes of a variable font.
- **snowb-bmf compatible**: import [snowb-bmf] `.sbf` projects, and export
  fonts as them.
- **Coming from BMFont**: import `.fnt` files to rebuild them, as long as you
  have the font they name.

Try the [examples] to see it in action.

## Targets

| Target            | Files                            | Page                       |
| ----------------- | -------------------------------- | -------------------------- |
| Garmin Connect IQ | `name.fnt`, `name.png`           | White on opaque black      |
| BMFont            | `name.fnt`, `name.png`           | White on transparent       |
| Playdate          | `name.fnt`, `name-table-W-H.png` | 1-bit black on transparent |

A project names its target with `target = "connect-iq"`, `"bmfont"` or
`"playdate"`, and Connect IQ when it doesn't. The studio sets it in Project
Settings. BMFont is the one for game engines, which load the page and tint it.
BMFont and Playdate fonts carry the font's own kerning. Connect IQ fonts
don't, since it isn't known whether watches apply it.

Connect IQ and BMFont fonts can also spread their glyphs over several pages,
with `pages = 3` or **Pages** in the Font tab, written as `name_0.png`,
`name_1.png` and so on.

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
it on your PATH. The `.deb` already does. The releases also have `gsmith` on its
own, for build servers.

The app isn't signed yet. On macOS, open it the first time from System
Settings › Privacy & Security, and on Windows choose **More info** › **Run
anyway** in SmartScreen.

## Building

You need a [Rust toolchain]. On Debian and Ubuntu, also install the libraries
the app links to:

```sh
sudo apt-get install libgtk-3-dev libxkbcommon-dev \
  libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev
```

Then build it:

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

[[preview]]
font = "Time"
text = "10:42"
x = 0.5
y = 0.45
```

- `[screens.<name>]` is a preset of screens to build for, see
  [Screens and scaling](#screens-and-scaling).
- `[fonts.<name>]` writes `<output>/<name>.fnt` with the id `<Name>`, so
  `heart_rate` becomes `HeartRate`. `outputs` lists other files or ids, like
  `outputs = ["date", { file = "date_large", id = "DateLarge" }]`.
- Settings a font leaves out come from the font it `extends`, then
  `[defaults]`.
- `sources` are font files, relative to the project, or installed fonts by
  PostScript name, like `{ installed = "Oswald-Bold" }`. The first is the main
  font and the others fill in characters it lacks.
- `[[preview]]`, `background` and `preview_device` set up the mockup in the
  studio. They don't change what's built.

[DESIGN.md] lists every key, and
[`examples/seaside/seaside.toml`](examples/seaside/seaside.toml) is a whole
face with variants for small watches.

## Screens and scaling

You choose sizes in pixels for one screen, and Glyphsmith scales the font to
the others. A preset names those screens:

- `design` is the screen the pixel sizes are for.
- `sizes` are the other screens to build for.
- `include` adds the screens of other presets.

Screens are written as a shape and size, like `round-454x454`, and cover every
watch with that screen. An SDK device id like `fr965` works too, as another way
to write its screen size, but then the project only opens and builds where
that device is installed.

Font size, stroke, offsets and nudges scale by the screens' shorter sides and
are rounded to whole pixels, so 110 px on a 454 px screen becomes 63 px on a
260 px one. Spacing, padding and the page size stay as they are.

### What each watch loads

The design size goes into `output`, and every other size into a Connect IQ
resource folder beside `resources`:

```text
resources/fonts/time.fnt                   454x454, and the fallback
resources-round-260x260/fonts/time.fnt
resources-round-416x416/fonts/time.fnt
```

A watch whose screen isn't in the preset loads the fallback **unscaled**, so
list every size your app supports. The preview shows the same: pick a watch
that isn't covered and the text is as big or small as it would be there.

### A different font for small watches

When scaling isn't enough, add a second preset and a variant for it that
writes the same file:

```toml
[screens.large]
design = "round-454x454"
sizes = ["round-390x390", "round-416x416"]

[screens.small]
design = "round-240x240"
fallback = false
sizes = ["round-218x218", "round-260x260"]

[fonts.date]
screens = "large"
text = "0123456789"
size = 24

[fonts.date_small]
extends = "date"
screens = "small"
size = 17
outputs = ["date"]
```

Both are loaded as `Date`. `fallback = false` puts the small design size in
its own folder, leaving the fallback to the large font. Building refuses two
fonts writing the same file, and an id without a fallback.

A single font can change its preset's design screen or fallback, like
`screens = { use = "large", design = "round-416x416" }`.

### In the studio

- **Project Settings › Screen Presets** adds and edits presets, and shows
  how many of your SDK's devices have each size.
- **Project Settings › Defaults** picks the preset fonts use unless they
  choose their own.
- The inspector's **Export** tab picks the preset of one font, and what it
  extends.
- The device picker in the toolbar only changes the watch you preview on.
  Trying other watches never changes which sizes are built.

With a preset, the **Font** tab shows the size as a share of the screen,
beside its pixels on the previewed watch. It also says when that watch isn't
in the preset, or loads another font instead.

## Studio

```sh
glyphsmith                    # start a new project
glyphsmith face.toml          # open a project
```

- **Font tabs**: right-click one to rename, duplicate, remove or add a
  variant, or to copy another font's settings.
- **Preview**: drag texts into place. They snap to the screen's centre and to
  each other, unless you hold ⌘ (Ctrl elsewhere). Arrow keys move the selected
  text a pixel, or ten with Shift. Scroll or pinch to zoom, and drag beside
  the texts to pan. Clicking a text edits its font.
- **Sidebar**: where devices come from, the background colour or image, the
  texts, the glyphs and the exported page.
- **Inspector**: the font, where it's exported, the selected glyph and the
  selected text. A dot marks a setting the font sets itself. Hover a setting's
  name to see where its value comes from, and right-click it to reset it or
  make it the default for every font.
- **Export** builds every font, like `gsmith build`. Problems that would stop
  it show in the status bar.

Every change to the project can be undone. An edit only writes the setting it
changed, so comments and the order of the file stay as they are. When the file
changes on disk, say from an agent or git, the studio reloads it, or warns you
instead if you have unsaved changes.

## Command line

```sh
gsmith build face.toml                      # every font, for every screen
gsmith build --check face.toml              # fail if built fonts are out of date
gsmith info face.toml                       # fonts, ids and screens
gsmith import clock.sbf date.fnt -o face.toml
gsmith export face.toml -o snowb            # each font as a .sbf
```

Import makes a font of each `.sbf`, writes embedded fonts next to the project
and says what a project can't hold, like gradients and shadows. A BMFont `.fnt`
only names its font, which is looked for beside the file and among installed
fonts, and its characters, size, spacing, line height and baseline carry over.
Export writes each font at its design size. The studio does both from the File menu.

`build --check` writes nothing and lists the files a build would change, so CI
can catch a project changed without rebuilding. It renders with the same fonts,
so use font files in the repository rather than installed fonts there.

A source font that can't be found is listed as missing, and an installed
sans-serif stands in for it until it's back.

## Patching in an icon

Add the icon font to the font's `sources` and draw a character from it with a
glyph group:

```toml
[fonts.heart_rate]
sources = [{ installed = "ComicRelief" }, { file = "fa-solid-900.ttf" }]
text = "0123456789-#"
size = 34

[fonts.heart_rate.glyphs.heart]
characters = "#"
font = "fa-solid-900"   # the source, by file or installed name
letters = "U+F004"      # the heart, one letter per character
scale = 0.85            # relative to the font size
rotation = 90           # clockwise, in quarter turns
flip_horizontal = true  # also flip_vertical
y_offset = -1
```

In the studio, select the glyph and turn on **Draw from another font**. To
reuse its settings, copy and paste them between glyphs, or type the characters
under **Use for Other Glyphs**.

A glyph can also be drawn from a PNG of its own, at the image's size and with
its brightness as the glyph's. Choose one under **Image** in the Glyph tab, or
name it in the group:

```toml
[fonts.time.glyphs.":"]
image = "icons/star.png"   # relative to the project file
x_advance = 4
```

## Garmin Connect IQ

The studio previews on the devices of your Connect IQ SDK, drawn with their own
artwork. It finds those the [Connect IQ SDK Manager] downloads, or pick
**SDK in Another Folder…** under **Devices** in the sidebar. Plain round and
square screens work without an SDK.

Connect IQ also needs each font declared in a `fonts.xml` beside it. Glyphsmith
never creates that file, but keeps an existing one up to date. Put this in
`resources/fonts` and in the same folder for each other size, and building adds
the fonts to it:

```xml
<fonts>
</fonts>
```

Each `<font>` gets its id, file and characters. Your comments and formatting
are kept.

Connect IQ bitmap fonts have a single colour, set with `dc.setColor` when
drawing. For a differently coloured outline, export a second font with a
stroke and the same metrics and draw it underneath.

## Playdate

Playdate fonts are 1-bit, so every pixel is either ink or empty. They need no
`screens`. Build into your game's `source` folder and load the font by its
name:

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
