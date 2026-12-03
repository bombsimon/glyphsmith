use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use glyphsmith_core::bmfont::{BitmapFont, BitmapFontBuilder};
use glyphsmith_core::fonts_xml::{self, Change, FontDeclaration};
use glyphsmith_core::project::new_project;
use glyphsmith_core::sbf::{self, Project, ReferenceScreen, readable};
use glyphsmith_core::screen_scale::{reference_screen, scale_for_screen};
use glyphsmith_core::target::ExportTarget;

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
    /// Output path without extension. Defaults to the project or font file name.
    #[arg(long, short)]
    output: Option<PathBuf>,
    /// Also save the settings used as a project, `.sbf` or `.toml`.
    #[arg(long)]
    save_project: Option<PathBuf>,
    /// The screen the font size and stroke were chosen for, like `454` or `400x240`.
    #[arg(long, value_parser = parse_screen)]
    reference_screen: Option<ReferenceScreen>,
    /// Build for another screen, like `260` or `400x240`, scaling from the reference screen.
    #[arg(long, value_parser = parse_screen)]
    screen: Option<ReferenceScreen>,
    /// The resource id for a new entry in an existing `fonts.xml` next to the output.
    /// Defaults to the output name in PascalCase.
    #[arg(long)]
    font_id: Option<String>,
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
            project
                .style
                .get_or_insert_default()
                .font
                .get_or_insert_default()
                .reference_screen = Some(screen.clone());
        }

        if let Some(target) = self.target {
            target.set_on(&mut project);
        }

        Ok(project)
    }

    fn project_with_overrides(&self) -> Result<Project> {
        let fonts = self
            .font_files
            .iter()
            .map(|path| fs::read(path).with_context(|| format!("reading {}", path.display())))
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
        let font = project
            .style
            .get_or_insert_default()
            .font
            .get_or_insert_default();

        if !fonts.is_empty() {
            font.fonts = fonts
                .into_iter()
                .map(|font| sbf::FontResource { font })
                .collect();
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
        let file_name = source
            .file_name()
            .context("the output needs a file name")?
            .to_string_lossy();

        Ok([".toml", ".sbf", ".ttf", ".otf"].iter().fold(
            file_name.to_string(),
            |name, extension| {
                name.strip_suffix(extension)
                    .map(str::to_owned)
                    .unwrap_or(name)
            },
        ))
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
        let stem = self.output_stem()?;
        let built_project = match &self.screen {
            Some(_) if reference_screen(&project).is_none() => {
                bail!(
                    "--screen needs to know which screen the sizes are for, \
                     pass --reference-screen"
                )
            }
            Some(screen) => scale_for_screen(&project, screen),
            None => project.clone(),
        };
        let font = BitmapFontBuilder::new(&built_project).build()?;
        let files = font.files(&stem)?;

        for warning in &font.warnings {
            eprintln!("warning: {warning}");
        }

        let folder = self.output_folder();

        for file in files {
            let path = folder.join(&file.name);
            fs::write(&path, &file.contents)
                .with_context(|| format!("writing {}", path.display()))?;
            println!("wrote {}", path.display());
        }

        if font.target == ExportTarget::ConnectIq {
            self.update_fonts_xml(&folder, &stem, &project, &font)?;
        }

        if let Some(path) = &self.save_project {
            for written in ProjectFormat::from_path(path)?.write(&project, path)? {
                println!("wrote {}", written.display());
            }
        }

        Ok(())
    }

    /// Declares the font in a `fonts.xml` already in the output folder.
    fn update_fonts_xml(
        &self,
        folder: &Path,
        stem: &str,
        project: &Project,
        font: &BitmapFont,
    ) -> Result<()> {
        let mut declaration =
            FontDeclaration::for_built_font(&format!("{stem}.fnt"), &project.text, font);

        if let Some(id) = &self.font_id {
            declaration.id.clone_from(id);
        }

        match fonts_xml::update_in_folder(folder, &declaration)? {
            Some(Change::Updated) => println!(
                "updated {} in {}",
                declaration.filename,
                fonts_xml::FILE_NAME
            ),
            Some(Change::Added) => println!("added {} to {}", declaration.id, fonts_xml::FILE_NAME),
            Some(Change::Unchanged) | None => {}
        }

        Ok(())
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
            characters.push(char::from_u32(code).ok_or(format!("{code} is not a character"))?);
        }
    }

    Ok(characters)
}

#[derive(Clone, Copy, PartialEq)]
enum ProjectFormat {
    Binary,
    Readable,
}

impl ProjectFormat {
    fn from_path(path: &Path) -> Result<Self> {
        match path.extension().and_then(|extension| extension.to_str()) {
            Some("sbf") => Ok(Self::Binary),
            Some("toml") => Ok(Self::Readable),
            _ => bail!("{} must end in .sbf or .toml", path.display()),
        }
    }

    fn read(self, path: &Path) -> Result<Project> {
        let project = match self {
            Self::Binary => sbf::decode(&fs::read(path)?)?,
            Self::Readable => readable::read(path)?,
        };

        Ok(project)
    }

    fn write(self, project: &Project, path: &Path) -> Result<Vec<PathBuf>> {
        match self {
            Self::Binary => fs::write(path, sbf::encode(project))?,
            Self::Readable => return Ok(readable::write(project, path)?),
        }

        Ok(vec![path.to_path_buf()])
    }
}

fn read_project(path: &Path) -> Result<Project> {
    ProjectFormat::from_path(path)?
        .read(path)
        .with_context(|| format!("reading {}", path.display()))
}

fn print_info(path: &Path) -> Result<()> {
    let project = read_project(path)?;
    let font = project.style.as_ref().and_then(|style| style.font.as_ref());

    if ProjectFormat::from_path(path)? == ProjectFormat::Binary {
        println!("version:     {}", sbf::read_version(&fs::read(path)?)?);
    }

    println!("name:        {}", project.name);
    println!("characters:  {}", project.text);

    if let Some(font) = font {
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
            let written = ProjectFormat::from_path(&output)?
                .write(&project, &output)
                .with_context(|| format!("writing {}", output.display()))?;

            for path in written {
                println!("wrote {}", path.display());
            }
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
