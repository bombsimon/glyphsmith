//! The names of a project's font files, read from the files only when they change.

use bytes::Bytes;
use glyphsmith_core::render::font_file_name;
use glyphsmith_core::sbf::Project;

/// Reading a name parses the font, too slow to repeat on every frame.
#[derive(Default)]
pub struct FontNames {
    /// Holding the fonts keeps their memory from being reused, so the same address is the same font.
    fonts: Vec<Bytes>,
    names: Vec<String>,
}

impl FontNames {
    pub fn of(&mut self, project: &Project) -> &[String] {
        let fonts = project.font().map_or(&[][..], |font| font.fonts.as_slice());
        let unchanged = fonts.len() == self.fonts.len()
            && fonts.iter().zip(&self.fonts).all(|(resource, known)| {
                resource.font.as_ptr() == known.as_ptr() && resource.font.len() == known.len()
            });

        if !unchanged {
            self.fonts = fonts.iter().map(|resource| resource.font.clone()).collect();
            self.names = self.fonts.iter().map(|font| font_file_name(font)).collect();
        }

        &self.names
    }
}
