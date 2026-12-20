//! The steps undo and redo go through, each the whole project file as it was.

use std::collections::VecDeque;

use glyphsmith_core::font_set::FontSetSnapshot;
use glyphsmith_core::sbf::ReferenceScreen;

const MAX_STEPS: usize = 200;

/// What the studio showed at a step, so undoing a change also shows where it was made.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct View {
    /// The font being edited, by its place in the file.
    pub font: usize,
    pub screen: Option<ReferenceScreen>,
}

#[derive(Debug, Clone)]
struct Step {
    file: FontSetSnapshot,
    view: View,
}

#[derive(Debug)]
pub struct History {
    past: VecDeque<Step>,
    present: Step,
    /// Undone steps, the next to redo last.
    future: Vec<Step>,
    /// What is shown now, which can move on from the present step without a change.
    view: View,
    /// Whether the file has a change that isn't a step yet, like one still being dragged.
    has_pending_change: bool,
}

impl History {
    pub fn new(file: FontSetSnapshot) -> Self {
        Self {
            past: VecDeque::new(),
            present: Step {
                file,
                view: View::default(),
            },
            future: Vec::new(),
            view: View::default(),
            has_pending_change: false,
        }
    }

    /// Follows the project, making what changed since the last step a new one once `settled`.
    pub fn track(&mut self, file: FontSetSnapshot, view: View, settled: bool) {
        self.has_pending_change = file != self.present.file;

        if !self.has_pending_change {
            self.view = view;

            return;
        }

        if !settled {
            return;
        }

        let before = std::mem::replace(
            &mut self.present,
            Step {
                file,
                view: view.clone(),
            },
        );
        self.past.push_back(Step {
            file: before.file,
            view: std::mem::replace(&mut self.view, view),
        });
        self.future.clear();
        self.has_pending_change = false;

        if self.past.len() > MAX_STEPS {
            self.past.pop_front();
        }
    }

    pub fn can_undo(&self) -> bool {
        self.has_pending_change || !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.has_pending_change && !self.future.is_empty()
    }

    /// Steps back, returning the project to show, or `None` at the first step.
    pub fn undo(&mut self) -> Option<(FontSetSnapshot, View)> {
        let step = self.past.pop_back()?;
        self.future.push(std::mem::replace(&mut self.present, step));

        Some(self.arrive())
    }

    /// Steps forward again, returning the project to show, or `None` at the last step.
    pub fn redo(&mut self) -> Option<(FontSetSnapshot, View)> {
        let step = self.future.pop()?;
        self.past
            .push_back(std::mem::replace(&mut self.present, step));

        Some(self.arrive())
    }

    fn arrive(&mut self) -> (FontSetSnapshot, View) {
        self.view = self.present.view.clone();

        (self.present.file.clone(), self.view.clone())
    }

    /// Takes the present step as written differently, like after its paths moved, which isn't
    /// a change to undo.
    pub fn rewrite_present(&mut self, file: FontSetSnapshot) {
        self.present.file = file;
    }
}
