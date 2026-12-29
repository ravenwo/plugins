use std::cell::RefCell;

use exports::raven::plugin::ui_handler;
use raven::plugin::{
   host::{
      now,
      running_on,
   },
   types::{
      Icon,
      Place,
      Platform,
   },
   ui::{
      Button,
      ButtonStyle,
      Component,
      Mounted,
      Node,
      insert_composer,
      mount,
      toast,
   },
};
use raven_sdk::Slot;

const CLOCK: &str = concat!(
   r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">"##,
   r##"<circle cx="12" cy="12" r="9" fill="none" stroke="#000" stroke-width="2"/>"##,
   r##"<path d="M12 7v5l3 2" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round"/>"##,
   "</svg>",
);

#[derive(Clone, Copy, raven_sdk::Choice)]
enum StampFormat {
   #[choice(value = "t", label = "Short time (3:42 PM)")]
   ShortTime,
   #[choice(value = "T", label = "Long time (3:42:00 PM)")]
   LongTime,
   #[choice(value = "d", label = "Short date (29/12/2026)")]
   ShortDate,
   #[choice(value = "D", label = "Long date (29 December 2026)")]
   LongDate,
   #[choice(value = "f", label = "Date and time (29 December 2026 3:42 PM)")]
   DateTime,
   #[choice(value = "R", label = "Relative (in 2 hours)")]
   Relative,
   #[choice(value = "s", label = "Short date and time (29/12/2026 3:42 PM)")]
   ShortDateTime,
}

impl StampFormat {
   fn code(self) -> &'static str {
      match self {
         Self::ShortTime => "t",
         Self::LongTime => "T",
         Self::ShortDate => "d",
         Self::LongDate => "D",
         Self::DateTime => "f",
         Self::Relative => "R",
         Self::ShortDateTime => "s",
      }
   }
}

#[derive(Clone, Copy, raven_sdk::Settings)]
struct Options {
   #[setting(
      key = "format",
      title = "Timestamp format",
      description = "How Discord shows the inserted timestamp",
      default = StampFormat::DateTime
   )]
   format: StampFormat,
}

fn desktop() -> bool {
   matches!(
      running_on(),
      Platform::Windows | Platform::Linux | Platform::Macos
   )
}

fn look() -> Component {
   Component::Button(Button {
      label:    "Insert timestamp".to_owned(),
      icon:     desktop().then(|| Icon::Svg(CLOCK.to_owned())),
      style:    ButtonStyle::Icon,
      active:   false,
      disabled: false,
   })
}

struct Toggle {
   _node:    Node,
   _mounted: Mounted,
}

thread_local! {
   static BUTTON: RefCell<Option<Toggle>> = const { RefCell::new(None) };
}

struct TimestampButton;

#[raven_sdk::plugin(
   settings: Options,
   grants: [],
   description: "Adds a chat bar button that inserts the current time as a Discord timestamp",
   version: "1.0.0",
   author: "Raven",
)]
impl Plugin for TimestampButton {
   async fn init() -> Result<(), String> {
      let node = Node::create(0, &look())?;
      match mount(Slot::ComposerActions.name(), &node) {
         Ok(mounted) => {
            BUTTON.set(Some(Toggle {
               _node:    node,
               _mounted: mounted,
            }));
         }
         Err(err) => {
            raven::plugin::log::write(
               raven::plugin::log::Level::Info,
               &format!("no timestamp button: {}", err.name()),
            );
         }
      }
      Ok(())
   }

   async fn ui_event(_tag: u32, event: ui_handler::Event, _place: Place) {
      if !matches!(event, ui_handler::Event::Press) {
         return;
      }
      let options = Options::load();
      let seconds = now() / 1000;
      let stamp = format!("<t:{seconds}:{}> ", options.format.code());
      if let Err(err) = insert_composer(&stamp) {
         toast(&format!("Could not insert timestamp: {}", err.name()));
      }
   }
}
