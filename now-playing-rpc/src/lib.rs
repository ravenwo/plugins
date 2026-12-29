use std::{
   cell::RefCell,
   collections::HashMap,
   fmt::Write as _,
};

use raven::plugin::{
   host::{
      defer,
      now,
      sleep,
   },
   http::{
      Method,
      Request,
      fetch,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   native::{
      call,
      load,
   },
   presence::{
      Activity,
      ActivityKind,
      PresenceError,
      clear_activity,
      show_activity,
   },
};

const NATIVE_URL: &str = "https://github.com/ravenwo/plugins/releases/download/now-playing-rpc-native-4/raven_now_playing-x86_64-pc-windows-msvc.dll";
const NATIVE_SHA256: &str = "98e4bcba6f244a939c4c14dd9e76c3e26c1d6aa4fd0360854412407e34bb0a26";
const MAX_TEXT: usize = 128;
const CACHE_LIMIT: usize = 60;
const TRACK_WAIT_MS: u64 = 1000;
const DEFAULT_POLL_MS: f64 = 500.0;
const RETRY_MS: u64 = 5000;
const NOTHING: &str = "nothing";
const START: u32 = 1;
const LYRICS: u32 = 2;
const COVER: u32 = 3;

#[derive(raven_sdk::Settings)]
struct Options {
   #[setting(
      key = "application",
      title = "Application ID",
      description = "From discord.com/developers/applications. Its name becomes the activity name",
      default = "1587241270999523520"
   )]
   application:      String,
   #[setting(
      key = "showLyric",
      title = "Show the lyric line",
      description = "Puts the current lyric line on the second line instead of the artist",
      default = true
   )]
   show_lyric:       bool,
   #[setting(key = "showWhenPaused", title = "Show while paused", default = true)]
   show_when_paused: bool,
   #[setting(
      key = "pollMs",
      title = "Check every (ms)",
      description = "How often the plugin asks Windows what is playing",
      default = 500.0
   )]
   poll_ms:          f64,
   #[setting(
      key = "minUpdateMs",
      title = "Smallest gap between updates (ms)",
      description = "Raise it if Discord drops lyric updates on fast songs",
      default = 200.0
   )]
   min_update_ms:    f64,
}

#[derive(Default, raven_sdk::FromJson)]
struct Media {
   #[json(default)]
   player:        String,
   #[json(default)]
   title:         String,
   #[json(default)]
   artist:        String,
   #[json(default)]
   album:         String,
   #[json(default)]
   source:        String,
   #[json(rename = "durationMs", default)]
   duration_ms:   f64,
   #[json(rename = "positionMs", default)]
   position_ms:   f64,
   #[json(default)]
   status:        String,
}

#[derive(Clone, Default)]
struct Lyrics {
   synced: Option<String>,
   plain:  Option<String>,
}

#[derive(Default)]
struct Lookup {
   lyrics_done: bool,
   lyrics:      Option<Lyrics>,
   cover_done:  bool,
   cover:       Option<String>,
}

struct Pending {
   key:         String,
   title:       String,
   artist:      String,
   album:       String,
   duration_ms: f64,
}

struct State {
   library:        Option<u32>,
   library_retry:  u64,
   sequence:       u64,
   pending:        HashMap<u64, Pending>,
   cache:          Vec<(String, Lookup)>,
   last_signature: String,
   last_track_key: String,
   last_sent_at:   u64,
   pending_key:    String,
   pending_at:     u64,
   warned:         String,
}

impl State {
   fn new() -> Self {
      Self {
         library:        None,
         library_retry:  0,
         sequence:       0,
         pending:        HashMap::new(),
         cache:          Vec::new(),
         last_signature: NOTHING.to_owned(),
         last_track_key: String::new(),
         last_sent_at:   0,
         pending_key:    String::new(),
         pending_at:     0,
         warned:         String::new(),
      }
   }
}

thread_local! {
   static STATE: RefCell<State> = RefCell::new(State::new());
}

fn problem(err: PresenceError) -> &'static str {
   match err {
      PresenceError::BadApplication => "Discord didn't accept that application ID",
      PresenceError::Refused => "Discord turned this activity down",
      PresenceError::NoRichPresence => "Discord's rich presence isn't running right now",
      PresenceError::NotOnThisPlatform => "Custom activities only work on desktop",
      PresenceError::Failed => "Couldn't show the activity",
   }
}

fn application(options: &Options) -> Option<u64> {
   options
      .application
      .trim()
      .parse::<u64>()
      .ok()
      .filter(|&id| id != 0)
}

fn ms(value: f64, fallback: f64) -> f64 {
   if value.is_finite() && value >= 100.0 {
      value
   } else {
      fallback
   }
}

fn truncate(value: &str) -> String {
   let text = value.split_whitespace().collect::<Vec<_>>().join(" ");
   if text.len() <= MAX_TEXT {
      return text;
   }
   let mut cut = String::with_capacity(MAX_TEXT);
   let mut used = 0usize;
   for ch in text.chars() {
      let size = ch.len_utf8();
      if used + size > MAX_TEXT - 3 {
         break;
      }
      cut.push(ch);
      used += size;
   }
   format!("{}…", cut.trim_end())
}

fn warn_once(key: &str, message: &str) {
   let fresh = STATE.with_borrow_mut(|state| {
      if state.warned == key {
         return false;
      }
      state.warned = key.to_owned();
      true
   });
   if fresh {
      write(Level::Warn, message);
   }
}


fn is_noise(content: &str) -> bool {
   let lower = content.to_ascii_lowercase();
   ["official", "video", "audio", "lyric", "visualiser", "visualizer"]
      .iter()
      .any(|word| lower.contains(word))
      || ["mv", "hd", "4k"].iter().any(|word| has_word(&lower, word))
}

fn has_word(text: &str, word: &str) -> bool {
   let bytes = text.as_bytes();
   let mut from = 0;
   while let Some(at) = text
      .get(from..)
      .and_then(|rest| rest.find(word))
      .map(|found| from + found)
   {
      let before = at > 0 && is_word_byte(bytes[at - 1]);
      let end = at + word.len();
      let after = end < bytes.len() && is_word_byte(bytes[end]);
      if !before && !after {
         return true;
      }
      from = at + 1;
   }
   false
}

fn is_word_byte(byte: u8) -> bool {
   byte.is_ascii_alphanumeric() || byte == b'_'
}

fn strip_noise(value: &str) -> String {
   let mut out = String::with_capacity(value.len());
   let mut index = 0;
   while index < value.len() {
      let rest = value.get(index..).unwrap_or_default();
      let Some(ch) = rest.chars().next() else {
         break;
      };
      let close = if ch == '(' || ch == '[' {
         value
            .get(index + 1..)
            .and_then(|tail| tail.find([')', ']']))
            .map(|at| index + 1 + at)
      } else {
         None
      };
      if let Some(close) = close {
         let content = value.get(index + 1..close).unwrap_or_default();
         if is_noise(content) {
            while out.ends_with(char::is_whitespace) {
               out.pop();
            }
            index = close + 1;
            continue;
         }
      }
      out.push(ch);
      index += ch.len_utf8();
   }
   out
}

fn strip_credit(value: &str) -> String {
   const WORDS: [&str; 6] = [
      "official",
      "video",
      "audio",
      "lyric",
      "visualiser",
      "visualizer",
   ];
   let bytes = value.as_bytes();
   for (index, &byte) in bytes.iter().enumerate() {
      if byte != b'-' || index == 0 || index + 1 >= bytes.len() {
         continue;
      }
      if !bytes[index - 1].is_ascii_whitespace() || !bytes[index + 1].is_ascii_whitespace() {
         continue;
      }
      let mut cut = index - 1;
      while cut > 0 && bytes[cut - 1].is_ascii_whitespace() {
         cut -= 1;
      }
      let after = value.get(index + 1..).unwrap_or_default().trim_start();
      let lower = after.to_ascii_lowercase();
      if WORDS.iter().any(|word| lower.starts_with(word)) {
         return value.get(..cut).unwrap_or_default().to_owned();
      }
   }
   value.to_owned()
}

fn clean_title(value: &str) -> String {
   let stripped = strip_noise(value);
   let trimmed = strip_credit(&stripped);
   trimmed.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn stamp(rest: &str) -> Option<(f64, usize)> {
   if !rest.starts_with('[') {
      return None;
   }
   let close = rest.find(']')?;
   let inner = rest.get(1..close)?;
   let (minutes_text, after_minutes) = inner.split_once(':')?;
   let (seconds_text, fraction_text) = match after_minutes.split_once(['.', ':']) {
      Some((seconds, fraction)) => (seconds, Some(fraction)),
      None => (after_minutes, None),
   };
   let digits = |text: &str, low: usize, high: usize| {
      (low..=high).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
   };
   if !digits(minutes_text, 1, 3) || !digits(seconds_text, 1, 2) {
      return None;
   }
   let fraction = match fraction_text {
      Some(text) if digits(text, 1, 3) => {
         let padded = format!("{text:0<3}");
         padded.parse::<f64>().ok()? / 1000.0
      }
      Some(_) => return None,
      None => 0.0,
   };
   let minutes: f64 = minutes_text.parse().ok()?;
   let seconds: f64 = seconds_text.parse().ok()?;
   Some((minutes * 60.0 + seconds + fraction, close + 1))
}

fn parse_lrc(text: &str) -> Vec<(f64, String)> {
   let mut entries = Vec::new();
   for raw in text.lines() {
      let mut times = Vec::new();
      let mut plain = String::new();
      let mut index = 0;
      while let Some(open) = raw
         .get(index..)
         .and_then(|rest| rest.find('['))
         .map(|at| index + at)
      {
         plain.push_str(raw.get(index..open).unwrap_or_default());
         match raw.get(open..).and_then(stamp) {
            Some((time, used)) => {
               times.push(time);
               index = open + used;
            }
            None => {
               plain.push('[');
               index = open + 1;
            }
         }
      }
      plain.push_str(raw.get(index..).unwrap_or_default());
      if times.is_empty() {
         continue;
      }
      let line = plain.trim();
      if line.is_empty() {
         continue;
      }
      for time in times {
         entries.push((time, line.to_owned()));
      }
   }
   entries.sort_by(|left, right| {
      left.0
         .partial_cmp(&right.0)
         .unwrap_or(std::cmp::Ordering::Equal)
   });
   entries
}

fn is_stamp_line(line: &str) -> bool {
   line.len() >= 2 && line.starts_with('[') && line.ends_with(']')
}

fn current_line(lyrics: Option<&Lyrics>, progress_ms: f64, duration_ms: f64) -> String {
   let Some(lyrics) = lyrics else {
      return String::new();
   };
   let entries = parse_lrc(lyrics.synced.as_deref().unwrap_or_default());
   if !entries.is_empty() {
      let at = (progress_ms / 1000.0).max(0.0);
      let mut reached = None;
      for (cursor, (time, _)) in entries.iter().enumerate() {
         if *time <= at + 0.15 {
            reached = Some(cursor);
         } else {
            break;
         }
      }
      return reached
         .and_then(|cursor| entries.get(cursor))
         .or_else(|| entries.first())
         .map(|(_, text)| text.clone())
         .unwrap_or_default();
   }
   let plain = lyrics
      .plain
      .as_deref()
      .unwrap_or_default()
      .lines()
      .map(str::trim)
      .filter(|line| !line.is_empty() && !is_stamp_line(line))
      .collect::<Vec<_>>();
   if !plain.is_empty() && duration_ms > 0.0 {
      let ratio = (progress_ms / duration_ms).clamp(0.0, 0.999);
      let index = ((ratio * plain.len() as f64).floor() as usize).min(plain.len() - 1);
      return plain.get(index).map(|line| (*line).to_owned()).unwrap_or_default();
   }
   String::new()
}


fn encode(value: &str) -> String {
   const HEX: &[u8; 16] = b"0123456789ABCDEF";
   let mut out = String::with_capacity(value.len());
   for byte in value.bytes() {
      match byte {
         b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
            out.push(char::from(byte));
         }
         _ => {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0F)]));
         }
      }
   }
   out
}

fn query(pairs: &[(&str, String)]) -> String {
   pairs
      .iter()
      .filter(|(_, value)| !value.is_empty())
      .map(|(key, value)| format!("{key}={}", encode(value)))
      .collect::<Vec<_>>()
      .join("&")
}

async fn get(url: &str) -> Option<Vec<u8>> {
   let response = fetch(Request {
      method:  Method::Get,
      url:     url.to_owned(),
      headers: vec![("user-agent".to_owned(), "now-playing-rpc".to_owned())],
      body:    None,
   })
   .await
   .ok()?;
   (200..300)
      .contains(&response.status)
      .then_some(response.body)
}

async fn get_json(url: &str) -> Option<Value> {
   let body = get(url).await?;
   Value::parse(&String::from_utf8_lossy(&body))
}

fn lyrics_from(value: &Value) -> Option<Lyrics> {
   let synced = value
      .get("syncedLyrics")
      .and_then(|text| text.text())
      .filter(|text| !text.is_empty());
   let plain = value
      .get("plainLyrics")
      .and_then(|text| text.text())
      .filter(|text| !text.is_empty());
   (synced.is_some() || plain.is_some()).then_some(Lyrics { synced, plain })
}

fn split_title(title: &str) -> Option<(String, String)> {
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
   (!left.is_empty() && !right.is_empty() && left.chars().count() <= 60)
      .then(|| (left.to_owned(), right.to_owned()))
}

fn squeezed(value: &str) -> String {
   value
      .chars()
      .filter(|ch| ch.is_alphanumeric())
      .flat_map(char::to_lowercase)
      .collect()
}

fn strip_leading_artist(title: &str, artist: &str) -> Option<String> {
   let wanted = squeezed(artist);
   if wanted.chars().count() < 2 {
      return None;
   }
   for sep in [" - ", " – ", " — ", " | ", ": "] {
      let Some(at) = title.find(sep) else {
         continue;
      };
      let prefix = title.get(..at).unwrap_or_default().trim();
      if squeezed(prefix) != wanted {
         continue;
      }
      let rest = title.get(at + sep.len()..).unwrap_or_default().trim();
      if !rest.is_empty() {
         return Some(rest.to_owned());
      }
   }
   None
}

fn lookup_candidates(title: &str, artist: &str) -> Vec<(String, String)> {
   let mut out: Vec<(String, String)> = Vec::new();
   let mut add = |track: &str, singer: &str| {
      let track = track.split_whitespace().collect::<Vec<_>>().join(" ");
      let singer = singer.split_whitespace().collect::<Vec<_>>().join(" ");
      if track.is_empty() {
         return;
      }
      let pair = (track, singer);
      if !out.contains(&pair) {
         out.push(pair);
      }
   };
   let title = title.trim();
   let artist = artist.trim();
   if title.is_empty() {
      return out;
   }
   let clean = clean_title(title);
   add(&clean, artist);
   add(title, artist);
   if !artist.is_empty() {
      let clean_artist = clean_title(artist);
      add(&clean, &clean_artist);
      if let Some(rest) = strip_leading_artist(title, artist) {
         add(&rest, artist);
         add(&clean_title(&rest), &clean_artist);
      } else if let Some(rest) = strip_leading_artist(&clean, artist) {
         add(&rest, &clean_artist);
      }
   }
   if let Some((left, right)) = split_title(title) {
      let left_clean = clean_title(&left);
      let right_clean = clean_title(&right);
      add(&right_clean, &left_clean);
      add(&left_clean, &right_clean);
   }
   out.truncate(5);
   out
}

async fn fetch_lyrics(
   candidates: &[(String, String)],
   album: &str,
   duration_ms: f64,
) -> Option<Lyrics> {
   if candidates.is_empty() {
      return None;
   }
   let album_name = album.trim();
   let duration = (duration_ms / 1000.0).round() as i64;
   let base = "https://lrclib.net/api";

   for (track, singer) in candidates {
      let mut pairs = vec![("track_name", track.clone())];
      if !singer.is_empty() {
         pairs.push(("artist_name", singer.clone()));
      }
      if !album_name.is_empty() {
         pairs.push(("album_name", album_name.to_owned()));
      }
      if duration > 0 {
         pairs.push(("duration", duration.to_string()));
      }
      let url = format!("{base}/get?{}", query(&pairs));
      if let Some(body) = get_json(&url).await
         && let Some(lyrics) = lyrics_from(&body)
      {
         return Some(lyrics);
      }
   }

   if !album_name.is_empty() || duration > 0 {
      for (track, singer) in candidates {
         let mut pairs = vec![("track_name", track.clone())];
         if !singer.is_empty() {
            pairs.push(("artist_name", singer.clone()));
         }
         let url = format!("{base}/get?{}", query(&pairs));
         if let Some(body) = get_json(&url).await
            && let Some(lyrics) = lyrics_from(&body)
         {
            return Some(lyrics);
         }
      }
   }

   let mut searches: Vec<Vec<(&str, String)>> = Vec::new();
   for (index, (track, singer)) in candidates.iter().enumerate() {
      if singer.is_empty() {
         searches.push(vec![("q", track.clone())]);
         continue;
      }
      searches.push(vec![
         ("track_name", track.clone()),
         ("artist_name", singer.clone()),
      ]);
      if index == 0 {
         searches.push(vec![("q", format!("{track} {singer}"))]);
      }
   }
   for pairs in searches {
      let url = format!("{base}/search?{}", query(&pairs));
      let Some(list) = get_json(&url).await else {
         continue;
      };
      let mut scored: Vec<(f64, Lyrics)> = Vec::new();
      for item in list.items() {
         let Some(lyrics) = lyrics_from(&item) else {
            continue;
         };
         let entry_duration = item
            .get("duration")
            .and_then(|value| value.number())
            .unwrap_or(0.0);
         let gap = if duration > 0 {
            (entry_duration - duration as f64).abs()
         } else {
            0.0
         };
         scored.push((gap, lyrics));
      }
      scored.sort_by(|left, right| {
         left.0
            .partial_cmp(&right.0)
            .unwrap_or(std::cmp::Ordering::Equal)
      });
      if let Some((_, lyrics)) = scored.into_iter().next() {
         return Some(lyrics);
      }
   }
   None
}


fn words(value: &str) -> String {
   let lower = value.to_lowercase();
   let mut out = String::with_capacity(lower.len());
   let mut rest = lower.as_str();
   while let Some(open) = rest.find(['(', '[']) {
      out.push_str(rest.get(..open).unwrap_or_default());
      let tail = rest.get(open..).unwrap_or_default();
      let close = if tail.starts_with('(') {
         tail.find(')')
      } else {
         tail.find(']')
      };
      match close {
         Some(at) => {
            out.push(' ');
            rest = tail.get(at + 1..).unwrap_or_default();
         }
         None => {
            out.push_str(tail);
            rest = "";
         }
      }
   }
   out.push_str(rest);
   let spaced = out
      .chars()
      .map(|ch| {
         if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            ch
         } else {
            ' '
         }
      })
      .collect::<String>();
   spaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn title_score(candidate: &str, wanted: &str) -> u32 {
   let left = words(&clean_title(candidate));
   let right = words(&clean_title(wanted));
   if left.is_empty() || right.is_empty() {
      return 0;
   }
   if left == right {
      return 3;
   }
   if left.contains(&right) || right.contains(&left) {
      return 2;
   }
   let left_words = left.split(' ').collect::<Vec<_>>();
   let shared = right
      .split(' ')
      .filter(|word| left_words.contains(word))
      .count();
   if shared >= 2 { 1 } else { 0 }
}

fn artist_score(candidate: &str, wanted: &str) -> u32 {
   let left = words(candidate);
   let right = words(wanted);
   if left.is_empty() || right.is_empty() {
      return 0;
   }
   if left == right {
      return 2;
   }
   if left.contains(&right) || right.contains(&left) {
      return 1;
   }
   let left_words = left.split(' ').collect::<Vec<_>>();
   if right.split(' ').any(|word| left_words.contains(&word)) {
      1
   } else {
      0
   }
}

async fn from_itunes(title: &str, artist: &str) -> Option<String> {
   let term = [clean_title(title), artist.trim().to_owned()]
      .into_iter()
      .filter(|part| !part.is_empty())
      .collect::<Vec<_>>()
      .join(" ");
   let url = format!(
      "https://itunes.apple.com/search?{}",
      query(&[
         ("term", term),
         ("media", "music".to_owned()),
         ("entity", "song".to_owned()),
         ("limit", "10".to_owned()),
      ])
   );
   let body = get_json(&url).await?;
   let results = body
      .get("results")
      .map(|results| results.items())
      .unwrap_or_default();
   let mut best: Option<(u32, Option<String>)> = None;
   for item in results {
      let track = item
         .get("trackName")
         .and_then(|value| value.text())
         .unwrap_or_default();
      let by = item
         .get("artistName")
         .and_then(|value| value.text())
         .unwrap_or_default();
      let score = title_score(&track, title) * 2 + artist_score(&by, artist);
      if score < 2 {
         continue;
      }
      if best.as_ref().is_none_or(|(best_score, _)| score > *best_score) {
         let artwork = item
            .get("artworkUrl100")
            .and_then(|value| value.text())
            .filter(|url| !url.is_empty())
            .map(|url| url.replace("100x100bb", "600x600bb"));
         best = Some((score, artwork));
      }
   }
   best.and_then(|(_, artwork)| artwork)
}

async fn from_deezer(title: &str, artist: &str) -> Option<String> {
   let clean = clean_title(title);
   let artist = artist.trim();
   let search = if artist.is_empty() {
      format!("track:\"{clean}\"")
   } else {
      format!("track:\"{clean}\" artist:\"{artist}\"")
   };
   let url = format!(
      "https://api.deezer.com/search?{}",
      query(&[("q", search), ("limit", "8".to_owned())])
   );
   let body = get_json(&url).await?;
   let results = body
      .get("data")
      .map(|data| data.items())
      .unwrap_or_default();
   let mut best: Option<(u32, Option<String>)> = None;
   for item in results {
      let track = item
         .get("title")
         .and_then(|value| value.text())
         .unwrap_or_default();
      let by = item
         .get("artist")
         .and_then(|artist| artist.get("name"))
         .and_then(|value| value.text())
         .unwrap_or_default();
      let score = title_score(&track, title) * 2 + artist_score(&by, artist);
      if score < 2 {
         continue;
      }
      if best.as_ref().is_none_or(|(best_score, _)| score > *best_score) {
         let cover = item.get("album").and_then(|album| {
            album
               .get("cover_big")
               .and_then(|value| value.text())
               .filter(|url| !url.is_empty())
               .or_else(|| {
                  album
                     .get("cover_xl")
                     .and_then(|value| value.text())
                     .filter(|url| !url.is_empty())
               })
         });
         best = Some((score, cover));
      }
   }
   best.and_then(|(_, cover)| cover)
}

async fn find_cover(candidates: &[(String, String)]) -> Option<String> {
   for (title, artist) in candidates {
      if let Some(url) = from_itunes(title, artist).await {
         return Some(url);
      }
   }
   for (title, artist) in candidates {
      if let Some(url) = from_deezer(title, artist).await {
         return Some(url);
      }
   }
   None
}


fn track_key(media: &Media) -> String {
   format!(
      "{}\u{0}{}\u{0}{}\u{0}{}",
      media.title, media.artist, media.album, media.duration_ms as i64
   )
}

struct View {
   lyrics_ready: bool,
   lyrics:       Option<Lyrics>,
   cover_ready:  bool,
   cover:        Option<String>,
}

fn view_of(lookup: &Lookup) -> View {
   View {
      lyrics_ready: lookup.lyrics_done,
      lyrics:       lookup.lyrics.clone(),
      cover_ready:  lookup.cover_done,
      cover:        lookup.cover.clone(),
   }
}

fn look_up(key: &str, media: &Media) -> View {
   let (view, starts) = STATE.with_borrow_mut(|state| {
      if let Some((_, lookup)) = state.cache.iter().find(|(cached, _)| cached == key) {
         return (view_of(lookup), Vec::new());
      }
      state.cache.push((key.to_owned(), Lookup::default()));
      if state.cache.len() > CACHE_LIMIT {
         state.cache.remove(0);
      }
      let mut starts = Vec::with_capacity(2);
      for tag in [LYRICS, COVER] {
         state.sequence = state.sequence.wrapping_add(1).max(1);
         state.pending.insert(
            state.sequence,
            Pending {
               key:         key.to_owned(),
               title:       media.title.clone(),
               artist:      media.artist.clone(),
               album:       media.album.clone(),
               duration_ms: media.duration_ms,
            },
         );
         starts.push((tag, state.sequence));
      }
      (
         View {
            lyrics_ready: false,
            lyrics:       None,
            cover_ready:  false,
            cover:        None,
         },
         starts,
      )
   });
   for (tag, id) in starts {
      defer(tag, id);
   }
   view
}

fn store_lookup(key: &str, update: impl FnOnce(&mut Lookup)) {
   STATE.with_borrow_mut(|state| {
      if let Some((_, lookup)) = state.cache.iter_mut().find(|(cached, _)| cached == key) {
         update(lookup);
      }
   });
}

async fn run_lookup(tag: u32, id: u64) {
   let Some(pending) = STATE.with_borrow_mut(|state| state.pending.remove(&id)) else {
      return;
   };
   let candidates = lookup_candidates(&pending.title, &pending.artist);
   if tag == LYRICS {
      let lyrics = fetch_lyrics(&candidates, &pending.album, pending.duration_ms).await;
      store_lookup(&pending.key, |lookup| {
         lookup.lyrics = lyrics;
         lookup.lyrics_done = true;
      });
   } else if tag == COVER {
      let cover = find_cover(&candidates).await;
      store_lookup(&pending.key, |lookup| {
         lookup.cover = cover;
         lookup.cover_done = true;
      });
   }
}

async fn library() -> Option<u32> {
   if let Some(id) = STATE.with_borrow(|state| state.library) {
      return Some(id);
   }
   if now() < STATE.with_borrow(|state| state.library_retry) {
      return None;
   }
   match load(NATIVE_URL.to_owned(), NATIVE_SHA256.to_owned()).await {
      Ok(id) => {
         STATE.with_borrow_mut(|state| state.library = Some(id));
         Some(id)
      }
      Err(err) => {
         STATE.with_borrow_mut(|state| state.library_retry = now().saturating_add(RETRY_MS));
         warn_once(
            "library",
            &format!("now-playing-rpc: the media reader is not ready: {err}"),
         );
         None
      }
   }
}

fn read_media(library: u32) -> Option<Media> {
   match call(library, "now_playing", &[]) {
      Ok(Some(bytes)) => {
         let text = String::from_utf8_lossy(&bytes);
         let media = Media::parse(&text)?;
         (!media.title.is_empty()).then_some(media)
      }
      Ok(None) => None,
      Err(err) => {
         if err.contains("no such library") {
            STATE.with_borrow_mut(|state| state.library = None);
         }
         warn_once(
            "call",
            &format!("now-playing-rpc: could not read what is playing: {err}"),
         );
         None
      }
   }
}

async fn clear_shown() {
   let shown = STATE.with_borrow(|state| state.last_signature != NOTHING);
   if !shown {
      return;
   }
   clear_activity().await;
   STATE.with_borrow_mut(|state| {
      state.last_signature = NOTHING.to_owned();
      state.last_track_key.clear();
      state.last_sent_at = 0;
      state.pending_key.clear();
      state.pending_at = 0;
   });
   write(Level::Info, "now-playing-rpc: nothing playing");
}

async fn tick(options: &Options) {
   let Some(application) = application(options) else {
      clear_shown().await;
      warn_once(
         "application",
         "now-playing-rpc: add an application ID in the plugin settings to show what is playing",
      );
      return;
   };
   let Some(library) = library().await else {
      return;
   };
   let Some(media) = read_media(library) else {
      clear_shown().await;
      return;
   };
   let wanted = media.status != "Stopped"
      && media.status != "Unknown"
      && (media.status != "Paused" || options.show_when_paused);
   if !wanted {
      clear_shown().await;
      return;
   }

   let key = track_key(&media);
   let view = look_up(&key, &media);
   let cleaned = clean_title(&media.title);
   let title = if cleaned.is_empty() {
      media.title.trim().to_owned()
   } else {
      cleaned
   };
   if title.is_empty() {
      clear_shown().await;
      return;
   }
   let lyric = if options.show_lyric && media.duration_ms > 0.0 {
      current_line(view.lyrics.as_ref(), media.position_ms, media.duration_ms)
   } else {
      String::new()
   };
   let fallback = if media.source.trim().is_empty() {
      media.player.trim()
   } else {
      media.source.trim()
   };
   let artist = if !media.artist.trim().is_empty() {
      media.artist.trim().to_owned()
   } else if !fallback.is_empty() {
      fallback.to_owned()
   } else {
      "Unknown player".to_owned()
   };
   let playing = media.status == "Playing";
   let details = truncate(&if lyric.is_empty() {
      title.clone()
   } else {
      format!("{} — {}", title, artist)
   });
   let second = truncate(if lyric.is_empty() { &artist } else { &lyric });
   let hover = if !media.album.is_empty() && media.album != title {
      format!("{artist} — {}", media.album)
   } else {
      artist.clone()
   };
   let large_text = truncate(&hover);
   let large_image = view.cover.clone().filter(|url| !url.is_empty());

   let track_changed = STATE.with_borrow(|state| state.last_track_key != key);
   let signature = format!(
      "{application}|{}|{}|{}|{}|{}",
      if playing { "playing" } else { "paused" },
      details,
      second,
      large_image.as_deref().unwrap_or_default(),
      large_text
   );
   if STATE.with_borrow(|state| state.last_signature == signature) {
      return;
   }

   if track_changed {
      let hold = STATE.with_borrow_mut(|state| {
         if state.pending_key != key {
            state.pending_key = key.clone();
            state.pending_at = now();
         }
         (!view.lyrics_ready || !view.cover_ready)
            && now().saturating_sub(state.pending_at) < TRACK_WAIT_MS
      });
      if hold {
         return;
      }
   }

   let gap = ms(options.min_update_ms, 100.0).clamp(100.0, 600_000.0) as u64;
   if now().saturating_sub(STATE.with_borrow(|state| state.last_sent_at)) < gap {
      return;
   }

   let (started_at, ends_at) = if playing && media.duration_ms > 0.0 {
      let duration = media.duration_ms.max(0.0);
      let position = media.position_ms.clamp(0.0, duration);
      let started = now().saturating_sub(position as u64);
      (Some(started), Some(started.saturating_add(duration as u64)))
   } else {
      (None, None)
   };
   let activity = Activity {
      kind: ActivityKind::Listening,
      details: Some(details.clone()),
      state: Some(second.clone()),
      started_at,
      ends_at,
      large_image,
      large_text: Some(large_text.clone()),
      small_image: None,
      small_text: None,
      buttons: Vec::new(),
   };

   match show_activity(application, activity).await {
      Ok(()) => {
         STATE.with_borrow_mut(|state| {
            state.last_signature = signature;
            state.last_track_key = key;
            state.last_sent_at = now();
            state.warned.clear();
         });
         let mut line = format!(
            "{}: {} — {}",
            if playing { "playing" } else { "paused" },
            title,
            artist
         );
         if !lyric.is_empty() {
            let _ = write!(line, " | \"{lyric}\"");
         }
         let level = if track_changed {
            Level::Info
         } else {
            Level::Debug
         };
         write(level, &format!("now-playing-rpc: {line}"));
      }
      Err(err) => {
         warn_once("presence", &format!("now-playing-rpc: {}", problem(err)));
         STATE.with_borrow_mut(|state| state.last_signature.clear());
      }
   }
}

async fn run() {
   loop {
      let options = Options::load();
      tick(&options).await;
      let poll = ms(options.poll_ms, DEFAULT_POLL_MS).clamp(100.0, 60_000.0) as u32;
      sleep(poll).await;
   }
}

struct NowPlayingRpc;

#[raven_sdk::plugin(
   settings: Options,
   grants: [presence, http, native],
   description: "Shows what you are listening to on your profile: song, artist, cover art, time left and the current lyric line",
   warning: "Reads what Windows reports as playing, looks up lyrics and cover art on the internet, and runs its own helper library to read the Windows media session and browser reports",
   version: "0.2.2",
   author: "Raven",
   platform: "windows",
   enabled: false,
)]
impl Plugin for NowPlayingRpc {
   async fn init() -> Result<(), String> {
      STATE.with_borrow_mut(|state| *state = State::new());
      defer(START, 0);
      Ok(())
   }

   async fn deferred(tag: u32, id: u64) {
      if tag == START {
         run().await;
      } else if tag == LYRICS || tag == COVER {
         run_lookup(tag, id).await;
      }
   }
}
