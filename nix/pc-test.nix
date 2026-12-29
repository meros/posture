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
        machine.succeed("systemctl stop display-manager")
        machine.wait_until_fails("pgrep -u kim -x sway", timeout=60)
        machine.wait_until_fails(kim("systemctl --user is-active posture"), timeout=60)
        machine.succeed("rm -f /run/user/1234/sway-ipc.*")
        machine.succeed("systemctl start display-manager")
        machine.wait_until_succeeds(sway("-t get_version"), timeout=120)


    def without_posture():
        """Sway as it is without Posture: its own bar and keys, and none of Posture's programs."""
        machine.sleep(10)
        machine.fail("pgrep -u kim -f '[b]in/.*posture'")
        config = machine.succeed(sway("-r -t get_config"))
        assert "bindsym" in config and "nop posture" not in config, config
        bar = json.loads(machine.succeed(sway("-r -t get_bar_config bar-0")))
        assert bar["mode"] == "dock", bar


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
        idle_says("idle.suspend: not on battery")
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
            "printf 'include /etc/sway/config.d/*\\nbindsym Mod4+d exec touch /tmp/own-key\\n'"
            " > /home/kim/.config/sway/config",
        )
        log_in_again()
        machine.wait_until_succeeds(kim("systemctl --user is-active posture"), timeout=120)
        config = machine.succeed(sway("-r -t get_config"))
        assert "nop posture toggle" in config, config
        machine.sleep(5)
        machine.screenshot("own-config")
        # Bound twice, and the user's own line is the last.
        machine.send_key("meta_l-d")
        machine.wait_until_succeeds("test -e /tmp/own-key", timeout=20)
        machine.succeed("rm /home/kim/.config/sway/config")

    with subtest("a user who does not want Posture has plain sway"):
        machine.succeed(kim("systemctl --user mask posture posture-idle posture-polkit-agent"))
        log_in_again()
        without_posture()
        machine.screenshot("masked")

    with subtest("and gets it back"):
        machine.succeed(kim("systemctl --user unmask posture posture-idle posture-polkit-agent"))
        log_in_again()
        machine.wait_until_succeeds(kim("systemctl --user is-active posture"), timeout=120)

    with subtest("removed, nothing of it is left but the user's own files"):
        machine.succeed("/run/current-system/specialisation/removed/bin/switch-to-configuration test")
        log_in_again()
        without_posture()
        machine.fail("ls -d /etc/posture /etc/pam.d/posture* /etc/sway/config.d/posture* 2>/dev/null | grep .")
        machine.fail("command -v posture")
        machine.screenshot("removed")
  '';
}
