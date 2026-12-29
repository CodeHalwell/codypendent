use anyhow::{ensure, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use std::{io::Read, path::Path};

const MAX_BYTES: u64 = 16 * 1024 * 1024;

#[derive(serde::Serialize)]
pub(crate) struct Media {
    mime: &'static str,
    encoded: String,
    pages: u32,
}

#[tauri::command]
pub(crate) async fn workspace_media<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    repository: String,
    path: String,
    page: u32,
) -> Result<Media, String> {
    crate::studio::panels::authorize_read(&webview, &page_key)?;
    super::roots::editor(repository, move |root| preview(root, &path, page)).await
}

fn preview(root: &Path, path: &str, page: u32) -> Result<Media> {
    let file = super::regular_file(root, path)?;
    ensure!(
        file.metadata()?.len() <= MAX_BYTES,
        "Media preview limit is 16 MB"
    );
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= MAX_BYTES as usize,
        "Media preview limit is 16 MB"
    );
    let ext = path
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "pdf" if bytes.starts_with(b"%PDF-") => pdf(&bytes, page),
        _ => Ok(Media {
            mime: raster_type(&ext, &bytes)?,
            encoded: STANDARD.encode(bytes),
            pages: 1,
        }),
    }
}

fn raster_type(ext: &str, bytes: &[u8]) -> Result<&'static str> {
    Ok(match ext {
        "png" if bytes.starts_with(b"\x89PNG\r\n\x1a\n") => "image/png",
        "jpg" | "jpeg" if bytes.starts_with(b"\xff\xd8\xff") => "image/jpeg",
        "gif" if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") => "image/gif",
        "webp" if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") => "image/webp",
        _ => anyhow::bail!("Unsupported or mismatched media type"),
    })
}

#[cfg(target_os = "macos")]
fn pdf(bytes: &[u8], page: u32) -> Result<Media> {
    use std::ffi::{c_char, CStr};
    extern "C" {
        fn cody_pdf_preview(
            bytes: *const u8,
            length: usize,
            page: u32,
            pages: *mut u32,
        ) -> *mut c_char;
        fn cody_pdf_release(encoded: *mut c_char);
    }
    let mut pages = 0;
    // SAFETY: the synchronous renderer borrows the bytes only until it returns.
    // It returns a fresh NUL-terminated base64 string or null on failure.
    let encoded = unsafe {
        let ptr = cody_pdf_preview(bytes.as_ptr(), bytes.len(), page, &mut pages);
        ensure!(
            !ptr.is_null(),
            "Cannot render this PDF page. Check the page number and encryption."
        );
        let text = CStr::from_ptr(ptr).to_string_lossy().into_owned();
        cody_pdf_release(ptr);
        text
    };
    Ok(Media {
        mime: "image/png",
        encoded,
        pages,
    })
}

#[cfg(not(target_os = "macos"))]
fn pdf(_: &[u8], _: u32) -> Result<Media> {
    anyhow::bail!("PDF preview currently requires macOS")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raster_preview_rejects_active_and_mislabeled_content() {
        assert!(raster_type("png", b"<svg/>").is_err());
        assert!(raster_type("svg", b"<svg/>").is_err());
        assert!(raster_type("gif", b"%PDF-1").is_err());
        assert_eq!(raster_type("webp", b"RIFF1234WEBP").unwrap(), "image/webp");
    }
}
