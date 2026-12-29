# now-playing-rpc

Shows what you are listening to on your profile: song, artist, cover art, time
left and the current lyric line. Windows only. Ported from the
`now-playing-rpc` desktop app.

| File | What it is |
| :--- | :--- |
| `src/lib.rs` | The plugin: polls the media session, looks up lyrics and cover art, sets the activity. |
| `native/` | A Windows x64 helper library that reads the system media session (Spotify, browsers, VLC, anything Windows reports). Its own Cargo workspace, not part of the plugin build. |

No Spotify login or tokens are used. Lyrics come from
[LRCLIB](https://lrclib.net) and cover art from iTunes Search, then Deezer.

## How it works

- `native/` exports `now_playing`, which asks Windows' Global System Media
  Transport Controls what is playing and replies with JSON.
- The plugin loads the helper library once the user allows native code, checks
  it every `pollMs` and sets a Listening activity for the application ID in the
  settings. A media read that takes over 150 ms is given up and tried again on
  the next check, so a stuck player cannot hold the thread.
- The first line is `Song — Artist` while a lyric line is shown, else `Song`.
  The second line is the current lyric line, else the artist. The big picture is
  the cover art. While playing, the activity counts down the time left.
- Lyric and cover lookups are cached for the last 60 songs. A new song waits up
  to a second for them so the first update is complete.

## Settings

| Key | Default | Meaning |
| :--- | :--- | :--- |
| `application` | `1587241270999523520` | Discord application ID; its name becomes the activity name. |
| `showLyric` | on | Show the current lyric line instead of the artist on the second line. |
| `showWhenPaused` | on | Keep the activity while paused. |
| `pollMs` | 500 | How often to check what is playing. |
| `minUpdateMs` | 200 | Smallest gap between updates; raise it if Discord drops lyric updates. |

The plugin sends a new activity at every lyric line change. Discord lets a
client set its status 5 times per 20 seconds and silently drops extra updates,
so on a fast song some lines may not land. Raise `minUpdateMs` to `4000` to
stay inside Discord's limit.

## The helper library

The plugin needs the `native` grant: Raven asks "Allow Native Code" the first
time the plugin loads its library, and reloads the plugin when the user
accepts. The library is a GitHub release asset of this repository, pinned by
URL and SHA-256 in `src/lib.rs`:

`https://github.com/ravenwo/plugins/releases/download/now-playing-rpc-native-1/raven_now_playing-x86_64-pc-windows-msvc.dll`

To change the helper library:

```sh
cargo test --release --manifest-path now-playing-rpc/native/Cargo.toml
cargo build --release --manifest-path now-playing-rpc/native/Cargo.toml
```

Publish `now-playing-rpc/native/target/release/raven_now_playing.dll` in a new
release tagged `now-playing-rpc-native-<n>` as
`raven_now_playing-x86_64-pc-windows-msvc.dll`, then update `NATIVE_URL` and
`NATIVE_SHA256` in `src/lib.rs` to the new tag and the file's SHA-256.
