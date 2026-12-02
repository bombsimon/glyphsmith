# Examples

Projects in the readable form, built from the repository root:

```sh
gsmith build examples/heart_rate.sbf.toml --screen 416
gsmith build examples/time.sbf.toml --screen 260
glyphsmith examples/heart_rate.sbf.toml
```

- `heart_rate.sbf.toml`: Comic Relief digits with the Font Awesome heart
  (U+F004) drawn under `#`, so `"#72"` shows the heart before the number.
- `time.sbf.toml`: large time digits with a rounded 8 px stroke.

Both are designed for a 454 px screen and scale to the screen they are built
for.

## Fonts

- Comic Relief, licensed under the SIL Open Font License, see
  `fonts/ComicRelief-OFL.txt`.
- Font Awesome 7 Free Solid, whose fonts are licensed under the SIL Open Font
  License, see `fonts/FontAwesome-LICENSE.txt`.
