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
- A launcher that learns which result you pick for which words.
- The full palette exported to terminals and other apps. They get dark or light, the nearest accent, high
  contrast and reduced motion.

**Installation**
- Distributions other than NixOS.
- A binary cache, so that Nix need not compile Posture.
- Verified support for AMD and NVIDIA graphics.
- The login screen and user switching. Both are in the code and unsupported.

## Left out on purpose

- **Plugins.** One program can keep its parts consistent because it knows all of them.
- **Compositors without sway's IPC.** Hyprland and niri have good shells already.
- **A clipboard history on disk.** Passwords pass through the clipboard, and a file outlives them.
- **Weather, calendar and agenda.** They poll the network for something you look at twice a day.
- **A count of unread notifications, or a row of quick settings, on the bar.** It counts unread messages
  only for chat apps, shows state that needs you, and is otherwise still. [Its rules](internals/BAR.md) explain why.
- **Endless animation.** Nothing breathes, pulses or spins while the desktop is at rest.
- **Reports sent anywhere.** Problem reports stay on your computer.
