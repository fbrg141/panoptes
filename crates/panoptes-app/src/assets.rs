//! Asset source: the app's icons (`design_assets.rs`), then the component
//! library's own assets.

use std::borrow::Cow;

use gpui_kit::*;

mod generated {
    include!("design_assets.rs");
}

pub use generated::ICONS;

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(name) = path
            .strip_prefix("icons/")
            .and_then(|p| p.strip_suffix(".svg"))
            && let Some((_, svg)) = ICONS.iter().find(|(n, _)| *n == name)
        {
            return Ok(Some(Cow::Borrowed(svg.as_bytes())));
        }
        gpui_kit::assets::AllAssets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut list: Vec<SharedString> = ICONS
            .iter()
            .map(|(name, _)| SharedString::from(format!("icons/{name}.svg")))
            .filter(|p| p.starts_with(path))
            .collect();
        list.extend(gpui_kit::assets::AllAssets.list(path)?);
        Ok(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn serves_the_icons_the_app_uses() {
        for name in ["check", "plus"] {
            let svg = Assets.load(&format!("icons/{name}.svg")).unwrap();
            assert!(svg.is_some(), "missing icon {name}");
        }
    }
}
