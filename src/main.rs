mod capture;
mod cli;
mod config;
#[cfg(feature = "gui")]
mod gui;
mod ocr;
mod translate;

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

/// The help text, without the window options in a build that has no window.
fn usage() -> String {
    let (modes, gui_options, combining) = if cfg!(feature = "gui") {
        (
            "[--json | --gui [--no-capture]]",
            "  -g, --gui         Show the result in a window
  -n, --no-capture  With --gui, open an empty window instead of selecting an area\n",
            "\nShort options can be combined, as in -gn.\n",
        )
    } else {
        ("[--json]", "", "")
    };
    format!(
        "\
Usage: ocrz {modes} [IMAGE]

Translates the English text in an area of the screen that you select, or in an
image file, and prints the result.

  IMAGE             Read this image file instead of the screen
  -j, --json        Print one JSON object to stdout, for scripts and LLMs
{gui_options}  -h, --help        Show this help
{combining}
JSON output:
  {{\"source\":\"Hello.\",\"translation\":\"...\",\"truncated\":false}}
  {{\"error\":{{\"code\":\"no_text\",\"message\":\"No text was found.\"}}}}

  Error codes: canceled, capture_failed, internal, invalid_arguments,
  invalid_config, model_not_found, no_text, ocr_failed, server_unreachable,
  translation_failed, unreadable_image

Files:
  ~/.config/ocrz/config.toml  Settings (optional)
  ~/.cache/ocrz/              OCR models, downloaded when needed

Exit status: 0 success, 1 failure or incomplete translation, 2 wrong usage

Example:
  ocrz --json picture.png"
    )
}

/// What to do at startup.
#[derive(Debug, PartialEq)]
enum Start {
    Cli {
        image: Option<PathBuf>,
        json: bool,
    },
    #[cfg(feature = "gui")]
    Gui(gui::Source),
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
        if (gui || no_capture) && !cfg!(feature = "gui") {
            return Err("This ocrz was built without the window".into());
        }
        if gui && json {
            return Err("--json cannot be combined with --gui".into());
        }
        if no_capture && !gui {
            return Err("--no-capture requires --gui".into());
        }
        #[cfg(feature = "gui")]
        if gui {
            return Ok(Self::Gui(match image {
                Some(path) => gui::Source::Image(path),
                None if no_capture => gui::Source::Empty,
                None => gui::Source::Screen,
            }));
        }
        Ok(Self::Cli { image, json })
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
    match Start::parse(std::env::args_os().skip(1)) {
        #[cfg(feature = "gui")]
        Ok(Start::Gui(source)) => gui::run(source),
        Ok(Start::Cli { image, json }) => cli::run(image, json),
        Ok(Start::Help) => {
            println!("{}", usage());
            ExitCode::SUCCESS
        }
        Err(e) => {
            if wants_json(std::env::args_os().skip(1)) {
                cli::print_error(&translate::Failure::new("invalid_arguments", e));
            } else {
                eprintln!("{e}\n\n{}", usage());
            }
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Start, String> {
        Start::parse(args.iter().map(OsString::from))
    }

    #[test]
    fn parses_arguments() {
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
        assert_eq!(parse(&["-h"]), Ok(Start::Help));
        assert_eq!(parse(&["-gx"]), Err("Unknown option: -x".into()));
        assert_eq!(parse(&["-"]), Err("Unknown option: -".into()));
        assert_eq!(parse(&["--gn"]), Err("Unknown option: --gn".into()));
        assert_eq!(parse(&["--help"]), Ok(Start::Help));
        let json = Start::Cli {
            image: image(),
            json: true,
        };
        assert_eq!(parse(&["-j", "a.png"]), parse(&["--json", "a.png"]));
        assert_eq!(parse(&["--json", "a.png"]), Ok(json));
        assert!(parse(&["--ocr"]).is_err());
        assert!(parse(&["a.png", "b.png"]).is_err());
    }

    #[test]
    #[cfg(feature = "gui")]
    fn parses_window_arguments() {
        use gui::Source;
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
        assert!(parse(&["-gj"]).is_err());
        assert!(parse(&["--json", "--gui"]).is_err());
    }

    #[test]
    #[cfg(not(feature = "gui"))]
    fn window_arguments_need_the_window() {
        for args in [&["--gui"][..], &["-n"], &["-gn", "a.png"]] {
            assert!(parse(args).unwrap_err().contains("without the window"));
        }
        assert!(!usage().contains("--gui"));
    }

    #[test]
    fn json_is_detected_on_a_wrong_command_line() {
        let wants = |args: &[&str]| wants_json(args.iter().map(OsString::from));
        assert!(wants(&["--json", "--bad"]));
        assert!(wants(&["-gj"]));
        assert!(!wants(&["-g", "j.png", "--jso"]));
    }
}
