#[cfg(target_os = "linux")]
pub mod linux_evdev;

#[cfg(target_os = "windows")]
pub mod windows_stub;
