# Playing cyrus

cyrus is an unfinished rebuild. You can enter worlds, use the implemented controls,
and save and resume cyrus sessions. A complete playthrough and full fidelity to
Redguard have not been accepted. This guide describes current source; published
packages may lag recent fixes. See the [delivery issues](https://github.com/michidk/cyrus/issues/92)
for current support and [accepted differences](DIFFERENCES.md) for deliberate deviations.

## Start

Buy the GOG release of *The Elder Scrolls Adventures: Redguard* and install or
extract it. cyrus includes no game data. Download a native package from the
[releases](https://github.com/michidk/cyrus/releases), extract it and run `cyrus`.
Choose the inner `Redguard` folder containing `RGFX.EXE`, `maps` and `fxart`.
Keep the surrounding GOG folder intact so companion CD media remains available.
The install is read-only apart from its `REDGUARD.CHT` cheat file; cyrus keeps its own settings and saves elsewhere.

For the browser build, choose the outer GOG folder containing both `DOSBOX` and
`Redguard`. Select it again after reloading the page. Click or press a key in the
game to enable browser audio. A URL-based game-file server is also supported;
[Setup](SETUP.md#browser-build) explains it.

Choose **New Game** in the book menu. The introduction plays before the starting
world loads. Wait for loading to finish before using gameplay controls.

## Controls

**Verified:** gameplay bindings come from the installed `KEYS.INI` and your
saved Controls settings. The table gives the bindings in the GOG install used
for acceptance. Other installations or saved overrides can differ. Open
**Options → Controls** to inspect or change your actual bindings.

| Input | Action |
| --- | --- |
| Arrow Up / Down | Forward / backward |
| Arrow Left / Right | Left / right movement or turning, according to player state |
| Left Shift | Walk/run modifier; also the configured dialogue-skip input |
| Space | Jump |
| Alt | Look |
| Ctrl | Action, including activation or attack when admitted by player state |
| S | Quick sword |
| H | Quick health item |
| I | Inventory |
| Comma / period | Previous / next inventory item |
| L | Logbook |
| M | Island map |

A configured action does not establish that every movement, encounter or item
state is supported. Unfinished traversal and interaction remain tracked in the
[controller](https://github.com/michidk/cyrus/issues/65) and
[gameplay](https://github.com/michidk/cyrus/issues/4) issues.

**Verified:** the following shortcuts are handled by cyrus independently of the
editable gameplay bindings. F1, gameplay book shortcuts and Quick Save require
the installed `final_version` setting; the tested GOG install enables it.

| Input | Action |
| --- | --- |
| Escape, then release | Open the gameplay book; close or back out of other screens |
| F1 | Show Cyrus and original compatibility versions; Enter, Escape or Action closes it |
| F2 / F3 | Open Save / Load; Escape returns directly to gameplay |
| F4 / F5 / F6 | Open Display / Sound / Controls; Escape returns directly to gameplay |
| F7 | Toggle auto-defend |
| F8 | Cycle conditional candle, candle, and candle with numeric health |
| Tab | Toggle walk mode |
| F9 | Quick save, when saving is permitted; successful storage shows “Game Saved.” |
| F10 | Show credits; Escape returns to the world |
| F11 | No fixed gameplay shortcut |
| Backtick (`` ` ``) | Open cyrus inspection settings |
| F12 | Open or close the developer console |

In the book, use Up/Down to select, Enter to activate, Left/Right to adjust an
option, and Escape to return. Wait for a page turn to settle. Mouse clicking
book entries is not implemented. Key rebinding starts when you activate a
Controls entry; Escape cancels capture. Browser or desktop shortcuts may
intercept function keys before the game receives them.

The fly camera is the bundled `flycam` mod (see [bundled mods](../mods/README.md)): activate it in the
Mods window under Backtick, then Insert toggles it; WASD flies, the mouse looks and Space/Left Shift
move up and down, and its speed is a setting of the mod. With **Move the player with the camera** on,
the player follows the camera while it flies, so the world around the camera loads and scripts and
triggers react as if the player were there. With **Leave the player where the camera stops** on,
leaving the camera drops the player there instead. The browser build, which loads no mods, keeps a
built-in **Flycam** in the Backtick menu; it also flies the book's camera in the menu.

The controls and the follow camera are always the original's; Modern mode changes only how the
game looks. A gamepad works in every mode: in the world its stick or D-pad and face buttons are the
installed joystick controls (South attacks or activates, East jumps, West looks, North is the walk
modifier; rebind them on the Controls page), Start opens the book and Back the inventory. In the book,
the logbook and the inventory, the D-pad or left stick moves the selection, South confirms and East or
Start goes back. Mouse look, camera-relative W, A, S and D movement and analog steering come from the
bundled `movement` mod (see [bundled mods](../mods/README.md)): activate it in the Mods window under Backtick. In a
browser, click the game to lock the cursor for its mouse look, also after Escape released it.

## Support bundles

Start the desktop game through `cyrus-launcher` and leave the launcher running.
It minimizes during play and closes on a normal exit. If the game fails to start,
returns an error or is killed, the launcher opens **Technical Support**.
A forced exit can look like a crash. A frozen game must exit before the launcher
can detect it. You can also open **Technical Support** manually.

Select **Export ZIP** to create a file under `support/` in the Cyrus config
directory, then **Open folder** to find it. Nothing is uploaded. The report
includes the launcher version, platform, current presentation choices, enabled
mod IDs and available versions. It includes up to 512 KiB from the latest daily
game log if available. After a failure, export before closing the launcher to
include the failure message and up to 64 KiB of captured game error output.

The **Saved game** list starts with **Do not include**. You can choose one
existing native Cyrus slot, newest first. The ZIP contains that saved progress,
including any thumbnail. It cannot recover unsaved progress. Original Redguard
slots are excluded. Review logs for personal paths and keep any bundle
containing a save private. The **Issue tracker** button opens GitHub separately.

## Save and resume

**Verified:** native and browser builds support cyrus save slots with gameplay
thumbnails. While alive in a resumable world, press F2 or open the book and
choose **Save**. Choose a new slot, enter a description and confirm it. Selecting
an existing save edits its description and overwrites that slot. The Save page
reports errors; wait for completion before quitting.

Press F3 or choose **Load**, select the saved entry and confirm it. Loading
restores the accepted session and prepares its required worlds before returning
to gameplay. To check a save, quit or reload, reconnect the same install, then
load that entry. **Continue** resumes the world already held by the open book.

F9 replaces the reserved **Quick Save Game** entry and has no gameplay thumbnail.
The success dialog returns automatically after half a second; failed storage
never displays success. The conditional F8 mode hides the candle only after its
health/weapon feedback expires, with the sword sheathed and inventory closed.
Quitting through the book from a live world writes **Redguard AutoSave**; quitting
from the death book removes that automatic save. Manual saves remain separate.
Saving can be unavailable while the game cannot capture a resumable state.

Native saves live under `slots/` in cyrus's config directory. On Linux the default
is `~/.config/cyrus`; `CYRUS_CONFIG_DIR` overrides it, and an existing local
`game-config/` directory takes precedence over platform defaults. Back up the
whole config directory with the game stopped.

Browser saves use IndexedDB for the current site and browser profile. Reopen the
same address and profile to find them. Private browsing, clearing site data, or
changing the server's hostname or port can remove or hide those saves. Selecting
the game folder again reconnects assets; it does not import saves from the install.

Cyrus saves use its own versioned format. Original Redguard slots are read-only
import inputs on native builds. Selecting one starts automatic conversion to a
Cyrus session before restoration. Conversion does not write a converted save;
use **Save** after a successful import to keep it in Cyrus's native store.
Original slots are never overwritten or deleted by Cyrus.

**Verified:** original entries display their stored book previews and sort newest
save-file modification time first, with slot number breaking ties, following
preservation's saved-image and book-list rules. A save without a preview leaves
the picture empty rather than substituting its loading screen.

**Unknown:** complete original-save compatibility. Unsupported script or service
state rejects the load and preserves the previous session; the partial-import
fallback is disabled. Original-save continuation remains unaccepted. See the
[compatibility investigation](https://github.com/michidk/cyrus/issues/93).
Original-format export was [retired](https://github.com/michidk/cyrus/issues/419).

## Current limitations

- Full-game progression, alternate quest order and a new-game-to-ending
  playthrough remain unaccepted. Working startup, combat or save checks do not
  establish that the game can be finished.
- Movement, collision, follow camera, climbing and swimming still have open
  fidelity work. Remaining mouse-bound actions are incomplete; the right stick and triggers do nothing without a mod.
- Rendering, lighting, HUD, logbook, audio and movie synchronization still have
  open comparisons and defects. Faithful is the default; optional Modern settings
  do not imply that every proposed Modern control is implemented.
- Many developer commands and cheat effects remain unavailable. An accepted
  cheat value does not imply its gameplay effect works; read the console result.
- Linux and web have bounded clean-install and save/resume acceptance. Package
  availability on other platforms is not a claim of tested hardware support.
  Software rendering can be slow. Physical-GPU performance and audible output
  were not established by the headless release checks.

Report a problem with your cyrus version, platform, install source, scene,
steps and visible error in [GitHub issues](https://github.com/michidk/cyrus/issues).
Do not attach game assets, original saves or other copyrighted game data publicly.
