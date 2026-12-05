//! The names and variation axes of a project's fonts, read from the fonts only when they change.

use glyphsmith_core::render::{FontAxis, variation_axes};
use glyphsmith_core::sbf::{FontResource, Project};

/// Reading a name parses the font, too slow to repeat on every frame.
#[derive(Default)]
pub struct FontNames {
    /// Holding the fonts keeps their memory from being reused, so the same address is the same font.
    fonts: Vec<FontResource>,
    names: Vec<String>,
    axes: Vec<FontAxis>,
}

impl FontNames {
    /// Reads the names and axes again when the project's fonts changed.
    pub fn refresh(&mut self, project: &Project) {
        let fonts = project.font().map_or(&[][..], |font| font.fonts.as_slice());
        let unchanged = fonts.len() == self.fonts.len()
            && fonts.iter().zip(&self.fonts).all(|(resource, known)| {
                resource.font.as_ptr() == known.font.as_ptr()
                    && resource.font.len() == known.font.len()
                    && resource.source == known.source
            });

        if unchanged {
            return;
        }

        self.fonts = fonts.to_vec();
        self.names = self.fonts.iter().map(Self::name).collect();
        self.axes = Vec::new();

        // The settings apply to every font, so an axis shared by several is listed once.
        for axis in self
            .fonts
            .iter()
            .flat_map(|font| variation_axes(&font.font))
        {
            if !self.axes.iter().any(|known| known.tag == axis.tag) {
                self.axes.push(axis);
            }
        }
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// The axes the variable fonts among them can be set along.
    pub fn axes(&self) -> &[FontAxis] {
        &self.axes
    }

    fn name(font: &FontResource) -> String {
        if font.is_missing() {
            format!("{} (missing)", font.name())
        } else {
            font.name()
        }
    }
}
