# now-playing-rpc

Shows what you are listening to on your profile: song, artist, cover art, time
left and the current lyric line. Windows only. Ported from the
`now-playing-rpc` desktop app.

| File | What it is |
| :--- | :--- |
| `src/lib.rs` | The plugin: polls the media session, looks up lyrics and cover art, sets the activity. |
| `native/` | A Windows x64 helper library that reads the system media session (Spotify, browsers, VLC, anything Windows reports) and accepts reports from the Raven Web browser extension. Its own Cargo workspace, not part of the plugin build. |

No Spotify login or tokens are used. Lyrics come from
[LRCLIB](https://lrclib.net) and cover art from iTunes Search, then Deezer.

## Players and sites

The helper reads every Windows media session, not only the current one, and
skips sessions whose title is empty. It works with desktop players (Spotify,
Apple Music, iTunes, VLC, Media Player, foobar2000, MusicBee, AIMP, Winamp,
TIDAL, Deezer) and with browsers that publish media controls (YouTube, YouTube
Music, SoundCloud, Spotify Web, Amazon Music, Deezer, TIDAL, Qobuz).

Browser tabs often put the site name in the title, the artist in the channel
name, or nothing at all. The helper removes site suffixes (` - YouTube`,
` - YouTube Music`, ` | Pandora`, ` - SoundCloud` and others), splits
`Artist - Song` titles, and uses that title artist over an unrelated channel
name (for uploads by third-party channels) in browser sessions. It cleans
channel names (` - Topic`, `VEVO`, `Official`) and reads
`Song - song and lyrics by Artist` (Spotify Web) and
`Stream Song by Artist` (SoundCloud) tab titles. It returns the site or service
in the `source` field.

Pandora does not publish song data to Windows. For Pandora, install the Raven
Web browser extension: its content script reads the Pandora player page and
sends the song to the helper on `http://127.0.0.1:47610` to `47619` with an
`X-Raven-Now-Playing: 1` header. Web pages cannot add that header without a
cross-origin check, which the helper refuses, and the helper bound to loopback
only. A playing desktop player wins over a browser; a Pandora report wins over
a browser media session. Extension reports have no timeline, so they show the
artist instead of a lyric line.

YouTube and YouTube Music report ads through Windows as songs. The Raven Web
content script watches the YouTube player for an ad and tells the helper. While
that report is fresh, the helper hides the browser session, so an ad never
becomes an activity. The helper also drops browser sessions with clear ad text:
the title `Video Ad`, `Advertisement` or `Ads`, an artist that starts with
`YouTube Ads`, or a ` :15 | ` style duration marker. A browser playback report
from the extension with that ad text is also treated as an ad, so a Pandora ad
with clear ad text never becomes an activity. A playing desktop player still
wins during an ad.

## How it works

- `native/` exports `now_playing`, which asks Windows' Global System Media
  Transport Controls what is playing, checks for a fresh browser report, and
  replies with JSON (`player`, `source`, `title`, `artist`, `album`,
  `durationMs`, `positionMs`, `status`).
- The plugin loads the helper library once the user allows native code, checks
  it every `pollMs` and sets a Listening activity for the application ID in the
  settings. A media read that takes over 150 ms is given up and tried again on
  the next check, so a stuck player cannot hold the thread.
- The first line is `Song — Artist` while a lyric line is shown, else `Song`.
  It is cleaned for display: `(Official Video)` and similar labels are dropped.
  The second line is the current lyric line, else the artist, else the site or
  player name. A lyric line needs a known duration, so browser tabs and
  extension reports without one show the artist. The big picture is the cover
  art. While playing, the activity shows a playback progress bar with the track
  position and total length.
- Lyric and cover lookups try several title and artist pairs (raw, cleaned,
  and split in both orders when the artist is missing) and are cached for the
  last 60 songs. A new song waits up to a second for them so the first update is
  complete.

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

`https://github.com/ravenwo/plugins/releases/download/now-playing-rpc-native-5/raven_now_playing-x86_64-pc-windows-msvc.dll`

To change the helper library:

```sh
cargo test --release --manifest-path now-playing-rpc/native/Cargo.toml
cargo build --release --manifest-path now-playing-rpc/native/Cargo.toml
```

Publish `now-playing-rpc/native/target/release/raven_now_playing.dll` in a new
release tagged `now-playing-rpc-native-<n>` as
`raven_now_playing-x86_64-pc-windows-msvc.dll`, then update `NATIVE_URL` and
`NATIVE_SHA256` in `src/lib.rs` to the new tag and the file's SHA-256.
