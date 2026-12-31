
<div align="center">

```
██████╗ ███╗   ███╗██╗    ██╗██╗██████╗ ███████╗
██╔══██╗████╗ ████║██║    ██║██║██╔══██╗██╔════╝
██║  ██║██╔████╔██║██║ █╗ ██║██║██████╔╝█████╗
██║  ██║██║╚██╔╝██║██║███╗██║██║██╔═══╝ ██╔══╝
██████╔╝██║ ╚═╝ ██║╚███╔███╔╝██║██║     ███████╗
╚═════╝ ╚═╝     ╚═╝ ╚══╝╚══╝ ╚═╝╚═╝     ╚══════╝
```

**dmWipe 1.2.0 for Raven desktop**

Preview and delete messages in a DM or group DM, newest first.

</div>

> [!WARNING]
> Deletion is permanent. Run `/wipe dry` first to check the filters. Discord decides which messages your account can delete. A preview counts matches and cannot predict permission errors.

## Quick start

1. Enable **dmWipe** in Raven's plugin settings and choose which messages to keep.
2. Open a DM and run `/wipe dry`, or right-click the conversation and choose **Dry run (preview)**.
3. For a copy of the conversation, set **Backup** to **Clipboard** before the preview. Save the JSON somewhere private when the preview finishes.
4. Check the match count. To proceed, run `/wipe` or choose **Delete all messages** in the conversation menu. Both respect your filters and the **Dry run** setting.
5. Use **Pause**, **Resume** or **Cancel** on the floating card. Running `/wipe` again during a run also cancels it. An in-flight request can still finish.

Use `/wipestats` to see the last summary. Only one conversation can run at a time. Reloading Raven clears the summary and stops the run.

## Settings

| Setting | Default | Behavior |
|---|---|---|
| `delay` | 250 ms | Delay between deletion requests |
| `dryRun` | Off | Preview matches at every entry point without deleting |
| `backup` | Off | With Clipboard selected, copy the scanned messages as JSON when the run ends |

### Filters

| Setting | Type | Default | Keeps |
|---|---|---|---|
| `keepPinned` | toggle | on | Pinned messages |
| `keepLast` | number | `0` | The newest N messages |
| `keepLinks` | toggle | off | Messages containing `http` |
| `keepAttachments` | toggle | on | Messages with attachments |
| `keepReactions` | toggle | off | Messages that have reactions |
| `keepBots` | toggle | on | Messages whose author is marked as a bot |
| `keepText` | text | empty | Messages containing the substring, case insensitive |

## How it works

The plugin checks the channel ID and type before starting. It reads pages of up to 100 messages and applies the filters before queuing deletions. If Discord rejects a bulk request, dmWipe falls back to individual requests. Later passes only retry failed message IDs. The progress card shows the counts as pages arrive.

The plugin uses Raven's `discord_read` and `discord_write` grants. Clipboard backups include filtered messages and may contain private content. A cancelled run can only copy pages already scanned. A backup from a deletion run reaches the clipboard **after** the run, so use a separate preview to save a copy beforehand. The JSON contains message data and attachment references, not downloaded files.

## Build

From the root of [ravenwo/plugins](https://github.com/ravenwo/plugins), run

```sh
cargo check --workspace --target wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown -p dm-wipe
```

The workspace includes `dm-wipe/Cargo.toml` and `dm-wipe/src/lib.rs`. Raven's [packaging step](../README.md#build-a-plugin) turns the raw WebAssembly module into a loadable component.

## License

This bundled version is licensed under [EUPL-1.2](../LICENSE).
