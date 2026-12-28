# Contributing to Raven Plugins

Thank you for helping Raven plugins! Bug fixes, new plugins, and catalog entries are all welcome.

## Before you open a pull request

- Keep the change focused on one plugin or one catalog entry.
- Run `cargo fmt` and `cargo check --workspace --target wasm32-unknown-unknown`.
- If you changed `catalog/plugins/`, run `python tools/generate_public_catalog.py` and commit `catalog/index.json`.
- Runtime behavior needs Discord Phoenix on Windows or a supported platform to test. Say in the pull request what you tested.

## Pull requests

1. Fork this repository and create a branch.
2. Make your change.
3. Open a pull request against `main` and fill in the template.
4. Wait for the **Plugins** and **Plugin catalog** checks.

## Bundled plugins

Bundled plugins are the Rust crates in the top-level folders. They build with `raven-sdk` from the [Raven repository](https://github.com/ravenwo/raven), pinned in `Cargo.toml`. Do not edit `Cargo.lock` by hand; let Cargo update it.

## Catalog plugins

Put community plugins in `catalog/plugins/<id>/`. Only submit code you wrote or are allowed to share. A catalog entry makes the plugin installable by Raven users, so review your code before you open the pull request.

## Issues

- **Plugin bug:** use the plugin bug template and name the plugin, your Raven version, and your Discord Phoenix build.
- **Plugin idea:** use the plugin request template.
- **Raven app bug:** report it in the [Raven repository](https://github.com/ravenwo/raven/issues).

## License

By contributing, you agree that your contributions are licensed under the [EUPL-1.2](LICENSE).
