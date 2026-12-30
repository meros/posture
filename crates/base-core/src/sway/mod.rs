//! Sway: the IPC connection and service (`ipc`), what its workspaces are
//! called (`workspace`), screens on and off (`power`), the windows in the
//! scratchpad (`put_away`), those kept out of shares (`private`), and
//! searches over its layout tree (`tree`). No GTK widgets here; every
//! surface that reads sway reads it through this.

pub mod config;
pub mod features;
pub mod ipc;
pub mod power;
pub mod private;
pub mod put_away;
pub mod tree;
pub mod workspace;
