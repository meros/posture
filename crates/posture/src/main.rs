use std::os::unix::process::CommandExt;

/// Become `posture-idle`, the binary beside this one that does not link
/// GTK. Returns only when that failed: a session without an idle manager
/// never locks, so the caller then runs it in this process.
fn exec_idle() {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe.with_file_name("posture-idle"),
        Err(e) => {
            log::warn!("idle: current_exe failed ({e}); running in the main binary");
            return;
        }
    };
    let e = std::process::Command::new(&exe).exec();
    log::warn!(
        "idle: {} did not start ({e}); running in the main binary",
        exe.display()
    );
}

/// `posture 0.1.0 (0123456789ab)`; a `cargo build` has no commit.
fn version(rev: Option<&'static str>) -> String {
    posture_base_core::build::set_rev(rev);
    let version = env!("CARGO_PKG_VERSION");
    match posture_base_core::build::rev() {
        Some(_) => format!(
            "posture {version} ({})",
            posture_base_core::build::short_rev()
        ),
        None => format!("posture {version}"),
    }
}

/// What `posture --help` prints: the commands of docs/COMMANDS.md. The words
/// that only Posture's own parts use are not here.
const HELP: &str = "\
Usage: posture [COMMAND]

Without a command: open or close the launcher, or start the shell.

  toggle                     open or close the launcher
  launcher                   open the launcher
  page PREFIX                open a page, such as :wifi or :look
  keybinds [show|hide]       the list of keys
  screenshot [region|window|screen|pick|record]
  pin [region]               keep the workspace, or a part of a window, in sight
  label [clear]              name the workspace
  osd --output-volume raise|lower|mute-toggle
  osd --input-volume mute-toggle
  osd --brightness raise|lower
  report [region|window|screen|none]
                             save a problem report on this computer

  settings [get|set|...]     read and change settings: posture settings --help
  lock                       lock the screen
  lock --check               could the lock be opened again?
  dmenu [--prompt TEXT]      pick a line of standard input
  share                      the chooser for screen sharing, run by the portal
  --version

More: https://github.com/meros/posture/blob/main/docs/COMMANDS.md";

fn main() {
    // Before the logger, the panic note and the settings: it only prints.
    if matches!(std::env::args().nth(1).as_deref(), Some("--version" | "-V")) {
        println!("{}", version(option_env!("POSTURE_REV")));
        return;
    }
    if matches!(
        std::env::args().nth(1).as_deref(),
        Some("--help" | "-h" | "help")
    ) {
        println!("{HELP}");
        return;
    }
    // Before anything reads the environment.
    let fp_verify = std::env::args().nth(1).as_deref() == Some("fp-verify");
    if fp_verify {
        posture_fp::verify::forget_the_caller();
    }
    // Allocator arenas and the Vulkan drivers to load, while the process is
    // still one thread (crates/base-core/src/process_tune.rs).
    posture_base_core::process_tune::init();
    // The commit this binary was built from (crates/base-core/src/build.rs). Read
    // here, in the one small crate, so a new commit rebuilds only this crate.
    posture_base_core::build::set_rev(option_env!("POSTURE_REV"));
    // env_logger, plus the tail a report attaches (crates/base-core/src/logring.rs).
    // The elevation agent logs each request it answers and why it ended;
    // the journal keeps those by default (the rest keep env_logger's).
    if std::env::args().nth(1).as_deref() == Some("polkit-agent") {
        posture_base_core::logring::init_with_default("info,zbus=warn,tracing=warn");
    } else {
        posture_base_core::logring::init();
    }
    // A panic note for the crash reporter (crates/base-core/src/panics.rs).
    // Not from fp-verify: root without a home would write it under /tmp, where
    // others can put a link in its way.
    if !fp_verify {
        posture_base_core::panics::install_hook();
    }
    // Files saved as swaypplet, before anything reads them.
    posture_base_core::paths::adopt_former_name();

    // The words below run a process of their own (the polkit agent, the
    // lock screen…). Anything else falls through to
    // `posture_app::run`, which hands it to the running panel as a
    // request (`launcher`, `osd`, `jump`, `pin`, …; crates/app/src/command.rs).
    let mut args = std::env::args();
    let _argv0 = args.next();
    match args.next().as_deref() {
        Some("polkit-agent") => posture_polkit::run(),
        // ext-session-lock screen locker — standalone process, no GApplication.
        Some("lock") => posture_lock::run(args),
        // greetd greeter — standalone process reusing the lock UI.
        Some("greet") => posture_greet::run(),
        // idle manager (swayidle replacement) — standalone process, no GTK
        // (src/bin/posture-idle.rs).
        Some("idle") => {
            exec_idle();
            posture_idle::run()
        }
        // The settings file from a keybind or a script — standalone, no GTK,
        // never a request to the panel (crates/app/src/settings_cli.rs).
        Some("settings") => posture_app::settings_cli::run(args),
        // Root fingerprint agent for the greeter (see crates/fp/src/agent.rs) and
        // its pam_exec token-check counterpart in greetd's PAM stack.
        Some("fp-agent") => posture_fp::agent::run_agent(),
        Some("fp-check") => posture_fp::agent::run_check(),
        // The fingerprint channel of the sudo card's PAM module:
        // one verification of a named user, started and killed by the PAM
        // module racing it against the camera and the password prompt.
        Some("fp-verify") => posture_fp::verify::run(args),
        // Fast user switching: the host command behind every picker chip, and
        // a usable CLI from a getty when the graphical side is unhappy.
        Some("switch-user") => posture_switch_user::run(args),
        // Root D-Bus shim standing in for GDM, so GNOME's "Switch User…"
        // reaches the same greeter as everything else.
        Some("gdm-shim") => posture_switch_user::gdm_shim::run(),
        // dmenu-style picker — thin client to the panel's picker server,
        // with a standalone GTK fallback when no panel is listening.
        Some("dmenu") => posture_dmenu::run(args),
        // The chooser xdg-desktop-portal-wlr runs when an app asks to share
        // a screen or a window: the same shape, a client of the panel with a
        // picker of its own to fall back on.
        Some("share") => {
            posture_app::settings_cli::load();
            posture_share::run(args)
        }
        // What systemd's OnFailure= runs when the panel dies: collect, sign,
        // save on this computer (crates/quality/src/crash.rs). No GTK.
        Some("crash-report") => posture_quality::crash::run(args),
        // The labels the bar draws for the named workspaces, as JSON. No GTK.
        Some("workspace-labels") => {
            posture_app::settings_cli::load();
            posture_base_core::sway::workspace::labels_cli(args)
        }
        // Dev-only: render one component (or the whole panel) in a plain window
        // for visual validation. See crates/app/src/preview.rs and dev/render.sh.
        Some("--preview") => posture_app::preview::run(args.next().as_deref().unwrap_or("panel")),
        _ => posture_app::run(),
    }
}
