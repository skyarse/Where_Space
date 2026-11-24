use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use where_space::store::{Row, Sort, Source, Store};
use where_space::{scan, store};

const ID: &str = "io.github.skyarse.WhereSpace";
const TITLE: &str = "Куда делось место?";

fn main() -> glib::ExitCode {
    let app = gtk::Application::builder().application_id(ID).build();
    app.connect_activate(|app| {
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }
        let path = glib::user_data_dir().join("where-space/snapshots.sqlite");
        match std::fs::create_dir_all(path.parent().unwrap())
            .map_err(|error| error.to_string())
            .and_then(|()| Store::open(&path).map_err(|error| error.to_string()))
        {
            Ok(store) => Ui::new(app, path, store),
            Err(error) => {
                let window = window(app);
                let label = caption(&format!("Не удалось открыть базу снимков. {error}"));
                label.set_wrap(true);
                window.set_child(Some(&label));
                window.present();
            }
        }
    });
    app.run()
}

fn window(app: &gtk::Application) -> gtk::ApplicationWindow {
    gtk::ApplicationWindow::builder()
        .application(app)
        .title(TITLE)
        .default_width(1030)
        .default_height(720)
        .width_request(720)
        .height_request(480)
        .build()
}

const CSS: &str = "
.workspace { padding: 18px 22px 14px; }
.metrics { padding: 13px 15px; border-radius: 9px; background-color: alpha(currentColor, 0.055); }
.metric { padding-right: 14px; }
.path { font-weight: 600; }
.column { font-size: 0.91em; font-weight: 600; }
.list-row { padding: 4px 8px; }
.empty { padding: 60px 16px; }
.positive { font-weight: 600; }
.negative { opacity: 0.82; }
.progress-info { font-size: 0.93em; }
";

fn horizontal(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, spacing)
}

fn vertical(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, spacing)
}

fn caption(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label
}

fn faded(text: &str) -> gtk::Label {
    let label = caption(text);
    label.add_css_class("dim-label");
    label
}

fn metric(container: &gtk::Box, text: &str) -> gtk::Label {
    let tile = vertical(4);
    tile.add_css_class("metric");
    tile.set_hexpand(true);
    tile.append(&faded(text));
    let value = caption("—");
    value.add_css_class("title-3");
    tile.append(&value);
    container.append(&tile);
    value
}

fn icon_button(icon: &str, title: &str) -> gtk::Button {
    let button = gtk::Button::from_icon_name(icon);
    button.set_tooltip_text(Some(title));
    button.update_property(&[gtk::accessible::Property::Label(title)]);
    button
}

fn right_column(text: &str, chars: i32) -> gtk::Label {
    let label = caption(text);
    label.set_width_chars(chars);
    label.set_xalign(1.0);
    label
}

fn format_size(bytes: u64) -> String {
    glib::format_size_full(bytes, glib::FormatSizeFlags::IEC_UNITS).to_string()
}

fn date(seconds: i64) -> String {
    glib::DateTime::from_unix_local(seconds)
        .and_then(|value| value.format("%d.%m.%Y %H:%M:%S"))
        .map(|value| value.to_string())
        .unwrap_or_else(|_| "—".into())
}

#[derive(Default)]
struct Position {
    folder: PathBuf,
    page: usize,
}

struct Ui {
    window: gtk::ApplicationWindow,
    database: PathBuf,
    store: Store,
    sources: RefCell<Vec<Source>>,
    selection: gtk::DropDown,
    add_folder: gtk::Button,
    add_disk: gtk::Button,
    remove: gtk::Button,
    start: gtk::Button,
    cancel: gtk::Button,
    free: gtk::Label,
    total: gtk::Label,
    scanned: gtk::Label,
    dates: gtk::Label,
    status: gtk::Label,
    progress: gtk::ProgressBar,
    previous_complete: gtk::CheckButton,
    view: gtk::DropDown,
    sort: gtk::DropDown,
    up: gtk::Button,
    path: gtk::Label,
    list: gtk::ListBox,
    scroller: gtk::ScrolledWindow,
    empty: gtk::Label,
    page_label: gtk::Label,
    prev: gtk::Button,
    next: gtk::Button,
    busy: RefCell<Option<Arc<AtomicBool>>>,
    position: RefCell<Position>,
    view_request: Cell<u64>,
    space_request: Cell<u64>,
}

impl Ui {
    fn new(app: &gtk::Application, database: PathBuf, store: Store) {
        let window = window(app);
        let provider = gtk::CssProvider::new();
        provider.load_from_data(CSS);
        gtk::style_context_add_provider_for_display(
            &gdk::Display::default().expect("GTK display"),
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let header = gtk::HeaderBar::new();
        let title = caption(TITLE);
        title.add_css_class("title");
        header.set_title_widget(Some(&title));
        window.set_titlebar(Some(&header));

        let body = vertical(12);
        body.add_css_class("workspace");
        let controls = horizontal(8);
        let selection = gtk::DropDown::from_strings(&[]);
        selection.set_tooltip_text(Some("Источник"));
        selection.update_property(&[gtk::accessible::Property::Label("Источник")]);
        selection.set_hexpand(true);
        let add_folder = gtk::Button::with_label("Добавить папку");
        let add_disk = gtk::Button::with_label("Добавить диск");
        let remove = icon_button("edit-delete-symbolic", "Убрать источник");
        let start = gtk::Button::with_label("Сканировать");
        start.add_css_class("suggested-action");
        let cancel = gtk::Button::with_label("Отменить");
        cancel.set_visible(false);
        for widget in [
            selection.upcast_ref::<gtk::Widget>(),
            add_folder.upcast_ref(),
            add_disk.upcast_ref(),
            remove.upcast_ref(),
            start.upcast_ref(),
            cancel.upcast_ref(),
        ] {
            controls.append(widget);
        }
        body.append(&controls);

        let metrics = horizontal(10);
        metrics.add_css_class("metrics");
        let free = metric(&metrics, "Свободно на диске");
        let total = metric(&metrics, "Ёмкость диска");
        let scanned = metric(&metrics, "В просканированных папках");
        body.append(&metrics);

        let dates = faded("");
        dates.set_wrap(true);
        body.append(&dates);
        let bar = horizontal(8);
        let up = icon_button("go-up-symbolic", "На уровень выше");
        let path = caption("");
        path.add_css_class("path");
        path.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        path.set_hexpand(true);
        let view = gtk::DropDown::from_strings(&["Папки и файлы", "Все файлы"]);
        view.update_property(&[gtk::accessible::Property::Label("Вид снимка")]);
        let sort = gtk::DropDown::from_strings(&[
            "По размеру",
            "По изменению",
            "Сначала выросшие",
            "Сначала уменьшившиеся",
        ]);
        sort.update_property(&[gtk::accessible::Property::Label("Сортировка")]);
        bar.append(&up);
        bar.append(&path);
        bar.append(&view);
        bar.append(&sort);
        body.append(&bar);

        let result = vertical(0);
        result.add_css_class("card");
        let columns = horizontal(14);
        columns.add_css_class("list-row");
        columns.add_css_class("column");
        let name = caption("Имя");
        name.set_hexpand(true);
        columns.append(&name);
        columns.append(&right_column("Размер", 12));
        columns.append(&right_column("Изменение", 19));
        let action_label = right_column("", 18);
        action_label.set_margin_end(8);
        columns.append(&action_label);
        result.append(&columns);
        result.append(&gtk::Separator::new(gtk::Orientation::Horizontal));

        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::None);
        list.set_show_separators(true);
        list.add_css_class("rich-list");
        let empty = faded("");
        empty.add_css_class("empty");
        empty.set_xalign(0.5);
        empty.set_wrap(true);
        list.set_placeholder(Some(&empty));
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build();
        result.append(&scroller);
        body.append(&result);

        let footer = horizontal(8);
        let status = faded("");
        status.set_hexpand(true);
        status.set_wrap(true);
        status.add_css_class("progress-info");
        let previous_complete = gtk::CheckButton::with_label("Показать успешный снимок");
        previous_complete.set_visible(false);
        let prev = icon_button("go-previous-symbolic", "Предыдущая страница");
        let next = icon_button("go-next-symbolic", "Следующая страница");
        let page_label = faded("");
        footer.append(&status);
        footer.append(&previous_complete);
        footer.append(&prev);
        footer.append(&page_label);
        footer.append(&next);
        body.append(&footer);
        let progress = gtk::ProgressBar::new();
        progress.set_visible(false);
        body.append(&progress);
        window.set_child(Some(&body));

        let ui = Rc::new(Self {
            window,
            database,
            store,
            sources: RefCell::new(Vec::new()),
            selection,
            add_folder,
            add_disk,
            remove,
            start,
            cancel,
            free,
            total,
            scanned,
            dates,
            status,
            progress,
            previous_complete,
            view,
            sort,
            up,
            path,
            list,
            scroller,
            empty,
            page_label,
            prev,
            next,
            busy: RefCell::new(None),
            position: RefCell::default(),
            view_request: Cell::new(0),
            space_request: Cell::new(0),
        });
        ui.connect();
        ui.reload_sources(None);
        ui.window.present();
    }

    fn connect(self: &Rc<Self>) {
        self.selection.connect_selected_notify(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| {
                *ui.position.borrow_mut() = Position::default();
                ui.previous_complete.set_active(false);
                ui.status.set_text("");
                ui.refresh_space();
                ui.refresh();
            }
        ));
        self.add_folder.connect_clicked(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| ui.choose_folder()
        ));
        self.add_disk.connect_clicked(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| ui.choose_disk()
        ));
        self.remove.connect_clicked(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| ui.remove_source()
        ));
        self.start.connect_clicked(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| ui.start_scan()
        ));
        self.cancel.connect_clicked(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| {
                if let Some(flag) = ui.busy.borrow().as_ref() {
                    flag.store(true, Ordering::Relaxed);
                    ui.cancel.set_sensitive(false);
                    ui.status.set_text("Отменяю обход…");
                }
            }
        ));
        self.up.connect_clicked(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| {
                let parent = ui.position.borrow().folder.parent().map(Path::to_path_buf);
                if let Some(parent) = parent {
                    ui.open_folder(parent);
                }
            }
        ));
        self.prev.connect_clicked(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| {
                let mut position = ui.position.borrow_mut();
                position.page = position.page.saturating_sub(1);
                drop(position);
                ui.refresh();
            }
        ));
        self.next.connect_clicked(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| {
                ui.position.borrow_mut().page += 1;
                ui.refresh();
            }
        ));
        self.view.connect_selected_notify(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| {
                ui.position.borrow_mut().page = 0;
                ui.refresh();
            }
        ));
        self.sort.connect_selected_notify(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| {
                ui.position.borrow_mut().page = 0;
                ui.refresh();
            }
        ));
        self.previous_complete.connect_toggled(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| {
                *ui.position.borrow_mut() = Position::default();
                ui.refresh();
            }
        ));
        self.window.connect_close_request(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_| {
                if let Some(flag) = ui.busy.borrow().as_ref() {
                    flag.store(true, Ordering::Relaxed);
                }
                glib::Propagation::Proceed
            }
        ));
        let owner = RefCell::new(Some(Rc::clone(self)));
        self.window.connect_unrealize(move |_| {
            owner.take();
        });
    }

    fn selected(&self) -> Option<Source> {
        self.sources
            .borrow()
            .get(self.selection.selected() as usize)
            .cloned()
    }

    fn reload_sources(self: &Rc<Self>, selected: Option<i64>) {
        match self.store.sources() {
            Ok(sources) => {
                let names = gtk::StringList::new(&[]);
                for source in &sources {
                    names.append(&source.path.to_string_lossy());
                }
                let wanted = selected
                    .and_then(|id| sources.iter().position(|source| source.id == id))
                    .unwrap_or(0);
                self.sources.replace(sources);
                self.selection.set_model(Some(&names));
                if names.n_items() > 0 {
                    self.selection.set_selected(wanted as u32);
                }
                self.refresh_space();
                self.refresh();
            }
            Err(error) => self.error("Не удалось загрузить источники", &error.to_string()),
        }
    }

    fn add_source(self: &Rc<Self>, path: &Path) {
        match self.store.add_source(path, &self.database) {
            Ok(id) => self.reload_sources(Some(id)),
            Err(error) => self.error("Не удалось добавить источник", &error.to_string()),
        }
    }

    fn error(&self, title: &str, detail: &str) {
        gtk::AlertDialog::builder()
            .message(title)
            .detail(detail)
            .modal(true)
            .build()
            .show(Some(&self.window));
    }

    #[allow(deprecated)]
    fn choose_folder(self: &Rc<Self>) {
        let dialog = gtk::FileChooserDialog::new(
            Some("Добавить папку"),
            Some(&self.window),
            gtk::FileChooserAction::SelectFolder,
            &[
                ("Отмена", gtk::ResponseType::Cancel),
                ("Добавить", gtk::ResponseType::Accept),
            ],
        );
        dialog.set_modal(true);
        dialog.set_default_response(gtk::ResponseType::Accept);
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"));
        let _ = dialog.set_current_folder(Some(&gio::File::for_path(scan::host_path(&home))));
        dialog.connect_response(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |dialog, response| {
                if response == gtk::ResponseType::Accept {
                    if let Some(path) = dialog.file().and_then(|file| file.path()) {
                        ui.add_source(&scan::selected_path(&path));
                    }
                }
                dialog.close();
            }
        ));
        dialog.present();
    }

    fn choose_disk(self: &Rc<Self>) {
        let disks = match scan::disks() {
            Ok(disks) if !disks.is_empty() => disks,
            Ok(_) => {
                return self.error(
                    "Доступных дисков нет",
                    "Сначала подключите и смонтируйте диск в Dolphin.",
                );
            }
            Err(error) => {
                return self.error("Не удалось получить список дисков", &error.to_string());
            }
        };
        let dialog = gtk::Window::builder()
            .title("Добавить диск")
            .transient_for(&self.window)
            .modal(true)
            .default_width(480)
            .build();
        let content = vertical(12);
        content.add_css_class("workspace");
        content.append(&caption("Выберите точку монтирования."));
        let names = gtk::StringList::new(&[]);
        for disk in &disks {
            names.append(&format!("{}  ·  {}", disk.path.display(), disk.device));
        }
        let combo = gtk::DropDown::new(Some(names), gtk::Expression::NONE);
        combo.update_property(&[gtk::accessible::Property::Label("Точка монтирования")]);
        content.append(&combo);
        let actions = horizontal(8);
        actions.set_halign(gtk::Align::End);
        let cancel = gtk::Button::with_label("Отмена");
        let add = gtk::Button::with_label("Добавить");
        add.add_css_class("suggested-action");
        actions.append(&cancel);
        actions.append(&add);
        content.append(&actions);
        dialog.set_child(Some(&content));
        dialog.set_default_widget(Some(&add));
        cancel.connect_clicked(glib::clone!(
            #[weak]
            dialog,
            move |_| dialog.close()
        ));
        add.connect_clicked(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            #[weak]
            dialog,
            move |_| {
                if let Some(disk) = disks.get(combo.selected() as usize) {
                    ui.add_source(&disk.path);
                }
                dialog.close();
            }
        ));
        dialog.present();
    }

    fn remove_source(self: &Rc<Self>) {
        let Some(source) = self.selected() else {
            return;
        };
        let prompt = gtk::AlertDialog::builder()
            .message("Убрать источник?")
            .detail(format!(
                "Снимки для «{}» будут удалены из приложения.",
                source.path.display()
            ))
            .buttons(["Отмена", "Убрать"])
            .cancel_button(0)
            .default_button(0)
            .modal(true)
            .build();
        prompt.choose(
            Some(&self.window),
            gio::Cancellable::NONE,
            glib::clone!(
                #[weak(rename_to = ui)]
                self,
                move |result| {
                    if matches!(result, Ok(1)) {
                        match ui.store.remove_source(source.id) {
                            Ok(()) => ui.reload_sources(None),
                            Err(error) => {
                                ui.error("Не удалось убрать источник", &error.to_string())
                            }
                        }
                    }
                }
            ),
        );
    }

    fn open_folder(self: &Rc<Self>, folder: PathBuf) {
        self.position.replace(Position { folder, page: 0 });
        if self.view.selected() != 0 {
            self.view.set_selected(0);
        } else {
            self.refresh();
        }
    }

    fn refresh_space(self: &Rc<Self>) {
        let request = self.space_request.get().wrapping_add(1);
        self.space_request.set(request);
        self.free.set_text("—");
        self.total.set_text("—");
        let Some(source) = self.selected() else {
            return;
        };
        let (send, recv) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(scan::space(&source.path, &source.fingerprint));
        });
        let ui = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(60), move || {
            let Some(ui) = ui.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if ui.space_request.get() != request {
                return glib::ControlFlow::Break;
            }
            match recv.try_recv() {
                Ok(Ok(space)) => {
                    ui.free.set_text(&format_size(space.available));
                    ui.total.set_text(&format_size(space.total));
                }
                Ok(Err(_)) => ui.free.set_text("Недоступно"),
                Err(mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
                Err(mpsc::TryRecvError::Disconnected) => {}
            }
            glib::ControlFlow::Break
        });
    }

    fn refresh(self: &Rc<Self>) {
        let request = self.view_request.get().wrapping_add(1);
        self.view_request.set(request);
        let source = self.selected();
        let has_source = source.is_some();
        let busy = self.busy.borrow().is_some();
        self.start.set_sensitive(has_source && !busy);
        self.remove.set_sensitive(has_source && !busy);
        self.prev.set_sensitive(false);
        self.next.set_sensitive(false);
        self.scanned.set_text("—");
        self.dates.set_text("");
        self.dates.set_tooltip_text(None);
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        self.page_label.set_text("");
        self.up.set_sensitive(false);
        self.view.set_sensitive(false);
        self.sort.set_sensitive(false);
        self.previous_complete.set_visible(false);
        self.path.set_text("");
        self.path.set_tooltip_text(None);
        let Some(source) = source else {
            self.empty
                .set_text("Добавьте папку или смонтированный диск.");
            return;
        };
        let all_files = self.view.selected() == 1;
        let position = self.position.borrow();
        let folder = (!all_files).then(|| position.folder.clone());
        let page = position.page;
        let displayed_path = folder
            .as_ref()
            .map(|folder| source.path.join(folder))
            .unwrap_or_else(|| source.path.clone());
        self.path.set_text(&displayed_path.to_string_lossy());
        self.path
            .set_tooltip_text(Some(&displayed_path.to_string_lossy()));
        self.up.set_sensitive(
            folder
                .as_ref()
                .is_some_and(|folder| !folder.as_os_str().is_empty()),
        );
        let snapshots = match self.store.snapshots(source.id) {
            Ok(snapshots) => snapshots,
            Err(error) => {
                self.empty.set_text(&error.to_string());
                return;
            }
        };
        let viewing_partial = snapshots.partial.is_some()
            && (!self.previous_complete.is_active() || snapshots.current.is_none());
        self.previous_complete
            .set_visible(snapshots.partial.is_some() && snapshots.current.is_some());
        let (displayed, baseline) = if viewing_partial {
            (
                snapshots.partial,
                snapshots.current.or(snapshots.previous_partial),
            )
        } else {
            (snapshots.current, snapshots.previous)
        };
        let Some(current) = displayed else {
            self.empty
                .set_text("Запустите первое сканирование, чтобы увидеть размеры.");
            return;
        };
        let comparable = baseline
            .as_ref()
            .is_some_and(|prior| prior.scope == current.scope);
        let mut dates = if viewing_partial {
            format!(
                "Неполный снимок {}  ·  Пропущено участков: {}",
                date(current.date),
                current.skipped
            )
        } else {
            format!("Снимок {}", date(current.date))
        };
        if let Some(old) = &baseline {
            let kind = if old.skipped == 0 {
                "успешный"
            } else {
                "неполный"
            };
            dates.push_str(&format!("  ·  Предыдущий {kind} {}", date(old.date)));
        }
        if baseline.is_some() && !comparable {
            dates.push_str("  ·  Точки монтирования изменились");
        } else if comparable
            && (viewing_partial || baseline.as_ref().is_some_and(|old| old.skipped != 0))
        {
            dates.push_str("  ·  Сравнение доступных данных");
        }
        self.dates.set_text(&dates);
        self.dates.set_tooltip_text(current.issue.as_deref());
        self.scanned.set_text(&format_size(current.bytes as u64));
        self.view.set_sensitive(true);
        self.sort.set_sensitive(comparable);
        self.empty.set_text("Читаю снимок…");
        let previous = baseline.filter(|_| comparable).map(|snap| snap.id);
        let sort = match self.sort.selected() {
            1 => Sort::Change,
            2 => Sort::Growth,
            3 => Sort::Shrinkage,
            _ => Sort::Size,
        };
        let database = self.database.clone();
        let (send, recv) = mpsc::channel();
        std::thread::spawn(move || {
            let rows = Store::reader(&database)
                .and_then(|store| store.rows(current.id, previous, folder.as_deref(), sort, page));
            let _ = send.send(rows);
        });
        let ui = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(35), move || {
            let Some(ui) = ui.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if ui.view_request.get() != request {
                return glib::ControlFlow::Break;
            }
            match recv.try_recv() {
                Ok(Ok(rows)) => ui.render(&source, rows, all_files, comparable, page),
                Ok(Err(error)) => ui.empty.set_text(&error.to_string()),
                Err(mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
                Err(mpsc::TryRecvError::Disconnected) => {
                    ui.empty.set_text("Не удалось прочитать снимок.")
                }
            }
            glib::ControlFlow::Break
        });
    }

    fn render(
        self: &Rc<Self>,
        source: &Source,
        rows: Vec<Row>,
        all_files: bool,
        comparing: bool,
        page: usize,
    ) {
        self.empty
            .set_text("В снимке нет элементов для этого раздела.");
        self.prev.set_sensitive(page > 0);
        self.next.set_sensitive(rows.len() > store::PAGE_SIZE);
        if !rows.is_empty() || page > 0 {
            self.page_label.set_text(&(page + 1).to_string());
        }
        self.scroller.vadjustment().set_value(0.0);
        for row in rows.into_iter().take(store::PAGE_SIZE) {
            let line = horizontal(14);
            line.add_css_class("list-row");
            let item = horizontal(8);
            item.set_hexpand(true);
            let icon = gtk::Image::from_icon_name(if row.directory {
                "folder-symbolic"
            } else {
                "text-x-generic-symbolic"
            });
            item.append(&icon);
            let name = if all_files {
                row.path.as_os_str()
            } else {
                row.path.file_name().unwrap_or(row.path.as_os_str())
            };
            let label = caption(&name.to_string_lossy());
            label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
            label.set_hexpand(true);
            label.set_tooltip_text(Some(&source.path.join(&row.path).to_string_lossy()));
            if row.directory {
                let button = gtk::Button::builder().child(&label).hexpand(true).build();
                button.add_css_class("flat");
                let path = row.path.clone();
                button.connect_clicked(glib::clone!(
                    #[weak(rename_to = ui)]
                    self,
                    move |_| ui.open_folder(path.clone())
                ));
                item.append(&button);
            } else {
                item.append(&label);
            }
            line.append(&item);
            let bytes = row.now.or(row.old).unwrap_or_default() as u64;
            let size = right_column(&format_size(bytes), 12);
            if row.now.is_none() {
                size.add_css_class("dim-label");
                size.set_tooltip_text(Some("Размер в предыдущем снимке"));
            }
            line.append(&size);

            let delta = row.delta();
            let change = if comparing && !row.certain {
                "Неполные данные".into()
            } else if comparing {
                let prefix = if delta > 0 {
                    "+"
                } else if delta < 0 {
                    "−"
                } else {
                    ""
                };
                match (row.now, row.old) {
                    (Some(_), None) => format!("Новый · +{}", format_size(delta.unsigned_abs())),
                    (None, Some(_)) => format!("Исчез · −{}", format_size(delta.unsigned_abs())),
                    _ if delta != 0 => format!("{prefix}{}", format_size(delta.unsigned_abs())),
                    _ => "—".into(),
                }
            } else {
                "—".into()
            };
            let change = right_column(&change, 19);
            if comparing && row.certain {
                match (row.now, row.old) {
                    (Some(_), None) => {
                        change.set_tooltip_text(Some("Появился после предыдущего снимка"))
                    }
                    (None, Some(_)) => {
                        change.set_tooltip_text(Some("Исчез после предыдущего снимка"))
                    }
                    _ => {}
                }
                if delta > 0 {
                    change.add_css_class("positive");
                } else if delta < 0 {
                    change.add_css_class("negative");
                }
            }
            line.append(&change);
            let show = gtk::Button::with_label("Показать в Dolphin");
            show.set_tooltip_text(Some(
                "Для исчезнувшего элемента откроется ближайшая доступная папка.",
            ));
            let source = source.clone();
            show.connect_clicked(glib::clone!(
                #[weak(rename_to = ui)]
                self,
                move |_| ui.show_in_dolphin(&source, &row.path)
            ));
            line.append(&show);
            self.list.append(&line);
        }
    }

    fn show_in_dolphin(self: &Rc<Self>, source: &Source, relative: &Path) {
        let path = match scan::reveal(&source.path, relative, &source.fingerprint) {
            Ok(path) => path,
            Err(error) => return self.error("Не удалось открыть Dolphin", &error.to_string()),
        };
        let method = if path == source.path.join(relative) {
            "ShowItems"
        } else {
            "ShowFolders"
        };
        let uri = gio::File::for_path(path).uri().to_string();
        let ui = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = async {
                let bus = gio::bus_get_future(gio::BusType::Session).await?;
                bus.call_future(
                    Some("org.freedesktop.FileManager1"),
                    "/org/freedesktop/FileManager1",
                    "org.freedesktop.FileManager1",
                    method,
                    Some(&(vec![uri], "").to_variant()),
                    None,
                    gio::DBusCallFlags::NONE,
                    5000,
                )
                .await
            }
            .await;
            if let (Err(error), Some(ui)) = (result, ui.upgrade()) {
                ui.error("Не удалось открыть Dolphin", &error.to_string());
            }
        });
    }

    fn start_scan(self: &Rc<Self>) {
        let Some(source) = self.selected() else {
            return;
        };
        if self.busy.borrow().is_some() {
            return;
        }
        let flag = Arc::new(AtomicBool::new(false));
        self.busy.replace(Some(Arc::clone(&flag)));
        self.selection.set_sensitive(false);
        self.add_folder.set_sensitive(false);
        self.add_disk.set_sensitive(false);
        self.remove.set_sensitive(false);
        self.start.set_visible(false);
        self.cancel.set_visible(true);
        self.cancel.set_sensitive(true);
        self.status.set_text("Начинаю обход…");
        self.progress.set_visible(true);
        self.progress.pulse();

        let path = self.database.clone();
        let latest = Arc::new(Mutex::new(scan::Progress::default()));
        let worker_progress = Arc::clone(&latest);
        let (send, recv) = mpsc::channel();
        std::thread::spawn(move || {
            let result = Store::open(&path).and_then(|mut store| {
                let excluded = scan::directory_identity(path.parent().unwrap())?;
                store.scan(&source, Some(excluded), &flag, |progress| {
                    *worker_progress.lock().unwrap() = progress.clone();
                })
            });
            let _ = send.send(result);
        });
        let ui = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(110), move || {
            let Some(ui) = ui.upgrade() else {
                return glib::ControlFlow::Break;
            };
            match recv.try_recv() {
                Ok(Ok(report)) if report.skipped == 0 => ui.finish_scan("Снимок сохранён.", true),
                Ok(Ok(_)) => ui.finish_scan("Неполный снимок сохранён.", true),
                Ok(Err(error)) => ui.finish_scan(&error.to_string(), false),
                Err(mpsc::TryRecvError::Disconnected) => ui.finish_scan("Обход прервался.", false),
                Err(mpsc::TryRecvError::Empty) => {
                    ui.progress.pulse();
                    if ui.cancel.is_sensitive() {
                        let progress = latest.lock().unwrap();
                        ui.status.set_text(&format!(
                            "Проверено элементов: {}  ·  {}",
                            progress.items,
                            format_size(progress.bytes)
                        ));
                    }
                    return glib::ControlFlow::Continue;
                }
            }
            glib::ControlFlow::Break
        });
    }

    fn finish_scan(self: &Rc<Self>, message: &str, saved: bool) {
        self.busy.replace(None);
        self.selection.set_sensitive(true);
        self.add_folder.set_sensitive(true);
        self.add_disk.set_sensitive(true);
        self.start.set_visible(true);
        self.cancel.set_visible(false);
        self.progress.set_visible(false);
        self.status.set_text(message);
        if saved {
            *self.position.borrow_mut() = Position::default();
            self.previous_complete.set_active(false);
        }
        self.refresh_space();
        self.refresh();
    }
}
