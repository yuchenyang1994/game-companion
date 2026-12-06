#[cfg(target_os = "linux")]
pub mod linux_evdev;

#[cfg(all(target_os = "linux", feature = "pipewire-capture"))]
pub mod linux_portal_ptt;

#[cfg(target_os = "windows")]
pub mod windows_stub;
