use crate::config::Config;
use futures::{SinkExt, Stream, StreamExt, channel::mpsc, stream};
use serde::Deserialize;
use std::time::Duration;

#[derive(Debug, Clone)]
pub enum Event {
    Text(String),
    /// `truncated`: the model hit its length limit, so the text is incomplete.
    Done {
        truncated: bool,
    },
    Failed(Failure),
}

/// An error with a code that programs can rely on.
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub code: &'static str,
    pub message: String,
}

impl Failure {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self::new("translation_failed", message)
    }
}

/// Joins wrapped lines within a paragraph. Only blank lines separate paragraphs.
fn join_lines(text: &str) -> String {
    let mut paragraphs: Vec<String> = vec![String::new()];
    for line in text.lines().map(str::trim) {
        let current = paragraphs
            .last_mut()
            .expect("there is always one paragraph");
        if line.is_empty() {
            if !current.is_empty() {
                paragraphs.push(String::new());
            }
            continue;
        }
        if !current.is_empty() && !current.ends_with('-') {
            current.push(' ');
        }
        current.push_str(line);
    }
    paragraphs.retain(|p| !p.is_empty());
    paragraphs.join("\n\n")
}

/// Translates text, emitting each piece as it arrives.
pub fn translate(config: Config, source: String) -> impl Stream<Item = Event> {
    let (mut output, events) = mpsc::channel(32);
    let work = async move {
        let last = match request(&config, &source, &mut output).await {
            Ok(truncated) => Event::Done { truncated },
            Err(e) => Event::Failed(e),
        };
        let _ = output.send(last).await;
    };
    // Polling the stream also drives the request, so dropping it cancels both.
    let work = stream::once(work).filter_map(async |()| None);
    stream::select(events, work)
}

async fn request(
    config: &Config,
    source: &str,
    output: &mut mpsc::Sender<Event>,
) -> Result<bool, Failure> {
    // Bypass the system proxy so that local text is not sent elsewhere.
    let client = reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(5))
        .read_timeout(Duration::from_secs(180))
        .build()
        .map_err(|e| format!("Cannot create the HTTP client: {e}"))?;

    let prompt = format!(
        "Translate from English to {}. Output only the translation:\n\n{}",
        config.target_language,
        join_lines(source)
    );
    let mut response = client
        .post(format!(
            "{}/chat/completions",
            config.base_url.trim_end_matches('/')
        ))
        .json(&serde_json::json!({
            "model": config.model,
            "messages": [{ "role": "user", "content": prompt }],
            "temperature": 0,
            "max_tokens": 4096,
            "stream": true,
        }))
        .send()
        .await
        .map_err(|e| {
            if e.is_connect() {
                Failure::new(
                    "server_unreachable",
                    format!(
                        "Cannot connect to the translation server ({}). Make sure it is running.",
                        config.base_url
                    ),
                )
            } else {
                format!("The translation server did not respond properly: {e}").into()
            }
        })?;

    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        let error = serde_json::from_str::<Chunk>(&body)
            .ok()
            .and_then(|chunk| chunk.error);
        // Without an API error in the body, a 404 means a wrong address instead.
        let code = if status == reqwest::StatusCode::NOT_FOUND && error.is_some() {
            "model_not_found"
        } else {
            "translation_failed"
        };
        let message = error.map_or(body, |error| error.message);
        return Err(Failure::new(
            code,
            format!("The translation server returned an error ({status}): {message}"),
        ));
    }

    // Parse whole lines only, so a multi-byte character split across two
    // network chunks is not corrupted.
    let mut buffer: Vec<u8> = Vec::new();
    while let Some(bytes) = response
        .chunk()
        .await
        .map_err(|e| format!("Translation was interrupted: {e}"))?
    {
        buffer.extend_from_slice(&bytes);
        while let Some(end) = buffer.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buffer.drain(..=end).collect();
            let Some(chunk) = parse_line(&line)? else {
                continue;
            };
            if let Some(text) = chunk.text.filter(|text| !text.is_empty()) {
                let _ = output.send(Event::Text(text)).await;
            }
            if let Some(reason) = chunk.finish_reason {
                return Ok(reason == "length");
            }
        }
    }
    Err(
        "The translation server closed the connection before the translation finished."
            .to_owned()
            .into(),
    )
}

#[derive(Deserialize)]
struct Chunk {
    #[serde(default)]
    choices: Vec<Choice>,
    error: Option<ApiError>,
}

#[derive(Deserialize)]
struct Choice {
    #[serde(default)]
    delta: Delta,
    finish_reason: Option<String>,
}

#[derive(Default, Deserialize)]
struct Delta {
    content: Option<String>,
}

#[derive(Deserialize)]
struct ApiError {
    message: String,
}

#[derive(Debug, PartialEq)]
struct Piece {
    text: Option<String>,
    finish_reason: Option<String>,
}

fn parse_line(line: &[u8]) -> Result<Option<Piece>, String> {
    let line = String::from_utf8_lossy(line);
    let Some(data) = line.trim().strip_prefix("data:").map(str::trim) else {
        return Ok(None);
    };
    if data == "[DONE]" {
        return Ok(None);
    }
    let chunk: Chunk = serde_json::from_str(data)
        .map_err(|e| format!("Unexpected response from the translation server: {e}"))?;
    if let Some(error) = chunk.error {
        return Err(format!(
            "The translation server returned an error: {}",
            error.message
        ));
    }
    Ok(chunk.choices.into_iter().next().map(|choice| Piece {
        text: choice.delta.content,
        finish_reason: choice.finish_reason,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_lines_within_paragraphs() {
        assert_eq!(
            join_lines("The quick\nfox.\n\n\nread-\nonly\n"),
            "The quick fox.\n\nread-only"
        );
        assert_eq!(join_lines(" \n\n"), "");
    }

    #[test]
    fn parses_stream_lines() {
        let piece = parse_line(
            "data: {\"choices\":[{\"delta\":{\"content\":\"café\"},\"finish_reason\":null}]}\n"
                .as_bytes(),
        );
        assert_eq!(
            piece,
            Ok(Some(Piece {
                text: Some("café".into()),
                finish_reason: None
            }))
        );
        let end = parse_line(
            b"data: {\"choices\":[{\"delta\":{\"content\":null},\"finish_reason\":\"stop\"}]}",
        );
        assert_eq!(
            end,
            Ok(Some(Piece {
                text: None,
                finish_reason: Some("stop".into())
            }))
        );
        assert_eq!(parse_line(b"data: [DONE]"), Ok(None));
        assert_eq!(parse_line(b"\n"), Ok(None));
        assert!(
            parse_line(b"data: {\"error\":{\"message\":\"boom\"}}")
                .unwrap_err()
                .contains("boom")
        );
    }

    fn collect(config: Config, source: &str) -> Vec<Event> {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(translate(config, source.into()).collect())
    }

    #[test]
    fn unreachable_server_is_explained() {
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".into(),
            ..Config::default()
        };
        let events = collect(config, "hi");
        assert!(
            matches!(&events[..], [Event::Failed(e)] if e.code == "server_unreachable"),
            "{events:?}"
        );
    }

    /// Requires a running translation server: cargo test --release -- --ignored
    #[test]
    #[ignore]
    fn live_translation_and_missing_model() {
        let events = collect(Config::default(), "The disk is\nalmost full.");
        let text: String = events
            .iter()
            .filter_map(|e| {
                if let Event::Text(t) = e {
                    Some(t.as_str())
                } else {
                    None
                }
            })
            .collect();
        println!("{text}");
        assert!(
            text.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)),
            "{events:?}"
        );
        assert!(matches!(
            events.last(),
            Some(Event::Done { truncated: false })
        ));

        let events = collect(
            Config {
                model: "nope:1b".into(),
                ..Config::default()
            },
            "hi",
        );
        assert!(
            matches!(&events[..], [Event::Failed(e)] if e.code == "model_not_found" && e.message.contains("nope:1b")),
            "{events:?}"
        );
    }
}
