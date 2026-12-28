#[cfg(windows)]
mod measure;
#[cfg(any(windows, test))]
mod screen;
#[cfg(windows)]
mod session;
#[cfg(any(windows, test))]
mod stats;
#[cfg(windows)]
mod versus;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    measure::main()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("minchu-perf runs only on Windows.");
}
