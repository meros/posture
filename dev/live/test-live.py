#!/usr/bin/env python3
"""Developer tool, tested: dev/live/live.sh, what it installs and when, and that it restarts nothing under a lock.

Git is real. GitHub, Nix, systemd, logind and Poise are stand-ins that read and write files.
"""

import fcntl
import json
import os
import shutil
import signal
import socket
import subprocess
import tempfile
import time
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

DEV = Path(__file__).resolve().parent.parent
BASH = shutil.which("bash")

# $T/log has what changed something, in order. $T/runs is what the services run.
STUBS = {
    "gh": 'cat "$T/github"',
    "systemd-ac-power": '[ ! -e "$T/battery" ]',
    "notify-send": 'echo "told $*" >>"$T/log"',
    "posture-in-use": """
s="$(readlink -f "$HOME/.local/state/nix/profiles/posture")"
if [ -e "$s" ] && [ ! -e "$T/system-newer" ]; then echo "$s $(cut -d' ' -f3 "$s/commit")"
else echo "$T/store/system $(cat "$T/system")"; fi""",
    # build --out-link LINK --expr "... ?rev=SHA ...", or build --profile PROFILE STORE
    "nix": """
last="${@: -1}"
case "$*" in
  *--out-link*) sha="${last#*rev=}"; sha="${sha:0:40}"; s="$T/store/$sha"
    echo "build $sha" >>"$T/log"
    [ ! -e "$T/no-build" ] || exit 1
    mkdir -p "$s/bin"; echo "1 2.44 $sha" >"$s/commit"
    printf '#!%s\\nexit 0\\n' "$BASH" >"$s/bin/posture"; chmod +x "$s/bin/posture"
    while [ "$1" != --out-link ]; do shift; done; ln -sfn "$s" "$2" ;;
  *--profile*) while [ "$1" != --profile ]; do shift; done
    n=$(( $(ls -d "$2"-*-link 2>/dev/null | wc -l) + 1 ))
    ln -s "$last" "$2-$n-link"; ln -sfn "posture-$n-link" "$2"; echo "profile $(basename "$last")" >>"$T/log" ;;
esac""",
    "nix-env": """
p="$2"; n="$(readlink "$p")"; n="${n#posture-}"; n="${n%-link}"
case "$3" in
  --rollback) n=$((n - 1)); [ -e "$p-$n-link" ] || exit 1 ;;
  --switch-generation) n="$4" ;;
  *) exit 0 ;;
esac
ln -sfn "posture-$n-link" "$p"; echo "generation $n" >>"$T/log" """,
    "systemctl": """
case "$2" in
  restart) [ ! -e "$T/switch" ] || . "$T/switch"
    posture-in-use | cut -d' ' -f1 >"$T/runs"; echo "restart $(basename "$(cat "$T/runs")")" >>"$T/log"
    [ ! -e "$T/lock-at-restart" ] || echo yes >"$T/poise-locked" ;;
  show) [ "$5" != FragmentPath ] || { echo "$T/unit"; exit; }
    broken="$(grep -cxF "$(basename "$(cat "$T/runs")")" "$T/broken")"
    [ "$5" = NRestarts ] && { echo $(($(cat "$T/crashes") + broken)); exit; }
    # The services of a version that is broken do not run.
    [ "$broken" = 0 ] || { echo 0; exit; }
    case "$3" in posture-idle*) echo 11 ;; posture.*) echo 12 ;; *) echo 13 ;; esac ;;
esac""",
    "busctl": 'echo PID=12',
    "pgrep": 'case "$*" in "-P "*) echo 14 ;; *polkit-agent-he) [ -e "$T/helper" ] ;; '
             '*switch-to-conf*) [ -e "$T/switching" ] ;; *) [ -e "$T/records" ] ;; esac',
    "loginctl": """
case "$*" in
  "show-user "*Display) echo 1 ;;
  "show-user "*) echo 1 2 ;;
  "show-session 1 -P Type") echo wayland ;;
  "show-session "*" -P Type") echo unspecified ;;
  *State) echo active ;;
  *LockedHint) cat "$T/hint" ;;
  # The new idle manager hears the second one.
  "lock-session 1") echo lock-session >>"$T/log"
    [ "$(grep -c lock-session "$T/log")" -lt 2 ] || echo yes >"$T/hint" ;;
esac""",
    "poise-host": '[ ! -e "$T/poise-silent" ] || exit 1; '
    'l=false; [ "$(cat "$T/poise-locked")" = no ] || l=true; '
    'echo "{\\"locked\\": $l, \\"lock\\": \\"unlocked\\", \\"switching\\": false}"',
}


class Live(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(prefix="pl-")
        self.addCleanup(folder.cleanup)
        self.t = t = Path(folder.name)
        self.repo = t / "repo"
        self.env = {
            "PATH": f"{t}/bin:{os.environ['PATH']}", "T": str(t), "BASH": BASH, "HOME": f"{t}/home",
            "XDG_RUNTIME_DIR": f"{t}/run", "POSTURE_LIVE_POLL": "0.05", "POSTURE_LIVE_WATCH": "0",
            "POSTURE_LIVE_START": "1", "POSTURE_LIVE_PRESSURE": f"{t}/pressure",
            "POSTURE_LIVE_PROC": f"{t}/proc", "POSTURE_LIVE_SOCKETS": f"{t}/sockets",
            "GIT_CONFIG_GLOBAL": "/dev/null",
            **{f"GIT_{who}_{what}": "t@t" for who in ("AUTHOR", "COMMITTER") for what in ("NAME", "EMAIL")},
        }
        for name in ("bin", "home", "run/posture/asking", "store/system/bin", "repo/crates/ui", "repo/dev"):
            (t / name).mkdir(parents=True)
        for name, body in STUBS.items():
            self.program(t / "bin" / name, body)
        # Every process of a service is the program that $T/runs names.
        for pid in (11, 12, 13, 14):
            (t / "proc" / str(pid)).mkdir(parents=True)
        self.program(t / "bin/readlink", f'case "$1" in "$T"/proc/*) echo "$(cat "$T/runs")/bin/posture" ;; '
                     f'*) exec {shutil.which("readlink")} "$@" ;; esac')
        self.write("sockets", f"0: 2 0 00010000 0001 01 1 {t}/run/wayland-1.host\n")
        host = socket.socket(socket.AF_UNIX)
        self.addCleanup(host.close)
        host.bind(f"{t}/run/wayland-1.host")

        self.git("init", "-q", "-b", "main", ".")
        (self.repo / "dev/live").mkdir()
        for name in ("live/live.sh", "changed.sh"):
            shutil.copy(DEV / name, self.repo / "dev" / name)
        self.program(self.repo / "dev/gate.sh", 'echo measure >>"$T/log"; '
                     'while [ -e "$T/hold" ]; do sleep 0.05; done; exit "$(cat "$T/gate")"')
        self.system = self.commit("the system's")
        self.git("clone", "-q", "--bare", ".", f"{t}/origin")
        self.git("remote", "add", "origin", f"{t}/origin")
        self.git("fetch", "-q", "origin")
        self.write("system", self.system)
        self.write("runs", f"{t}/store/system")
        for name, text in {"log": "", "hint": "no", "poise-locked": "no", "gate": "0", "broken": "", "crashes": "0"}.items():
            self.write(name, text)
        self.states = {}

    def program(self, path, body):
        path.write_text(f"#!{BASH}\n{body}\n")
        path.chmod(0o755)

    def write(self, name, text):
        # In one step: the script may read it at this moment.
        (self.t / "tmp").write_text(text)
        (self.t / "tmp").rename(self.t / name)

    def git(self, *args):
        return subprocess.run(["git", *args], cwd=self.repo, env=self.env, check=True,
                              capture_output=True, text=True).stdout.strip()

    def commit(self, subject, file="docs/x.md"):
        path = self.repo / file
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(subject)
        self.git("add", ".")
        self.git("commit", "-q", "-m", subject)
        return self.git("rev-parse", "HEAD")

    def merge(self, subject, main="success", file="docs/x.md", checks="success"):
        """A new commit of main, with what GitHub says about it. The checkout stays behind."""
        at = self.git("rev-parse", "HEAD")
        # Not by the name of the remote: that moves origin/main here too, and the script's fetch at the same
        # moment then fails.
        origin = f"{self.t}/origin"
        self.git("checkout", "-q", "--detach", self.git("--git-dir", origin, "rev-parse", "main"))
        sha = self.commit(subject, file)
        self.git("push", "-q", origin, "HEAD:main")
        self.git("checkout", "-q", "main")
        self.assertEqual(self.git("rev-parse", "HEAD"), at)
        self.github(sha, main, checks)
        return sha

    def github(self, sha, main, checks="success"):
        self.states[sha] = (checks, main)
        self.write("github", json.dumps([
            {"headSha": sha, "workflowName": name, "event": "push", "createdAt": "2026-01-01T00:00:00Z",
             "status": "in_progress" if state == "pending" else "completed",
             "conclusion": "" if state == "pending" else state}
            for sha, states in self.states.items() for name, state in zip(("Checks", "Main"), states)
        ]))

    def start(self, *args):
        process = subprocess.Popen([BASH, str(self.repo / "dev/live/live.sh"), *args], env=self.env, text=True,
                                   stdout=subprocess.PIPE, stderr=subprocess.STDOUT, start_new_session=True)
        self.addCleanup(process.stdout.close)
        self.addCleanup(process.wait)
        self.addCleanup(process.kill)
        return process

    def run_live(self, *args, code=0):
        process = self.start(*args)
        out = process.communicate(timeout=30)[0]
        self.assertEqual(process.returncode, code, out)
        return out

    def log(self, *kinds):
        """What happened since the last look, of these kinds."""
        lines = (self.t / "log").read_text().splitlines()
        self.write("log", "")
        return [line for line in lines if not kinds or line.split()[0] in kinds]

    def until(self, text):
        for _ in range(200):
            if text in (self.t / "log").read_text():
                return
            time.sleep(0.05)
        self.fail(f"no {text!r} in {(self.t / 'log').read_text()!r}")

    def installed(self):
        first = self.merge("first")
        self.run_live(first)
        self.log()
        return first

    def test_by_hand_only_what_passed(self):
        good = self.merge("good")
        self.assertIn("LIVE", self.run_live(good))
        self.assertEqual(self.log(), [f"build {good}", f"profile {good}", f"restart {good}"])
        self.assertEqual(self.git("rev-parse", "HEAD"), good)
        for state in ("pending", "failure", "cancelled"):
            self.assertIn("GitHub has not passed", self.run_live(self.merge(state, state), code=2))
        self.assertIn("GitHub has not passed", self.run_live(self.merge("checks", checks="failure"), code=2))
        self.git("checkout", "-q", "--detach")
        self.assertIn("is not on main", self.run_live(self.commit("mine"), code=2))
        self.assertEqual(self.log(), [])

    def test_the_timer_takes_the_newest_that_passed(self):
        self.merge("old")
        self.assertIn("nothing was installed by hand", self.run_live("--auto"))
        self.assertEqual(self.log(), [])
        self.installed()
        self.merge("skipped by GitHub's newest", "cancelled")
        good = self.merge("good")
        self.merge("bad", "failure")
        self.assertIn("no newer commit", self.run_live("--auto"))
        self.assertEqual(self.log("restart", "told"), [f"restart {good}", "told --app-name Posture --icon posture --urgency low Posture was updated good"])
        self.assertIn("no newer commit", self.run_live("--auto"))
        (self.t / "home/.config/posture").mkdir(parents=True)
        (self.t / "home/.config/posture/no-live").touch()
        self.merge("off")
        self.assertIn("off", self.run_live("--auto"))
        self.assertEqual(self.log(), [])

    def test_prepared_while_github_tests_it(self):
        self.installed()
        new = self.merge("new", "pending")
        live = self.start("--auto")
        self.until("build")
        time.sleep(0.5)
        self.assertEqual(self.log(), [f"build {new}"])
        self.github(new, "success")
        live.communicate(timeout=30)
        self.assertEqual(self.log("build", "restart"), [f"restart {new}"])

    def test_nothing_changes_while_something_is_in_the_way(self):
        self.installed()
        asking = "run/posture/asking"

        def with_file(name):
            return lambda: (self.t / name).touch(), lambda: (self.t / name).unlink()

        def with_lock(name):
            file = open(self.t / name, "w")
            self.addCleanup(file.close)
            return lambda: fcntl.flock(file, fcntl.LOCK_EX), file.close

        def with_text(name, yes):
            return lambda: self.write(name, yes), lambda: self.write(name, "no")

        for n, (what, (begin, end)) in enumerate({
            "logind": with_text("hint", "yes"),
            "logind is silent": with_text("hint", ""),
            "the compositor alone": with_text("poise-locked", "yes"),
            "the compositor is silent": with_file("poise-silent"),
            "a password": with_lock(f"{asking}/1-0"),
            "a password in an older version": with_file("helper"),
            "a recording": with_file("records"),
            "a system switch": with_file("switching"),
        }.items()):
            with self.subTest(what):
                begin()
                new = self.merge(f"new {n}")
                live = self.start("--auto")
                self.until("build")
                time.sleep(0.6)
                self.assertEqual(self.log(), [f"build {new}"])
                end()
                live.communicate(timeout=30)
                self.assertEqual(self.log("profile", "restart"), [f"profile {new}", f"restart {new}"])

    def test_a_dead_question_and_a_dead_compositor_do_not_hold_it(self):
        self.installed()
        # Its process number belongs to another program by now.
        (self.t / f"run/posture/asking/{os.getpid()}-0").touch()
        (self.t / "poise-silent").touch()
        self.write("sockets", "")
        new = self.merge("new")
        self.run_live("--auto")
        self.assertEqual(self.log("restart"), [f"restart {new}"])

    def test_waits_while_poise_is_being_installed(self):
        new = self.merge("new")
        with open(self.t / "run/desktop-switch.lock", "w") as other:
            fcntl.flock(other, fcntl.LOCK_EX)
            process = self.start(new)
            for line in process.stdout:
                if "another installer" in line:
                    break
            time.sleep(0.3)
            self.assertEqual(self.log("restart"), [])
        out = process.communicate(timeout=30)[0]
        self.assertEqual((process.returncode, self.log("restart")), (0, [f"restart {new}"]), out)

    def test_a_lock_while_it_waits_for_another_installer(self):
        new = self.merge("new")
        with open(self.t / "run/desktop-switch.lock", "w") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            process = self.start(new)
            for line in process.stdout:
                if "another installer" in line:
                    break
            self.write("hint", "yes")
            fcntl.flock(lock, fcntl.LOCK_UN)
            for line in process.stdout:
                if "the screen is locked" in line:
                    break
            # The other installer can have its turn while this one waits for the unlock.
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            fcntl.flock(lock, fcntl.LOCK_UN)
            self.assertEqual(self.log("restart"), [])
        self.write("hint", "no")
        out = process.communicate(timeout=30)[0]
        self.assertEqual((process.returncode, self.log("restart")), (0, [f"restart {new}"]), out)

    def test_the_wait_for_another_installer_ends(self):
        new = self.merge("new")
        self.env["POSTURE_LIVE_TURN"] = "1"
        with open(self.t / "run/desktop-switch.lock", "w") as other:
            fcntl.flock(other, fcntl.LOCK_EX)
            self.run_live(new)
        self.assertEqual(self.log("restart"), [f"restart {new}"])

    def test_a_lock_in_the_moment_of_the_restart_gets_its_lock_screen(self):
        (self.t / "lock-at-restart").touch()
        new = self.merge("new")
        self.run_live(new)
        self.assertEqual(self.log("restart", "lock-session"), [f"restart {new}", "lock-session", "lock-session"])

    def test_one_that_does_not_start_goes_back(self):
        first = self.installed()
        bad = self.merge("bad")
        self.write("broken", bad)
        out = self.run_live("--auto")
        self.assertIn(f"{bad[:12]} failed", out)
        self.assertEqual(self.log("profile", "generation", "restart"),
                         [f"profile {bad}", f"restart {bad}", "generation 1", f"restart {first}"])
        # Not again, but the next one.
        self.run_live("--auto")
        self.assertEqual(self.log("restart"), [])
        good = self.merge("good")
        self.run_live("--auto")
        self.assertEqual(self.log("restart"), [f"restart {good}"])

    def test_the_first_one_that_does_not_start_goes_back_to_the_system(self):
        bad = self.merge("bad")
        self.write("broken", bad)
        self.run_live(bad, code=1)
        self.assertEqual(self.log("restart"), [f"restart {bad}", "restart system"])

    def test_one_that_keeps_crashing_goes_back(self):
        first = self.installed()
        self.merge("bad")
        self.run_live("--auto")
        self.log()
        self.write("crashes", "3")
        self.program(self.t / "bin/nix-env", STUBS["nix-env"] + '\necho 0 >"$T/crashes"')
        self.run_live("--auto")
        self.assertEqual(self.log("generation", "restart"), ["generation 1", f"restart {first}"])
        self.run_live("--auto")
        self.assertEqual(self.log("restart"), [])

    def test_a_newer_system_is_left_alone(self):
        self.installed()
        (self.t / "system-newer").touch()
        new = self.merge("new")
        self.assertIn("the system starts", self.run_live(new, code=1))
        self.assertEqual(self.log("profile", "generation", "restart"), [f"profile {new}", "generation 1"])

    def switch(self, more=""):
        """The system is switched in the middle of the next restart, which stops the services once."""
        self.write("unit-1", "")
        (self.t / "unit").symlink_to("unit-1")
        self.write("switch", f'rm "$T/switch"; ln -sfn unit-2 "$T/unit"; {more}\n'
                   'echo "switch" >>"$T/log"; echo nothing >"$T/runs"; exit')

    def test_a_system_switch_meanwhile_is_no_fault_of_the_new_version(self):
        self.installed()
        new = self.merge("new")
        self.switch()
        self.assertIn("LIVE", self.run_live("--auto"))
        self.assertEqual(self.log("switch", "restart", "generation"), ["switch", f"restart {new}"])

    def test_systemctl_loses_its_connection_and_the_services_restart_all_the_same(self):
        self.installed()
        new = self.merge("new")
        self.write("switch", 'rm "$T/switch"; posture-in-use | cut -d" " -f1 >"$T/runs"\n'
                   'echo "restart $(basename "$(cat "$T/runs")")" >>"$T/log"; exit 1')
        self.assertIn("LIVE", self.run_live("--auto"))
        self.assertEqual(self.log("restart", "generation"), [f"restart {new}"])

    def test_a_system_switch_meanwhile_that_brings_a_newer_one_wins(self):
        self.installed()
        new = self.merge("new")
        newer = self.merge("newer", "pending")
        self.switch(f'touch "$T/system-newer"; echo {newer} >"$T/system"')
        self.assertIn("a system switch brought", self.run_live(new, code=1))
        self.assertEqual(self.log("switch", "restart", "generation", "told"), ["switch", "restart system"])
        self.assertIn("up to date", self.run_live("--auto"))

    def test_a_system_that_is_newer_already_is_no_failure(self):
        self.installed()
        new = self.merge("new")
        self.write("system", self.merge("newer"))
        (self.t / "system-newer").touch()
        self.assertIn("the system has a newer one", self.run_live(new, code=1))
        self.assertEqual(self.log("restart", "told"), [])

    def test_back_by_hand(self):
        first = self.installed()
        self.merge("second")
        self.run_live("--auto")
        self.log()
        self.run_live("--back")
        self.assertEqual(self.log("restart"), [f"restart {first}"])
        self.run_live("--auto")
        self.assertEqual(self.log("restart"), [])
        self.run_live("--back")
        self.assertEqual(self.log("restart"), ["restart system"])
        self.run_live("--back", code=2)

    def test_measures_what_draws(self):
        self.installed()
        new = self.merge("draws", file="crates/ui/a.rs")
        self.run_live("--auto")
        self.assertEqual(self.log("measure", "restart"), ["measure", f"restart {new}"])
        # The next one is compared with that one.
        self.merge("no picture")
        self.run_live("--auto")
        self.assertEqual(self.log("measure"), [])

        self.write("gate", "1")
        self.merge("slow", file="crates/ui/c.rs")
        self.assertIn("twice", self.run_live("--auto"))
        self.assertEqual(self.log("measure", "restart"), ["measure", "measure"])

    def test_on_battery_it_installs_first_and_measures_later(self):
        self.installed()
        kinds = lambda: [" ".join(line.split()[:2]) for line in self.log("measure", "restart", "told")]
        updated = "told --app-name"
        (self.t / "battery").touch()
        one = self.merge("one draws", file="crates/ui/a.rs")
        self.assertIn("not yet measured", self.run_live("--auto"))
        self.assertEqual(kinds(), [f"restart {one}", updated])
        two = self.merge("two does not")
        self.run_live("--auto")
        self.assertEqual(kinds(), [f"restart {two}", updated])
        status = self.run_live("--status")
        self.assertIn("one draws", status)
        self.assertNotIn("two does not", status.split("measured:")[1])

        # On mains power, but busy: again later. Then once for both.
        (self.t / "battery").unlink()
        self.write("gate", "3")
        self.assertIn("busy", self.run_live("--auto"))
        self.write("gate", "0")
        self.calm_again()
        self.assertIn("measured: good", self.run_live("--auto"))
        self.run_live("--auto")
        self.assertEqual(kinds(), ["measure", "measure"])
        self.assertNotIn("measured", self.run_live("--status"))

        # Too slow: it stays, and the owner hears which commits it can be, once.
        (self.t / "battery").touch()
        slow = self.merge("three draws", file="crates/ui/c.rs")
        self.run_live("--auto")
        self.assertEqual(kinds(), [f"restart {slow}", updated])
        (self.t / "battery").unlink()
        self.write("gate", "1")
        self.run_live("--auto")
        log = self.log()
        self.assertEqual([line.split()[0] for line in log], ["measure", "measure", "told"])
        self.assertIn("three draws", log[-1])
        self.assertNotIn("one draws", log[-1])
        self.run_live("--auto")
        self.assertEqual(self.log(), [])
        self.assertIn("too slowly", self.run_live("--status"))

    def calm_again(self):
        busy = self.t / "home/.local/state/posture/live/busy"
        os.utime(busy, (time.time() - 1900,) * 2)

    def test_a_busy_computer_installs_after_one_try_and_measures_when_it_is_calm(self):
        self.installed()
        self.write("gate", "3")
        busy = self.merge("busy", "pending", file="crates/ui/b.rs")
        live = self.start("--auto")
        self.until("measure")
        # Looks again and again while GitHub tests it, and measures no more.
        time.sleep(2)
        self.github(busy, "success")
        live.communicate(timeout=30)
        self.assertEqual(self.log("measure", "restart"), ["measure", f"restart {busy}"])
        self.write("gate", "0")
        self.run_live("--auto")
        self.calm_again()
        self.write("pressure", "some avg10=1.00 avg60=35.12 avg300=9.00 total=1\n")
        self.assertIn("not yet measured", self.run_live("--auto"))
        self.assertEqual(self.log("measure"), [])
        self.write("pressure", "some avg10=90.00 avg60=3.12 avg300=9.00 total=1\n")
        self.assertIn("measured: good", self.run_live("--auto"))
        self.assertEqual(self.log("measure"), ["measure"])

    def test_what_is_ready_is_installed_while_a_newer_one_is_prepared(self):
        self.installed()
        self.write("hint", "yes")
        ready = self.merge("ready", file="crates/ui/a.rs")
        live = self.start("--auto")
        state = self.t / "home/.local/state/posture/live" / ready
        for _ in range(200):
            if state.exists() and state.read_text().startswith("ready"):
                break
            time.sleep(0.05)
        # The next look finds a newer one.
        os.killpg(live.pid, signal.SIGKILL)
        (self.t / "hold").touch()
        self.log()
        newer = self.merge("newer", file="crates/ui/b.rs")
        live = self.start("--auto")
        self.until("measure")
        time.sleep(0.5)
        self.assertEqual(self.log("restart"), [])
        self.write("hint", "no")
        self.until("told")
        self.assertEqual(self.log("restart"), [f"restart {ready}"])
        # A measurement that the restart disturbed says nothing about the newer one.
        self.write("gate", "1")
        (self.t / "hold").unlink()
        self.assertNotIn("attempt", live.communicate(timeout=30)[0])
        self.write("gate", "0")
        self.run_live("--auto")
        self.assertEqual(self.log("measure", "restart"), ["measure", f"restart {newer}"])

    def test_what_is_ready_is_installed_when_the_newer_one_fails(self):
        self.installed()
        self.write("hint", "yes")
        ready = self.merge("ready", "pending")
        live = self.start("--auto")
        self.until("build")
        time.sleep(0.5)
        self.merge("too slow", file="crates/ui/b.rs")
        self.write("gate", "1")
        self.github(ready, "success")
        self.until("twice")
        time.sleep(0.5)
        self.assertEqual(self.log("restart"), [])
        self.write("hint", "no")
        live.communicate(timeout=30)
        self.assertEqual(self.log("restart"), [f"restart {ready}"])

    def test_after_going_back_nothing_older_comes_in(self):
        first = self.installed()
        self.merge("skipped")
        self.merge("left")
        self.run_live("--auto")
        self.run_live("--back")
        self.log()
        self.run_live("--auto")
        self.assertEqual(self.log("build", "restart"), [])
        self.assertIn(first, (self.t / "runs").read_text())
        new = self.merge("new")
        self.run_live("--auto")
        self.assertEqual(self.log("restart"), [f"restart {new}"])

    def test_built_on_battery_and_installed_on_mains_power_is_measured_first(self):
        self.installed()
        (self.t / "battery").touch()
        new = self.merge("new", "pending", file="crates/ui/a.rs")
        live = self.start("--auto")
        self.until("build")
        time.sleep(0.5)
        self.assertEqual(self.log("measure", "restart"), [])
        (self.t / "battery").unlink()
        self.until("measure")
        self.github(new, "success")
        live.communicate(timeout=30)
        self.assertEqual(self.log("measure", "restart"), ["measure", f"restart {new}"])


if __name__ == "__main__":
    names = unittest.defaultTestLoader.getTestCaseNames(Live)
    # Each has a folder of its own, and mostly waits.
    with ThreadPoolExecutor(8) as pool:
        results = list(pool.map(lambda name: unittest.TextTestRunner(verbosity=0).run(Live(name)), names))
    raise SystemExit(0 if all(r.wasSuccessful() for r in results) else 1)
