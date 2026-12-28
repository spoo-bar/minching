#![windows_subsystem = "windows"]

#[cfg(windows)]
fn main() {
    minchu::win::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Minchu runs only on Windows.");
}
