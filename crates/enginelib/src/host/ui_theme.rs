// The look of the Dear ImGui windows: a flat dark grey with a blue accent, tight padding, translucent selection headers
// (the palette of MapStudio's dark theme, reimplemented).

use dear_imgui_rs::{sys, Context, StyleColor as C};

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
    use dear_imgui_rs::internal::RawWrapper;
    // SAFETY: the context's own style.
    load(unsafe { ctx.style_mut().raw_mut() });
}

/// The style the user made in the style editor (View > Style editor), over the defaults above.
fn file() -> Option<std::path::PathBuf> {
    Some(crate::config::support_dir()?.join("ui_style.txt"))
}

/// The style's sizes a file keeps (pairs are two numbers), by their Dear ImGui names.
macro_rules! sizes {
    ($m:ident) => {
        $m!(Alpha, 1); $m!(DisabledAlpha, 1); $m!(WindowPadding, 2); $m!(WindowRounding, 1); $m!(WindowBorderSize, 1);
        $m!(WindowMinSize, 2); $m!(WindowTitleAlign, 2); $m!(ChildRounding, 1); $m!(ChildBorderSize, 1);
        $m!(PopupRounding, 1); $m!(PopupBorderSize, 1); $m!(FramePadding, 2); $m!(FrameRounding, 1);
        $m!(FrameBorderSize, 1); $m!(ItemSpacing, 2); $m!(ItemInnerSpacing, 2); $m!(CellPadding, 2);
        $m!(IndentSpacing, 1); $m!(ScrollbarSize, 1); $m!(ScrollbarRounding, 1); $m!(GrabMinSize, 1);
        $m!(GrabRounding, 1); $m!(ImageBorderSize, 1); $m!(TabRounding, 1); $m!(TabBorderSize, 1);
        $m!(TabBarBorderSize, 1); $m!(TabBarOverlineSize, 1); $m!(TreeLinesSize, 1); $m!(TreeLinesRounding, 1);
        $m!(ButtonTextAlign, 2); $m!(SelectableTextAlign, 2); $m!(SeparatorTextBorderSize, 1);
        $m!(SeparatorTextAlign, 2); $m!(SeparatorTextPadding, 2); $m!(DockingSeparatorSize, 1);
    };
}

/// Writes the current style's sizes and colours to the file.
pub fn save(style: &sys::ImGuiStyle) -> std::io::Result<()> {
    let mut out = String::new();
    macro_rules! put {
        ($f:ident, 1) => { out += &format!("{} {}\n", stringify!($f), style.$f); };
        ($f:ident, 2) => { out += &format!("{} {} {}\n", stringify!($f), style.$f.x, style.$f.y); };
    }
    sizes!(put);
    for (i, c) in style.Colors.iter().enumerate() {
        // SAFETY: Dear ImGui's static name of a colour index below the count.
        let name = unsafe { std::ffi::CStr::from_ptr(sys::igGetStyleColorName(i as i32)) }.to_string_lossy();
        out += &format!("Color {name} {} {} {} {}\n", c.x, c.y, c.z, c.w);
    }
    std::fs::write(file().ok_or_else(|| std::io::Error::other("no support directory"))?, out)
}

/// Removes the saved style (the defaults return at the next start).
pub fn forget() {
    if let Some(f) = file() {
        let _ = std::fs::remove_file(f);
    }
}

fn load(style: &mut sys::ImGuiStyle) {
    let Some(text) = file().and_then(|f| std::fs::read_to_string(f).ok()) else { return };
    let names: Vec<String> = (0..style.Colors.len())
        // SAFETY: as in save.
        .map(|i| unsafe { std::ffi::CStr::from_ptr(sys::igGetStyleColorName(i as i32)) }.to_string_lossy().into_owned())
        .collect();
    for line in text.lines() {
        let mut w = line.split_whitespace();
        let Some(key) = w.next() else { continue };
        if key == "Color" {
            let Some(name) = w.next() else { continue };
            let v: Vec<f32> = w.filter_map(|x| x.parse().ok()).collect();
            if let (Some(i), &[r, g, b, a]) = (names.iter().position(|n| n == name), &v[..]) {
                style.Colors[i] = sys::ImVec4_c { x: r, y: g, z: b, w: a };
            }
            continue;
        }
        let v: Vec<f32> = w.filter_map(|x| x.parse().ok()).collect();
        macro_rules! get {
            ($f:ident, 1) => { if key == stringify!($f) { if let [x] = v[..] { style.$f = x; } } };
            ($f:ident, 2) => { if key == stringify!($f) { if let [x, y] = v[..] { style.$f = sys::ImVec2_c { x, y }; } } };
        }
        sizes!(get);
    }
}
