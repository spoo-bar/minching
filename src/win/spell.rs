//! Asks the spell checker of Windows about lines of the note, on a thread of its own.

use super::app::Postbox;
use super::system;
use crate::{markdown, spelling};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Once;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;
use windows::System::UserProfile::GlobalizationPreferences;
use windows::Win32::Globalization::{
    CORRECTIVE_ACTION_DELETE, ISpellChecker, ISpellCheckerFactory, SpellCheckerFactory,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoIncrementMTAUsage,
    CoInitializeEx, CoTaskMemFree,
};
use windows::Win32::UI::WindowsAndMessaging::WM_APP;
use windows::core::{HSTRING, PWSTR, Result};

pub const WM_SPELLING: u32 = WM_APP + 5;

/// How many suggestions a menu has.
const SUGGESTIONS: usize = 5;
/// More lines than any screen shows. Every key makes a new one.
const MOST_KNOWN: usize = 500;

type Errors = Vec<Range<usize>>;

/// The lines of a request with its generation.
type Answer = (u32, Vec<(String, Errors)>);

enum Request {
    Check(u32, Vec<String>),
    Suggest(String, Sender<Vec<String>>),
    Learn(String),
}

/// What is known about the lines on the screen.
#[derive(Default)]
pub struct Spelling {
    worker: Option<(Sender<Request>, Receiver<Answer>)>,
    known: HashMap<String, Errors>,
    /// The lines of the latest request.
    asked: Vec<String>,
    /// The line that was just edited, with the errors that it had before.
    edited: Option<(String, Errors)>,
    /// Goes up when the dictionary changes, so that older answers do not count.
    generation: u32,
}

impl Spelling {
    pub fn errors(&self, line: &str) -> &[Range<usize>] {
        if let Some(errors) = self.known.get(line) {
            return errors;
        }
        match &self.edited {
            Some((edited, errors)) if edited == line => errors,
            _ => &[],
        }
    }

    /// An edit replaced `start..old_end` of a line with `start..new_end`.
    pub fn line_changed(
        &mut self,
        before: &str,
        after: String,
        start: usize,
        old_end: usize,
        new_end: usize,
    ) {
        let errors = spelling::carry(self.errors(before), start, old_end, new_end);
        self.edited = Some((after, errors));
    }

    /// Asks about those of the `visible` lines that are not known yet.
    pub fn check(&mut self, window: Postbox, visible: &[String]) {
        if self.known.len() > MOST_KNOWN {
            self.known.retain(|line, _| visible.contains(line));
        }
        let is_new =
            |line: &&String| !self.known.contains_key(*line) && line.contains(char::is_alphabetic);
        let lines: Vec<String> = visible.iter().filter(is_new).cloned().collect();
        if lines.is_empty() || lines == self.asked {
            return;
        }
        self.asked.clone_from(&lines);
        let (requests, _) = self.worker.get_or_insert_with(|| start(window));
        let _ = requests.send(Request::Check(self.generation, lines));
    }

    /// Takes over the answers. Returns whether there is something else to draw.
    pub fn take_answers(&mut self) -> bool {
        let Some((_, answers)) = &self.worker else {
            return false;
        };
        let answers: Vec<_> = answers.try_iter().collect();
        let mut changed = false;
        for (generation, lines) in answers {
            if generation != self.generation {
                continue;
            }
            for (line, errors) in lines {
                changed |= self.errors(&line) != errors;
                self.known.insert(line, errors);
            }
        }
        changed
    }

    pub fn suggest(&self, word: &str) -> Vec<String> {
        const PATIENCE: Duration = Duration::from_millis(500);
        let Some((requests, _)) = &self.worker else {
            return Vec::new();
        };
        let (sender, suggestions) = mpsc::channel();
        let _ = requests.send(Request::Suggest(word.into(), sender));
        suggestions.recv_timeout(PATIENCE).unwrap_or_default()
    }

    /// Adds a word to the user's dictionary, which other apps use as well.
    pub fn learn(&mut self, word: &str) {
        if let Some((requests, _)) = &self.worker {
            let _ = requests.send(Request::Learn(word.into()));
        }
        self.generation += 1;
        self.known.clear();
        self.asked.clear();
        self.edited = None;
    }
}

fn start(window: Postbox) -> (Sender<Request>, Receiver<Answer>) {
    let (requests, inbox) = mpsc::channel();
    let (outbox, answers) = mpsc::channel();
    thread::spawn(move || {
        keep_com_loaded();
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let checkers = if system::wants_spelling() {
            let languages = GlobalizationPreferences::Languages();
            languages.and_then(checkers).unwrap_or_default()
        } else {
            Vec::new()
        };
        while let Ok(request) = inbox.recv() {
            let mut latest = None;
            // While someone types, only the newest lines matter.
            for request in std::iter::once(request).chain(inbox.try_iter()) {
                match request {
                    Request::Check(generation, lines) => latest = Some((generation, lines)),
                    Request::Suggest(word, sender) => {
                        let _ = sender.send(suggest(&checkers, &word));
                    }
                    Request::Learn(word) => {
                        if let Some(first) = checkers.first() {
                            let _ = unsafe { first.Add(&HSTRING::from(word)) };
                        }
                    }
                }
            }
            if let Some((generation, lines)) = latest {
                let check = |line: String| {
                    let errors = check(&checkers, &line);
                    (line, errors)
                };
                let lines = lines.into_iter().map(check).collect();
                if outbox.send((generation, lines)).is_err() {
                    return;
                }
                window.post(WM_SPELLING);
            }
        }
    });
    (requests, answers)
}

/// `GlobalizationPreferences` keeps its factory for as long as the process runs. Without this,
/// Windows unloads the code of that factory when the last thread that uses COM ends, and the next
/// spell checker of the process crashes.
fn keep_com_loaded() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let _ = unsafe { CoIncrementMTAUsage() };
    });
}

/// One for each of the languages that has a dictionary.
fn checkers(languages: impl IntoIterator<Item = HSTRING>) -> Result<Vec<ISpellChecker>> {
    unsafe {
        let factory: ISpellCheckerFactory =
            CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER)?;
        let mut checkers = Vec::new();
        for language in languages {
            if factory
                .IsSupported(&language)
                .is_ok_and(|yes| yes.as_bool())
                && let Ok(checker) = factory.CreateSpellChecker(&language)
            {
                checkers.push(checker);
            }
        }
        Ok(checkers)
    }
}

fn check(checkers: &[ISpellChecker], line: &str) -> Errors {
    let prose = markdown::prose(line);
    let text = HSTRING::from(prose.as_str());
    let mut languages = Vec::new();
    for checker in checkers {
        // A checker that fails must not decide that a word is wrong.
        let Ok(errors) = errors(checker, &text) else {
            return Vec::new();
        };
        if errors.is_empty() {
            return Vec::new();
        }
        languages.push(spelling::to_bytes(&prose, &errors));
    }
    spelling::in_all(&languages)
}

fn errors(checker: &ISpellChecker, text: &HSTRING) -> Result<Errors> {
    let mut errors = Vec::new();
    unsafe {
        let found = checker.Check(text)?;
        let mut error = None;
        while found.Next(&mut error).is_ok()
            && let Some(error) = error.take()
        {
            // That is a word that stands there twice, which is not about spelling.
            if error.CorrectiveAction()? != CORRECTIVE_ACTION_DELETE {
                let start = error.StartIndex()? as usize;
                errors.push(start..start + error.Length()? as usize);
            }
        }
    }
    Ok(errors)
}

fn suggest(checkers: &[ISpellChecker], word: &str) -> Vec<String> {
    let word = HSTRING::from(word);
    let suggest = |checker: &ISpellChecker| unsafe {
        let mut suggestions = Vec::new();
        let Ok(found) = checker.Suggest(&word) else {
            return suggestions;
        };
        let mut next = [PWSTR::null()];
        while suggestions.len() < SUGGESTIONS
            && found.Next(&mut next, None).is_ok()
            && !next[0].is_null()
        {
            suggestions.extend(next[0].to_string());
            CoTaskMemFree(Some(next[0].as_ptr().cast()));
            next[0] = PWSTR::null();
        }
        suggestions
    };
    spelling::take_turns(checkers.iter().map(suggest).collect(), SUGGESTIONS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrong(checkers: &[ISpellChecker], line: &str) -> Vec<String> {
        let errors = check(checkers, line).into_iter();
        errors.map(|error| line[error].to_owned()).collect()
    }

    #[test]
    #[ignore = "needs a German dictionary, which .github/workflows/languages.yml installs"]
    fn a_note_in_german_and_english_is_not_underlined_throughout() {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let both = checkers(["en-US", "de-DE"].map(HSTRING::from)).unwrap();
        assert_eq!(
            both.len(),
            2,
            "Windows needs the dictionaries of English and German"
        );
        let line = "Heute war das Wetter sehr schön and I really enjoyed the wether, leidr.";
        assert_eq!(wrong(&both, line), ["wether", "leidr"]);
        // English alone would underline the German words as well.
        assert!(wrong(&both[..1], line).contains(&"schön".to_owned()));
        assert!(suggest(&both, "wether").contains(&"weather".to_owned()));
    }
}
