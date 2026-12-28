# Plugin Catalog sources

Each folder here is one community plugin for **Raven Settings → Plugin Catalog**. The folder name is the stable plugin ID: lowercase letters, digits, `-` or `_`, up to 64 characters.

Include two files:

- `index.js`: the plugin, with a `// @...` header at the top.
- `README.md`: what the plugin does and how to use it.

```js
// @description Briefly says what the plugin does
// @version 0.1.0
// @author Your Name
// @permissions
// @platform desktop
// @enabled false
```

- `@description`, `@version`, and `@author` are required.
- `@permissions` lists the plugin permissions (see Raven's docs). Leave it empty for a plugin that reaches nothing.
- `@platform` is optional: `desktop`, `mobile`, or a comma-separated list such as `desktop, mobile`. Omit it to run everywhere.
- `@enabled false` keeps the plugin off until the user turns it on.

Do not use a bundled plugin ID here. Bundled plugins are the Rust folders at the root of this repository and ship with Raven. Built-in IDs that Raven lists in its Plugins tab, such as `no-track` and `fake-nitro`, are reserved too; the catalog generator rejects both.

After adding or editing a folder, run:

```sh
python tools/generate_public_catalog.py
```

Commit the new `catalog/index.json` too. On `main`, GitHub Actions regenerates the index when catalog files change. Raven downloads each plugin over HTTPS and verifies the SHA-256 in `catalog/index.json`.

Only submit plugins you have reviewed and are allowed to publish.
