# Choosing what to share

When an app asks to share a screen or a window, Posture shows a list of what there is, with a live
picture of the selected item beside it. This page covers how to use the chooser, what stays out of a
share, and how to set it up without the NixOS module.

Type to filter the list and use the arrow keys to move. `Enter` or a double click shares the selected
item. `Esc` or a click outside shares nothing.

## What the chooser guarantees

- **Nothing is shared unless you pick it.** Every other way out is a no: `Esc`, a click outside, a
  filter that matches nothing, a selected window that closes. If the chooser crashes, another one opens and asks again.
- **A stray key does not answer.** `Enter` counts only when the card has been up for half a second, so
  a key meant for the page that asked cannot share anything.
- **A locked session shares nothing.** A request during the lock is refused before anything opens, and
  locking closes a chooser that is up.

## Why some apps ask twice

Chromium asks once for the picture in its own dialog and again when you press its Share button. If
the second request comes within two minutes, your last pick is already selected and `Enter` shares
it. The chooser never answers by itself, because it cannot know that the same app is asking. For the
same reason it does not name the app: the portal does not say which one it is.

## What the pictures show

Posture captures only the selected item, and only while the chooser is open. If the compositor cannot
capture windows, you see their icons instead. The screen the chooser is on appears as it was just
before it opened, with its windows live on top, since a live picture of it would contain the chooser.

A window with a line break in its title is missing from the list. The portal reads one line as the
answer, so no chooser can name such a window.

## Keep a window private

On Poise you can [keep a window out of screen
sharing](https://github.com/meros/poise/blob/main/docs/PRIVATE_WINDOWS.md) with `poise_private`. The
chooser lists such a window greyed and marked, and you cannot pick it. When you share the whole
screen, a plain area takes its place, both in the chooser's picture and in the share.

While a window is private, Posture tells Poise which of its own surfaces never show a picture of a
window. The bar is one of them and stays in the share. Surfaces that can show one, such as
`Super+Tab`, pins, the bar's menus, notifications and the panel, are left out once Posture has such a
picture. To keep notifications out always, add this to Poise's config:

```
poise_private_layer posture-notification on
```

## Set it up without the module

The NixOS module configures the chooser. Elsewhere it works with
[xdg-desktop-portal-wlr](https://github.com/emersion/xdg-desktop-portal-wlr) 0.8 or later. Put this in
`~/.config/xdg-desktop-portal-wlr/config`:

```ini
[screencast]
chooser_type=dmenu
chooser_cmd=/path/to/posture share --fallback 'fuzzel --dmenu'
```

Then restart the portal with `systemctl --user restart xdg-desktop-portal-wlr`.

- Use `dmenu`, not `simple`. Only then does the portal say whether the app wants a screen or a window.
- Give the full path. The portal runs as a service with a short `PATH`.
- `--fallback` is optional and names another chooser. The running shell shows Posture's chooser; if it
  does not answer within 2.5 seconds, `posture share` opens one itself, and if that fails too it runs
  the fallback. Posture passes on only a line that the portal offered, whichever chooser it came from.
