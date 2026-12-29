# The scripts of the VM tests, type-checked and linted as when a test is built, but without the
# computers behind them: neither Posture nor Poise is compiled. So a pull request hears in a minute
# of a script that main could not even start.
#
#   nix build -L .#test-scripts
{
  pkgs,
  # Each test, by name.
  tests,
}:
let
  inherit (pkgs) lib;
  scriptOf =
    _: test:
    (test.extend {
      modules = [
        {
          # The text alone: what it names is not built.
          testScript = lib.mkForce (builtins.unsafeDiscardStringContext test.config.testScriptString);
          # What says how to start the computers, and with that, needs them.
          driverConfigurationFile = lib.mkForce pkgs.emptyFile;
          enableOCR = lib.mkForce false;
        }
      ];
    }).config.driver;
in
pkgs.linkFarm "test-scripts" (lib.mapAttrs scriptOf tests)
