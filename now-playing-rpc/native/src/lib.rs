use std::{
   cell::Cell,
   ffi::c_void,
   io::{
      Read,
      Write,
   },
   net::{
      TcpListener,
      TcpStream,
   },
   ops::RangeInclusive,
   sync::{
      Mutex,
      OnceLock,
      PoisonError,
   },
   thread,
   time::{
      Duration,
      Instant,
      SystemTime,
      UNIX_EPOCH,
   },
};

use serde::Deserialize;
use windows::Media::Control::{
   GlobalSystemMediaTransportControlsSession as Session,
   GlobalSystemMediaTransportControlsSessionManager as Manager,
   GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
};
use windows_future::{
   AsyncStatus,
   IAsyncOperation,
};

type Reply = unsafe extern "C" fn(slot: *mut c_void, bytes: *const u8, len: usize);

const COINIT_MULTITHREADED: u32 = 0;
const RPC_E_CHANGED_MODE: i32 = 0x8001_0106_u32 as i32;
const EPOCH_TICKS: i64 = 116_444_736_000_000_000;
const TICKS_PER_MS: i64 = 10_000;
const WAIT_MS: u64 = 150;
const MAX_READS: usize = 8;
const REPORT_TTL: Duration = Duration::from_secs(6);
const MAX_REQUEST: usize = 16_384;
const NOW_PLAYING_PORTS: RangeInclusive<u16> = 47610..=47619;

const SITES: &[(&str, &str)] = &[
   ("youtube music", "YouTube Music"),
   ("youtube", "YouTube"),
   ("pandora", "Pandora"),
   ("soundcloud", "SoundCloud"),
   ("spotify web player", "Spotify"),
   ("spotify", "Spotify"),
   ("amazon music", "Amazon Music"),
   ("deezer", "Deezer"),
   ("tidal", "TIDAL"),
   ("apple music", "Apple Music"),
   ("iheartradio", "iHeartRadio"),
   ("audible", "Audible"),
   ("bandcamp", "Bandcamp"),
   ("qobuz", "Qobuz"),
];

const VERSION_WORDS: &[&str] = &[
   "remaster",
   "remastered",
   "live",
   "radio",
   "edit",
   "mix",
   "version",
   "demo",
   "acoustic",
   "instrumental",
   "extended",
   "original",
   "bonus",
   "deluxe",
   "mono",
   "stereo",
   "single",
   "album",
   "explicit",
   "clean",
   "sped",
   "slowed",
   "reverb",
   "nightcore",
   "from",
   "soundtrack",
   "karaoke",
   "cover",
   "session",
   "unplugged",
   "anniversary",
   "edition",
   "feat",
   "ft",
   "featuring",
   "prod",
   "part",
   "pt",
   "vol",
   "chapter",
   "episode",
   "remix",
];

const SECOND_VERSION_WORDS: &[&str] = &["version", "remaster", "remastered", "mix", "edit", "remix"];

#[link(name = "ole32")]
unsafe extern "system" {
   fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
}

thread_local! {
   static COM_READY: Cell<bool> = const { Cell::new(false) };
}

fn init_thread() {
   COM_READY.with(|ready| {
      if ready.get() {
         return;
      }
      let result = unsafe { CoInitializeEx(std::ptr::null_mut(), COINIT_MULTITHREADED) };
      if result >= 0 || result == RPC_E_CHANGED_MODE {
         ready.set(true);
      }
   });
}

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

fn friendly_player(aumid: &str) -> String {
   const KNOWN: &[(&str, &str)] = &[
      ("spotify", "Spotify"),
      ("youtube music", "YouTube Music"),
      ("youtubemusic", "YouTube Music"),
      ("youtube-music", "YouTube Music"),
      ("youtube", "YouTube"),
      ("pandora", "Pandora"),
      ("soundcloud", "SoundCloud"),
      ("amazon music", "Amazon Music"),
      ("amazonmusic", "Amazon Music"),
      ("qobuz", "Qobuz"),
      ("plexamp", "Plexamp"),
      ("msedge", "Microsoft Edge"),
      ("microsoftedge", "Microsoft Edge"),
      ("chrome", "Google Chrome"),
      ("chromium", "Chromium"),
      ("firefox", "Firefox"),
      ("waterfox", "Waterfox"),
      ("librewolf", "LibreWolf"),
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
      ("winamp", "Winamp"),
      ("iheartradio", "iHeartRadio"),
      ("tidal", "TIDAL"),
      ("deezer", "Deezer"),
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

fn is_browser_player(player: &str) -> bool {
   matches!(
      player,
      "Google Chrome"
         | "Microsoft Edge"
         | "Chromium"
         | "Firefox"
         | "Waterfox"
         | "LibreWolf"
         | "Opera"
         | "Brave"
         | "Vivaldi"
   )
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

fn candidates(manager: &Manager) -> Vec<(Session, bool, PlaybackStatus)> {
   let mut list: Vec<(Session, bool, PlaybackStatus)> = Vec::new();
   let mut seen: Vec<String> = Vec::new();
   let mut add = |session: Session, current: bool, seen: &mut Vec<String>| {
      let id = session
         .SourceAppUserModelId()
         .map(|id| id.to_string())
         .unwrap_or_default();
      if !id.is_empty() && seen.contains(&id) {
         return;
      }
      seen.push(id);
      let status = status_of(&session);
      list.push((session, current, status));
   };
   if let Ok(session) = manager.GetCurrentSession() {
      add(session, true, &mut seen);
   }
   if let Ok(sessions) = manager.GetSessions() {
      for index in 0..sessions.Size().unwrap_or(0) {
         if let Ok(session) = sessions.GetAt(index) {
            add(session, false, &mut seen);
         }
      }
   }
   list.sort_by_key(|(_, current, status)| (*status != PlaybackStatus::Playing, !*current));
   list
}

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

fn compact(value: &str) -> String {
   value
      .chars()
      .filter(|ch| ch.is_alphanumeric())
      .flat_map(char::to_lowercase)
      .collect()
}

fn strip_site_suffix(title: &str) -> (String, String) {
   let mut text = title.trim().to_owned();
   let mut source = String::new();
   for _ in 0..4 {
      let lower = text.to_ascii_lowercase();
      if let Some(at) = lower.rfind(" | listen online for free on soundcloud") {
         let head = text.get(..at).unwrap_or_default().trim();
         if !head.is_empty() {
            text = head.to_owned();
            if source.is_empty() {
               source = "SoundCloud".to_owned();
            }
            continue;
         }
      }
      let mut matched = false;
      for sep in [" - ", " | ", " – ", " — ", " · ", " • "] {
         let Some(at) = lower.rfind(sep) else {
            continue;
         };
         let tail = lower.get(at + sep.len()..).unwrap_or_default().trim();
         let Some((_, name)) = SITES.iter().find(|(key, _)| *key == tail) else {
            continue;
         };
         let head = text.get(..at).unwrap_or_default().trim();
         if head.is_empty() {
            continue;
         }
         text = head.to_owned();
         if source.is_empty() {
            source = (*name).to_owned();
         }
         matched = true;
         break;
      }
      if !matched {
         break;
      }
   }
   (text, source)
}

fn clean_artist(value: &str) -> String {
   let mut text = value.trim().to_owned();
   loop {
      let lower = text.to_ascii_lowercase();
      let stripped = if let Some(head) = lower.strip_suffix(" - topic") {
         Some((head.len(), true))
      } else if lower.ends_with("vevo") && text.len() > 5 {
         Some((text.len() - 4, false))
      } else if let Some(head) = lower.strip_suffix(" official channel") {
         Some((head.len(), true))
      } else if let Some(head) = lower.strip_suffix(" official") {
         Some((head.len(), true))
      } else {
         None
      };
      let Some((end, trim)) = stripped else {
         break;
      };
      let kept = text.get(..end).unwrap_or_default();
      let kept = if trim { kept.trim_end() } else { kept.trim() };
      if kept.is_empty() {
         break;
      }
      text = kept.to_owned();
   }
   text
}

fn split_credit(title: &str) -> Option<(String, String)> {
   let mut found: Option<(usize, usize)> = None;
   for sep in [" - ", " – ", " — "] {
      if let Some(at) = title.find(sep)
         && found.is_none_or(|(best, _)| at < best)
      {
         found = Some((at, sep.len()));
      }
   }
   let (at, len) = found?;
   let left = title.get(..at).unwrap_or_default().trim();
   let right = title.get(at + len..).unwrap_or_default().trim();
   if left.is_empty() || right.is_empty() || left.chars().count() > 60 {
      return None;
   }
   let lower = right.to_ascii_lowercase();
   let mut tokens = lower
      .split(|ch: char| !ch.is_alphanumeric())
      .filter(|token| !token.is_empty());
   let first = tokens.next().unwrap_or_default();
   let near: Vec<&str> = tokens.take(3).collect();
   if VERSION_WORDS.contains(&first)
      || near
         .iter()
         .any(|token| SECOND_VERSION_WORDS.contains(token))
      || first.chars().all(|ch| ch.is_ascii_digit())
   {
      return None;
   }
   Some((left.to_owned(), right.to_owned()))
}

fn known_format(title: &str) -> Option<(String, String)> {
   let lower = title.to_ascii_lowercase();
   if let Some(at) = lower.find(" - song and lyrics by ") {
      let head = title.get(..at).unwrap_or_default().trim();
      let tail = title
         .get(at + " - song and lyrics by ".len()..)
         .unwrap_or_default()
         .trim();
      if !head.is_empty() && !tail.is_empty() {
         return Some((head.to_owned(), tail.to_owned()));
      }
   }
   if lower.starts_with("stream ") {
      let rest = title.get("stream ".len()..).unwrap_or_default();
      let lower_rest = lower.get("stream ".len()..).unwrap_or_default();
      if let Some(at) = lower_rest.rfind(" by ") {
         let head = rest.get(..at).unwrap_or_default().trim();
         let tail = rest.get(at + 4..).unwrap_or_default().trim();
         if !head.is_empty() && !tail.is_empty() {
            return Some((head.to_owned(), tail.to_owned()));
         }
      }
   }
   None
}

fn strip_artist_prefix(title: &str, artist: &str) -> Option<(String, Option<String>)> {
   let key = compact(artist);
   if key.len() < 2 {
      return None;
   }
   for sep in [" - ", " – ", " — ", " | ", ": "] {
      let Some(at) = title.find(sep) else {
         continue;
      };
      let prefix = title.get(..at).unwrap_or_default().trim();
      if compact(prefix) != key {
         continue;
      }
      let rest = title.get(at + sep.len()..).unwrap_or_default().trim();
      if !rest.is_empty() {
         return Some((rest.to_owned(), Some(prefix.to_owned())));
      }
   }
   None
}

fn has_ad_duration_marker(title: &str) -> bool {
   title.as_bytes().windows(6).any(|window| {
      window[0] == b' '
         && window[1] == b':'
         && window[2].is_ascii_digit()
         && window[3].is_ascii_digit()
         && window[4] == b' '
         && window[5] == b'|'
   })
}

fn looks_like_ad(title: &str, artist: &str) -> bool {
   let title = title.trim().to_ascii_lowercase();
   let artist = artist.trim().to_ascii_lowercase();
   matches!(title.as_str(), "video ad" | "advertisement" | "ads")
      || artist.starts_with("youtube ads")
      || has_ad_duration_marker(&title)
}

fn is_placeholder(title: &str, player: &str) -> bool {
   let lower = title.trim().to_ascii_lowercase();
   if lower.is_empty() {
      return true;
   }
   if lower == player.trim().to_ascii_lowercase() {
      return true;
   }
   SITES.iter().any(|(_, name)| lower == name.to_ascii_lowercase())
      || is_browser_player(player)
         && ["browser", "new tab", "untitled"].contains(&lower.as_str())
}

fn normalize(title: &str, artist: &str, subtitle: &str, player: &str) -> (String, String, String) {
   let (stripped, mut source) = strip_site_suffix(title);
   let mut title = if stripped.is_empty() {
      title.trim().to_owned()
   } else {
      stripped
   };
   let mut artist = if !artist.trim().is_empty() {
      clean_artist(artist)
   } else {
      clean_artist(subtitle)
   };
   if artist.is_empty()
      && let Some((found_title, found_artist)) = known_format(&title)
   {
      title = found_title;
      artist = clean_artist(&found_artist);
   }
   if artist.is_empty()
      && let Some((found_artist, found_title)) = split_credit(&title)
   {
      artist = clean_artist(&found_artist);
      title = found_title;
   }
   if !artist.is_empty()
      && let Some((rest, canonical)) = strip_artist_prefix(&title, &artist)
   {
      title = rest;
      if let Some(name) = canonical {
         artist = name;
      }
   }
   if (artist.is_empty() || is_browser_player(player))
      && let Some((found_artist, found_title)) = split_credit(&title)
   {
      let found_artist = clean_artist(&found_artist);
      if artist.is_empty() || compact(&found_artist) != compact(&artist) {
         artist = found_artist;
         title = found_title;
      }
   }
   if source.is_empty() {
      source = player.to_owned();
   }
   if artist.is_empty() && is_placeholder(&title, player) {
      return (String::new(), String::new(), source);
   }
   (title, artist, source)
}

#[derive(Clone)]
struct Reading {
   player:      String,
   source:      String,
   title:       String,
   artist:      String,
   album:       String,
   duration_ms: i64,
   position_ms: i64,
   status:      String,
}

fn reading_of(session: &Session, status: PlaybackStatus) -> Option<Reading> {
   let playback = session.GetPlaybackInfo().ok();
   let rate = playback
      .as_ref()
      .and_then(|info| info.PlaybackRate().ok())
      .and_then(|rate| rate.Value().ok())
      .filter(|rate| rate.is_finite() && (0.0..=16.0).contains(rate))
      .unwrap_or(1.0);
   let properties = wait!(session.TryGetMediaPropertiesAsync());
   let raw_title = clean(
      properties
         .Title()
         .map(|title| title.to_string())
         .unwrap_or_default(),
   );
   if raw_title.is_empty() {
      return None;
   }
   let raw_artist = clean(
      properties
         .Artist()
         .map(|artist| artist.to_string())
         .unwrap_or_default(),
   );
   let raw_subtitle = clean(
      properties
         .Subtitle()
         .map(|subtitle| subtitle.to_string())
         .unwrap_or_default(),
   );
   let album = clean(
      properties
         .AlbumTitle()
         .map(|album| album.to_string())
         .unwrap_or_default(),
   );
   let player = friendly_player(
      &session
         .SourceAppUserModelId()
         .map(|id| id.to_string())
         .unwrap_or_default(),
   );
   let (title, artist, source) = normalize(&raw_title, &raw_artist, &raw_subtitle, &player);
   if title.is_empty() {
      return None;
   }
   if is_browser_player(&player) && looks_like_ad(&title, &artist) {
      return None;
   }
   let (duration_ms, position_ms) = timeline(session, status, rate);
   Some(Reading {
      player,
      source,
      title,
      artist,
      album,
      duration_ms,
      position_ms,
      status: label(status).to_owned(),
   })
}

fn read_smtc() -> Option<Reading> {
   let manager: Manager = wait!(Manager::RequestAsync());
   let mut tries = 0;
   for (session, _current, status) in candidates(&manager) {
      if !matches!(status, PlaybackStatus::Playing | PlaybackStatus::Paused) {
         continue;
      }
      if tries >= MAX_READS {
         break;
      }
      tries += 1;
      if let Some(reading) = reading_of(&session, status) {
         return Some(reading);
      }
   }
   None
}

#[derive(Deserialize)]
struct ReportBody {
   #[serde(default)]
   title:  String,
   #[serde(default)]
   artist: String,
   #[serde(default)]
   album:  String,
   #[serde(default)]
   state:  String,
   #[serde(default)]
   source: String,
   #[serde(default)]
   player: String,
}

enum Report {
   Playback(Reading),
   Ad,
   Clear,
}

enum StoredReport {
   Playback(Reading),
   Ad,
}

struct StoredEntry {
   received: Instant,
   report:   StoredReport,
}

static REPORT: Mutex<Option<StoredEntry>> = Mutex::new(None);

fn report_reading(body: &[u8]) -> Option<Report> {
   let body: ReportBody = serde_json::from_slice(body).ok()?;
   let state = body.state.trim().to_ascii_lowercase();
   if state == "idle" {
      return Some(Report::Clear);
   }
   if state == "ad" {
      return Some(Report::Ad);
   }
   let title = body.title.trim().to_owned();
   if title.is_empty() {
      return None;
   }
   let status = if state == "playing" {
      "Playing"
   } else if state == "paused" {
      "Paused"
   } else {
      return None;
   };
   let player = match body.player.trim() {
      "" => "Browser".to_owned(),
      name => name.to_owned(),
   };
   let artist = body.artist.trim().to_owned();
   if is_browser_player(&player) && looks_like_ad(&title, &artist) {
      return Some(Report::Ad);
   }
   let source = match body.source.trim() {
      "" => player.clone(),
      name => name.to_owned(),
   };
   Some(Report::Playback(Reading {
      player,
      source,
      title,
      artist,
      album: body.album.trim().to_owned(),
      duration_ms: 0,
      position_ms: 0,
      status: status.to_owned(),
   }))
}

fn respond(stream: &mut TcpStream, status: &str) {
   let reply = format!(
      "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
   );
   let _ = stream.write_all(reply.as_bytes());
   let _ = stream.flush();
}

fn origin_allowed(origin: Option<&str>) -> bool {
   origin.is_none_or(|origin| {
      ["chrome-extension://", "moz-extension://", "safari-web-extension://"]
         .iter()
         .any(|prefix| origin.starts_with(prefix))
   })
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
   haystack
      .windows(needle.len())
      .position(|window| window == needle)
}

fn handle(mut stream: TcpStream) {
   let _ = stream.set_read_timeout(Some(Duration::from_millis(600)));
   let _ = stream.set_write_timeout(Some(Duration::from_millis(600)));
   let mut data: Vec<u8> = Vec::new();
   let mut buffer = [0u8; 2048];
   let mut head_end = None;
   let mut body_len = 0usize;
   loop {
      if let Some(end) = find_bytes(&data, b"\r\n\r\n") {
         let head = String::from_utf8_lossy(&data[..end]).to_ascii_lowercase();
         body_len = head
            .lines()
            .find_map(|line| line.strip_prefix("content-length:"))
            .and_then(|value| value.trim().parse::<usize>().ok())
            .unwrap_or(0);
         head_end = Some(end + 4);
         if data.len() >= end + 4 + body_len {
            break;
         }
      }
      if data.len() > MAX_REQUEST || body_len > MAX_REQUEST {
         respond(&mut stream, "413 Payload Too Large");
         return;
      }
      match stream.read(&mut buffer) {
         Ok(0) => break,
         Ok(read) => data.extend_from_slice(&buffer[..read]),
         Err(_) => break,
      }
   }
   let Some(start) = head_end else {
      respond(&mut stream, "400 Bad Request");
      return;
   };
   let head = String::from_utf8_lossy(&data[..start]).to_ascii_lowercase();
   let request = head.lines().next().unwrap_or_default();
   if request.starts_with("options ") {
      respond(&mut stream, "403 Forbidden");
      return;
   }
   if !request.starts_with("post /now-playing") {
      respond(&mut stream, "404 Not Found");
      return;
   }
   let origin = head.lines().skip(1).find_map(|line| {
      line.split_once(':')
         .and_then(|(name, value)| (name.trim() == "origin").then(|| value.trim().to_owned()))
   });
   if !origin_allowed(origin.as_deref()) {
      respond(&mut stream, "403 Forbidden");
      return;
   }
   let allowed = head.lines().skip(1).any(|line| {
      line.split_once(':').is_some_and(|(name, value)| {
         name.trim() == "x-raven-now-playing" && value.trim() == "1"
      })
   });
   if !allowed {
      respond(&mut stream, "403 Forbidden");
      return;
   }
   let Some(body) = data.get(start..start + body_len) else {
      respond(&mut stream, "400 Bad Request");
      return;
   };
   let Some(report) = report_reading(body) else {
      respond(&mut stream, "400 Bad Request");
      return;
   };
   let report = match report {
      Report::Playback(reading) => Some(StoredReport::Playback(reading)),
      Report::Ad => Some(StoredReport::Ad),
      Report::Clear => None,
   };
   *REPORT.lock().unwrap_or_else(PoisonError::into_inner) = report.map(|report| StoredEntry {
      received: Instant::now(),
      report,
   });
   respond(&mut stream, "204 No Content");
}

fn ensure_listener() {
   static STARTED: OnceLock<()> = OnceLock::new();
   STARTED.get_or_init(|| {
      thread::spawn(|| {
         let mut listener: Option<TcpListener> = None;
         for port in NOW_PLAYING_PORTS {
            if let Ok(bound) = TcpListener::bind(("127.0.0.1", port)) {
               listener = Some(bound);
               break;
            }
         }
         let Some(listener) = listener else {
            return;
         };
         for stream in listener.incoming().flatten() {
            handle(stream);
         }
      });
   });
}

enum FreshReport {
   Playback(Reading),
   Ad,
}

fn fresh_report() -> Option<FreshReport> {
   let guard = REPORT.lock().unwrap_or_else(PoisonError::into_inner);
   let stored = guard.as_ref()?;
   if stored.received.elapsed() > REPORT_TTL {
      return None;
   }
   Some(match &stored.report {
      StoredReport::Playback(reading) => FreshReport::Playback(reading.clone()),
      StoredReport::Ad => FreshReport::Ad,
   })
}

fn choose(smtc: Option<Reading>, report: Option<Reading>) -> Option<Reading> {
   let smtc_playing = smtc
      .as_ref()
      .is_some_and(|reading| reading.status == "Playing");
   let smtc_browser = smtc
      .as_ref()
      .is_some_and(|reading| is_browser_player(&reading.player));
   let report_playing = report
      .as_ref()
      .is_some_and(|reading| reading.status == "Playing");
   if smtc_playing && !smtc_browser {
      return smtc;
   }
   if report_playing {
      return report.or(smtc);
   }
   if smtc_playing {
      return smtc;
   }
   if smtc_browser {
      return report.or(smtc);
   }
   smtc.or(report)
}

fn resolve(smtc: Option<Reading>, report: Option<FreshReport>) -> Option<Reading> {
   match report {
      Some(FreshReport::Ad) => smtc.filter(|reading| {
         reading.status == "Playing" && !is_browser_player(&reading.player)
      }),
      Some(FreshReport::Playback(reading)) => choose(smtc, Some(reading)),
      None => choose(smtc, None),
   }
}

fn read() -> Option<Reading> {
   ensure_listener();
   init_thread();
   let smtc = read_smtc();
   let report = fresh_report();
   resolve(smtc, report)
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
      out.push_str(",\"source\":");
      push_string(&mut out, &self.source);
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
      push_string(&mut out, &self.status);
      out.push('}');
      out
   }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn raven_native_init(_api: *const c_void) -> i32 {
   0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn now_playing(
   _arg: *const u8,
   _len: usize,
   reply: Reply,
   slot: *mut c_void,
) {
   let json = read().map_or_else(|| "{}".to_owned(), |reading| reading.to_json());
   unsafe { reply(slot, json.as_ptr(), json.len()) }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn ticks(ms: i64) -> i64 {
      ms * TICKS_PER_MS
   }

   fn sample(player: &str, status: &str) -> Reading {
      Reading {
         player: player.to_owned(),
         source: player.to_owned(),
         title: "Song".to_owned(),
         artist: "Artist".to_owned(),
         album: String::new(),
         duration_ms: 0,
         position_ms: 0,
         status: status.to_owned(),
      }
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
      assert_eq!(friendly_player("Pandora.exe"), "Pandora");
      assert_eq!(
         friendly_player(r"C:\Users\me\AppData\Local\Programs\YouTube Music\YouTube Music.exe"),
         "YouTube Music"
      );
      assert_eq!(
         friendly_player("AmazonMusic.exe"),
         "Amazon Music"
      );
      assert_eq!(friendly_player("Some.MusicBox_k2q3!App"), "MusicBox");
      assert_eq!(friendly_player(""), "Unknown player");
   }

   #[test]
   fn site_suffixes_become_a_source() {
      assert_eq!(
         strip_site_suffix("Blinding Lights - YouTube"),
         ("Blinding Lights".to_owned(), "YouTube".to_owned())
      );
      assert_eq!(
         strip_site_suffix("Blinding Lights - YouTube Music"),
         ("Blinding Lights".to_owned(), "YouTube Music".to_owned())
      );
      assert_eq!(
         strip_site_suffix("Blinding Lights | Pandora"),
         ("Blinding Lights".to_owned(), "Pandora".to_owned())
      );
      assert_eq!(
         strip_site_suffix("Blinding Lights - SoundCloud"),
         ("Blinding Lights".to_owned(), "SoundCloud".to_owned())
      );
      assert_eq!(
         strip_site_suffix("Blinding Lights | Spotify"),
         ("Blinding Lights".to_owned(), "Spotify".to_owned())
      );
      assert_eq!(
         strip_site_suffix("Blinding Lights - Amazon Music"),
         ("Blinding Lights".to_owned(), "Amazon Music".to_owned())
      );
      assert_eq!(
         strip_site_suffix("Blinding Lights"),
         ("Blinding Lights".to_owned(), String::new())
      );
   }

   #[test]
   fn channel_names_are_cleaned() {
      assert_eq!(clean_artist("The Weeknd - Topic"), "The Weeknd");
      assert_eq!(clean_artist("KatyPerryVEVO"), "KatyPerry");
      assert_eq!(clean_artist("Coldplay Official"), "Coldplay");
      assert_eq!(clean_artist("Roxy Music"), "Roxy Music");
      assert_eq!(clean_artist("VEVO"), "VEVO");
   }

   #[test]
   fn credits_are_split_only_when_they_look_like_artists() {
      assert_eq!(
         split_credit("The Weeknd - Blinding Lights"),
         Some(("The Weeknd".to_owned(), "Blinding Lights".to_owned()))
      );
      assert_eq!(
         split_credit("AC/DC – Thunderstruck"),
         Some(("AC/DC".to_owned(), "Thunderstruck".to_owned()))
      );
      assert_eq!(split_credit("Blinding Lights - Remastered 2011"), None);
      assert_eq!(split_credit("Blinding Lights - Radio Edit"), None);
      assert_eq!(split_credit("Blinding Lights"), None);
   }

   #[test]
   fn youtube_titles_lose_the_artist_prefix() {
      let title = "Rick Astley - Never Gonna Give You Up (Official Video)";
      assert_eq!(
         strip_artist_prefix(title, "Rick Astley"),
         Some((
            "Never Gonna Give You Up (Official Video)".to_owned(),
            Some("Rick Astley".to_owned())
         ))
      );
      assert_eq!(
         strip_artist_prefix("Katy Perry - Firework", "KatyPerry"),
         Some(("Firework".to_owned(), Some("Katy Perry".to_owned())))
      );
      assert_eq!(strip_artist_prefix(title, "Someone Else"), None);
   }

   #[test]
   fn browser_sessions_are_normalized() {
      let (title, artist, source) = normalize(
         "Katy Perry - Firework (Official Video) - YouTube",
         "KatyPerryVEVO",
         "",
         "Google Chrome",
      );
      assert_eq!(title, "Firework (Official Video)");
      assert_eq!(artist, "Katy Perry");
      assert_eq!(source, "YouTube");

      let (title, artist, source) = normalize(
         "Rick Astley - Never Gonna Give You Up (Official Video)",
         "",
         "Rick Astley",
         "Google Chrome",
      );
      assert_eq!(title, "Never Gonna Give You Up (Official Video)");
      assert_eq!(artist, "Rick Astley");
      assert_eq!(source, "Google Chrome");

      let (title, artist, source) = normalize(
         "Blinding Lights - YouTube Music",
         "",
         "",
         "Google Chrome",
      );
      assert_eq!(title, "Blinding Lights");
      assert_eq!(artist, "");
      assert_eq!(source, "YouTube Music");

      let (title, artist, source) = normalize(
         "The Weeknd - Blinding Lights - YouTube",
         "",
         "",
         "Microsoft Edge",
      );
      assert_eq!(title, "Blinding Lights");
      assert_eq!(artist, "The Weeknd");
      assert_eq!(source, "YouTube");
   }

   #[test]
   fn third_party_channels_use_the_title_artist() {
      let (title, artist, source) = normalize(
         "Adele - Hello (Official Music Video)",
         "BBC Music",
         "",
         "Google Chrome",
      );
      assert_eq!(title, "Hello (Official Music Video)");
      assert_eq!(artist, "Adele");
      assert_eq!(source, "Google Chrome");

      let (title, artist, _) = normalize(
         "Queen - Bohemian Rhapsody (Official Video Remastered)",
         "7clouds",
         "",
         "Firefox",
      );
      assert_eq!(title, "Bohemian Rhapsody (Official Video Remastered)");
      assert_eq!(artist, "Queen");

      let (title, artist, _) = normalize("Song - Something", "Band", "", "Spotify");
      assert_eq!(title, "Song - Something");
      assert_eq!(artist, "Band");

      let (title, artist, _) = normalize(
         "Bohemian Rhapsody - 2011 Remaster",
         "",
         "",
         "Google Chrome",
      );
      assert_eq!(title, "Bohemian Rhapsody - 2011 Remaster");
      assert_eq!(artist, "");

      let (title, artist, _) = normalize(
         "Love Story - Taylor's Version",
         "",
         "",
         "Google Chrome",
      );
      assert_eq!(title, "Love Story - Taylor's Version");
      assert_eq!(artist, "");
   }

   #[test]
   fn empty_site_titles_are_dropped() {
      let (title, _, _) = normalize("YouTube", "", "", "Google Chrome");
      assert!(title.is_empty());
      let (title, _, _) = normalize("Pandora", "", "", "Google Chrome");
      assert!(title.is_empty());
      let (title, _, _) = normalize("Music", "Madonna", "", "Spotify");
      assert_eq!(title, "Music");
      let (title, _, _) = normalize("Google Chrome", "", "", "Google Chrome");
      assert!(title.is_empty());
   }

   #[test]
   fn known_tab_formats_are_parsed() {
      let (title, artist, source) = normalize(
         "Blinding Lights - song and lyrics by The Weeknd | Spotify",
         "",
         "",
         "Google Chrome",
      );
      assert_eq!(title, "Blinding Lights");
      assert_eq!(artist, "The Weeknd");
      assert_eq!(source, "Spotify");

      let (title, artist, source) = normalize(
         "Stream Blinding Lights by The Weeknd | Listen online for free on SoundCloud",
         "",
         "",
         "Firefox",
      );
      assert_eq!(title, "Blinding Lights");
      assert_eq!(artist, "The Weeknd");
      assert_eq!(source, "SoundCloud");
   }

   #[test]
   fn reports_from_the_extension_are_parsed() {
      let Some(Report::Playback(reading)) = report_reading(
         br#"{"title":"Blinding Lights","artist":"The Weeknd","album":"After Hours","state":"Playing","source":"Pandora","player":"Google Chrome"}"#,
      ) else {
         panic!("report parses");
      };
      assert_eq!(reading.title, "Blinding Lights");
      assert_eq!(reading.artist, "The Weeknd");
      assert_eq!(reading.album, "After Hours");
      assert_eq!(reading.source, "Pandora");
      assert_eq!(reading.player, "Google Chrome");
      assert_eq!(reading.status, "Playing");
      assert!(matches!(report_reading(br#"{"state":"Ad"}"#), Some(Report::Ad)));
      assert!(matches!(report_reading(br#"{"title":"Song","state":"Ad"}"#), Some(Report::Ad)));
      assert!(matches!(report_reading(br#"{"state":"Idle"}"#), Some(Report::Clear)));
      assert!(matches!(
         report_reading(br#"{"title":"Advertisement","artist":"Sponsor","state":"Playing","source":"Raven Web","player":"Google Chrome"}"#),
         Some(Report::Ad)
      ));
      assert!(matches!(
         report_reading(br#"{"title":"Video Ad","artist":"Acme","state":"Playing","source":"Raven Web","player":"Microsoft Edge"}"#),
         Some(Report::Ad)
      ));
      assert!(report_reading(br#"{"title":"","state":"Playing"}"#).is_none());
      assert!(report_reading(br#"{"title":"Song","state":"Stopped"}"#).is_none());
      assert!(report_reading(b"not json").is_none());
   }

   #[test]
   fn browser_ad_titles_are_recognized() {
      assert!(looks_like_ad("Video Ad", "YouTube Ads 310"));
      assert!(looks_like_ad("US LAM 04774 Video", "YouTube Ads"));
      assert!(looks_like_ad(
         "Coin Flip - Guaranteed Approval :15 | Capital One",
         "Capital One Bank"
      ));
      assert!(looks_like_ad("Advertisement", "Some Sponsor"));
      assert!(!looks_like_ad("Video Games", "Lana Del Rey"));
      assert!(!looks_like_ad("Ad", "Some Artist"));
   }

   #[test]
   fn ad_reports_hide_browser_media_but_keep_desktop_players() {
      let browser = sample("Google Chrome", "Playing");
      let app = sample("Spotify", "Playing");
      assert!(resolve(Some(browser.clone()), Some(FreshReport::Ad)).is_none());
      assert!(resolve(None, Some(FreshReport::Ad)).is_none());
      assert_eq!(
         resolve(Some(app.clone()), Some(FreshReport::Ad))
            .map(|reading| reading.player)
            .as_deref(),
         Some("Spotify")
      );
      let mut paused = browser.clone();
      paused.status = "Paused".to_owned();
      assert!(resolve(Some(paused), Some(FreshReport::Ad)).is_none());
      let Some(Report::Playback(reading)) = report_reading(
         br#"{"title":"Blinding Lights","artist":"The Weeknd","album":"After Hours","state":"Playing","source":"Pandora","player":"Google Chrome"}"#,
      ) else {
         panic!("report parses");
      };
      let mut tab = browser;
      tab.source = "YouTube Music".to_owned();
      assert_eq!(
         resolve(Some(tab.clone()), Some(FreshReport::Playback(reading)))
            .map(|reading| reading.source)
            .as_deref(),
         Some("Pandora")
      );
      assert_eq!(
         resolve(Some(tab), None).map(|reading| reading.source).as_deref(),
         Some("YouTube Music")
      );
   }

   #[test]
   fn only_extensions_may_post_reports() {
      assert!(origin_allowed(None));
      assert!(origin_allowed(Some("chrome-extension://abcdef")));
      assert!(origin_allowed(Some("moz-extension://abcdef")));
      assert!(!origin_allowed(Some("https://evil.example")));
      assert!(!origin_allowed(Some("null")));
   }

   #[test]
   fn the_freshest_playing_source_wins() {
      let app = sample("Spotify", "Playing");
      let browser = sample("Google Chrome", "Playing");
      let tab = sample("Google Chrome", "Playing");
      let mut tab_playing = tab.clone();
      tab_playing.source = "Pandora".to_owned();
      let mut tab_paused = tab_playing.clone();
      tab_paused.status = "Paused".to_owned();

      assert_eq!(
         choose(Some(app.clone()), Some(tab_playing.clone()))
            .map(|reading| reading.player)
            .as_deref(),
         Some("Spotify")
      );
      assert_eq!(
         choose(Some(browser.clone()), Some(tab_playing.clone()))
            .map(|reading| reading.source)
            .as_deref(),
         Some("Pandora")
      );
      assert_eq!(
         choose(Some(browser.clone()), Some(tab_paused.clone()))
            .map(|reading| reading.source)
            .as_deref(),
         Some("Google Chrome")
      );
      let mut app_paused = app.clone();
      app_paused.status = "Paused".to_owned();
      assert_eq!(
         choose(Some(app_paused.clone()), Some(tab_playing.clone()))
            .map(|reading| reading.source)
            .as_deref(),
         Some("Pandora")
      );
      assert_eq!(
         choose(Some(app_paused.clone()), Some(tab_paused.clone()))
            .map(|reading| reading.source)
            .as_deref(),
         Some("Spotify")
      );
      assert_eq!(
         choose(None, Some(tab_playing.clone()))
            .map(|reading| reading.source)
            .as_deref(),
         Some("Pandora")
      );
      assert_eq!(choose(None, None).map(|reading| reading.title), None);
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
         source: "Spotify".to_owned(),
         title: "Say \"hi\"\\\n".to_owned(),
         artist: "A\tB".to_owned(),
         album: String::new(),
         duration_ms: 210_000,
         position_ms: 65_432,
         status: "Playing".to_owned(),
      };
      assert_eq!(
         reading.to_json(),
         "{\"player\":\"Spotify\",\"source\":\"Spotify\",\"title\":\"Say \\\"hi\\\"\\\\\\n\",\"artist\":\"A\\tB\",\"album\":\"\",\"durationMs\":210000,\"positionMs\":65432,\"status\":\"Playing\"}"
      );
   }
}
