//! Images a project file names, like a fill's pattern, kept with what was read from them.
//!
//! A built project holds an image's bytes, as snowb does, so writing its settings back needs
//! the file those bytes came from.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use tiny_skia::Pixmap;

use super::{FontSetError, invalid};

/// The signature every PNG file starts with.
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImageFiles {
    /// Bytes by the name the file gives them, relative to its folder.
    files: BTreeMap<String, Vec<u8>>,
}

impl ImageFiles {
    /// Reads the PNG `name` in `folder`, remembering it, or says why `field` can't use it.
    pub fn read(
        &mut self,
        folder: &Path,
        name: &str,
        field: &str,
    ) -> Result<Vec<u8>, FontSetError> {
        let bytes = fs::read(folder.join(name))
            .map_err(|error| invalid(format!("{field} {name} can't be read: {error}")))?;

        if Pixmap::decode_png(&bytes).is_err() {
            return Err(invalid(format!("{field} {name} isn't a PNG image")));
        }

        self.files.insert(name.to_owned(), bytes.clone());

        Ok(bytes)
    }

    /// The name of a file read with these bytes.
    pub fn name_of(&self, bytes: &[u8]) -> Option<&str> {
        self.files
            .iter()
            .find(|(_, file)| file.as_slice() == bytes)
            .map(|(name, _)| name.as_str())
    }

    /// Writes bytes no file holds yet, like an image from a snowb file, into `folder` under
    /// an unused name starting with `stem`, and returns that name.
    pub fn write_new(
        &mut self,
        folder: &Path,
        stem: &str,
        bytes: &[u8],
    ) -> Result<String, FontSetError> {
        if let Some(name) = self.name_of(bytes) {
            return Ok(name.to_owned());
        }

        let name = (1..)
            .map(|number| match number {
                1 => format!("{stem}.png"),
                number => format!("{stem}-{number}.png"),
            })
            .find(|name| !self.files.contains_key(name) && !folder.join(name).exists())
            .expect("some numbered name is unused");
        fs::write(folder.join(&name), bytes)?;
        self.files.insert(name.clone(), bytes.to_vec());

        Ok(name)
    }

    /// Whether the bytes are a PNG, the only images a project file can name.
    pub fn is_png(bytes: &[u8]) -> bool {
        bytes.starts_with(PNG_SIGNATURE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png() -> Vec<u8> {
        Pixmap::new(2, 2).unwrap().encode_png().unwrap()
    }

    #[test]
    fn finds_the_file_bytes_were_read_from() {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("wood.png"), png()).unwrap();
        let mut images = ImageFiles::default();

        let bytes = images
            .read(folder.path(), "wood.png", "pattern.image")
            .unwrap();

        assert_eq!(images.name_of(&bytes), Some("wood.png"));
        assert_eq!(images.name_of(b"other"), None);
        assert!(
            images
                .read(folder.path(), "missing.png", "pattern.image")
                .unwrap_err()
                .to_string()
                .contains("pattern.image missing.png can't be read")
        );
    }

    #[test]
    fn writes_new_images_under_unused_names() {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("clock-pattern.png"), b"taken").unwrap();
        let mut images = ImageFiles::default();
        let mut other = png();
        other.push(0);

        let name = images
            .write_new(folder.path(), "clock-pattern", &png())
            .unwrap();
        let again = images
            .write_new(folder.path(), "clock-pattern", &png())
            .unwrap();
        let second = images
            .write_new(folder.path(), "clock-pattern", &other)
            .unwrap();

        assert_eq!(
            (name.as_str(), again.as_str()),
            ("clock-pattern-2.png", "clock-pattern-2.png")
        );
        assert_eq!(second, "clock-pattern-3.png");
        assert_eq!(fs::read(folder.path().join(&name)).unwrap(), png());
        assert!(ImageFiles::is_png(&png()) && !ImageFiles::is_png(b"GIF89a"));
    }
}
