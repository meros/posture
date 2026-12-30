# Problem and crash reports

Posture can save a report when something goes wrong, and saves one by itself when it crashes. Reports
stay on your computer. The code that makes them opens no network connection and starts no program that
does. Tests hold that by saving a report and a crash in a process without a network.

A report can hold a picture of your screen, and its log can hold whatever the shell logged. That is
why nothing is sent for you: read a report before you share it.

## Report a problem

Run `posture report`, or press "Report a problem" in Settings > Troubleshooting.

1. Drag a region to take a picture of it. `Esc` continues without one.
2. Describe what went wrong and what you expected.
3. Choose whether to attach the screenshot and the last 80 lines the shell logged.
4. Press Save. A notification says where the report is, and its Open button shows the folder.

`posture report window` and `posture report screen` take a picture of a window or the screen, and
`posture report none` takes none. To bind it to a key:

```
bindsym Mod4+Shift+F1 nop posture report
```

## Crashes

When the shell crashes, systemd restarts it and saves a crash report. The report has the error or the
signal, the stack, and the last 80 lines of the service's journal. A crash that happens again updates
the report it already has and counts up, so a crash loop leaves one report.

A logout is no crash, and neither is a compositor that ends or dies: Posture then ends the session's
services, itself among them. The journal says so.

If a report has no useful stack, the core dump may have been cut short. Raise `ProcessSizeMax` and
`ExternalSizeMax` in systemd's `coredump.conf` to keep it whole.

## Look at reports

Settings > Troubleshooting lists the reports, most recent first, with when each happened, how many times, and
in which build of Posture. Open shows the folder in the file manager, Copy path copies its location,
and Delete asks once and removes it.

Each report is a folder in `~/.local/state/posture/reports`, which only you can open:

| File | What it holds |
|---|---|
| `report.md` | The report as text: what happened, when, in which build, and the details |
| `report.json` | The same summary for the list in the settings |
| `screenshot.png` | The picture, if you attached one |
| `log.txt` | The last 80 log lines, if attached. A crash always has them |

In logs and crash details your home directory is written as `~`, and the name of your computer is left
out. The log does not say who sent a notification, which network or VPN you use, or what you typed in
the launcher. The message of a crash can still hold a piece of text that was on the screen. Posture keeps at most 50 reports
and 200 MB, and deletes the ones not seen for longest first.

If you open an issue on [GitHub](https://github.com/meros/posture), copy in only the parts of
`report.md` that you are happy to make public.

## How a crash gets its name

A Rust panic writes its message, location and backtrace to `~/.local/state/posture/panics` before the
program ends. `posture crash-report` reads that note, or the core dump if there is none, or the exit
line in the journal if there is neither. The file and line of the panic, or the top functions of the
stack, make a signature that names the report's folder. That is how the same crash finds its own
report again.
