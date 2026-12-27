//! Browses local folders for the composer without using the desktop portal.
use gtk4::{self as gtk, gdk, gio, glib, prelude::*};
use std::{path::PathBuf, rc::Rc};

pub enum Choice {
    Files(Vec<PathBuf>),
    Path,
    Lock,
}

fn selected<'a>(
    model: &'a gtk::MultiSelection,
    positions: &'a gtk::Bitset,
) -> impl Iterator<Item = gio::FileInfo> + 'a {
    gtk::BitsetIter::init_first(positions)
        .into_iter()
        .flat_map(|(rest, first)| std::iter::once(first).chain(rest))
        .filter_map(|at| model.item(at).and_downcast::<gio::FileInfo>())
        .filter(|file| file.file_type() == gio::FileType::Regular)
}

pub fn open(parent: &gtk::ApplicationWindow, chosen: impl Fn(Choice) + 'static) -> gtk::Window {
    let window = gtk::Window::builder()
        .title("Attach files")
        .transient_for(parent)
        .modal(true)
        .destroy_with_parent(true)
        .default_width(560)
        .default_height(480)
        .build();
    let chosen = Rc::new(chosen);
    let home = gio::File::for_path(glib::home_dir());
    let folder = gtk::DirectoryList::new(
        Some("standard::name,standard::display-name,standard::type,standard::is-hidden"),
        Some(&home),
    );
    let visible = gtk::CustomFilter::new(|item| {
        item.downcast_ref::<gio::FileInfo>().is_some_and(|item| {
            !item.is_hidden()
                && matches!(
                    item.file_type(),
                    gio::FileType::Directory | gio::FileType::Regular
                )
        })
    });
    let sorter = gtk::CustomSorter::new(|left, right| {
        let key = |item: &glib::Object| {
            item.downcast_ref::<gio::FileInfo>().map(|file| {
                (
                    file.file_type() != gio::FileType::Directory,
                    file.display_name(),
                )
            })
        };
        key(left).cmp(&key(right)).into()
    });
    let sorted = gtk::SortListModel::new(
        Some(gtk::FilterListModel::new(
            Some(folder.clone()),
            Some(visible),
        )),
        Some(sorter),
    );
    let selection = gtk::MultiSelection::new(Some(sorted));
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            let name = gtk::Label::builder()
                .xalign(0.0)
                .height_request(32)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .build();
            name.set_margin_start(8);
            item.set_child(Some(&name));
        }
    });
    factory.connect_bind(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        if let (Some(file), Some(label)) = (
            item.item().and_downcast::<gio::FileInfo>(),
            item.child().and_downcast::<gtk::Label>(),
        ) {
            let name = file.display_name();
            let directory = file.file_type() == gio::FileType::Directory;
            item.set_activatable(directory);
            if directory {
                label.set_text(&format!("{name}/"));
            } else {
                label.set_text(&name);
            }
        }
    });
    let list = gtk::ListView::new(Some(selection.clone()), Some(factory));
    list.set_tab_behavior(gtk::ListTabBehavior::Item);
    list.update_property(&[gtk::accessible::Property::Label("Files and folders")]);

    let up = gtk::Button::with_label("Up");
    let location = gtk::Label::builder()
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::Start)
        .build();
    let status = gtk::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .visible(false)
        .build();
    let add = gtk::Button::with_mnemonic("_Attach selected");
    add.set_sensitive(false);
    let path = gtk::Button::with_mnemonic("_Type a path");
    let cancel = gtk::Button::with_label("Cancel");

    let at = location.clone();
    let show_location = move |folder: &gtk::DirectoryList| {
        if let Some(path) = folder.file() {
            let name = path.parse_name();
            at.set_text(&name);
            at.set_tooltip_text(Some(&name));
        }
    };
    show_location(&folder);
    folder.connect_file_notify(show_location);
    let message = status.clone();
    let show_status = move |folder: &gtk::DirectoryList| {
        let error = folder.error();
        let text = match error {
            Some(error) => format!("Could not open folder: {error}"),
            None if folder.is_loading() => "Loading folder…".into(),
            None => String::new(),
        };
        message.set_text(&text);
        message.set_visible(!text.is_empty());
    };
    show_status(&folder);
    folder.connect_error_notify(show_status.clone());
    folder.connect_loading_notify(show_status);
    up.set_sensitive(home.parent().is_some());
    up.connect_clicked(glib::clone!(
        #[weak]
        folder,
        move |_| {
            if let Some(parent) = folder.file().and_then(|file| file.parent()) {
                folder.set_file(Some(&parent));
            }
        }
    ));
    folder.connect_file_notify(glib::clone!(
        #[weak]
        up,
        move |folder| {
            up.set_sensitive(folder.file().and_then(|file| file.parent()).is_some());
        }
    ));
    selection.connect_selection_changed(glib::clone!(
        #[weak]
        add,
        move |selection, _, _| {
            let ready = selected(selection, &selection.selection()).next().is_some();
            add.set_sensitive(ready);
            if ready {
                add.add_css_class("main");
            } else {
                add.remove_css_class("main");
            }
        }
    ));
    list.connect_activate(glib::clone!(
        #[weak]
        selection,
        #[weak]
        folder,
        move |_, at| {
            if let (Some(file), Some(directory)) = (
                selection.item(at).and_downcast::<gio::FileInfo>(),
                folder.file(),
            ) && file.file_type() == gio::FileType::Directory
            {
                folder.set_file(Some(&directory.child(file.name())));
            }
        }
    ));
    add.connect_clicked(glib::clone!(
        #[weak]
        window,
        #[weak]
        folder,
        #[weak]
        selection,
        #[strong]
        chosen,
        move |_| {
            if let Some(directory) = folder.file().and_then(|file| file.path()) {
                let files: Vec<_> = selected(&selection, &selection.selection())
                    .map(|file| directory.join(file.name()))
                    .collect();
                if !files.is_empty() {
                    window.close();
                    chosen(Choice::Files(files));
                }
            }
        }
    ));
    path.connect_clicked(glib::clone!(
        #[weak]
        window,
        #[strong]
        chosen,
        move |_| {
            window.close();
            chosen(Choice::Path);
        }
    ));
    cancel.connect_clicked(glib::clone!(
        #[weak]
        window,
        move |_| window.close()
    ));
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(glib::clone!(
        #[weak]
        window,
        #[upgrade_or]
        glib::Propagation::Proceed,
        move |_, key, _, state| {
            if key == gdk::Key::Escape {
                window.close();
            } else if key == gdk::Key::l && state.contains(gdk::ModifierType::CONTROL_MASK) {
                window.close();
                chosen(Choice::Lock);
            } else {
                return glib::Propagation::Proceed;
            }
            glib::Propagation::Stop
        }
    ));
    window.add_controller(keys);

    let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    top.append(&up);
    top.append(&location);
    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    actions.set_halign(gtk::Align::End);
    actions.append(&path);
    actions.append(&cancel);
    actions.append(&add);
    let scroll = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .child(&list)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.set_margin_top(12);
    content.set_margin_bottom(12);
    content.set_margin_start(12);
    content.set_margin_end(12);
    content.append(&top);
    content.append(&status);
    content.append(&scroll);
    content.append(&actions);
    window.set_child(Some(&content));
    window.set_default_widget(Some(&add));
    window
}
