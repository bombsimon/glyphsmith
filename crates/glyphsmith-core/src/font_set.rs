//! A Glyphsmith project: every font a watch face needs, in one readable file.
//!
//! Screens are named presets, and each font picks one. A font can extend another, taking its
//! settings table by table and overriding only what it lists, so a font for small screens or
//! a larger size of the same look repeats nothing. Each font becomes an ordinary [`Project`],
//! so building and exporting work exactly as for a single project.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use bytes::Bytes;
use serde::Deserialize;
use thiserror::Error;

use crate::bmfont::{
    BitmapFontBuilder, GRADIENT_FILL, LINEAR_GRADIENT, PATTERN_FILL, RADIAL_GRADIENT, SOLID_FILL,
};
use crate::character;
use crate::device::{DeviceCatalog, ScreenShape};
use crate::export::{
    ExportMode, OutputExport, export_all, fnt_path, path_for_screen, resource_folder,
};
use crate::fonts_xml::resource_id;
use crate::project::new_project;
use crate::sbf::{
    ExportOutput, Fill, FontResource, FontSource, GlyphSource, Gradient, GradientColor, Metric,
    PatternTexture, Project, ReferenceScreen, Shadow,
};
use crate::screen_scale::scale_for_screen;
use crate::target::ExportTarget;

/// Keys a font keeps to itself: extending a font takes its look, not where it goes.
mod fnt;
mod image_files;
pub mod import;
mod presets;
pub mod snowb;

pub use image_files::ImageFiles;

/// What a font never takes from the one it extends: `outputs`, or the two would write the same
/// files.
const NOT_INHERITED: [&str; 2] = ["extends", "outputs"];
/// What a font keeps when it takes another's settings.
const OWN_KEYS: [&str; 3] = ["extends", "screens", "outputs"];

/// snowb's stroke placements, in the order it numbers them.
const STROKE_PLACEMENTS: [&str; 3] = ["outside", "center", "inside"];
/// How a stroke turns corners, named as canvas names them. Caps never show, as outlines are
/// closed.
const STROKE_JOINS: [&str; 3] = ["round", "miter", "bevel"];
/// How a pattern repeats, named as canvas names them.
const PATTERN_REPEATS: [&str; 4] = ["repeat", "repeat-x", "repeat-y", "no-repeat"];

#[derive(Debug, Error)]
pub enum FontSetError {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Toml(#[from] toml::de::Error),
    #[error("{0}")]
    Invalid(String),
}

fn invalid(message: impl Into<String>) -> FontSetError {
    FontSetError::Invalid(message.into())
}

/// The file as written, before fonts are resolved.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetFile {
    /// Where each font's design size goes, relative to the file, like `resources/fonts`.
    output: String,
    #[serde(default)]
    target: Option<String>,
    /// Settings under every font.
    #[serde(default)]
    defaults: toml::Table,
    #[serde(default)]
    screens: BTreeMap<String, ScreenPreset>,
    fonts: toml::Table,
    #[serde(default)]
    preview: Vec<PreviewText>,
    #[serde(default)]
    background: Background,
    /// The watch the studio previews the face on: an SDK device id, or a size like
    /// `round-454x454`.
    #[serde(default)]
    preview_device: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScreenPreset {
    /// The screen sizes are chosen for: an SDK device id, or a size like `round-454x454`.
    #[serde(default)]
    pub design: Option<String>,
    /// The other screens the font is scaled to.
    #[serde(default)]
    pub sizes: Vec<String>,
    /// Other presets whose design and sizes are scaled to as well.
    #[serde(default)]
    pub include: Vec<String>,
    /// Whether the design size goes in `output`, the fallback for every watch without a folder
    /// of its own, rather than in its screen's own folder.
    #[serde(default = "is_fallback")]
    pub fallback: bool,
}

impl Default for ScreenPreset {
    fn default() -> Self {
        Self {
            design: None,
            sizes: Vec::new(),
            include: Vec::new(),
            fallback: true,
        }
    }
}

fn is_fallback() -> bool {
    true
}

/// A preset by name, or a preset with some of it changed.
#[derive(Deserialize)]
#[serde(untagged)]
enum ScreensChoice {
    Preset(String),
    Changed {
        #[serde(rename = "use")]
        preset: String,
        #[serde(default)]
        design: Option<String>,
        #[serde(default)]
        fallback: Option<bool>,
    },
}

/// A file name, or a file name with a `fonts.xml` id other than its own in PascalCase.
#[derive(Deserialize)]
#[serde(untagged)]
enum OutputChoice {
    File(String),
    WithId { file: String, id: String },
}

/// A font's settings once its defaults and the fonts it extends are laid under it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FontSettings {
    screens: Option<ScreensChoice>,
    #[serde(default)]
    outputs: Option<Vec<OutputChoice>>,
    #[serde(default)]
    sources: Vec<SourceChoice>,
    #[serde(default)]
    text: String,
    size: Option<i32>,
    #[serde(default)]
    line_height: Option<f32>,
    /// How far outline points snap towards whole pixels, from 0 to 100.
    #[serde(default)]
    sharpness: i32,
    #[serde(default)]
    color: Option<String>,
    /// Fills glyphs with a gradient in place of `color`.
    #[serde(default)]
    gradient: Option<GradientChoice>,
    /// Fills glyphs with a repeated image in place of `color`.
    #[serde(default)]
    pattern: Option<PatternChoice>,
    #[serde(default)]
    spacing: Option<i32>,
    #[serde(default)]
    padding: i32,
    /// The page's size, packed as small as it goes without one.
    #[serde(default)]
    page_size: Option<PageSizeChoice>,
    /// Glyphs in order in equal cells, this many to a row, rather than packed. 0 packs them.
    #[serde(default)]
    grid_columns: i32,
    /// How many pages the glyphs are spread over. Only BMFont fonts have more than one.
    #[serde(default = "one_page")]
    pages: i32,
    /// How many bits of each advance and kerning amount are fractions of a pixel, like
    /// snowb's xFractional. Only BMFont fonts write them.
    #[serde(default)]
    advance_fraction_bits: i32,
    /// `false` keeps every glyph in a box an em wide and a line tall, rather than cut to its
    /// ink.
    #[serde(default = "trims")]
    trim: bool,
    #[serde(default)]
    x_offset: i32,
    #[serde(default)]
    y_offset: i32,
    #[serde(default)]
    x_advance: i32,
    #[serde(default)]
    stroke: Option<StrokeChoice>,
    #[serde(default)]
    shadow: Option<ShadowChoice>,
    #[serde(default)]
    inner_shadow: Option<ShadowChoice>,
    /// Variable font axes by tag, like `wght = 600`.
    #[serde(default)]
    variations: BTreeMap<String, f32>,
    #[serde(default)]
    glyphs: toml::Table,
}

/// A stroke, or `false` to drop one a base font has.
#[derive(Deserialize)]
#[serde(untagged)]
enum StrokeChoice {
    Off(bool),
    On(StrokeSettings),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StrokeSettings {
    #[serde(default)]
    color: Option<String>,
    width: i32,
    #[serde(default)]
    placement: Option<String>,
    #[serde(default)]
    join: Option<String>,
    #[serde(default)]
    gradient: Option<GradientSettings>,
    #[serde(default)]
    pattern: Option<PatternSettings>,
}

/// A pattern, or `false` to drop one a base font has.
#[derive(Deserialize)]
#[serde(untagged)]
enum PatternChoice {
    Off(bool),
    On(PatternSettings),
}

/// An image repeated across glyphs from the pen and the top of the line, like a canvas
/// pattern.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PatternSettings {
    /// A PNG, relative to the project file.
    image: String,
    #[serde(default = "unscaled")]
    scale: f64,
    #[serde(default)]
    repeat: Option<String>,
}

fn unscaled() -> f64 {
    1.0
}

/// A gradient, or `false` to drop one a base font has.
#[derive(Deserialize)]
#[serde(untagged)]
enum GradientChoice {
    Off(bool),
    On(GradientSettings),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GradientSettings {
    #[serde(rename = "type", default)]
    kind: Option<String>,
    /// Degrees clockwise from pointing right, for a linear gradient.
    #[serde(default)]
    angle: f32,
    stops: Vec<GradientStopSettings>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GradientStopSettings {
    at: f32,
    color: String,
}

/// A shadow, or `false` to drop one a base font has.
#[derive(Deserialize)]
#[serde(untagged)]
enum ShadowChoice {
    Off(bool),
    On(ShadowSettings),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShadowSettings {
    #[serde(default)]
    color: Option<String>,
    #[serde(default)]
    blur: i32,
    #[serde(default)]
    x_offset: i32,
    #[serde(default)]
    y_offset: i32,
}

fn trims() -> bool {
    true
}

fn one_page() -> i32 {
    1
}

/// A page size, or `false` to drop one a base font has.
#[derive(Deserialize)]
#[serde(untagged)]
enum PageSizeChoice {
    Off(bool),
    On(PageSize),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PageSize {
    width: i32,
    height: i32,
    /// Whether the page is exactly this size, rather than at most.
    #[serde(default)]
    fixed: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum SourceChoice {
    Installed(String),
    File(PathBuf),
}

/// Settings shared by a group of characters, each optionally drawn from another font.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GlyphGroup {
    /// The characters, or the group's own name when that is a single character.
    #[serde(default)]
    characters: Option<String>,
    /// The source font to draw from, by installed name or file name.
    #[serde(default)]
    font: Option<String>,
    /// The characters to draw, one per character in order, as themselves or like `U+F54B`.
    #[serde(default)]
    letters: Option<String>,
    #[serde(default)]
    scale: f32,
    #[serde(default)]
    rotation: i32,
    #[serde(default)]
    flip_horizontal: bool,
    #[serde(default)]
    flip_vertical: bool,
    #[serde(default)]
    x_offset: i32,
    #[serde(default)]
    y_offset: i32,
    #[serde(default)]
    x_advance: i32,
    /// Pixels added after each character before the one named, like `{ V = -2 }`, on top of
    /// the font's own kerning. 0 drops what an earlier group set.
    #[serde(default)]
    kerning: BTreeMap<String, i32>,
    /// `false` draws the characters from the font itself again, dropping an earlier source.
    #[serde(default)]
    source: Option<bool>,
    /// A PNG drawn in place of each character, or `false` to drop one an earlier group set.
    #[serde(default)]
    image: Option<GlyphImageChoice>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum GlyphImageChoice {
    Off(bool),
    File(String),
}

/// A text on the face preview, drawn in the font with this `fonts.xml` id.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewText {
    pub font: String,
    pub text: String,
    /// Where the text sits, as a share of the screen's width and height.
    pub x: f32,
    pub y: f32,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub justify: Option<String>,
}

/// Every font of a Glyphsmith project, each ready to build and export.
#[derive(Debug, Clone)]
pub struct FontSet {
    /// Where each font's design size goes, relative to the file, as the file writes it.
    pub output: String,
    /// The screen presets fonts pick by name.
    pub screen_presets: BTreeMap<String, ScreenPreset>,
    /// Settings under every font, as the file writes them.
    pub defaults: toml::Table,
    /// In the order the file lists them.
    pub fonts: Vec<SetFont>,
    pub preview: Vec<PreviewText>,
    /// What the face preview shows behind the texts, with its image found from the file.
    pub background: Background,
    /// The watch the face is previewed on, as the file names it.
    pub preview_device: Option<String>,
    /// That watch's screen, unless it's a device this SDK doesn't have.
    pub preview_screen: Option<ReferenceScreen>,
    /// What keeps the fonts from being exported, like two writing the same file.
    pub problems: Vec<String>,
    /// Images the fonts name, like patterns, with what was read from them.
    pub images: ImageFiles,
}

/// What the face preview shows behind its texts.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Background {
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub image: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct SetFont {
    /// The font's key in the file, like `date_small`.
    pub name: String,
    /// The font as a project, with its screens and outputs set.
    pub project: Project,
    /// Its settings with everything it takes from elsewhere filled in.
    settings: toml::Table,
    /// Where its settings come from, its own table first and the defaults last.
    layers: Vec<(Origin, toml::Table)>,
}

/// Where a font's value for a setting comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// The font's own table.
    Own,
    /// The table of a font it extends, directly or through others.
    Font(String),
    Defaults,
    /// Nothing lists it, so it's Glyphsmith's default.
    Unlisted,
}

impl SetFont {
    /// Where the value at `path`, like `["size"]` or `["glyphs", "colon", "y_offset"]`, comes
    /// from.
    pub fn origin(&self, path: &[&str]) -> Origin {
        self.layers
            .iter()
            .find(|(_, table)| value_at(table, path).is_some())
            .map_or(Origin::Unlisted, |(origin, _)| origin.clone())
    }

    /// The value the font has at `path`, with what it inherits filled in.
    pub fn value(&self, path: &[&str]) -> Option<&toml::Value> {
        value_at(&self.settings, path)
    }

    /// The value at `path` in the font's own table, like the font it `extends`.
    pub fn own_value(&self, path: &[&str]) -> Option<&toml::Value> {
        self.layers
            .first()
            .filter(|(origin, _)| *origin == Origin::Own)
            .and_then(|(_, table)| value_at(table, path))
    }

    /// The names of the font's glyph groups, in the order they apply.
    pub fn glyph_groups(&self) -> Vec<String> {
        self.settings
            .get("glyphs")
            .and_then(toml::Value::as_table)
            .map(|glyphs| glyphs.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// The glyph group an edit to `character` goes into, with how many characters it sets and
    /// where it comes from.
    pub fn glyph_group_of(&self, character: char) -> Option<(String, usize, Origin)> {
        let (name, group) = self.glyph_group(character)?;

        Some((
            name.clone(),
            group_characters(name, group).len(),
            self.origin(&["glyphs", name]),
        ))
    }

    /// The value the font takes at `path` when its own table doesn't list one.
    fn inherited(&self, path: &[&str]) -> Option<toml::Value> {
        self.layers
            .iter()
            .skip(1)
            .find_map(|(_, table)| value_at(table, path))
            .cloned()
            .or_else(|| unlisted_value(path))
    }

    /// The glyph group a character is drawn by, the last one listing it, with its settings.
    fn glyph_group(&self, character: char) -> Option<(&String, &toml::Table)> {
        self.settings
            .get("glyphs")
            .and_then(toml::Value::as_table)?
            .iter()
            .filter_map(|(name, group)| Some((name, group.as_table()?)))
            .rfind(|(name, group)| group_characters(name, group).contains(&character))
    }
}

/// The characters a glyph group sets: those it lists, or its name when that's one character.
fn group_characters(name: &str, group: &toml::Table) -> Vec<char> {
    match group.get("characters").and_then(toml::Value::as_str) {
        Some(characters) => characters.chars().collect(),
        None if name.chars().count() == 1 => name.chars().collect(),
        None => Vec::new(),
    }
}

fn value_at<'a>(table: &'a toml::Table, path: &[&str]) -> Option<&'a toml::Value> {
    let (last, parents) = path.split_last()?;
    let mut table = table;

    for key in parents {
        table = table.get(*key)?.as_table()?;
    }

    table.get(*last)
}

/// What a setting is when nothing lists it, so listing it at that value says nothing.
fn unlisted_value(path: &[&str]) -> Option<toml::Value> {
    let zero = || Some(toml::Value::Integer(0));

    match path {
        [
            "sharpness"
            | "padding"
            | "grid_columns"
            | "advance_fraction_bits"
            | "x_offset"
            | "y_offset"
            | "x_advance",
        ] => zero(),
        ["stroke" | "shadow" | "inner_shadow" | "gradient" | "pattern" | "page_size"] => {
            Some(toml::Value::Boolean(false))
        }
        ["trim"] => Some(toml::Value::Boolean(true)),
        ["pages"] => Some(toml::Value::Integer(1)),
        [
            "glyphs",
            _,
            "x_offset" | "y_offset" | "x_advance" | "rotation",
        ] => zero(),
        ["glyphs", _, "flip_horizontal" | "flip_vertical" | "image"] => {
            Some(toml::Value::Boolean(false))
        }
        _ => None,
    }
}

/// A font's tables from its own to the defaults, each with where it comes from.
fn layers(file: &SetFile, name: &str) -> Vec<(Origin, toml::Table)> {
    let mut layers = Vec::new();
    let mut current = name.to_owned();
    let mut origin = Origin::Own;

    // Loops were refused when the font's settings were resolved.
    while let Some(own) = file.fonts.get(&current).and_then(toml::Value::as_table) {
        let mut table = own.clone();

        if origin != Origin::Own {
            table.retain(|key, _| !NOT_INHERITED.contains(&key));
        }

        layers.push((origin, table));

        match own.get("extends").and_then(toml::Value::as_str) {
            Some(base) if layers.len() <= file.fonts.len() => {
                current = base.to_owned();
                origin = Origin::Font(current.clone());
            }
            _ => break,
        }
    }

    layers.push((Origin::Defaults, file.defaults.clone()));

    layers
}

impl FontSet {
    /// Reads a file, with font files and outputs relative to it and devices from `catalog`.
    pub fn read(path: &Path, catalog: &DeviceCatalog) -> Result<Self, FontSetError> {
        let folder = path.parent().unwrap_or(Path::new(""));

        Self::parse(&fs::read_to_string(path)?, folder, catalog)
    }

    pub fn parse(text: &str, folder: &Path, catalog: &DeviceCatalog) -> Result<Self, FontSetError> {
        Self::parse_with(text, folder, catalog, &mut FontLoader::default())
    }

    /// Parses with fonts read through `loader`, which keeps them for parsing again after an edit.
    fn parse_with(
        text: &str,
        folder: &Path,
        catalog: &DeviceCatalog,
        loader: &mut FontLoader,
    ) -> Result<Self, FontSetError> {
        let file: SetFile = toml::from_str(text)?;

        for key in ["extends", "outputs"] {
            if file.defaults.contains_key(key) {
                return Err(invalid(format!(
                    "defaults can't set {key}, each font sets its own"
                )));
            }
        }

        let target = match &file.target {
            Some(name) => Some(
                ExportTarget::parse(name)
                    .ok_or_else(|| invalid(format!("{name} is not a target")))?,
            ),
            None => None,
        };
        let screens = Screens {
            presets: &file.screens,
            catalog,
        };

        // A preset no font uses yet is still checked, so a typo shows when it's made.
        for name in file.screens.keys() {
            screens.covered(name, &mut Vec::new())?;
        }

        let mut images = loader.chosen_images.clone();
        let fonts = file
            .fonts
            .keys()
            .map(|name| {
                let mut resolved = resolve(&file, name, &mut Vec::new())?;
                resolved.remove("extends");
                let settings: FontSettings = toml::Value::Table(resolved.clone())
                    .try_into()
                    .map_err(|error| invalid(format!("fonts.{name}: {error}")))?;
                let mut project = settings.into_project(
                    name,
                    folder,
                    &file.output,
                    &screens,
                    loader,
                    &mut images,
                )?;

                if let Some(target) = target {
                    target.set_on(&mut project);
                }

                Ok(SetFont {
                    name: name.clone(),
                    project,
                    settings: resolved,
                    layers: layers(&file, name),
                })
            })
            .collect::<Result<Vec<_>, FontSetError>>()?;

        let problems = output_problems(&fonts, &folder.join(&file.output));
        // Opening on another watch beats refusing a file over a device the SDK lacks here.
        let preview_screen = file
            .preview_device
            .as_deref()
            .and_then(|name| screens.screen(name).ok());
        let background = Background {
            image: file
                .background
                .image
                .as_ref()
                .map(|image| folder.join(image)),
            ..file.background
        };

        Ok(Self {
            output: file.output,
            screen_presets: file.screens,
            defaults: file.defaults,
            fonts,
            preview: file.preview,
            background,
            preview_device: file.preview_device,
            preview_screen,
            problems,
            images,
        })
    }
}

/// How a font is used on a watch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenUse {
    /// It's designed for the watch's screen, or scaled to it.
    BuiltFor,
    /// It isn't built for the screen, so the watch loads it at its design size.
    Fallback,
    /// The watch doesn't load it, but the font at this place under the same id, if any.
    Unused { instead: Option<usize> },
}

/// What exporting one font of a set wrote, with the warnings from building it.
#[derive(Debug)]
pub struct SetFontExport {
    pub name: String,
    pub warnings: Vec<String>,
    pub outputs: Vec<OutputExport>,
}

impl FontSet {
    /// Every `fonts.xml` id the fonts export under, in the order they're first listed.
    pub fn font_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = Vec::new();

        for output in self
            .fonts
            .iter()
            .flat_map(|font| &font.project.export_outputs)
        {
            let id = output_id(output);

            if !ids.contains(&id) {
                ids.push(id);
            }
        }

        ids
    }

    /// The font a watch with `screen` loads under `id`, as it's built for that watch, with
    /// its place in the list.
    pub fn font_for_screen(&self, id: &str, screen: &ReferenceScreen) -> Option<(usize, Project)> {
        let (index, _) = self.loaded_font(id, screen)?;

        Some((index, self.project_for_screen(index, screen)))
    }

    /// The font at `index` as it's built for a watch with `screen`, which is at its design
    /// size when it isn't built for that screen.
    pub fn project_for_screen(&self, index: usize, screen: &ReferenceScreen) -> Project {
        let project = &self.fonts[index].project;

        match self.screen_use(index, screen) {
            ScreenUse::BuiltFor => scale_for_screen(project, screen),
            ScreenUse::Fallback | ScreenUse::Unused { .. } => project.clone(),
        }
    }

    /// Whether a watch with `screen` loads the font at `index`, under any of its ids.
    pub fn screen_use(&self, index: usize, screen: &ReferenceScreen) -> ScreenUse {
        let loaded: Vec<(usize, ScreenUse)> = self.fonts[index]
            .project
            .export_outputs
            .iter()
            .filter_map(|output| self.loaded_font(&output_id(output), screen))
            .collect();

        loaded
            .iter()
            .find(|(loaded, _)| *loaded == index)
            .map_or_else(
                || ScreenUse::Unused {
                    instead: loaded.first().map(|(instead, _)| *instead),
                },
                |(_, screen_use)| *screen_use,
            )
    }

    /// The place of the font a watch with `screen` loads under `id`, and how it's used there.
    ///
    /// A font written to the screen's own folder wins, as Connect IQ looks there first. Any
    /// other watch gets the fallback at its design size, unscaled.
    fn loaded_font(&self, id: &str, screen: &ReferenceScreen) -> Option<(usize, ScreenUse)> {
        let mut fallback = None;

        for (index, set_font) in self.fonts.iter().enumerate() {
            let project = &set_font.project;
            let exports_id = project
                .export_outputs
                .iter()
                .any(|output| output_id(output) == id);

            if !exports_id {
                continue;
            }

            let design = project
                .font()
                .and_then(|font| font.reference_screen.as_ref());
            let is_design = design.is_some_and(|design| same_folder(design, screen));
            let is_scaled_to = design.is_some()
                && project
                    .export_screens
                    .iter()
                    .any(|other| same_folder(other, screen));

            if is_scaled_to || (project.design_size_in_screen_folder && is_design) {
                return Some((index, ScreenUse::BuiltFor));
            }

            // Without a design screen it's built once at its own size, which every watch
            // without a folder of its own loads.
            if design.is_none() || !project.design_size_in_screen_folder {
                let screen_use = if is_design {
                    ScreenUse::BuiltFor
                } else {
                    ScreenUse::Fallback
                };
                fallback.get_or_insert((index, screen_use));
            }
        }

        fallback
    }

    /// Builds every font and writes it to its outputs, for its design screen and every other.
    pub fn export(&self) -> Result<Vec<SetFontExport>, FontSetError> {
        self.export_with(ExportMode::Write)
    }

    /// Builds every font like [`Self::export`], or in a check only finds what would change.
    pub fn export_with(&self, mode: ExportMode) -> Result<Vec<SetFontExport>, FontSetError> {
        if !self.problems.is_empty() {
            return Err(invalid(self.problems.join("\n")));
        }

        self.fonts
            .iter()
            .map(|set_font| {
                let project = &set_font.project;
                let failed = |error: &dyn std::fmt::Display| {
                    invalid(format!("fonts.{}: {error}", set_font.name))
                };
                let mut warnings: Vec<String> = project
                    .font()
                    .into_iter()
                    .flat_map(|font| &font.fonts)
                    .filter(|font| font.is_missing())
                    .map(|font| format!("{} is missing", font.name()))
                    .collect();
                let font = BitmapFontBuilder::new(project)
                    .build()
                    .map_err(|error| failed(&error))?;
                warnings.extend(font.warnings.iter().cloned());
                let outputs = export_all(&font, project, &project.export_outputs, mode)
                    .map_err(|error| failed(&error))?;

                Ok(SetFontExport {
                    name: set_font.name.clone(),
                    warnings,
                    outputs,
                })
            })
            .collect()
    }
}

/// A font's table with its defaults and every font it extends laid under it.
fn resolve(
    file: &SetFile,
    name: &str,
    chain: &mut Vec<String>,
) -> Result<toml::Table, FontSetError> {
    if chain.iter().any(|seen| seen == name) {
        chain.push(name.to_owned());

        return Err(invalid(format!(
            "fonts extend each other in a loop: {}",
            chain.join(" → ")
        )));
    }

    let own = file
        .fonts
        .get(name)
        .and_then(toml::Value::as_table)
        .ok_or_else(|| match chain.last() {
            Some(child) => invalid(format!("fonts.{child} extends {name}, which isn't a font")),
            None => invalid(format!("fonts.{name} needs to be a table")),
        })?;
    chain.push(name.to_owned());

    let mut settings = inherited(file, name, own, chain)?;
    lay_over(&mut settings, own);
    chain.pop();

    Ok(settings)
}

/// What a font takes before its own table: its base's settings, or else the defaults.
fn inherited(
    file: &SetFile,
    name: &str,
    own: &toml::Table,
    chain: &mut Vec<String>,
) -> Result<toml::Table, FontSetError> {
    match own.get("extends") {
        Some(toml::Value::String(base)) => {
            let mut settings = resolve(file, base, chain)?;
            settings.retain(|key, _| !NOT_INHERITED.contains(&key));

            Ok(settings)
        }
        Some(_) => Err(invalid(format!(
            "fonts.{name}.extends needs to be a font's name"
        ))),
        None => Ok(file.defaults.clone()),
    }
}

/// Lays `overlay` over `base`, merging tables key by key and replacing everything else.
fn lay_over(base: &mut toml::Table, overlay: &toml::Table) {
    for (key, value) in overlay {
        match (base.get_mut(key), value) {
            (Some(toml::Value::Table(below)), toml::Value::Table(above)) => lay_over(below, above),
            _ => {
                base.insert(key.clone(), value.clone());
            }
        }
    }
}

/// Screen presets and the devices their screens can be named by.
struct Screens<'a> {
    presets: &'a BTreeMap<String, ScreenPreset>,
    catalog: &'a DeviceCatalog,
}

/// The screens one font is built for.
struct ChosenScreens {
    design: ReferenceScreen,
    others: Vec<ReferenceScreen>,
    own_folder: bool,
}

impl Screens<'_> {
    fn choose(&self, font: &str, choice: &ScreensChoice) -> Result<ChosenScreens, FontSetError> {
        let (preset_name, design, fallback) = match choice {
            ScreensChoice::Preset(name) => (name, None, None),
            ScreensChoice::Changed {
                preset,
                design,
                fallback,
            } => (preset, design.as_ref(), *fallback),
        };
        let preset = self
            .preset(preset_name)
            .map_err(|error| invalid(format!("fonts.{font}: {error}")))?;
        let design_name = design
            .or(preset.design.as_ref())
            .ok_or_else(|| invalid(format!("screens.{preset_name} needs a design screen")))?;
        let design = self.screen(design_name)?;
        let mut others: Vec<ReferenceScreen> = Vec::new();

        for screen in self.covered(preset_name, &mut Vec::new())? {
            let known = others
                .iter()
                .chain([&design])
                .any(|other| same_folder(other, &screen));

            if !known {
                others.push(screen);
            }
        }

        Ok(ChosenScreens {
            design,
            others,
            own_folder: !fallback.unwrap_or(preset.fallback),
        })
    }

    fn preset(&self, name: &str) -> Result<&ScreenPreset, FontSetError> {
        self.presets
            .get(name)
            .ok_or_else(|| invalid(format!("there is no screens.{name}")))
    }

    /// Every screen a preset scales to, its design among them, following what it includes.
    fn covered(
        &self,
        name: &str,
        chain: &mut Vec<String>,
    ) -> Result<Vec<ReferenceScreen>, FontSetError> {
        if chain.iter().any(|seen| seen == name) {
            return Err(invalid(format!("screens.{name} includes itself")));
        }

        chain.push(name.to_owned());
        let preset = self.preset(name)?;
        let mut screens = Vec::new();

        if let Some(design) = &preset.design {
            screens.push(self.screen(design)?);
        }

        for size in &preset.sizes {
            screens.push(self.screen(size)?);
        }

        for included in &preset.include {
            screens.extend(self.covered(included, chain)?);
        }

        chain.pop();

        Ok(screens)
    }

    /// A screen named like `round-454x454`, or by an SDK device id like `fr965`.
    fn screen(&self, name: &str) -> Result<ReferenceScreen, FontSetError> {
        if let Some(screen) = ReferenceScreen::parse_qualified(name) {
            return Ok(screen);
        }

        self.catalog
            .find(name)
            .map(|device| device.reference_screen())
            .ok_or_else(|| {
                invalid(format!(
                    "{name} is neither a screen like round-454x454 nor a device in the Connect IQ SDK"
                ))
            })
    }
}

/// The id an output is declared under, its file name in PascalCase unless it names one.
pub fn output_id(output: &ExportOutput) -> String {
    if !output.font_id.is_empty() {
        return output.font_id.clone();
    }

    Path::new(&output.path)
        .file_name()
        .map(|name| resource_id(&name.to_string_lossy()))
        .unwrap_or_default()
}

fn same_folder(left: &ReferenceScreen, right: &ReferenceScreen) -> bool {
    resource_folder(left) == resource_folder(right)
}

impl FontSettings {
    fn into_project(
        self,
        name: &str,
        folder: &Path,
        output: &str,
        screens: &Screens,
        loader: &mut FontLoader,
        images: &mut ImageFiles,
    ) -> Result<Project, FontSetError> {
        let field = |key: &str| format!("fonts.{name}.{key}");
        let size = self
            .size
            .ok_or_else(|| invalid(format!("{} is missing", field("size"))))?;
        // Without screens a font is built once, at its size, like a BMFont or Playdate font.
        let chosen = match &self.screens {
            Some(choice) => Some(screens.choose(name, choice)?),
            None => None,
        };
        let fonts: Vec<FontResource> = self
            .sources
            .iter()
            .map(|source| source.load(folder, loader))
            .collect();
        // A missing main font only warns, so the line height is left to the font that stands in.
        let main_font_found = fonts.first().is_some_and(|font| !font.is_missing());
        let measured = if main_font_found {
            fonts.clone()
        } else {
            Vec::new()
        };
        let mut project = new_project(name, measured, size, &self.text)
            .map_err(|error| invalid(format!("{}: {error}", field("sources"))))?;
        project.font_mut().fonts = fonts;
        let font = project.font_mut();

        if let Some(line_height) = self.line_height {
            font.line_height = line_height;
        }

        font.sharp = self.sharpness;
        font.variation_settings = self.variations.clone();
        font.reference_screen = chosen.as_ref().map(|chosen| chosen.design.clone());
        let style = project.style.get_or_insert_default();

        if let Some(color) = &self.color {
            style.fill.get_or_insert_default().color = color.clone();
        }

        if matches!(self.gradient, Some(GradientChoice::On(_)))
            && matches!(self.pattern, Some(PatternChoice::On(_)))
        {
            return Err(invalid(format!(
                "{} and {} are both set, expected one",
                field("gradient"),
                field("pattern")
            )));
        }

        match &self.pattern {
            Some(PatternChoice::On(pattern)) => {
                let texture = pattern.to_texture(&field("pattern"), folder, images)?;
                let fill = style.fill.get_or_insert_default();
                fill.r#type = PATTERN_FILL;
                fill.pattern_texture = Some(texture);
            }
            Some(PatternChoice::Off(true)) => {
                return Err(invalid(format!(
                    "{} needs an image, like {{ image = \"wood.png\" }}",
                    field("pattern")
                )));
            }
            Some(PatternChoice::Off(false)) | None => {}
        }

        match &self.gradient {
            Some(GradientChoice::On(gradient)) => {
                let fill = style.fill.get_or_insert_default();
                fill.r#type = GRADIENT_FILL;
                fill.gradient = Some(gradient.to_gradient(&field("gradient"))?);
            }
            Some(GradientChoice::Off(true)) => {
                return Err(invalid(format!(
                    "{} needs stops, like {{ stops = [{{ at = 0, color = \"#ffffff\" }}] }}",
                    field("gradient")
                )));
            }
            Some(GradientChoice::Off(false)) | None => {}
        }

        match &self.stroke {
            Some(StrokeChoice::On(stroke)) => {
                style.use_stroke = true;
                style.stroke = Some(stroke.to_fill(&field("stroke"), folder, images)?);
            }
            Some(StrokeChoice::Off(true)) => {
                return Err(invalid(format!(
                    "{} needs a width, like {{ width = 2 }}",
                    field("stroke")
                )));
            }
            Some(StrokeChoice::Off(false)) | None => {}
        }

        ShadowChoice::apply(
            self.shadow.as_ref(),
            &field("shadow"),
            &mut style.use_shadow,
            &mut style.shadow,
        )?;
        ShadowChoice::apply(
            self.inner_shadow.as_ref(),
            &field("inner_shadow"),
            &mut style.use_inner_shadow,
            &mut style.inner_shadow,
        )?;

        let layout = project.layout.get_or_insert_default();

        if let Some(spacing) = self.spacing {
            layout.spacing = spacing;
        }

        layout.padding = self.padding;

        match &self.page_size {
            Some(PageSizeChoice::On(page)) => {
                if page.width < 1 || page.height < 1 {
                    return Err(invalid(format!(
                        "{} needs a width and height of at least 1",
                        field("page_size")
                    )));
                }

                layout.auto = false;
                layout.width = page.width;
                layout.height = page.height;
                layout.fixed_size = page.fixed;
            }
            Some(PageSizeChoice::Off(true)) => {
                return Err(invalid(format!(
                    "{} needs a size, like {{ width = 256, height = 256 }}",
                    field("page_size")
                )));
            }
            Some(PageSizeChoice::Off(false)) | None => {}
        }

        if self.grid_columns < 0 {
            return Err(invalid(format!(
                "{} is {}, expected 0 to pack glyphs or a number of columns",
                field("grid_columns"),
                self.grid_columns
            )));
        }

        if self.pages < 1 {
            return Err(invalid(format!(
                "{} is {}, expected at least 1",
                field("pages"),
                self.pages
            )));
        }

        layout.page = self.pages;

        if !(0..=crate::bmfont::MAX_FRACTION_BITS).contains(&self.advance_fraction_bits) {
            return Err(invalid(format!(
                "{} is {}, expected 0 to {}",
                field("advance_fraction_bits"),
                self.advance_fraction_bits,
                crate::bmfont::MAX_FRACTION_BITS
            )));
        }

        project.extensions.get_or_insert_default().x_fractional = self.advance_fraction_bits;
        layout.ordered_grid = self.grid_columns > 0;
        layout.columns = self.grid_columns;
        layout.no_trim = !self.trim;

        project.global_adjust_metric = Some(Metric {
            x_advance: self.x_advance,
            x_offset: self.x_offset,
            y_offset: self.y_offset,
        });

        for (group_name, group) in &self.glyphs {
            let group_field = field(&format!("glyphs.{group_name}"));
            let group: GlyphGroup = group
                .clone()
                .try_into()
                .map_err(|error| invalid(format!("{group_field}: {error}")))?;
            let image = match &group.image {
                Some(GlyphImageChoice::File(image)) => Some(Some(images.read(
                    folder,
                    image,
                    &format!("{group_field}.image"),
                )?)),
                Some(GlyphImageChoice::Off(false)) => Some(None),
                Some(GlyphImageChoice::Off(true)) => {
                    return Err(invalid(format!(
                        "{group_field}.image is true, expected a PNG file name or false"
                    )));
                }
                None => None,
            };
            group
                .apply(group_name, &mut project, &self.sources, image.as_ref())
                .map_err(|error| {
                    invalid(format!(
                        "{}: {error}",
                        field(&format!("glyphs.{group_name}"))
                    ))
                })?;
        }

        if let Some(chosen) = chosen {
            project.export_screens = chosen.others;
            project.design_size_in_screen_folder = chosen.own_folder;
        }

        project.export_outputs = self.outputs(name, &folder.join(output));

        Ok(project)
    }

    /// The outputs listed, or one named after the font.
    fn outputs(&self, name: &str, output_folder: &Path) -> Vec<ExportOutput> {
        let output = |file: &str, id: &str| ExportOutput {
            path: output_folder.join(file).to_string_lossy().into_owned(),
            font_id: id.to_owned(),
        };

        match &self.outputs {
            None => vec![output(name, "")],
            Some(outputs) => outputs
                .iter()
                .map(|choice| match choice {
                    OutputChoice::File(file) => output(file, ""),
                    OutputChoice::WithId { file, id } => output(file, id),
                })
                .collect(),
        }
    }
}

impl StrokeSettings {
    fn to_fill(
        &self,
        field: &str,
        folder: &Path,
        images: &mut ImageFiles,
    ) -> Result<Fill, FontSetError> {
        let placement = self.placement.as_deref().unwrap_or("outside");
        let stroke_type = STROKE_PLACEMENTS
            .iter()
            .position(|known| *known == placement)
            .ok_or_else(|| {
                invalid(format!(
                    "{field}.placement is {placement}, expected one of {}",
                    STROKE_PLACEMENTS.join(", ")
                ))
            })?;

        let join = self.join.as_deref().unwrap_or("round");

        if !STROKE_JOINS.contains(&join) {
            return Err(invalid(format!(
                "{field}.join is {join}, expected one of {}",
                STROKE_JOINS.join(", ")
            )));
        }

        if self.gradient.is_some() && self.pattern.is_some() {
            return Err(invalid(format!(
                "{field}.gradient and {field}.pattern are both set, expected one"
            )));
        }

        let gradient = self
            .gradient
            .as_ref()
            .map(|gradient| gradient.to_gradient(&format!("{field}.gradient")))
            .transpose()?;
        let pattern_texture = self
            .pattern
            .as_ref()
            .map(|pattern| pattern.to_texture(&format!("{field}.pattern"), folder, images))
            .transpose()?;
        let fill_type = if gradient.is_some() {
            GRADIENT_FILL
        } else if pattern_texture.is_some() {
            PATTERN_FILL
        } else {
            SOLID_FILL
        };

        Ok(Fill {
            r#type: fill_type,
            color: self.color.clone().unwrap_or_else(|| "#ffffff".to_owned()),
            gradient,
            pattern_texture,
            width: self.width,
            line_cap: "round".to_owned(),
            line_join: join.to_owned(),
            stroke_type: stroke_type as i32,
        })
    }
}

impl PatternSettings {
    fn to_texture(
        &self,
        field: &str,
        folder: &Path,
        images: &mut ImageFiles,
    ) -> Result<PatternTexture, FontSetError> {
        let repeat = self.repeat.as_deref().unwrap_or("repeat");

        if !PATTERN_REPEATS.contains(&repeat) {
            return Err(invalid(format!(
                "{field}.repeat is {repeat}, expected one of {}",
                PATTERN_REPEATS.join(", ")
            )));
        }

        if self.scale <= 0.0 {
            return Err(invalid(format!(
                "{field}.scale is {}, expected more than 0",
                self.scale
            )));
        }

        Ok(PatternTexture {
            buffer: images.read(folder, &self.image, &format!("{field}.image"))?,
            scale: self.scale,
            repetition: repeat.to_owned(),
        })
    }

    /// The settings that give a fill's pattern, when it has one from a file that was read.
    fn table(fill: &Fill, images: &ImageFiles) -> Option<toml::Value> {
        let texture = fill
            .pattern_texture
            .as_ref()
            .filter(|_| fill.r#type == PATTERN_FILL)?;
        let mut settings = toml::Table::new();
        settings.insert(
            "image".to_owned(),
            toml::Value::String(images.name_of(&texture.buffer)?.to_owned()),
        );
        settings.insert(
            "scale".to_owned(),
            toml::Value::Float(rounded_share(texture.scale as f32)),
        );
        settings.insert(
            "repeat".to_owned(),
            toml::Value::String(texture.repetition.clone()),
        );

        Some(toml::Value::Table(settings))
    }
}

impl GradientSettings {
    fn to_gradient(&self, field: &str) -> Result<Gradient, FontSetError> {
        let kind = self.kind.as_deref().unwrap_or("linear");
        let gradient_type = match kind {
            "linear" => LINEAR_GRADIENT,
            "radial" => RADIAL_GRADIENT,
            _ => {
                return Err(invalid(format!(
                    "{field}.type is {kind}, expected linear or radial"
                )));
            }
        };

        if self.stops.is_empty() {
            return Err(invalid(format!("{field}.stops is empty, expected colours")));
        }

        if let Some(stop) = self
            .stops
            .iter()
            .find(|stop| !(0.0..=1.0).contains(&stop.at))
        {
            return Err(invalid(format!(
                "{field}.stops has at = {}, expected 0 to 1",
                stop.at
            )));
        }

        Ok(Gradient {
            r#type: gradient_type,
            angle: self.angle,
            palette: (0..)
                .zip(&self.stops)
                .map(|(id, stop)| GradientColor {
                    id,
                    offset: stop.at,
                    color: stop.color.clone(),
                })
                .collect(),
        })
    }

    /// The settings that give a fill's gradient, when it has one.
    fn table(fill: &Fill) -> Option<toml::Value> {
        let gradient = fill
            .gradient
            .as_ref()
            .filter(|_| fill.r#type == GRADIENT_FILL)?;
        let mut settings = toml::Table::new();
        let linear = gradient.r#type == LINEAR_GRADIENT;
        let kind = if linear { "linear" } else { "radial" };
        settings.insert("type".to_owned(), toml::Value::String(kind.to_owned()));

        if linear {
            settings.insert(
                "angle".to_owned(),
                toml::Value::Float(rounded_share(gradient.angle)),
            );
        }

        let stops = gradient
            .palette
            .iter()
            .map(|stop| {
                let mut entry = toml::Table::new();
                entry.insert(
                    "at".to_owned(),
                    toml::Value::Float(rounded_share(stop.offset)),
                );
                entry.insert("color".to_owned(), toml::Value::String(stop.color.clone()));

                toml::Value::Table(entry)
            })
            .collect();
        settings.insert("stops".to_owned(), toml::Value::Array(stops));

        Some(toml::Value::Table(settings))
    }
}

impl ShadowChoice {
    /// Turns a shadow on in the project with these settings, leaving it as it is without them.
    fn apply(
        choice: Option<&Self>,
        field: &str,
        enabled: &mut bool,
        shadow: &mut Option<Shadow>,
    ) -> Result<(), FontSetError> {
        match choice {
            Some(Self::On(settings)) => {
                if settings.blur < 0 {
                    return Err(invalid(format!(
                        "{field}.blur is {}, expected 0 or more",
                        settings.blur
                    )));
                }

                *enabled = true;
                *shadow = Some(Shadow {
                    color: settings
                        .color
                        .clone()
                        .unwrap_or_else(|| "#000000".to_owned()),
                    blur: settings.blur,
                    offset_x: settings.x_offset,
                    offset_y: settings.y_offset,
                });
            }
            Some(Self::Off(true)) => {
                return Err(invalid(format!(
                    "{field} needs settings, like {{ blur = 4, y_offset = 2 }}"
                )));
            }
            Some(Self::Off(false)) | None => {}
        }

        Ok(())
    }

    /// The settings that give the project's shadow, when it's on.
    fn table(enabled: bool, shadow: Option<&Shadow>) -> Option<toml::Value> {
        let shadow = shadow.filter(|_| enabled)?;
        let mut settings = toml::Table::new();
        settings.insert(
            "color".to_owned(),
            toml::Value::String(shadow.color.clone()),
        );
        settings.insert("blur".to_owned(), toml::Value::Integer(shadow.blur.into()));
        settings.insert(
            "x_offset".to_owned(),
            toml::Value::Integer(shadow.offset_x.into()),
        );
        settings.insert(
            "y_offset".to_owned(),
            toml::Value::Integer(shadow.offset_y.into()),
        );

        Some(toml::Value::Table(settings))
    }
}

impl SourceChoice {
    /// The font, or one that is missing when it can't be found, so it can be reported.
    fn load(&self, folder: &Path, loader: &mut FontLoader) -> FontResource {
        let source = match self {
            Self::Installed(name) => FontSource {
                installed_name: name.clone(),
                ..Default::default()
            },
            Self::File(path) => FontSource {
                path: folder.join(path).to_string_lossy().into_owned(),
                ..Default::default()
            },
        };

        FontResource {
            font: loader.load(&source),
            source: Some(source),
        }
    }

    /// Whether a glyph group's `font` names this source.
    fn is_named(&self, name: &str) -> bool {
        match self {
            Self::Installed(installed) => installed == name,
            Self::File(path) => {
                path.file_stem().is_some_and(|stem| stem == name)
                    || path.file_name().is_some_and(|file| file == name)
            }
        }
    }
}

impl GlyphGroup {
    /// Gives the group's characters its settings, with `image` the PNG to draw them from, or
    /// `Some(None)` to draw them from the font again.
    fn apply(
        &self,
        name: &str,
        project: &mut Project,
        sources: &[SourceChoice],
        image: Option<&Option<Vec<u8>>>,
    ) -> Result<(), String> {
        let characters: Vec<char> = match &self.characters {
            Some(characters) => characters.chars().collect(),
            None if name.chars().count() == 1 => name.chars().collect(),
            None => return Err("needs characters, or a single character as its name".to_owned()),
        };
        let font_index = match &self.font {
            Some(name) => Some(
                sources
                    .iter()
                    .position(|source| source.is_named(name))
                    .ok_or_else(|| format!("{name} isn't one of the font's sources"))?,
            ),
            None => None,
        };
        let letters = match &self.letters {
            Some(letters) => Some(parse_letters(letters)?),
            None => None,
        };

        if let Some(letters) = &letters
            && letters.len() != characters.len()
        {
            return Err(format!(
                "{} letters for {} characters, each character needs one",
                letters.len(),
                characters.len()
            ));
        }

        let draws_from_another_font = font_index.is_some() || letters.is_some();
        let kerning = self
            .kerning
            .iter()
            .map(|(next, amount)| {
                character::parse(next)
                    .map(|next| (next.to_string(), *amount))
                    .ok_or_else(|| format!("kerning names {next}, which isn't one character"))
            })
            .collect::<Result<Vec<_>, _>>()?;

        for (position, &character) in characters.iter().enumerate() {
            if !project.text.contains(character) {
                project.text.push(character);
                project.fill_glyph_entries();
            }

            let glyph = project.glyph_mut(character);
            glyph.adjust_metric = Some(Metric {
                x_advance: self.x_advance,
                x_offset: self.x_offset,
                y_offset: self.y_offset,
            });

            for (next, amount) in &kerning {
                if *amount == 0 {
                    glyph.kerning.remove(next);
                } else {
                    glyph.kerning.insert(next.clone(), *amount);
                }
            }

            if self.source == Some(false) {
                glyph.source = None;
            } else if draws_from_another_font {
                let letter = letters
                    .as_ref()
                    .map_or(character, |letters| letters[position]);
                glyph.source = Some(GlyphSource {
                    font_index: font_index.unwrap_or(0) as i32,
                    letter: letter.to_string(),
                    scale: self.scale,
                    flip_horizontal: self.flip_horizontal,
                    flip_vertical: self.flip_vertical,
                    rotation: self.rotation,
                });
            }

            if let Some(image) = image {
                project.set_glyph_image(character, image.clone());
            }
        }

        Ok(())
    }
}

/// Reads each font once, as parsing again after every edit would read it from disk each time.
#[derive(Default)]
pub struct FontLoader {
    fonts: HashMap<(String, String), Bytes>,
    /// Images chosen in the studio, kept so a setting can still name one after reading the
    /// file again, before the setting is written.
    chosen_images: ImageFiles,
}

impl FontLoader {
    /// The font's data, empty when it can't be found.
    fn load(&mut self, source: &FontSource) -> Bytes {
        self.fonts
            .entry((source.path.clone(), source.installed_name.clone()))
            .or_insert_with(|| source.load(Path::new("")).unwrap_or_default().into())
            .clone()
    }
}

/// Characters as themselves, or code points like `U+F54B` separated by spaces.
fn parse_letters(letters: &str) -> Result<Vec<char>, String> {
    if !letters.contains("U+") && !letters.contains("u+") {
        return Ok(letters.chars().collect());
    }

    letters
        .split_whitespace()
        .map(|code| character::parse(code).ok_or_else(|| format!("{code} is not a character")))
        .collect()
}

/// Two fonts writing the same file, and font ids with no fallback in `output`.
///
/// Connect IQ uses the plain `resources` folder for any watch without a folder of its own, so
/// a file missing there would leave those watches without the font.
fn output_problems(fonts: &[SetFont], output_folder: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    let mut writers: BTreeMap<PathBuf, &str> = BTreeMap::new();
    let mut fallbacks: BTreeSet<PathBuf> = BTreeSet::new();
    let mut names: BTreeMap<String, &str> = BTreeMap::new();

    for font in fonts {
        let project = &font.project;
        let design = project
            .font()
            .and_then(|font| font.reference_screen.as_ref());

        for output in &project.export_outputs {
            let fnt = fnt_path(output);
            let design_path = match design {
                Some(screen) if project.design_size_in_screen_folder => {
                    path_for_screen(&fnt, screen)
                }
                _ => {
                    fallbacks.insert(fnt.clone());
                    fnt.clone()
                }
            };
            let others = project
                .export_screens
                .iter()
                .map(|screen| path_for_screen(&fnt, screen));

            for path in std::iter::once(design_path).chain(others) {
                if let Some(other) = writers.insert(path.clone(), &font.name)
                    && other != font.name
                {
                    problems.push(format!(
                        "fonts.{other} and fonts.{} both write {}",
                        font.name,
                        path.display()
                    ));
                }
            }

            names.entry(file_name(&fnt)).or_insert(&font.name);
        }
    }

    for (file, font) in names {
        if !fallbacks.contains(&output_folder.join(&file)) {
            problems.push(format!(
                "nothing writes {file} to the plain output folder, so watches without a folder \
                 of their own get no {} font. Give fonts.{font} the outputs of a font that has \
                 a fallback, or screens whose design size is the fallback.",
                resource_id(file.trim_end_matches(".fnt"))
            ));
        }
    }

    problems
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

impl ReferenceScreen {
    /// Reads a screen named like its Connect IQ resource folder, such as `semiround-215x180`.
    pub fn parse_qualified(name: &str) -> Option<Self> {
        const SHAPES: [ScreenShape; 4] = [
            ScreenShape::Round,
            ScreenShape::SemiRound,
            ScreenShape::SemiOctagon,
            ScreenShape::Rectangle,
        ];
        let (qualifier, size) = name.split_once('-')?;
        let shape = SHAPES
            .into_iter()
            .find(|shape| shape.resource_qualifier() == qualifier)?;
        let (width, height) = size.split_once('x').unwrap_or((size, size));
        let side = |value: &str| value.parse::<u32>().ok().filter(|value| *value > 0);

        Some(Self {
            device: name.to_owned(),
            shape: shape.sdk_name().to_owned(),
            ..Self::of_size(side(width)?, side(height)?)
        })
    }
}

/// A Glyphsmith project open for editing, kept as the file it was read from.
///
/// An edit writes only the keys it changed, into the font it was made in, so comments, the
/// order of everything and what each font extends stay as written.
pub struct FontSetDocument {
    document: toml_edit::DocumentMut,
    folder: PathBuf,
    catalog: DeviceCatalog,
    loader: FontLoader,
    set: FontSet,
}

/// A project file as it was at one moment, to go back to with [`FontSetDocument::restore`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontSetSnapshot {
    text: String,
    /// The folder the paths in the text start from.
    folder: PathBuf,
}

impl FontSetSnapshot {
    pub fn text(&self) -> &str {
        &self.text
    }
}

impl FontSetDocument {
    pub fn open(path: &Path, catalog: &DeviceCatalog) -> Result<Self, FontSetError> {
        let folder = path.parent().unwrap_or(Path::new("")).to_path_buf();

        Self::from_text(&fs::read_to_string(path)?, folder, catalog)
    }

    /// A project for a new face, with one font for a large round watch.
    pub fn untitled(catalog: &DeviceCatalog) -> Self {
        Self::from_text(UNTITLED, PathBuf::new(), catalog)
            .expect("the project new faces start from reads")
    }

    pub fn from_text(
        text: &str,
        folder: PathBuf,
        catalog: &DeviceCatalog,
    ) -> Result<Self, FontSetError> {
        let document = text
            .parse::<toml_edit::DocumentMut>()
            .map_err(|error| invalid(error.to_string()))?;
        let mut loader = FontLoader::default();
        let set = FontSet::parse_with(text, &folder, catalog, &mut loader)?;

        Ok(Self {
            document,
            folder,
            catalog: catalog.clone(),
            loader,
            set,
        })
    }

    pub fn set(&self) -> &FontSet {
        &self.set
    }

    pub fn text(&self) -> String {
        self.document.to_string()
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        fs::write(path, self.text())
    }

    pub fn snapshot(&self) -> FontSetSnapshot {
        self.snapshot_of(self.text())
    }

    /// The project as `text` has it, with paths starting from the folder the project is in.
    pub fn snapshot_of(&self, text: String) -> FontSetSnapshot {
        FontSetSnapshot {
            text,
            folder: self.folder.clone(),
        }
    }

    /// Goes back to `snapshot`, with its paths changed to start from the folder the project is
    /// in now, which saving may have moved since.
    pub fn restore(&mut self, snapshot: &FontSetSnapshot) -> Result<(), FontSetError> {
        let mut restored = snapshot
            .text
            .parse::<toml_edit::DocumentMut>()
            .map_err(|error| invalid(error.to_string()))?;

        if snapshot.folder != self.folder {
            move_paths(&mut restored, &snapshot.folder, &self.folder, false);
        }

        self.change(|document| {
            *document = restored;

            Ok(())
        })
    }

    /// Reads an image chosen for a font, like a pattern, so a setting written next can name
    /// it from the project file's folder.
    pub fn add_image(&mut self, path: &Path) -> Result<(), FontSetError> {
        // Both resolved, as a dialog may give a path through a link the folder doesn't take.
        let path = absolute(path);
        let name = crate::paths::relative_path(&path, &absolute(&self.folder))
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        self.set.images.read(&self.folder, &name, "the image")?;
        self.loader
            .chosen_images
            .read(&self.folder, &name, "the image")?;

        Ok(())
    }

    /// A setting as the file writes it, like `size` or `stroke`, taken from a font edited in
    /// the studio.
    pub fn setting_of(&self, project: &Project, key: &str) -> Result<toml::Value, FontSetError> {
        let settings = settings_table(project, &self.folder, &self.set.images);

        match settings.get(key) {
            Some(value) => Ok(value.clone()),
            // A setting turned off, like a stroke, isn't listed.
            None if unlisted_value(&[key]).is_some() => {
                Ok(unlisted_value(&[key]).unwrap_or(toml::Value::Boolean(false)))
            }
            None => Err(invalid(format!("a project has no {key} setting"))),
        }
    }

    /// Sets one of a font's settings in its own table, or takes it out of there when the font
    /// would have that value anyway.
    pub fn set_setting(
        &mut self,
        index: usize,
        key: &str,
        value: toml::Value,
    ) -> Result<(), FontSetError> {
        self.set_font_value(index, &[key], Some(value))
    }

    /// Takes a setting out of a font's own table, so it has the value it inherits again.
    pub fn reset_setting(&mut self, index: usize, key: &str) -> Result<(), FontSetError> {
        self.set_font_value(index, &[key], None)
    }

    /// Gives a character of a font the settings it has in `project`, writing them into the
    /// glyph group that draws it.
    ///
    /// A group of several characters changes for all of them, unless the change only makes
    /// sense for one, like the letter it's drawn as. That, or a character in no group, gets a
    /// group of its own named after it.
    pub fn set_glyph(
        &mut self,
        index: usize,
        character: char,
        project: &Project,
    ) -> Result<(), FontSetError> {
        self.transact(|document| document.write_glyph(index, character, project))
    }

    fn write_glyph(
        &mut self,
        index: usize,
        character: char,
        project: &Project,
    ) -> Result<(), FontSetError> {
        let fonts = project.font().map_or(&[][..], |font| font.fonts.as_slice());
        let source_names: Vec<String> = fonts.iter().map(source_name).collect();
        let image = project
            .glyph_image(character)
            .and_then(|image| self.set.images.name_of(&image.buffer));
        let state = project
            .glyph(character)
            .map(|glyph| glyph_state(glyph, image, &source_names))
            .unwrap_or_default();
        let font = &self.set.fonts[index];
        let group = font.glyph_group(character);
        let own_group = character.to_string();
        let (name, current) = match group {
            Some((name, current)) => (name.clone(), current.clone()),
            None => (own_group.clone(), toml::Table::new()),
        };
        let shared = group_characters(&name, &current).len() > 1;
        let letters_changed = state.get("letters") != current.get("letters");
        let (name, current) = if shared && letters_changed {
            (own_group, toml::Table::new())
        } else {
            (name, current)
        };
        let starts_group = !font
            .settings
            .get("glyphs")
            .and_then(toml::Value::as_table)
            .is_some_and(|glyphs| glyphs.contains_key(&name));
        let mut changes: Vec<(String, Option<toml::Value>)> = Vec::new();
        let keys: BTreeSet<&String> = state
            .keys()
            .chain(current.keys())
            .filter(|key| !["characters", "source"].contains(&key.as_str()))
            .filter(|key| !(shared && key.as_str() == "letters"))
            .collect();

        for key in keys {
            let value = state
                .get(key)
                .cloned()
                .or_else(|| unlisted_value(&["glyphs", "", key.as_str()]));
            changes.push((key.clone(), value));
        }

        // Without a source of its own, the group would still draw from one a base or an
        // earlier group gives it.
        let draws_from_another = state.contains_key("font");
        let drew_from_another = font
            .project
            .glyph(character)
            .is_some_and(|glyph| glyph.source.is_some());
        // `letters` alone draws from the main font, so it gives a source as much as `font`.
        let base_gives_source = ["font", "letters"]
            .iter()
            .any(|key| font.inherited(&["glyphs", &name, key]).is_some())
            || (starts_group && drew_from_another);
        let source_off = !draws_from_another && base_gives_source;
        changes.push((
            "source".to_owned(),
            source_off.then_some(toml::Value::Boolean(false)),
        ));

        for (key, value) in changes {
            self.set_value_unchecked(index, &["glyphs", &name, &key], value)?;
        }

        Ok(())
    }

    /// Writes `value` at `path` in a font's own table, like `["glyphs", "colon", "characters"]`,
    /// or removes it there when it's `None` or what the font inherits.
    pub fn set_font_value(
        &mut self,
        index: usize,
        path: &[&str],
        value: Option<toml::Value>,
    ) -> Result<(), FontSetError> {
        self.transact(|document| document.set_value_unchecked(index, path, value))
    }

    /// Like `set_value`, but leaves reading the file again to the caller.
    fn set_value_unchecked(
        &mut self,
        index: usize,
        path: &[&str],
        value: Option<toml::Value>,
    ) -> Result<(), FontSetError> {
        let font = &self.set.fonts[index];
        let name = font.name.clone();
        let inherited = font.inherited(path);
        let value = value.filter(|value| Some(value) != inherited.as_ref());
        let table = font_table_mut(&mut self.document, &name)?;

        match value {
            Some(value) => insert_at(table, path, &value),
            None => remove_at(table, path),
        }

        Ok(())
    }

    /// Replaces the face's preview texts.
    pub fn set_preview(&mut self, texts: &[PreviewText]) -> Result<(), FontSetError> {
        if texts == self.set.preview.as_slice() {
            return Ok(());
        }

        let mut array = toml_edit::ArrayOfTables::new();

        for text in texts {
            let mut table = toml_edit::Table::new();
            table.insert("font", toml_edit::value(&text.font));
            table.insert("text", toml_edit::value(&text.text));
            table.insert("x", toml_edit::value(rounded_share(text.x)));
            table.insert("y", toml_edit::value(rounded_share(text.y)));

            if let Some(color) = &text.color {
                table.insert("color", toml_edit::value(color));
            }

            if let Some(justify) = &text.justify {
                table.insert("justify", toml_edit::value(justify));
            }

            array.push(table);
        }

        self.change(|document| {
            if array.is_empty() {
                document.remove("preview");
            } else {
                document.insert("preview", toml_edit::Item::ArrayOfTables(array));
            }

            Ok(())
        })
    }

    /// Sets what every font is built for, leaving it out for Connect IQ, the default.
    pub fn set_target(&mut self, target: ExportTarget) -> Result<(), FontSetError> {
        self.change(|document| {
            if target == ExportTarget::ConnectIq {
                document.remove("target");
            } else {
                document.insert("target", toml_edit::value(target.name()));
            }

            Ok(())
        })
    }

    /// Names the watch the face is previewed on.
    pub fn set_preview_device(&mut self, device: &str) -> Result<(), FontSetError> {
        if self.set.preview_device.as_deref() == Some(device) {
            return Ok(());
        }

        self.change(|document| {
            document.insert("preview_device", toml_edit::value(device));

            Ok(())
        })
    }

    /// Replaces what the face preview shows behind its texts.
    pub fn set_background(&mut self, background: &Background) -> Result<(), FontSetError> {
        if *background == self.set.background {
            return Ok(());
        }

        let mut table = toml_edit::InlineTable::new();

        if let Some(color) = &background.color {
            table.insert("color", color.as_str().into());
        }

        if let Some(image) = &background.image {
            table.insert("image", portable_path(image, &self.folder).into());
        }

        self.change(|document| {
            if table.is_empty() {
                document.remove("background");
            } else {
                document.insert("background", toml_edit::value(table));
            }

            Ok(())
        })
    }

    /// Gives a font another name, returning the name it got in the file, like `date_small`
    /// for "Date small".
    ///
    /// Fonts extending it follow, and a font exporting under its own name keeps exporting
    /// under the old one, so the watch face finds it as before.
    pub fn rename_font(&mut self, name: &str, new_name: &str) -> Result<String, FontSetError> {
        let key = font_key(new_name);

        if key.is_empty() {
            return Err(invalid("a font's name needs letters or digits"));
        }

        if key == name {
            return Ok(key);
        }

        if self.has_font(&key) {
            return Err(invalid(format!("there is already a font called {key}")));
        }

        self.change(|document| {
            rebuild_fonts(document, |font_name, mut item| {
                if let Some(table) = item.as_table_like_mut() {
                    if table.get("extends").and_then(toml_edit::Item::as_str) == Some(name) {
                        table.insert("extends", toml_edit::value(&key));
                    }

                    if font_name == name && !table.contains_key("outputs") {
                        let outputs: toml_edit::Array = [name].into_iter().collect();
                        table.insert("outputs", toml_edit::value(outputs));
                    }
                }

                let font_name = if font_name == name {
                    key.clone()
                } else {
                    font_name
                };

                vec![(font_name, item)]
            })
        })?;

        Ok(key)
    }

    /// Adds a copy of a font after it, exporting under its own name, and returns that name.
    pub fn duplicate_font(&mut self, name: &str) -> Result<String, FontSetError> {
        let key = self.unused_key(&format!("{name}_copy"));

        self.change(|document| {
            rebuild_fonts(document, |font_name, item| {
                if font_name != name {
                    return vec![(font_name, item)];
                }

                let mut copy = item.clone();

                if let Some(table) = copy.as_table_like_mut() {
                    table.remove("outputs");
                }

                vec![(font_name, item), (key.clone(), copy)]
            })
        })?;

        Ok(key)
    }

    /// Adds a font after `name` that extends it, for the same screens, and returns its name.
    pub fn extend_font(&mut self, name: &str) -> Result<String, FontSetError> {
        let key = self.unused_key(&format!("{name}_variant"));

        self.change(|document| {
            rebuild_fonts(document, |font_name, item| {
                if font_name != name {
                    return vec![(font_name, item)];
                }

                let mut variant = toml_edit::Table::new();
                variant.insert("extends", toml_edit::value(name));

                vec![
                    (font_name, item),
                    (key.clone(), toml_edit::Item::Table(variant)),
                ]
            })
        })?;

        Ok(key)
    }

    /// Adds a font at the end with the sources and screens of `like`, and returns its name.
    pub fn new_font(&mut self, like: usize) -> Result<String, FontSetError> {
        let key = self.unused_key("font");
        let template = &self.set.fonts[like];
        let settings = settings_table(&template.project, &self.folder, &self.set.images);
        let screens = self
            .document
            .get("fonts")
            .and_then(|fonts| fonts.get(&template.name))
            .and_then(|font| font.get("screens"))
            .cloned();

        self.change(|document| {
            let fonts = fonts_table_mut(document)?;
            let mut font = toml_edit::Table::new();

            if let Some(screens) = screens {
                font.insert("screens", screens);
            }

            for key in ["sources", "size"] {
                if let Some(value) = settings.get(key) {
                    font.insert(key, toml_edit::Item::Value(edit_value(value)));
                }
            }

            font.insert("text", toml_edit::value("0123456789"));
            fonts.insert(&key, toml_edit::Item::Table(font));

            Ok(())
        })?;

        Ok(key)
    }

    /// Removes a font, unless another extends it or it's the last one.
    pub fn remove_font(&mut self, name: &str) -> Result<(), FontSetError> {
        if self.set.fonts.len() == 1 {
            return Err(invalid("a project needs at least one font"));
        }

        let file: SetFile = toml::from_str(&self.text())?;
        let extending: Vec<&String> = file
            .fonts
            .iter()
            .filter(|(_, font)| font.get("extends").and_then(toml::Value::as_str) == Some(name))
            .map(|(font_name, _)| font_name)
            .collect();

        if !extending.is_empty() {
            let names: Vec<&str> = extending.iter().map(|name| name.as_str()).collect();

            return Err(invalid(format!(
                "{} extends {name}, so it can't be removed",
                names.join(" and ")
            )));
        }

        self.change(|document| {
            fonts_table_mut(document)?.remove(name);

            Ok(())
        })
    }

    /// Gives the font at `to` the settings of the one at `from`, keeping its screens and
    /// outputs.
    pub fn copy_settings(&mut self, from: usize, to: usize) -> Result<(), FontSetError> {
        let wanted = self.set.fonts[from].settings.clone();
        let target = &self.set.fonts[to];
        let keys: BTreeSet<String> = wanted
            .keys()
            .chain(target.settings.keys())
            .filter(|key| !OWN_KEYS.contains(&key.as_str()))
            .cloned()
            .collect();

        self.transact(|document| {
            for key in keys {
                document.set_value_unchecked(to, &[&key], wanted.get(&key).cloned())?;
            }

            Ok(())
        })
    }

    /// Writes the file to `path`, with the paths in it changed to start from there.
    pub fn save_as(&mut self, path: &Path) -> Result<(), FontSetError> {
        self.save_to(path, false)
    }

    /// Saves at `path` like [`Self::save_as`], bringing along the files kept in the project's
    /// current folder, like font files an import wrote to a temporary one.
    pub fn save_as_with_files(&mut self, path: &Path) -> Result<(), FontSetError> {
        self.save_to(path, true)
    }

    fn save_to(&mut self, path: &Path, bring_files: bool) -> Result<(), FontSetError> {
        let folder = path.parent().unwrap_or(Path::new("")).to_path_buf();

        if bring_files && folder != self.folder {
            for relative in self.files_inside_folder() {
                let target = folder.join(&relative);

                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }

                fs::copy(self.folder.join(&relative), target)?;
            }
        }

        if folder != self.folder {
            // The moved paths are read from the new folder, where images must be found.
            let old_folder = std::mem::replace(&mut self.folder, folder.clone());
            let moved = self.change(|document| {
                move_paths(document, &old_folder, &folder, bring_files);

                Ok(())
            });

            if let Err(error) = moved {
                self.folder = old_folder;

                return Err(error);
            }
        }

        Ok(fs::write(path, self.text())?)
    }

    /// The files the project names inside its own folder, relative to it.
    fn files_inside_folder(&mut self) -> Vec<PathBuf> {
        let folder = self.folder.clone();

        file_paths_mut(&mut self.document)
            .into_iter()
            .filter_map(|path| path.as_str().map(str::to_owned))
            .filter(|relative| is_inside(relative) && folder.join(relative).is_file())
            .map(PathBuf::from)
            .collect()
    }

    fn has_font(&self, name: &str) -> bool {
        self.set.fonts.iter().any(|font| font.name == name)
    }

    /// `base`, or `base_2`, `base_3` and so on when that's taken.
    fn unused_key(&self, base: &str) -> String {
        (1..)
            .map(|number| {
                if number == 1 {
                    base.to_owned()
                } else {
                    format!("{base}_{number}")
                }
            })
            .find(|key| !self.has_font(key))
            .unwrap_or_default()
    }

    /// Makes a change to the file, keeping it only when every font still reads.
    fn change(
        &mut self,
        edit: impl FnOnce(&mut toml_edit::DocumentMut) -> Result<(), FontSetError>,
    ) -> Result<(), FontSetError> {
        let mut document = self.document.clone();
        edit(&mut document)?;
        let text = document.to_string();
        self.set = FontSet::parse_with(&text, &self.folder, &self.catalog, &mut self.loader)?;
        self.document = document;

        Ok(())
    }
}

/// Changes the paths in the file from starting in one folder to starting in another.
fn move_paths(document: &mut toml_edit::DocumentMut, from: &Path, to: &Path, files_moved: bool) {
    for path in file_paths_mut(document) {
        let relative = path.as_str().unwrap_or_default();

        // Files brought along keep their place beside the project.
        if files_moved && is_inside(relative) {
            continue;
        }

        let moved = crate::paths::normalize(&absolute(from).join(relative));
        *path = portable_path(&moved, &absolute(to)).into();
    }
}

/// Writes `value` at `path` in a font's table, making the tables on the way.
fn insert_at(table: &mut dyn toml_edit::TableLike, path: &[&str], value: &toml::Value) {
    let Some((last, parents)) = path.split_last() else {
        return;
    };
    let mut table = table;

    for key in parents {
        let item = table.entry(key).or_insert_with(|| {
            let mut child = toml_edit::Table::new();
            child.set_implicit(true);

            toml_edit::Item::Table(child)
        });

        match item.as_table_like_mut() {
            Some(child) => table = child,
            None => return,
        }
    }

    table.insert(last, toml_edit::Item::Value(edit_value(value)));
}

/// Removes the value at `path` in a font's table, and the tables it leaves empty.
fn remove_at(table: &mut dyn toml_edit::TableLike, path: &[&str]) {
    let Some((first, rest)) = path.split_first() else {
        return;
    };

    if rest.is_empty() {
        table.remove(first);

        return;
    }

    let Some(child) = table
        .get_mut(first)
        .and_then(toml_edit::Item::as_table_like_mut)
    else {
        return;
    };

    remove_at(child, rest);

    if child.is_empty() {
        table.remove(first);
    }
}

impl FontSetDocument {
    /// Makes edits through the document's own methods, keeping them only when every font
    /// still reads afterwards.
    fn transact(
        &mut self,
        edit: impl FnOnce(&mut Self) -> Result<(), FontSetError>,
    ) -> Result<(), FontSetError> {
        let before = self.document.clone();
        let result = edit(self).and_then(|()| {
            let text = self.text();
            self.set = FontSet::parse_with(&text, &self.folder, &self.catalog, &mut self.loader)?;

            Ok(())
        });

        if result.is_err() {
            self.document = before;
        }

        result
    }
}

fn fonts_table_mut(
    document: &mut toml_edit::DocumentMut,
) -> Result<&mut toml_edit::Table, FontSetError> {
    document
        .get_mut("fonts")
        .and_then(toml_edit::Item::as_table_mut)
        .ok_or_else(|| invalid("the fonts need to be written as [fonts.<name>] tables"))
}

fn font_table_mut<'a>(
    document: &'a mut toml_edit::DocumentMut,
    name: &str,
) -> Result<&'a mut dyn toml_edit::TableLike, FontSetError> {
    document
        .get_mut("fonts")
        .and_then(|fonts| fonts.get_mut(name))
        .and_then(toml_edit::Item::as_table_like_mut)
        .ok_or_else(|| invalid(format!("there is no fonts.{name} to change")))
}

/// Lists the fonts again in order, each turned into the fonts `change` returns for it.
fn rebuild_fonts(
    document: &mut toml_edit::DocumentMut,
    mut change: impl FnMut(String, toml_edit::Item) -> Vec<(String, toml_edit::Item)>,
) -> Result<(), FontSetError> {
    let fonts = fonts_table_mut(document)?;
    let entries: Vec<(String, toml_edit::Item)> = fonts
        .iter()
        .map(|(name, item)| (name.to_owned(), item.clone()))
        .collect();
    fonts.clear();

    for (name, item) in entries {
        for (name, item) in change(name, item) {
            fonts.insert(&name, item);
        }
    }

    // Tables are written in the order of their positions, which now follow the new order.
    let mut position = 0;

    for (_, item) in document.iter_mut() {
        renumber_tables(item, &mut position);
    }

    Ok(())
}

fn renumber_tables(item: &mut toml_edit::Item, position: &mut isize) {
    let mut number = |table: &mut toml_edit::Table| {
        *position += 1;
        table.set_position(Some(*position));
    };

    match item {
        toml_edit::Item::Table(table) => {
            number(table);

            for (_, child) in table.iter_mut() {
                renumber_tables(child, position);
            }
        }
        toml_edit::Item::ArrayOfTables(tables) => {
            for table in tables.iter_mut() {
                number(table);
            }
        }
        _ => {}
    }
}

/// A font's key as people read it, like "Date small" for `date_small`.
pub fn font_title(key: &str) -> String {
    let words = key.replace('_', " ");
    let mut characters = words.chars();

    characters
        .next()
        .map(|first| first.to_uppercase().chain(characters).collect())
        .unwrap_or_default()
}

/// A name as a key in the file: lower case words joined by underscores, like `date_small`.
pub fn font_key(name: &str) -> String {
    name.split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join("_")
}

/// `path` as written in a file in `folder`: relative to it where it can be, with `/` between
/// folders on every system.
fn portable_path(path: &Path, folder: &Path) -> String {
    let shared = path
        .components()
        .zip(folder.components())
        .take_while(|(left, right)| left == right)
        .count();
    // Sharing only the root, the way back up is longer than the path itself.
    let relative = if path.is_absolute() && shared <= 1 {
        None
    } else {
        crate::paths::relative_path(path, folder)
    };

    relative
        .unwrap_or_else(|| path.to_path_buf())
        .to_string_lossy()
        .replace('\\', "/")
}

/// The path with links followed where it exists, so stepping up with `..` lands where it
/// looks like it does.
/// Whether a path the file holds stays inside the project's folder.
fn is_inside(relative: &str) -> bool {
    let path = Path::new(relative);

    !path.is_absolute()
        && path.components().all(|component| {
            matches!(
                component,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
}

fn absolute(path: &Path) -> PathBuf {
    fs::canonicalize(path)
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf())
}

/// Every path the file holds relative to itself: the output, font files and background image.
fn file_paths_mut(document: &mut toml_edit::DocumentMut) -> Vec<&mut toml_edit::Value> {
    let mut paths = Vec::new();
    let (output, rest): (Vec<_>, Vec<_>) = document
        .iter_mut()
        .partition(|(key, _)| key.get() == "output");

    for (_, item) in output {
        if let Some(value) = item.as_value_mut() {
            paths.push(value);
        }
    }

    for (key, item) in rest {
        match key.get() {
            "background" => {
                if let Some(image) = item
                    .as_table_like_mut()
                    .and_then(|background| background.get_mut("image"))
                    .and_then(toml_edit::Item::as_value_mut)
                {
                    paths.push(image);
                }
            }
            "defaults" => paths.extend(font_files_mut(item)),
            "fonts" => {
                if let Some(fonts) = item.as_table_like_mut() {
                    for (_, font) in fonts.iter_mut() {
                        paths.extend(font_files_mut(font));
                    }
                }
            }
            _ => {}
        }
    }

    paths
}

/// The files a font's table names: the `file` of each source, and pattern images.
fn font_files_mut(item: &mut toml_edit::Item) -> Vec<&mut toml_edit::Value> {
    let Some(table) = item.as_table_like_mut() else {
        return Vec::new();
    };
    let mut paths = Vec::new();

    for (key, value) in table.iter_mut() {
        match key.get() {
            "sources" => paths.extend(
                value
                    .as_array_mut()
                    .into_iter()
                    .flat_map(|sources| sources.iter_mut())
                    .filter_map(|source| source.as_inline_table_mut())
                    .filter_map(|source| source.get_mut("file")),
            ),
            "pattern" => paths.extend(pattern_image_mut(value)),
            "glyphs" => paths.extend(
                value
                    .as_table_like_mut()
                    .into_iter()
                    .flat_map(|groups| groups.iter_mut())
                    .filter_map(|(_, group)| group.as_table_like_mut()?.get_mut("image"))
                    .filter_map(toml_edit::Item::as_value_mut)
                    .filter(|image| image.is_str()),
            ),
            "stroke" => paths.extend(
                value
                    .as_table_like_mut()
                    .and_then(|stroke| stroke.get_mut("pattern"))
                    .and_then(pattern_image_mut),
            ),
            _ => {}
        }
    }

    paths
}

fn pattern_image_mut(item: &mut toml_edit::Item) -> Option<&mut toml_edit::Value> {
    item.as_table_like_mut()?.get_mut("image")?.as_value_mut()
}

/// What a new project starts as.
const UNTITLED: &str = r#"output = "resources/fonts"

[screens.watch]
design = "round-454x454"

[fonts.time]
screens = "watch"
text = "0123456789:"
size = 96

[[preview]]
font = "Time"
text = "10:42"
x = 0.5
y = 0.5
"#;

/// A share of the screen to a tenth of a percent, finer than any screen's pixels.
fn rounded_share(share: f32) -> f64 {
    (f64::from(share) * 1000.0).round() / 1000.0
}

fn edit_value(value: &toml::Value) -> toml_edit::Value {
    match value {
        toml::Value::String(text) => text.as_str().into(),
        toml::Value::Integer(number) => (*number).into(),
        toml::Value::Float(number) => (*number).into(),
        toml::Value::Boolean(flag) => (*flag).into(),
        toml::Value::Datetime(datetime) => datetime.to_string().into(),
        toml::Value::Array(items) => items
            .iter()
            .map(edit_value)
            .collect::<toml_edit::Array>()
            .into(),
        toml::Value::Table(table) => table
            .iter()
            .map(|(key, value)| (key.clone(), edit_value(value)))
            .collect::<toml_edit::InlineTable>()
            .into(),
    }
}

/// A font's settings in the file's own words, to compare before and after an edit.
fn settings_table(project: &Project, folder: &Path, images: &ImageFiles) -> toml::Table {
    let mut table = toml::Table::new();
    let fonts = project.font().map_or(&[][..], |font| font.fonts.as_slice());
    let source_names: Vec<String> = fonts.iter().map(source_name).collect();
    let integer = |value: i32| toml::Value::Integer(value.into());

    table.insert(
        "sources".to_owned(),
        toml::Value::Array(
            fonts
                .iter()
                .map(|font| source_value(font, folder))
                .collect(),
        ),
    );
    table.insert("text".to_owned(), toml::Value::String(project.text.clone()));

    if let Some(font) = project.font() {
        table.insert("size".to_owned(), integer(font.size));
        table.insert("line_height".to_owned(), float(font.line_height));
        table.insert("sharpness".to_owned(), integer(font.sharp));
        table.insert(
            "variations".to_owned(),
            toml::Value::Table(
                font.variation_settings
                    .iter()
                    .map(|(tag, value)| (tag.clone(), float(*value)))
                    .collect(),
            ),
        );
    }

    if let Some(style) = &project.style {
        if let Some(fill) = &style.fill {
            table.insert("color".to_owned(), toml::Value::String(fill.color.clone()));

            if let Some(gradient) = GradientSettings::table(fill) {
                table.insert("gradient".to_owned(), gradient);
            }

            if let Some(pattern) = PatternSettings::table(fill, images) {
                table.insert("pattern".to_owned(), pattern);
            }
        }

        if style.use_stroke
            && let Some(stroke) = &style.stroke
        {
            let placement = STROKE_PLACEMENTS
                .get(stroke.stroke_type as usize)
                .copied()
                .unwrap_or("outside");
            let mut settings = toml::Table::new();
            settings.insert(
                "color".to_owned(),
                toml::Value::String(stroke.color.clone()),
            );
            settings.insert("width".to_owned(), integer(stroke.width));

            if let Some(gradient) = GradientSettings::table(stroke) {
                settings.insert("gradient".to_owned(), gradient);
            }

            if let Some(pattern) = PatternSettings::table(stroke, images) {
                settings.insert("pattern".to_owned(), pattern);
            }

            settings.insert(
                "placement".to_owned(),
                toml::Value::String(placement.to_owned()),
            );

            if STROKE_JOINS[1..].contains(&stroke.line_join.as_str()) {
                settings.insert(
                    "join".to_owned(),
                    toml::Value::String(stroke.line_join.clone()),
                );
            }
            table.insert("stroke".to_owned(), toml::Value::Table(settings));
        }

        let shadows = [
            ("shadow", style.use_shadow, style.shadow.as_ref()),
            (
                "inner_shadow",
                style.use_inner_shadow,
                style.inner_shadow.as_ref(),
            ),
        ];

        for (key, enabled, shadow) in shadows {
            if let Some(settings) = ShadowChoice::table(enabled, shadow) {
                table.insert(key.to_owned(), settings);
            }
        }
    }

    if let Some(layout) = &project.layout {
        table.insert("spacing".to_owned(), integer(layout.spacing));
        table.insert("padding".to_owned(), integer(layout.padding));

        let columns = if layout.ordered_grid {
            layout.columns.max(1)
        } else {
            0
        };
        table.insert("grid_columns".to_owned(), integer(columns));
        table.insert("pages".to_owned(), integer(layout.page.max(1)));
        table.insert("trim".to_owned(), toml::Value::Boolean(!layout.no_trim));

        if !layout.auto {
            let mut page = toml::Table::new();
            page.insert("width".to_owned(), integer(layout.width));
            page.insert("height".to_owned(), integer(layout.height));

            if layout.fixed_size {
                page.insert("fixed".to_owned(), toml::Value::Boolean(true));
            }

            table.insert("page_size".to_owned(), toml::Value::Table(page));
        }
    }

    table.insert(
        "advance_fraction_bits".to_owned(),
        integer(
            project
                .extensions
                .as_ref()
                .map_or(0, |extensions| extensions.x_fractional),
        ),
    );

    let metric = project.global_adjust_metric.unwrap_or_default();
    table.insert("x_offset".to_owned(), integer(metric.x_offset));
    table.insert("y_offset".to_owned(), integer(metric.y_offset));
    table.insert("x_advance".to_owned(), integer(metric.x_advance));

    let glyphs: toml::Table = project
        .glyphs
        .iter()
        .map(|(key, glyph)| {
            let image = key
                .chars()
                .next()
                .and_then(|letter| project.glyph_image(letter))
                .and_then(|image| images.name_of(&image.buffer));

            (key.clone(), glyph_state(glyph, image, &source_names))
        })
        .filter(|(_, state)| !state.is_empty())
        .map(|(key, state)| (key, toml::Value::Table(state)))
        .collect();
    table.insert("glyphs".to_owned(), toml::Value::Table(glyphs));

    table
}

/// A 32-bit value as its shortest decimal, like `0.875`, so it compares with what was typed.
fn float(value: f32) -> toml::Value {
    toml::Value::Float(value.to_string().parse().unwrap_or(f64::from(value)))
}

fn source_value(font: &FontResource, folder: &Path) -> toml::Value {
    let mut table = toml::Table::new();

    match font.source.as_ref() {
        Some(source) if !source.path.is_empty() => {
            let path = Path::new(&source.path);
            let relative =
                crate::paths::relative_path(path, folder).unwrap_or_else(|| path.to_path_buf());
            table.insert(
                "file".to_owned(),
                toml::Value::String(relative.to_string_lossy().replace('\\', "/")),
            );
        }
        Some(source) => {
            table.insert(
                "installed".to_owned(),
                toml::Value::String(source.installed_name.clone()),
            );
        }
        None => {
            table.insert("installed".to_owned(), toml::Value::String(font.name()));
        }
    }

    toml::Value::Table(table)
}

/// How a glyph group names a source font.
fn source_name(font: &FontResource) -> String {
    match font.source.as_ref() {
        Some(source) if !source.path.is_empty() => Path::new(&source.path)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default(),
        Some(source) => source.installed_name.clone(),
        None => font.name(),
    }
}

/// A glyph's settings as a glyph group writes them, leaving out those at their defaults.
fn glyph_state(
    glyph: &crate::sbf::GlyphFont,
    image: Option<&str>,
    source_names: &[String],
) -> toml::Table {
    let mut state = toml::Table::new();

    if let Some(image) = image {
        state.insert("image".to_owned(), toml::Value::String(image.to_owned()));
    }

    let metric = glyph.adjust_metric.unwrap_or_default();

    for (key, value) in [
        ("x_offset", metric.x_offset),
        ("y_offset", metric.y_offset),
        ("x_advance", metric.x_advance),
    ] {
        if value != 0 {
            state.insert(key.to_owned(), toml::Value::Integer(value.into()));
        }
    }

    let kerning: toml::Table = glyph
        .kerning
        .iter()
        .filter(|(_, amount)| **amount != 0)
        .filter_map(|(next, amount)| {
            let next = next.chars().next()?;

            Some((
                character::describe(next),
                toml::Value::Integer((*amount).into()),
            ))
        })
        .collect();

    if !kerning.is_empty() {
        state.insert("kerning".to_owned(), toml::Value::Table(kerning));
    }

    if let Some(source) = &glyph.source {
        let name = source_names
            .get(source.font_index as usize)
            .cloned()
            .unwrap_or_default();
        state.insert("font".to_owned(), toml::Value::String(name));

        if let Some(letter) = source.letter.chars().next() {
            state.insert(
                "letters".to_owned(),
                toml::Value::String(character::describe(letter)),
            );
        }

        if source.scale != 0.0 {
            state.insert("scale".to_owned(), float(source.scale));
        }

        if source.rotation != 0 {
            state.insert(
                "rotation".to_owned(),
                toml::Value::Integer(source.rotation.into()),
            );
        }

        for (key, flag) in [
            ("flip_horizontal", source.flip_horizontal),
            ("flip_vertical", source.flip_vertical),
        ] {
            if flag {
                state.insert(key.to_owned(), toml::Value::Boolean(true));
            }
        }
    }

    state
}

#[cfg(test)]
mod tests {
    use tiny_skia::Pixmap;

    use super::*;

    pub(super) const SET: &str = r#"
output = "resources/fonts"

[defaults]
spacing = 2

[screens.large]
design = "round-454x454"
sizes = ["round-390x390"]

[screens.small]
design = "round-240x240"
fallback = false
sizes = ["semiround-215x180"]

[fonts.date]
screens = "large"
sources = [{ file = "fonts/ComicRelief-Regular.ttf" }]
text = "0123"
size = 24

[fonts.date.glyphs.colon]
characters = ":"
y_offset = 4

[fonts.date_large]
extends = "date"
size = 42

[fonts.date_small]
extends = "date"
screens = "small"
size = 17
glyphs.colon.y_offset = 3
outputs = ["date", { file = "date_large", id = "Big" }]
"#;

    /// Writes the settings and glyphs named into the font, as the studio does after an edit.
    fn apply(
        document: &mut FontSetDocument,
        index: usize,
        edited: &Project,
        keys: &[&str],
        glyphs: &[char],
    ) {
        for key in keys {
            let value = document.setting_of(edited, key).unwrap();
            document.set_setting(index, key, value).unwrap();
        }

        for glyph in glyphs {
            document.set_glyph(index, *glyph, edited).unwrap();
        }
    }

    pub(super) fn examples() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples")
    }

    fn parse(text: &str) -> Result<FontSet, FontSetError> {
        FontSet::parse(text, &examples(), &DeviceCatalog::default())
    }

    fn message(text: &str) -> String {
        parse(text).unwrap_err().to_string()
    }

    #[test]
    fn kerns_after_a_group_s_characters_and_drops_pairs_set_to_zero() {
        let set = parse(
            "output = \"out\"\n[fonts.time]\nsources = [{ file = \"fonts/ComicRelief-Regular.ttf\" }]\n\
             text = \"AVT\"\nsize = 20\n\
             [fonts.time.glyphs.wide]\ncharacters = \"AT\"\nkerning = { V = -2, \"U+0054\" = -1 }\n\
             [fonts.time.glyphs.T]\nkerning = { T = 0 }\n",
        )
        .unwrap();
        let kerning = |letter: char| set.fonts[0].project.glyph(letter).unwrap().kerning.clone();

        assert_eq!(kerning('A').get("V"), Some(&-2));
        assert_eq!(kerning('A').get("T"), Some(&-1));
        assert_eq!(kerning('T').get("V"), Some(&-2));
        assert_eq!(kerning('T').get("T"), None);
        assert!(
            message(
                "output = \"out\"\n[fonts.time]\ntext = \"A\"\nsize = 20\n\
                     [fonts.time.glyphs.A]\nkerning = { VA = -2 }\n"
            )
            .contains("kerning names VA, which isn't one character")
        );
    }

    #[test]
    fn sets_a_page_size_that_variants_can_drop() {
        let set = parse(
            "output = \"out\"\n[defaults]\nsources = [{ file = \"fonts/ComicRelief-Regular.ttf\" }]\n\
             page_size = { width = 256, height = 128, fixed = true }\n\
             [fonts.time]\ntext = \"0\"\nsize = 20\n\
             [fonts.date]\ntext = \"0\"\nsize = 20\npage_size = false\n",
        )
        .unwrap();
        let layout = |index: usize| set.fonts[index].project.layout.unwrap();

        assert_eq!(
            (
                layout(0).auto,
                layout(0).width,
                layout(0).height,
                layout(0).fixed_size
            ),
            (false, 256, 128, true)
        );
        assert!(layout(1).auto);
        assert!(
            message("output = \"out\"\n[fonts.time]\ntext = \"0\"\nsize = 20\npage_size = true\n")
                .contains("fonts.time.page_size needs a size")
        );
    }

    #[test]
    fn refuses_no_pages_and_more_fraction_bits_than_snowb_has() {
        let error = |setting: &str| {
            let text = format!(
                "output = \"out\"\n[fonts.time]\nsources = [{{ file = \"{}\" }}]\n\
                 text = \"0\"\nsize = 20\n{setting}\n",
                examples().join("fonts/ComicRelief-Regular.ttf").display()
            );

            FontSet::parse(&text, Path::new(""), &DeviceCatalog::default())
                .err()
                .map(|error| error.to_string())
        };

        assert!(error("pages = 0").unwrap().contains("expected at least 1"));
        assert!(
            error("advance_fraction_bits = 8")
                .unwrap()
                .contains("expected 0 to 7")
        );
        assert_eq!(error("pages = 2\nadvance_fraction_bits = 7"), None);
    }

    #[test]
    fn draws_glyphs_from_images_and_writes_back_their_files() {
        let folder = tempfile::tempdir().unwrap();
        let star = Pixmap::new(4, 3).unwrap().encode_png().unwrap();
        fs::create_dir(folder.path().join("icons")).unwrap();
        fs::write(folder.path().join("icons/star.png"), &star).unwrap();
        let font = |glyphs: &str| {
            format!(
                "output = \"out\"\n[fonts.time]\nsources = [{{ file = \"{}\" }}]\n\
                 text = \"01\"\nsize = 20\n{glyphs}\n\
                 [fonts.date]\nextends = \"time\"\n\
                 [fonts.date.glyphs.1]\nimage = false\n",
                examples().join("fonts/ComicRelief-Regular.ttf").display()
            )
        };
        let read = |glyphs: &str| {
            FontSetDocument::from_text(
                &font(glyphs),
                folder.path().to_path_buf(),
                &DeviceCatalog::default(),
            )
        };
        let mut document =
            read("[fonts.time.glyphs.1]\nimage = \"icons/star.png\"\nx_advance = 2").unwrap();
        let time = document.set().fonts[0].project.clone();
        let date = &document.set().fonts[1].project;

        assert_eq!(time.glyph_image('1').unwrap().buffer, star);
        assert_eq!(time.glyph_image('0'), None);
        assert_eq!(date.glyph_image('1'), None);
        assert!(
            read("[fonts.time.glyphs.1]\nimage = \"gone.png\"")
                .err()
                .unwrap()
                .to_string()
                .contains("glyphs.1.image gone.png can't be read")
        );
        assert!(
            read("[fonts.time.glyphs.1]\nimage = true")
                .err()
                .unwrap()
                .to_string()
                .contains("expected a PNG file name or false")
        );

        // Editing the glyph keeps its image, and saving elsewhere moves the path along.
        let mut edited = time.clone();
        edited
            .glyph_mut('1')
            .adjust_metric
            .as_mut()
            .unwrap()
            .x_advance = 3;
        document.set_glyph(0, '1', &edited).unwrap();
        let moved = folder.path().join("moved");
        fs::create_dir(&moved).unwrap();
        document.save_as(&moved.join("face.toml")).unwrap();

        assert!(
            document
                .text()
                .contains("[fonts.time.glyphs.1]\nimage = \"../icons/star.png\"\nx_advance = 3"),
            "{}",
            document.text()
        );

        // Dropping the image draws the character from the font again.
        let mut plain = time;
        plain.set_glyph_image('1', None);
        document.set_glyph(0, '1', &plain).unwrap();

        assert_eq!(document.set().fonts[0].project.glyph_image('1'), None);
    }

    #[test]
    fn fills_with_a_pattern_and_writes_back_the_file_it_came_from() {
        let folder = tempfile::tempdir().unwrap();
        let image = Pixmap::new(3, 2).unwrap().encode_png().unwrap();
        fs::write(folder.path().join("wood.png"), &image).unwrap();
        let font = |pattern: &str| {
            format!(
                "output = \"out\"\n[fonts.time]\nsources = [{{ file = \"{}\" }}]\n\
                 text = \"0\"\nsize = 20\n{pattern}\n",
                examples().join("fonts/ComicRelief-Regular.ttf").display()
            )
        };
        let read = |pattern: &str| {
            FontSetDocument::from_text(
                &font(pattern),
                folder.path().to_path_buf(),
                &DeviceCatalog::default(),
            )
        };
        let document =
            read(r#"pattern = { image = "wood.png", scale = 0.5, repeat = "repeat-x" }"#).unwrap();
        let project = document.set().fonts[0].project.clone();
        let fill = project.style.as_ref().unwrap().fill.as_ref().unwrap();
        let error = |pattern: &str| read(pattern).err().unwrap().to_string();

        assert_eq!(fill.r#type, PATTERN_FILL);
        assert_eq!(fill.pattern_texture.as_ref().unwrap().buffer, image);
        assert_eq!(
            document
                .setting_of(&project, "pattern")
                .unwrap()
                .to_string(),
            r#"{ image = "wood.png", scale = 0.5, repeat = "repeat-x" }"#
        );
        assert!(
            error(r#"pattern = { image = "gone.png" }"#)
                .contains("pattern.image gone.png can't be read")
        );

        // An image chosen in the studio is named from the project, and moves with it.
        let textures = folder.path().join("textures");
        fs::create_dir(&textures).unwrap();
        let stone = Pixmap::new(1, 1).unwrap().encode_png().unwrap();
        fs::write(textures.join("stone.png"), &stone).unwrap();
        let mut document = document;
        let mut edited = project.clone();
        edited
            .style
            .as_mut()
            .unwrap()
            .fill
            .as_mut()
            .unwrap()
            .pattern_texture
            .as_mut()
            .unwrap()
            .buffer = stone;
        document
            .add_image(&absolute(&textures.join("stone.png")))
            .unwrap();
        let value = document.setting_of(&edited, "pattern").unwrap();
        document.set_setting(0, "pattern", value).unwrap();
        let moved = folder.path().join("moved");
        fs::create_dir(&moved).unwrap();
        document.save_as(&moved.join("face.toml")).unwrap();

        assert!(
            document
                .text()
                .contains(r#"image = "../textures/stone.png""#),
            "{}",
            document.text()
        );
        assert!(
            error(r#"pattern = { image = "wood.png", repeat = "tile" }"#)
                .contains("pattern.repeat is tile, expected one of repeat, repeat-x")
        );
        assert!(
            error(
                "pattern = { image = \"wood.png\" }\n\
                 gradient = { stops = [{ at = 0, color = \"#fff\" }] }"
            )
            .contains("are both set, expected one")
        );
    }

    #[test]
    fn variants_take_their_base_and_keep_their_own_screens_and_outputs() {
        let set = parse(SET).unwrap();
        let [date, large, small] = &set.fonts[..] else {
            panic!("three fonts");
        };
        let small = &small.project;

        assert_eq!(large.project.font().unwrap().size, 42);
        assert_eq!(large.project.layout.as_ref().unwrap().spacing, 2);
        assert!(!large.project.font().unwrap().fonts[0].is_missing());
        assert_eq!(small.glyph(':').unwrap().adjust_metric.unwrap().y_offset, 3);
        assert_eq!(
            date.project
                .glyph(':')
                .unwrap()
                .adjust_metric
                .unwrap()
                .y_offset,
            4
        );
        assert!(small.design_size_in_screen_folder);
        assert_eq!(small.export_screens.len(), 1);
        assert_eq!(small.export_outputs[1].font_id, "Big");
        assert!(small.export_outputs[1].path.ends_with("date_large"));
        assert_eq!(large.project.export_outputs[0].font_id, "");
    }

    #[test]
    fn finds_the_font_each_watch_loads_under_an_id() {
        let set = parse(SET).unwrap();
        let round =
            |side: u32| ReferenceScreen::parse_qualified(&format!("round-{side}x{side}")).unwrap();
        let semiround = ReferenceScreen::parse_qualified("semiround-215x180").unwrap();
        let found = |id: &str, screen: &ReferenceScreen| {
            set.font_for_screen(id, screen)
                .map(|(index, project)| (index, project.font().unwrap().size))
        };

        assert_eq!(set.font_ids(), ["Date", "DateLarge", "Big"]);
        assert_eq!(found("Date", &round(454)), Some((0, 24)));
        assert_eq!(found("Date", &round(240)), Some((2, 17)));
        assert_eq!(found("Big", &semiround), Some((2, 13)));
        assert_eq!(
            found("DateLarge", &round(208)),
            Some((1, 42)),
            "unlisted gets the fallback"
        );
        assert_eq!(found("Time", &round(454)), None);
    }

    #[test]
    fn scales_a_font_only_for_the_screens_it_is_built_for() {
        let set = parse(SET).unwrap();
        let check = |index: usize, side: u32, expected: ScreenUse, size: i32| {
            let name = format!("round-{side}x{side}");
            let screen = ReferenceScreen::parse_qualified(&name).unwrap();
            let project = set.project_for_screen(index, &screen);

            assert_eq!(
                set.screen_use(index, &screen),
                expected,
                "{index} on {name}"
            );
            assert_eq!(project.font().unwrap().size, size, "{index} on {name}");
        };

        check(0, 454, ScreenUse::BuiltFor, 24);
        check(0, 390, ScreenUse::BuiltFor, 21);
        check(0, 416, ScreenUse::Fallback, 24);
        check(0, 240, ScreenUse::Unused { instead: Some(2) }, 24);
        check(2, 240, ScreenUse::BuiltFor, 17);
        check(2, 454, ScreenUse::Unused { instead: Some(0) }, 17);
    }

    #[test]
    fn finds_a_font_built_for_no_screen_on_every_watch() {
        let set = parse(
            r#"
            output = "resources/fonts"

            [fonts.test]
            sources = [{ installed = "Helvetica" }]
            size = 34
            "#,
        )
        .unwrap();
        let screen = ReferenceScreen::parse_qualified("round-454x454").unwrap();
        let (index, project) = set.font_for_screen("Test", &screen).unwrap();

        assert_eq!(index, 0);
        assert_eq!(project.font().unwrap().size, 34);
    }

    #[test]
    fn refuses_to_export_files_written_twice_or_missing_their_fallback() {
        let collision = SET.replace(r#"screens = "small""#, r#"screens = "large""#);
        let no_fallback = SET.replace(
            r#"outputs = ["date", { file = "date_large", id = "Big" }]"#,
            "",
        );
        let looped = SET.replace("[fonts.date]\n", "[fonts.date]\nextends = \"date_small\"\n");
        let export_error = |text: &str| parse(text).unwrap().export().unwrap_err().to_string();

        assert!(export_error(&collision).contains("both write"));
        assert!(export_error(&no_fallback).contains("nothing writes date_small.fnt"));
        assert!(message(&looped).contains("loop"));
        assert!(message(&SET.replace("size = 17", "sise = 17")).contains("sise"));
        assert!(
            message(
                "output = \"out\"\n[fonts.time]\ntext = \"0\"\nsize = 20\n\
                     stroke = { width = 2, join = \"sharp\" }\n"
            )
            .contains("stroke.join is sharp, expected one of round, miter, bevel")
        );
        let gradient_error = |gradient: &str| {
            message(&format!(
                "output = \"out\"\n[fonts.time]\ntext = \"0\"\nsize = 20\n{gradient}\n"
            ))
        };
        assert!(
            gradient_error(
                r##"gradient = { type = "conic", stops = [{ at = 0, color = "#fff" }] }"##
            )
            .contains("gradient.type is conic, expected linear or radial")
        );
        assert!(
            gradient_error(
                r##"stroke = { width = 2, gradient = { stops = [{ at = 2, color = "#fff" }] } }"##
            )
            .contains("stroke.gradient.stops has at = 2, expected 0 to 1")
        );
    }

    #[test]
    fn edits_write_only_what_changed_into_the_font_they_were_made_in() {
        let text = format!("# Dates for every screen.\n{SET}");
        let mut document =
            FontSetDocument::from_text(&text, examples(), &DeviceCatalog::default()).unwrap();
        let edit = |document: &mut FontSetDocument, index: usize, change: &dyn Fn(&mut Project)| {
            let mut project = document.set().fonts[index].project.clone();
            change(&mut project);
            apply(document, index, &project, &["size"], &[':']);
        };

        edit(&mut document, 1, &|project| project.font_mut().size = 44);

        assert_eq!(document.set().fonts[1].origin(&["size"]), Origin::Own);
        assert_eq!(
            document.set().fonts[1].origin(&["spacing"]),
            Origin::Defaults
        );
        assert_eq!(
            document.set().fonts[2].origin(&["text"]),
            Origin::Font("date".to_owned())
        );

        assert_eq!(document.text().replace("size = 44", "size = 42"), text);
        assert_eq!(document.set().fonts[1].project.font().unwrap().size, 44);

        // Set back to what its base has, the font no longer needs to list it.
        edit(&mut document, 1, &|project| project.font_mut().size = 24);

        assert_eq!(document.text().matches("size =").count(), 2);

        edit(&mut document, 2, &|project| {
            project
                .glyph_mut(':')
                .adjust_metric
                .get_or_insert_default()
                .y_offset = 5;
        });
        let y_offset = |document: &FontSetDocument, index: usize| {
            document.set().fonts[index]
                .project
                .glyph(':')
                .unwrap()
                .adjust_metric
                .unwrap()
                .y_offset
        };

        assert_eq!((y_offset(&document, 0), y_offset(&document, 2)), (4, 5));
        assert!(
            document.text().contains("glyphs.colon.y_offset = 5"),
            "{}",
            document.text()
        );
        assert!(document.text().starts_with("# Dates for every screen."));

        let mut texts = vec![PreviewText {
            font: "Date".to_owned(),
            text: "13 DEC".to_owned(),
            x: 0.5,
            y: 0.9512,
            color: None,
            justify: None,
        }];
        document.set_preview(&texts).unwrap();
        texts[0].y = 0.951;

        assert_eq!(document.set().preview, texts);
    }

    #[test]
    fn variants_take_their_base_screens_but_write_their_own_files() {
        let mut document =
            FontSetDocument::from_text(SET, examples(), &DeviceCatalog::default()).unwrap();
        let large = &document.set().fonts[1];

        assert_eq!(large.origin(&["screens"]), Origin::Font("date".to_owned()));
        assert_eq!(large.project.export_screens.len(), 1);
        assert_eq!(output_id(&large.project.export_outputs[0]), "DateLarge");

        let variant = document.extend_font("date_small").unwrap();
        let variant = document
            .set()
            .fonts
            .iter()
            .find(|font| font.name == variant)
            .unwrap();

        assert!(variant.project.design_size_in_screen_folder);
        assert_eq!(
            output_id(&variant.project.export_outputs[0]),
            "DateSmallVariant"
        );
        assert_eq!(
            variant.origin(&["screens"]),
            Origin::Font("date_small".to_owned())
        );
    }

    #[test]
    fn renames_duplicates_extends_and_removes_fonts() {
        let mut document =
            FontSetDocument::from_text(SET, examples(), &DeviceCatalog::default()).unwrap();
        let names = |document: &FontSetDocument| -> Vec<String> {
            document
                .set()
                .fonts
                .iter()
                .map(|font| font.name.clone())
                .collect()
        };

        assert_eq!(
            document.rename_font("date", "Date Regular").unwrap(),
            "date_regular"
        );
        assert_eq!(
            names(&document),
            ["date_regular", "date_large", "date_small"]
        );
        assert!(document.text().contains(r#"extends = "date_regular""#));
        assert_eq!(
            output_id(&document.set().fonts[0].project.export_outputs[0]),
            "Date"
        );

        assert_eq!(
            document.duplicate_font("date_large").unwrap(),
            "date_large_copy"
        );
        assert_eq!(
            document.extend_font("date_small").unwrap(),
            "date_small_variant"
        );
        assert_eq!(
            names(&document),
            [
                "date_regular",
                "date_large",
                "date_large_copy",
                "date_small",
                "date_small_variant"
            ]
        );
        assert!(
            document.text().find("[fonts.date_large_copy]")
                < document.text().find("[fonts.date_small]")
        );

        let removed = document
            .remove_font("date_regular")
            .unwrap_err()
            .to_string();
        assert!(removed.contains("extends date_regular"), "{removed}");
        document.remove_font("date_large_copy").unwrap();
        assert_eq!(names(&document).len(), 4);
    }

    #[test]
    fn keeps_every_setting_the_studio_edits() {
        type Edit = fn(&mut Project);
        let edits: [(&str, Edit); 23] = [
            ("text", |project| project.text.push('9')),
            ("size", |project| project.font_mut().size = 30),
            ("line height", |project| {
                project.font_mut().line_height = 1.4
            }),
            ("sharpness", |project| project.font_mut().sharp = 60),
            ("variations", |project| {
                project
                    .font_mut()
                    .variation_settings
                    .insert("wght".to_owned(), 600.0);
            }),
            ("colour", |project| {
                project
                    .style
                    .get_or_insert_default()
                    .fill
                    .get_or_insert_default()
                    .color = "#ff8800".to_owned();
            }),
            ("stroke", |project| {
                let style = project.style.get_or_insert_default();
                style.use_stroke = true;
                style.stroke = Some(Fill {
                    color: "#000000".to_owned(),
                    width: 2,
                    line_cap: "round".to_owned(),
                    line_join: "round".to_owned(),
                    ..Default::default()
                });
            }),
            ("stroke join", |project| {
                let style = project.style.get_or_insert_default();
                style.use_stroke = true;
                style.stroke = Some(Fill {
                    color: "#000000".to_owned(),
                    width: 3,
                    line_cap: "round".to_owned(),
                    line_join: "miter".to_owned(),
                    ..Default::default()
                });
            }),
            ("gradient", |project| {
                let fill = project
                    .style
                    .get_or_insert_default()
                    .fill
                    .get_or_insert_default();
                fill.r#type = GRADIENT_FILL;
                fill.gradient = Some(Gradient {
                    r#type: LINEAR_GRADIENT,
                    angle: 90.0,
                    palette: vec![
                        GradientColor {
                            id: 0,
                            offset: 0.0,
                            color: "#ffffff".to_owned(),
                        },
                        GradientColor {
                            id: 1,
                            offset: 0.75,
                            color: "#606060".to_owned(),
                        },
                    ],
                });
            }),
            ("stroke gradient", |project| {
                let style = project.style.get_or_insert_default();
                style.use_stroke = true;
                style.stroke = Some(Fill {
                    r#type: GRADIENT_FILL,
                    color: "#000000".to_owned(),
                    width: 2,
                    line_cap: "round".to_owned(),
                    line_join: "round".to_owned(),
                    gradient: Some(Gradient {
                        r#type: RADIAL_GRADIENT,
                        angle: 0.0,
                        palette: vec![GradientColor {
                            id: 0,
                            offset: 1.0,
                            color: "#808080".to_owned(),
                        }],
                    }),
                    ..Default::default()
                });
            }),
            ("shadow", |project| {
                let style = project.style.get_or_insert_default();
                style.use_shadow = true;
                style.shadow = Some(Shadow {
                    color: "#808080".to_owned(),
                    blur: 4,
                    offset_x: 2,
                    offset_y: -3,
                });
            }),
            ("inner shadow", |project| {
                let style = project.style.get_or_insert_default();
                style.use_inner_shadow = true;
                style.inner_shadow = Some(Shadow {
                    color: "#404040".to_owned(),
                    blur: 3,
                    offset_x: -1,
                    offset_y: 2,
                });
            }),
            ("spacing", |project| {
                project.layout.get_or_insert_default().spacing = 5
            }),
            ("padding", |project| {
                project.layout.get_or_insert_default().padding = 3
            }),
            ("grid", |project| {
                let layout = project.layout.get_or_insert_default();
                layout.ordered_grid = true;
                layout.columns = 8;
            }),
            ("pages", |project| {
                project.layout.get_or_insert_default().page = 3;
            }),
            ("advance fractions", |project| {
                project.extensions.get_or_insert_default().x_fractional = 4;
            }),
            ("untrimmed", |project| {
                project.layout.get_or_insert_default().no_trim = true;
            }),
            ("page size", |project| {
                let layout = project.layout.get_or_insert_default();
                layout.auto = false;
                layout.width = 512;
                layout.height = 256;
                layout.fixed_size = true;
            }),
            ("nudges", |project| {
                project
                    .global_adjust_metric
                    .get_or_insert_default()
                    .y_offset = -2;
            }),
            ("glyph nudge", |project| {
                project.glyph_mut('1').adjust_metric = Some(Metric {
                    x_advance: 1,
                    x_offset: 0,
                    y_offset: 2,
                });
            }),
            ("glyph kerning", |project| {
                let kerning = &mut project.glyph_mut('1').kerning;
                kerning.insert("2".to_owned(), -3);
                kerning.insert("\u{f004}".to_owned(), 2);
            }),
            ("glyph source", |project| {
                project.glyph_mut('2').source = Some(GlyphSource {
                    font_index: 0,
                    letter: "3".to_owned(),
                    ..Default::default()
                });
            }),
        ];

        for (setting, edit) in edits {
            let mut document =
                FontSetDocument::from_text(SET, examples(), &DeviceCatalog::default()).unwrap();
            let mut edited = document.set().fonts[1].project.clone();
            edit(&mut edited);

            let keys = [
                "text",
                "size",
                "line_height",
                "sharpness",
                "variations",
                "color",
                "stroke",
                "shadow",
                "inner_shadow",
                "gradient",
                "spacing",
                "padding",
                "page_size",
                "grid_columns",
                "pages",
                "trim",
                "y_offset",
            ];
            apply(&mut document, 1, &edited, &keys, &['1', '2', '9']);

            assert_eq!(
                studio_settings(&document.set().fonts[1].project),
                studio_settings(&edited),
                "{setting} wasn't kept"
            );
        }
    }

    /// What the font and glyph panels edit, with glyphs left at their defaults left out.
    fn studio_settings(project: &Project) -> String {
        let font = project.font().unwrap();
        let mut style = project.style.clone().unwrap_or_default();
        style.font = None;
        let glyphs: BTreeMap<&String, _> = project
            .glyphs
            .iter()
            .filter(|(_, glyph)| {
                glyph.source.is_some()
                    || !glyph.kerning.is_empty()
                    || glyph.adjust_metric.unwrap_or_default() != Metric::default()
            })
            .map(|(letter, glyph)| (letter, (glyph.adjust_metric, &glyph.source, &glyph.kerning)))
            .collect();

        format!(
            "{:?}",
            (
                &project.text,
                (
                    font.size,
                    font.line_height,
                    font.sharp,
                    &font.variation_settings
                ),
                style,
                &project.layout,
                project.global_adjust_metric.unwrap_or_default(),
                glyphs,
            )
        )
    }

    #[test]
    fn remembers_the_watch_the_face_is_previewed_on() {
        let mut document =
            FontSetDocument::from_text(SET, examples(), &DeviceCatalog::default()).unwrap();

        document.set_preview_device("round-390x390").unwrap();

        let text = document.text();
        assert!(
            text.find("preview_device") < text.find("[defaults]"),
            "{text}"
        );
        assert_eq!(document.set().preview_screen.as_ref().unwrap().width, 390);
    }

    #[test]
    fn starts_new_faces_with_a_font_their_preview_shows() {
        let untitled = FontSetDocument::untitled(&DeviceCatalog::default());

        assert_eq!(untitled.set().font_ids(), ["Time"]);
        assert_eq!(untitled.set().preview[0].font, "Time");
    }

    #[test]
    fn sets_the_target_of_every_font() {
        let mut document =
            FontSetDocument::from_text(SET, examples(), &DeviceCatalog::default()).unwrap();

        document.set_target(ExportTarget::Playdate).unwrap();

        assert!(
            document.text().trim_start().starts_with("output"),
            "{}",
            document.text()
        );
        assert!(document.text().contains("target = \"playdate\""));
        assert!(
            document
                .set()
                .fonts
                .iter()
                .all(|font| ExportTarget::of(&font.project) == ExportTarget::Playdate)
        );

        document.set_target(ExportTarget::ConnectIq).unwrap();

        assert!(!document.text().contains("target"));
    }

    #[test]
    fn names_fonts_for_people_and_for_the_file() {
        assert_eq!(font_title("date_small"), "Date small");
        assert_eq!(font_key("Date small"), "date_small");
        assert_eq!(font_key(" Info / Large! "), "info_large");
    }

    #[test]
    fn drops_a_glyph_source_the_base_gives() {
        let text = SET.replace("y_offset = 4\n", "y_offset = 4\nletters = \"U+003A\"\n");
        let mut document =
            FontSetDocument::from_text(&text, examples(), &DeviceCatalog::default()).unwrap();
        let mut project = document.set().fonts[2].project.clone();
        project.glyph_mut(':').source = None;

        apply(&mut document, 2, &project, &[], &[':']);

        assert!(
            document.text().contains("source = false"),
            "{}",
            document.text()
        );
        assert_eq!(
            document.set().fonts[2].project.glyph(':').unwrap().source,
            None
        );
        assert!(
            document.set().fonts[0]
                .project
                .glyph(':')
                .unwrap()
                .source
                .is_some()
        );
    }

    #[test]
    fn moves_relative_paths_when_saved_elsewhere() {
        let folder = tempfile::tempdir().unwrap();
        let mut document =
            FontSetDocument::from_text(SET, examples(), &DeviceCatalog::default()).unwrap();
        let path = folder.path().join("face.toml");

        document.save_as(&path).unwrap();
        let reopened = FontSetDocument::open(&path, &DeviceCatalog::default()).unwrap();

        let output = absolute(&examples()).join("resources/fonts");
        let folder_path = absolute(folder.path());

        assert!(!reopened.set().fonts[0].project.font().unwrap().fonts[0].is_missing());
        assert!(
            reopened.text().contains(&format!(
                "output = \"{}\"",
                portable_path(&output, &folder_path)
            )),
            "{}",
            reopened.text()
        );
    }

    #[test]
    fn reads_screens_named_like_their_folders() {
        let screen = ReferenceScreen::parse_qualified("semiround-215x180").unwrap();

        assert_eq!((screen.width, screen.height), (215, 180));
        assert_eq!(screen.shape, "semi-round");
        assert!(ReferenceScreen::parse_qualified("oval-260x260").is_none());
    }
}
