use crate::config::Config;
use crate::translate::{self, Event, Failure};
use crate::{capture, ocr};
use iced::futures::StreamExt;
use serde_json::{Value, json};
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

/// Recognizes and translates an image, or an area of the screen if no image is
/// given, and prints the result.
///
/// As text, the English goes to stderr and the translation to stdout as it
/// arrives, so that the translation can be piped on its own. As JSON, a single
/// object goes to stdout, for errors too.
pub fn run(image: Option<PathBuf>, json: bool) -> ExitCode {
    let result = tokio::runtime::Runtime::new()
        .map_err(|e| Failure::new("internal", format!("Cannot start: {e}")))
        .and_then(|runtime| runtime.block_on(recognize_and_translate(image, json)));

    match result {
        Ok(output) => {
            if json {
                print_line(&output.to_json());
            }
            if !output.truncated {
                return ExitCode::SUCCESS;
            }
            if !json {
                eprintln!("The text is too long and the translation is incomplete.");
            }
            ExitCode::FAILURE
        }
        Err(e) if json => {
            print_error(&e);
            ExitCode::FAILURE
        }
        // The user knows that they canceled.
        Err(e) if e.code == CANCELED => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{}", e.message);
            ExitCode::FAILURE
        }
    }
}

const CANCELED: &str = "canceled";

#[derive(Debug)]
struct Output {
    source: String,
    translation: String,
    truncated: bool,
}

impl Output {
    fn to_json(&self) -> Value {
        json!({
            "source": self.source,
            "translation": self.translation.trim(),
            "truncated": self.truncated,
        })
    }
}

pub fn print_error(error: &Failure) {
    print_line(&json!({ "error": { "code": error.code, "message": error.message } }));
}

fn print_line(value: &Value) {
    // Nothing useful can be done when the reader is gone.
    let _ = writeln!(std::io::stdout(), "{value}");
}

async fn recognize_and_translate(image: Option<PathBuf>, json: bool) -> Result<Output, Failure> {
    let config = Config::load().map_err(|e| Failure::new("invalid_config", e))?;
    let image = match image {
        Some(path) => std::fs::read(&path).map_err(|e| {
            Failure::new(
                "unreadable_image",
                format!("Cannot read {}: {e}", path.display()),
            )
        })?,
        None => capture::capture()
            .await
            .map_err(|e| Failure::new("capture_failed", e))?
            .ok_or_else(|| Failure::new(CANCELED, "The screen capture was canceled."))?,
    };

    let source = ocr::recognize(image)
        .await
        .map_err(|e| Failure::new("ocr_failed", e))?;
    if source.is_empty() {
        return Err(Failure::new("no_text", "No text was found."));
    }
    if !json {
        eprintln!("{source}\n");
    }

    let mut output = Output {
        source: source.clone(),
        translation: String::new(),
        truncated: false,
    };
    let mut stdout = std::io::stdout();
    let mut events = std::pin::pin!(translate::translate(config, source));
    while let Some(event) = events.next().await {
        match event {
            Event::Text(text) => {
                output.translation.push_str(&text);
                // Stop quietly when the reader is gone, such as `| head`.
                if !json
                    && write!(stdout, "{text}")
                        .and_then(|()| stdout.flush())
                        .is_err()
                {
                    return Ok(output);
                }
            }
            Event::Done { truncated } => output.truncated = truncated,
            Event::Failed(failure) => {
                if !json && !output.translation.is_empty() {
                    let _ = writeln!(stdout);
                }
                return Err(failure);
            }
        }
    }
    if !json {
        let _ = writeln!(stdout);
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_is_one_line_with_stable_fields() {
        let output = Output {
            source: "a\n\"b\"".into(),
            translation: " c\n".into(),
            truncated: false,
        };
        assert_eq!(
            output.to_json().to_string(),
            r#"{"source":"a\n\"b\"","translation":"c","truncated":false}"#
        );
    }
}
