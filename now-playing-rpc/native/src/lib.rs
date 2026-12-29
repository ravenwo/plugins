//! Windows helper library for the `now-playing-rpc` Raven plugin.
//!
//! The host calls `now_playing` and this library asks Windows' Global System
//! Media Transport Controls (what Spotify, browsers, VLC and the rest report)
//! what is playing, then replies with one JSON object (or `{}` when nothing
//! is playing).
//!
//! Exports: `raven_native_init(*const Api) -> i32` and `now_playing(arg, len,
//! reply, slot)`, the exports of `crates/raven-runtime/src/native.rs`.

use std::{
   cell::Cell,
   ffi::c_void,
   time::{
      Duration,
      Instant,
      SystemTime,
      UNIX_EPOCH,
   },
};

use windows::Media::Control::{
   GlobalSystemMediaTransportControlsSession as Session,
   GlobalSystemMediaTransportControlsSessionManager as Manager,
   GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
};
use windows_future::{
   AsyncStatus,
   IAsyncOperation,
};

/// `reply(slot, bytes, len)` copies the bytes back to the host.
type Reply = unsafe extern "C" fn(slot: *mut c_void, bytes: *const u8, len: usize);

const COINIT_MULTITHREADED: u32 = 0;
/// `CoInitializeEx` returns this when the thread is already initialized with
/// another apartment model. WinRT still works from such a thread.
const RPC_E_CHANGED_MODE: i32 = 0x8001_0106_u32 as i32;
/// 100-nanosecond ticks between 1601-01-01 and 1970-01-01.
const EPOCH_TICKS: i64 = 116_444_736_000_000_000;
const TICKS_PER_MS: i64 = 10_000;

#[link(name = "ole32")]
unsafe extern "system" {
   fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
}

thread_local! {
   static COM_READY: Cell<bool> = const { Cell::new(false) };
}

/// WinRT needs the calling thread in an apartment. Each host thread that
/// asks is set up once.
fn init_thread() {
   COM_READY.with(|ready| {
      if ready.get() {
         return;
      }
      // SAFETY: a null reserved pointer is what `CoInitializeEx` takes.
      let result = unsafe { CoInitializeEx(std::ptr::null_mut(), COINIT_MULTITHREADED) };
      if result >= 0 || result == RPC_E_CHANGED_MODE {
         ready.set(true);
      }
   });
}

/// How long one WinRT async call may take before the read gives up. The host
/// runs this library on the thread that drives every wasm plugin, so a hung
/// player must not hold it.
const WAIT_MS: u64 = 150;

/// Waits for a WinRT async operation without an executor: WinRT finishes on
/// its own thread pool, so polling its status is enough. Gives up at the
/// deadline.
macro_rules! wait {
   ($call:expr) => {{
      let operation: IAsyncOperation<_> = $call.ok()?;
      let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
      loop {
         if operation.Status().ok()? != AsyncStatus::Started {
            break operation.GetResults().ok()?;
         }
         if Instant::now() >= deadline {
            return None;
         }
         std::thread::sleep(Duration::from_millis(1));
      }
   }};
}

fn now_ms() -> i64 {
   SystemTime::now()
      .duration_since(UNIX_EPOCH)
      .map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(i64::MAX))
}

/// The player's name for display, from the app user model id Windows reports:
/// `Spotify.exe`, `MSEdge`, `Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic`
/// and paths such as `C:\...\vlc.exe` all become a short name.
fn friendly_player(aumid: &str) -> String {
   const KNOWN: &[(&str, &str)] = &[
      ("spotify", "Spotify"),
      ("msedge", "Microsoft Edge"),
      ("microsoftedge", "Microsoft Edge"),
      ("chrome", "Google Chrome"),
      ("firefox", "Firefox"),
      ("opera", "Opera"),
      ("brave", "Brave"),
      ("vivaldi", "Vivaldi"),
      ("itunes", "iTunes"),
      ("applemusic", "Apple Music"),
      ("zunemusic", "Media Player"),
      ("music.ui", "Media Player"),
      ("wmplayer", "Windows Media Player"),
      ("vlc", "VLC"),
      ("foobar2000", "foobar2000"),
      ("musicbee", "MusicBee"),
      ("aimp", "AIMP"),
      ("tidal", "TIDAL"),
      ("deezer", "Deezer"),
      ("youtubemusic", "YouTube Music"),
   ];
   let trimmed = aumid.trim();
   if trimmed.is_empty() {
      return "Unknown player".to_owned();
   }
   let whole = trimmed.to_ascii_lowercase();
   if let Some((_, name)) = KNOWN.iter().find(|(key, _)| whole.contains(key)) {
      return (*name).to_owned();
   }
   let file = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed);
   let stem = if file.to_ascii_lowercase().ends_with(".exe") && file.len() > 4 {
      file.get(..file.len() - 4).unwrap_or(file)
   } else {
      file
   };
   let package = stem.split('!').next().unwrap_or(stem);
   let base = package.split('_').next().unwrap_or(package);
   if let Some((_, product)) = base.rsplit_once('.')
      && !product.is_empty()
      && !product.eq_ignore_ascii_case("app")
   {
      return product.to_owned();
   }
   package.to_owned()
}

fn status_of(session: &Session) -> PlaybackStatus {
   session
      .GetPlaybackInfo()
      .and_then(|info| info.PlaybackStatus())
      .unwrap_or(PlaybackStatus::Closed)
}

fn label(status: PlaybackStatus) -> &'static str {
   if status == PlaybackStatus::Playing {
      "Playing"
   } else if status == PlaybackStatus::Paused {
      "Paused"
   } else if status == PlaybackStatus::Stopped || status == PlaybackStatus::Closed {
      "Stopped"
   } else {
      "Unknown"
   }
}

/// The session Windows considers current, preferring one that is playing,
/// then a paused one. `None` when nothing is open.
fn pick(manager: &Manager) -> Option<Session> {
   let current = manager.GetCurrentSession().ok();
   if current
      .as_ref()
      .is_some_and(|session| status_of(session) == PlaybackStatus::Playing)
   {
      return current;
   }
   let mut first_playing: Option<Session> = None;
   let mut first_paused: Option<Session> = None;
   if let Ok(sessions) = manager.GetSessions() {
      for index in 0..sessions.Size().unwrap_or(0) {
         let Ok(session) = sessions.GetAt(index) else {
            continue;
         };
         let status = status_of(&session);
         if status == PlaybackStatus::Playing {
            first_playing = Some(session);
            break;
         }
         if status == PlaybackStatus::Paused && first_paused.is_none() {
            first_paused = Some(session);
         }
      }
   }
   if first_playing.is_some() {
      return first_playing;
   }
   match current {
      Some(session) if status_of(&session) == PlaybackStatus::Paused => Some(session),
      _ => first_paused,
   }
}

/// The duration and the position extrapolated to `now_ms`, both in
/// milliseconds. While playing, Windows reports where the timeline was last
/// updated, so the position is that point plus the time since, at the
/// playback rate.
fn position_at(
   status: PlaybackStatus,
   start: i64,
   end: i64,
   position: i64,
   updated: i64,
   rate: f64,
   now_ms: i64,
) -> (i64, i64) {
   let duration_ms = end.saturating_sub(start).max(0) / TICKS_PER_MS;
   let mut position_ms = position.saturating_sub(start).max(0) / TICKS_PER_MS;
   if status == PlaybackStatus::Playing && updated > 0 {
      let updated_ms = updated / TICKS_PER_MS - EPOCH_TICKS / TICKS_PER_MS;
      let elapsed_ms = now_ms.saturating_sub(updated_ms);
      if elapsed_ms > 0 {
         position_ms = position_ms.saturating_add((elapsed_ms as f64 * rate).round() as i64);
      }
   }
   if duration_ms > 0 {
      position_ms = position_ms.clamp(0, duration_ms);
   } else {
      position_ms = position_ms.max(0);
   }
   (duration_ms, position_ms)
}

fn timeline(session: &Session, status: PlaybackStatus, rate: f64) -> (i64, i64) {
   let Ok(timeline) = session.GetTimelineProperties() else {
      return (0, 0);
   };
   let start = timeline.StartTime().map_or(0, |time| time.Duration);
   let end = timeline.EndTime().map_or(0, |time| time.Duration);
   let position = timeline.Position().map_or(0, |time| time.Duration);
   let updated = timeline
      .LastUpdatedTime()
      .map_or(0, |time| time.UniversalTime);
   position_at(status, start, end, position, updated, rate, now_ms())
}

fn clean(value: String) -> String {
   value.trim().to_owned()
}

struct Reading {
   player:      String,
   title:       String,
   artist:      String,
   album:       String,
   duration_ms: i64,
   position_ms: i64,
   status:      &'static str,
}

fn read() -> Option<Reading> {
   init_thread();
   let manager: Manager = wait!(Manager::RequestAsync());
   let session = pick(&manager)?;
   // One playback query for both the status and the rate.
   let playback = session.GetPlaybackInfo().ok();
   let status = playback
      .as_ref()
      .and_then(|info| info.PlaybackStatus().ok())
      .unwrap_or(PlaybackStatus::Closed);
   let rate = playback
      .as_ref()
      .and_then(|info| info.PlaybackRate().ok())
      .and_then(|rate| rate.Value().ok())
      .filter(|rate| rate.is_finite() && (0.0..=16.0).contains(rate))
      .unwrap_or(1.0);
   let player = friendly_player(
      &session
         .SourceAppUserModelId()
         .map(|id| id.to_string())
         .unwrap_or_default(),
   );
   let properties = wait!(session.TryGetMediaPropertiesAsync());
   let title = clean(
      properties
         .Title()
         .map(|title| title.to_string())
         .unwrap_or_default(),
   );
   if title.is_empty() {
      return None;
   }
   let artist = clean(
      properties
         .Artist()
         .map(|artist| artist.to_string())
         .unwrap_or_default(),
   );
   let album = clean(
      properties
         .AlbumTitle()
         .map(|album| album.to_string())
         .unwrap_or_default(),
   );
   let (duration_ms, position_ms) = timeline(&session, status, rate);
   Some(Reading {
      player,
      title,
      artist,
      album,
      duration_ms,
      position_ms,
      status: label(status),
   })
}

fn push_string(out: &mut String, value: &str) {
   out.push('"');
   for ch in value.chars() {
      match ch {
         '"' => out.push_str("\\\""),
         '\\' => out.push_str("\\\\"),
         '\n' => out.push_str("\\n"),
         '\r' => out.push_str("\\r"),
         '\t' => out.push_str("\\t"),
         ch if (ch as u32) < 0x20 => {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            let code = ch as u32;
            out.push_str("\\u000");
            out.push(char::from(HEX[usize::from((code & 0xF) as u8)]));
         }
         ch => out.push(ch),
      }
   }
   out.push('"');
}

fn push_number(out: &mut String, value: i64) {
   if value < 0 {
      out.push('-');
   }
   let mut digits = [0u8; 20];
   let mut at = digits.len();
   let mut number = value.unsigned_abs();
   loop {
      at -= 1;
      digits[at] = b'0' + (number % 10) as u8;
      number /= 10;
      if number == 0 {
         break;
      }
   }
   for digit in &digits[at..] {
      out.push(char::from(*digit));
   }
}

impl Reading {
   fn to_json(&self) -> String {
      let mut out = String::with_capacity(256);
      out.push_str("{\"player\":");
      push_string(&mut out, &self.player);
      out.push_str(",\"title\":");
      push_string(&mut out, &self.title);
      out.push_str(",\"artist\":");
      push_string(&mut out, &self.artist);
      out.push_str(",\"album\":");
      push_string(&mut out, &self.album);
      out.push_str(",\"durationMs\":");
      push_number(&mut out, self.duration_ms);
      out.push_str(",\"positionMs\":");
      push_number(&mut out, self.position_ms);
      out.push_str(",\"status\":");
      push_string(&mut out, self.status);
      out.push('}');
      out
   }
}

/// Called by the host when the library loads. `api` is the host's table of
/// services, which this library does not need.
///
/// # Safety
///
/// Called by the host with a valid `Api` pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn raven_native_init(_api: *const c_void) -> i32 {
   0
}

/// Reads the current media session and replies with JSON: `{}` when nothing
/// is playing.
///
/// # Safety
///
/// `reply` and `slot` come from the host; the reply bytes are copied before
/// this returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn now_playing(
   _arg: *const u8,
   _len: usize,
   reply: Reply,
   slot: *mut c_void,
) {
   let json = read().map_or_else(|| "{}".to_owned(), |reading| reading.to_json());
   // SAFETY: the host passes a valid reply function and slot, and `json` outlives the call.
   unsafe { reply(slot, json.as_ptr(), json.len()) };
}

#[cfg(test)]
mod tests {
   use super::*;

   fn ticks(ms: i64) -> i64 {
      ms * TICKS_PER_MS
   }

   #[test]
   fn player_names_are_short() {
      assert_eq!(friendly_player("Spotify.exe"), "Spotify");
      assert_eq!(
         friendly_player("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"),
         "Spotify"
      );
      assert_eq!(
         friendly_player(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"),
         "Microsoft Edge"
      );
      assert_eq!(friendly_player("Chrome"), "Google Chrome");
      assert_eq!(
         friendly_player("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"),
         "Media Player"
      );
      assert_eq!(
         friendly_player(r"D:\Apps\foobar2000\foobar2000.exe"),
         "foobar2000"
      );
      assert_eq!(friendly_player("Some.MusicBox_k2q3!App"), "MusicBox");
      assert_eq!(friendly_player(""), "Unknown player");
   }

   #[test]
   fn playing_position_moves_with_the_clock() {
      let updated = EPOCH_TICKS + ticks(100_000);
      let now = 100_000 + 5_000;
      let (duration, position) = position_at(
         PlaybackStatus::Playing,
         ticks(1_000),
         ticks(201_000),
         ticks(31_000),
         updated,
         1.0,
         now,
      );
      assert_eq!(duration, 200_000);
      assert_eq!(position, 35_000);
   }

   #[test]
   fn paused_position_stays_put_and_clamps() {
      let updated = EPOCH_TICKS + ticks(100_000);
      let now = 100_000 + 5_000;
      let (_, paused) = position_at(
         PlaybackStatus::Paused,
         0,
         ticks(200_000),
         ticks(30_000),
         updated,
         1.0,
         now,
      );
      assert_eq!(paused, 30_000);
      let (_, clamped) = position_at(
         PlaybackStatus::Playing,
         0,
         ticks(200_000),
         ticks(199_000),
         updated,
         2.0,
         now,
      );
      assert_eq!(clamped, 200_000);
      let (none, _) = position_at(PlaybackStatus::Playing, 0, ticks(100), 0, 0, 1.0, now);
      assert_eq!(none, 100);
   }

   #[test]
   fn json_escapes_text() {
      let reading = Reading {
         player: "Spotify".to_owned(),
         title: "Say \"hi\"\\\n".to_owned(),
         artist: "A\tB".to_owned(),
         album: String::new(),
         duration_ms: 210_000,
         position_ms: 65_432,
         status: "Playing",
      };
      assert_eq!(
         reading.to_json(),
         "{\"player\":\"Spotify\",\"title\":\"Say \\\"hi\\\"\\\\\\n\",\"artist\":\"A\\tB\",\"album\":\"\",\"durationMs\":210000,\"positionMs\":65432,\"status\":\"Playing\"}"
      );
   }
}
