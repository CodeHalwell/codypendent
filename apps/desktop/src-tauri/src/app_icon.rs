#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum AppIcon {
    Midnight,
    Ember,
    Petrol,
    Cobalt,
    Lilac,
    Mint,
    Rose,
    Graphite,
    Fold,
}

impl AppIcon {
    #[cfg(any(target_os = "macos", test))]
    fn png(&self) -> &'static [u8] {
        match self {
            Self::Midnight => include_bytes!("../icons/variants/midnight.png"),
            Self::Ember => include_bytes!("../icons/variants/ember.png"),
            Self::Petrol => include_bytes!("../icons/variants/petrol.png"),
            Self::Cobalt => include_bytes!("../icons/variants/cobalt.png"),
            Self::Lilac => include_bytes!("../icons/variants/lilac.png"),
            Self::Mint => include_bytes!("../icons/variants/mint.png"),
            Self::Rose => include_bytes!("../icons/variants/rose.png"),
            Self::Graphite => include_bytes!("../icons/variants/graphite.png"),
            Self::Fold => include_bytes!("../icons/variants/fold.png"),
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn apply(self) -> Result<(), String> {
        use objc2::{AllocAnyThread, MainThreadMarker};
        use objc2_app_kit::{NSApplication, NSImage};
        use objc2_foundation::NSData;

        let main = MainThreadMarker::new().ok_or("Dock icon requires the main thread")?;
        let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(self.png()))
            .ok_or("Could not decode the selected Dock icon")?;
        // SAFETY: AppKit receives a non-null retained image on the main thread.
        unsafe { NSApplication::sharedApplication(main).setApplicationIconImage(Some(&image)) };
        Ok(())
    }
}

#[tauri::command]
pub(crate) async fn set_app_icon<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    icon: AppIcon,
) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let (send, receive) = tokio::sync::oneshot::channel();
        let view = webview.clone();
        webview
            .run_on_main_thread(move || {
                let result =
                    crate::terminal::authorize(&view, &page_key).and_then(|_| icon.apply());
                let _ = send.send(result);
            })
            .map_err(|error| error.to_string())?;
        receive.await.map_err(|error| error.to_string())?
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = icon;
        crate::terminal::authorize(&webview, &page_key)
    }
}

#[cfg(test)]
mod tests {
    use super::AppIcon;

    #[test]
    fn midnight_is_the_packaged_default() {
        assert_eq!(AppIcon::Midnight.png(), include_bytes!("../icons/icon.png"));
    }

    #[test]
    fn accepts_only_bundled_choices() {
        for name in ["", "unknown", "../fold", "/tmp/logo.png", "data:image/png"] {
            assert!(serde_json::from_value::<AppIcon>(name.into()).is_err());
        }
        let mut seen = std::collections::HashSet::new();
        for name in [
            "midnight", "ember", "petrol", "cobalt", "lilac", "mint", "rose", "graphite", "fold",
        ] {
            let png = serde_json::from_value::<AppIcon>(name.into())
                .unwrap()
                .png();
            assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
            assert_eq!(&png[16..24], b"\x00\x00\x02\x00\x00\x00\x02\x00");
            assert!(seen.insert(png), "{name}");
        }
    }
}
