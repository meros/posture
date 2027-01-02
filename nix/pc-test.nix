# Posture on somebody else's computer: a desktop PC without a battery, a backlight, Wi-Fi, Bluetooth
# or a fingerprint reader, a user who is not the first one and whose password is empty, SDDM, and a
# lock screen that dies. Then docs/INSTALL.md further on: a sway config of the user's own, a user who
# does not want Posture, and removal. What nix/install-test.nix has is not here again.
#
#   nix build -L .#pc-test     (screenshots in ./result)
{ pkgs, module }:
pkgs.testers.runNixOSTest {
  name = "posture-pc";

  nodes.machine = {
    imports = [ module ];

    programs.sway.enable = true;
    programs.posture.enable = true;
    # Seconds, where a person has minutes. The lock comes from the test.
    programs.posture.settings.idle = {
      lock_after_s = 0;
      suspend_after_s = 10;
    };

    users.users.kim = {
      isNormalUser = true;
      uid = 1234;
      hashedPassword = "";
    };
    # Another login screen than in the install test, with its own way to a session.
    services.displayManager = {
      sddm = {
        enable = true;
        wayland.enable = true;
      };
      defaultSession = "sway";
      autoLogin.user = "kim";
    };

    # "Remove" in the guide.
    specialisation.removed.configuration.programs.posture.enable = pkgs.lib.mkForce false;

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
    import json
    import shlex


    def kim(command):
        env = "XDG_RUNTIME_DIR=/run/user/1234 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1234/bus"
        return f"su kim -c {shlex.quote(env + ' ' + command)}"


    def idle_says(text, count=1):
        machine.wait_until_succeeds(
            f"test $(journalctl -b --no-pager -t posture-idle | grep -c -- {shlex.quote(text)}) -ge {count}",
            timeout=120,
        )


    def sway(command):
        return kim(f"sh -c 'SWAYSOCK=$(ls -t /run/user/1234/sway-ipc.* | head -1) swaymsg {command}'")


    def log_in_again():
        # Sway ends as it does for a person; killed, it leaves the user's services running.
        machine.execute(sway("exit"))
        machine.wait_until_fails("pgrep -u kim -x sway", timeout=60)
        machine.succeed("systemctl stop display-manager")
        # And all that ran for the user, ten seconds later.
        machine.wait_until_fails("systemctl is-active user@1234", timeout=60)
        machine.succeed("rm -f /run/user/1234/sway-ipc.*")
        machine.succeed("systemctl start display-manager")
        machine.wait_until_succeeds(sway("-t get_version"), timeout=120)


    def without_posture():
        """Sway as it is without Posture: its own bar and keys, and none of Posture's programs."""
        machine.sleep(5)
        machine.fail("pgrep -af -u kim '[b]in/.*posture' >&2")
        # Sway's own question, on a key that Posture has for its page.
        machine.send_key("meta_l-shift-e")
        machine.wait_until_succeeds("pgrep -u kim swaynag", timeout=20)
        machine.execute("pkill -u kim swaynag")
        bar = json.loads(machine.succeed(sway("-r -t get_bar_config bar-0")))
        assert bar["mode"] == "dock", bar
        machine.succeed("pgrep -u kim -x swaybar")


    LOCK = kim("loginctl lock-session $(loginctl show-user kim -P Display)")

    machine.wait_for_unit("multi-user.target")

    with subtest("this is a PC"):
        machine.succeed("test -z \"$(ls /sys/class/power_supply /sys/class/backlight 2>/dev/null | grep -v :)\"")

    with subtest("the shell starts for a user who is not the first"):
        for unit in ["posture", "posture-idle", "posture-polkit-agent"]:
            machine.wait_until_succeeds(kim(f"systemctl --user is-active {unit}"), timeout=180)
        machine.wait_until_succeeds(
            kim("busctl --user status org.freedesktop.Notifications"), timeout=60
        )
        machine.sleep(5)
        machine.screenshot("desktop")

    with subtest("left alone, it stays awake"):
        # Longer than the time on battery and the warning before it.
        machine.sleep(60)
        machine.fail("journalctl -b --no-pager | grep -E 'The system will suspend|Performing sleep operation'")

    with subtest("an empty password locks and opens"):
        machine.succeed(LOCK)
        idle_says("session locked")
        machine.sleep(3)
        machine.screenshot("locked")
        machine.send_chars("x\n")
        idle_says("lock: clean unlock")

    with subtest("a lock screen that dies comes back, and does not let anybody in"):
        machine.succeed(LOCK)
        idle_says("session locked", 2)
        for dead in range(1, 4):
            machine.succeed("pkill -KILL -u kim -f 'posture lock'")
            idle_says("locker died rc=1 while locked", dead)
            idle_says("session locked", 2 + dead)
        assert machine.succeed("journalctl -b --no-pager -t posture-idle | grep -c 'clean unlock'").strip() == "1"
        machine.sleep(3)
        machine.send_chars("x\n")
        idle_says("lock: clean unlock", 2)

    with subtest("nothing crashed on the way"):
        for unit in ["posture", "posture-idle", "posture-polkit-agent"]:
            assert machine.succeed(kim(f"systemctl --user show {unit} -P NRestarts")).strip() == "0", unit

    with subtest("a sway config of one's own, with the line from the guide"):
        machine.succeed(
            kim("mkdir -p /home/kim/.config/sway"),
            "printf 'include /etc/sway/config.d/*\\nbindsym --no-warn Mod4+d exec touch /tmp/own-key\\n'"
            " > /home/kim/.config/sway/config",
        )
        log_in_again()
        machine.wait_until_succeeds(kim("systemctl --user is-active posture"), timeout=120)
        machine.sleep(5)
        # Sway has nothing to say about the config.
        machine.fail("pgrep -u kim swaynag")
        machine.send_key("meta_l-f1")
        machine.sleep(3)
        # The sheet has Posture's keys, which came with the include.
        machine.screenshot("own-config")
        machine.send_key("meta_l-f1")
        # Bound twice, and the user's own line is the last.
        machine.send_key("meta_l-d")
        machine.wait_until_succeeds("test -e /tmp/own-key", timeout=20)
        # Posture's, five locks after the first.
        machine.send_key("meta_l-ctrl-l")
        idle_says("session locked", 6)
        machine.sleep(3)
        machine.send_chars("x\n")
        idle_says("lock: clean unlock", 3)
        machine.succeed("rm /home/kim/.config/sway/config")

    with subtest("a user who does not want Posture has plain sway"):
        machine.succeed(kim("systemctl --user mask --now posture posture-idle posture-polkit-agent"))
        machine.succeed(sway("reload"))
        without_posture()
        log_in_again()
        without_posture()
        machine.screenshot("masked")

    with subtest("and gets it back"):
        machine.succeed(kim("systemctl --user unmask posture posture-idle posture-polkit-agent"))
        machine.succeed(kim("systemctl --user start posture posture-idle posture-polkit-agent"))
        machine.succeed(sway("reload"))
        for unit in ["posture", "posture-idle", "posture-polkit-agent"]:
            machine.wait_until_succeeds(kim(f"systemctl --user is-active {unit}"), timeout=60)
        machine.sleep(5)
        machine.send_key("meta_l-ctrl-l")
        idle_says("session locked", 7)
        machine.sleep(3)
        machine.send_chars("x\n")
        idle_says("lock: clean unlock", 4)
        machine.screenshot("back")

    with subtest("removed, nothing of it is left but the user's own files"):
        machine.succeed("/run/current-system/specialisation/removed/bin/switch-to-configuration test")
        log_in_again()
        without_posture()
        machine.fail("ls -d /etc/posture /etc/pam.d/posture* /etc/sway/config.d/posture* 2>/dev/null | grep .")
        machine.fail("command -v posture")
        machine.screenshot("removed")
  '';
}
