mod capture;
mod config;
mod ocr;
mod translate;

use config::Config;
use iced::widget::{
    button, column, container, mouse_area, row, space, svg, text, text_editor, tooltip,
};
use iced::{
    Center, Color, Element, Fill, Font, Length, Size, Subscription, Task, Theme, border, keyboard,
    mouse, window,
};
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

const FONT: Font = Font::with_name("Noto Sans CJK TC");

/// Identifies the source editor, to focus it when the window starts empty.
const SOURCE_ID: &str = "source";
const WINDOW_RADIUS: f32 = 14.0;
/// Width of the strip along each edge that resizes the window.
const EDGE: f32 = 6.0;
const BOX_RADIUS: f32 = 12.0;
const BUTTON_RADIUS: f32 = 9.0;

const CAPTURE_FLAG: &str = "--ocr";
const USAGE: &str = "\
Usage: ocrz0u44 [--ocr | IMAGE]

  (no argument)  Open an empty window to type or paste text into
  --ocr          Select an area of the screen and translate its text
  IMAGE          Translate the text in an image file
  -h, --help     Show this help";

/// What to do at startup.
#[derive(Debug, PartialEq)]
enum Start {
    Empty,
    Capture,
    File(PathBuf),
    Help,
}

impl Start {
    fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Self, String> {
        let Some(first) = args.next() else {
            return Ok(Self::Empty);
        };
        if let Some(extra) = args.next() {
            return Err(format!("Unexpected argument: {}", extra.display()));
        }
        match first.to_str() {
            Some(CAPTURE_FLAG) => Ok(Self::Capture),
            Some("-h" | "--help") => Ok(Self::Help),
            Some(flag) if flag.starts_with('-') => Err(format!("Unknown option: {flag}")),
            _ => Ok(Self::File(first.into())),
        }
    }
}

fn main() -> ExitCode {
    let start = match Start::parse(std::env::args_os().skip(1)) {
        Ok(start) => start,
        Err(e) => {
            eprintln!("{e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let image = match start {
        Start::Help => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Start::Empty => Ok(None),
        Start::File(path) => std::fs::read(&path)
            .map(Some)
            .map_err(|e| format!("Cannot read {}: {e}", path.display())),
        Start::Capture => {
            let captured = tokio::runtime::Runtime::new()
                .map_err(|e| format!("Cannot start: {e}"))
                .and_then(|runtime| runtime.block_on(capture::capture()));
            // Canceling the capture ends the program.
            if let Ok(None) = captured {
                return ExitCode::SUCCESS;
            }
            captured
        }
    };

    let result = iced::application(move || App::new(image.clone()), App::update, App::view)
        .title("OCR Translate")
        .subscription(App::subscription)
        .default_font(FONT)
        // The root container paints the whole window, including its rounded
        // corners, so the window itself is transparent and has no system frame.
        .style(|_, theme| iced::theme::Style {
            background_color: Color::TRANSPARENT,
            text_color: theme.palette().text,
        })
        .window(window::Settings {
            size: Size::new(520.0, 460.0),
            transparent: true,
            decorations: false,
            min_size: Some(Size::new(340.0, 300.0)),
            platform_specific: window::settings::PlatformSpecific {
                application_id: "ocrz0u44".into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .run();

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Cannot open the window: {e}");
            ExitCode::FAILURE
        }
    }
}

struct App {
    config: Config,
    image: Vec<u8>,
    source: text_editor::Content,
    translation: text_editor::Content,
    status: Status,
    /// Incremented per translation, to ignore late events from an older one.
    run: u64,
    /// Aborts the translation in progress when dropped.
    running: Option<iced::task::Handle>,
}

#[derive(Debug, Clone, PartialEq)]
enum Status {
    /// Nothing has been translated yet.
    Idle,
    Recognizing,
    Translating,
    Done,
    Notice(String),
    Failed {
        message: String,
        retry: Retry,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Retry {
    Capture,
    Recognize,
    Translate,
}

#[derive(Debug, Clone)]
enum Message {
    Recognized(Result<String, String>),
    Edited(text_editor::Action),
    TranslationAction(text_editor::Action),
    Translate,
    Translation(u64, translate::Event),
    CopySource,
    CopyTranslation,
    Retry(Retry),
    Drag,
    Resize(window::Direction),
    Close,
}

impl App {
    /// Starts by recognizing the image, or empty if there is none.
    fn new(image: Result<Option<Vec<u8>>, String>) -> (Self, Task<Message>) {
        let mut app = Self {
            config: Config::default(),
            image: Vec::new(),
            source: text_editor::Content::new(),
            translation: text_editor::Content::new(),
            status: Status::Idle,
            run: 0,
            running: None,
        };
        match image {
            Ok(Some(image)) => app.image = image,
            Ok(None) => return (app, iced::widget::operation::focus(SOURCE_ID)),
            Err(message) => {
                app.status = Status::Failed {
                    message,
                    retry: Retry::Capture,
                };
                return (app, Task::none());
            }
        }
        let task = app.recognize();
        (app, task)
    }

    fn recognize(&mut self) -> Task<Message> {
        self.status = Status::Recognizing;
        Task::perform(ocr::recognize(self.image.clone()), Message::Recognized)
    }

    fn translate(&mut self) -> Task<Message> {
        self.running = None;
        self.run += 1;
        self.translation = text_editor::Content::new();
        let source = self.source.text();
        if source.trim().is_empty() {
            self.status = Status::Notice("There is no text to translate.".into());
            return Task::none();
        }
        // Reload the config each time, so edits apply without a restart.
        match Config::load() {
            Ok(config) => self.config = config,
            Err(message) => {
                self.status = Status::Failed {
                    message,
                    retry: Retry::Translate,
                };
                return Task::none();
            }
        }
        self.status = Status::Translating;
        let run = self.run;
        let (task, handle) = Task::run(
            translate::translate(self.config.clone(), source),
            move |e| Message::Translation(run, e),
        )
        .abortable();
        self.running = Some(handle.abort_on_drop());
        task
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Recognized(Ok(text)) if text.is_empty() => {
                self.status = Status::Failed {
                    message: "No text was found. Capture another area.".into(),
                    retry: Retry::Capture,
                };
            }
            Message::Recognized(Ok(text)) => {
                self.source = text_editor::Content::with_text(&text);
                return self.translate();
            }
            Message::Recognized(Err(message)) => {
                self.status = Status::Failed {
                    message,
                    retry: Retry::Recognize,
                };
            }
            Message::Edited(action) => self.source.perform(action),
            // The translation can be selected and scrolled, but not changed.
            Message::TranslationAction(action) if action.is_edit() => {}
            Message::TranslationAction(action) => self.translation.perform(action),
            Message::Translate if self.status != Status::Recognizing => return self.translate(),
            Message::Translate => {}
            Message::Translation(run, _) if run != self.run => {}
            Message::Translation(_, event) => match event {
                translate::Event::Text(text) => append(&mut self.translation, text),
                translate::Event::Done { truncated: false } => self.status = Status::Done,
                translate::Event::Done { truncated: true } => {
                    self.status = Status::Notice("The text is too long and the translation is incomplete. Translate it in parts.".into());
                }
                translate::Event::Failed(message) => {
                    self.status = Status::Failed {
                        message,
                        retry: Retry::Translate,
                    };
                }
            },
            Message::CopySource => return iced::clipboard::write(self.source.text()),
            Message::CopyTranslation => {
                return iced::clipboard::write(self.translation.text().trim().to_owned());
            }
            Message::Retry(Retry::Recognize) => return self.recognize(),
            Message::Retry(Retry::Translate) => return self.translate(),
            // Capture again by restarting, so the old window does not cover the screen.
            Message::Retry(Retry::Capture) => {
                match std::env::current_exe()
                    .and_then(|exe| Command::new(exe).arg(CAPTURE_FLAG).spawn())
                {
                    Ok(_) => return iced::exit(),
                    Err(e) => {
                        self.status = Status::Failed {
                            message: format!("Cannot capture again: {e}"),
                            retry: Retry::Capture,
                        };
                    }
                }
            }
            Message::Drag => return window::latest().and_then(window::drag),
            Message::Resize(direction) => {
                return window::latest().and_then(move |id| window::drag_resize(id, direction));
            }
            Message::Close => return iced::exit(),
        }
        Task::none()
    }

    fn subscription(&self) -> Subscription<Message> {
        iced::event::listen_with(|event, _status, _window| match event {
            iced::Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) => {
                match key {
                    keyboard::Key::Named(keyboard::key::Named::Escape) => Some(Message::Close),
                    keyboard::Key::Named(keyboard::key::Named::Enter) if modifiers.command() => {
                        Some(Message::Translate)
                    }
                    _ => None,
                }
            }
            _ => None,
        })
    }

    fn view(&self) -> Element<'_, Message> {
        let busy = self.status == Status::Recognizing;

        let source = text_editor(&self.source)
            .id(SOURCE_ID)
            .on_action(Message::Edited)
            .size(14)
            .padding(12)
            .style(editor_style)
            // Ctrl+Enter translates, so it must not insert a newline as well.
            .key_binding(|press| match press.key {
                keyboard::Key::Named(keyboard::key::Named::Enter) if press.modifiers.command() => {
                    None
                }
                _ => text_editor::Binding::from_key_press(press),
            })
            .height(Fill);

        let translation = text_editor(&self.translation)
            .on_action(Message::TranslationAction)
            .size(17)
            .padding(12)
            .style(editor_style)
            .height(Fill);

        let content = column![
            row![
                icon(icons::SOURCE, text_color),
                mouse_area(space().width(Fill).height(32))
                    .on_press(Message::Drag)
                    .interaction(mouse::Interaction::Grab),
                icon_button(icons::REFRESH, (!busy).then_some(Message::Translate)),
                icon_button(
                    icons::COPY,
                    (!self.source.is_empty()).then_some(Message::CopySource)
                ),
                icon_button(icons::CLOSE, Some(Message::Close)),
            ]
            .spacing(8)
            .align_y(Center),
            source,
            row![
                icon(icons::TRANSLATION, text_color),
                space::horizontal(),
                icon_button(
                    icons::COPY,
                    (!self.translation.is_empty()).then_some(Message::CopyTranslation)
                ),
            ]
            .align_y(Center),
            translation,
            self.status_bar(),
        ]
        .spacing(8)
        .padding(14.0 - EDGE);

        container(resizable(content.into()))
            .width(Fill)
            .height(Fill)
            .style(window_style)
            .into()
    }

    fn status_bar(&self) -> Element<'_, Message> {
        match &self.status {
            Status::Idle => space().height(18).into(),
            Status::Recognizing => icon(icons::CAPTURE, text_color),
            Status::Translating => icon(icons::BUSY, text_color),
            Status::Done => icon(icons::DONE, |theme| theme.palette().success),
            Status::Notice(message) => with_details(
                icon(icons::WARNING, |theme| theme.palette().warning),
                message,
            ),
            Status::Failed { message, retry } => {
                let retry_icon = if *retry == Retry::Capture {
                    icons::CAPTURE
                } else {
                    icons::REFRESH
                };
                row![
                    with_details(
                        icon(icons::WARNING, |theme| theme.palette().danger),
                        message
                    ),
                    container(icon_button(retry_icon, Some(Message::Retry(*retry)))).id("retry"),
                ]
                .spacing(8)
                .align_y(Center)
                .into()
            }
        }
    }
}

/// Adds text at the end, keeping the cursor and selection where they are.
fn append(content: &mut text_editor::Content, text: String) {
    use text_editor::{Action, Edit, Motion};
    let cursor = content.cursor();
    // Moving also drops the selection, which pasting would otherwise replace.
    content.perform(Action::Move(Motion::DocumentEnd));
    content.perform(Action::Move(Motion::DocumentEnd));
    content.perform(Action::Edit(Edit::Paste(text.into())));
    content.move_to(cursor);
}

mod icons {
    pub const SOURCE: &[u8] = include_bytes!("../assets/source.svg");
    pub const TRANSLATION: &[u8] = include_bytes!("../assets/translation.svg");
    pub const REFRESH: &[u8] = include_bytes!("../assets/refresh.svg");
    pub const COPY: &[u8] = include_bytes!("../assets/copy.svg");
    pub const CAPTURE: &[u8] = include_bytes!("../assets/capture.svg");
    pub const BUSY: &[u8] = include_bytes!("../assets/busy.svg");
    pub const DONE: &[u8] = include_bytes!("../assets/done.svg");
    pub const CLOSE: &[u8] = include_bytes!("../assets/close.svg");
    pub const WARNING: &[u8] = include_bytes!("../assets/warning.svg");
}

/// Surrounds the content with strips that resize the window when dragged.
fn resizable(content: Element<'_, Message>) -> Element<'_, Message> {
    use mouse::Interaction::{
        ResizingDiagonallyDown, ResizingDiagonallyUp, ResizingHorizontally, ResizingVertically,
    };
    use window::Direction::{East, North, NorthEast, NorthWest, South, SouthEast, SouthWest, West};
    let strip = |width: Length, height: Length, direction, interaction| {
        mouse_area(space().width(width).height(height))
            .on_press(Message::Resize(direction))
            .interaction(interaction)
    };
    let edge = Length::Fixed(EDGE);
    column![
        row![
            strip(edge, edge, NorthWest, ResizingDiagonallyDown),
            strip(Fill, edge, North, ResizingVertically),
            strip(edge, edge, NorthEast, ResizingDiagonallyUp),
        ],
        row![
            strip(edge, Fill, West, ResizingHorizontally),
            container(content).width(Fill).height(Fill),
            strip(edge, Fill, East, ResizingHorizontally),
        ]
        .height(Fill),
        row![
            strip(edge, edge, SouthWest, ResizingDiagonallyUp),
            strip(Fill, edge, South, ResizingVertically),
            strip(edge, edge, SouthEast, ResizingDiagonallyDown),
        ],
    ]
    .into()
}

fn window_style(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(theme.extended_palette().background.weakest.color.into()),
        border: border::rounded(WINDOW_RADIUS)
            .width(1)
            .color(theme.extended_palette().background.strong.color),
        ..Default::default()
    }
}

fn details_style(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style {
        background: Some(palette.background.weak.color.into()),
        text_color: Some(palette.background.weak.text),
        border: border::rounded(BUTTON_RADIUS),
        ..Default::default()
    }
}

/// A rounded box, with a colored outline while the editor has focus.
fn editor_style(theme: &Theme, status: text_editor::Status) -> text_editor::Style {
    let palette = theme.extended_palette();
    let outline = match status {
        text_editor::Status::Focused { .. } => palette.primary.base.color,
        _ => palette.background.weak.color,
    };
    text_editor::Style {
        background: palette.background.base.color.into(),
        border: border::rounded(BOX_RADIUS).width(1).color(outline),
        ..text_editor::default(theme, status)
    }
}

fn button_style(theme: &Theme, status: button::Status) -> button::Style {
    let base = button::subtle(theme, status);
    button::Style {
        border: border::rounded(BUTTON_RADIUS),
        // The resting color of `subtle` is the window color, so use the box color.
        background: match status {
            button::Status::Active | button::Status::Disabled => {
                Some(theme.palette().background.into())
            }
            _ => base.background,
        },
        ..base
    }
}

fn text_color(theme: &Theme) -> Color {
    theme.palette().text
}

fn icon<'a>(data: &'static [u8], color: fn(&Theme) -> Color) -> Element<'a, Message> {
    svg(svg::Handle::from_memory(data))
        .width(18)
        .height(18)
        .style(move |theme, _| svg::Style {
            color: Some(color(theme)),
        })
        .into()
}

fn icon_button<'a>(data: &'static [u8], message: Option<Message>) -> Element<'a, Message> {
    let color: fn(&Theme) -> Color = if message.is_some() {
        text_color
    } else {
        |theme| theme.palette().text.scale_alpha(0.35)
    };
    button(icon(data, color))
        .padding(7)
        .style(button_style)
        .on_press_maybe(message)
        .into()
}

/// Shows the message only while the pointer is over the icon.
fn with_details<'a>(icon: Element<'a, Message>, message: &'a str) -> Element<'a, Message> {
    let details = container(text(message).size(13))
        .padding(8)
        .max_width(420)
        .style(details_style);
    tooltip(icon, details, tooltip::Position::Top).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced_test::simulator::Simulator;

    fn app(status: Status) -> App {
        let (mut app, _) = App::new(Err(String::new()));
        app.status = status;
        app
    }

    fn simulator(app: &App) -> Simulator<'_, Message> {
        let settings = iced::Settings {
            default_font: FONT,
            ..Default::default()
        };
        Simulator::with_size(settings, Size::new(520.0, 460.0), app.view())
    }

    #[test]
    fn parses_arguments() {
        let parse = |args: &[&str]| Start::parse(args.iter().map(OsString::from));
        assert_eq!(parse(&[]), Ok(Start::Empty));
        assert_eq!(parse(&["--ocr"]), Ok(Start::Capture));
        assert_eq!(parse(&["a.png"]), Ok(Start::File("a.png".into())));
        assert_eq!(parse(&["--help"]), Ok(Start::Help));
        assert!(parse(&["--orc"]).is_err());
        assert!(parse(&["--ocr", "a.png"]).is_err());
    }

    #[test]
    fn starts_empty_and_translates_typed_text() {
        let (mut app, _) = App::new(Ok(None));
        assert_eq!(app.status, Status::Idle);
        app.source = text_editor::Content::with_text("Hello");
        let _ = app.update(Message::Translate);
        assert_eq!(app.status, Status::Translating);
    }

    #[test]
    fn late_events_from_an_older_translation_are_ignored() {
        let mut app = app(Status::Translating);
        app.run = 2;
        let _ = app.update(Message::Translation(
            1,
            translate::Event::Text("old".into()),
        ));
        let _ = app.update(Message::Translation(
            2,
            translate::Event::Text("new".into()),
        ));
        assert_eq!(app.translation.text(), "new");
    }

    #[test]
    fn image_without_text_offers_a_new_capture() {
        let mut app = app(Status::Recognizing);
        let _ = app.update(Message::Recognized(Ok(String::new())));
        assert!(matches!(
            app.status,
            Status::Failed {
                retry: Retry::Capture,
                ..
            }
        ));
    }

    #[test]
    fn retry_button_sends_the_matching_retry() {
        let app = app(Status::Failed {
            message: "error".into(),
            retry: Retry::Translate,
        });
        let mut ui = simulator(&app);
        ui.click(iced::widget::Id::new("retry")).unwrap();
        assert!(matches!(
            ui.into_messages().collect::<Vec<_>>()[..],
            [Message::Retry(Retry::Translate)]
        ));
    }

    #[test]
    fn window_can_be_moved_resized_and_closed() {
        let app = app(Status::Done);
        let messages_at = |x: f32, y: f32| {
            let mut ui = simulator(&app);
            ui.point_at(iced::Point::new(x, y));
            let _ = ui.simulate(iced_test::simulator::click());
            ui.into_messages().collect::<Vec<_>>()
        };
        assert!(matches!(messages_at(200.0, 30.0)[..], [Message::Drag]));
        assert!(matches!(
            messages_at(517.0, 457.0)[..],
            [Message::Resize(window::Direction::SouthEast)]
        ));
        assert!(matches!(
            messages_at(2.0, 200.0)[..],
            [Message::Resize(window::Direction::West)]
        ));
        assert!(matches!(messages_at(490.0, 30.0)[..], [Message::Close]));
    }

    #[test]
    fn translation_is_selectable_but_read_only() {
        use text_editor::{Action, Edit};
        let mut app = app(Status::Translating);
        let text = |t: &str| Message::Translation(0, translate::Event::Text(t.into()));
        let _ = app.update(text("first"));
        let _ = app.update(Message::TranslationAction(Action::SelectAll));
        assert_eq!(app.translation.selection().as_deref(), Some("first"));

        // Text that arrives later must neither replace nor extend the selection.
        let _ = app.update(text(" second\nthird"));
        assert_eq!(app.translation.text(), "first second\nthird");
        assert_eq!(app.translation.selection().as_deref(), Some("first"));

        for edit in [
            Edit::Insert('x'),
            Edit::Delete,
            Edit::Backspace,
            Edit::Enter,
        ] {
            let _ = app.update(Message::TranslationAction(Action::Edit(edit)));
        }
        assert_eq!(app.translation.text(), "first second\nthird");
    }

    /// The whole flow. Requires a running FLM server:
    /// OCR_IMAGE=input.png SNAPSHOT=output cargo test --release -- --ignored
    #[test]
    #[ignore]
    fn live_image_to_translation() {
        use iced::futures::StreamExt;
        let image = std::fs::read(std::env::var("OCR_IMAGE").unwrap()).unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let start = std::time::Instant::now();
        let recognized = runtime.block_on(ocr::recognize(image));
        println!(
            "OCR {:?}\n{}\n",
            start.elapsed(),
            recognized.as_ref().unwrap()
        );

        let mut app = app(Status::Recognizing);
        let _ = app.update(Message::Recognized(recognized));
        let (run, start) = (app.run, std::time::Instant::now());
        let events: Vec<_> =
            runtime.block_on(translate::translate(app.config.clone(), app.source.text()).collect());
        for event in events {
            let _ = app.update(Message::Translation(run, event));
        }
        println!(
            "Translation {:?}\n{}",
            start.elapsed(),
            app.translation.text()
        );
        assert_eq!(app.status, Status::Done);

        if let Ok(path) = std::env::var("SNAPSHOT") {
            let snapshot = simulator(&app).snapshot(&iced::Theme::Dark).unwrap();
            assert!(snapshot.matches_image(path).unwrap());
        }
    }
}
