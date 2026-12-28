# Roadmap

Where Posture has gaps, and what it leaves out on purpose. Nothing here has a date, and the order
within a list means nothing. Work in progress is in the
[pull requests](https://github.com/meros/posture/pulls).

## Gaps

**Accessibility and language**
- A solid version of the look for reduced transparency.
- Screen reader support across every surface.
- Translations. The interface is in English.

**Everyday use**
- An emoji and character picker that types into the focused window.
- Pictures in the clipboard history, which holds text only.
- Notification history that survives a restart of the shell.
- The full palette exported to terminals and other apps. They get dark or light, the nearest accent, high
  contrast and reduced motion.

**Installation**
- Distributions other than NixOS.
- A binary cache, so that Nix need not compile Posture.
- Verified support for AMD and NVIDIA graphics.
- A supported login screen, and switching between users.

## Left out on purpose

- **Plugins.** One program can keep its parts consistent because it knows all of them.
  [Modules](MODULES.md) are not plugins: they hold no code. A file says what to show and which command a
  button runs, and Posture draws it.
- **Compositors without sway's IPC.** Hyprland and niri have good shells already.
- **A clipboard history on disk.** Copied passwords would end up in a file.
- **An overview and a workspace switcher.** Poise has both, made of the real windows. A shell could only
  draw copies.
- **Weather, calendar and agenda.** They need regular network access, which Posture avoids.
- **A count of unread notifications, or a row of quick settings, on the bar.** It counts unread messages
  only for chat apps, shows state that needs you, and is otherwise still. [Its rules](internals/BAR.md) explain why.
- **Endless animation.** Nothing moves while the desktop is at rest. Only a prompt that waits for you, such
  as an armed fingerprint reader, does.
- **Reports sent anywhere.** Problem reports stay on your computer.
