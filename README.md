# Glyphsmith

Make bitmap fonts for Garmin Connect IQ watch faces and apps, and see how they
look on the actual device before you build.

- **Studio app** (`glyphsmith`): pick a font, size, characters and stroke,
  and see the result on any device from your Connect IQ SDK, with your own
  text dragged into place.
- **Command line** (`gsmith`): regenerate fonts from saved settings, for example
  after adding a character or for another size.
- **snowb-bmf compatible**: settings are stored as [snowb-bmf] `.sbf` files,
  so projects open in both tools. A readable TOML form is also available.
- **Icons in the same font**: replace any character with a glyph from
  another font, such as a Font Awesome heart under `#`.

Fonts are exported the way the Connect IQ compiler expects them: a BMFont
text `.fnt` and a single PNG page with white glyphs on black.

Try the [examples] to see it in action.

## Building

You need a [Rust toolchain].

```sh
cargo build --release
```

This builds `target/release/glyphsmith` and `target/release/gsmith`.

The device preview uses the device definitions and images that the
[Connect IQ SDK Manager] downloads. Without them, it offers plain round
screens.

## Studio

```sh
glyphsmith                    # start with an empty project
glyphsmith heart_rate.sbf     # open a project
```

- **Font** (left): add installed fonts or font files, then set the size,
  characters, line height, stroke and spacing. The first font is the main
  font, the rest are fallbacks or icon sources.
- **Preview** (middle): choose a device and drag text around its screen. Add
  more lines with their own colour and alignment, and set a background colour
  or image.
- **Glyphs** (right): the exported page. Pick a glyph to nudge its position
  and advance, or to draw it from another font.
- **Export** writes the `.fnt` and `.png`. **Save** writes `.sbf`, or the
  readable form when the file name ends in `.toml`.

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

### Several screen sizes

Tell a project which screen its sizes were chosen for, and build it for any
other screen. The font size, stroke and glyph nudges scale with the screen
and are rounded to whole pixels:

```sh
gsmith build time.sbf --reference-screen 454 --save-project time.sbf
gsmith build time.sbf --screen 260 --output resources-round-260x260/time
gsmith build time.sbf --screen 416 --output resources-round-416x416/time
```

In the studio, tick **Scale with screen** to set the size as a share of the
screen. The preview and the export then follow the selected device.

### Patching in an icon

In the readable form, add the icon font to `font_files` and point a glyph at
the character to draw:

```toml
font_files = ["heart_rate.font-0.ttf", "fa-solid-900.ttf"]

[project]
text = "0123456789-#"

[project.glyphs."#".source]
font_index = 1          # fa-solid-900.ttf
letter = "U+F004"       # the heart
scale = 0.85            # relative to the font size

[project.glyphs."#".adjust_metric]
y_offset = -1
```

The studio does the same from the glyph panel with **Draw from another
font**.

## Using the font on the watch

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

Bitmap fonts have a single colour, set with `dc.setColor` when drawing. For
a differently coloured outline, export a second font with a stroke and the
same metrics and draw it underneath.

## Development

```sh
cargo test
cargo clippy --all-features --tests
cargo fmt --all
```

See [DESIGN.md] for how it works and how it's structured.

## License

Licensed under [MIT]. The `.sbf` schema in `crates/glyphsmith-core/proto`
comes from the [snowb-bmf repository] under the MIT license. The test fixture
embeds Comic Relief, licensed under the [SIL Open Font License].

[Connect IQ SDK Manager]: https://developer.garmin.com/connect-iq/sdk/
[DESIGN.md]: docs/DESIGN.md
[examples]: examples/README.md
[MIT]: LICENSE
[Rust toolchain]: https://rustup.rs/
[SIL Open Font License]: https://openfontlicense.org/
[snowb-bmf]: https://snowb.org/
[snowb-bmf repository]: https://github.com/SilenceLeo/snowb-bmf
