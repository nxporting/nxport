// The look of the Dear ImGui windows: a flat dark grey with a blue accent, tight padding, translucent selection headers
// (the palette of MapStudio's dark theme, reimplemented).

use dear_imgui_rs::{Context, StyleColor as C};

pub fn apply(ctx: &mut Context) {
    let style = ctx.style_mut();
    style.set_window_padding([4.0, 4.0]);
    style.set_item_spacing([6.0, 3.0]);
    style.set_tab_rounding(0.0);
    for (slot, color) in [
        (C::Text, [1.0, 1.0, 1.0, 1.0]),
        (C::WindowBg, [0.17, 0.17, 0.17, 0.94]),
        (C::ChildBg, [0.3, 0.3, 0.3, 0.0]),
        (C::Border, [0.0, 0.0, 0.0, 0.5]),
        (C::PopupBg, [0.2, 0.2, 0.2, 0.94]),
        (C::FrameBg, [0.09, 0.09, 0.09, 0.4]),
        (C::FrameBgHovered, [0.14, 0.14, 0.14, 0.6]),
        (C::FrameBgActive, [0.42, 0.42, 0.42, 0.67]),
        (C::TitleBg, [0.147, 0.147, 0.147, 1.0]),
        (C::TitleBgActive, [0.13, 0.13, 0.13, 1.0]),
        (C::MenuBarBg, [0.17, 0.17, 0.17, 1.0]),
        (C::CheckMark, [0.37, 0.53, 0.71, 1.0]),
        (C::Button, [0.24, 0.24, 0.24, 1.0]),
        (C::ButtonHovered, [0.33, 0.33, 0.33, 1.0]),
        (C::ButtonActive, [0.53, 0.54, 0.54, 1.0]),
        (C::Header, [0.37, 0.37, 0.37, 0.31]),
        (C::HeaderHovered, [0.46, 0.46, 0.46, 0.8]),
        (C::HeaderActive, [0.25, 0.25, 0.25, 1.0]),
        (C::Separator, [0.21, 0.21, 0.21, 1.0]),
        (C::SeparatorHovered, [0.82, 0.82, 0.82, 0.78]),
        (C::SeparatorActive, [0.53, 0.53, 0.53, 1.0]),
        (C::Tab, [0.16, 0.16, 0.16, 0.86]),
        (C::TabHovered, [0.22, 0.22, 0.22, 0.8]),
        (C::TabSelected, [0.27, 0.27, 0.27, 1.0]),
        (C::TabDimmed, [0.12, 0.12, 0.12, 0.98]),
        (C::TabDimmedSelected, [0.31, 0.31, 0.31, 1.0]),
        (C::DockingPreview, [0.34, 0.34, 0.34, 0.7]),
        (C::TextSelectedBg, [0.24, 0.45, 0.68, 0.35]),
    ] {
        style.set_color(slot, color);
    }
}
