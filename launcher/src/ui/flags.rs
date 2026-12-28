//! The fast flag editor: your own flags on top of the ones the settings set.

use std::rc::Rc;

use gtk::prelude::*;

use super::{Launcher, clear};
use crate::fast_flags;

impl Launcher {
    pub(super) fn build_flags_page(self: &Rc<Self>) {
        let page = self.page("flags");
        let text = gtk::Label::builder()
            .label("Flags apply when Roblox starts, on top of the Performance settings. Names work with or without their type prefix.")
            .xalign(0.0)
            .wrap(true)
            .build();
        text.add_css_class("text");
        page.append(&text);

        let add = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let name = gtk::Entry::builder().placeholder_text("Flag name").hexpand(true).build();
        name.update_property(&[gtk::accessible::Property::Label("Flag name")]);
        let value = gtk::Entry::builder().placeholder_text("Value").width_chars(10).build();
        value.update_property(&[gtk::accessible::Property::Label("Flag value")]);
        let add_button = gtk::Button::with_label("Add flag");
        let import_button = gtk::Button::with_label("Import JSON");
        add.append(&name);
        add.append(&value);
        add.append(&add_button);
        add.append(&import_button);
        page.append(&add);

        let list = gtk::Box::new(gtk::Orientation::Vertical, 8);
        list.add_css_class("flag-list");
        page.append(&list);
        self.fill_flag_list(&list);

        let weak = Rc::downgrade(self);
        let (n, v, l) = (name.clone(), value.clone(), list.clone());
        let submit = move || {
            let Some(launcher) = weak.upgrade() else { return };
            if launcher.add_flag(n.text().trim(), v.text().trim()) {
                n.set_text("");
                v.set_text("");
                launcher.fill_flag_list(&l);
                n.grab_focus();
            }
        };
        let submit = Rc::new(submit);
        let s = submit.clone();
        add_button.connect_clicked(move |_| s());
        let s = submit.clone();
        value.connect_activate(move |_| s());
        let v = value.clone();
        name.connect_activate(move |_| {
            v.grab_focus();
        });
        let weak = Rc::downgrade(self);
        import_button.connect_clicked(move |_| {
            if let Some(l) = weak.upgrade() {
                l.import_flags_dialog(&list);
            }
        });
    }

    /// Returns true when the flag was added.
    fn add_flag(&self, name: &str, value: &str) -> bool {
        if name.is_empty() {
            self.say("Enter a flag name.", true);
            return false;
        }
        if let Err(e) = fast_flags::runtime_value(name, value) {
            self.say(&e, true);
            return false;
        }
        let (name, value) = (name.to_string(), value.to_string());
        self.update_settings(move |s| {
            s.fast_flags.insert(name, value);
        });
        true
    }

    fn fill_flag_list(self: &Rc<Self>, list: &gtk::Box) {
        clear(list);
        let flags = self.state.borrow().settings.fast_flags.clone();
        if flags.is_empty() {
            let empty = gtk::Label::builder().label("No flags of your own yet.").xalign(0.0).build();
            empty.add_css_class("setting-hint");
            list.append(&empty);
            return;
        }
        for (name, value) in flags {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            row.add_css_class("setting");
            let label = gtk::Label::builder().label(&name).xalign(0.0).hexpand(true).selectable(true).ellipsize(gtk::pango::EllipsizeMode::Middle).build();
            label.add_css_class("flag-name");
            let entry = gtk::Entry::builder().text(&value).width_chars(10).build();
            entry.update_property(&[gtk::accessible::Property::Label(&format!("Value of {name}"))]);
            let remove = gtk::Button::with_label("Remove");
            remove.update_property(&[gtk::accessible::Property::Label(&format!("Remove {name}"))]);
            row.append(&label);
            row.append(&entry);
            row.append(&remove);
            list.append(&row);

            let weak = Rc::downgrade(self);
            let flag = name.clone();
            entry.connect_activate(move |entry| {
                if let Some(l) = weak.upgrade() {
                    l.add_flag(&flag, entry.text().trim());
                }
            });
            let weak = Rc::downgrade(self);
            let flag = name.clone();
            let entry_focus = gtk::EventControllerFocus::new();
            let e = entry.clone();
            entry_focus.connect_leave(move |_| {
                let Some(l) = weak.upgrade() else { return };
                let current = l.state.borrow().settings.fast_flags.get(&flag).cloned();
                if current.as_deref() != Some(e.text().trim()) {
                    l.add_flag(&flag, e.text().trim());
                }
            });
            entry.add_controller(entry_focus);
            let weak = Rc::downgrade(self);
            let list = list.clone();
            remove.connect_clicked(move |_| {
                let Some(l) = weak.upgrade() else { return };
                let flag = name.clone();
                l.update_settings(move |s| {
                    s.fast_flags.remove(&flag);
                });
                l.say(&format!("Removed {name}."), false);
                l.fill_flag_list(&list);
            });
        }
    }

    fn import_flags_dialog(self: &Rc<Self>, list: &gtk::Box) {
        let dialog = gtk::Window::builder().transient_for(&self.window).modal(true).title("Import fast flags").default_width(520).default_height(380).build();
        let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
        body.add_css_class("body");
        body.add_css_class("page");
        let label = gtk::Label::builder().label("Paste a ClientAppSettings.json object.").xalign(0.0).build();
        let view = gtk::TextView::builder().monospace(true).wrap_mode(gtk::WrapMode::WordChar).build();
        view.update_property(&[gtk::accessible::Property::Label("Flags as JSON")]);
        let scroller = gtk::ScrolledWindow::builder().child(&view).vexpand(true).build();
        scroller.add_css_class("json-input");
        let error = gtk::Label::builder().xalign(0.0).wrap(true).build();
        error.add_css_class("status");
        error.add_css_class("error");
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        buttons.set_halign(gtk::Align::End);
        let cancel = gtk::Button::with_label("Cancel");
        let import = gtk::Button::with_label("Import flags");
        import.add_css_class("primary");
        buttons.append(&cancel);
        buttons.append(&import);
        for widget in [label.upcast_ref::<gtk::Widget>(), scroller.upcast_ref(), error.upcast_ref(), buttons.upcast_ref()] {
            body.append(widget);
        }
        dialog.set_child(Some(&body));
        let d = dialog.clone();
        cancel.connect_clicked(move |_| d.close());
        let weak = Rc::downgrade(self);
        let (d, list) = (dialog.clone(), list.clone());
        import.connect_clicked(move |_| {
            let Some(l) = weak.upgrade() else { return };
            let buffer = view.buffer();
            let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
            let flags = match fast_flags::parse_json(&text) {
                Ok(flags) => flags,
                Err(e) => {
                    error.set_label(&e);
                    return;
                }
            };
            let (good, bad): (Vec<_>, Vec<_>) = flags.into_iter().partition(|(n, v)| fast_flags::runtime_value(n, v).is_ok());
            let count = good.len();
            l.update_settings(move |s| s.fast_flags.extend(good));
            l.fill_flag_list(&list);
            l.say(&match bad.len() {
                0 => format!("Imported {count} flags."),
                skipped => format!("Imported {count} flags. Skipped {skipped} that Drunk can't set, such as text flags."),
            }, false);
            d.close();
        });
        dialog.present();
    }
}
