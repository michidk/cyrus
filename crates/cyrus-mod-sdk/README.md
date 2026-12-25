# cyrus-mod-sdk

Guest-side Rust API for Cyrus WebAssembly mods. This workspace crate wraps the
host's WIT interfaces with typed handles, a `Mod` trait and `export_mod!`.
It depends on guest bindings and the portable SOUP identity types; it has no
native mod host, Bevy or Wasmtime dependency.

The host and shared hook definitions live in
[`cyrus-mods`](../cyrus-mods/README.md). Loadable mods and the
[authoring guide](../../mods/README.md) live under `mods/`.

## Usage

For a bundled mod under `mods/<name>`, depend on:

```toml
[dependencies]
cyrus-mod-sdk = { path = "../../crates/cyrus-mod-sdk" }
```

Implement `Mod::frame` and call `cyrus_mod_sdk::export_mod!(YourMod)`.
Wasvy creates a fresh guest instance for each call. Declare versioned typed state
keys instead of storing values in guest statics:

```rust,ignore
const TIMER: StateKey<f32> = StateKey::session("timer", 1);
const FLIGHT: StateKey<[f32; 7]> = StateKey::world("flight", 1);
```

`StateKey::session` survives reloads and world changes until the game exits.
`StateKey::instance` expires on disable, successful reload or reactivation.
`StateKey::world` also expires on world replacement. Increment the key's schema
version when its `Persist` layout changes. Missing, expired or mismatched values
load as `None`; empty lists remain distinct from missing values. Writes report
whether the host accepted them and reject nonfinite values.

The wire interface is `cyrus:mods@0.2.0`. Rebuild external guests using the old
interface; the bundled mods are rebuilt with the host. SDK and host must use the
same pinned Wasvy version.

## Observations and requests

- `AnimationGroup` reexports the existing named SOUP groups. Player animation
  reads and movement animation requests use that type.
- Actor snapshots and damage observations use lifecycle `ActorId` tokens when
  available. Script names are display metadata; `Actor::player` identifies the
  selected player without comparing names.
- Actor pages contain at most 128 observations. Scenery bases and names use
  pages of 256 pieces, and `Scenery::tilts` submits bounded batches.
- `Camera::drive` returns `Result<(), CameraError>`; invalid positions or zero
  or nonfinite quaternions leave an earlier valid request intact.
- Terrain revisions request preparation on demand. Region pages preserve
  centroid assignment and source triangle order through a spatial index.
- Physics source reads request a captured binding; only a validated claim
  requests solver creation. Pending guests retry `ClaimError::Unavailable`.


## Testing

```sh
cargo test -p cyrus-mod-sdk
just verify mod-sdk
cargo build --locked --release --target wasm32-wasip2 --manifest-path mods/actor-info/Cargo.toml
```

SDK helper tests run on the host. Bundled mods remain independent workspaces
and compile this crate for `wasm32-wasip2`; the SDK has no loadable mod manifest.
