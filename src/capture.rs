use ashpd::{
    Error,
    desktop::{ResponseError, screenshot::Screenshot},
};

/// Opens the desktop screenshot UI and returns the image file contents, or
/// `None` if the user cancels.
pub async fn capture() -> Result<Option<Vec<u8>>, String> {
    let response = Screenshot::request()
        .interactive(true)
        .modal(true)
        .send()
        .await
        .and_then(|request| request.response());

    let screenshot = match response {
        Ok(screenshot) => screenshot,
        Err(Error::Response(ResponseError::Cancelled)) => return Ok(None),
        Err(e) => return Err(format!("Cannot open the screenshot UI: {e}")),
    };

    let path = url::Url::parse(screenshot.uri().as_str())
        .ok()
        .and_then(|url| url.to_file_path().ok())
        .ok_or_else(|| {
            format!(
                "Unexpected screenshot location: {}",
                screenshot.uri().as_str()
            )
        })?;

    let bytes = std::fs::read(&path)
        .map_err(|e| format!("Cannot read the screenshot {}: {e}", path.display()))?;
    // Delete only the file just captured. Failing to do so does not affect the
    // translation, but the user should know the file is still there.
    if let Err(e) = std::fs::remove_file(&path) {
        eprintln!(
            "The screenshot was not deleted and is still at {}: {e}",
            path.display()
        );
    }
    Ok(Some(bytes))
}
