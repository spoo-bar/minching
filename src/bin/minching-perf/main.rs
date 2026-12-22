//! Measures the PRD's speed targets on a real minching.exe, from the outside: it starts the app,
//! types into it, and reads the times that the app's `--trace` output reports.

#[cfg(windows)]
mod measure;
#[cfg(windows)]
mod session;
#[cfg(any(windows, test))]
mod stats;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    measure::main()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("minching-perf runs only on Windows.");
}
