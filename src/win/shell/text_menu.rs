//! The menu of the text.

use super::Shell;
use super::command::Command;
use crate::win::app::{Action, App};
use crate::win::frame;
use crate::win::menu::Menu;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows_canvas::Vector2;

enum TextChoice {
    Correct(String),
    Learn,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

impl Shell {
    pub(super) fn ask_text(&self, at: Option<Vector2>) {
        self.end_composition();
        let word = self.with(|app| app.open_menu(at)).flatten();
        let mut suggestions = Vec::new();
        if let Some((_, word)) = &word {
            suggestions = self
                .with(|app| app.suggest_spelling(word))
                .unwrap_or_default();
        }
        let Ok(mut menu) = Menu::new() else { return };
        if word.is_some() {
            if suggestions.is_empty() {
                menu.add("No suggestions", None, false);
            }
            for suggestion in suggestions {
                menu.add(
                    &suggestion,
                    Some(TextChoice::Correct(suggestion.clone())),
                    false,
                );
            }
            menu.separate();
            menu.add("Add to dictionary", Some(TextChoice::Learn), false);
            menu.separate();
        }
        let selected = self.with(|app| !app.selection().range().is_empty()) == Some(true);
        let choice = |choice: TextChoice| selected.then_some(choice);
        menu.add("Cut\tCtrl+X", choice(TextChoice::Cut), false);
        menu.add("Copy\tCtrl+C", choice(TextChoice::Copy), false);
        menu.add("Paste\tCtrl+V", Some(TextChoice::Paste), false);
        menu.separate();
        menu.add("Select all\tCtrl+A", Some(TextChoice::SelectAll), false);

        let at = at.or_else(|| {
            let caret = self.with(App::caret_rect).flatten()?;
            Some(Vector2 {
                x: caret.left,
                y: caret.bottom,
            })
        });
        let at = at.unwrap_or(Vector2 { x: 0.0, y: 0.0 });
        let scale = frame::scale(self.hwnd);
        let mut point = POINT {
            x: (at.x * scale) as i32,
            y: (at.y * scale) as i32,
        };
        let _ = unsafe { ClientToScreen(self.hwnd, &mut point) };
        // The menu runs a message loop of its own, so nothing may be borrowed meanwhile.
        match (menu.ask(self.hwnd, point), word) {
            (Some(TextChoice::Correct(by)), Some((range, word))) => {
                self.with(|app| app.correct(range, &word, &by));
            }
            (Some(TextChoice::Learn), Some((_, word))) => {
                self.with(|app| app.learn_word(&word));
            }
            (Some(TextChoice::Cut), _) => self.queue(Command::Cut),
            (Some(TextChoice::Copy), _) => self.queue(Command::Copy),
            (Some(TextChoice::Paste), _) => self.queue(Command::Paste),
            (Some(TextChoice::SelectAll), _) => self.queue(Command::Act(Action::SelectAll)),
            _ => {}
        }
    }
}
