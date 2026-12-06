# Examples

Projects built from the repository root:

```sh
gsmith build examples/face.toml
glyphsmith examples/face.toml
```

- `face.toml`: large outlined time digits, and a heart rate in Comic Relief
  with the Font Awesome heart (U+F004) drawn under `#`, so `"#72"` shows the
  heart before the number. Designed for a 454 px screen and scaled to two
  others.
- `seaside/seaside.toml`: every font of a whole watch face, with variants for
  small watches. It needs Oswald, Font Awesome 7 Free Solid and Weather Icons
  installed.

## Fonts

- Comic Relief, licensed under the SIL Open Font License, see
  `fonts/ComicRelief-OFL.txt`.
- Font Awesome 7 Free Solid, whose fonts are licensed under the SIL Open Font
  License, see `fonts/FontAwesome-LICENSE.txt`.
