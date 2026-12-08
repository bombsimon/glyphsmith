//! The app's commands, offered in the native menu bar on macOS and in a File menu elsewhere.

use eframe::egui::{self, Key, KeyboardShortcut, Modifiers, ThemePreference, Ui};

use crate::theme;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    New,
    Open,
    Save,
    SaveAs,
    /// Makes a project from snowb `.sbf` files.
    ImportSnowb,
    Export,
    /// What every font shares: the format, output folder, screen presets and defaults.
    ProjectSettings,
    /// Writes each font as a snowb `.sbf`.
    ExportSnowb,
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
        Self::ImportSnowb,
        Self::Export,
        Self::ExportSnowb,
    ];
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
            .chain(Self::VIEW)
            .chain(Self::APPEARANCES)
            .chain([Self::InstallCommandLineTool, Self::Quit])
    }

    fn label(self) -> &'static str {
        match self {
            Self::New => "New",
            Self::Open => "Open…",
            Self::Save => "Save",
            Self::SaveAs => "Save As…",
            Self::ImportSnowb => "Import snowb Projects…",
            Self::Export => "Export",
            Self::ProjectSettings => "Project Settings…",
            Self::ExportSnowb => "Export as snowb Projects…",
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
            Self::ZoomIn => (command, Key::Equals),
            Self::ZoomOut => (command, Key::Minus),
            Self::ActualSize => (command, Key::Num0),
            Self::ZoomToFit => (command, Key::Num9),
            Self::Quit => (command, Key::Q),
            Self::ImportSnowb
            | Self::ProjectSettings
            | Self::ExportSnowb
            | Self::Appearance(_)
            | Self::InstallCommandLineTool => {
                return None;
            }
        };

        Some(KeyboardShortcut::new(modifiers, key))
    }

    fn id(self) -> String {
        format!("{self:?}")
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::all().find(|command| command.id() == id)
    }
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
        ui.input_mut(|input| {
            Command::all()
                .filter(|command| {
                    command
                        .shortcut()
                        .is_some_and(|shortcut| input.consume_shortcut(&shortcut))
                })
                .collect()
        })
    }

    /// Marks the chosen appearance in the menu bar.
    pub fn show_appearance(&self, appearance: ThemePreference) {
        #[cfg(target_os = "macos")]
        self.native.show_appearance(appearance);

        #[cfg(not(target_os = "macos"))]
        let _ = appearance;
    }

    /// A File menu in the toolbar, for platforms without a menu bar of their own.
    pub fn toolbar_button(ui: &mut Ui, appearance: ThemePreference) -> Option<Command> {
        if cfg!(target_os = "macos") {
            return None;
        }

        let mut chosen = None;

        theme::menu_button(ui, "File", |ui| {
            for command in Command::FILE {
                if Self::menu_item(ui, command) {
                    chosen = Some(command);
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

    use super::Command;

    pub struct NativeMenu {
        /// The menu bar only lives as long as this does.
        _menu: muda::Menu,
        appearance_items: Vec<(Command, CheckMenuItem)>,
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
            let menu =
                Self::build(&appearance_items).expect("the menu bar is built from fixed items");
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
                Key::Equals => Code::Equal,
                Key::Minus => Code::Minus,
                Key::Num0 => Code::Digit0,
                Key::Num9 => Code::Digit9,
                other => unreachable!("{other:?} is not used in a shortcut"),
            };

            Accelerator::new(modifiers, code)
        }

        fn build(appearance_items: &[(Command, CheckMenuItem)]) -> muda::Result<muda::Menu> {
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
                    &PredefinedMenuItem::separator(),
                    &PredefinedMenuItem::close_window(None),
                    &Self::item(Command::Save),
                    &Self::item(Command::SaveAs),
                    &PredefinedMenuItem::separator(),
                    &Self::item(Command::ProjectSettings),
                    &PredefinedMenuItem::separator(),
                    &Self::item(Command::ImportSnowb),
                    &Self::item(Command::Export),
                    &Self::item(Command::ExportSnowb),
                ],
            )?;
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

            muda::Menu::with_items(&[&app, &file, &view, &window])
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

    #[test]
    fn menu_ids_lead_back_to_their_commands() {
        for command in Command::all() {
            assert_eq!(Command::from_id(&command.id()), Some(command));
        }
    }
}
