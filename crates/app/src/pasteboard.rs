//! What ⌘V should paste: files copied in Finder (real paths, not the bare
//! names GPUI's clipboard returns), an image, or plain text.
use std::path::{Path, PathBuf};

use gpui::{App, ClipboardEntry, Image, ImageFormat};

pub enum Paste {
    Files(Vec<PathBuf>),
    Image(Image),
    Text(String),
}

/// At most this many files are offered at once.
const MAX_FILES: usize = 64;

pub fn read(cx: &App) -> Option<Paste> {
    let files = file_urls();
    if !files.is_empty() {
        return Some(Paste::Files(files));
    }
    let item = cx.read_from_clipboard()?;
    // Screenshots and copied images come without text.
    if let Some(image) = item.entries().iter().find_map(|entry| match entry {
        ClipboardEntry::Image(image) => Some(image.clone()),
        _ => None,
    }) {
        return Some(Paste::Image(image));
    }
    item.text().map(Paste::Text)
}

#[cfg(target_os = "macos")]
fn file_urls() -> Vec<PathBuf> {
    file_urls_in(&objc2_app_kit::NSPasteboard::generalPasteboard())
}

#[cfg(target_os = "macos")]
fn file_urls_in(board: &objc2_app_kit::NSPasteboard) -> Vec<PathBuf> {
    use objc2_foundation::{NSString, NSURL};

    let Some(items) = board.pasteboardItems() else {
        return vec![];
    };
    let file_url = NSString::from_str("public.file-url");
    items
        .iter()
        .filter_map(|item| item.stringForType(&file_url))
        // Finder writes file reference URLs (file:///.file/id=…); resolving
        // through NSURL turns them into ordinary paths.
        .filter_map(|text| NSURL::URLWithString(&text))
        .filter_map(|url| url.filePathURL()?.path())
        .map(|path| PathBuf::from(path.to_string()))
        .filter(|path| path.is_absolute() && path.exists())
        .take(MAX_FILES)
        .collect()
}

#[cfg(not(target_os = "macos"))]
fn file_urls() -> Vec<PathBuf> {
    vec![]
}

/// File extension for a clipboard image format.
pub fn extension(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Webp => "webp",
        ImageFormat::Gif => "gif",
        ImageFormat::Svg => "svg",
        ImageFormat::Bmp => "bmp",
        ImageFormat::Tiff => "tiff",
    }
}

/// Whether a file can be previewed as an image.
pub fn is_image(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(
            e.to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "svg"
        )
    })
}

/// Saves a pasted image privately (dir 0700, file 0600) under `dir` with a
/// unique name, so agents can be handed a path.
pub fn save_image(dir: &Path, image: &Image) -> std::io::Result<PathBuf> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};

    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let stamp = chrono_like_stamp();
    for n in 0..1000u32 {
        let suffix = if n == 0 {
            String::new()
        } else {
            format!("-{n}")
        };
        let path = dir.join(format!(
            "pasted-{stamp}{suffix}.{}",
            extension(image.format)
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(mut file) => {
                file.write_all(&image.bytes)?;
                return Ok(path);
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(std::io::Error::other(
        "no free file name for the pasted image",
    ))
}

/// Removes pasted images older than `max_age`. Best effort.
pub fn prune(dir: &Path, max_age: std::time::Duration) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|age| age > max_age));
        let ours = entry.file_name().to_string_lossy().starts_with("pasted-");
        if old && ours {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// `YYYYMMDD-HHMMSS` in UTC, without a date crate.
fn chrono_like_stamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (days, rem) = (secs / 86400, secs % 86400);
    // Civil-from-days (Howard Hinnant).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn saved_images_are_private_and_unique() {
        let dir = tempfile::tempdir().unwrap();
        let pasted = dir.path().join("pasted");
        let image = Image::from_bytes(ImageFormat::Png, vec![1, 2, 3]);
        let a = save_image(&pasted, &image).unwrap();
        let b = save_image(&pasted, &image).unwrap();
        assert_ne!(a, b);
        assert_eq!(std::fs::read(&a).unwrap(), vec![1, 2, 3]);
        assert_eq!(a.extension().unwrap(), "png");
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&a), 0o600);
        assert_eq!(mode(&pasted), 0o700);
        prune(&pasted, std::time::Duration::ZERO);
        std::thread::sleep(std::time::Duration::from_millis(10));
        prune(&pasted, std::time::Duration::ZERO);
        assert!(!a.exists());
    }

    /// Uses a private pasteboard: the user's clipboard is never touched.
    #[cfg(target_os = "macos")]
    #[test]
    fn reads_real_paths_from_file_urls() {
        use objc2_app_kit::NSPasteboard;
        use objc2_foundation::{NSString, NSURL};

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("My Shot.png");
        std::fs::write(&file, b"x").unwrap();
        let file = file.canonicalize().unwrap();
        let url = NSURL::fileURLWithPath(&NSString::from_str(file.to_str().unwrap()));
        let board = NSPasteboard::pasteboardWithUniqueName();
        board.clearContents();
        assert!(board.setString_forType(
            &url.absoluteString().unwrap(),
            &NSString::from_str("public.file-url")
        ));
        let paths: Vec<PathBuf> = file_urls_in(&board)
            .into_iter()
            .map(|p| p.canonicalize().unwrap())
            .collect();
        assert_eq!(paths, vec![file]);
    }

    #[test]
    fn image_detection_and_stamp() {
        assert!(is_image(Path::new("/a/B.PNG")));
        assert!(!is_image(Path::new("/a/notes.md")));
        assert_eq!(chrono_like_stamp().len(), 15);
    }
}
