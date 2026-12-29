//! `watch::folder`. A program of its own: it needs the default main loop, which
//! one test at a time can own.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

#[test]
fn a_folder_that_comes_later_is_followed_too() {
    let root = std::env::temp_dir().join(format!("pstr-watch-dir-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let context = glib::MainContext::default();
    let _owner = context.acquire().unwrap();
    let calls = Rc::new(Cell::new(0));
    let count = calls.clone();
    let dir = root.join("autostart");
    let _watch = posture_base_core::watch::folder(&dir, move || count.set(count.get() + 1));
    // Turns the loop until nothing has happened for a while.
    let settled = |more_than: i32| {
        let end = Instant::now() + Duration::from_secs(5);
        while calls.get() <= more_than && Instant::now() < end {
            context.iteration(false);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(calls.get() > more_than, "no call after {more_than}");
        let end = Instant::now() + Duration::from_millis(200);
        while Instant::now() < end {
            context.iteration(false);
            std::thread::sleep(Duration::from_millis(5));
        }
        calls.get()
    };

    std::fs::create_dir(&dir).unwrap();
    let made = settled(0);
    std::fs::write(dir.join("chat.desktop"), b"x").unwrap();
    let written = settled(made);
    std::fs::remove_file(dir.join("chat.desktop")).unwrap();
    settled(written);
    let _ = std::fs::remove_dir_all(&root);
}
