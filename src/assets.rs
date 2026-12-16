use std::borrow::Cow;

use anyhow::Result;
use gpui_kit::{AssetSource, SharedString};

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let bytes: &'static [u8] = match path {
            "logo.svg" => include_bytes!("../assets/logo.svg"),
            "icons/twitch.svg" => include_bytes!("../assets/icons/twitch.svg"),
            _ => return Ok(None),
        };

        Ok(Some(Cow::Borrowed(bytes)))
    }

    fn list(&self, _: &str) -> Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}
