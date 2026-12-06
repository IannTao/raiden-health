use std::collections::HashSet;

use bevy::prelude::*;
use bevy::text::FontCx;

/// Chinese font families commonly shipped with Windows, Linux distributions
/// and macOS. The first available family is selected; Parley additionally
/// performs per-glyph fallback if the chosen face misses a character.
const CJK_FAMILIES: &[&str] = &[
    "Microsoft YaHei",
    "Microsoft YaHei UI",
    "SimHei",
    "SimSun",
    "Noto Sans CJK SC",
    "Noto Sans SC",
    "Source Han Sans SC",
    "WenQuanYi Micro Hei",
    "PingFang SC",
];

/// Builds the font stack used by every UI text node.
///
/// This relies on Bevy's `system_font_discovery` feature (Parley reads the
/// operating system font database) instead of fetching a font at runtime,
/// which keeps the app fully offline.
pub fn ui_font() -> FontSource {
    let mut families: Vec<FontSource> = CJK_FAMILIES
        .iter()
        .map(|family| FontSource::family(*family))
        .collect();
    families.push(FontSource::sans_serif());
    FontSource::list(families)
}

/// Logs which CJK family was found. If none is available, the explicit
/// fallback list above is still used, and the warning makes the missing
/// system font visible in the console instead of silently showing tofu.
pub fn log_font_availability(mut font_cx: ResMut<FontCx>) {
    let available: HashSet<String> = font_cx
        .context
        .collection
        .family_names()
        .map(ToOwned::to_owned)
        .collect();

    match CJK_FAMILIES
        .iter()
        .find(|family| available.contains(**family))
    {
        Some(family) => info!("中文字体已就绪：{family}"),
        None => warn!(
            "未在系统中找到常用中文字体，回退到系统无衬线字体；\
             如界面出现方框，请安装微软雅黑、黑体或 Noto Sans CJK。"
        ),
    }
}
