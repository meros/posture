# Posture on somebody else's computer: a desktop PC without a battery, a backlight, Wi-Fi, Bluetooth
# or a fingerprint reader, a user who is not the first one and whose password is empty, SDDM, and a
# lock screen that dies. What nix/install-test.nix has is not here again.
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
    import shlex


    def kim(command):
        env = "XDG_RUNTIME_DIR=/run/user/1234 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1234/bus"
        return f"su kim -c {shlex.quote(env + ' ' + command)}"


    def idle_says(text, count=1):
        machine.wait_until_succeeds(
            f"test $(journalctl -b --no-pager -t posture-idle | grep -c -- {shlex.quote(text)}) -ge {count}",
            timeout=120,
        )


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
  '';
}
