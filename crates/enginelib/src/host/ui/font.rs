// The font of the Dear ImGui windows and overlays: the host's UI font, with its Japanese font for what that one lacks
// (game data and the editor's labels are often Japanese).

use dear_imgui_rs as imgui;

#[cfg(target_vendor = "apple")]
const JAPANESE: &[&str] = &["/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc"];
#[cfg(windows)]
const JAPANESE: &[&str] = &[
    "C:\\Windows\\Fonts\\YuGothM.ttc",
    "C:\\Windows\\Fonts\\meiryo.ttc",
    "C:\\Windows\\Fonts\\msgothic.ttc",
];
#[cfg(not(any(windows, target_vendor = "apple")))]
const JAPANESE: &[&str] = &[];

/// Loads the first readable font of `paths` (else ImGui's own) at `points`.
pub fn load(ctx: &mut imgui::Context, paths: &[&str], points: f32) {
    let latin = paths
        .iter()
        .find_map(|p| imgui::StbTrueTypeFontData::from_file(p).ok())
        .map(imgui::FontSource::stb_truetype)
        .unwrap_or_else(imgui::FontSource::default_font);
    let japanese = JAPANESE.iter().find_map(|p| std::fs::read(p).ok());
    let mut sources = vec![latin];
    if let Some(data) = &japanese {
        // The validating loader takes no font collections, which the systems' Japanese fonts are.
        // SAFETY: a complete font file of the host system; add_font copies it.
        sources.push(unsafe { imgui::FontSource::ttf_data(data) });
    }
    ctx.font_atlas().add_font(&sources);
    ctx.style_mut().set_font_size_base(points);
    crate::host::ui::theme::apply(ctx);
}
