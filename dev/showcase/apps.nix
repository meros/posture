# The programs and fonts in the pictures, as one folder with bin/ and share/, and the two compositors.
#   nix build --impure -f dev/showcase/apps.nix apps
let
  inherit ((builtins.fromJSON (builtins.readFile ../../flake.lock)).nodes.nixpkgs) locked;
  pkgs = (builtins.getFlake "github:NixOS/nixpkgs/${locked.rev}").legacyPackages.${builtins.currentSystem};
in
{
  sway = pkgs.sway;
  swayfx = pkgs.swayfx;
  apps = pkgs.buildEnv {
    name = "posture-showcase";
    ignoreCollisions = true;
    pathsToLink = [ "/bin" "/share" "/lib/gio" "/lib/gstreamer-1.0" ];
    paths = with pkgs; [
      # the sandbox and the camera
      bubblewrap bash coreutils findutils gnugrep gnused procps util-linux dbus jq python3
      curl ffmpeg-headless imagemagick libwebp grim wtype playerctl libnotify pipewire wireplumber
      # the apps
      foot helix foliate amberol swaybg
      # looks
      shared-mime-info gsettings-desktop-schemas adwaita-icon-theme hicolor-icon-theme papirus-icon-theme
      ubuntu-sans nerd-fonts.ubuntu-sans jetbrains-mono literata noto-fonts
    ];
  };
}
