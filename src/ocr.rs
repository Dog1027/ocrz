use crate::config::models_dir;
use ocrs::{ImageSource, OcrEngine, OcrEngineParams, TextItem};
use std::path::{Path, PathBuf};

const MODEL_URL: &str = "https://ocrs-models.s3-accelerate.amazonaws.com";
const DETECTION: &str = "text-detection.onnx";
const RECOGNITION: &str = "text-recognition.onnx";

/// Recognizes English text in an image, downloading the models on first use.
pub async fn recognize(image: Vec<u8>) -> Result<String, String> {
    let detection = ensure_model(DETECTION).await?;
    let recognition = ensure_model(RECOGNITION).await?;
    tokio::task::spawn_blocking(move || run(&image, &detection, &recognition))
        .await
        .map_err(|e| format!("Text recognition was interrupted: {e}"))?
}

async fn ensure_model(name: &str) -> Result<PathBuf, String> {
    let dir = models_dir().ok_or("Cannot find the home directory to store the OCR models in.")?;
    let path = dir.join(name);
    if path.exists() {
        return Ok(path);
    }
    let fail = |e: &dyn std::fmt::Display| format!("Cannot download the OCR model {name}: {e}");

    let bytes = reqwest::get(format!("{MODEL_URL}/{name}"))
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| fail(&e))?
        .bytes()
        .await
        .map_err(|e| fail(&e))?;

    // Write to a temporary file and rename it, so an interrupted run never
    // leaves a broken model behind.
    let partial = path.with_extension(format!("part{}", std::process::id()));
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| fail(&e))?;
    tokio::fs::write(&partial, &bytes)
        .await
        .map_err(|e| fail(&e))?;
    tokio::fs::rename(&partial, &path)
        .await
        .map_err(|e| fail(&e))?;
    Ok(path)
}

fn run(image: &[u8], detection: &Path, recognition: &Path) -> Result<String, String> {
    let image = image::load_from_memory(image)
        .map_err(|e| format!("Cannot open the image: {e}"))?
        .into_rgb8();

    let load = |path: &Path| {
        rten::Model::load_file(path).map_err(|e| {
            format!(
                "Cannot load the model {}: {e}\nDelete the file and retry to download it again.",
                path.display()
            )
        })
    };
    let engine = OcrEngine::new(OcrEngineParams {
        detection_model: Some(load(detection)?),
        recognition_model: Some(load(recognition)?),
        ..Default::default()
    })
    .map_err(|e| format!("Cannot start text recognition: {e}"))?;

    let fail = |e: &dyn std::fmt::Display| format!("Text recognition failed: {e}");
    let source =
        ImageSource::from_bytes(image.as_raw(), image.dimensions()).map_err(|e| fail(&e))?;
    let input = engine.prepare_input(source).map_err(|e| fail(&e))?;
    let words = engine.detect_words(&input).map_err(|e| fail(&e))?;
    let lines = engine.find_text_lines(&input, &words);
    let lines: Vec<Line> = engine
        .recognize_text(&input, &lines)
        .map_err(|e| fail(&e))?
        .iter()
        .flatten()
        .filter(|line| !line.chars().is_empty())
        .map(|line| {
            let rect = line.bounding_rect();
            Line {
                text: line.to_string().trim().to_owned(),
                top: rect.top(),
                bottom: rect.bottom(),
            }
        })
        // Lines without letters or digits are usually misread icons or borders.
        .filter(|line| line.text.chars().any(char::is_alphanumeric))
        .collect();
    Ok(layout(&lines))
}

struct Line {
    text: String,
    top: i32,
    bottom: i32,
}

/// Puts each recognized line on its own line, with a blank line marking a new
/// paragraph wherever the spacing grows noticeably or the text jumps to another
/// column.
fn layout(lines: &[Line]) -> String {
    let center = |line: &Line| (line.top + line.bottom) as f32 / 2.0;
    let mut pitches: Vec<f32> = lines
        .windows(2)
        .map(|pair| center(&pair[1]) - center(&pair[0]))
        .filter(|pitch| *pitch > 0.0)
        .collect();
    pitches.sort_by(f32::total_cmp);
    let typical = pitches
        .get(pitches.len().saturating_sub(1) / 2)
        .copied()
        .unwrap_or(0.0);

    let mut out = String::new();
    for (i, line) in lines.iter().enumerate() {
        if let Some(previous) = i.checked_sub(1).map(|i| &lines[i]) {
            let pitch = center(line) - center(previous);
            let height = (previous.bottom - previous.top) as f32;
            let new_paragraph = pitch <= 0.0 || pitch > typical * 1.4 || pitch > height * 2.8;
            out.push_str(if new_paragraph { "\n\n" } else { "\n" });
        }
        out.push_str(&line.text);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, top: i32) -> Line {
        Line {
            text: text.into(),
            top,
            bottom: top + 20,
        }
    }

    #[test]
    fn larger_gap_starts_a_paragraph() {
        let lines = [
            line("a", 0),
            line("b", 30),
            line("c", 60),
            line("d", 120),
            line("e", 150),
        ];
        assert_eq!(layout(&lines), "a\nb\nc\n\nd\ne");
    }

    #[test]
    fn jumping_up_to_another_column_starts_a_paragraph() {
        assert_eq!(
            layout(&[line("a", 0), line("b", 30), line("c", 0)]),
            "a\nb\n\nc"
        );
    }

    #[test]
    fn handles_no_lines_and_two_lines() {
        assert_eq!(layout(&[]), "");
        assert_eq!(layout(&[line("a", 0), line("b", 30)]), "a\nb");
        assert_eq!(layout(&[line("a", 0), line("b", 90)]), "a\n\nb");
    }
}
