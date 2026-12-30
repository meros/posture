//! The first setting of a new account. A test program of its own: the
//! environment and the live copy belong to the whole process.

use std::time::{Duration, Instant};

use posture_model::store;

/// `posture settings set` makes `~/.config/posture` on an account that has
/// none, and the shell that runs already takes what it writes there.
#[test]
fn a_running_shell_takes_the_first_setting_of_a_new_account() {
    let home = std::env::temp_dir().join(format!("pstr-first-setting-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    // SAFETY: the only test here, before anything else has started.
    unsafe { std::env::set_var("XDG_CONFIG_HOME", &home) };

    store::init();
    store::follow_file();
    assert!(!store::with(|s| s.bar().clock_date));

    let file = store::path();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let new = file.with_extension("tmp");
    std::fs::write(&new, r#"{"bar": {"clock_date": true}}"#).unwrap();
    std::fs::rename(&new, &file).unwrap();

    let context = glib::MainContext::default();
    let end = Instant::now() + Duration::from_secs(1);
    while Instant::now() < end && !store::with(|s| s.bar().clock_date) {
        context.iteration(false);
        std::thread::sleep(Duration::from_millis(5));
    }
    let taken = store::with(|s| s.bar().clock_date);
    let _ = std::fs::remove_dir_all(&home);
    assert!(taken);
}
