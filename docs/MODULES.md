# Modules

A module adds something of yours to Posture: a backup, a server, an update that waits. It gets an icon
in the bar, a page in the panel, a place in the search and a switch in the settings. It holds no code.
One file describes it, any script reports how it is doing, and Posture draws it like everything else.

- [An example](#an-example)
- [The description](#the-description)
- [The state](#the-state)
- [Follow a systemd unit](#follow-a-systemd-unit)
- [Actions](#actions)
- [On NixOS](#on-nixos)
- [When it does not show](#when-it-does-not-show)

## An example

The description, `~/.config/posture/modules/my-update.json`:

```json
{
  "version": 1,
  "id": "my-update",
  "title": "System update",
  "icon": "download",
  "prefixes": [":update"],
  "state": { "file": "/run/my-update/state.json" },
  "refresh": { "run": ["my-update", "check"] },
  "actions": {
    "apply": { "label": "Update now", "start": "my-update.service" }
  }
}
```

The state, which your script writes to `/run/my-update/state.json`:

```json
{
  "status": "ready",
  "summary": "14 packages can be updated.",
  "rows": [{ "label": "Checked", "value": "today 08:00" }],
  "lists": [{ "title": "New", "items": ["firefox 146", "linux 7.3.9"] }],
  "actions": ["apply"]
}
```

Restart the shell with `systemctl --user restart posture`. A download icon with a dot stands in the bar,
and `:update` opens the page with the button.

## The description

One file for each module, named after its id. Those in `/etc/posture/modules` are for every user, and
those in `~/.config/posture/modules` are your own; yours replaces one with the same id. Posture reads
them when it starts.

| Field | | What it says |
|---|---|---|
| `version` | required | `1` |
| `id` | required | The file's name without `.json`: small letters, digits and dashes |
| `title` | required | The name on the page, in the search and in the settings |
| `state` | required | Where the state comes from: `{"file": "..."}` or [`{"unit": "..."}`](#follow-a-systemd-unit) |
| `icon` | | A name from the list below, or one character of a Nerd Font |
| `prefixes` | | What opens the page. `:id` always does. Posture's own prefixes win, also at the start of a longer one: `:sys` opens Power & system, so `:system-update` cannot open a module |
| `always_visible` | `false` | Keep the icon in the bar while the status is idle |
| `stale_after_s` | | Seconds after which an old state file counts as a warning |
| `refresh` | | Run when the page opens, at most every ten seconds, and for a minute at most: `run`, `start` or `stop` as in [an action](#actions) |
| `actions` | | [The buttons](#actions), by name |

The state file's path is a full one, or starts with `~/` or `$XDG_RUNTIME_DIR/`.

Icons: `account`, `alert`, `backup`, `bell`, `bug`, `calendar`, `chart`, `clock`, `cloud`, `coffee`,
`cog`, `database`, `disk`, `docker`, `download`, `email`, `eye`, `flash`, `folder`, `git`, `heart`,
`home`, `key`, `light`, `network`, `package`, `printer`, `puzzle`, `robot`, `rocket`, `server`,
`shield`, `sync`, `temperature`, `upload`, `web`, `wrench`.

## The state

Only `status` is required.

| Field | What it holds |
|---|---|
| `status` | `idle`, `working`, `ready`, `warning`, `failed` or `unknown` |
| `summary` | A sentence, on the page and in the icon's tooltip |
| `rows` | Facts: `{"label": "...", "value": "..."}`, 20 at most |
| `lists` | `{"title": "...", "items": ["..."]}`, 5 lists of 50 at most |
| `actions` | The names of the actions that can be taken now, in the order to show them |

Use `idle` when there is nothing to do, `ready` when something waits for you, and `warning` when it
should be looked at. Posture picks the [colours and marks](internals/BAR.md#modules).

Everything is shown as plain text, one line for each value, cut at 300 characters. A file over 64 KB is
not read. Posture reads the file again when it changes, so nothing has to poll. Write the new state
beside the old one and rename it, so that nobody reads half of it:

```sh
echo '{"status": "idle"}' > state.json.tmp && mv state.json.tmp state.json
```

## Follow a systemd unit

For something that only runs or does not, no script is needed:

```json
{
  "version": 1,
  "id": "my-server",
  "title": "My server",
  "icon": "server",
  "always_visible": true,
  "state": { "unit": "my-server.service" },
  "actions": {
    "start": { "label": "Start", "start": "my-server.service" },
    "stop": { "label": "Stop", "stop": "my-server.service", "confirm": "Stop the server?" }
  }
}
```

A running unit is `idle`, a failed one `failed`. The page shows Start while it is stopped and Stop while
it runs. Add `"user": true` beside `unit`, `start` or `stop` for a unit of your own session.

## Actions

| Field | What it does |
|---|---|
| `label` | The words on the button. Required |
| `run` | A program and its arguments, as a list. No shell reads them, so `~` and `$HOME` stay as they are |
| `start`, `stop` | A systemd unit, or a list of them |
| `user` | `true` for units of your own session |
| `confirm` | A question. The button then takes a second press |

An action has exactly one of `run`, `start` and `stop`.

A program runs as a unit of its own, `posture-module-ID`, so it goes on when the shell restarts. The
page shows the end of its output. A module runs one at a time.

To start a system unit without a password you need a polkit rule for it. Without one the password card
asks, or the page says that it was refused.

**What is trusted.** Only the description says what runs. The state can pick among its actions and cannot
add one, so a script that writes a state gets no more rights through Posture. Modules never show on the
lock screen or the login screen.

## On NixOS

```nix
programs.posture.modules.my-server = {
  title = "My server";
  icon = "server";
  always_visible = true;
  state.unit = "my-server.service";
  actions.stop = {
    label = "Stop";
    stop = "my-server.service";
  };
};
```

This writes `/etc/posture/modules/my-server.json`; `version` and `id` are filled in.

## When it does not show

- A description with a mistake is left out, and the log says why:
  `journalctl --user -u posture | grep module`.
- An idle module hides its icon. Its page still opens.
- It may be switched off under Settings, Bar, Modules. The setting is `modules.off`, a list of ids.
