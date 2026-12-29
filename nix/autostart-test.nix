# Apps that are set to open at login (crates/system/src/autostart.rs), on a computer with plain sway:
# nothing opens before a yes, everything once at the next login, and a restart of Posture changes
# nothing. A user logs in on a text console that starts sway, again and again. And what the end of a
# session leaves behind: no crash report, and nothing that the next login has to do without.
#
#   nix build -L .#autostart-test     (screenshots in ./result)
{ pkgs, module }:
let
  # An app that says that it was opened, and whether there was a tray, and stays until its compositor
  # goes.
  app = pkgs.writeShellScript "pretend-app" ''
    tray=$(${pkgs.systemd}/bin/busctl --user get-property org.kde.StatusNotifierWatcher \
      /StatusNotifierWatcher org.kde.StatusNotifierWatcher IsStatusNotifierHostRegistered 2>&1)
    echo "$1 $tray" >> /tmp/opened
    while [ -S "$SWAYSOCK" ]; do ${pkgs.coreutils}/bin/sleep 0.5; done
  '';
  entry =
    name: more:
    pkgs.writeText "${name}.desktop" ''
      [Desktop Entry]
      Type=Application
      Name=${name}
      Exec=${app} ${name} %U
      ${more}
    '';
in
pkgs.testers.runNixOSTest {
  name = "posture-autostart";
  # The button is found by its words.
  enableOCR = true;

  nodes.machine = {
    imports = [ module ];
    programs.sway.enable = true;
    programs.posture.enable = true;

    users.users.alice = {
      isNormalUser = true;
      uid = 1000;
      password = "correct horse";
    };
    # Whoever logs out is logged in again.
    services.getty.autologinUser = "alice";
    environment.loginShellInit = ''
      if [ "$(tty)" = /dev/tty1 ]; then sleep 2; exec sway; fi
    '';
    # Two that the system brings.
    environment.etc = {
      "xdg/autostart/Radio.desktop".source = entry "Radio" "";
      "xdg/autostart/Applet.desktop".source = entry "Applet" "";
    };

    virtualisation = {
      memorySize = 3072;
      cores = 2;
      qemu.options = [ "-vga none -device virtio-gpu-pci" ];
    };
    hardware.graphics.enable = true;
    environment.sessionVariables = {
      WLR_RENDERER = "pixman";
      GSK_RENDERER = "cairo";
    };
  };

  testScript = ''
    import csv
    import io
    import json
    import shlex
    import subprocess
    import tempfile

    OWN = "/home/alice/.config/autostart"
    UNITS = "/home/alice/.config/systemd/user"
    NOTE = "/run/user/1000/posture/autostart.json"
    session = ""


    def alice(command):
        env = "XDG_RUNTIME_DIR=/run/user/1000 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus"
        return f"su alice -c {shlex.quote(env + ' ' + command)}"


    def swaymsg(command):
        return machine.succeed(
            alice(f"SWAYSOCK=$(ls -t /run/user/1000/sway-ipc.*.sock | head -1) swaymsg {command}")
        )


    def logged_in():
        """A new session is up, and its Posture has decided about the apps."""
        global session
        before = session

        def there(_):
            global session
            failed, note = machine.execute(f"cat {NOTE}")
            if failed:
                return False
            # A sway of its own at every login.
            session = json.loads(note)["socket"]
            return session not in ("", before)

        retry(there, timeout_seconds=180)
        machine.succeed(alice("systemctl --user is-active posture"))
        # Sway's own bar would answer for the tray at some logins.
        machine.fail("pgrep -x swaybar")
        # What it decided takes a moment to happen.
        machine.sleep(6)


    def log_out_and_in():
        swaymsg("exit || true")
        logged_in()


    PARTS = ["posture", "posture-idle", "posture-polkit-agent"]
    REPORTS = "/home/alice/.local/state/posture/reports"


    def journal_mark():
        return machine.succeed("journalctl -n 0 --show-cursor | sed -n 's/^-- cursor: //p'").strip()


    def pids():
        return [machine.succeed(alice(f"systemctl --user show {p} -P MainPID")).strip() for p in PARTS]


    def ended_well(mark, before):
        """The login after `mark` has all of Posture anew, and the end of the one before was no crash."""
        for part, old in zip(PARTS, before):
            machine.wait_until_succeeds(alice(f"systemctl --user is-active {part}"), timeout=60)
            assert machine.succeed(alice(f"systemctl --user show {part} -P MainPID")).strip() != old, part
        machine.wait_until_succeeds(
            alice("busctl --user status org.kde.StatusNotifierWatcher"), timeout=60
        )
        swaymsg("-t get_outputs | grep -q '\"active\": true'")
        said = machine.succeed(f"journalctl --no-pager --after-cursor={shlex.quote(mark)}")
        bad = [
            line
            for line in said.splitlines()
            if "posture" in line and ("Failed with result" in line or "crash-report" in line)
        ]
        assert not bad, "\n".join(bad)
        # Ours: GTK's own portal service ends with an error whenever its display goes.
        failed = machine.succeed(
            alice("systemctl --user list-units --failed --plain --no-legend 'posture*'")
        )
        assert not failed.strip(), failed
        assert machine.execute(f"ls -A {REPORTS} | grep .")[0] != 0, "there is a crash report"


    def restart_posture():
        machine.succeed(alice("systemctl --user restart posture"))
        machine.wait_until_succeeds(
            alice("busctl --user status org.kde.StatusNotifierWatcher"), timeout=60
        )
        machine.sleep(6)


    def reboot():
        global session
        # Sway's socket is named after its process, and that number can be the
        # same after a boot. The note of the boot before is gone in any case.
        session = ""
        machine.shutdown()
        machine.start()
        logged_in()


    def opened(tray=True):
        """The apps that were opened since the last call, and that they found the tray."""
        _, said = machine.execute("cat /tmp/opened; rm -f /tmp/opened")
        apps = [line.split(maxsplit=1) for line in said.splitlines()]
        assert not tray or all(found == "b true" for _, found in apps), apps
        return sorted(name for name, _ in apps)


    def opened_by_the_session():
        """The same where the session opens them: as early or late as it likes, tray or not."""
        machine.wait_until_succeeds("test $(wc -l < /tmp/opened) -ge 3", timeout=120)
        # Time for one that is opened twice.
        machine.sleep(6)
        return opened(tray=False)


    def running(name):
        return machine.succeed(f"pgrep -u alice -f 'pretend-app {name}'").split()


    def questions():
        said = machine.succeed("cat /run/user/1000/posture/notifications-*.json || true")
        return [
            n
            for text in said.splitlines()
            for n in json.loads(text)["notifications"]
            if n["sync_tag"] == "posture-startup-apps"
        ]


    def press(label):
        """Press the button with these words, as a hand on the mouse does."""
        def find(_):
            with tempfile.NamedTemporaryFile(suffix=".png") as picture:
                machine.screenshot(picture.name)
                table = subprocess.run(
                    f"pngtopnm {picture.name} | pamscale 2 | tesseract - - --psm 11 -c debug_file=/dev/null tsv",
                    shell=True, check=True, stdout=subprocess.PIPE, text=True,
                ).stdout
            lines = {}
            for row in csv.DictReader(io.StringIO(table), delimiter="\t", quoting=csv.QUOTE_NONE):
                if row["text"] and row["text"].strip():
                    lines.setdefault((row["block_num"], row["par_num"], row["line_num"]), []).append(row)
            for words in lines.values():
                if label in " ".join(w["text"] for w in words):
                    first = next(w for w in words if w["text"] == label.split()[0])
                    x = (int(first["left"]) + int(first["width"]) // 2) // 2
                    y = (int(first["top"]) + int(first["height"]) // 2) // 2
                    for step in [f"set {x - 3} {y}", f"set {x} {y}", "press button1", "release button1"]:
                        swaymsg(f"'seat * cursor {step}'")
                        machine.sleep(1)
                    return True
            return False

        retry(find, timeout_seconds=60)


    def answer():
        return machine.succeed(alice("posture settings get startup.apps")).strip()


    machine.start()

    with subtest("without an app of the user's there is no question"):
        logged_in()
        assert questions() == []

    with subtest("a quick logout and login is no crash, and the new session has all of Posture"):
        for _ in range(3):
            # It keeps graphical-session.target up when only sway's own target is stopped.
            machine.succeed(alice("systemctl --user start xdg-desktop-portal"))
            mark, before = journal_mark(), pids()
            log_out_and_in()
            ended_well(mark, before)
        machine.screenshot("again")

    with subtest("nor is the end of a compositor that crashed"):
        machine.succeed(alice("systemctl --user start xdg-desktop-portal"))
        mark, before = journal_mark(), pids()
        machine.succeed("pkill -KILL -u alice -x sway")
        logged_in()
        ended_well(mark, before)

    with subtest("the locker of the new session locks it"):
        machine.succeed("loginctl lock-session $(loginctl show-user alice -P Display)")
        machine.wait_until_succeeds(
            "test $(loginctl show-session $(loginctl show-user alice -P Display) -P LockedHint) = yes",
            timeout=60,
        )
        machine.sleep(3)
        machine.screenshot("locked")
        machine.send_chars("correct horse\n")
        machine.wait_until_succeeds(
            "test $(loginctl show-session $(loginctl show-user alice -P Display) -P LockedHint) = no",
            timeout=60,
        )

    with subtest("a crash of Posture still gives a report, and Posture comes back"):
        [shell, idle, agent] = pids()
        # As a panic ends it. Rust ignores the first SIGSEGV that comes from outside.
        machine.succeed(f"kill -ABRT {shell}")
        machine.wait_until_succeeds(f"ls -A {REPORTS} | grep .", timeout=120)
        machine.wait_until_succeeds(
            alice("busctl --user status org.kde.StatusNotifierWatcher"), timeout=60
        )
        machine.succeed(alice("systemctl --user is-active graphical-session.target posture"))
        assert pids()[1:] == [idle, agent]
        # And the idle manager, without which nothing locks.
        machine.succeed(f"kill -KILL {idle}")
        machine.wait_until_succeeds(
            alice("systemctl --user is-active posture-idle") + f" && ! test -e /proc/{idle}", timeout=60
        )
        machine.succeed(f"rm -r {REPORTS}")
        machine.sleep(6)

    with subtest("the first app brings the question, and nothing opens"):
        machine.succeed(
            f"su alice -c 'mkdir -p {OWN}'",
            f"su alice -c 'cp ${entry "Chat" ""} {OWN}/chat.desktop'",
            f"su alice -c 'cp ${entry "Hidden" "Hidden=true"} {OWN}/hidden.desktop'",
            f"su alice -c 'cp ${entry "Elsewhere" "OnlyShowIn=GNOME;"} {OWN}/elsewhere.desktop'",
        )
        retry(lambda _: len(questions()) == 1, timeout_seconds=60)
        asked = questions()[0]
        assert asked["summary"] == "3 apps want to open when you log in", asked
        assert "Applet, Chat and Radio" in asked["body"], asked
        machine.sleep(3)
        machine.screenshot("question")

    with subtest("a restart keeps the question, and does not put it again"):
        restart_posture()
        again = questions()
        assert [n["id"] for n in again] == [asked["id"]], again
        assert len(again[0]["actions"]) == 2, again
        assert opened() == []

    with subtest("without an answer the next login asks once more, and opens nothing"):
        log_out_and_in()
        assert len(questions()) == 1
        assert opened() == []

    with subtest("a yes opens nothing in this session"):
        assert answer() == "null"
        press("Open them")
        machine.wait_until_succeeds("grep -A1 startup /home/alice/.config/posture/settings.json", timeout=20)
        assert answer() == "true"
        assert questions() == []
        restart_posture()
        assert opened() == []

    with subtest("nor does a first look late in a session, as after an update"):
        machine.succeed(f"rm {NOTE}")
        machine.sleep(120)
        restart_posture()
        machine.succeed(f"grep {session} {NOTE}")
        assert opened() == []

    with subtest("the next login opens each app once, with a tray"):
        # What came and went since the user's manager started counts too.
        machine.succeed(
            f"su alice -c 'cp ${entry "Notes" ""} {OWN}/notes.desktop'",
            f"su alice -c 'printf \"[Desktop Entry]\\nHidden=true\\n\" > {OWN}/Applet.desktop'",
        )
        log_out_and_in()
        assert (now := opened()) == ["Chat", "Notes", "Radio"], now
        machine.succeed(alice("systemctl --user is-active xdg-desktop-autostart.target"))

    with subtest("a restart neither stops nor opens an app"):
        chat, notes = running("Chat"), running("Notes")
        machine.succeed("pkill -u alice -f 'pretend-app Radio'")
        restart_posture()
        machine.succeed(alice("systemctl --user daemon-reload"))
        restart_posture()
        assert (running("Chat"), running("Notes")) == (chat, notes)
        assert opened() == []
        machine.fail("pgrep -u alice -f 'pretend-app Radio'")

    with subtest("a quick login after that opens them once more"):
        # sway can leave the session's target up behind it, and linger does.
        machine.succeed("loginctl enable-linger alice")
        log_out_and_in()
        assert (now := opened()) == ["Chat", "Notes", "Radio"], now
        restart_posture()
        assert opened() == []
        machine.succeed("loginctl disable-linger alice")

    with subtest("after a boot they open once more"):
        reboot()
        assert (now := opened()) == ["Chat", "Notes", "Radio"], now

    with subtest("once, too, in a session that opens them itself"):
        machine.succeed(
            f"su alice -c 'mkdir -p {UNITS}/sway-session.target.wants'",
            f"su alice -c 'ln -s /etc/systemd/user/xdg-desktop-autostart.target {UNITS}/sway-session.target.wants/'",
        )
        reboot()
        assert (now := opened_by_the_session()) == ["Chat", "Notes", "Radio"], now
        machine.fail(alice("systemctl --user is-active posture-autostart.target"))
        # And there is nothing to ask. A boot, since a quick login finds the
        # session's targets still up, and then the session opens nothing anew.
        machine.succeed(alice("posture settings reset startup"))
        reboot()
        assert (now := opened_by_the_session()) == ["Chat", "Notes", "Radio"], now
        assert questions() == []

    with subtest("a system without the unit has no question, and its shell runs"):
        machine.succeed(
            f"rm -r {UNITS}/sway-session.target.wants",
            f"su alice -c 'ln -s /dev/null {UNITS}/posture-autostart.target'",
            "sync",
        )
        machine.shutdown()
        machine.start()
        machine.wait_until_succeeds(alice("systemctl --user is-active posture"), timeout=180)
        machine.wait_until_succeeds(
            alice("busctl --user status org.kde.StatusNotifierWatcher"), timeout=60
        )
        machine.sleep(8)
        assert questions() == [] and opened() == []
        assert machine.succeed(alice("systemctl --user show posture -P NRestarts")).strip() == "0"
  '';
}
