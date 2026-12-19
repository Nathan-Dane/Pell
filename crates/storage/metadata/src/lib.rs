#[cfg(any(target_os = "linux", target_os = "macos"))]
#[allow(unsafe_code)]
mod unix;

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows;

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use unix::check_unix;
#[cfg(windows)]
pub use windows::metadata;
