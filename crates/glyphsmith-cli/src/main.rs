use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use glyphsmith_core::device::{DeviceCatalog, DeviceSource};
use glyphsmith_core::export::{self, Export, ExportMode, OutputExport};
use glyphsmith_core::font_set::{FontSet, import, output_id};
use glyphsmith_core::screen_scale::reference_screen;

/// Build bitmap fonts for Garmin watches, game engines and the Playdate from a Glyphsmith
/// project.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Build every font of a project, for every screen it lists.
    Build {
        project: PathBuf,
        /// Write nothing and fail when the built fonts on disk are out of date, as in CI.
        #[arg(long)]
        check: bool,
    },
    /// List a project's fonts, the ids they're loaded under and the screens they're built for.
    Info { project: PathBuf },
    /// Make a project with a font for each snowb `.sbf` or BMFont `.fnt` file.
    Import {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// The project to write, which mustn't exist yet.
        #[arg(long, short)]
        output: PathBuf,
    },
    /// Write each font of a project as a snowb `.sbf` at its design size.
    Export {
        project: PathBuf,
        /// The folder to write `<font>.sbf` files into.
        #[arg(long, short)]
        output: PathBuf,
    },
}

fn read(path: &Path) -> Result<FontSet> {
    let catalog = DeviceCatalog::from_source(&DeviceSource::InstalledSdk);

    FontSet::read(path, &catalog).with_context(|| format!("reading {}", path.display()))
}

fn build(path: &Path) -> Result<()> {
    for font in read(path)?.export()? {
        for warning in &font.warnings {
            eprintln!("warning: {}: {warning}", font.name);
        }

        for output in &font.outputs {
            print_output_export(output);
        }
    }

    Ok(())
}

/// Builds without writing and fails when any file on disk differs from what a build writes.
fn check(path: &Path) -> Result<()> {
    let mut out_of_date = Vec::new();

    for font in read(path)?.export_with(ExportMode::Check)? {
        for output in &font.outputs {
            let exports = std::iter::once(&output.export)
                .chain(output.screens.iter().map(|screen| &screen.export));
            out_of_date.extend(exports.flat_map(|export| export.written.iter().cloned()));
        }
    }

    out_of_date.sort();
    out_of_date.dedup();

    for path in &out_of_date {
        println!("out of date: {}", path.display());
    }

    match out_of_date.len() {
        0 => {
            println!("every font is up to date");

            Ok(())
        }
        count => bail!("{count} files are out of date, run gsmith build to update them"),
    }
}

fn info(path: &Path) -> Result<()> {
    let set = read(path)?;

    for font in &set.fonts {
        let project = &font.project;
        let ids: Vec<String> = project.export_outputs.iter().map(output_id).collect();
        let size = project.font().map_or(0, |font| font.size);
        let design = reference_screen(project)
            .map_or_else(|| "any screen".to_owned(), |screen| screen.size_label());

        println!(
            "{}: {} at {size}px for {design}, {} other sizes, {} characters",
            font.name,
            ids.join(" and "),
            project.export_screens.len(),
            project.characters().count()
        );
    }

    for problem in &set.problems {
        eprintln!("problem: {problem}");
    }

    Ok(())
}

fn import(files: &[PathBuf], output: &Path) -> Result<()> {
    if output.exists() {
        bail!("{} already exists", output.display());
    }

    let folder = output.parent().unwrap_or(Path::new(""));
    let imported = import::import(files, folder)?;

    for dropped in &imported.dropped {
        eprintln!("left out: {dropped}");
    }

    fs::write(output, &imported.text).with_context(|| format!("writing {}", output.display()))?;
    println!("wrote {}", output.display());

    Ok(())
}

fn export_snowb(path: &Path, output: &Path) -> Result<()> {
    print_written(&read(path)?.export_snowb(output)?);

    Ok(())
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

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Build {
            project,
            check: false,
        } => build(&project),
        Command::Build {
            project,
            check: true,
        } => check(&project),
        Command::Info { project } => info(&project),
        Command::Import { files, output } => import(&files, &output),
        Command::Export { project, output } => export_snowb(&project, &output),
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn declares_its_arguments_consistently() {
        Cli::command().debug_assert();
    }
}
