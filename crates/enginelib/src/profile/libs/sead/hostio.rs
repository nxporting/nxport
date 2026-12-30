// sead::hostio: how an object shows its values to the developers' tools and takes changes to them. The object lists its
// properties in gen_message; each one changed comes back to listen_property_event. The tool here is a window over the game.

use dear_imgui_rs::Ui;

/// An object with properties to show. `Property` names them.
pub trait Reflexible {
    type Property;

    fn gen_message(&self, ctx: &mut Context<Self::Property>);

    fn listen_property_event(&mut self, event: PropertyEvent<Self::Property>);
}

/// A property that was changed.
pub enum PropertyEvent<P> {
    /// A button pressed, or one of a list chosen.
    Chosen(P),
    Checked(P, bool),
    Text(P, String),
}

/// What an object lists its properties in, in the order they are shown.
pub struct Context<'a, P> {
    ui: &'a Ui,
    events: Vec<PropertyEvent<P>>,
    /// The number of the next widget: labels need not differ.
    next: usize,
}

/// Shows `object` in the current window, and gives it the changes made there.
pub fn show<R: Reflexible>(ui: &Ui, object: &mut R) {
    let mut ctx = Context { ui, events: Vec::new(), next: 0 };
    object.gen_message(&mut ctx);
    let events = ctx.events;
    events.into_iter().for_each(|e| object.listen_property_event(e));
}

impl<P> Context<'_, P> {
    fn label(&mut self, label: &str) -> String {
        self.next += 1;
        format!("{label}###hostio{}", self.next)
    }

    fn about(&self, about: &str) {
        if !about.is_empty() && self.ui.is_item_hovered() {
            self.ui.tooltip_text(about);
        }
    }

    pub fn text(&mut self, text: &str) {
        self.ui.text_wrapped(text);
    }

    /// Text that is not a value: why there is nothing to show.
    pub fn note(&mut self, text: &str) {
        self.ui.text_disabled(text);
    }

    pub fn separator(&mut self) {
        self.ui.separator();
    }

    /// A square divided among `colors`, in front of what comes next. None: room for one.
    pub fn colors(&mut self, colors: &[[f32; 4]]) {
        swatches(self.ui, colors);
    }

    /// `about` is shown while the mouse is over it (also below).
    pub fn check_box(&mut self, property: P, label: &str, about: &str, mut on: bool) {
        let label = self.label(label);
        if self.ui.checkbox(label, &mut on) {
            self.events.push(PropertyEvent::Checked(property, on));
        }
        self.about(about);
    }

    /// Buttons beside each other.
    pub fn buttons(&mut self, buttons: impl IntoIterator<Item = (P, &'static str)>) {
        for (i, (property, label)) in buttons.into_iter().enumerate() {
            if i > 0 {
                self.ui.same_line();
            }
            let label = self.label(label);
            if self.ui.button(label) {
                self.events.push(PropertyEvent::Chosen(property));
            }
        }
    }

    /// One of a list; `now` is the one shown.
    pub fn combo_box(&mut self, label: &str, about: &str, now: &str, items: impl IntoIterator<Item = (P, String)>) {
        let label = self.label(label);
        if let Some(_open) = self.ui.begin_combo(label, now) {
            for (i, (property, name)) in items.into_iter().enumerate() {
                if self.ui.selectable_config(format!("{name}##{i}")).selected(name == now).build() {
                    self.events.push(PropertyEvent::Chosen(property));
                }
            }
        }
        self.about(about);
    }

    pub fn text_box(&mut self, property: P, hint: &str, now: &str) {
        let (label, mut text) = (self.label(""), now.to_string());
        self.ui.set_next_item_width(-1.0);
        if self.ui.input_text(label, &mut text).hint(hint).build() {
            self.events.push(PropertyEvent::Text(property, text));
        }
    }

    /// Properties under a title that opens and closes.
    pub fn group(&mut self, title: &str, list: impl FnOnce(&mut Self)) {
        // The number is of the group: what is in one that is closed does not move the numbers after it.
        let (label, first) = (self.label(title), self.next);
        if let Some(_open) = self.ui.tree_node(label) {
            self.next = 0;
            list(self);
        }
        self.next = first;
    }

    /// Properties that belong to the one before, and mean nothing while it is off.
    pub fn under(&mut self, on: bool, list: impl FnOnce(&mut Self)) {
        let ui = self.ui;
        let _off = ui.begin_disabled_with_cond(!on);
        ui.indent();
        list(self);
        ui.unindent();
    }

    /// Properties in a part of their own that scrolls, over the rest of the window.
    pub fn scrolled(&mut self, list: impl FnOnce(&mut Self)) {
        let (ui, label) = (self.ui, self.label(""));
        ui.child_window(label).build(ui, || list(self));
    }
}

/// A square at the start of a line, divided among `colors` from left to right.
pub fn swatches(ui: &Ui, colors: &[[f32; 4]]) {
    let (at, h) = (ui.cursor_screen_pos(), ui.text_line_height());
    let width = h * 0.6 / colors.len().max(1) as f32;
    let list = ui.get_window_draw_list();
    for (i, &color) in colors.iter().enumerate() {
        let x = at[0] + width * i as f32;
        list.add_rect([x, at[1] + h * 0.2], [x + width, at[1] + h * 0.8], color).filled(true).build();
    }
    ui.dummy([h * 0.8, h]);
    ui.same_line();
}
