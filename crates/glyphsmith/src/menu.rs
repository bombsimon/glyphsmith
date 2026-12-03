//! The app's commands, offered in the native menu bar on macOS and in a File menu elsewhere.

use egui::{Key, KeyboardShortcut, Modifiers, Ui};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    New,
    Open,
    Save,
    SaveAs,
    Export,
    ZoomIn,
    ZoomOut,
    ActualSize,
    ZoomToFit,
    Quit,
}

impl Command {
    const FILE: [Self; 5] = [
        Self::New,
        Self::Open,
        Self::Save,
        Self::SaveAs,
        Self::Export,
    ];
    const VIEW: [Self; 4] = [
        Self::ZoomIn,
        Self::ZoomOut,
        Self::ActualSize,
        Self::ZoomToFit,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::New => "New",
            Self::Open => "Open…",
            Self::Save => "Save",
            Self::SaveAs => "Save As…",
            Self::Export => "Export…",
            Self::ZoomIn => "Zoom In",
            Self::ZoomOut => "Zoom Out",
            Self::ActualSize => "Actual Size",
            Self::ZoomToFit => "Zoom to Fit",
            Self::Quit => "Quit Glyphsmith",
        }
    }

    /// The same shortcuts as other document apps, such as Preview for zooming.
    fn shortcut(self) -> KeyboardShortcut {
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
        };

        KeyboardShortcut::new(modifiers, key)
    }

    fn id(self) -> String {
        format!("{self:?}")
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
            Command::FILE
                .into_iter()
                .chain(Command::VIEW)
                .chain([Command::Quit])
                .filter(|command| input.consume_shortcut(&command.shortcut()))
                .collect()
        })
    }

    /// A File menu in the toolbar, for platforms without a menu bar of their own.
    pub fn toolbar_button(&self, ui: &mut Ui) -> Option<Command> {
        if cfg!(target_os = "macos") {
            return None;
        }

        let mut chosen = None;

        ui.menu_button("File", |ui| {
            for command in Command::FILE {
                if Self::menu_item(ui, command) {
                    chosen = Some(command);
                }
            }

            ui.separator();

            if Self::menu_item(ui, Command::Quit) {
                chosen = Some(Command::Quit);
            }
        });
        ui.menu_button("View", |ui| {
            for command in Command::VIEW {
                if Self::menu_item(ui, command) {
                    chosen = Some(command);
                }
            }
        });

        chosen
    }

    fn menu_item(ui: &mut Ui, command: Command) -> bool {
        let shortcut = ui.ctx().format_shortcut(&command.shortcut());

        ui.add(egui::Button::new(command.label()).shortcut_text(shortcut))
            .clicked()
    }
}

#[cfg(target_os = "macos")]
mod native {
    use std::sync::Arc;
    use std::sync::mpsc::{Receiver, channel};

    use muda::accelerator::{Accelerator, Code, Modifiers};
    use muda::{AboutMetadata, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};

    use super::Command;

    pub struct NativeMenu {
        /// The menu bar only lives as long as this does.
        _menu: muda::Menu,
        commands: Receiver<Command>,
    }

    impl NativeMenu {
        pub fn install(context: &egui::Context) -> Self {
            let menu = Self::build().expect("the menu bar is built from fixed items");
            menu.init_for_nsapp();

            let (sender, commands) = channel();
            let context = context.clone();
            MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
                let command = Command::FILE
                    .into_iter()
                    .chain(Command::VIEW)
                    .chain([Command::Quit])
                    .find(|command| command.id() == event.id().as_ref());

                if let Some(command) = command {
                    let _ = sender.send(command);
                    // The window may be idle and not drawing frames.
                    context.request_repaint();
                }
            })));

            Self {
                _menu: menu,
                commands,
            }
        }

        pub fn take_commands(&self) -> Vec<Command> {
            self.commands.try_iter().collect()
        }

        fn item(command: Command) -> MenuItem {
            let (modifiers, code) = match command {
                Command::New => (Modifiers::META, Code::KeyN),
                Command::Open => (Modifiers::META, Code::KeyO),
                Command::Save => (Modifiers::META, Code::KeyS),
                Command::SaveAs => (Modifiers::META | Modifiers::SHIFT, Code::KeyS),
                Command::Export => (Modifiers::META, Code::KeyE),
                Command::ZoomIn => (Modifiers::META, Code::Equal),
                Command::ZoomOut => (Modifiers::META, Code::Minus),
                Command::ActualSize => (Modifiers::META, Code::Digit0),
                Command::ZoomToFit => (Modifiers::META, Code::Digit9),
                Command::Quit => (Modifiers::META, Code::KeyQ),
            };

            MenuItem::with_id(
                command.id(),
                command.label(),
                true,
                Some(Accelerator::new(modifiers, code)),
            )
        }

        fn build() -> muda::Result<muda::Menu> {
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
                    &Self::item(Command::Export),
                ],
            )?;
            let view = Submenu::with_items(
                "View",
                true,
                &[
                    &Self::item(Command::ActualSize),
                    &Self::item(Command::ZoomToFit),
                    &Self::item(Command::ZoomIn),
                    &Self::item(Command::ZoomOut),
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

    fn every_command() -> Vec<Command> {
        Command::FILE
            .into_iter()
            .chain(Command::VIEW)
            .chain([Command::Quit])
            .collect()
    }

    #[test]
    fn commands_have_distinct_ids_and_shortcuts() {
        let commands = every_command();

        for (index, command) in commands.iter().enumerate() {
            for other in &commands[index + 1..] {
                assert_ne!(command.id(), other.id());
                assert_ne!(
                    command.shortcut(),
                    other.shortcut(),
                    "{command:?} and {other:?}"
                );
            }
        }
    }
}
