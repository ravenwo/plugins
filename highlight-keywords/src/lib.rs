use std::{cell::RefCell, collections::HashSet};

use exports::raven::plugin::rewrite_handler;
use raven::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Response,
      Route,
   },
   discord_write::intercept_responses,
   gateway::{
      Filter,
      Payload,
      Subscription,
   },
   json::Kind,
   rewrite::{
      intercept,
      set_content,
   },
};
use raven_sdk::{
   Api,
   Event,
};

#[derive(Clone, Copy, PartialEq, Eq, raven_sdk::Tag)]
enum Hook {
   MessageCreate,
   MessageUpdate,
   MessagesGet,
}

#[derive(Clone, Copy, Default, raven_sdk::Choice)]
enum Style {
   #[default]
   #[choice(value = "bold", label = "Bold")]
   Bold,
   #[choice(value = "underline", label = "Underline")]
   Underline,
   #[choice(value = "code", label = "Inline code")]
   Code,
}

impl Style {
   fn markers(self) -> (&'static str, &'static str) {
      match self {
         Self::Bold => ("**", "**"),
         Self::Underline => ("__", "__"),
         Self::Code => ("`", "`"),
      }
   }
}

#[derive(Clone, raven_sdk::Settings)]
struct Options {
   #[setting(
      key = "keywords",
      title = "Keywords",
      description = "Words to highlight locally in messages. One per line or comma separated.",
      default = "",
      multiline
   )]
   keywords:       String,
   #[setting(
      key = "style",
      title = "Highlight style",
      description = "How matched words are marked in your message view only",
      default = Style::Bold
   )]
   style:          Style,
   #[setting(
      key = "wholeWords",
      title = "Whole words only",
      description = "Do not highlight a keyword inside a longer word",
      default = true
   )]
   whole_words:    bool,
   #[setting(
      key = "caseSensitive",
      title = "Case sensitive",
      default = false
   )]
   case_sensitive: bool,
}

#[derive(Default)]
struct Matcher {
   keywords:       Vec<Vec<char>>,
   style:          Style,
   whole_words:    bool,
   case_sensitive: bool,
}

fn word_char(c: char) -> bool {
   c.is_alphanumeric() || c == '_'
}

fn marker_char(c: char) -> bool {
   matches!(c, '*' | '_' | '`' | '~' | '|' | '\\')
}

fn same_char(left: char, right: char, case_sensitive: bool) -> bool {
   if case_sensitive {
      left == right
   } else if left.is_ascii() && right.is_ascii() {
      left.eq_ignore_ascii_case(&right)
   } else {
      left == right || left.to_lowercase().eq(right.to_lowercase())
   }
}

impl Matcher {
   fn build(options: Options) -> Self {
      let mut seen = HashSet::new();
      let mut keywords = Vec::new();
      for entry in options
         .keywords
         .split(['\n', ','])
         .map(str::trim)
         .filter(|entry| !entry.is_empty())
      {
         let key = entry.to_lowercase();
         if seen.insert(key) {
            keywords.push(entry.chars().collect::<Vec<_>>());
         }
      }
      keywords.sort_by(|left, right| right.len().cmp(&left.len()).then_with(|| left.cmp(right)));
      Self {
         keywords,
         style: options.style,
         whole_words: options.whole_words,
         case_sensitive: options.case_sensitive,
      }
   }

   fn match_at(&self, rest: &str, previous: Option<char>) -> Option<usize> {
      for keyword in &self.keywords {
         if !keyword
            .iter()
            .zip(rest.chars())
            .all(|(wanted, found)| same_char(*wanted, found, self.case_sensitive))
         {
            continue;
         }
         let mut chars = rest.chars();
         let Some(first) = chars.next() else {
            continue;
         };
         let mut end = first.len_utf8();
         for _ in 1..keyword.len() {
            let Some(c) = chars.next() else {
               break;
            };
            end += c.len_utf8();
         }
         let next = rest[end..].chars().next();
         if self.whole_words {
            if previous.is_some_and(word_char) {
               continue;
            }
            if next.is_some_and(word_char) {
               continue;
            }
         }
         if previous.is_some_and(marker_char) || next.is_some_and(marker_char) {
            continue;
         }
         return Some(end);
      }
      None
   }

   fn apply(&self, text: &str) -> String {
      if self.keywords.is_empty() {
         return text.to_owned();
      }
      let (open, close) = self.style.markers();
      let mut out = String::with_capacity(text.len());
      let mut idx = 0;
      let mut previous = None;
      let mut code_fence = false;
      let mut inline_code = false;
      let mut spoiler = false;
      let mut url = false;
      while idx < text.len() {
         let rest = &text[idx..];
         if rest.starts_with("```") {
            code_fence = !code_fence;
            out.push_str("```");
            previous = Some('`');
            idx += 3;
            continue;
         }
         if code_fence {
            let Some(c) = rest.chars().next() else {
               break;
            };
            out.push(c);
            previous = Some(c);
            idx += c.len_utf8();
            continue;
         }
         if rest.starts_with("||") {
            spoiler = !spoiler;
            out.push_str("||");
            previous = Some('|');
            idx += 2;
            continue;
         }
         if rest.starts_with("http://") || rest.starts_with("https://") {
            url = true;
         }
         let c = rest.chars().next();
         if url && c.is_some_and(char::is_whitespace) {
            url = false;
         }
         if !inline_code
            && !spoiler
            && !url
            && let Some(len) = self.match_at(rest, previous)
         {
            out.push_str(open);
            out.push_str(&rest[..len]);
            out.push_str(close);
            previous = rest[..len].chars().last();
            idx += len;
            continue;
         }
         let Some(c) = c else {
            break;
         };
         if c == '`' {
            inline_code = !inline_code;
         }
         out.push(c);
         previous = Some(c);
         idx += c.len_utf8();
      }
      out
   }
}

struct State {
   matcher: Matcher,
   _subscriptions: Vec<Subscription>,
   _response: Interceptor,
}

thread_local! {
   static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn json_string(text: &str) -> String {
   let mut out = String::with_capacity(text.len() + 2);
   out.push('"');
   for c in text.chars() {
      match c {
         '"' => out.push_str("\\\""),
         '\\' => out.push_str("\\\\"),
         '\n' => out.push_str("\\n"),
         '\r' => out.push_str("\\r"),
         '\t' => out.push_str("\\t"),
         c if (c as u32) < 0x20 => {
            out.push_str(&format!("\\u{:04x}", c as u32));
         }
         c => out.push(c),
      }
   }
   out.push('"');
   out
}

fn transform(text: &str) -> Option<String> {
   STATE.with_borrow(|state| {
      let state = state.as_ref()?;
      let out = state.matcher.apply(text);
      (out != text).then_some(out)
   })
}

struct HighlightKeywords;

#[raven_sdk::plugin(
   tags: Hook,
   settings: Options,
   grants: [rewrite, discord_write],
   description: "Highlights words you choose in incoming messages, for your eyes only",
   version: "1.0.0",
   author: "Raven",
)]
impl Plugin for HighlightKeywords {
   async fn init() -> Result<(), String> {
      let options = Options::load();
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let subscriptions = vec![
         intercept(Hook::MessageCreate.into(), Event::MessageCreate.name(), all)?,
         intercept(Hook::MessageUpdate.into(), Event::MessageUpdate.name(), all)?,
      ];
      let response = intercept_responses(Hook::MessagesGet.into(), &Route {
         method:   Some(Method::Get),
         endpoint: Api::Messages.into(),
      });
      STATE.set(Some(State {
         matcher: Matcher::build(options),
         _subscriptions: subscriptions,
         _response: response,
      }));
      Ok(())
   }

   fn rewrite(tag: Hook, payload: &Payload) -> rewrite_handler::Verdict {
      if !matches!(tag, Hook::MessageCreate | Hook::MessageUpdate) {
         return rewrite_handler::Verdict::Keep;
      }
      let Some(content) = payload.content() else {
         return rewrite_handler::Verdict::Keep;
      };
      if let Some(styled) = transform(&content) {
         let _ = set_content(payload, &styled);
      }
      rewrite_handler::Verdict::Keep
   }

   async fn discord_rewrite_response(
      tag: Hook,
      _request: Request,
      status: u16,
      body: &raven::plugin::entities::Body,
   ) -> Option<Response> {
      if tag != Hook::MessagesGet || !(200..300).contains(&status) {
         return None;
      }
      let list = body.json()?;
      if list.kind() != Kind::Array {
         return None;
      }
      let mut changed = false;
      let mut items = Vec::new();
      for item in list.items() {
         let content = item.get("content").and_then(|value| value.text());
         if let Some(styled) = content.as_deref().and_then(transform)
            && item.set("content", &json_string(&styled))
         {
            changed = true;
         }
         items.push(item.to_text());
      }
      if !changed {
         return None;
      }
      Some(Response {
         status,
         body: format!("[{}]", items.join(",")),
      })
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| {
         if let Some(state) = state.as_mut() {
            state.matcher = Matcher::build(options);
         }
      });
   }
}

