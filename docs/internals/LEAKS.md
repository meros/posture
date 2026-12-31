# Leaks

The shell is one process that runs for days and rebuilds rows, cards and pages all the while. Rust
frees memory without a collector, so a widget that something still holds stays until the process
ends. One leaked row per Bluetooth scan is enough to grow the shell by gigabytes in a few days. This
page has the rule that prevents it, the tests that hold the rule, and how to find a leak.

## The rule

**A handler never holds its own widget, or anything that owns it, strongly.**

GTK frees a widget when its last reference goes. A closure connected on a widget, or on a controller
added to it, is owned by that widget. If the closure holds the widget, an ancestor, or an `Rc` that
owns either, the widget owns itself and nothing will ever drop it. Taking it out of its parent does
not help, since that drops only the parent's reference.

The question to ask is what is left once the parent lets go. A rebuilt row leaks if a chain of strong
handles leads from something inside the row back into the row.

### Patterns

| What leaks | What to do |
|---|---|
| a controller's handler that holds the widget it is added to | reach it through the handler: `keys.widget()`, `gesture.widget()` |
| a child's handler that holds its parent | `root.downgrade()`, and upgrade inside |
| a popover's items that hold the popover | `button.ancestor(gtk4::Popover::static_type())` |
| a shared `Rc` closure that holds widgets, stored in handlers inside them | weak handles inside the shared closure |
| an `Rc<State>` that owns the whole tree, captured by a handler in it | `Rc::downgrade(&self)` |

A handler may hold strings, ids, services, a store, and state that does not own the row. A row's
handler may hold the pane's state, which owns the row's container: that does not leak the row, but it
does keep the pane, so it is wrong in a pane that is itself rebuilt. When in doubt, hold it weakly.
It costs one `upgrade()`, and the drop test tells you whether you were right.

### Subscriptions to services

Services live as long as the process, so a callback registered on one outlives any widget unless it
leaves. Each way in states how long it stays:

- `service.changes().watch(&owner, |owner| ...)` holds the widget weakly and ends when the widget is
  disposed. Use it for anything that is built more than once.
- `subscribe(f)` returns a `Subscription` that ends when it is dropped. Use it when the subscriber is
  not a widget. `.bind(&w)` ties it to one.
- `Demand::want()` returns a `Wanted`, and what was wanted (a recording of the microphone, a search for
  devices) goes on until the last one is dropped. Keep it in the widget's state only while the widget is
  on screen. Never start and stop such a thing directly: another page may want it too.
- `.forever(f)` and `observe_forever(f)` never end. Use them only for something built once per
  process, such as the OSD or the notification daemon.

### Surfaces dropped on close

Settings is built when it opens and dropped once it has stayed closed for 45 s
(`crates/app/src/surfaces.rs`). The panel is kept, because it has to open at once. A dropped surface
is torn down (`Surface::teardown`): its window is destroyed, and every signal handler and controller
in its tree is cut (`posture_ui::teardown::cut`). That frees even a tree whose handlers break the
rule above.

What the cut cannot reach is a holder outside the tree:

- **A subscription that does not leave.** A `forever` in anything a surface builds leaks once per
  open.
- **Work in flight.** A `spawn_work` completion or a timer holds what it captured until it runs, and
  a slow network service can make that ten seconds. Capture widgets weakly there, and whatever owns
  widgets too.
- **The window's focus.** GTK keeps a widget that is hidden or removed with the focus in it until the
  next frame, and a second one before that frame makes it forget the first for good (GTK 4.22). Move
  the focus out before you hide what holds it (`Pager::take_focus`).
- **A thread-local or a service field** that stores an `Rc` into the surface.
- **A service started per build.** Start services once and hand them to each build, as
  `HelmServices` does.

Rows rebuilt inside a surface that stays, such as the bar or an open list, get no teardown. Calling
`dispose` on them is no way out: some GTK widgets crash on a second dispose. There the rule is all
there is.

## The tests

**Everything built more than once gets a drop test:** a row that a list rebuilds, a card, a sheet
built per open. Build it with the real builder (services have `fixture` constructors), drop it, and
assert that it is gone. The test must not keep a handle itself, as in
`let ui::Row { root, .. } = ui::row(...)`, or it reports its own.

The helpers are in `posture_ui::gtk_test` (`crates/ui/src/gtk_test.rs`):

- `run(what, || ...)` runs the body on the one GTK thread. Every widget test needs it.
- `assert_freed(what, root)` drops `root` and fails if any widget under it is still alive. It names
  the types, and the top of each surviving tree with its classes and text, which is usually enough to
  find the builder.
- `watch(&root)` and `Watched::assert_gone(what)` are for a list that rebuilds: watch before the
  update, then check that the rows it let go of went too. `watch_children(&container)` watches only
  the rows of a container that stays.
- `wait_until(what, cond)` runs the main loop until something you expect has happened. `settle(ms)`
  runs it for a fixed time. Use `settle` only to check that something does *not* happen; before any
  other assertion it guesses at the machine's speed.

A test for something that subscribes also checks that the service's `len()` or `slot_count()` is back
where it was. A surface dropped on close is tested through its teardown. Good examples to copy:

- a row: `a_dropped_device_row_is_freed` in `crates/widgets/src/bluetooth/tests.rs`
- a card: `a_dropped_card_is_freed` in `crates/notifications/src/card.rs`
- a whole surface: `a_dropped_helm_is_freed` in `crates/panel/src/tests.rs`, and
  `every_pane_is_freed_with_settings` in `crates/settings/src/tests.rs`
- the building blocks: `crates/ui/src/ui/leak_tests.rs`

These tests need a display. `dev/check.sh` gives them a headless sway and sets
`POSTURE_REQUIRE_DISPLAY=1`, so that a missing one fails instead of skipping them.

## The soak

`dev/leak-soak.sh` finds what no drop test covers. It starts the shell in a headless session, repeats
every scenario many times and counts the live widgets before, halfway and after: the panel and all
its pages, every settings pane, search, notifications, the OSD, the key sheet, workspace switches,
windows that come and go, and a Bluetooth scan that never settles. The panel and settings are dropped
300 ms after closing, so every open is a new build.

A widget type counts as a leak when it grows by at least half the number of repetitions, in both
halves of the run, while the total grows as much. A type that grows while the total stays flat is
churn. One that grows in a single half is a step, such as a list that filled late. Both are shown and
neither fails the run.

```sh
dev/leak-soak.sh --bin target/debug/posture            # all of them
dev/leak-soak.sh --only workspaces,notify --reps 40
dev/leak-soak.sh --list
```

It runs on every pull request that changes a crate, on `main` against the Nix package, and in
`dev/gate.sh` against the release binary. A new surface or list gets a scenario. `posture page
<prefix>` opens any page of the panel, and text that is not a prefix is typed into the search field.

## The gauges

The running shell counts its own widgets (`crates/base-gtk/src/census.rs`). It wraps GTK's
`constructed`, counts each widget by type, and takes it off the count when it is finalised.

- `posture census` prints the live widgets by type, most first. Ten minutes after the start the shell
  takes a census to compare with; from then on the output begins with what has grown since.
- `posture census windows` counts per window, hidden or visible, which shows the surface that holds
  them.
- Every hour the shell compares again, and logs an error that names the types when the count has
  grown by more than 10 000.
- Every five minutes it logs memory and widget count: `journalctl --user -t posture -g rss_mb` shows
  the slope.
- `posture crash-report --leak MB` saves a report on this computer with the census, keyed by the type
  that grew most. A timer of yours can run it before it restarts a shell that has grown too large.
  [QUALITY.md](../QUALITY.md) explains the reports.

## Finding a leak

1. Run `posture census` twice with some use in between, or run `dev/leak-soak.sh`.
2. The type that grew, and what you did meanwhile, point at the builder.
3. Write the drop test for that builder, and watch it fail.
4. Find the handler that holds its own widget or an owner of it, make it weak, and watch the test
   pass.

A heap profiler shows leaked widgets only as anonymous `g_malloc0`, so start with the census. For
memory that is not widgets, use heaptrack (`nix run nixpkgs#heaptrack`), on `.posture-wrapped` and
not on the wrapper, or it never reaches the shell.

## GPU memory

A hidden window is not a leak but costs like one. GTK keeps its renderer, and the renderer keeps four
images the size of the window: over 100 MB for a surface that covers a 4K screen, held by the shell
and imported by the compositor.

- `shell::Surface` gives them back once a surface that spans its output has been hidden for 5 s
  (`release_buffers`). The window is unrealised, which frees the renderer, and realised again, so the
  next show misses only the buffers.
- For one colour over the whole output, use `shell::FlatSheet` and not a window. It is one pixel that
  the compositor stretches.

`dev/hidden-buffers.sh` opens and closes every such surface on a headless 4K output and fails if a
full-size buffer is left at rest. It needs a GPU, and `dev/gate.sh` runs it.
