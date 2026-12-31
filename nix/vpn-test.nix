# VPNs from files as the Network page adds them, with the system's NetworkManager and a server of
# each kind. The keys are made for this test.
#
#   nix build -L .#vpn-test
{ pkgs, devices }:
let
  keys =
    pkgs.runCommand "keys"
      {
        nativeBuildInputs = [
          pkgs.openssl
          pkgs.wireguard-tools
        ];
      }
      ''
        mkdir $out && cd $out
        for who in server client; do
          wg genkey > $who.wg
          wg pubkey < $who.wg > $who.pub
        done
        openssl req -x509 -newkey rsa:2048 -nodes -days 7300 -subj "/CN=ca" -keyout ca.key -out ca.pem
        sign() { # its name, what it is for
          openssl req -newkey rsa:2048 -nodes -subj "/CN=$1" -keyout $1.key -out $1.csr
          printf 'extendedKeyUsage=%s\nkeyUsage=digitalSignature,keyEncipherment\n' "$2" > $1.ext
          openssl x509 -req -in $1.csr -CA ca.pem -CAkey ca.key -CAcreateserial -days 7300 -extfile $1.ext -out $1.pem
        }
        sign server serverAuth
        sign client clientAuth
      '';
  # The files as somebody would send them.
  files = pkgs.runCommand "files" { } ''
    mkdir $out && cd $out
    cat > "Example Office.conf" <<END
    [Interface]
    PrivateKey = $(cat ${keys}/client.wg)
    Address = 10.9.0.2/24
    PostUp = /run/current-system/sw/bin/touch /tmp/ran-up
    PreDown = /run/current-system/sw/bin/touch /tmp/ran-down

    [Peer]
    PublicKey = $(cat ${keys}/server.pub)
    AllowedIPs = 10.9.0.0/24
    Endpoint = 192.0.2.1:51820
    END
    sed "s/^PrivateKey.*/PrivateKey = not-a-key-but-somebodys-secret/" "Example Office.conf" > broken.conf
    cat > example-lab.ovpn <<END
    client
    dev tun
    proto udp
    remote 192.0.2.1 1194
    nobind
    remote-cert-tls server
    script-security 2
    up "/run/current-system/sw/bin/touch /tmp/ran-up"
    down "/run/current-system/sw/bin/touch /tmp/ran-down"
    dhcp-option DNS 10.8.0.1
    <ca>
    $(cat ${keys}/ca.pem)
    </ca>
    <cert>
    $(cat ${keys}/client.pem)
    </cert>
    <key>
    $(cat ${keys}/client.key)
    </key>
    END
    sed "s/^remote .*/remote 192.0.2.1 99999/" example-lab.ovpn > broken.ovpn
    # One that reads what is not its own.
    { grep -v '^<' example-lab.ovpn | sed '/-----BEGIN/,/-----END/d'; echo "ca /etc/hostname"; echo "cert /home/alice/.ssh/id_example"; echo "key /home/alice/.ssh/id_example"; } > nosy.ovpn
    sed -i 's/^    //' *
  '';
in
pkgs.testers.runNixOSTest {
  name = "posture-vpn";

  nodes.server = {
    networking = {
      firewall.enable = false;
      interfaces.eth1.ipv4.addresses = pkgs.lib.mkForce [
        {
          address = "192.0.2.1";
          prefixLength = 24;
        }
      ];
      wireguard.interfaces.wg0 = {
        ips = [ "10.9.0.1/24" ];
        listenPort = 51820;
        privateKeyFile = "${keys}/server.wg";
        peers = [
          {
            publicKey = pkgs.lib.fileContents "${keys}/client.pub";
            allowedIPs = [ "10.9.0.2/32" ];
          }
        ];
      };
    };
    services.openvpn.servers.lab.config = ''
      dev tun
      proto udp
      server 10.8.0.0 255.255.255.0
      topology subnet
      ca ${keys}/ca.pem
      cert ${keys}/server.pem
      key ${keys}/server.key
      dh none
      keepalive 5 20
    '';
  };

  nodes.machine = {
    networking = {
      useDHCP = false;
      # NetworkManager sets eth1 up.
      interfaces = pkgs.lib.mkForce { };
      firewall.enable = false;
      networkmanager = {
        enable = true;
        plugins = [ pkgs.networkmanager-openvpn ];
        unmanaged = [ "interface-name:eth0" ];
        ensureProfiles.profiles = {
          street = {
            connection = {
              id = "Street";
              type = "ethernet";
              interface-name = "eth1";
            };
            ipv4 = {
              method = "manual";
              address1 = "192.0.2.2/24,192.0.2.1";
            };
          };
          declared = {
            connection = {
              id = "Declared";
              type = "wireguard";
              interface-name = "wg-declared";
              autoconnect = false;
            };
            wireguard.private-key = pkgs.lib.fileContents "${keys}/client.wg";
            ipv4 = {
              method = "manual";
              address1 = "10.7.0.2/24";
            };
          };
        };
      };
    };
    users.users = pkgs.lib.genAttrs [ "alice" "bob" ] (_: {
      isNormalUser = true;
      extraGroups = [ "networkmanager" ];
    });
    services.getty.autologinUser = "alice";
    virtualisation.memorySize = 1024;
  };

  testScript = ''
    import shlex

    secrets = [
        machine_line.strip()
        for name in ["client.wg", "client.key"]
        for machine_line in open(f"${keys}/{name}").read().splitlines()
        if "-----" not in machine_line
    ] + ["somebodys-secret"]


    def person(who, command):
        # With a session of their own, without which NetworkManager shows them less.
        return f"systemd-run -q --wait --pipe --uid={who} -p PAMName=login -p WorkingDirectory=/tmp -E PATH=/run/current-system/sw/bin -E RUST_LOG=trace {command}"


    def vpn(*args, who="alice"):
        words = " ".join(shlex.quote(a) for a in args)
        said = machine.succeed(f"{person(who, '${devices}/bin/vpn-file')} {words} 2>/tmp/log", timeout=120).strip()
        log = machine.succeed("cat /tmp/log")
        machine.log(f"{who}, {args}: {said}; {len(log)} bytes of log")
        for secret in secrets:
            assert secret not in said + log, "a key in the log"
        return said


    def nothing_ran():
        machine.fail("ls /tmp/ran-up /tmp/ran-down")


    def nothing_left():
        assert vpn("list") == declared, vpn("list")
        machine.fail("ls /home/alice/.local/share/networkmanagement/certificates/nm-openvpn/* 2>&1")
        machine.fail("ls -d /run/user/*/posture-vpn-*")
        on_disk = machine.succeed("ls /etc/NetworkManager/system-connections").split()
        assert on_disk == [], on_disk


    start_all()
    server.wait_for_unit("openvpn-lab.service")
    server.wait_for_unit("wireguard-wg0.service")
    # Only through a VPN: the machine sends it everything else as well.
    server.succeed("${pkgs.iptables}/bin/iptables -I INPUT -i eth1 -d 10.0.0.0/8 -j DROP")
    machine.wait_for_unit("NetworkManager.service")
    machine.wait_until_succeeds("ping -c1 -W1 192.0.2.1", timeout=60)
    machine.wait_until_succeeds("loginctl list-sessions | grep alice", timeout=60)
    machine.succeed(
        "cp -r ${files} /home/alice/files && chown -R alice /home/alice && chmod -R u=rwX,go= /home/alice/files",
        "install -d -o alice -m 700 /home/alice/.ssh",
        "echo x | install -o alice -m 600 /dev/stdin /home/alice/.ssh/id_example",
    )
    office, lab = "/home/alice/files/Example Office.conf", "/home/alice/files/example-lab.ovpn"
    declared = "Declared, WireGuard, , declared"

    with subtest("a file is read and nothing is saved"):
        nothing_left()
        said = vpn("look", office)
        for line in [
            "name: Example Office",
            "kind: WireGuard",
            "server: 192.0.2.1:51820",
            "traffic: Only for: 10.9.0.0/24",
            "PostUp = /run/current-system/sw/bin/touch /tmp/ran-up | PreDown",
        ]:
            assert line in said, said
        said = vpn("look", lab)
        for line in ["kind: OpenVPN", "server: 192.0.2.1:1194", "traffic: All traffic", "ignored: dhcp-option"]:
            assert line in said, said
        assert "commands: up " in said and "| down " in said, said
        nothing_left()

    with subtest("a broken file says what is wrong and saves nothing"):
        for name, words in [
            ("broken.conf", "The key on line 2 is not a valid one"),
            ("broken.ovpn", "NetworkManager does not understand line 4"),
            ("nosy.ovpn", "It wants to read "),
        ]:
            said = vpn("add", f"/home/alice/files/{name}", "Broken")
            assert said.startswith(words), said
            nothing_left()

    with subtest("without the plugin it says so"):
        machine.succeed("mkdir /tmp/none && mount --bind /tmp/none /etc/NetworkManager/VPN")
        said = vpn("look", lab)
        machine.succeed("umount /etc/NetworkManager/VPN")
        assert said == "OpenVPN is not installed for NetworkManager", said

    with subtest("each kind is added, connects and is removed"):
        for path, name, kind, inside in [
            (office, "Office", "WireGuard, 192.0.2.1:51820", "10.9.0.1"),
            (lab, "Lab", "OpenVPN, 192.0.2.1:1194", "10.8.0.1"),
        ]:
            assert vpn("add", path, name) == "added"
            row = f"{name}, {kind}"
            assert row in vpn("list").splitlines(), vpn("list")
            # Its owner's alone.
            assert vpn("list", who="bob") == declared, vpn("list", who="bob")
            # It waits to be asked, also after a restart, and has its keys then.
            machine.succeed("systemctl restart NetworkManager")
            machine.wait_until_succeeds("ping -c1 -W1 192.0.2.1", timeout=60)
            machine.sleep(5)
            assert row in vpn("list").splitlines(), vpn("list")
            machine.fail(f"ping -c1 -W1 {inside}")
            if kind.startswith("WireGuard"):
                for what, end in [("by-itself", ", by itself"), ("when-asked", "")]:
                    assert vpn(what, name) == "done"
                    rows = [r.replace(", up", "") for r in vpn("list").splitlines()]
                    assert row + end in rows, rows
            else:
                keys = machine.succeed("stat -c '%U %a' /home/alice/.local/share/networkmanagement/certificates/nm-openvpn/*")
                assert keys.splitlines() == ["alice 600"] * 3, keys

            said = vpn("up", name)
            assert said == "done", said
            machine.wait_until_succeeds(f"ping -c1 -W1 {inside}", timeout=30)
            assert f"{row}, up" in vpn("list").splitlines(), vpn("list")
            assert vpn("down", name) == "done"
            machine.wait_until_fails(f"ping -c1 -W1 {inside}", timeout=30)
            # Also while it is connected.
            assert vpn("up", name) == "done"
            assert vpn("remove", name) == "done"
            machine.wait_until_fails(f"ping -c1 -W1 {inside}", timeout=30)
            nothing_left()
            nothing_ran()

    with subtest("no key is in the system's log either"):
        journal = machine.succeed("journalctl --no-pager")
        for secret in secrets:
            assert secret not in journal, "a key in the journal"
  '';
}
