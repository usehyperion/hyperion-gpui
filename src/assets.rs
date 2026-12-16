use std::borrow::Cow;

use anyhow::Result;
use gpui_kit::{AssetSource, SharedString};

// Icons we use that gpui-kit's default bundle leaves out
gpui_kit::assets::icon_assets!(ExtraIcons, [LogIn, Users]);

/// The app's own assets, falling back to the icons gpui-kit's components draw.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let bytes: &'static [u8] = match path {
            "logo.svg" => include_bytes!("../assets/logo.svg"),
            "icons/twitch.svg" => include_bytes!("../assets/icons/twitch.svg"),
            _ => match ExtraIcons.load(path)? {
                Some(bytes) => return Ok(Some(bytes)),
                None => return gpui_kit::assets::Assets.load(path),
            },
        };

        Ok(Some(Cow::Borrowed(bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}
