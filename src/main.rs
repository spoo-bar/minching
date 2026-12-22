#![windows_subsystem = "windows"]

#[cfg(windows)]
fn main() {
    minching::win::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Minching runs only on Windows.");
}
