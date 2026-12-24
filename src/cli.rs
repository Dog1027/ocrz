use crate::config::Config;
use crate::translate::{self, Event};
use crate::{capture, ocr};
use iced::futures::StreamExt;
use std::io::Write;
use std::path::PathBuf;

/// Recognizes and translates an image, or an area of the screen if no image is
/// given, and prints the result.
///
/// The English text goes to stderr and the translation to stdout, so that the
/// translation can be piped on its own.
pub fn run(image: Option<PathBuf>) -> Result<(), String> {
    let config = Config::load()?;
    tokio::runtime::Runtime::new()
        .map_err(|e| format!("Cannot start: {e}"))?
        .block_on(recognize_and_translate(config, image))
}

async fn recognize_and_translate(config: Config, image: Option<PathBuf>) -> Result<(), String> {
    let image = match image {
        Some(path) => {
            std::fs::read(&path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?
        }
        None => match capture::capture().await? {
            Some(image) => image,
            // Canceled by the user.
            None => return Ok(()),
        },
    };

    let source = ocr::recognize(image).await?;
    if source.is_empty() {
        return Err("No text was found.".into());
    }
    eprintln!("{source}\n");

    let mut stdout = std::io::stdout();
    let mut events = std::pin::pin!(translate::translate(config, source));
    let mut outcome = Ok(());
    while let Some(event) = events.next().await {
        match event {
            Event::Text(text) => {
                // Stop quietly when the reader is gone, such as `| head`.
                if write!(stdout, "{text}")
                    .and_then(|()| stdout.flush())
                    .is_err()
                {
                    return Ok(());
                }
            }
            Event::Done { truncated: false } => {}
            Event::Done { truncated: true } => {
                outcome = Err("The text is too long and the translation is incomplete.".into());
            }
            Event::Failed(message) => outcome = Err(message),
        }
    }
    let _ = writeln!(stdout);
    outcome
}
