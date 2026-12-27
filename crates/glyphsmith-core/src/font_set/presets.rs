//! Edits to the project around its fonts: where fonts go, screen presets, defaults and
//! glyph group names.

use super::{
    FontSetDocument, FontSetError, FontSettings, ImageFiles, Origin, Screens, SetFile, SetFont,
    font_key, font_table_mut, insert_at, invalid, remove_at, unlisted_value,
};

/// The size the defaults are shown at when they don't set one, as every font sets its own.
const SIZE_WITHOUT_DEFAULT: i32 = 32;

/// Top-level tables a new one is placed among, ahead of the fonts, as people write them.
const TABLES_BEFORE_FONTS: [&str; 2] = ["defaults", "screens"];

impl FontSetDocument {
    /// Writes `value` at `path` outside the fonts, like `["output"]` or
    /// `["screens", "large", "sizes"]`, or removes it there when it's `None`.
    pub fn set_project_value(
        &mut self,
        path: &[&str],
        value: Option<&toml::Value>,
    ) -> Result<(), FontSetError> {
        if path.first() == Some(&"fonts") {
            return Err(invalid("fonts are changed one at a time"));
        }

        self.change(|document| {
            let root = document.as_table_mut();

            match value {
                Some(value) => insert_at(root, path, value),
                None => remove_at(root, path),
            }

            place_new_tables(document);

            Ok(())
        })
    }

    /// Writes a font's value for `key` into `[defaults]`, for every font that doesn't set its
    /// own, and takes it out of that font.
    pub fn make_default(
        &mut self,
        index: usize,
        key: &str,
        value: &toml::Value,
    ) -> Result<(), FontSetError> {
        let name = self.set.fonts[index].name.clone();

        self.change(|document| {
            insert_at(document.as_table_mut(), &["defaults", key], value);
            remove_at(font_table_mut(document, &name)?, &[key]);
            place_new_tables(document);

            Ok(())
        })
    }

    /// `[defaults]` as a font of its own, to edit with the same controls as a font: what the
    /// defaults set is the font's own, and the rest Glyphsmith's defaults.
    pub fn defaults_font(&mut self) -> Result<SetFont, FontSetError> {
        let file: SetFile = toml::from_str(&self.text())?;
        let mut settings = file.defaults.clone();
        settings
            .entry("size")
            .or_insert(toml::Value::Integer(SIZE_WITHOUT_DEFAULT.into()));
        let typed: FontSettings = toml::Value::Table(settings.clone())
            .try_into()
            .map_err(|error| invalid(format!("defaults: {error}")))?;
        let screens = Screens {
            presets: &file.screens,
            catalog: &self.catalog,
        };
        let project = typed.into_project(
            "defaults",
            &self.folder,
            &file.output,
            &screens,
            &mut self.loader,
            &mut ImageFiles::default(),
        )?;

        Ok(SetFont {
            name: "defaults".to_owned(),
            project,
            settings,
            layers: vec![(Origin::Own, file.defaults)],
        })
    }

    /// Sets `key` in `[defaults]`, or removes it there when it's `None` or what a font has
    /// when nothing lists it.
    pub fn set_default(
        &mut self,
        key: &str,
        value: Option<&toml::Value>,
    ) -> Result<(), FontSetError> {
        let value = value.filter(|value| unlisted_value(&[key]).as_ref() != Some(*value));

        self.set_project_value(&["defaults", key], value)
    }

    /// Adds a screen preset designed for `design`, returning its name.
    pub fn add_screen_preset(&mut self, design: &str) -> Result<String, FontSetError> {
        let name = (1..)
            .map(|number| match number {
                1 => "screens".to_owned(),
                number => format!("screens_{number}"),
            })
            .find(|name| !self.set.screen_presets.contains_key(name))
            .unwrap_or_default();
        self.set_project_value(
            &["screens", &name, "design"],
            Some(&toml::Value::String(design.to_owned())),
        )?;

        Ok(name)
    }

    /// Gives a screen preset another name, returning the name it got, and points every font
    /// and preset using it at the new one.
    pub fn rename_screen_preset(
        &mut self,
        name: &str,
        new_name: &str,
    ) -> Result<String, FontSetError> {
        let key = font_key(new_name);

        if key == name {
            return Ok(key);
        }

        if key.is_empty() || self.set.screen_presets.contains_key(&key) {
            return Err(invalid(format!("there already is a preset named {key}")));
        }

        self.change(|document| {
            let screens = document
                .get_mut("screens")
                .and_then(toml_edit::Item::as_table_like_mut)
                .ok_or_else(|| invalid(format!("there is no screens.{name}")))?;
            let entries: Vec<(String, toml_edit::Item)> = screens
                .iter()
                .map(|(preset, item)| (preset.to_owned(), item.clone()))
                .collect();
            screens.clear();

            for (preset, mut item) in entries {
                rename_in_list(item.get_mut("include"), name, &key);
                let preset = if preset == name { key.clone() } else { preset };
                screens.insert(&preset, item);
            }

            let mut users: Vec<&mut toml_edit::Item> = Vec::new();

            if let Some(fonts) = document
                .get_mut("fonts")
                .and_then(toml_edit::Item::as_table_like_mut)
            {
                users.extend(fonts.iter_mut().map(|(_, font)| font));
            }

            for user in users {
                rename_screens_choice(user, name, &key);
            }

            if let Some(defaults) = document.get_mut("defaults") {
                rename_screens_choice(defaults, name, &key);
            }

            Ok(())
        })?;

        Ok(key)
    }

    /// Removes a screen preset no font or preset uses.
    pub fn remove_screen_preset(&mut self, name: &str) -> Result<(), FontSetError> {
        let users: Vec<String> = self
            .set
            .fonts
            .iter()
            .filter(|font| font.screens_preset() == Some(name))
            .map(|font| font.name.clone())
            .chain(
                self.set
                    .screen_presets
                    .iter()
                    .filter(|(_, preset)| preset.include.iter().any(|included| included == name))
                    .map(|(preset, _)| format!("screens.{preset}")),
            )
            .collect();

        if !users.is_empty() {
            return Err(invalid(format!(
                "{} uses screens.{name}, so it can't be removed",
                users.join(" and ")
            )));
        }

        self.set_project_value(&["screens", name], None)
    }

    /// Gives one of a font's own glyph groups another name, returning the name it got.
    ///
    /// The group keeps applying in the same order, and to the same characters. Fonts extending
    /// this one follow, so what they change of the group still changes it.
    pub fn rename_glyph_group(
        &mut self,
        index: usize,
        name: &str,
        new_name: &str,
    ) -> Result<String, FontSetError> {
        let font = &self.set.fonts[index];
        let key = new_name.trim().to_owned();

        if key == name {
            return Ok(key);
        }

        if key.is_empty() || font.glyph_groups().contains(&key) {
            return Err(invalid(format!(
                "there already is a glyph group named {key}"
            )));
        }

        if font.inherited(&["glyphs", name]).is_some() {
            return Err(invalid(format!(
                "the {name} group comes from another font, so it's renamed there"
            )));
        }

        let characters = super::group_characters(
            name,
            font.own_value(&["glyphs", name])
                .and_then(toml::Value::as_table)
                .ok_or_else(|| invalid(format!("there is no glyph group named {name}")))?,
        );
        let font_name = font.name.clone();
        let extending = self.extending(&font_name);

        self.change(|document| {
            for name_of_font in std::iter::once(&font_name).chain(&extending) {
                let Some(glyphs) = font_table_mut(document, name_of_font)?
                    .get_mut("glyphs")
                    .and_then(toml_edit::Item::as_table_like_mut)
                else {
                    continue;
                };
                // Only the group itself needs its characters spelled out, variants take them.
                let characters: String = characters.iter().collect();
                let characters = (*name_of_font == font_name).then_some(characters.as_str());
                rename_group(glyphs, name, &key, characters);
            }

            Ok(())
        })?;

        Ok(key)
    }

    /// The fonts that extend `name`, directly or through others.
    fn extending(&self, name: &str) -> Vec<String> {
        let mut found: Vec<String> = Vec::new();
        let mut bases = vec![name.to_owned()];

        while let Some(base) = bases.pop() {
            for font in &self.set.fonts {
                let extends_base = font.own_value(&["extends"]).and_then(toml::Value::as_str)
                    == Some(base.as_str());

                if extends_base && !found.contains(&font.name) {
                    found.push(font.name.clone());
                    bases.push(font.name.clone());
                }
            }
        }

        found
    }
}

impl super::SetFont {
    /// The preset the font picks with `screens`, written either way.
    pub fn screens_preset(&self) -> Option<&str> {
        match self.value(&["screens"])? {
            toml::Value::String(preset) => Some(preset),
            toml::Value::Table(choice) => choice.get("use").and_then(toml::Value::as_str),
            _ => None,
        }
    }
}

/// Renames a glyph group in place, so groups keep applying in the same order.
///
/// `characters` is written into the group when it doesn't list its own, since a group named
/// after one character covers it without saying so.
fn rename_group(
    glyphs: &mut dyn toml_edit::TableLike,
    name: &str,
    new_name: &str,
    characters: Option<&str>,
) {
    let entries: Vec<(String, toml_edit::Item)> = glyphs
        .iter()
        .map(|(group, item)| (group.to_owned(), item.clone()))
        .collect();
    glyphs.clear();

    for (group, mut item) in entries {
        if group != name {
            glyphs.insert(&group, item);

            continue;
        }

        if let Some(characters) = characters
            && let Some(table) = item.as_table_like_mut()
            && !table.contains_key("characters")
        {
            table.insert("characters", toml_edit::value(characters));
        }

        glyphs.insert(new_name, item);
    }
}

/// Points a font's or the defaults' `screens` at a renamed preset.
fn rename_screens_choice(item: &mut toml_edit::Item, name: &str, new_name: &str) {
    let Some(screens) = item.get_mut("screens") else {
        return;
    };

    if screens.as_str() == Some(name) {
        *screens = toml_edit::value(new_name);
    } else if let Some(choice) = screens.as_table_like_mut()
        && let Some(preset) = choice.get_mut("use")
        && preset.as_str() == Some(name)
    {
        *preset = toml_edit::value(new_name);
    }
}

fn rename_in_list(item: Option<&mut toml_edit::Item>, name: &str, new_name: &str) {
    let Some(list) = item.and_then(toml_edit::Item::as_array_mut) else {
        return;
    };

    for value in list.iter_mut() {
        if value.as_str() == Some(name) {
            *value = new_name.into();
        }
    }
}

/// Puts tables just made for defaults and presets ahead of the fonts, rather than after the
/// face's preview at the end of the file.
fn place_new_tables(document: &mut toml_edit::DocumentMut) {
    let first_font = document
        .get("fonts")
        .and_then(toml_edit::Item::as_table)
        .into_iter()
        .flat_map(|fonts| fonts.iter())
        .filter_map(|(_, font)| font.as_table().and_then(toml_edit::Table::position))
        .min();
    let Some(first_font) = first_font else {
        return;
    };
    let mut new_tables = 0;

    for key in TABLES_BEFORE_FONTS {
        if let Some(item) = document.get_mut(key) {
            for_each_table(item, &mut |table| {
                if table.position().is_none() {
                    new_tables += 1;
                }
            });
        }
    }

    if new_tables == 0 {
        return;
    }

    for (_, item) in document.as_table_mut().iter_mut() {
        for_each_table(item, &mut |table| {
            if let Some(position) = table.position()
                && position >= first_font
            {
                table.set_position(Some(position + new_tables));
            }
        });
    }

    let mut next = first_font;

    for key in TABLES_BEFORE_FONTS {
        if let Some(item) = document.get_mut(key) {
            for_each_table(item, &mut |table| {
                if table.position().is_none() {
                    table.set_position(Some(next));
                    next += 1;
                }
            });
        }
    }
}

fn for_each_table(item: &mut toml_edit::Item, visit: &mut dyn FnMut(&mut toml_edit::Table)) {
    match item {
        toml_edit::Item::Table(table) => {
            visit(table);

            for (_, child) in table.iter_mut() {
                for_each_table(child, visit);
            }
        }
        toml_edit::Item::ArrayOfTables(tables) => {
            for table in tables.iter_mut() {
                visit(table);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::DeviceCatalog;
    use crate::font_set::Origin;
    use crate::font_set::tests::{SET, examples};

    fn document() -> FontSetDocument {
        FontSetDocument::from_text(SET, examples(), &DeviceCatalog::default()).unwrap()
    }

    fn string(text: &str) -> Option<toml::Value> {
        Some(toml::Value::String(text.to_owned()))
    }

    #[test]
    fn writes_project_values_and_defaults_ahead_of_the_fonts() {
        let mut document = document();

        document
            .set_project_value(&["output"], string("fonts").as_ref())
            .unwrap();
        document
            .make_default(0, "size", &toml::Value::Integer(24))
            .unwrap();
        let text = document.text();

        assert_eq!(document.set().output, "fonts");
        assert!(text.contains("output = \"fonts\""));
        assert!(text.find("size = 24") < text.find("[fonts.date]"), "{text}");
        assert_eq!(document.set().fonts[0].origin(&["size"]), Origin::Defaults);

        document
            .set_project_value(&["defaults", "spacing"], None)
            .unwrap();

        assert!(!document.text().contains("spacing"));
        // Every font would lose its size with the defaults.
        assert!(document.set_project_value(&["defaults"], None).is_err());
        assert!(
            document
                .set_project_value(&["fonts", "date"], None)
                .is_err()
        );
    }

    #[test]
    fn edits_the_defaults_like_a_font() {
        let mut document = document();
        let defaults = document.defaults_font().unwrap();

        assert_eq!(defaults.origin(&["spacing"]), Origin::Own);
        assert_eq!(defaults.origin(&["color"]), Origin::Unlisted);
        assert_eq!(defaults.project.layout.unwrap().spacing, 2);

        document
            .set_default("color", Some(&toml::Value::String("#ff0000".to_owned())))
            .unwrap();
        document
            .set_default("padding", Some(&toml::Value::Integer(0)))
            .unwrap();
        let text = document.text();

        assert!(text.contains("color = \"#ff0000\""), "{text}");
        assert!(!text.contains("padding"), "{text}");
        assert_eq!(
            document.defaults_font().unwrap().origin(&["color"]),
            Origin::Own
        );
    }

    #[test]
    fn adds_renames_and_removes_screen_presets() {
        let mut document = document();

        let added = document.add_screen_preset("round-260x260").unwrap();
        let text = document.text();

        assert_eq!(added, "screens");
        assert!(
            text.find("[screens.screens]") < text.find("[fonts.date]"),
            "{text}"
        );

        document
            .set_project_value(
                &["screens", "screens", "include"],
                Some(&toml::Value::Array(vec![toml::Value::String(
                    "small".to_owned(),
                )])),
            )
            .unwrap();
        assert_eq!(
            document.rename_screen_preset("small", "Tiny").unwrap(),
            "tiny"
        );

        let set = document.set();
        let small = set
            .fonts
            .iter()
            .find(|font| font.name == "date_small")
            .unwrap();

        assert_eq!(small.screens_preset(), Some("tiny"));
        assert_eq!(set.screen_presets["screens"].include, ["tiny"]);

        let refused = document
            .remove_screen_preset("tiny")
            .unwrap_err()
            .to_string();

        assert!(
            refused.contains("date_small and screens.screens"),
            "{refused}"
        );

        document.remove_screen_preset("screens").unwrap();

        assert!(!document.set().screen_presets.contains_key("screens"));
    }

    #[test]
    fn keeps_the_file_when_an_edit_breaks_it() {
        let mut document = document();
        let before = document.text();

        assert!(document.add_screen_preset("not-a-screen").is_err());
        assert!(
            document
                .set_font_value(0, &["extends"], string("date_large"))
                .is_err()
        );
        assert_eq!(document.text(), before);
    }

    #[test]
    fn renames_glyph_groups_keeping_their_characters() {
        let mut document = document();

        assert_eq!(
            document.rename_glyph_group(0, "colon", "dots").unwrap(),
            "dots"
        );
        assert_eq!(document.set().fonts[0].glyph_groups(), ["dots"]);
        assert_eq!(
            document.set().fonts[1].glyph_group_of(':').unwrap().0,
            "dots"
        );
        // The variant changing the group follows it.
        assert!(document.text().contains("glyphs.dots.y_offset = 3"));

        let refused = document.rename_glyph_group(2, "dots", "colon").unwrap_err();

        assert!(refused.to_string().contains("comes from another font"));
    }
}
