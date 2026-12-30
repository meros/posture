# Launcher

`Super+Space` opens one search field for apps, open windows, settings, switches, sums and shell
commands. This page covers what you can type, which keys work, and how the results are ordered.

## What you can type

| Type | You get | `Enter` |
|---|---|---|
| `firefox` | Apps, open windows and everything else that matches | Opens the selected row |
| `dark`, `blur` | The setting itself, with its control | Changes a switch or a choice in place |
| `no sleep`, `lock`, `restart` | A switch or an action | Does it. Restart, shut down and log out ask for a second `Enter` |
| `2*21`, `sqrt 2` | The answer | Copies it |
| `=(1920/16)*9` | The calculator, with your recent sums | Copies the answer |
| `=5 km in miles` | Units and currencies, [with elephant](#where-the-results-come-from) | Copies the answer |
| `>git status` | A command line | Runs the command in your shell and closes the launcher |
| `:bt` | A page of the panel, or of the settings | Goes into the page |
| `:` | Every page and its prefixes | |

### Pages

A page of the panel opens as you type its prefix, and longer words work too: `:net` and `:network` are
the same page.

| Page | Prefixes |
|---|---|
| Wi-Fi and network | `:wifi`, `:net`, `:vpn`, `:wg` |
| Bluetooth | `:bt`, `:blue` |
| Displays | `:disp`, `:screen` |
| Sound | `:audio`, `:vol`, `:mic` |
| Clipboard | `:clip`, `:cb` |
| Notifications | `:notif`, `:quiet`, `:dnd` |
| Power and system | `:power`, `:sys` |
| Now playing | `:media`, `:music` |

Settings pages, such as `:glass` or `:idle`, open on `Enter`. [SETTINGS.md](SETTINGS.md) lists their
prefixes, and `:set` opens the settings where you left them.

### Settings

A query that names a setting puts it above the apps, with its switch, choices or slider in the row.
An installed app goes above a setting that is named after it: `foot` and `fo` give the terminal first,
and `foot colours` gives the setting.
For settings that change how the desktop looks, such as `dark` or `frost`, the controls move to the
bottom edge of the screen so you can watch the desktop while you adjust them. Hold `Before`, or
press `Alt+B`, to compare with how it was. `Shift+Enter` opens the selected setting on its settings
page.

### Windows

Typing part of a window's title or its app's name lists the open windows that match. The window you
are in is left out, since going there would do nothing. A window that is put away in the scratchpad is
found too, after the open ones: `Enter` brings it to the workspace you are on.

Press `Tab` on an app that is running to see all its windows as live cards: the left and right arrows
step through them, and up and down go between workspaces. The windows that are put away come last,
under `Put away`.

### Commands

`>` runs the rest of the line in your `$SHELL`. `Enter` hands it to the compositor, so what you start
keeps running after the launcher closes. `Ctrl+Enter` keeps the launcher open and shows the output
there; `Ctrl+C`, `Esc` or editing the line stops the command. Both run it in your home folder, with the
`PATH` your compositor was started with.

The list under the line completes the word at the cursor, also in the middle of a line:

- The first word is a command: a program on that `PATH`, or one the shell has built in. So is the word
  after `|`, `;`, `&&`, `sudo`, `env`, `exec` and the like.
- Every other word is a file or a folder. After `cd` only folders are listed. A relative path counts from
  your home folder, or from the folder of a `cd folder &&` before it.
- After a program, `Tab` also asks for its options and subcommands, such as `git ch` or `ls --`. This
  uses the completions that are installed for fish, else those of
  [bash-completion](https://github.com/scop/bash-completion). fish has a description for most. Without
  either you get files. It does not matter which shell you use yourself.
- `~`, `$HOME` and other variables are read as the shell reads them, and stay as you typed them.
- Hidden files are listed once the name starts with a dot. Upper and lower case only matter when both
  give a match.
- Names with spaces, quotes or other special characters are written so that the shell reads the same name.

`Tab` writes as much as all matches have in common, then goes through them. `Enter` on a chosen match
takes it and does not run the line. The grey text after the cursor is what `Right` adds.

Nothing you type is run to complete it: a word with `$(…)` in it gets no matches. The completions of a
program are small programs themselves, and some start it to ask (`git branch`). So they run only when you
press `Tab`, never while you type, and stop at the next key or after 1.5 seconds. A folder that does not
answer, such as a network drive that is away, gives none either, and does not hold up the launcher.
Aliases are not offered, because a shell that runs one command does not know them.

On an empty line you see the commands you ran from here since you logged in, the last one first. They are
kept in memory only, and the history of your shell is not read: both can hold secrets.

## Keys

| Key | What it does |
|---|---|
| `Up`, `Down`, or `Ctrl+P`, `Ctrl+N` | Move through the results |
| `Enter` | Open, run or switch the selected row |
| `Alt+1` to `Alt+9` | Pick a row by its number |
| `Right`, with the cursor at the end of the text | More for the selected row: its windows, a duration, a slider. After `>`, take the grey text |
| `Tab`, `Shift+Tab` | The windows of the selected app. After `>`, complete the word, then go through the matches |
| `Up` on an empty line after `>` | The command before |
| `Ctrl+Enter` after `>` | Run the command and show its output here |
| `Shift+Enter` | Open the selected setting in the settings. In the calculator, copy and close |
| `Ctrl+,` | Open the settings |
| `F6` | Put the cursor back in the field from inside a page |
| `Esc` | Close the list of matches after `>`, go back one step, then close |

## Where the results come from

Posture finds most results without help from another program:

- **Apps** come from their desktop entries: your own data directory first, then `XDG_DATA_DIRS`. The
  list is read each time the launcher opens, so a newly installed app is there. Terminal programs
  open in `xdg-terminal-exec`, `$TERMINAL`, or the first known terminal that is installed.
- **Open windows** come from the compositor.
- **Settings, pages, switches and actions** are built in.
- **Arithmetic** is worked out inside the launcher. The input is read as numbers and a fixed set of
  functions; it is never run as code.

The rest comes from [elephant](https://github.com/abenz1267/elephant), the search daemon behind the
Walker launcher. It is optional. When it runs, it adds clipboard matches,
app actions, web search, files, bookmarks, emoji, and unit and currency conversion. Without it those
rows are absent, and "Search the web" opens DuckDuckGo in your browser. Posture's own clipboard
history is the page `:clip`. It works without elephant and stays in memory, while elephant keeps a
clipboard history of its own on disk. It holds text and pictures, the pictures up to 64 MB together.

Settings > Launcher has a switch for each kind of result. Files, bookmarks and emoji are off by
default.

## How results are ranked

A match comes first and habit second. Results are ordered by how well they match, and what you
launch often moves up from there. Each launch adds one point to an item, and the points halve every
seven days, so this week's work counts for more than last month's. Ten launches in a week lift an
item about seven rows; a single launch a month ago hardly moves it. Use never adds a result that does
not match what you typed.

Sums, clipboard entries, symbols and windows are not remembered. The history holds at most 300 items
and stays on this computer, in `~/.local/state/posture/launcher-frecency.json`. Settings > Launcher
has "Rank by use" to turn ranking off and "Forget history" to delete the file.

## Why typing stays quick

The launcher makes its own rows at once and never waits for another program. It narrows the rows it
already has from elephant to those that still match, asks elephant for new ones after a short pause
in the typing, and swaps them in when they arrive. An answer to an older query is dropped.

The code is in `crates/launcher` (finding and running) and `crates/panel` (drawing the results).
