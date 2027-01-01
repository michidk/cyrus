# cyrus-launcher

A resizable desktop window for game files, mods, presentation choices and support.
The backdrop is read at runtime from the player's own `REDGUARD.EXE` and scales to
cover the window without changing its aspect ratio; no game artwork is shipped.
Buttons and dialogs use scalable UI fonts, including labels without original bitmaps.
**Play Redguard** starts the adjacent `cyrus` executable. The launcher window hides
while the game runs, closes after a successful exit, and reappears with Technical
Support after an abnormal exit. A failed spawn keeps the launcher visible.
When no game folder is saved or found, the launcher asks for it and remembers the
choice for the game and asset viewer. **Mods** provides individual switches and
**Enable all** / **Disable all**. **Game Options** holds the game folder, startup
switches, presentation areas and cheats. **Technical Support** exports a local
ZIP and links the issue tracker. See [support bundles](../../docs/PLAYING.md#support-bundles).
The launcher uses eframe with the glow backend, so wgpu stays out of the binary.
Release bundles ship it beside `cyrus` (see [setup](../../docs/SETUP.md#releases)).

The launcher has its own burgundy-and-gold C icon. Windows game and launcher
executables carry version, description, product and contributor metadata; only
the launcher carries a custom icon. Native bundles also include macOS Finder
entry points and Linux desktop/application metadata. Versions come from the
workspace version, so a release bump updates every platform together.

## Modules

| Module | Responsibility |
| --- | --- |
| [main](src/main.rs) | The window, buttons and dialogs |
| [support](src/support.rs) | Child process status, bounded stderr and local ZIP export |
| [artwork](src/artwork.rs) | Reads the original launcher artwork from `REDGUARD.EXE` |
| [theme](src/theme.rs) | Scalable controls, reserved scrollbar space and the leather-and-gold palette |
| [mods](src/mods.rs), [fidelity](src/fidelity.rs), [cheats](src/cheats.rs) | The mod, fidelity and cheat choices as the game's files hold them |
| [settings](src/settings.rs) | Saves only the configuration group the player changed |
| [install](src/install.rs) | Finds the Redguard folder by the game's own rules, without linking the game |
| [picker](src/picker.rs) | The first screen when no game folder is known: choose it, then the launcher opens |
| [launch](src/launch.rs) | The launcher's own choices and the command that starts the game |

## Files

The launcher reads and writes the files the game reads at startup, all in the
config directory chosen by `cyrus-config`:

| File | Holds |
| --- | --- |
| `mods.json` | The active mods; the folders in `mods/` are listed from their `mod.toml` |
| `settings.toml` | The `[fidelity]` table, one `faithful` or `modern` per area; other keys are kept |
| `install.json` | The game folder the game remembered, shown and used for the artwork |
| `REDGUARD.CHT` | The cheats, in the game folder: the original game's own file, shared with the game |
| `launcher.json` | The launcher's own choices (a picked game folder, skip the splash, skip movies) |

## Notes

- Each control saves only its own group, so a group that failed to load is never
  overwritten; Play starts the game without rewriting configuration.
- Unreadable or malformed files (a mod manifest, a candidate cheat file) are
  reported and leave the previous selection intact. The Mods dialog lists enabled
  mods whose folders are missing so they can be disabled.
- The launcher keeps its own list of fidelity areas; a test against `cyrus-game`
  (a dev-dependency only) keeps it in step with the game's list.
- `artwork.rs` is the resource reader from the maiko launcher; it belongs in
  redguard-preservation once that crate reads launcher resources.

## Testing

```sh
cargo test -p cyrus-launcher
cargo build -p cyrus && cargo run -p cyrus-launcher   # Play needs the cyrus binary beside it
```

## Reworked Assets

Game Options offers **Generate reworked assets**, invoking the adjacent game's
generation-only CLI against the selected install. Generation is cancellable,
stopped when the launcher closes, and mutually exclusive with Play. Success and
bounded failure diagnostics are shown here; selection happens independently in
the in-game Backtick menu. **View generation coverage** opens the local report
of completed recipes, successful source-group bindings and Original fallbacks.
It is not a whole-game remaster. See [pack scope](../../docs/SETUP.md#reworked-model-pack).
