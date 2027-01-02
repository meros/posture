//! The shell's services: what the machine and the session are doing, read
//! and changed without any widget in sight. Each one owns its connection or
//! its reads (a D-Bus proxy, a sysfs file, a Wayland protocol, a socket),
//! and the GTK side learns of changes through [`posture_base_core::service::Observed`]
//! where there is a state to observe. Surfaces (`bar`, `widgets`, `panel`,
//! `notifications`) depend on these; nothing here depends on a surface.
//!
//! The larger services have crates of their own (`posture_audio`,
//! `posture_devices`, `posture_displays`, `posture_notifyd`), and sway's
//! IPC, workspace naming and tree searches live in
//! `posture_base_core::sway`, because the services read it too.

pub mod apps;
pub mod autostart;
pub mod battery;
pub mod brightness;
pub mod capture;
pub mod clipboard;
pub mod disk;
pub mod inhibit;
pub mod lid;
pub mod logout;
pub mod mpris;
pub mod parent_pid;
pub mod power;
pub mod presence;
pub mod rfkill;
pub mod session;
pub mod systemd;
#[cfg(test)]
mod test_script;
pub mod tray;
pub mod uevent;
pub mod video_still;
pub mod video_wallpaper;
pub mod wallpaper;
