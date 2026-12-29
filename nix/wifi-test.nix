# Joining Wi-Fi networks as the panel does, on a computer whose radios are the kernel's own
# (mac80211_hwsim): one is the computer's, the other an access point with hostapd.
#
#   nix build -L .#wifi-test
{ pkgs, wifi-join }:
let
  # hostapd's networks: the name, and its lines.
  networks = {
    Attic = "wpa=2\nwpa_key_mgmt=WPA-PSK\nrsn_pairwise=CCMP\nwpa_passphrase=hunter22\nignore_broadcast_ssid=1";
    Cellar = "wpa=2\nwpa_key_mgmt=SAE\nrsn_pairwise=CCMP\nieee80211w=2\nsae_password=hunter22\nignore_broadcast_ssid=1";
    Garden = "ignore_broadcast_ssid=1";
    Kitchen = "wpa=2\nwpa_key_mgmt=WPA-PSK\nrsn_pairwise=CCMP\nwpa_passphrase=hunter22";
  };
  hostapd = pkgs.writeText "hostapd.conf" (
    "driver=nl80211\nhw_mode=g\nchannel=1\n"
    + pkgs.lib.concatStrings (
      pkgs.lib.imap0 (n: name: ''
        ${if n == 0 then "interface" else "bss"}=ap${toString n}
        bssid=02:00:00:00:01:0${toString n}
        bridge=street
        ssid=${name}
        ${networks.${name}}
      '') (pkgs.lib.attrNames networks)
    )
  );
in
pkgs.testers.runNixOSTest {
  name = "posture-wifi";

  nodes.machine = {
    boot.kernelModules = [ "mac80211_hwsim" ];
    networking = {
      useDHCP = false;
      networkmanager.enable = true;
      # Off in every test machine, unless one insists.
      wireless.enable = pkgs.lib.mkOverride 0 true;
      networkmanager.unmanaged = [ "except:interface-name:wlan0" ];
      firewall.enable = false;
      # What is on the other side of the access point.
      bridges.street.interfaces = [ ];
      interfaces.street.ipv4.addresses = [
        {
          address = "10.9.0.1";
          prefixLength = 24;
        }
      ];
    };
    services.dnsmasq = {
      enable = true;
      resolveLocalQueries = false;
      settings = {
        port = 0;
        no-ping = true;
        interface = "street";
        bind-dynamic = true;
        dhcp-range = "10.9.0.10,10.9.0.99,1h";
      };
    };
    systemd.services.access-point = {
      wantedBy = [ "multi-user.target" ];
      after = [ "network-addresses-street.service" ];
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
    virtualisation.memorySize = 1024;
  };

  testScript = ''
    import shlex


    def join(name, password="", security="WPA2", hidden=True):
        asked = "\n".join([name, password, security, "hidden" if hidden else ""])
        return machine.succeed(
            f"printf %s {shlex.quote(asked)} | ${wifi-join}/bin/wifi-join", timeout=120
        ).strip()


    def saved():
        return machine.succeed("nmcli -t -f NAME,TYPE connection | sed -n 's/:802-11-wireless$//p'").split()


    def on_disk():
        return machine.succeed("ls /etc/NetworkManager/system-connections").split()


    def is_up(name):
        machine.wait_until_succeeds(
            f"nmcli -t -f GENERAL.CONNECTION,GENERAL.STATE device show wlan0 | tr '\\n' ' ' | grep -F '{name} GENERAL.STATE:100'",
            timeout=60,
        )


    machine.wait_for_unit("NetworkManager.service")
    machine.wait_for_unit("access-point.service")
    machine.wait_until_succeeds("nmcli device wifi list --rescan yes | grep Kitchen", timeout=60)
    machine.fail("nmcli -g SSID device wifi list | grep -E 'Attic|Cellar|Garden'")

    with subtest("a wrong password, or a name that is not there, leaves nothing"):
        for name, password, hidden, words in [
            ("Kitchen", "hunter23", False, "Wrong password"),
            ("Attic", "hunter23", True, "Wrong password"),
            ("Nowhere", "hunter22", True, "The network did not answer"),
        ]:
            said = join(name, password, hidden=hidden)
            machine.log(f"{name}: {said}")
            assert said == words, said
            assert saved() == [], saved()
            assert on_disk() == [], on_disk()

    with subtest("hidden networks are joined, and come back after a restart"):
        for name, password, security in [
            ("Attic", "hunter22", "WPA2"),
            ("Cellar", "hunter22", "WPA2"),
            ("Garden", "", ""),
        ]:
            said = join(name, password, security)
            assert said == "joined", f"{name}: {said}"
            is_up(name)
            assert saved() == [name] and on_disk() == [f"{name}.nmconnection"], f"{saved()} {on_disk()}"
            machine.succeed("systemctl restart NetworkManager")
            is_up(name)
            machine.succeed(f"nmcli connection delete {name}")
  '';
}
