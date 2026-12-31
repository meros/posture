# The card for the password of a network or a VPN (crates/polkit/src/network.rs), on a computer with
# sway, the system's NetworkManager, an access point of its own (mac80211_hwsim) and an OpenVPN
# server that asks for a password. Everything on the card is done with the keyboard.
#
#   nix build -L .#password-test     (screenshots in ./result)
{ pkgs, module }:
let
  # The access point's password is not the one that is saved.
  hostapd = pkgs.writeText "hostapd.conf" ''
    interface=ap0
    driver=nl80211
    hw_mode=g
    channel=1
    ssid=Kitchen
    wpa=2
    wpa_key_mgmt=WPA-PSK
    rsn_pairwise=CCMP
    wpa_passphrase=kitchen-right
  '';
  keys = pkgs.runCommand "keys" { nativeBuildInputs = [ pkgs.openssl ]; } ''
    mkdir $out && cd $out
    openssl req -x509 -newkey rsa:2048 -nodes -days 7300 -subj "/CN=ca" -keyout ca.key -out ca.pem
    openssl req -newkey rsa:2048 -nodes -subj "/CN=server" -keyout server.key -out server.csr
    printf 'extendedKeyUsage=serverAuth\nkeyUsage=digitalSignature,keyEncipherment\n' > server.ext
    openssl x509 -req -in server.csr -CA ca.pem -CAkey ca.key -CAcreateserial -days 7300 -extfile server.ext -out server.pem
  '';
  check = pkgs.writeShellScript "check" ''
    [ "$username" = a.example ] && [ "$password" = lab-right ]
  '';
in
pkgs.testers.runNixOSTest {
  name = "posture-password";

  nodes.machine = {
    imports = [ module ];
    programs.sway.enable = true;
    programs.posture.enable = true;
    # Everything it can say is looked through for passwords.
    systemd.user.services.posture-polkit-agent.environment.RUST_LOG = "trace";

    boot.kernelModules = [ "mac80211_hwsim" ];
    networking = {
      useDHCP = false;
      firewall.enable = false;
      # Off in every test machine, unless one insists.
      wireless.enable = pkgs.lib.mkOverride 0 true;
      networkmanager = {
        enable = true;
        plugins = [ pkgs.networkmanager-openvpn ];
        unmanaged = [ "except:interface-name:wlan0" ];
      };
    };
    systemd.services.access-point = {
      wantedBy = [ "multi-user.target" ];
      path = [
        pkgs.iw
        pkgs.iproute2
      ];
      preStart = ''
        iw dev wlan1 del || true
        iw phy phy1 interface add ap0 type managed
      '';
      serviceConfig.ExecStart = "${pkgs.hostapd}/bin/hostapd ${hostapd}";
    };
    services.openvpn.servers.lab.config = ''
      dev tun9
      dev-type tun
      proto udp
      local 127.0.0.1
      port 1194
      server 10.8.0.0 255.255.255.0
      topology subnet
      ca ${keys}/ca.pem
      cert ${keys}/server.pem
      key ${keys}/server.key
      dh none
      verify-client-cert none
      username-as-common-name
      script-security 3
      auth-user-pass-verify ${check} via-env
    '';

    users.users.alice = {
      isNormalUser = true;
      uid = 1000;
      password = "correct horse";
      extraGroups = [ "networkmanager" ];
    };
    services.getty.autologinUser = "alice";
    environment.loginShellInit = ''
      if [ "$(tty)" = /dev/tty1 ]; then sleep 2; exec sway; fi
    '';
    environment.systemPackages = [ pkgs.networkmanagerapplet ];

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

    ENV = "XDG_RUNTIME_DIR=/run/user/1000 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus"
    # Every password that is typed or saved here.
    PASSWORDS = ["kitchen-old", "kitchen-wrong", "kitchen-right", "lab-wrong", "lab-right"]


    def alice(command):
        return f"su alice -c {shlex.quote(f'export {ENV}; {command}')}"


    def swaymsg(command):
        return machine.succeed(
            alice(f"SWAYSOCK=$(ls -t /run/user/1000/sway-ipc.*.sock | head -1) swaymsg {command}")
        )


    def mark():
        return machine.succeed("journalctl -n 0 --show-cursor | sed -n 's/^-- cursor: //p'").strip()


    def said(since):
        """What the agent said about networks since then, at the levels a person sees."""
        lines = machine.succeed(
            f"journalctl --no-pager -o cat --after-cursor={shlex.quote(since)} _SYSTEMD_USER_UNIT=posture-polkit-agent.service | grep -E 'network passwords: ' || true"
        )
        return [line.split("network passwords: ", 1)[1] for line in lines.splitlines()]


    def says(since, words, timeout=60):
        retry(lambda _: any(line.startswith(words) for line in said(since)), timeout_seconds=timeout)


    def card():
        """Wait until the last question has the keyboard, and longer than it takes no answer."""
        machine.wait_until_succeeds(
            "journalctl --no-pager -o cat _SYSTEMD_USER_UNIT=posture-polkit-agent.service"
            " | grep -E 'network passwords: asking for|Polkit: keyboard focus' | tail -1 | grep 'keyboard focus'",
            timeout=30,
        )
        machine.sleep(2)


    def types(text, picture):
        card()
        machine.screenshot(picture)
        machine.send_chars(text)


    def presses(*keys):
        for key in keys:
            machine.send_key(key)


    def begin(name):
        """Bring one up as somebody does in a terminal; its end is in /tmp/<name>."""
        machine.succeed(f"rm -f /tmp/{name}")
        machine.succeed(alice(f"(nmcli connection up {name} >/tmp/{name} 2>&1; echo $? >>/tmp/{name}) >&2 &"))


    def ended(name, timeout=90):
        machine.wait_until_succeeds(f"tail -1 /tmp/{name} | grep -xE '[0-9]+'", timeout=timeout)
        return machine.succeed(f"tail -1 /tmp/{name}").strip() == "0"


    def is_up(name):
        return name in machine.succeed("nmcli -t -f NAME,STATE connection show --active | sed -n 's/:activated$//p'").split()


    def lock(locked):
        yes = "yes" if locked else "no"
        machine.wait_until_succeeds(
            f"test $(loginctl show-session $(loginctl show-user alice -P Display) -P LockedHint) = {yes}",
            timeout=60,
        )


    machine.wait_for_unit("NetworkManager.service")
    machine.wait_for_unit("access-point.service")
    machine.wait_for_unit("openvpn-lab.service")
    machine.wait_until_succeeds(alice("systemctl --user is-active posture posture-polkit-agent"), timeout=180)
    machine.wait_until_succeeds(
        "journalctl --no-pager -o cat | grep 'network passwords: asked for here'", timeout=60
    )
    machine.wait_until_succeeds("nmcli device wifi list --rescan yes | grep Kitchen", timeout=60)

    with subtest("a saved network whose password changed asks, says when that is wrong, and connects"):
        since = mark()
        machine.succeed(
            "nmcli connection add type wifi con-name Kitchen ssid Kitchen ipv4.method manual ipv4.addresses 192.0.2.2/24 ipv4.gateway 192.0.2.1 ipv6.method disabled"
            " wifi-sec.key-mgmt wpa-psk wifi-sec.psk kitchen-old"
        )
        says(since, "asking for 1 of a Wi-Fi network", timeout=120)
        since = mark()
        types("kitchen-wrong\n", "wifi")
        says(since, "asking for 1 of a Wi-Fi network, again", timeout=120)
        # Meant for another window: it is no answer, and does not stay in the field.
        machine.send_chars("hello there\n")
        types("kitchen-right\n", "wifi-again")
        retry(lambda _: is_up("Kitchen"), timeout_seconds=60)
        saved = machine.succeed("cat /etc/NetworkManager/system-connections/Kitchen.nmconnection")
        assert "psk=kitchen-right" in saved, saved

    with subtest("a network that asks each time can be remembered"):
        machine.succeed("nmcli connection down Kitchen", "nmcli connection modify Kitchen wifi-sec.psk-flags 1")
        assert "psk=" not in machine.succeed("cat /etc/NetworkManager/system-connections/Kitchen.nmconnection")
        since = mark()
        begin("Kitchen")
        says(since, "asking for 1 of a Wi-Fi network")
        since = mark()
        types("kitchen-wrong\n", "wifi-each-time")
        says(since, "asking for 1 of a Wi-Fi network, again")
        types("kitchen-right", "wifi-remember")
        presses("tab", "spc")
        machine.sleep(1)
        machine.screenshot("wifi-remembered")
        presses("tab", "tab", "ret")
        assert ended("Kitchen"), machine.succeed("cat /tmp/Kitchen")
        says(since, "NetworkManager keeps it now")
        saved = machine.succeed("cat /etc/NetworkManager/system-connections/Kitchen.nmconnection")
        assert "psk=kitchen-right" in saved and "psk-flags" not in saved, saved

    machine.succeed(
        "nmcli connection add type vpn con-name Lab ifname '*' vpn-type openvpn autoconnect no ipv4.never-default yes"
        " vpn.data 'connection-type=password,remote=127.0.0.1:1194:udp,ca=${keys}/ca.pem,username=a.example,password-flags=1,dev=tun'"
    )

    with subtest("Escape ends it, and it does not come back"):
        since = mark()
        begin("Lab")
        says(since, "asking for 1 of a OpenVPN connection")
        types("lab", "vpn")
        machine.send_key("esc")
        assert not ended("Lab")
        # Past the moment when the agent starts itself anew and registers.
        machine.sleep(75)
        assert said(since).count("asking for 1 of a OpenVPN connection") == 1, said(since)
        assert "asked for here" in said(since), said(since)

    with subtest("a VPN asks each time"):
        for wrong in [True, False]:
            since = mark()
            begin("Lab")
            says(since, "asking for 1 of a OpenVPN connection")
            if wrong:
                since = mark()
                types("lab-wrong\n", "vpn-first")
                says(since, "asking for 1 of a OpenVPN connection, again")
            types("lab-right\n", "vpn-again" if wrong else "vpn-next")
            assert ended("Lab"), machine.succeed("cat /tmp/Lab")
            assert is_up("Lab")
            machine.succeed("nmcli connection down Lab")

    with subtest("while the screen is locked the card waits"):
        machine.succeed("loginctl lock-session $(loginctl show-user alice -P Display)")
        lock(True)
        since = mark()
        begin("Lab")
        says(since, "asking for 1 of a OpenVPN connection")
        machine.sleep(3)
        machine.screenshot("locked")
        machine.send_chars("correct horse\n")
        lock(False)
        machine.sleep(2)
        types("lab-right\n", "unlocked")
        assert ended("Lab"), machine.succeed("cat /tmp/Lab")
        machine.succeed("nmcli connection down Lab")

    with subtest("Remember, reached with the keyboard, has NetworkManager save it"):
        since = mark()
        begin("Lab")
        says(since, "asking for 1 of a OpenVPN connection")
        types("lab-right", "remember-before")
        presses("tab", "spc")
        machine.sleep(1)
        machine.screenshot("remember")
        # Cancel, then Connect.
        presses("tab", "tab", "ret")
        assert ended("Lab"), machine.succeed("cat /tmp/Lab")
        says(since, "NetworkManager keeps it now")
        saved = machine.succeed("cat /etc/NetworkManager/system-connections/Lab.nmconnection")
        assert "password-flags=0" in saved and "password=lab-right" in saved, saved
        assert "remote=127.0.0.1:1194:udp" in saved and "username=a.example" in saved, saved
        machine.succeed("nmcli connection down Lab")
        since = mark()
        begin("Lab")
        assert ended("Lab") and said(since) == [], said(since)
        machine.succeed("nmcli connection down Lab", "nmcli connection modify Lab +vpn.data password-flags=1")

    with subtest("another program that asks is left alone"):
        since = mark()
        swaymsg("exec nm-applet")
        says(since, "org.freedesktop.network-manager-applet asks for them")
        since = mark()
        begin("Lab")
        machine.sleep(6)
        machine.screenshot("applet")
        assert said(since) == [], said(since)
        machine.succeed("pkill -u alice -f nm-applet")
        says(since, "asked for here")
        ended("Lab", timeout=150)

    with subtest("the switch turns it off, and on"):
        since = mark()
        machine.succeed(alice("posture settings set network.ask_passwords false"))
        says(since, "turned off")
        since = mark()
        begin("Lab")
        assert not ended("Lab") and said(since) == [], said(since)
        machine.succeed(alice("posture settings set network.ask_passwords true"))
        says(since, "asked for here")

    with subtest("a NetworkManager that starts again finds it"):
        since = mark()
        machine.succeed("systemctl restart NetworkManager")
        says(since, "asked for here")
        # What the VPN goes over.
        retry(lambda _: is_up("Kitchen"), timeout_seconds=60)
        since = mark()
        begin("Lab")
        says(since, "asking for 1 of a OpenVPN connection")
        card()
        machine.send_key("esc")
        assert not ended("Lab")

    with subtest("nobody but NetworkManager is answered"):
        agent = machine.succeed(alice("systemctl --user show posture-polkit-agent -P MainPID")).strip()
        names = machine.succeed(f"busctl list --no-legend | awk '$2 == {agent} && $1 ~ /^:/ {{ print $1 }}'").split()
        assert names
        since = mark()
        for name in names:
            call = f"busctl call {name} /org/freedesktop/NetworkManager/SecretAgent org.freedesktop.NetworkManager.SecretAgent GetSecrets 'a{{sa{{sv}}}}osasu' 0 / vpn 0 5"
            machine.fail(alice(call))
            # Root may call it, and is not NetworkManager either.
            machine.fail(call)
        assert "refused somebody who is not NetworkManager" in said(since), said(since)

    with subtest("no password is in the log"):
        journal = machine.succeed("journalctl --no-pager -a")
        machine.log(f"{len(journal)} bytes of log")
        assert "DEBUG posture::focus" in journal, "the log is not a full one"
        for password in PASSWORDS:
            lines = [line for line in journal.splitlines() if password in line]
            assert not lines, lines[0]
  '';
}
