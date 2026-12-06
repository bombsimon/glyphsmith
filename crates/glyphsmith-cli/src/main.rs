use std::borrow::Cow;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use glyphsmith_core::bmfont::BitmapFontBuilder;
use glyphsmith_core::device::ScreenShape;
use glyphsmith_core::export::{self, Export, OutputExport, export_all, export_font};
use glyphsmith_core::project::new_project;
use glyphsmith_core::project_file::{ProjectFormat, stem_without};
use glyphsmith_core::sbf::{self, ExportOutput, Project, ReferenceScreen};
use glyphsmith_core::screen_scale::{reference_screen, scale_for_screen};
use glyphsmith_core::target::ExportTarget;

/// Extensions left out of the default output name, from projects and font files.
const SOURCE_EXTENSIONS: [&str; 4] = [".toml", ".sbf", ".ttf", ".otf"];

/// Build bitmap fonts for Garmin devices from snowb-bmf projects.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Convert between `.sbf` and the readable `.toml` form, picked by file extension.
    Convert { input: PathBuf, output: PathBuf },
    /// Print a summary of a project.
    Info { project: PathBuf },
    /// Render a bitmap font to `<output>.fnt` and `<output>.png`.
    Build(Box<BuildArguments>),
}

#[derive(Args)]
struct BuildArguments {
    /// Project to build, `.sbf` or `.toml`. The flags below override its settings.
    project: Option<PathBuf>,
    /// Font file, repeat for fallback fonts. Replaces the project's fonts.
    #[arg(long = "font-file")]
    font_files: Vec<PathBuf>,
    /// Font size in pixels.
    #[arg(long)]
    font_size: Option<i32>,
    /// Character codes as ranges, like `48-58` or `32,48-58`.
    #[arg(long, value_parser = parse_character_ranges, conflicts_with = "text")]
    chars: Option<String>,
    /// Characters to include, like `0123456789:`.
    #[arg(long)]
    text: Option<String>,
    /// Output path without extension, instead of the project's saved outputs. Defaults to the
    /// project or font file name.
    #[arg(long, short)]
    output: Option<PathBuf>,
    /// Also save the settings used as a project, `.sbf` or `.toml`.
    #[arg(long)]
    save_project: Option<PathBuf>,
    /// The screen the font size and stroke were chosen for, like `454`, `400x240` or, with its
    /// shape, `round-454x454`.
    #[arg(long, value_parser = parse_screen_with_any_shape)]
    reference_screen: Option<ReferenceScreen>,
    /// Build for another screen, like `260` or `400x240`, scaling from the reference screen,
    /// instead of the screens the project is exported for.
    #[arg(long, value_parser = parse_screen, conflicts_with = "export_screens")]
    screen: Option<ReferenceScreen>,
    /// Also export for this screen, like `round-260x260`, into its Connect IQ resource folder.
    /// Repeat for more screens. Replaces the screens the project is exported for.
    #[arg(long = "export-screen", value_parser = parse_export_screen)]
    export_screens: Vec<ReferenceScreen>,
    /// The resource id for a new entry in an existing `fonts.xml` next to the output, instead
    /// of the project's saved outputs. Defaults to the output name in PascalCase.
    #[arg(long)]
    font_id: Option<String>,
    /// Export under this path without extension, like `resources/fonts/date`, with another
    /// font id after `=`, like `resources/fonts/date_large=DateLarge`. Repeat for more names.
    /// Replaces the outputs the project is exported to.
    #[arg(
        long = "export-output",
        value_parser = parse_export_output,
        conflicts_with_all = ["output", "font_id", "screen"],
    )]
    export_outputs: Vec<ExportOutput>,
    /// Write the design size into the resource folder for the design screen, like
    /// `resources-round-240x240`, instead of the folder the output names.
    #[arg(long, num_args = 0..=1, default_missing_value = "true")]
    design_size_in_screen_folder: Option<bool>,
    /// What the font is for: `connect-iq` (white on black and `fonts.xml`), `bmfont` (white
    /// on transparent, for game engines) or `playdate` (a 1-bit Playdate font table).
    #[arg(long, value_parser = parse_target)]
    target: Option<ExportTarget>,
}

/// Reads a screen size given as one side, `454`, or as width and height, `400x240`.
fn parse_screen(size: &str) -> Result<ReferenceScreen, String> {
    let (width, height) = size.split_once(['x', '×']).unwrap_or((size, size));
    let side = |value: &str| {
        value
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|value| *value > 0)
            .ok_or_else(|| format!("{size:?} is not a screen size like 454 or 400x240"))
    };

    Ok(ReferenceScreen::of_size(side(width)?, side(height)?))
}

/// Reads a screen named like its Connect IQ resource folder, such as `semiround-215x180`, since
/// the shape is part of the folder the font goes into.
fn parse_export_screen(name: &str) -> Result<ReferenceScreen, String> {
    const SHAPES: [ScreenShape; 4] = [
        ScreenShape::Round,
        ScreenShape::SemiRound,
        ScreenShape::SemiOctagon,
        ScreenShape::Rectangle,
    ];
    let (qualifier, size) = name.split_once('-').unwrap_or_default();
    let shape = SHAPES
        .into_iter()
        .find(|shape| shape.resource_qualifier() == qualifier)
        .ok_or_else(|| {
            format!("{name:?} is not a screen like round-260x260, semiround-215x180 or rectangle-240x400")
        })?;

    Ok(ReferenceScreen {
        shape: shape.sdk_name().to_owned(),
        ..parse_screen(size)?
    })
}

/// Reads a screen with or without its shape, as only folders need the shape.
fn parse_screen_with_any_shape(name: &str) -> Result<ReferenceScreen, String> {
    parse_export_screen(name).or_else(|_| parse_screen(name))
}

fn parse_export_output(output: &str) -> Result<ExportOutput, String> {
    let (path, font_id) = output.split_once('=').unwrap_or((output, ""));

    if path.is_empty() {
        return Err(format!(
            "{output:?} needs a path, like resources/fonts/date"
        ));
    }

    Ok(ExportOutput {
        path: path.to_owned(),
        font_id: font_id.to_owned(),
    })
}

fn parse_target(name: &str) -> Result<ExportTarget, String> {
    ExportTarget::parse(name).ok_or_else(|| {
        let names: Vec<&str> = ExportTarget::ALL
            .iter()
            .map(|target| target.name())
            .collect();

        format!("expected one of {}", names.join(", "))
    })
}

impl BuildArguments {
    fn project(&self) -> Result<Project> {
        let mut project = self.project_with_overrides()?;

        if let Some(screen) = &self.reference_screen {
            project.font_mut().reference_screen = Some(screen.clone());
        }

        if let Some(target) = self.target {
            target.set_on(&mut project);
        }

        if !self.export_screens.is_empty() {
            project.export_screens = self.export_screens.clone();
        }

        if !self.export_outputs.is_empty() {
            project.export_outputs = self.export_outputs.clone();
        }

        if let Some(in_screen_folder) = self.design_size_in_screen_folder {
            project.design_size_in_screen_folder = in_screen_folder;
        }

        Ok(project)
    }

    fn project_with_overrides(&self) -> Result<Project> {
        let fonts = self
            .font_files
            .iter()
            .map(|path| {
                let read = || -> std::io::Result<sbf::FontResource> {
                    // Saved projects refer to the font, which only works from anywhere by its full path.
                    let path = fs::canonicalize(path)?;

                    Ok(sbf::FontResource::from_file(fs::read(&path)?, &path))
                };

                read().with_context(|| format!("reading {}", path.display()))
            })
            .collect::<Result<Vec<_>>>()?;
        let text = self.chars.as_ref().or(self.text.as_ref());

        let Some(path) = &self.project else {
            let Some(size) = self.font_size else {
                bail!("pass a project or --font-file with --font-size");
            };
            let Some(text) = text else {
                bail!("pass --chars or --text to choose the characters");
            };

            return Ok(new_project(&self.output_stem()?, fonts, size, text)?);
        };

        let mut project = read_project(path)?;
        let font = project.font_mut();

        if !fonts.is_empty() {
            font.fonts = fonts;
        }

        if let Some(size) = self.font_size {
            font.size = size;
        }

        if let Some(text) = text {
            project.text = text.clone();
            project.fill_glyph_entries();
        }

        Ok(project)
    }

    fn output_stem(&self) -> Result<String> {
        let source = self
            .output
            .as_ref()
            .or(self.project.as_ref())
            .or(self.font_files.first())
            .context("pass --output to name the font")?;

        stem_without(source, &SOURCE_EXTENSIONS).context("the output needs a file name")
    }

    /// Where to export: the command line's output when it names one, or else the project's.
    fn outputs(&self, project: &Project) -> Result<Vec<ExportOutput>> {
        if self.output.is_some() || self.font_id.is_some() || project.export_outputs.is_empty() {
            let path = self.output_folder().join(self.output_stem()?);

            return Ok(vec![ExportOutput {
                path: path.to_string_lossy().into_owned(),
                font_id: self.font_id.clone().unwrap_or_default(),
            }]);
        }

        Ok(project.export_outputs.clone())
    }

    fn output_folder(&self) -> PathBuf {
        self.output
            .as_ref()
            .and_then(|output| output.parent())
            .map(Path::to_path_buf)
            .unwrap_or_default()
    }

    fn run(&self) -> Result<()> {
        let project = self.project()?;
        let built_project = match &self.screen {
            Some(_) if reference_screen(&project).is_none() => {
                bail!(
                    "--screen needs to know which screen the sizes are for, \
                     pass --reference-screen"
                )
            }
            Some(screen) => Cow::Owned(scale_for_screen(&project, screen)),
            None => Cow::Borrowed(&project),
        };
        let font = BitmapFontBuilder::new(&built_project).build()?;

        for warning in &font.warnings {
            eprintln!("warning: {warning}");
        }

        // A size given on the command line replaces the project's own sizes and outputs.
        if self.screen.is_some() {
            let fnt_path = self
                .output_folder()
                .join(format!("{}.fnt", self.output_stem()?));
            let font_id = self.font_id.as_deref();
            print_export(&export_font(&font, &project.text, &fnt_path, font_id)?);
        } else {
            for output in export_all(&font, &project, &self.outputs(&project)?)? {
                print_output_export(&output);
            }
        }

        if let Some(path) = &self.save_project {
            print_written(&project_format(path)?.write(&project, path)?);
        }

        Ok(())
    }
}

fn print_output_export(output: &OutputExport) {
    print_export(&output.export);

    for screen in &output.screens {
        for warning in &screen.warnings {
            eprintln!(
                "warning: {}: {warning}",
                export::resource_folder(&screen.screen)
            );
        }

        print_export(&screen.export);
    }
}

/// Lists the files an export wrote and how it changed `fonts.xml`.
fn print_export(export: &Export) {
    print_written(&export.written);

    if let Some(summary) = export.fonts_xml_summary() {
        println!("{summary}");
    }
}

fn print_written(paths: &[PathBuf]) {
    for path in paths {
        println!("wrote {}", path.display());
    }
}

/// Turns fontbm-style code ranges such as `32,48-58` into the characters they cover.
fn parse_character_ranges(ranges: &str) -> Result<String, String> {
    let mut characters = String::new();

    for range in ranges.split(',').map(str::trim) {
        let (first, last) = range.split_once('-').unwrap_or((range, range));
        let parse = |code: &str| {
            code.trim()
                .parse::<u32>()
                .map_err(|_| format!("{code:?} is not a character code"))
        };
        let (first, last) = (parse(first)?, parse(last)?);

        if first > last {
            return Err(format!("range {range} runs backwards"));
        }

        for code in first..=last {
            characters
                .push(char::from_u32(code).ok_or_else(|| format!("{code} is not a character"))?);
        }
    }

    Ok(characters)
}

fn project_format(path: &Path) -> Result<ProjectFormat> {
    ProjectFormat::from_path(path)
        .with_context(|| format!("{} must end in .sbf or .toml", path.display()))
}

fn read_project(path: &Path) -> Result<Project> {
    project_format(path)?
        .read(path)
        .with_context(|| format!("reading {}", path.display()))
}

fn print_info(path: &Path) -> Result<()> {
    let project = match project_format(path)? {
        ProjectFormat::Binary => {
            let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
            println!("version:     {}", sbf::read_version(&bytes)?);

            sbf::decode(&bytes)?
        }
        ProjectFormat::Readable => read_project(path)?,
    };

    println!("name:        {}", project.name);
    println!("characters:  {}", project.text);

    if let Some(font) = project.font() {
        println!("size:        {}px", font.size);
        println!("line height: {}", font.line_height);
        println!("font files:  {}", font.fonts.len());
    }

    Ok(())
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Convert { input, output } => {
            let project = read_project(&input)?;
            let written = project_format(&output)?
                .write(&project, &output)
                .with_context(|| format!("writing {}", output.display()))?;

            print_written(&written);
        }
        Command::Info { project } => print_info(&project)?,
        Command::Build(arguments) => arguments.run()?,
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_square_and_wide_screens() {
        assert_eq!(
            parse_screen("454").unwrap(),
            ReferenceScreen::of_size(454, 454)
        );
        assert_eq!(
            parse_screen("400x240").unwrap(),
            ReferenceScreen::of_size(400, 240)
        );
        assert!(parse_screen("0").is_err());
        assert!(parse_screen("wide").is_err());
    }

    #[test]
    fn parses_export_screens_with_their_shape() {
        assert_eq!(
            parse_export_screen("semiround-215x180").unwrap().shape,
            "semi-round"
        );
        assert!(parse_export_screen("260x260").is_err());
    }

    #[test]
    fn parses_export_outputs_with_an_optional_font_id() {
        let output = parse_export_output("resources/fonts/date_large=DateLarge").unwrap();

        assert_eq!(output.path, "resources/fonts/date_large");
        assert_eq!(output.font_id, "DateLarge");
        assert_eq!(parse_export_output("date").unwrap().font_id, "");
    }

    #[test]
    fn parses_character_ranges() {
        assert_eq!(parse_character_ranges("48-58").unwrap(), "0123456789:");
        assert_eq!(parse_character_ranges("32, 65-67").unwrap(), " ABC");
        assert!(parse_character_ranges("58-48").is_err());
        assert!(parse_character_ranges("abc").is_err());
    }

    #[test]
    fn strips_known_extensions_from_output_name() {
        let arguments = BuildArguments::try_parse_from_args(&["--font-file", "fonts/Comic.ttf"]);

        assert_eq!(arguments.output_stem().unwrap(), "Comic");
    }

    impl BuildArguments {
        fn try_parse_from_args(arguments: &[&str]) -> Self {
            #[derive(Parser)]
            struct Wrapper {
                #[command(flatten)]
                arguments: BuildArguments,
            }

            Wrapper::try_parse_from(std::iter::once("gsmith").chain(arguments.iter().copied()))
                .unwrap()
                .arguments
        }
    }
}
