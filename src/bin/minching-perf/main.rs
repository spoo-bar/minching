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
