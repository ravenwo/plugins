#!/usr/bin/env python3
"""Regenerates catalog/index.json from catalog/plugins.

Each folder in catalog/plugins is one JavaScript plugin:

    catalog/plugins/<id>/index.js   plugin source with a `// @...` header
    catalog/plugins/<id>/README.md  what the plugin does

Usage:
    python tools/generate_public_catalog.py          write catalog/index.json
    python tools/generate_public_catalog.py --check  fail if it is out of date
"""

import hashlib
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PLUGIN_DIR = ROOT / "catalog" / "plugins"
INDEX = ROOT / "catalog" / "index.json"
RAW_BASE = "https://raw.githubusercontent.com/ravenwo/plugins/main/catalog/plugins/"
ID = re.compile(r"^[a-z0-9][a-z0-9_-]{0,63}$")
# Built-in plugin IDs that Raven's Plugins tab and launcher still list although
# they no longer have a crate folder here. A catalog plugin with one of these
# IDs would be hidden in the app, so the catalog keeps them reserved too.
RETIRED_BUNDLED = frozenset(
    (
        "client-theme",
        "copy-emoji-markdown",
        "copy-file-contents",
        "custom-commands",
        "custom-idle",
        "fake-nitro",
        "image-filename",
        "message-click-actions",
        "message-link-embeds",
        "message-logger",
        "mutual-group-dms",
        "no-track",
        "platform-indicators",
        "quick-delete",
        "reply-timestamp",
        "server-info",
        "show-connections",
        "unindent",
        "user-messages-pronouns",
        "user-voice-show",
        "valid-reply",
    )
)


def bundled_plugins():
    """IDs Raven already treats as bundled or built-in."""
    path = ROOT / "Cargo.toml"
    names = set(RETIRED_BUNDLED)
    if not path.is_file():
        return names
    text = path.read_text(encoding="utf-8")
    block = re.search(r"members\s*=\s*\[(.*?)\]", text, re.S)
    if not block:
        return names
    names.update(re.findall(r'"([^"]+)"', block.group(1)))
    return names


def header(source):
    """The `// @key value` tags Raven reads from the top of a plugin file."""
    tags = {}
    for line in source.splitlines():
        line = line.strip()
        if not line:
            continue
        if not line.startswith("//"):
            break
        tag = line[2:].strip()
        if not tag.startswith("@"):
            continue
        key, _, value = tag[1:].partition(" ")
        tags[key] = value.strip()
    return tags


def platform(value):
    targets = [part.strip() for part in value.split(",") if part.strip()]
    if not targets:
        raise ValueError("@platform lists no target")
    return targets[0] if len(targets) == 1 else targets


def entry(folder, bundled):
    name = folder.name
    if not ID.match(name):
        raise ValueError(
            f"{name}: folder name must be 1 to 64 lowercase letters, digits, - or _"
        )
    if name in bundled:
        raise ValueError(
            f"{name}: is a bundled or built-in plugin; keep it out of catalog/plugins"
        )
    source_path = folder / "index.js"
    readme_path = folder / "README.md"
    if not source_path.is_file():
        raise ValueError(f"{name}: missing index.js")
    if not readme_path.is_file() or not readme_path.read_text(encoding="utf-8").strip():
        raise ValueError(f"{name}: missing README.md")
    # Hash the bytes GitHub serves: the blob stores LF line endings, also when
    # a Windows checkout writes CRLF into the working tree.
    data = source_path.read_bytes().replace(b"\r\n", b"\n")
    try:
        source = data.decode("utf-8")
    except UnicodeDecodeError as err:
        raise ValueError(f"{name}: index.js is not UTF-8: {err}") from err
    tags = header(source)
    for key in ("description", "version", "author"):
        if not tags.get(key):
            raise ValueError(f"{name}: index.js needs a // @{key} line")
    item = {
        "name": name,
        "description": tags["description"],
    }
    if tags.get("platform"):
        item["platform"] = platform(tags["platform"])
    item["format"] = "js"
    item["url"] = f"{RAW_BASE}{name}/index.js"
    item["sha256"] = hashlib.sha256(data).hexdigest()
    return item


def catalog():
    bundled = bundled_plugins()
    plugins = []
    if PLUGIN_DIR.is_dir():
        for folder in sorted(PLUGIN_DIR.iterdir(), key=lambda path: path.name):
            if folder.name.startswith(".") or not folder.is_dir():
                continue
            plugins.append(entry(folder, bundled))
    return plugins


def main():
    args = sys.argv[1:]
    unknown = [arg for arg in args if arg != "--check"]
    if unknown:
        print(f"usage: {Path(__file__).name} [--check]", file=sys.stderr)
        return 2
    try:
        plugins = catalog()
    except ValueError as err:
        print(f"catalog: {err}", file=sys.stderr)
        return 1
    content = json.dumps(plugins, indent=2) + "\n"
    current = INDEX.read_text(encoding="utf-8") if INDEX.is_file() else ""
    if "--check" in args:
        if current != content:
            print(
                "catalog/index.json is out of date. Run: python tools/generate_public_catalog.py",
                file=sys.stderr,
            )
            return 1
        print(f"catalog/index.json is current ({len(plugins)} plugins)")
        return 0
    if current != content:
        INDEX.parent.mkdir(parents=True, exist_ok=True)
        INDEX.write_text(content, encoding="utf-8", newline="\n")
    print(f"catalog/index.json updated ({len(plugins)} plugins)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
