// Cards to browse things with: a grid of icon cards that turns into a list at its smallest size, a splitter between a
// window's side list and its grid, and name clipping.

use dear_imgui_rs::{ListClipper, StyleVar, Ui};

/// Card sizes of the size slider, and the size at and under which the grid is a list.
pub const MIN_ICON: f32 = 30.0;
pub const MAX_ICON: f32 = 150.0;
pub const DEFAULT_ICON: f32 = 70.0;
const LIST_AT: f32 = 32.0;
/// Height of a list row, and of the name line under a card.
const ROW: f32 = 22.0;
const NAME: f32 = 20.0;

/// Where a card sits, and how it is shown.
pub struct Card {
    pub min: [f32; 2],
    pub size: [f32; 2],
    /// Side of the picture (a square at the top of the card, or the left of a list row).
    pub icon: f32,
    pub list: bool,
}

/// A click in the grid: the card, and whether it was a double click.
pub struct Click {
    pub index: usize,
    pub double: bool,
}

/// `count` cards in rows that fill the width, clipped to what shows. `draw` paints a card over its selectable; `item` runs
/// right after the card's selectable (hover, drag sources, context menus, tooltips). A smallest `icon` makes one card per row.
pub fn grid(
    ui: &Ui,
    count: usize,
    icon: f32,
    selected: &dyn Fn(usize) -> bool,
    draw: &mut dyn FnMut(&Ui, usize, &Card),
    item: &mut dyn FnMut(&Ui, usize),
) -> Option<Click> {
    let list = icon <= LIST_AT;
    let width = ui.content_region_avail()[0];
    let (cell_w, cell_h) = if list { (width, ROW) } else { (icon + 14.0, icon + NAME + 4.0) };
    let cols = if list { 1 } else { ((width / cell_w) as usize).max(1) };
    let rows = count.div_ceil(cols);
    let mut click = None;
    let _tight = ui.push_style_var(StyleVar::ItemSpacing([0.0, 0.0]));
    let clipper = ListClipper::new(rows).items_height(cell_h).begin(ui);
    for r in clipper.iter() {
        let [x0, y0] = ui.cursor_screen_pos();
        for c in 0..cols {
            let i = r * cols + c;
            if i >= count {
                break;
            }
            let min = [x0 + c as f32 * cell_w, y0];
            ui.set_cursor_screen_pos(min);
            if ui.selectable_config(format!("##card{i}")).selected(selected(i)).allow_double_click(true).size([cell_w, cell_h]).build() {
                click = Some(Click { index: i, double: ui.is_mouse_double_clicked(dear_imgui_rs::MouseButton::Left) });
            }
            item(ui, i);
            draw(ui, i, &Card { min, size: [cell_w, cell_h], icon: if list { 18.0 } else { icon }, list });
        }
        ui.set_cursor_screen_pos([x0, y0]);
        ui.dummy([1.0, cell_h]);
    }
    click
}

/// Writes a card's name: under the picture centred (clipped with ".."), or after it in a list row.
pub fn name(ui: &Ui, card: &Card, text: &str, color: [f32; 4]) {
    let draw = ui.get_window_draw_list();
    let line = ui.text_line_height();
    if card.list {
        let at = [card.min[0] + card.icon + 8.0, card.min[1] + (card.size[1] - line) / 2.0];
        draw.add_text(at, color, text);
        return;
    }
    let room = card.size[0] - 6.0;
    let shown = clip(ui, text, room);
    let w = ui.calc_text_size(&shown)[0];
    let at = [card.min[0] + (card.size[0] - w) / 2.0, card.min[1] + card.icon + 4.0];
    draw.add_text(at, color, shown);
}

/// `text` shortened with ".." to fit `room` points.
pub fn clip(ui: &Ui, text: &str, room: f32) -> String {
    if ui.calc_text_size(text)[0] <= room {
        return text.to_string();
    }
    let mut cut: Vec<char> = text.chars().collect();
    while !cut.is_empty() {
        cut.pop();
        let s: String = cut.iter().collect::<String>() + "..";
        if ui.calc_text_size(&s)[0] <= room {
            return s;
        }
    }
    String::new()
}

/// The size slider and what is behind it, as a popup of an icon button.
pub fn size_popup(ui: &Ui, icon: &mut f32) {
    if ui.button("Size") {
        ui.open_popup("##card_size");
    }
    if let Some(_p) = ui.begin_popup("##card_size") {
        ui.set_next_item_width(140.0);
        ui.slider_config("##card_size_slider", MIN_ICON, MAX_ICON).build(icon);
        ui.text_disabled("smallest: a list");
    }
}

/// A splitter between two panes side by side: drag to change `width` (the left pane's). Call between their child windows.
pub fn splitter(ui: &Ui, width: &mut f32, height: f32) {
    ui.same_line_with_spacing(0.0, 0.0);
    ui.invisible_button("##split", [6.0, height]);
    let (min, max) = (ui.item_rect_min(), ui.item_rect_max());
    let active = ui.is_item_active();
    if ui.is_item_hovered() || active {
        ui.set_mouse_cursor(Some(dear_imgui_rs::MouseCursor::ResizeEW));
    }
    if active {
        *width = (*width + ui.io().mouse_delta()[0]).clamp(90.0, 420.0);
    }
    let mid = (min[0] + max[0]) / 2.0;
    let color = if active { [0.53, 0.54, 0.54, 1.0] } else { [0.0, 0.0, 0.0, 0.5] };
    ui.get_window_draw_list().add_line([mid, min[1]], [mid, max[1]], color).build();
    ui.same_line_with_spacing(0.0, 0.0);
}

/// A mark in the corner of a card: what it stands for was changed.
pub fn changed_mark(ui: &Ui, card: &Card) {
    let c = [card.min[0] + if card.list { card.icon - 2.0 } else { card.size[0] - 8.0 }, card.min[1] + 6.0];
    ui.get_window_draw_list().add_circle(c, 3.5, [0.95, 0.55, 0.15, 1.0]).filled(true).build();
}
