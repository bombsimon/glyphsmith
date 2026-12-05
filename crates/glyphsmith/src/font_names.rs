//! The names of a project's fonts, read from the fonts only when they change.

use glyphsmith_core::sbf::{FontResource, Project};

/// Reading a name parses the font, too slow to repeat on every frame.
#[derive(Default)]
pub struct FontNames {
    /// Holding the fonts keeps their memory from being reused, so the same address is the same font.
    fonts: Vec<FontResource>,
    names: Vec<String>,
}

impl FontNames {
    pub fn of(&mut self, project: &Project) -> &[String] {
        let fonts = project.font().map_or(&[][..], |font| font.fonts.as_slice());
        let unchanged = fonts.len() == self.fonts.len()
            && fonts.iter().zip(&self.fonts).all(|(resource, known)| {
                resource.font.as_ptr() == known.font.as_ptr()
                    && resource.font.len() == known.font.len()
                    && resource.source == known.source
            });

        if !unchanged {
            self.fonts = fonts.to_vec();
            self.names = self.fonts.iter().map(Self::name).collect();
        }

        &self.names
    }

    fn name(font: &FontResource) -> String {
        if font.is_missing() {
            format!("{} (missing)", font.name())
        } else {
            font.name()
        }
    }
}
