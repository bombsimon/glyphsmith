//! Saving a picture of the studio and quitting, to check its layout without a screen recorder.
//!
//! Set `GLYPHSMITH_SCREENSHOT` to the PNG to write, and `GLYPHSMITH_VIEW` to what to show,
//! like `export` or `settings`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui::{ColorImage, Context, ViewportCommand};

const SCREENSHOT_VARIABLE: &str = "GLYPHSMITH_SCREENSHOT";
/// Frames to wait first, so fonts are built and laid out.
const SETTLE_FRAMES: u32 = 40;

pub struct Screenshot {
    path: PathBuf,
    frames: u32,
    requested: bool,
    /// Set once the picture is saved, from wherever egui hands it over.
    saved: Arc<AtomicBool>,
}

impl Screenshot {
    /// A screenshot asked for in the environment, with the view to show for it.
    pub fn from_environment() -> Option<(Self, String)> {
        let path = std::env::var_os(SCREENSHOT_VARIABLE)?;
        let view = std::env::var("GLYPHSMITH_VIEW").unwrap_or_default();
        let screenshot = Self {
            path: PathBuf::from(path),
            frames: 0,
            requested: false,
            saved: Arc::new(AtomicBool::new(false)),
        };

        Some((screenshot, view))
    }

    /// A file of no saved state for the studio when a screenshot is asked for, since eframe
    /// saves panel sizes itself and a screenshot shouldn't change or depend on the user's.
    pub fn state_file() -> Option<PathBuf> {
        std::env::var_os(SCREENSHOT_VARIABLE)?;

        Some(fresh_file(
            &std::env::temp_dir().join("glyphsmith-screenshot.ron"),
        ))
    }

    /// Asks for the picture once the studio has settled, then quits once it's saved.
    pub fn update(&mut self, context: &Context) {
        context.request_repaint();
        self.frames += 1;

        if self.frames >= SETTLE_FRAMES && !self.requested {
            let path = self.path.clone();
            let saved = Arc::clone(&self.saved);
            context.request_screenshot(move |image| {
                save_png(&image, &path);
                saved.store(true, Ordering::Release);
            });
            self.requested = true;
        }

        if self.saved.load(Ordering::Acquire) {
            context.send_viewport_cmd(ViewportCommand::Close);
        }
    }
}

fn save_png(image: &ColorImage, path: &Path) {
    let size =
        tiny_skia::IntSize::from_wh(image.resolution()[0] as u32, image.resolution()[1] as u32);
    let bytes: Vec<u8> = image
        .pixels()
        .iter()
        .flat_map(|pixel| pixel.to_array())
        .collect();

    match size.and_then(|size| tiny_skia::Pixmap::from_vec(bytes, size)) {
        Some(pixmap) => {
            if let Err(error) = pixmap.save_png(path) {
                eprintln!("could not save {}: {error}", path.display());
            }
        }
        None => eprintln!("the screenshot had no pixels"),
    }
}

/// `file`, with what an earlier run left there removed.
fn fresh_file(file: &Path) -> PathBuf {
    // A file that's already gone, or can't be removed, still leaves the run working.
    let _ = std::fs::remove_file(file);

    file.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_each_screenshot_without_saved_state() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("state.ron");
        std::fs::write(&file, "()").unwrap();

        assert_eq!(fresh_file(&file), file);
        assert!(!file.exists());
    }
}
