//! The app's commands, offered in the native menu bar on macOS and in toolbar menus elsewhere.

use eframe::egui::{self, Key, KeyboardShortcut, Modifiers, ThemePreference, Ui};

use crate::recent_projects::MAX_RECENT;
use crate::theme::{self, Icon};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    New,
    Open,
    /// Opens the recent project at this place in the list.
    OpenRecent(usize),
    ClearRecent,
    Save,
    SaveAs,
    /// Makes a project from snowb `.sbf` and BMFont `.fnt` files.
    Import,
    Export,
    /// What every font shares: the format, output folder, screen presets and defaults.
    ProjectSettings,
    /// Writes each font as a snowb `.sbf`.
    ExportSnowb,
    Undo,
    Redo,
    ZoomIn,
    ZoomOut,
    ActualSize,
    ZoomToFit,
    Appearance(ThemePreference),
    InstallCommandLineTool,
    Quit,
}

impl Command {
    const FILE: [Self; 8] = [
        Self::New,
        Self::Open,
        Self::Save,
        Self::SaveAs,
        Self::ProjectSettings,
        Self::Import,
        Self::Export,
        Self::ExportSnowb,
    ];
    const EDIT: [Self; 2] = [Self::Undo, Self::Redo];
    const VIEW: [Self; 4] = [
        Self::ZoomIn,
        Self::ZoomOut,
        Self::ActualSize,
        Self::ZoomToFit,
    ];
    const APPEARANCES: [Self; 3] = [
        Self::Appearance(ThemePreference::System),
        Self::Appearance(ThemePreference::Light),
        Self::Appearance(ThemePreference::Dark),
    ];

    fn all() -> impl Iterator<Item = Self> {
        Self::FILE
            .into_iter()
            .chain((0..MAX_RECENT).map(Self::OpenRecent))
            .chain([Self::ClearRecent])
            .chain(Self::EDIT)
            .chain(Self::VIEW)
            .chain(Self::APPEARANCES)
            .chain([Self::InstallCommandLineTool, Self::Quit])
    }

    fn label(self) -> &'static str {
        match self {
            Self::New => "New",
            Self::Open => "Open…",
            Self::OpenRecent(_) => "Open Recent",
            Self::ClearRecent => "Clear Menu",
            Self::Save => "Save",
            Self::SaveAs => "Save As…",
            Self::Import => "Import snowb or BMFont Files…",
            Self::Export => "Export",
            Self::ProjectSettings => "Project Settings…",
            Self::ExportSnowb => "Export as snowb Projects…",
            Self::Undo => "Undo",
            Self::Redo => "Redo",
            Self::ZoomIn => "Zoom In",
            Self::ZoomOut => "Zoom Out",
            Self::ActualSize => "Actual Size",
            Self::ZoomToFit => "Zoom to Fit",
            Self::Appearance(ThemePreference::System) => "System",
            Self::Appearance(ThemePreference::Light) => "Light",
            Self::Appearance(ThemePreference::Dark) => "Dark",
            Self::InstallCommandLineTool => "Install Command Line Tool…",
            Self::Quit => "Quit Glyphsmith",
        }
    }

    /// The same shortcuts as other document apps, such as Preview for zooming.
    fn shortcut(self) -> Option<KeyboardShortcut> {
        let command = Modifiers::COMMAND;
        let (modifiers, key) = match self {
            Self::New => (command, Key::N),
            Self::Open => (command, Key::O),
            Self::Save => (command, Key::S),
            Self::SaveAs => (command | Modifiers::SHIFT, Key::S),
            Self::Export => (command, Key::E),
            Self::Undo => (command, Key::Z),
            Self::Redo => (command | Modifiers::SHIFT, Key::Z),
            Self::ZoomIn => (command, Key::Equals),
            Self::ZoomOut => (command, Key::Minus),
            Self::ActualSize => (command, Key::Num0),
            Self::ZoomToFit => (command, Key::Num9),
            Self::Quit => (command, Key::Q),
            Self::OpenRecent(_)
            | Self::ClearRecent
            | Self::Import
            | Self::ProjectSettings
            | Self::ExportSnowb
            | Self::Appearance(_)
            | Self::InstallCommandLineTool => {
                return None;
            }
        };

        Some(KeyboardShortcut::new(modifiers, key))
    }

    /// The command with its shortcut, for the tooltip of a button running it.
    fn hint(self, context: &egui::Context) -> String {
        match self.shortcut() {
            Some(shortcut) => format!("{} ({})", self.label(), context.format_shortcut(&shortcut)),
            None => self.label().to_owned(),
        }
    }

    #[cfg(any(test, target_os = "macos"))]
    fn id(self) -> String {
        format!("{self:?}")
    }

    #[cfg(any(test, target_os = "macos"))]
    fn from_id(id: &str) -> Option<Self> {
        Self::all().find(|command| command.id() == id)
    }
}

/// Which of undo and redo have something to do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UndoState {
    pub can_undo: bool,
    pub can_redo: bool,
}

impl UndoState {
    fn allows(self, command: Command) -> bool {
        match command {
            Command::Undo => self.can_undo,
            Command::Redo => self.can_redo,
            _ => true,
        }
    }
}

/// Hands an undo or redo to the text field being typed in, which the macOS menu bar takes the
/// shortcut from. Returns whether there was one.
pub fn pass_to_text_field(context: &egui::Context, command: Command) -> bool {
    let Some(shortcut) = command.shortcut().filter(|_| context.text_edit_focused()) else {
        return false;
    };

    context.input_mut(|input| {
        input.events.push(egui::Event::Key {
            key: shortcut.logical_key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: shortcut.modifiers,
        });
    });

    true
}

/// Where commands come from: menu choices and, where egui sees them, keyboard shortcuts.
pub struct Menu {
    #[cfg(target_os = "macos")]
    native: native::NativeMenu,
}

impl Menu {
    pub fn install(context: &egui::Context) -> Self {
        // These shortcuts zoom the device instead of the whole interface.
        context.options_mut(|options| options.zoom_with_keyboard = false);

        Self {
            #[cfg(target_os = "macos")]
            native: native::NativeMenu::install(context),
        }
    }

    /// Commands chosen since the last frame.
    pub fn take_commands(&self, ui: &Ui) -> Vec<Command> {
        #[cfg(target_os = "macos")]
        {
            // The menu bar handles the shortcuts before egui sees them.
            let _ = ui;

            self.native.take_commands()
        }

        #[cfg(not(target_os = "macos"))]
        {
            let typing = ui.ctx().text_edit_focused();

            ui.input_mut(|input| Self::take_shortcuts(input, typing))
        }
    }

    /// Commands whose shortcuts were pressed. While `typing`, undo and redo are left for the
    /// text field.
    #[cfg(any(test, not(target_os = "macos")))]
    fn take_shortcuts(input: &mut egui::InputState, typing: bool) -> Vec<Command> {
        let mut commands: Vec<(Command, KeyboardShortcut)> = Command::all()
            .filter(|command| !(typing && Command::EDIT.contains(command)))
            .filter_map(|command| Some((command, command.shortcut()?)))
            .collect();

        if !typing {
            // What Windows apps redo with.
            let redo = KeyboardShortcut::new(Modifiers::COMMAND, Key::Y);
            commands.push((Command::Redo, redo));
        }

        // A shortcut without Shift also matches when Shift is held, so those with it go first.
        commands.sort_by_key(|(_, shortcut)| !shortcut.modifiers.shift);

        commands
            .into_iter()
            .filter(|(_, shortcut)| input.consume_shortcut(shortcut))
            .map(|(command, _)| command)
            .collect()
    }

    /// Greys out undo and redo in the menu bar when there is nothing to do.
    pub fn show_undo_state(&mut self, state: UndoState) {
        #[cfg(target_os = "macos")]
        self.native.show_undo_state(state);

        #[cfg(not(target_os = "macos"))]
        let _ = state;
    }

    /// Lists the recent projects in the menu bar.
    pub fn show_recent(&self, labels: &[String]) {
        #[cfg(target_os = "macos")]
        self.native.show_recent(labels);

        #[cfg(not(target_os = "macos"))]
        let _ = labels;
    }

    /// Marks the chosen appearance in the menu bar.
    pub fn show_appearance(&self, appearance: ThemePreference) {
        #[cfg(target_os = "macos")]
        self.native.show_appearance(appearance);

        #[cfg(not(target_os = "macos"))]
        let _ = appearance;
    }

    /// Menus in the toolbar, for platforms without a menu bar of their own.
    pub fn toolbar_button(
        ui: &mut Ui,
        appearance: ThemePreference,
        undo_state: UndoState,
        recent: &[String],
    ) -> Option<Command> {
        if cfg!(target_os = "macos") {
            return None;
        }

        let mut chosen = None;

        theme::menu_button(ui, "File", |ui| {
            for command in Command::FILE {
                if Self::menu_item(ui, command) {
                    chosen = Some(command);
                }

                if command == Command::Open {
                    ui.add_enabled_ui(!recent.is_empty(), |ui| {
                        chosen = chosen.or(Self::recent_menu(ui, recent));
                    });
                }
            }

            ui.separator();

            if Self::menu_item(ui, Command::InstallCommandLineTool) {
                chosen = Some(Command::InstallCommandLineTool);
            }

            ui.separator();

            if Self::menu_item(ui, Command::Quit) {
                chosen = Some(Command::Quit);
            }
        });
        theme::menu_button(ui, "Edit", |ui| {
            for command in Command::EDIT {
                ui.add_enabled_ui(undo_state.allows(command), |ui| {
                    if Self::menu_item(ui, command) {
                        chosen = Some(command);
                    }
                });
            }
        });
        theme::menu_button(ui, "View", |ui| {
            for command in Command::VIEW {
                if Self::menu_item(ui, command) {
                    chosen = Some(command);
                }
            }

            ui.separator();
            theme::submenu_button(ui, "Appearance", |ui| {
                for command in Command::APPEARANCES {
                    let selected = command == Command::Appearance(appearance);

                    if ui.radio(selected, command.label()).clicked() {
                        chosen = Some(command);
                    }
                }
            });
        });

        chosen
    }

    fn recent_menu(ui: &mut Ui, recent: &[String]) -> Option<Command> {
        let mut chosen = None;

        theme::submenu_button(ui, "Open Recent", |ui| {
            for (index, label) in recent.iter().enumerate() {
                if ui.button(label).clicked() {
                    chosen = Some(Command::OpenRecent(index));
                }
            }

            ui.separator();

            if Self::menu_item(ui, Command::ClearRecent) {
                chosen = Some(Command::ClearRecent);
            }
        });

        chosen
    }

    /// Save, undo and redo as buttons, greyed out when there is nothing for them to do.
    pub fn document_buttons(ui: &mut Ui, can_save: bool, undo_state: UndoState) -> Option<Command> {
        let mut chosen = None;

        for (command, icon, enabled) in [
            (Command::Save, Icon::Save, can_save),
            (Command::Undo, Icon::Undo, undo_state.can_undo),
            (Command::Redo, Icon::Redo, undo_state.can_redo),
        ] {
            let hint = command.hint(ui.ctx());
            let button = ui
                .add_enabled_ui(enabled, |ui| {
                    theme::painted_button(ui, icon, command.label())
                })
                .inner
                .on_hover_text(&hint)
                .on_disabled_hover_text(&hint);

            if button.clicked() {
                chosen = Some(command);
            }
        }

        chosen
    }

    fn menu_item(ui: &mut Ui, command: Command) -> bool {
        let button = egui::Button::new(command.label());
        let button = match command.shortcut() {
            Some(shortcut) => button.shortcut_text(ui.ctx().format_shortcut(&shortcut)),
            None => button,
        };

        ui.add(button).clicked()
    }
}

#[cfg(target_os = "macos")]
mod native {
    use std::sync::Arc;
    use std::sync::mpsc::{Receiver, channel};

    use eframe::egui::{self, Key, KeyboardShortcut, ThemePreference};
    use muda::accelerator::{Accelerator, Code, Modifiers};
    use muda::{AboutMetadata, CheckMenuItem, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};

    use super::{Command, UndoState};

    pub struct NativeMenu {
        /// The menu bar only lives as long as this does.
        _menu: muda::Menu,
        appearance_items: Vec<(Command, CheckMenuItem)>,
        edit_items: [(Command, MenuItem); 2],
        shown_undo_state: UndoState,
        recent: Submenu,
        commands: Receiver<Command>,
    }

    impl NativeMenu {
        pub fn install(context: &egui::Context) -> Self {
            let appearance_items: Vec<_> = Command::APPEARANCES
                .into_iter()
                .map(|command| {
                    let item =
                        CheckMenuItem::with_id(command.id(), command.label(), true, false, None);

                    (command, item)
                })
                .collect();
            let shown_undo_state = UndoState::default();
            let edit_items = Command::EDIT.map(|command| {
                let item = Self::item(command);
                item.set_enabled(shown_undo_state.allows(command));

                (command, item)
            });
            let recent = Submenu::new("Open Recent", false);
            let menu = Self::build(&appearance_items, &edit_items, &recent)
                .expect("the menu bar is built from fixed items");
            menu.init_for_nsapp();

            let (sender, commands) = channel();
            let context = context.clone();
            MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
                if let Some(command) = Command::from_id(event.id().as_ref()) {
                    let _ = sender.send(command);
                    // The window may be idle and not drawing frames.
                    context.request_repaint();
                }
            })));

            Self {
                _menu: menu,
                appearance_items,
                edit_items,
                shown_undo_state,
                recent,
                commands,
            }
        }

        pub fn take_commands(&self) -> Vec<Command> {
            self.commands.try_iter().collect()
        }

        /// Checks only the chosen appearance, since clicking a check item toggles it on its own.
        pub fn show_appearance(&self, appearance: ThemePreference) {
            for (command, item) in &self.appearance_items {
                item.set_checked(*command == Command::Appearance(appearance));
            }
        }

        pub fn show_undo_state(&mut self, state: UndoState) {
            if state == self.shown_undo_state {
                return;
            }

            for (command, item) in &self.edit_items {
                item.set_enabled(state.allows(*command));
            }

            self.shown_undo_state = state;
        }

        pub fn show_recent(&self, labels: &[String]) {
            while self.recent.remove_at(0).is_some() {}

            self.recent.set_enabled(!labels.is_empty());

            let projects = labels.iter().enumerate().map(|(index, label)| {
                // A single & would mark the next letter as a keyboard mnemonic.
                let label = label.replace('&', "&&");

                MenuItem::with_id(Command::OpenRecent(index).id(), label, true, None)
            });

            for project in projects {
                self.add_recent(&project);
            }

            self.add_recent(&PredefinedMenuItem::separator());
            self.add_recent(&Self::item(Command::ClearRecent));
        }

        fn add_recent(&self, item: &dyn muda::IsMenuItem) {
            self.recent
                .append(item)
                .expect("a submenu takes any menu item");
        }

        fn item(command: Command) -> MenuItem {
            MenuItem::with_id(
                command.id(),
                command.label(),
                true,
                command.shortcut().map(Self::accelerator),
            )
        }

        /// The menu bar's form of a shortcut, so both are defined in one place.
        fn accelerator(shortcut: KeyboardShortcut) -> Accelerator {
            let mut modifiers = Modifiers::empty();

            if shortcut.modifiers.mac_cmd || shortcut.modifiers.command {
                modifiers |= Modifiers::META;
            }

            if shortcut.modifiers.shift {
                modifiers |= Modifiers::SHIFT;
            }

            let code = match shortcut.logical_key {
                Key::N => Code::KeyN,
                Key::O => Code::KeyO,
                Key::S => Code::KeyS,
                Key::E => Code::KeyE,
                Key::Q => Code::KeyQ,
                Key::Z => Code::KeyZ,
                Key::Equals => Code::Equal,
                Key::Minus => Code::Minus,
                Key::Num0 => Code::Digit0,
                Key::Num9 => Code::Digit9,
                other => unreachable!("{other:?} is not used in a shortcut"),
            };

            Accelerator::new(modifiers, code)
        }

        fn build(
            appearance_items: &[(Command, CheckMenuItem)],
            edit_items: &[(Command, MenuItem); 2],
            recent: &Submenu,
        ) -> muda::Result<muda::Menu> {
            let app = Submenu::with_items(
                "Glyphsmith",
                true,
                &[
                    &PredefinedMenuItem::about(
                        None,
                        Some(AboutMetadata {
                            name: Some("Glyphsmith".to_owned()),
                            version: Some(env!("CARGO_PKG_VERSION").to_owned()),
                            ..Default::default()
                        }),
                    ),
                    &PredefinedMenuItem::separator(),
                    &Self::item(Command::InstallCommandLineTool),
                    &PredefinedMenuItem::separator(),
                    &PredefinedMenuItem::services(None),
                    &PredefinedMenuItem::separator(),
                    &PredefinedMenuItem::hide(None),
                    &PredefinedMenuItem::hide_others(None),
                    &PredefinedMenuItem::show_all(None),
                    &PredefinedMenuItem::separator(),
                    // Quitting through the app lets it save its settings first.
                    &Self::item(Command::Quit),
                ],
            )?;
            let file = Submenu::with_items(
                "File",
                true,
                &[
                    &Self::item(Command::New),
                    &Self::item(Command::Open),
                    recent,
                    &PredefinedMenuItem::separator(),
                    &PredefinedMenuItem::close_window(None),
                    &Self::item(Command::Save),
                    &Self::item(Command::SaveAs),
                    &PredefinedMenuItem::separator(),
                    &Self::item(Command::ProjectSettings),
                    &PredefinedMenuItem::separator(),
                    &Self::item(Command::Import),
                    &Self::item(Command::Export),
                    &Self::item(Command::ExportSnowb),
                ],
            )?;
            let [(_, undo), (_, redo)] = edit_items;
            let edit = Submenu::with_items("Edit", true, &[undo, redo])?;
            let appearance_entries: Vec<&dyn muda::IsMenuItem> = appearance_items
                .iter()
                .map(|(_, item)| item as &dyn muda::IsMenuItem)
                .collect();
            let appearance = Submenu::with_items("Appearance", true, &appearance_entries)?;
            let view = Submenu::with_items(
                "View",
                true,
                &[
                    &Self::item(Command::ActualSize),
                    &Self::item(Command::ZoomToFit),
                    &Self::item(Command::ZoomIn),
                    &Self::item(Command::ZoomOut),
                    &PredefinedMenuItem::separator(),
                    &appearance,
                    &PredefinedMenuItem::separator(),
                    &PredefinedMenuItem::fullscreen(None),
                ],
            )?;
            let window = Submenu::with_items(
                "Window",
                true,
                &[
                    &PredefinedMenuItem::minimize(None),
                    &PredefinedMenuItem::maximize(None),
                    &PredefinedMenuItem::separator(),
                    &PredefinedMenuItem::bring_all_to_front(None),
                ],
            )?;
            window.set_as_windows_menu_for_nsapp();

            muda::Menu::with_items(&[&app, &file, &edit, &view, &window])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_have_distinct_ids_and_shortcuts() {
        let commands: Vec<_> = Command::all().collect();

        for (index, command) in commands.iter().enumerate() {
            for other in &commands[index + 1..] {
                assert_ne!(command.id(), other.id());

                if command.shortcut().is_some() {
                    assert_ne!(
                        command.shortcut(),
                        other.shortcut(),
                        "{command:?} and {other:?}"
                    );
                }
            }
        }
    }

    fn pressed(modifiers: Modifiers, key: Key) -> egui::InputState {
        let mut input = egui::InputState::default();
        input.events.push(egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        });

        input
    }

    #[test]
    fn tells_shortcuts_with_shift_from_those_without() {
        let command = Modifiers::COMMAND;
        let shifted = command | Modifiers::SHIFT;

        for (modifiers, key, expected) in [
            (command, Key::Z, Command::Undo),
            (shifted, Key::Z, Command::Redo),
            (command, Key::Y, Command::Redo),
            (command, Key::S, Command::Save),
            (shifted, Key::S, Command::SaveAs),
        ] {
            let taken = Menu::take_shortcuts(&mut pressed(modifiers, key), false);
            assert_eq!(taken, [expected]);
        }

        let mut typed = pressed(command, Key::Z);
        assert!(Menu::take_shortcuts(&mut typed, true).is_empty());
        assert_eq!(typed.events.len(), 1, "the text field still gets it");
    }

    #[test]
    fn passes_undo_to_the_text_field_being_typed_in() {
        let context = egui::Context::default();
        let mut text = "before".to_owned();
        let mut frame = |time: f64, command: Option<Command>, change: &str| {
            let input = egui::RawInput {
                time: Some(time),
                ..Default::default()
            };
            let mut passed = false;
            let mut output = context.run_ui(input, |ui| {
                if let Some(command) = command {
                    passed = pass_to_text_field(ui.ctx(), command);
                }

                if !change.is_empty() {
                    text = change.to_owned();
                }

                ui.text_edit_singleline(&mut text).request_focus();
            });

            output.textures_delta.clear();

            (passed, text.clone())
        };

        assert!(
            !frame(0.0, Some(Command::Undo), "").0,
            "nothing is typed in"
        );
        frame(1.0, None, "");
        frame(3.0, None, "after");
        frame(6.0, None, "");

        assert_eq!(frame(7.0, Some(Command::Undo), ""), (true, "before".into()));
        assert_eq!(frame(8.0, Some(Command::Redo), ""), (true, "after".into()));
    }

    #[test]
    fn menu_ids_lead_back_to_their_commands() {
        for command in Command::all() {
            assert_eq!(Command::from_id(&command.id()), Some(command));
        }
    }
}
