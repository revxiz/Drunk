//! Setting rows: a label (and a hint when the label needs one) with its control on the right.

use gtk::prelude::*;

pub fn page(title: &str) -> (gtk::ScrolledWindow, gtk::Box) {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 16);
    content.add_css_class("page");
    let heading = gtk::Label::builder().label(title).xalign(0.0).build();
    heading.add_css_class("title");
    content.append(&heading);
    let scroller = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&content).build();
    (scroller, content)
}

fn row(page: &gtk::Box, label: &str, hint: Option<&str>, control: &impl IsA<gtk::Widget>) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    row.add_css_class("setting");
    let texts = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).hexpand(true).valign(gtk::Align::Center).build();
    let title = gtk::Label::builder().label(label).xalign(0.0).wrap(true).build();
    title.add_css_class("setting-label");
    texts.append(&title);
    if let Some(hint) = hint {
        let hint = gtk::Label::builder().label(hint).xalign(0.0).wrap(true).build();
        hint.add_css_class("setting-hint");
        texts.append(&hint);
    }
    control.set_valign(gtk::Align::Center);
    control.upcast_ref::<gtk::Widget>().update_property(&[gtk::accessible::Property::Label(label)]);
    row.append(&texts);
    row.append(control);
    page.append(&row);
    row
}

pub fn dropdown(
    page: &gtk::Box,
    label: &str,
    hint: Option<&str>,
    options: &'static [(&'static str, &'static str)],
    selected: &str,
    on_change: impl Fn(&'static str) + 'static,
) -> gtk::DropDown {
    let labels: Vec<&str> = options.iter().map(|(_, text)| *text).collect();
    let control = gtk::DropDown::from_strings(&labels);
    control.set_selected(options.iter().position(|(v, _)| *v == selected).unwrap_or(0) as u32);
    control.connect_selected_notify(move |d| {
        if let Some((value, _)) = options.get(d.selected() as usize) {
            on_change(value);
        }
    });
    row(page, label, hint, &control);
    control
}

/// A dropdown over owned labels, reporting the chosen index.
pub fn dropdown_indexed(page: &gtk::Box, label: &str, hint: Option<&str>, labels: &[String], selected: u32, on_change: impl Fn(u32) + 'static) -> gtk::DropDown {
    let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let control = gtk::DropDown::from_strings(&refs);
    control.set_selected(selected);
    control.connect_selected_notify(move |d| on_change(d.selected()));
    row(page, label, hint, &control);
    control
}

pub fn switch(page: &gtk::Box, label: &str, hint: Option<&str>, active: bool, on_change: impl Fn(bool) + 'static) -> gtk::Switch {
    let control = gtk::Switch::builder().active(active).build();
    control.connect_active_notify(move |s| on_change(s.is_active()));
    row(page, label, hint, &control);
    control
}

pub fn scale(page: &gtk::Box, label: &str, hint: Option<&str>, range: (f64, f64, f64), value: f64, on_change: impl Fn(f64) + 'static) -> gtk::Scale {
    let (min, max, step) = range;
    let control = gtk::Scale::with_range(gtk::Orientation::Horizontal, min, max, step);
    control.set_value(value);
    control.set_draw_value(true);
    control.set_value_pos(gtk::PositionType::Right);
    control.set_digits(if step < 1.0 { 2 } else { 0 });
    control.set_width_request(220);
    control.connect_value_changed(move |s| on_change(s.value()));
    row(page, label, hint, &control);
    control
}

pub fn button(page: &gtk::Box, label: &str, hint: Option<&str>, text: &str, on_click: impl Fn(&gtk::Button) + 'static) -> gtk::Button {
    let control = gtk::Button::with_label(text);
    control.connect_clicked(on_click);
    row(page, label, hint, &control);
    control
}
