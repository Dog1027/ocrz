mod capture;
mod cli;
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
use std::process::ExitCode;
use std::time::Duration;

const FONT: Font = Font::with_name("Noto Sans CJK TC");

/// Identifies the source editor, to focus it when the window opens.
const SOURCE_ID: &str = "source";
const WINDOW_RADIUS: f32 = 14.0;
/// Width of the strip along each edge that resizes the window.
const EDGE: f32 = 6.0;
const BOX_RADIUS: f32 = 12.0;
const BUTTON_RADIUS: f32 = 9.0;

const USAGE: &str = "\
Usage: ocrz [--json | --gui [--no-capture]] [IMAGE]

Translates the English text in an area of the screen that you select, or in an
image file, and prints the result.

  IMAGE             Read this image file instead of the screen
  -j, --json        Print one JSON object to stdout, for scripts and LLMs
  -g, --gui         Show the result in a window
  -n, --no-capture  With --gui, open an empty window instead of selecting an area
  -h, --help        Show this help

Short options can be combined, as in -gn.

JSON output:
  {\"source\":\"Hello.\",\"translation\":\"...\",\"truncated\":false}
  {\"error\":{\"code\":\"no_text\",\"message\":\"No text was found.\"}}

  Error codes: canceled, capture_failed, internal, invalid_arguments,
  invalid_config, model_not_found, no_text, ocr_failed, server_unreachable,
  translation_failed, unreadable_image

Files:
  ~/.config/ocrz/config.toml  Settings (optional)
  ~/.cache/ocrz/              OCR models, downloaded when needed

Exit status: 0 success, 1 failure or incomplete translation, 2 wrong usage

Example:
  ocrz --json picture.png";

/// Where the window gets its first text from.
#[derive(Debug, Clone, PartialEq)]
enum Source {
    Screen,
    Image(PathBuf),
    /// Nowhere; it starts empty.
    Empty,
}

/// What to do at startup.
#[derive(Debug, PartialEq)]
enum Start {
    Cli { image: Option<PathBuf>, json: bool },
    Gui(Source),
    Help,
}

impl Start {
    fn parse(args: impl Iterator<Item = OsString>) -> Result<Self, String> {
        let mut gui = false;
        let mut json = false;
        let mut no_capture = false;
        let mut image = None;
        for arg in args {
            match arg.to_str() {
                Some(flag) if flag.starts_with('-') => {
                    for option in split_options(flag) {
                        match option.as_str() {
                            "-g" | "--gui" => gui = true,
                            "-j" | "--json" => json = true,
                            "-n" | "--no-capture" => no_capture = true,
                            "-h" | "--help" => return Ok(Self::Help),
                            _ => return Err(format!("Unknown option: {option}")),
                        }
                    }
                }
                _ if image.is_some() => {
                    return Err(format!("Unexpected argument: {}", arg.display()));
                }
                _ => image = Some(PathBuf::from(arg)),
            }
        }
        if gui && json {
            return Err("--json cannot be combined with --gui".into());
        }
        if no_capture && !gui {
            return Err("--no-capture requires --gui".into());
        }
        Ok(if gui {
            Self::Gui(match image {
                Some(path) => Source::Image(path),
                None if no_capture => Source::Empty,
                None => Source::Screen,
            })
        } else {
            Self::Cli { image, json }
        })
    }
}

/// Splits combined short options, such as `-gn` into `-g` and `-n`.
fn split_options(arg: &str) -> Vec<String> {
    match arg.strip_prefix('-') {
        Some(short) if !short.is_empty() && !short.starts_with('-') => {
            short.chars().map(|c| format!("-{c}")).collect()
        }
        _ => vec![arg.to_owned()],
    }
}

/// Whether JSON output was asked for, even if the command line is wrong.
fn wants_json(mut args: impl Iterator<Item = OsString>) -> bool {
    args.any(|arg| {
        arg.to_str().is_some_and(|arg| {
            split_options(arg)
                .iter()
                .any(|option| option == "-j" || option == "--json")
        })
    })
}

fn main() -> ExitCode {
    let source = match Start::parse(std::env::args_os().skip(1)) {
        Ok(Start::Gui(source)) => source,
        Ok(Start::Cli { image, json }) => {
            return cli::run(image, json);
        }
        Ok(Start::Help) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            if wants_json(std::env::args_os().skip(1)) {
                cli::print_error(&translate::Failure::new("invalid_arguments", e));
            } else {
                eprintln!("{e}\n\n{USAGE}");
            }
            return ExitCode::from(2);
        }
    };

    // A daemon keeps running without a window, which is needed while capturing.
    let result = iced::daemon(move || App::new(source.clone()), App::update, App::view)
        .title("OCR Translate")
        .subscription(App::subscription)
        .default_font(FONT)
        // The root container paints the whole window, including its rounded
        // corners, so the window itself is transparent and has no system frame.
        .style(|_, theme| iced::theme::Style {
            background_color: Color::TRANSPARENT,
            text_color: theme.palette().text,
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
    /// The open window; `None` while capturing the screen.
    window: Option<window::Id>,
    /// Remembered so that the window reopens at the same size.
    size: Size,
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
    Capture,
    Captured(Result<Option<Vec<u8>>, String>),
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
    Resized(Size),
    Closed(window::Id),
    Close,
}

impl App {
    /// When capturing the screen, the window opens only after the capture.
    fn new(source: Source) -> (Self, Task<Message>) {
        let mut app = Self {
            window: None,
            size: Size::new(520.0, 460.0),
            image: Vec::new(),
            source: text_editor::Content::new(),
            translation: text_editor::Content::new(),
            status: Status::Idle,
            run: 0,
            running: None,
        };
        let task = match source {
            Source::Screen => Task::perform(capture::capture(), Message::Captured),
            Source::Empty => app.open_window(),
            Source::Image(path) => {
                let task = match std::fs::read(&path) {
                    Ok(image) => {
                        app.image = image;
                        app.recognize()
                    }
                    Err(e) => {
                        app.status = Status::Failed {
                            message: format!("Cannot read {}: {e}", path.display()),
                            retry: Retry::Capture,
                        };
                        Task::none()
                    }
                };
                Task::batch([app.open_window(), task])
            }
        };
        (app, task)
    }

    fn open_window(&mut self) -> Task<Message> {
        let (id, open) = window::open(window::Settings {
            size: self.size,
            transparent: true,
            decorations: false,
            min_size: Some(Size::new(340.0, 300.0)),
            platform_specific: window::settings::PlatformSpecific {
                application_id: "ocrz".into(),
                ..Default::default()
            },
            ..Default::default()
        });
        self.window = Some(id);
        open.then(|_| iced::widget::operation::focus(SOURCE_ID))
    }

    /// Captures the screen after the window has been closed.
    fn capture() -> Task<Message> {
        let capture = async {
            // Let the closing animation finish, or the window ends up in the
            // picture.
            tokio::time::sleep(Duration::from_millis(300)).await;
            capture::capture().await
        };
        Task::perform(capture, Message::Captured)
    }

    fn recognize(&mut self) -> Task<Message> {
        self.running = None;
        self.run += 1;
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
        let config = match Config::load() {
            Ok(config) => config,
            Err(message) => {
                self.status = Status::Failed {
                    message,
                    retry: Retry::Translate,
                };
                return Task::none();
            }
        };
        self.status = Status::Translating;
        let run = self.run;
        let (task, handle) = Task::run(translate::translate(config, source), move |e| {
            Message::Translation(run, e)
        })
        .abortable();
        self.running = Some(handle.abort_on_drop());
        task
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Capture => {
                // Close the window so that it does not cover the screen. The
                // text stays here and is back when the window reopens.
                if let Some(id) = self.window.take() {
                    return Task::batch([window::close(id), Self::capture()]);
                }
            }
            Message::Captured(result) => {
                let task = match result {
                    Ok(Some(image)) => {
                        self.image = image;
                        self.recognize()
                    }
                    // Canceled: go back to how things were.
                    Ok(None) => Task::none(),
                    Err(message) => {
                        self.status = Status::Failed {
                            message,
                            retry: Retry::Capture,
                        };
                        Task::none()
                    }
                };
                return Task::batch([self.open_window(), task]);
            }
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
                translate::Event::Failed(translate::Failure { message, .. }) => {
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
            Message::Retry(Retry::Capture) => return self.update(Message::Capture),
            Message::Drag => {
                if let Some(id) = self.window {
                    return window::drag(id);
                }
            }
            Message::Resize(direction) => {
                if let Some(id) = self.window {
                    return window::drag_resize(id, direction);
                }
            }
            Message::Resized(size) => self.size = size,
            // Closed by the desktop, not by a capture, which clears `window` first.
            Message::Closed(id) if self.window == Some(id) => return iced::exit(),
            Message::Closed(_) => {}
            Message::Close => return iced::exit(),
        }
        Task::none()
    }

    fn subscription(&self) -> Subscription<Message> {
        iced::event::listen_with(|event, _status, window| match event {
            iced::Event::Window(window::Event::Resized(size)) => Some(Message::Resized(size)),
            iced::Event::Window(window::Event::Closed) => Some(Message::Closed(window)),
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

    fn view(&self, _window: window::Id) -> Element<'_, Message> {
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
                icon_button(icons::CAPTURE, (!busy).then_some(Message::Capture)),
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
    // Pasting would replace a selection. With one, the first move may only drop
    // it, so move twice to be sure to reach the end.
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
        let (mut app, _) = App::new(Source::Empty);
        app.status = status;
        app
    }

    fn simulator(app: &App) -> Simulator<'_, Message> {
        let settings = iced::Settings {
            default_font: FONT,
            ..Default::default()
        };
        Simulator::with_size(
            settings,
            Size::new(520.0, 460.0),
            app.view(window::Id::unique()),
        )
    }

    #[test]
    fn parses_arguments() {
        let parse = |args: &[&str]| Start::parse(args.iter().map(OsString::from));
        let image = || Some(PathBuf::from("a.png"));
        assert_eq!(
            parse(&[]),
            Ok(Start::Cli {
                image: None,
                json: false
            })
        );
        assert_eq!(
            parse(&["a.png"]),
            Ok(Start::Cli {
                image: image(),
                json: false
            })
        );
        let gui_image = || Ok(Start::Gui(Source::Image("a.png".into())));
        assert_eq!(parse(&["--gui"]), Ok(Start::Gui(Source::Screen)));
        assert_eq!(
            parse(&["--gui", "--no-capture"]),
            Ok(Start::Gui(Source::Empty))
        );
        assert_eq!(parse(&["--gui", "a.png"]), gui_image());
        assert_eq!(parse(&["a.png", "--gui"]), gui_image());
        assert!(parse(&["--no-capture"]).is_err());
        assert_eq!(parse(&["-g"]), Ok(Start::Gui(Source::Screen)));
        assert_eq!(parse(&["-g", "-n"]), Ok(Start::Gui(Source::Empty)));
        assert_eq!(parse(&["-gn"]), Ok(Start::Gui(Source::Empty)));
        assert_eq!(parse(&["-ng"]), Ok(Start::Gui(Source::Empty)));
        assert_eq!(parse(&["-h"]), Ok(Start::Help));
        assert_eq!(parse(&["-gx"]), Err("Unknown option: -x".into()));
        assert_eq!(parse(&["-"]), Err("Unknown option: -".into()));
        assert_eq!(parse(&["--gn"]), Err("Unknown option: --gn".into()));
        assert!(parse(&["-gj"]).is_err());
        assert_eq!(parse(&["--help"]), Ok(Start::Help));
        let json = Start::Cli {
            image: image(),
            json: true,
        };
        assert_eq!(parse(&["-j", "a.png"]), parse(&["--json", "a.png"]));
        assert_eq!(parse(&["--json", "a.png"]), Ok(json));
        assert!(parse(&["--json", "--gui"]).is_err());
        assert!(parse(&["--ocr"]).is_err());
        assert!(parse(&["a.png", "b.png"]).is_err());
    }

    #[test]
    fn json_is_detected_on_a_wrong_command_line() {
        let wants = |args: &[&str]| wants_json(args.iter().map(OsString::from));
        assert!(wants(&["--json", "--bad"]));
        assert!(wants(&["-gj"]));
        assert!(!wants(&["-g", "j.png", "--jso"]));
    }

    #[test]
    fn starts_empty_and_translates_typed_text() {
        let (mut app, _) = App::new(Source::Empty);
        assert!(app.window.is_some());
        assert_eq!(app.status, Status::Idle);
        app.source = text_editor::Content::with_text("Hello");
        let _ = app.update(Message::Translate);
        assert_eq!(app.status, Status::Translating);
    }

    #[test]
    fn opens_the_window_after_the_first_capture() {
        let (mut app, _) = App::new(Source::Screen);
        assert_eq!(app.window, None);
        let _ = app.update(Message::Captured(Ok(None)));
        assert!(app.window.is_some());
        assert_eq!(app.status, Status::Idle);
    }

    #[test]
    fn canceling_a_capture_keeps_the_text() {
        let mut app = app(Status::Done);
        app.source = text_editor::Content::with_text("kept");
        let window = app.window.unwrap();

        let _ = app.update(Message::Capture);
        assert_eq!(app.window, None);
        // The window closing for a capture must not end the program.
        assert_eq!(app.update(Message::Closed(window)).units(), 0);

        let _ = app.update(Message::Captured(Ok(None)));
        assert!(app.window.is_some_and(|id| id != window));
        assert_eq!(app.source.text(), "kept");
        assert_eq!(app.status, Status::Done);
    }

    #[test]
    fn capturing_starts_recognition() {
        let mut app = app(Status::Idle);
        let _ = app.update(Message::Capture);
        let _ = app.update(Message::Captured(Ok(Some(vec![1]))));
        assert!(app.window.is_some());
        assert_eq!(app.status, Status::Recognizing);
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
        assert!(matches!(messages_at(370.0, 30.0)[..], [Message::Capture]));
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

    /// The whole flow. Requires a running translation server:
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
        let events: Vec<_> = runtime
            .block_on(translate::translate(Config::load().unwrap(), app.source.text()).collect());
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
