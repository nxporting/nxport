// The look of the Dear ImGui windows: the built-in style (ui_style.txt), then the one the user kept in the style editor.

use dear_imgui_rs::{sys, Context};

/// The built-in style (the same format the style editor keeps).
const DEFAULT: &str = include_str!("ui_style.txt");

pub fn apply(ctx: &mut Context) {
    use dear_imgui_rs::internal::RawWrapper;
    // SAFETY: the context's own style.
    let style = unsafe { ctx.style_mut().raw_mut() };
    load(style, DEFAULT);
    if let Some(text) = file().and_then(|f| std::fs::read_to_string(f).ok()) {
        load(style, &text);
    }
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

/// Removes the user's kept style (the built-in one returns at the next start).
pub fn forget() {
    if let Some(f) = file() {
        let _ = std::fs::remove_file(f);
    }
}

fn load(style: &mut sys::ImGuiStyle, text: &str) {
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
