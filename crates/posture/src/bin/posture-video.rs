//! The player of a video wallpaper. A program of its own, for what it reads is
//! not to be trusted, and FFmpeg's libraries are for this alone.
//! tests/no_gtk.rs holds that it does not link GTK.

fn main() -> ! {
    // As in main.rs: the allocator before any thread, the commit, the
    // logger and the panic note.
    posture_base_core::process_tune::init();
    posture_base_core::build::set_rev(option_env!("POSTURE_REV"));
    posture_base_core::logring::init();
    posture_base_core::panics::install_hook();
    posture_video::main()
}
