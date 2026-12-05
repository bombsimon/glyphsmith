//! Copying one glyph's nudges and source onto others.

use crate::sbf::{GlyphSource, Metric, Project};

/// A glyph's nudges and source, taken when copied so later edits to it don't carry over.
#[derive(Debug, Clone, PartialEq)]
pub struct GlyphSettings {
    pub letter: char,
    adjust_metric: Metric,
    source: Option<GlyphSource>,
}

impl GlyphSettings {
    pub fn of(project: &Project, letter: char) -> Self {
        let glyph = project.glyph(letter);

        Self {
            letter,
            // An entry without nudges has zeroed ones, as snowb writes them.
            adjust_metric: glyph
                .and_then(|glyph| glyph.adjust_metric)
                .unwrap_or_default(),
            source: glyph.and_then(|glyph| glyph.source.clone()),
        }
    }

    /// Gives `letter` these settings, returning whether it changed.
    ///
    /// A glyph drawing its own letter from another font makes `letter` draw its own too, while
    /// an icon is copied as it is.
    pub fn apply_to(&self, project: &mut Project, letter: char) -> bool {
        let draws_itself = self
            .source
            .as_ref()
            .is_some_and(|source| source.letter.chars().eq([self.letter]));
        let source = self.source.clone().map(|source| GlyphSource {
            letter: if draws_itself {
                letter.to_string()
            } else {
                source.letter
            },
            ..source
        });
        let glyph = project.glyph_mut(letter);
        let changed =
            glyph.adjust_metric.unwrap_or_default() != self.adjust_metric || glyph.source != source;
        glyph.adjust_metric = Some(self.adjust_metric);
        glyph.source = source;

        changed
    }

    /// Applies these settings to every character of `letters` the project includes, other than
    /// the copied one, returning how many changed.
    pub fn apply_to_all(&self, project: &mut Project, letters: &str) -> usize {
        let included: Vec<char> = crate::character::distinct(letters)
            .filter(|letter| *letter != self.letter && project.text.contains(*letter))
            .collect();

        included
            .into_iter()
            .filter(|letter| self.apply_to(project, *letter))
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::sample_project;

    fn nudge() -> Metric {
        Metric {
            x_advance: 1,
            x_offset: 2,
            y_offset: -3,
        }
    }

    #[test]
    fn copies_a_font_switch_so_each_glyph_draws_itself() {
        let mut project = sample_project();
        project.text = "!@#".to_owned();
        let glyph = project.glyph_mut('!');
        glyph.adjust_metric = Some(nudge());
        glyph.source = Some(GlyphSource {
            font_index: 1,
            letter: "!".to_owned(),
            rotation: 90,
            ..Default::default()
        });
        let settings = GlyphSettings::of(&project, '!');

        assert_eq!(settings.apply_to_all(&mut project, "@#$!"), 2);

        let pasted = project.glyph('#').unwrap();
        assert_eq!(pasted.adjust_metric, Some(nudge()));
        assert_eq!(pasted.source.as_ref().unwrap().letter, "#");
        assert_eq!(pasted.source.as_ref().unwrap().rotation, 90);
        assert!(project.glyph('$').is_none());
        assert_eq!(settings.apply_to_all(&mut project, "@#"), 0);
    }

    #[test]
    fn copies_an_icon_as_it_is_and_clears_what_the_copy_lacks() {
        let mut project = sample_project();
        project.text = "#%".to_owned();
        project.glyph_mut('#').source = Some(GlyphSource {
            letter: "\u{f54b}".to_owned(),
            ..Default::default()
        });
        project.glyph_mut('%').adjust_metric = Some(nudge());

        assert!(GlyphSettings::of(&project, '#').apply_to(&mut project, '%'));

        let pasted = project.glyph('%').unwrap();
        assert_eq!(pasted.source.as_ref().unwrap().letter, "\u{f54b}");
        assert_eq!(pasted.adjust_metric, Some(Metric::default()));
    }
}
