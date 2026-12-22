//! F2 and F3: kill the app's save path while it types, then look at what is on the disk.

use minching::autosave::{Autosaver, SaveStatus};
use minching::store::{self, FileFormat, NOTE_NAME};
use ropey::Rope;
use std::env;
use std::hash::{BuildHasher, RandomState};
use std::io::{BufRead, BufReader, Write};
use std::ops::Range;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const NOTES_DIR: &str = "MINCHING_CRASH_NOTES_DIR";
const FIRST_VERSION: &str = "MINCHING_CRASH_FIRST_VERSION";

/// When to kill, in milliseconds after typing began: at a random moment in each range. Most fall
/// just after the first save starts, where a torn file would come from.
const KILLS: [(Range<u64>, usize); 3] = [(0..300, 2), (300..330, 16), (330..1300, 4)];
const MOST_LOST: Duration = Duration::from_secs(1);

struct Typed {
    version: u64,
    at: Duration,
}

struct KillOnDrop(Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_crash_loses_at_most_a_second_and_never_tears_the_note() {
    if let Ok(dir) = env::var(NOTES_DIR) {
        type_until_killed(Path::new(&dir));
    }
    let dir = tempfile::tempdir().unwrap();
    let kills = KILLS.iter().flat_map(|(range, count)| vec![range; *count]);
    let mut next_version = 1;
    for (round, range) in kills.enumerate() {
        let random = RandomState::new().hash_one(round);
        let kill_after = Duration::from_millis(range.start + random % (range.end - range.start));
        let typed = type_and_kill(dir.path(), next_version, kill_after);

        let note = store::open_note(dir.path());
        assert_eq!(note.skipped, None, "round {round} left an unreadable note");
        let saved = version_of(&note.text).unwrap_or_else(|| {
            panic!(
                "round {round}, killed after {kill_after:?}: {} bytes are not one whole version",
                note.text.len()
            )
        });
        let last = typed.last().unwrap();
        let oldest_lost = typed.iter().find(|change| change.version > saved);
        let lost = oldest_lost.map_or(Duration::ZERO, |change| last.at - change.at);
        assert!(
            lost <= MOST_LOST,
            "round {round}, killed after {kill_after:?}: lost {lost:?} of typing"
        );
        next_version = last.version + 1;
    }
}

fn type_and_kill(dir: &Path, first: u64, kill_after: Duration) -> Vec<Typed> {
    let mut child = KillOnDrop(
        Command::new(env::current_exe().unwrap())
            .args(["--exact", "--nocapture"])
            .arg("a_crash_loses_at_most_a_second_and_never_tears_the_note")
            .env(NOTES_DIR, dir)
            .env(FIRST_VERSION, first.to_string())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let output = BufReader::new(child.0.stdout.take().unwrap());
    let (started, has_started) = mpsc::channel();
    let reader = thread::spawn(move || {
        let mut typed = Vec::new();
        for line in output.lines().map_while(Result::ok) {
            if let Some(change) = parse(&line) {
                typed.push(change);
                let _ = started.send(());
            }
        }
        typed
    });
    has_started
        .recv_timeout(Duration::from_secs(10))
        .expect("the child typed nothing for 10 seconds");
    thread::sleep(kill_after);
    let ended = child.0.try_wait().unwrap();
    assert_eq!(ended, None, "the child ended before it was killed");
    drop(child);
    reader.join().unwrap()
}

/// The child: types as fast as it can and says what it typed before handing it over.
fn type_until_killed(dir: &Path) -> ! {
    let first: u64 = env::var(FIRST_VERSION).unwrap().parse().unwrap();
    let saver = Autosaver::start(dir.join(NOTE_NAME), FileFormat::default(), |status| {
        if let SaveStatus::Failed(reason) = status {
            eprintln!("save failed: {reason}");
        }
    });
    let body = Rope::from_str(&body());
    let mut stdout = std::io::stdout();
    // The test runner has already begun this line.
    println!();
    for version in first.. {
        let mut text = body.clone();
        text.insert(0, &format!("{version}\n"));
        text.insert(text.len_chars(), &format!("{version}"));
        let at = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        writeln!(stdout, "typed {version} {}", at.as_millis()).unwrap();
        saver.changed(text);
        thread::sleep(Duration::from_millis(1));
    }
    unreachable!()
}

fn parse(line: &str) -> Option<Typed> {
    let (version, at) = line.strip_prefix("typed ")?.split_once(' ')?;
    Some(Typed {
        version: version.parse().ok()?,
        at: Duration::from_millis(at.parse().ok()?),
    })
}

/// About 8 MB, so that a kill has a fair chance to land in the middle of a write.
fn body() -> String {
    "Ein Satz, der einen Notizzettel füllt.\n".repeat(200_000)
}

/// Each version starts and ends with its number. `None` for anything else, 0 for no note yet.
fn version_of(text: &str) -> Option<u64> {
    if text.is_empty() {
        return Some(0);
    }
    let (version, rest) = text.split_once('\n')?;
    (rest.strip_suffix(version)? == body()).then(|| version.parse().ok())?
}
