use crate::session::{Latency, Memory, Result, Scratch, Session};
use crate::stats::{Comparison, median, p95};
use crate::versus;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;
use windows::Win32::System::SystemInformation::GetTickCount64;

const USAGE: &str = "\
Measures how fast minchu.exe starts and shows what you type.

minchu-perf [--app PATH] [--baseline PATH] [--runs N] [--cold | --notepad]

  --app PATH       the minchu.exe to measure (default: the one beside this program)
  --baseline PATH  another minchu.exe to compare with, fails if --app is more than 10% slower
  --runs N         launches of each program (default: 20)
  --cold           measure one single launch, for use right after a restart
  --notepad        compare --app with the Notepad of this Windows instead, never fails for being slower";

const TYPED: &str = "the quick brown\nfox jumps";
const SEARCHED: &str = "bibliothek morgen";
const HARD_LIMIT: f64 = 1000.0;

struct Options {
    app: PathBuf,
    baseline: Option<PathBuf>,
    runs: usize,
    cold: bool,
    notepad: bool,
}

struct Run {
    first_frame: Latency,
    keys: Vec<Latency>,
}

pub fn main() -> ExitCode {
    let options = match parse_options() {
        Ok(options) => options,
        Err(error) => {
            eprintln!("{error}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let measured = if options.cold {
        measure_cold(&options.app)
    } else if options.notepad {
        versus::compare_with_notepad(&options.app, options.runs).map(|()| true)
    } else {
        measure_warm(&options)
    };
    match measured {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("Measuring failed: {error}");
            ExitCode::FAILURE
        }
    }
}

fn parse_options() -> Result<Options> {
    let mut options = Options {
        app: std::env::current_exe()?.with_file_name("minchu.exe"),
        baseline: None,
        runs: 20,
        cold: false,
        notepad: false,
    };
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg:?} needs a value"));
        match arg.to_str() {
            Some("--app") => options.app = value()?.into(),
            Some("--baseline") => options.baseline = Some(value()?.into()),
            Some("--runs") => {
                let runs = value()?;
                options.runs = runs
                    .to_str()
                    .and_then(|runs| runs.parse().ok())
                    .filter(|&runs| runs > 0)
                    .ok_or("--runs needs a number of at least 1")?;
            }
            Some("--cold") => options.cold = true,
            Some("--notepad") => options.notepad = true,
            _ => return Err(format!("unknown argument {arg:?}").into()),
        }
    }
    if options.cold && options.baseline.is_some() {
        return Err("--cold measures one launch, so it cannot compare with a baseline".into());
    }
    if options.notepad && (options.cold || options.baseline.is_some()) {
        return Err("--notepad cannot be combined with --cold or --baseline".into());
    }
    Ok(options)
}

/// Returns whether the build passes.
fn measure_cold(app: &Path) -> Result<bool> {
    let uptime = Duration::from_millis(unsafe { GetTickCount64() });
    let scratch = Scratch::new();
    let first_frame = Session::launch(app, &scratch)?.first_frame;
    print_header();
    let passed = print_row("P2", "first launch after a restart", 500.0, &[first_frame]);
    println!(
        "\nWindows started {} minutes ago. P2 is only right if this was the first launch since then.",
        uptime.as_secs() / 60
    );
    Ok(passed)
}

/// Returns whether the build passes.
fn measure_warm(options: &Options) -> Result<bool> {
    let scratch = Scratch::new();
    let apps: Vec<&Path> = [Some(&options.app), options.baseline.as_ref()]
        .into_iter()
        .flatten()
        .map(PathBuf::as_path)
        .collect();
    for app in &apps {
        warm_up(app, &scratch)?;
    }

    let mut runs: Vec<Vec<Run>> = apps.iter().map(|_| Vec::new()).collect();
    for round in 0..options.runs {
        // A B B A: neither build always runs first, so a machine that warms up favours neither.
        let mut order: Vec<usize> = (0..apps.len()).collect();
        if round % 2 == 1 {
            order.reverse();
        }
        for index in order {
            runs[index].push(measure_run(apps[index], &scratch)?);
        }
    }

    let searches = measure_search(&options.app)?;
    let (quick_notes, memory) = measure_tray(&options.app, &scratch, options.runs)?;

    let new = &runs[0];
    print_header();
    let first_frames: Vec<_> = new.iter().map(|run| run.first_frame).collect();
    let keys: Vec<_> = new.iter().flat_map(|run| run.keys.clone()).collect();
    let within_limit = [
        print_row("P1", "launch to first frame", 150.0, &first_frames),
        print_row(
            "P3",
            "keys to quick note, from the tray",
            30.0,
            &quick_notes,
        ),
        print_row("P4", "key press to screen", 16.0, &keys),
        print_row("P5", "key press in search, 5,000 notes", 50.0, &searches),
    ];
    println!(
        "\nP7, memory in the tray: {:.1} MB in RAM, {:.1} MB with what Windows moved \
         out of it. The target is 50 MB.\n\nMedian and p95 are until \
         the frame is on the screen. A missed target does not fail. A median over {HARD_LIMIT} ms \
         does.",
        memory.in_ram, memory.all,
    );

    let within_baseline = match runs.get(1) {
        Some(baseline) => print_comparison(new, baseline),
        None => true,
    };
    Ok(within_limit.into_iter().all(|passed| passed) && within_baseline)
}

fn warm_up(app: &Path, scratch: &Scratch) -> Result<()> {
    let session = Session::launch(app, scratch)?;
    session.wait_until_ready()?;
    session.type_keys(TYPED)?;
    session.check_saved(TYPED)
}

fn measure_run(app: &Path, scratch: &Scratch) -> Result<Run> {
    let session = Session::launch(app, scratch)?;
    session.wait_until_ready()?;
    Ok(Run {
        first_frame: session.first_frame,
        keys: session.type_keys(TYPED)?,
    })
}

/// The latency of quick notes, and the median memory in the tray before them.
fn measure_tray(app: &Path, scratch: &Scratch, runs: usize) -> Result<(Vec<Latency>, Memory)> {
    let mut quick_notes = Vec::new();
    let (mut in_ram, mut all) = (Vec::new(), Vec::new());
    for _ in 0..runs {
        let session = Session::launch(app, scratch)?;
        session.wait_until_ready()?;
        session.close_to_tray()?;
        let memory = session.memory()?;
        in_ram.push(memory.in_ram);
        all.push(memory.all);
        quick_notes.push(session.quick_note()?);
    }
    let memory = Memory {
        in_ram: median(&in_ram),
        all: median(&all),
    };
    Ok((quick_notes, memory))
}

fn measure_search(app: &Path) -> Result<Vec<Latency>> {
    let scratch = Scratch::with_notes(4_999);
    Session::launch(app, &scratch)?.search(SEARCHED)
}

fn print_header() {
    println!(
        "| {:<4} | {:<32} | {:>5} | {:>9} | {:>9} | {:>9} | {:<6} | {:>16} |",
        "", "All times in ms", "count", "median", "p95", "target", "met", "median presented"
    );
    println!("|---|---|---:|---:|---:|---:|---|---:|");
}

/// Returns whether the median keeps the hard limit.
fn print_row(id: &str, what: &str, target: f64, latencies: &[Latency]) -> bool {
    let composed: Vec<_> = latencies.iter().map(|latency| latency.composed).collect();
    let presented: Vec<_> = latencies.iter().map(|latency| latency.presented).collect();
    let on_screen = median(&composed);
    let met = if on_screen > HARD_LIMIT {
        "FAILED"
    } else if on_screen > target {
        "missed"
    } else {
        "yes"
    };
    println!(
        "| {id:<4} | {what:<32} | {:>5} | {on_screen:>9.1} | {:>9.1} | {target:>9.0} | {met:<6} | {:>16.1} |",
        latencies.len(),
        p95(&composed),
        median(&presented),
    );
    on_screen <= HARD_LIMIT
}

/// Returns whether the new build is fast enough. Compares `presented`, because `composed` waits
/// for the screen's next refresh and would hide small changes.
fn print_comparison(new: &[Run], baseline: &[Run]) -> bool {
    let first_frame = |run: &Run| run.first_frame.presented;
    let keys = |run: &Run| {
        let presented: Vec<_> = run.keys.iter().map(|key| key.presented).collect();
        median(&presented)
    };
    println!(
        "\n| {:<4} | {:>12} | {:>8} | {:>7} | {:>16} | {:<6} |",
        "", "baseline, ms", "new, ms", "change", "95% interval", "result"
    );
    println!("|---|---:|---:|---:|---:|---|");
    let mut passed = true;
    for (id, value) in [("P1", &first_frame as &dyn Fn(&Run) -> f64), ("P4", &keys)] {
        let new: Vec<_> = new.iter().map(value).collect();
        let baseline: Vec<_> = baseline.iter().map(value).collect();
        let comparison = Comparison::new(&new, &baseline);
        let percent = |ratio: f64| format!("{:+.1}%", (ratio - 1.0) * 100.0);
        let interval = format!(
            "{} to {}",
            percent(comparison.low),
            percent(comparison.high)
        );
        let result = if comparison.is_regression() {
            passed = false;
            "SLOWER"
        } else {
            "ok"
        };
        println!(
            "| {id:<4} | {:>12.1} | {:>8.1} | {:>7} | {interval:>16} | {result:<6} |",
            median(&baseline),
            median(&new),
            percent(comparison.ratio),
        );
    }
    passed
}
