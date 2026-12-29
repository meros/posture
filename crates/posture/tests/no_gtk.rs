//! `posture-idle` must not link GTK: it is why it is a binary of its own
//! (src/bin/posture-idle.rs). Nor must `posture-video`, and nothing but that
//! may link FFmpeg. layering.rs checks the manifests; this
//! checks what the linker made of them.

use std::io::Read;

#[test]
fn the_small_programs_do_not_link_gtk() {
    let has = |bin: &str, lib: &str| {
        // Asked for when it runs, not compiled in (dev/warm.sh).
        let exe = std::env::var_os(format!("CARGO_BIN_EXE_{bin}")).expect("run through cargo");
        let mut file = std::fs::File::open(exe).expect("the built binary");
        // In pieces: a debug build is over 100 MB. Each starts with the end of
        // the one before, where a name may have been cut in two.
        let (mut piece, mut kept) = (vec![0; 1 << 20], 0);
        loop {
            let n = file.read(&mut piece[kept..]).expect("the built binary");
            if n == 0 {
                return false;
            }
            let end = kept + n;
            // As text, since std's search in a string is fast in a debug build.
            if String::from_utf8_lossy(&piece[..end]).contains(lib) {
                return true;
            }
            kept = end.min(lib.len() - 1);
            piece.copy_within(end - kept..end, 0);
        }
    };
    let gtk = "libgtk-4.so";
    // The panel does link it, so the search itself works.
    assert!(has("posture", gtk));
    for lib in [gtk, "libgtk4-layer-shell.so"] {
        assert!(!has("posture-idle", lib), "{lib}");
        #[cfg(feature = "video")]
        assert!(!has("posture-video", lib), "{lib}");
    }
    let ffmpeg = "libavcodec.so";
    #[cfg(feature = "video")]
    assert!(has("posture-video", ffmpeg));
    for bin in ["posture", "posture-idle"] {
        assert!(!has(bin, ffmpeg), "{bin}");
    }
}
