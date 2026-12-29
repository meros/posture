# The NixOS module beside what other people have. Each system is evaluated and none is built, so
# this holds what the module sets, not how it runs: nix/install-test.nix and nix/pc-test.nix do that.
{
  pkgs,
  lib,
  posture,
}:
let
  system =
    module:
    (lib.nixosSystem {
      modules = [
        posture.nixosModules.posture
        {
          nixpkgs.hostPlatform = pkgs.stdenv.hostPlatform.system;
          fileSystems."/" = {
            device = "/dev/disk/by-label/root";
            fsType = "ext4";
          };
          boot.loader.grub.device = "nodev";
          system.stateVersion = lib.trivial.release;
          programs.posture.enable = lib.mkDefault true;
          programs.sway.enable = true;
        }
        module
      ];
    }).config;

  complaints = c: map (a: a.message) (lib.filter (a: !a.assertion) c.assertions) ++ c.warnings;
  starts = c: unit: c.systemd.user.services.${unit}.wantedBy or [ ] == [ "graphical-session.target" ];
  units = [
    "posture"
    "posture-idle"
    "posture-polkit-agent"
  ];

  plain = system { };
  gnome = system {
    services.desktopManager.gnome.enable = true;
    services.displayManager.gdm.enable = true;
  };
  plasma = system {
    services.desktopManager.plasma6.enable = true;
    services.displayManager.sddm.enable = true;
  };
  # Posture speaks PulseAudio's protocol, so the older server will do.
  pulse = system {
    services.pulseaudio.enable = true;
    services.pipewire.enable = false;
  };
  parts = system {
    programs.posture = {
      idle.enable = false;
      polkitAgent.enable = false;
      keys.enable = false;
      shareChooser.enable = false;
    };
  };
  # The way before the options above.
  byUnit = system { systemd.user.services.posture-idle.enable = false; };
  off = system { programs.posture.enable = false; };
  kiosk =
    module:
    system {
      imports = [ module ];
      users.mutableUsers = false;
      users.users.root.hashedPassword = "!";
      users.users.kim.isNormalUser = true;
      users.allowNoPasswordLogin = true;
      services.displayManager.autoLogin.user = "kim";
    };
  older = system {
    programs.posture.package = posture.packages.${pkgs.stdenv.hostPlatform.system}.posture // {
      stdenv.cc.libc.version = "2.1";
    };
  };
  overlay = system (
    { pkgs, ... }:
    {
      nixpkgs.overlays = [ posture.overlays.default ];
      programs.posture.package = pkgs.posture;
    }
  );

  claims = {
    "no system has anything to complain about" =
      lib.concatMap complaints [
        plain
        gnome
        plasma
        pulse
        parts
        byUnit
        overlay
      ] == [ ];
    "all of it starts" = lib.all (starts plain) units;
    "beside GNOME and Plasma too" = lib.all (starts gnome) units && lib.all (starts plasma) units;
    "there is a sound server" = plain.services.pipewire.pulse.enable;
    "a part that is off does not start" =
      starts parts "posture" && !starts parts "posture-idle" && !starts parts "posture-polkit-agent";
    "and leaves its files out" =
      !(parts.environment.etc ? "sway/config.d/posture.conf")
      && !(parts.environment.etc ? "poise/config.d/posture.conf")
      && (parts.xdg.portal.wlr.settings.screencast.chooser_cmd or null) == null;
    "a unit turned off by hand stays off" = !byUnit.systemd.user.services.posture-idle.enable;
    "Posture turned off leaves nothing" =
      !(off.systemd.user.services ? posture)
      && !(off.security.pam.services ? posture-lock)
      && lib.filter (lib.hasInfix "posture") (lib.attrNames off.environment.etc) == [ ];
    "somebody who can never unlock is warned" =
      lib.any (lib.hasInfix "programs.posture.idle.enable")
        (kiosk { }).warnings;
    "but not one who has a password, or no lock" =
      (kiosk { users.users.kim.hashedPassword = "$y$j9T$x"; }).warnings == [ ]
      && (kiosk { programs.posture.idle.enable = false; }).warnings == [ ];
    "a lock screen older than the system's PAM is said" =
      lib.any (lib.hasInfix "glibc 2.1,") older.warnings;
  };
  broken = lib.attrNames (lib.filterAttrs (_: holds: !holds) claims);
in
if broken == [ ] then
  pkgs.runCommand "posture-module-test" { } "touch $out"
else
  throw "nix/module-test.nix: not true any more:\n${lib.concatMapStrings (c: "  - ${c}\n") broken}"
