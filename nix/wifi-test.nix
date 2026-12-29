# Joining Wi-Fi networks as the panel does, on a computer whose radios are the kernel's own
# (mac80211_hwsim): one is the computer's, the other an access point with hostapd.
#
#   nix build -L .#wifi-test
{ pkgs, wifi-join }:
let
  # Two authorities. The computer trusts the company's, and anybody can make the other: it signed
  # the same server name.
  certificates = pkgs.runCommand "certificates" { nativeBuildInputs = [ pkgs.openssl ]; } ''
    mkdir $out && cd $out
    for who in company stranger; do
      openssl req -x509 -newkey rsa:2048 -nodes -days 7300 -subj "/CN=$who" -keyout $who.key -out $who.pem
    done
    sign() { # its file, its subject, the authority, what it is for
      openssl req -newkey rsa:2048 -nodes -subj "/CN=$2" -keyout $1.key -out $1.csr
      printf 'subjectAltName=DNS:%s\nextendedKeyUsage=%s\n' "$2" "$4" > $1.ext
      openssl x509 -req -in $1.csr -CA $3.pem -CAkey $3.key -CAcreateserial -days 7300 -extfile $1.ext -out $1.pem
    }
    sign server wifi.example.org company serverAuth
    sign copy wifi.example.org stranger serverAuth
    sign own a.example company clientAuth
    openssl pkcs12 -export -in own.pem -inkey own.key -passout pass:correct-horse -out own.p12
  '';
  people = pkgs.writeText "people" ''
    * PEAP,TTLS,TLS
    "a.example" MSCHAPV2,TTLS-PAP,TTLS-MSCHAPV2 "correct-horse" [2]
  '';
  company =
    server: "wpa=2\nwpa_key_mgmt=WPA-EAP\nrsn_pairwise=CCMP\nieee8021x=1\neap_server=1\neap_user_file=${people}\nca_cert=${certificates}/company.pem\nserver_cert=${certificates}/${server}.pem\nprivate_key=${certificates}/${server}.key";
  # hostapd's networks: the name, and its lines.
  networks = {
    Attic = "wpa=2\nwpa_key_mgmt=WPA-PSK\nrsn_pairwise=CCMP\nwpa_passphrase=hunter22\nignore_broadcast_ssid=1";
    Cellar = "wpa=2\nwpa_key_mgmt=SAE\nrsn_pairwise=CCMP\nieee80211w=2\nsae_password=hunter22\nignore_broadcast_ssid=1";
    Copy = company "copy";
    Garden = "ignore_broadcast_ssid=1";
    Kitchen = "wpa=2\nwpa_key_mgmt=WPA-PSK\nrsn_pairwise=CCMP\nwpa_passphrase=hunter22";
    Office = company "server";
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
    security.pki.certificateFiles = [ "${certificates}/company.pem" ];
    # Alice may read the system's log, and is at the computer. Bob may only change networks.
    users.users.alice = {
      isNormalUser = true;
      extraGroups = [
        "networkmanager"
        "wheel"
      ];
    };
    users.users.bob = {
      isNormalUser = true;
      extraGroups = [ "networkmanager" ];
    };
    services.getty.autologinUser = "alice";
    virtualisation.memorySize = 1024;
  };

  testScript = ''
    import shlex


    def join(name, password="", security="WPA2", hidden=True):
        asked = "\n".join([name, password, security, "hidden" if hidden else ""])
        return machine.succeed(
            f"printf %s {shlex.quote(asked)} | ${wifi-join}/bin/wifi-join", timeout=120
        ).strip()


    def person(who, command):
        # With a session of their own, without which NetworkManager shows them less.
        return f"systemd-run -q --wait --pipe --uid={who} -p PAMName=login -E PATH=/run/current-system/sw/bin -E RUST_LOG=trace {command}"


    def sign_in(who="alice", name="Office", password="correct-horse", method="peap", vouches="system", server="wifi.example.org", own="", stranger="", everybody=False):
        asked = "\n".join(
            [name, password, "", "", "a.example", method, vouches, server, own, stranger, "everybody" if everybody else ""]
        )
        said = machine.succeed(
            f"printf %s {shlex.quote(asked)} | {person(who, '${wifi-join}/bin/wifi-join')} 2>/tmp/log", timeout=120
        ).strip()
        log = machine.succeed("cat /tmp/log")
        machine.log(f"{who}, {name}, {method}: {said}; {len(log)} bytes of log")
        assert password not in said + log and "a.example" not in said + log, "a secret in the log"
        return said


    def saved():
        return machine.succeed("nmcli -t -f NAME,TYPE connection | sed -n 's/:802-11-wireless$//p'").split()


    def on_disk():
        return machine.succeed("ls /etc/NetworkManager/system-connections").split()


    def secrets(name, setting):
        # The command that asks NetworkManager. `nmcli -s` leaves the password out about once in
        # thirty times, of any network.
        path = machine.succeed(f"nmcli -g NAME,DBUS-PATH connection | sed -n 's/^{name}://p'").strip()
        return f"busctl call org.freedesktop.NetworkManager {path} org.freedesktop.NetworkManager.Settings.Connection GetSecrets s {setting}"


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

    with subtest("a saved password stays until another one works"):
        def is_kept():
            assert saved() == ["Kitchen"], saved()
            psk = machine.succeed(secrets("Kitchen", "802-11-wireless-security"))
            assert '"psk" s "hunter22"' in psk, psk
            files = machine.succeed("grep -h -e ^psk= -e ^zone= /etc/NetworkManager/system-connections/*")
            assert sorted(files.split()) == ["psk=hunter22", "zone=home"], files

        assert join("Kitchen", "hunter22", hidden=False) == "joined"
        machine.succeed("nmcli connection modify Kitchen connection.zone home")
        said = join("Kitchen", "hunter23", hidden=False)
        assert said == "Wrong password", said
        is_kept()
        assert join("Kitchen", hidden=False) == "joined"
        # What it is given is saved: the right one takes the place of a wrong one.
        machine.succeed("nmcli connection modify Kitchen 802-11-wireless-security.psk hunter23")
        assert join("Kitchen", "hunter22", hidden=False) == "joined"
        is_kept()
        machine.succeed("systemctl restart NetworkManager")
        is_up("Kitchen")
        machine.succeed("nmcli connection delete Kitchen")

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

    machine.wait_until_succeeds("loginctl list-sessions | grep alice", timeout=60)
    machine.succeed(
        "install -o alice -m 600 ${certificates}/company.pem ${certificates}/own.p12 /home/alice",
        "install -o alice -m 600 ${certificates}/stranger.pem /home/alice",
    )
    not_proved = "The network could not prove who it is. Your password was not sent"
    unknown = "The network could not prove who it is, or did not take the user name and password"

    with subtest("a company network that does not prove who it is gets no password"):
        for who, given, words in [
            ("alice", {"server": "wifi.example.com"}, not_proved),
            ("alice", {"name": "Copy"}, not_proved),
            ("alice", {"vouches": "/home/alice/stranger.pem"}, not_proved),
            ("alice", {"password": "correct-pony"}, "Wrong user name or password"),
            ("bob", {"name": "Copy"}, unknown),
            ("alice", {"server": ""}, "The server name is needed: it tells the real network from a copy"),
        ]:
            said = sign_in(who, **given)
            assert said == words, said
            assert saved() == [] and on_disk() == [], f"{saved()} {on_disk()}"
        said = join("Office", "correct-horse", "WPA2 802.1X", hidden=False)
        assert said == "A company network needs a user name", said
        assert saved() == [], saved()

    with subtest("each way to sign in works, and the next takes the place of the last"):
        for given in [
            {"method": "ttls-pap", "stranger": "anonymous@example.org"},
            {"method": "ttls-mschapv2"},
            {"vouches": "/home/alice/company.pem"},
            {"method": "certificate", "own": "/home/alice/own.p12"},
            {},
        ]:
            said = sign_in(**given)
            assert said == "joined", said
            is_up("Office")
            assert saved() == ["Office"], saved()
            keys = machine.succeed("grep -h key-mgmt /etc/NetworkManager/system-connections/*").split()
            assert keys == ["key-mgmt=wpa-eap"], keys
        assert sign_in(password="correct-pony") == "Wrong user name or password"
        machine.succeed("systemctl restart NetworkManager")
        is_up("Office")

    with subtest("only its owner reads the password"):
        asked = secrets("Office", "802-1x")
        assert '"password" s "correct-horse"' in machine.succeed(person("alice", asked))
        refused, read = machine.execute(person("bob", asked) + " 2>&1")
        assert refused != 0 and "correct-horse" not in read, read
        # What the other choice says about everybody is true too.
        assert sign_in(everybody=True) == "joined"
        assert '"password" s "correct-horse"' in machine.succeed(person("bob", secrets("Office", "802-1x")))
  '';
}
