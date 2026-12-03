//! Apply the official icon even when Telar runs as a bare Cargo executable.

#[cfg(any(target_os = "macos", test))]
const ICON: &[u8] = include_bytes!("../../../assets/Telar.icns");

#[cfg(target_os = "macos")]
pub fn install() -> anyhow::Result<()> {
    use anyhow::Context as _;
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    let main_thread =
        MainThreadMarker::new().context("app icon must be installed on the main thread")?;
    let data = NSData::with_bytes(ICON);
    let image = NSImage::initWithData(NSImage::alloc(), &data)
        .context("could not decode the embedded Telar icon")?;
    let app = NSApplication::sharedApplication(main_thread);
    // SAFETY: AppKit is initialized and this call runs on the main thread,
    // enforced above. Pass a non-null, valid retained NSImage; NSApplication
    // retains the icon after the setter returns. No raw pointers escape.
    unsafe { app.setApplicationIconImage(Some(&image)) };
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn install() -> anyhow::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::ICON;

    #[test]
    fn embedded_icon_is_a_complete_icns_container() {
        assert_eq!(&ICON[..4], b"icns");
        assert_eq!(
            u32::from_be_bytes(ICON[4..8].try_into().unwrap()) as usize,
            ICON.len()
        );
        let mut offset = 8;
        let mut entries = 0;
        while offset < ICON.len() {
            assert!(offset + 8 <= ICON.len());
            let length =
                u32::from_be_bytes(ICON[offset + 4..offset + 8].try_into().unwrap()) as usize;
            assert!(length > 8 && offset + length <= ICON.len());
            offset += length;
            entries += 1;
        }
        assert_eq!(offset, ICON.len());
        assert!(
            entries >= 7,
            "icon should include small and Retina representations"
        );
    }
}
