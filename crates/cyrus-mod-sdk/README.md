# cyrus-mod-sdk

Guest-side Rust API for Cyrus WebAssembly mods. This workspace crate wraps the
host's WIT interfaces with typed handles, a `Mod` trait and `export_mod!`.
It depends on guest bindings, not the native mod host, Bevy or Wasmtime.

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
Keep state across calls in `Cx::memory`; Wasvy creates a fresh guest instance
for each call. The SDK and host must use the same pinned Wasvy version.

## Testing

```sh
cargo test -p cyrus-mod-sdk
just verify mod-sdk
cargo build --locked --release --target wasm32-wasip2 --manifest-path mods/actor-info/Cargo.toml
```

SDK helper tests run on the host. Bundled mods remain independent workspaces
and compile this crate for `wasm32-wasip2`; the SDK has no loadable mod manifest.
