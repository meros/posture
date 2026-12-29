# Posture on NixOS: `programs.posture.enable = true;` next to
# `programs.sway.enable` or Poise's module. docs/INSTALL.md is the guide.
#
# It needs no Home Manager: the user units come with the package, and they
# start only in a session that speaks sway's IPC.
self:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.programs.posture;
  json = pkgs.formats.json { };
  keys = "${cfg.package}/share/posture/sway";
  providers =
    lib.optionalAttrs (cfg.authProviders.face.socket != null) {
      face = {
        protocol = 1;
        inherit (cfg.authProviders.face) socket;
      };
    }
    // lib.optionalAttrs cfg.authProviders.sudoCard.enable {
      sudo_card = {
        protocol = 1;
        inherit (cfg.authProviders.sudoCard) socket;
      };
    };
in
{
  options.programs.posture = {
    enable = lib.mkEnableOption "Posture, a desktop shell for Poise and sway";

    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.posture;
      defaultText = lib.literalExpression "posture.packages.\${system}.posture";
      description = "The Posture package.";
    };

    settings = lib.mkOption {
      inherit (json) type;
      default = { };
      example = {
        idle.lock_after_s = 600;
        bar.clock_date = true;
      };
      description = ''
        The defaults for every user of this computer. What a user changes in
        Posture's own settings goes to `~/.config/posture/settings.json` and
        wins. The names are those of `crates/model/data/settings-defaults.json`.
        "Copy as Nix" on a settings page copies that page as this option.
      '';
    };

    glass = lib.mkOption {
      inherit (json) type;
      default = { };
      example = {
        clarity = 0.2;
        material.refraction = 1.4;
      };
      description = ''
        The glass every user of this computer starts with, on a compositor
        that draws it: what differs from the glass Posture ships. What a user
        changes goes to `~/.config/posture/glass.json` and wins. The names in
        `material` are those of `crates/ui/data/shipped-material.json`;
        "Copy as Nix" on the Glass page copies all of it.
      '';
    };

    authProviders = {
      face.socket = lib.mkOption {
        type = lib.types.nullOr (lib.types.strMatching "/.+");
        default = null;
        example = "/run/example-face/session.sock";
        description = ''
          The session socket of a face service that speaks
          `docs/protocols/FACE.md`. It may then open the lock screen, so name
          only a service you trust with that. Null: no face unlock.
        '';
      };
      sudoCard = {
        enable = lib.mkEnableOption ''
          Posture's password card for `sudo` in a terminal. It needs a PAM
          module that speaks `docs/protocols/SUDO_CARD.md`, which this option
          does not install
        '';
        socket = lib.mkOption {
          type = lib.types.strMatching "[A-Za-z0-9_-][A-Za-z0-9._-]*\\.sock";
          default = "posture-sudo.sock";
          description = "The name, in `$XDG_RUNTIME_DIR`, of the socket the module connects to.";
        };
      };
    };

    modules = lib.mkOption {
      type = lib.types.attrsOf json.type;
      default = { };
      example = lib.literalExpression ''
        {
          my-server = {
            title = "My server";
            icon = "server";
            always_visible = true;
            state.unit = "my-server.service";
            actions.stop = {
              label = "Stop";
              stop = "my-server.service";
            };
          };
        }
      '';
      description = ''
        What this computer adds to Posture: an icon in the bar and a page in
        the panel for each, described and not programmed. The name becomes the
        id. docs/MODULES.md has the format.
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    assertions =
      let
        unknown = lib.subtractLists [
          "clarity"
          "frost_scale"
          "geometries"
          "material"
        ] (lib.attrNames cfg.glass);
      in
      [
        {
          assertion = unknown == [ ];
          message = "programs.posture.glass has no ${lib.concatStringsSep ", " unknown}; it has clarity, frost_scale, geometries and material.";
        }
      ];

    environment.systemPackages = [ cfg.package ];

    environment.etc = {
      "posture/settings.json" = lib.mkIf (cfg.settings != { }) {
        source = json.generate "posture-settings.json" cfg.settings;
      };

      # Who may help with a login (docs/AUTH_PROVIDERS.md). No file: nobody.
      "posture/auth-providers.json" = lib.mkIf (providers != { }) {
        source = json.generate "posture-auth-providers.json" providers;
      };

      "posture/glass.json" = lib.mkIf (cfg.glass != { }) {
        source = json.generate "posture-glass.json" cfg.glass;
      };

      # The keys. Sway's own default config includes this folder, and Poise's
      # built-in one its own; a config of the user's takes one line more.
      "sway/config.d/posture.conf".source = "${keys}/posture.conf";
      "poise/config.d/posture.conf".source = "${keys}/posture.conf";
      # What sway does not have, such as the workspace switcher.
      "poise/config.d/posture-poise.conf".source = "${keys}/posture-poise.conf";
      # Posture brings the bar. This hides the one in sway's default config.
      "sway/config.d/posture-bar.conf".text = ''
        exec_always swaymsg -q bar bar-0 mode invisible
      '';
    }
    // lib.mapAttrs' (
      id: module:
      lib.nameValuePair "posture/modules/${id}.json" {
        source = json.generate "posture-module-${id}.json" (
          {
            version = 1;
            inherit id;
          }
          // module
        );
      }
    ) cfg.modules;

    # The bar's icons are characters of a Nerd Font.
    fonts.packages = [
      pkgs.nerd-fonts.ubuntu-sans
      pkgs.ubuntu-sans
      pkgs.jetbrains-mono
    ];

    # The lock screen's password. It asks the fingerprint reader itself, and
    # PAM would hold the reader while it waits for a finger.
    #
    # An account whose password is empty opens the lock with any text, as it
    # opens a login. PAM looks at the account itself: nobody who has a password
    # gets in without it. An account with no valid password at all cannot be
    # told from one that has it, so it is locked like the rest
    # (docs/INSTALL.md, "Without a password").
    security.pam.services.posture-lock = {
      fprintAuth = lib.mkDefault false;
      # As the login at a text console has it.
      allowNullPassword = lib.mkDefault (config.security.pam.services.login.allowNullPassword or false);
    };

    # The password dialog. NixOS starts polkit's helper from a socket.
    security.polkit.enable = true;

    # What the panel's pages talk to.
    programs.dconf.enable = lib.mkDefault true;
    services.pipewire = {
      enable = lib.mkDefault true;
      pulse.enable = lib.mkDefault true;
    };
    services.upower.enable = lib.mkDefault true;

    # Which screen or window an app may see (docs/SHARING.md). Before the
    # default of a compositor's module, after a line of the user's own.
    xdg.portal.wlr.settings.screencast = {
      chooser_type = lib.mkOverride 900 "dmenu";
      chooser_cmd = lib.mkOverride 900 "${lib.getExe' cfg.package "posture"} share";
    };

    systemd.packages = [ cfg.package ];
    systemd.user.services =
      lib.genAttrs
        [
          "posture"
          "posture-idle"
          "posture-polkit-agent"
        ]
        (_: {
          # NixOS does not read a unit's [Install] section.
          wantedBy = [ "graphical-session.target" ];
          # The session's PATH, not the short one NixOS gives a service.
          enableDefaultPath = false;
        });
  };
}
