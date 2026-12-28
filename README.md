# Raven Plugins

All Raven plugins live in this repository. Fix a plugin bug or add a new plugin with a pull request here, without changing the Raven app.

| Path | What it holds |
| :--- | :--- |
| `<plugin-name>/` | A bundled WebAssembly plugin (Rust). Raven's installer builds every folder here into the app. |
| `catalog/plugins/<id>/` | A community plugin for Raven's **Plugin Catalog** tab. It is not built into the app. |
| `catalog/index.json` | The Plugin Catalog index, generated from `catalog/plugins/`. |
| `tools/generate_public_catalog.py` | Regenerates and checks `catalog/index.json`. |

## Fix a bundled plugin

1. Fork this repository and clone your fork.
2. Edit `<plugin-name>/src/lib.rs`.
3. Build and check your change (see below).
4. Open a pull request. The **Plugins** workflow checks that every plugin builds.

Bundled plugins use the `raven-sdk` crate from the [Raven repository](https://github.com/ravenwo/raven). `Cargo.toml` pins the commit under `[workspace.dependencies]`. When a plugin needs a newer SDK, change `rev` to the Raven commit you need.

### Build a plugin

The repository pins its Rust toolchain in `rust-toolchain.toml` (nightly with `rust-src` and the `wasm32-unknown-unknown` target). rustup installs it on the first `cargo` command.

```sh
cargo build --release --target wasm32-unknown-unknown -p blur-nsfw
```

The output is `target/wasm32-unknown-unknown/release/blur_nsfw.wasm`. Raven loads a smaller component wrapped by `raven-plugin-pack` from the Raven repository; the installer's `installer/build-windows.ps1` builds all plugins from this repository. Install [binaryen](https://github.com/WebAssembly/binaryen) (`wasm-opt`) to shrink the modules.

Check the whole workspace before you open a pull request:

```sh
cargo check --workspace --target wasm32-unknown-unknown
```

### Add a bundled plugin

1. Copy a plugin folder to `<new-name>/` (`Cargo.toml` and `src/lib.rs`).
2. Set `name = "<new-name>"` in its `Cargo.toml` and call `raven_sdk::plugin!` in `src/lib.rs` with your description, version, author, and grants.
3. Add `"<new-name>"` to `members` in the root `Cargo.toml`.
4. Build it, then open a pull request.

## Add a Plugin Catalog plugin

Plugins in `catalog/plugins/` are offered in **Raven Settings → Plugin Catalog** for users to install. Each folder needs an `index.js` with a `// @...` header and a `README.md`. See [`catalog/plugins/README.md`](catalog/plugins/README.md).

```sh
python tools/generate_public_catalog.py
```

Commit `catalog/index.json` with your plugin. The **Plugin catalog** workflow checks the index on pull requests and regenerates it on `main`.

## How Raven uses this repository

- The [Raven repository](https://github.com/ravenwo/raven) includes this repository at `plugins-wasm/` as a git submodule. Its installer build packs every bundled plugin from here.
- After a change merges here, the Raven app picks it up when its `plugins-wasm` submodule moves to the new commit: in the Raven repository run `git submodule update --remote plugins-wasm` and commit the change before the next installer build or release.
- Raven reads `catalog/index.json` from `main` for the **Plugin Catalog** tab.
- Bundled plugin IDs, and built-in IDs that Raven lists in its Plugins tab, stay out of `catalog/plugins/`; the catalog generator rejects them.

## Contributing and license

- **Contributing:** See [CONTRIBUTING.md](CONTRIBUTING.md)
- **License:** See [LICENSE](LICENSE) (EUPL-1.2)
