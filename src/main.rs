fn russian() -> bool {
    static RU: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *RU.get_or_init(|| {
        objc2_foundation::NSBundle::mainBundle()
            .preferredLocalizations()
            .firstObject()
            .is_some_and(|lang| lang.to_string().starts_with("ru"))
    })
}

macro_rules! tr {
    ($ru:literal, $en:literal) => {
        if crate::russian() { $ru } else { $en }
    };
}

macro_rules! localized {
    ($ru:literal, $en:literal, $($args:tt)*) => {
        if crate::russian() { format!($ru, $($args)*) } else { format!($en, $($args)*) }
    };
}

mod mac;
mod map;
mod mcp;
mod scan;
mod updates;

use eframe::egui::{self, *};
use egui_phosphor::regular as icon;
use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
use scan::{Entry, Scan, Snapshot};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const BACKGROUND: Color32 = Color32::from_rgb(16, 20, 29);
const SURFACE: Color32 = Color32::from_rgb(25, 30, 42);
const DIVIDER: Color32 = Color32::from_rgb(46, 54, 70);
const MUTED: Color32 = Color32::from_rgb(164, 176, 198);
const ACCENT: Color32 = Color32::from_rgb(113, 181, 255);
const ORANGE: Color32 = Color32::from_rgb(255, 190, 107);
const WHITE: Color32 = Color32::from_rgb(239, 244, 252);

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_inner_size([1210.0, 765.0])
            .with_min_inner_size([850.0, 490.0])
            .with_app_id("local.diskmap.app")
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../DiskMap.png"))
                    .expect(tr!("иконка приложения", "DiskMap icon")),
            ),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "DiskMap",
        options,
        Box::new(|cc| {
            let ctx = &cc.egui_ctx;
            configure(ctx);
            let access = if mac::disk_access_limited() {
                Access::Request
            } else {
                Access::Normal
            };
            Ok(Box::new(DiskMap::new(ctx, "/".into(), access)))
        }),
    )
}

fn configure(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let mut heading = fonts.families[&FontFamily::Proportional].clone();
    if let Ok(bytes) = std::fs::read("/System/Library/Fonts/Supplemental/Arial Bold.ttf") {
        fonts
            .font_data
            .insert("Arial Bold".into(), FontData::from_owned(bytes));
        heading.insert(0, "Arial Bold".into());
    }
    fonts
        .families
        .insert(FontFamily::Name("heading".into()), heading);
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    ctx.set_fonts(fonts);
    ctx.style_mut(|style| {
        style.visuals = Visuals::dark();
        style.visuals.override_text_color = Some(WHITE);
        style.visuals.panel_fill = BACKGROUND;
        style.visuals.window_fill = SURFACE;
        style.visuals.extreme_bg_color = BACKGROUND;
        style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, DIVIDER);
        style.visuals.widgets.inactive.weak_bg_fill = DIVIDER;
        style.visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(59, 73, 94);
        style.visuals.widgets.hovered.bg_stroke = Stroke::NONE;
        style.spacing.button_padding = vec2(9.0, 6.0);
        style.spacing.item_spacing = vec2(7.0, 5.0);
        style.spacing.menu_margin = Margin::same(7.0);
        style
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(14.0));
        style
            .text_styles
            .insert(TextStyle::Button, FontId::proportional(14.0));
        for visuals in [
            &mut style.visuals.widgets.inactive,
            &mut style.visuals.widgets.hovered,
            &mut style.visuals.widgets.active,
        ] {
            visuals.rounding = Rounding::same(6.0);
        }
    });
}

fn size(bytes: u64) -> String {
    let mut amount = bytes as f64;
    let units = if russian() {
        ["Б", "КБ", "МБ", "ГБ", "ТБ", "ПБ"]
    } else {
        ["B", "KB", "MB", "GB", "TB", "PB"]
    };
    let mut index = 0;
    while amount >= 1000.0 && index < units.len() - 1 {
        amount /= 1000.0;
        index += 1;
    }
    let digits = usize::from(index > 0 && amount < 100.0);
    let label = format!("{amount:.digits$} {}", units[index]);
    if russian() {
        label.replace('.', ",")
    } else {
        label
    }
}

fn count(number: u64) -> String {
    let digits = number.to_string();
    let mut result = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            result.push(' ')
        }
        result.push(digit);
    }
    result
}

fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("heading".into()))
}

fn truncated(
    painter: &Painter,
    label: String,
    font: f32,
    width: f32,
    color: Color32,
) -> Arc<Galley> {
    let mut job =
        egui::text::LayoutJob::simple_singleline(label, FontId::proportional(font), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    painter.layout_job(job)
}

fn text(painter: &Painter, left: Pos2, width: f32, label: String, font: f32, color: Color32) {
    let line = truncated(painter, label, font, width, color);
    painter.galley(left - vec2(0.0, line.size().y / 2.0), line, color);
}

enum Action {
    Settings,
    CheckAccess,
    Browse(PathBuf, usize),
    Scan(PathBuf),
    Pick,
    Reveal(PathBuf),
    Remove {
        path: PathBuf,
        inode: u64,
        permanent: bool,
    },
}

#[derive(Default)]
struct Interaction {
    action: Option<Action>,
    hover: Option<PathBuf>,
    menu: bool,
}

impl Interaction {
    fn item(&mut self, response: Response, path: &Path, item: &Entry) {
        let directory = item.folder.is_some();
        if response.hovered() {
            self.hover = Some(path.to_owned());
        }
        if response.clicked() {
            self.action = Some(if directory {
                Action::Browse(path.to_owned(), 0)
            } else {
                Action::Reveal(path.to_owned())
            });
        }
        response.context_menu(|ui| {
            self.menu = true;
            ui.set_min_width(198.0);
            ui.label(RichText::new(size(item.bytes)).color(MUTED));
            if directory
                && ui
                    .button(localized!(
                        "{}   Открыть на карте",
                        "{}   Open in map",
                        icon::FOLDER_OPEN
                    ))
                    .clicked()
            {
                self.action = Some(Action::Browse(path.to_owned(), 0));
                ui.close_menu();
            }
            if ui
                .button(localized!(
                    "{}   Показать в Finder",
                    "{}   Show in Finder",
                    icon::MAGNIFYING_GLASS
                ))
                .clicked()
            {
                self.action = Some(Action::Reveal(path.to_owned()));
                ui.close_menu();
            }
            if ui
                .button(localized!(
                    "{}   Скопировать путь",
                    "{}   Copy path",
                    icon::COPY
                ))
                .clicked()
            {
                ui.ctx().copy_text(path.to_string_lossy().into_owned());
                ui.close_menu();
            }
            ui.separator();
            if ui
                .button(
                    RichText::new(localized!(
                        "{}   Переместить в Корзину…",
                        "{}   Move to Trash…",
                        icon::TRASH
                    ))
                    .color(Color32::from_rgb(255, 135, 131)),
                )
                .clicked()
            {
                self.action = Some(Action::Remove {
                    path: path.to_owned(),
                    inode: item.inode,
                    permanent: false,
                });
                ui.close_menu();
            }
            if ui
                .button(
                    RichText::new(localized!(
                        "{}   Удалить навсегда…",
                        "{}   Delete permanently…",
                        icon::WARNING
                    ))
                    .color(Color32::from_rgb(255, 135, 131)),
                )
                .clicked()
            {
                self.action = Some(Action::Remove {
                    path: path.to_owned(),
                    inode: item.inode,
                    permanent: true,
                });
                ui.close_menu();
            }
        });
        response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_ui(|ui| {
                ui.set_max_width(470.0);
                ui.label(path.to_string_lossy());
                ui.label(RichText::new(size(item.bytes)).color(ACCENT));
            });
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Access {
    Request,
    Limited,
    Normal,
}

struct DiskMap {
    access: Access,
    scan: Arc<Scan>,
    mcp: mcp::Server,
    snapshot: Option<Arc<Snapshot>>,
    path: PathBuf,
    history: Vec<PathBuf>,
    menu: bool,
    jump: Option<usize>,
    filter: String,
}

impl DiskMap {
    fn new(ctx: &Context, root: PathBuf, access: Access) -> Self {
        let scan = Arc::new(Scan::new(root.clone()));
        if access != Access::Request {
            scan.start(ctx);
        }
        Self {
            mcp: mcp::Server::new(&scan, ctx),
            scan,
            access,
            snapshot: None,
            path: root,
            history: Vec::new(),
            menu: false,
            jump: None,
            filter: String::new(),
        }
    }

    fn restart(&mut self, ctx: &Context, root: PathBuf) {
        self.scan = Arc::new(Scan::new(root.clone()));
        self.snapshot = None;
        self.history.clear();
        self.menu = false;
        self.set_path(root, 0);
        self.mcp.set_scan(&self.scan);
        self.scan.start(ctx);
        ctx.request_repaint();
    }

    fn set_path(&mut self, path: PathBuf, index: usize) {
        self.path = path;
        self.filter.clear();
        self.jump = Some(index);
    }

    fn act(&mut self, ctx: &Context, action: Action) -> Result<(), String> {
        match action {
            Action::Settings => mac::open_privacy_settings()?,
            Action::CheckAccess => {
                if mac::disk_access_limited() {
                    return Err(tr!("Защищённые папки по-прежнему недоступны. Если вы уже включили полный доступ для DiskMap, закройте приложение и откройте его снова.", "Protected folders are still inaccessible. If you already enabled Full Disk Access, quit and reopen DiskMap.").into());
                }
                self.access = Access::Normal;
                self.restart(ctx, self.scan.root.clone());
            }
            Action::Scan(root) => self.restart(ctx, root),
            Action::Pick => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_title(tr!("Выберите папку или диск", "Choose a folder or volume"))
                    .pick_folder()
                {
                    let root = path.canonicalize().map_err(|err| err.to_string())?;
                    self.restart(ctx, root);
                }
            }
            Action::Browse(path, index) => {
                if self.path != path {
                    self.history.push(self.path.clone())
                }
                self.set_path(path, index);
            }
            Action::Reveal(path) => mac::reveal(&path)?,
            Action::Remove {
                path,
                inode,
                permanent,
            } => {
                if let Some(confirmed) = confirm_remove(&self.scan, &path, permanent, Some(inode))?
                {
                    let source = Arc::downgrade(&self.scan);
                    std::thread::spawn(move || {
                        if let Err(error) = remove_target(source, &path, confirmed, permanent) {
                            MessageDialog::new()
                                .set_level(MessageLevel::Error)
                                .set_title("DiskMap")
                                .set_description(error)
                                .show();
                        }
                    });
                }
            }
        }
        Ok(())
    }

    fn access_screen(&mut self, ctx: &Context, input: &mut Interaction) {
        CentralPanel::default().show(ctx, |ui| {
            self.mcp.menu(ui);
        });
        Area::new(Id::new("disk_access"))
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .movable(false)
            .show(ctx, |ui| {
                ui.set_width(490.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(icon::LOCK_KEY).size(44.0).color(ACCENT));
                    ui.label(RichText::new(tr!("Полный доступ к диску", "Full Disk Access")).font(bold(24.0)));
                    ui.add_space(6.0);
                    ui.label(tr!("Чтобы учесть защищённые папки на карте, разрешите DiskMap полный доступ к диску. Без него часть файлов будет пропущена.", "Allow DiskMap to include protected folders in the map. Without Full Disk Access, some files will be skipped."));
                    ui.add_space(14.0);
                    Frame::none().fill(SURFACE).rounding(10.0).inner_margin(16.0).show(ui, |ui| {
                        ui.set_width(458.0);
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            ui.label(tr!("1. В разделе «Конфиденциальность и безопасность» выберите «Полный доступ к диску».", "1. Open Privacy & Security and select Full Disk Access."));
                            ui.label(tr!("2. Включите DiskMap. Если приложения нет в списке, нажмите «+» и выберите DiskMap.app.", "2. Enable DiskMap. If it is missing, click “+” and select DiskMap.app."));
                            ui.label(tr!("3. Вернитесь в DiskMap или перезапустите его, если macOS попросит.", "3. Return to DiskMap or restart it if macOS asks you to."));
                            if let Ok(exe) = std::env::current_exe()
                                && let Some(bundle) = exe.ancestors().find(|p| p.extension().is_some_and(|ext| ext == "app"))
                                && ui.link(tr!("Показать DiskMap.app в Finder", "Show DiskMap.app in Finder")).clicked() {
                                    input.action = Some(Action::Reveal(bundle.to_owned()));
                                }
                        });
                    });
                    ui.add_space(13.0);
                    if ui.add(Button::new(tr!("Открыть настройки", "Open Settings")).fill(map::color(0)).min_size(vec2(220.0,35.0))).clicked() {
                        input.action = Some(Action::Settings);
                    }
                    if ui.button(tr!("Проверить доступ", "Check access")).clicked() {
                        input.action = Some(Action::CheckAccess);
                    }
                    if ui.link(tr!("Сканировать без полного доступа", "Scan without Full Disk Access")).clicked() {
                        self.access = Access::Limited;
                        self.scan.start(ctx);
                        ctx.request_repaint();
                    }
                });
            });
    }

    fn toolbar(&mut self, ui: &mut Ui, input: &mut Interaction) {
        let shortcut = |key| ui.input(|state| state.modifiers.command && state.key_pressed(key));
        let refresh = shortcut(Key::R);
        let pick = shortcut(Key::O);
        let back = ui.input(|state| state.key_pressed(Key::Escape))
            && ui.ctx().wants_keyboard_input() == false;
        ui.horizontal_centered(|ui| {
            let button = |ui: &mut Ui, glyph, hint: &str, enabled| {
                ui.add_enabled(
                    enabled,
                    Button::new(RichText::new(glyph).size(18.0)).min_size(vec2(34.0, 32.0)),
                )
                .on_hover_text(hint)
                .clicked()
            };
            if (button(
                ui,
                icon::ARROW_LEFT,
                tr!("Назад  Esc", "Back  Esc"),
                self.history.is_empty() == false,
            ) || back)
                && let Some(previous) = self.history.pop()
            {
                self.set_path(previous, 0);
            }
            if button(
                ui,
                icon::ARROW_UP,
                tr!("На уровень выше", "Go up one level"),
                self.path != self.scan.root,
            ) && let Some(parent) = self.path.parent()
            {
                input.action = Some(Action::Browse(parent.into(), 0));
            }
            if button(
                ui,
                icon::HARD_DRIVE,
                tr!("Системный диск", "Startup disk"),
                true,
            ) {
                input.action = Some(if self.scan.root == Path::new("/") {
                    Action::Browse("/".into(), 0)
                } else {
                    Action::Scan("/".into())
                });
            }
            self.mcp.menu(ui);
            ui.menu_button(format!("{} {}", icon::CPU, self.scan.threads), |ui| {
                ui.strong(tr!("Потоки сканирования", "Scan threads"));
                let setting = scan::thread_setting();
                let mut selected = setting;
                ui.selectable_value(&mut selected, 0, tr!("Автоматически", "Automatic"));
                ui.horizontal(|ui| {
                    for count in 1..=8 {
                        ui.selectable_value(&mut selected, count, count.to_string());
                    }
                });
                ui.small(tr!(
                    "Смена числа потоков перезапустит сканирование.",
                    "Changing the thread count restarts the scan."
                ));
                if selected != setting {
                    scan::set_threads(selected);
                    input.action = Some(Action::Scan(self.scan.root.clone()));
                    ui.close_menu();
                }
                ui.separator();
                let mut cache = scan::cache_enabled();
                if ui
                    .checkbox(
                        &mut cache,
                        tr!("Кешировать обзор диска", "Cache disk preview"),
                    )
                    .changed()
                {
                    scan::set_cache(cache);
                }
            });
            if button(ui, icon::HOUSE, tr!("Домашняя папка", "Home folder"), true)
                && let Some(home) = std::env::home_dir()
            {
                let available = home
                    .strip_prefix(&self.scan.root)
                    .ok()
                    .and_then(|relative| self.snapshot.as_ref()?.tree.find(relative))
                    .is_some();
                input.action = Some(if available {
                    Action::Browse(home, 0)
                } else {
                    Action::Scan(home)
                });
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(
                    ui,
                    icon::CLOUD_ARROW_DOWN,
                    tr!("Проверить обновления", "Check for updates"),
                    updates::start(),
                ) {
                    updates::check();
                }
                if button(
                    ui,
                    icon::ARROW_CLOCKWISE,
                    tr!("Сканировать заново  ⌘R", "Rescan  ⌘R"),
                    true,
                ) || refresh
                {
                    input.action = Some(Action::Scan(self.scan.root.clone()));
                }
                if ui
                    .add(
                        Button::new(localized!(
                            "{}  Выбрать папку…",
                            "{}  Choose folder…",
                            icon::FOLDER_OPEN
                        ))
                        .min_size(vec2(142.0, 32.0)),
                    )
                    .on_hover_text("⌘O")
                    .clicked()
                    || pick
                {
                    input.action = Some(Action::Pick);
                }
                let path = if self.path == Path::new("/") {
                    tr!("Системный диск", "Startup disk").into()
                } else {
                    self.path.display().to_string()
                };
                let rect = ui.available_rect_before_wrap().shrink2(vec2(8.0, 0.0));
                text(
                    ui.painter(),
                    rect.left_center(),
                    rect.width(),
                    path,
                    15.0,
                    WHITE,
                );
                if ui
                    .interact(rect, ui.id().with("path"), Sense::click())
                    .on_hover_text(tr!("Показать в Finder", "Show in Finder"))
                    .clicked()
                {
                    input.action = Some(Action::Reveal(self.path.clone()));
                }
            });
        });
    }

    fn status(&self, ui: &mut Ui, input: &mut Interaction) {
        let snapshot = self.snapshot.as_ref();
        let progress = snapshot.and_then(|s| s.scanning.as_deref());
        let interruption = self.scan.interruption();
        let scanning = interruption.is_none() && (snapshot.is_none() || progress.is_some());
        let folder = snapshot.and_then(|s| s.tree.folder.as_ref());
        let skipped = folder.map_or(0, |f| f.skipped);
        let fraction = snapshot.and_then(|s| s.fraction);
        if scanning {
            let frame = ui.max_rect();
            let bar = Rect::from_min_size(frame.min, vec2(frame.width(), 4.0));
            ui.painter().rect_filled(bar, 2.0, DIVIDER);
            let fill = if let Some(fraction) = fraction {
                bar.split_left_right_at_fraction(fraction).0
            } else {
                // У отдельной папки количество объектов заранее неизвестно.
                let offset = ui.input(|state| (state.time * 2.8).cos() as f32 * 0.39);
                ui.ctx().request_repaint();
                Rect::from_center_size(
                    bar.center() + vec2(offset * bar.width(), 0.0),
                    vec2(bar.width() * 0.22, bar.height()),
                )
            };
            ui.painter().rect_filled(fill, 2.0, ACCENT);
        }
        ui.horizontal_centered(|ui| {
            if let Some(state) = interruption {
                ui.label(if state == "paused" {tr!("Пауза","Paused")} else {tr!("Остановлено","Stopped")});
                if state == "paused" && ui.button(tr!("Продолжить","Resume")).clicked() {
                    self.scan.set_paused(false);
                }
            } else if scanning {
                ui.add(Spinner::new().size(14.0).color(ACCENT));
                ui.label(if snapshot.is_some_and(|s| s.cached) {
                    tr!("Кеш · обновление", "Cached · refreshing")
                } else {
                    tr!("Сканирование", "Scanning")
                });
                if let Some(fraction) = fraction {
                    ui.label(RichText::new(format!("≈ {:.0} %", fraction * 100.0)).color(ACCENT))
                        .on_hover_text(
                            tr!("Оценка по числу обработанных объектов и статистике файловой системы.", "Estimate based on the number of entries processed and volume statistics."),
                        );
                }
                let files = folder.map_or(0, |f| f.files);
                let bytes = snapshot.map_or(0, |s| s.tree.bytes);
                ui.label(localized!("Файлов {}  ·  {}", "Files {}  ·  {}", count(files), size(bytes)));
            } else {
                let watching = snapshot.is_some_and(|s| s.watching);
                let (rect, _) = ui.allocate_exact_size(vec2(11.0, 11.0), Sense::hover());
                let color = if watching {
                    Color32::from_rgb(74, 217, 162)
                } else {
                    ORANGE
                };
                ui.painter().circle_filled(rect.center(), 4.0, color);
                ui.label(if watching {
                    tr!("Автообновление", "Live updates")
                } else {
                    tr!("Наблюдение недоступно · ⌘R", "Live updates unavailable · ⌘R")
                });
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.access == Access::Limited
                    && ui
                        .button(
                            RichText::new(localized!("{}  Полный доступ", "{}  Full Disk Access", icon::LOCK_KEY))
                                .color(ORANGE),
                        )
                        .on_hover_text(tr!("Открыть настройки конфиденциальности и безопасности", "Open Privacy & Security settings"))
                        .clicked()
                {
                    input.action = Some(Action::Settings);
                }
                if skipped > 0 {
                    ui.label(
                        RichText::new(localized!(
                            "{}  Пропущено {}", "{}  Skipped {}",
                            icon::WARNING_CIRCLE,
                            count(skipped)
                        ))
                        .color(ORANGE),
                    )
                    .on_hover_text(tr!("Некоторые файлы или папки недоступны для чтения.", "Some files or folders could not be read."));
                }
                let rect = ui.available_rect_before_wrap().shrink2(vec2(8.0, 0.0));
                let hint = if scanning {
                    progress.unwrap_or(&self.scan.root).display().to_string()
                } else {
                    tr!("Клик по папке — открыть   ·   Правый клик — действия", "Click a folder to explore   ·   Right-click for actions").into()
                };
                text(
                    ui.painter(),
                    rect.left_center(),
                    rect.width(),
                    hint,
                    13.0,
                    MUTED,
                );
            });
        });
    }

    fn perform(&mut self, ctx: &Context, action: Option<Action>) {
        if let Some(action) = action
            && let Err(error) = self.act(ctx, action)
        {
            MessageDialog::new()
                .set_level(MessageLevel::Error)
                .set_title("DiskMap")
                .set_description(error)
                .show();
        }
    }
}

fn checked_target(scan: &Scan, path: &Path, remove: bool) -> Result<(u64, u64), String> {
    use std::os::unix::fs::MetadataExt;
    let relative = path
        .strip_prefix(&scan.root)
        .map_err(|_| tr!("Путь вне области сканирования", "Outside current scan"))?;
    if path.is_absolute() == false
        || path
            .to_string_lossy()
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
    {
        return Err(tr!("Недопустимый путь", "Invalid path").into());
    }
    if remove
        && (relative.as_os_str().is_empty()
            || std::env::home_dir().is_some_and(|home| home.starts_with(path))
            || scan.interruption().is_some())
    {
        return Err(tr!(
            "Нельзя удалить защищённый путь или удалять при остановленном сканировании",
            "Cannot remove a protected path or use an inactive scan"
        )
        .into());
    }
    let snapshot = scan
        .snapshot()
        .ok_or(tr!("Карта ещё не готова", "No snapshot"))?;
    let entry = snapshot.tree.find(relative).ok_or(tr!(
        "Объект больше не отображается на карте",
        "Item missing from map"
    ))?;
    let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
    if meta.is_symlink()
        || (meta.is_file() == false && meta.is_dir() == false)
        || meta.ino() != entry.inode
        || meta.is_dir() != entry.folder.is_some()
        || meta.dev() != scan.root.metadata().map_err(|e| e.to_string())?.dev()
        || path.canonicalize().map_err(|e| e.to_string())?.as_os_str() != path.as_os_str()
    {
        return Err(tr!(
            "Объект или путь изменился. Обновите карту.",
            "Item changed or path is not canonical"
        )
        .into());
    }
    Ok((entry.inode, entry.bytes))
}

fn confirm_remove(
    scan: &Scan,
    path: &Path,
    permanent: bool,
    selected_inode: Option<u64>,
) -> Result<Option<u64>, String> {
    let (inode, bytes) = checked_target(scan, path, true)?;
    if selected_inode.is_some_and(|selected| selected != inode) {
        return Err(tr!(
            "Объект изменился. Обновите карту.",
            "Item changed. Refresh the map."
        )
        .into());
    }
    let title = if selected_inode.is_some() {
        "DiskMap"
    } else {
        "DiskMap MCP"
    };
    let accept = if permanent {
        tr!("Удалить навсегда", "Delete permanently")
    } else {
        tr!("В Корзину", "Move to Trash")
    }
    .to_owned();
    let warning = if permanent {
        tr!(
            "Безвозвратное удаление вместе со всем содержимым, включая объекты вне карты. Отменить нельзя.",
            "Permanently delete all contents, including unmapped items. This cannot be undone."
        )
    } else {
        tr!(
            "Переместить объект со всем содержимым в Корзину?",
            "Move this item and all contents to the Trash?"
        )
    };
    let result = MessageDialog::new()
        .set_title(format!("{title} — {accept}"))
        .set_level(MessageLevel::Warning)
        .set_description(format!(
            "{warning}\n\n{}\n{}",
            path.display(),
            crate::size(bytes)
        ))
        .set_buttons(MessageButtons::OkCancelCustom(
            tr!("Отмена", "Cancel").into(),
            accept.clone(),
        ))
        .show();
    if result != MessageDialogResult::Custom(accept) {
        return Ok(None);
    }
    Ok(Some(inode))
}

fn remove_target(
    source: std::sync::Weak<Scan>,
    path: &Path,
    inode: u64,
    permanent: bool,
) -> Result<String, String> {
    let scan = source
        .upgrade()
        .ok_or(tr!("Область сканирования изменилась", "Scan changed"))?;
    if checked_target(&scan, path, true)?.0 != inode {
        return Err(tr!("Объект изменился", "Item changed").into());
    }
    let result = mac::remove_many(&[(path, inode)], permanent).remove(0);
    scan.changed(path);
    result.map(|_| {
        if permanent {
            "Deleted".into()
        } else {
            "Trashed".into()
        }
    })
}

impl eframe::App for DiskMap {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        updates::start();
        self.handle_mcp(ctx);
        if self.review_batch(ctx) {
            return;
        }
        let mut input = Interaction::default();
        if self.access != Access::Normal
            && ctx.input(|state| state.events.contains(&Event::WindowFocused(true)))
            && mac::disk_access_limited() == false
        {
            self.access = Access::Normal;
            self.restart(ctx, self.scan.root.clone());
        }
        if self.access == Access::Request {
            self.access_screen(ctx, &mut input);
            self.perform(ctx, input.action);
            return;
        }
        if self.menu == false
            && let Some(snapshot) = self.scan.display_snapshot()
        {
            self.snapshot = Some(snapshot);
        }
        let chrome = Frame::none()
            .fill(SURFACE)
            .inner_margin(Margin::symmetric(16.0, 0.0));
        TopBottomPanel::top("toolbar")
            .exact_height(60.0)
            .frame(chrome)
            .show(ctx, |ui| self.toolbar(ui, &mut input));
        TopBottomPanel::bottom("status")
            .exact_height(44.0)
            .frame(chrome)
            .show(ctx, |ui| self.status(ui, &mut input));
        let current = self
            .snapshot
            .as_ref()
            .filter(|snapshot| snapshot.unavailable == false)
            .map(|snapshot| {
                loop {
                    if let Ok(relative) = self.path.strip_prefix(&self.scan.root)
                        && let Some(folder) = snapshot
                            .tree
                            .find(relative)
                            .filter(|item| item.folder.is_some())
                    {
                        break folder;
                    }
                    if self.path.pop() == false {
                        break &snapshot.tree;
                    }
                }
            });
        SidePanel::left("sidebar")
            .exact_width(272.0)
            .resizable(false)
            .frame(Frame::none().fill(SURFACE).inner_margin(14.0))
            .show(ctx, |ui| {
                if self.snapshot.as_ref().is_some_and(|s| s.cached) {
                    ui.disable();
                }
                if let Some(current) = current {
                    sidebar(
                        ui,
                        current,
                        &self.path,
                        &mut self.filter,
                        self.jump.take(),
                        &mut input,
                    );
                }
            });
        CentralPanel::default()
            .frame(Frame::none().fill(BACKGROUND).inner_margin(12.0))
            .show(ctx, |ui| {
                if self.snapshot.as_ref().is_some_and(|s| s.cached) {
                    ui.disable();
                }
                if let Some(current) = current {
                    if let Some((total, free)) = self.snapshot.as_ref().and_then(|s| s.capacity) {
                        capacity(ui, total, free);
                    }
                    map::show(ui, current, &self.path, &mut input);
                } else if let Some(state) = self.scan.interruption() {
                    ui.centered_and_justified(|ui| {
                        ui.label(if state == "paused" {
                            tr!("Пауза", "Paused")
                        } else {
                            tr!("Сканирование остановлено", "Scan stopped")
                        })
                    });
                } else if self.snapshot.is_some() {
                    ui.painter().text(
                        ui.max_rect().center(),
                        Align2::CENTER_CENTER,
                        tr!(
                            "Папка недоступна. Выберите другую папку или диск.",
                            "Folder unavailable. Choose a different folder or volume."
                        ),
                        FontId::proportional(16.0),
                        ORANGE,
                    );
                } else {
                    let center = ui.available_rect_before_wrap().center();
                    ui.put(
                        Rect::from_center_size(center - vec2(0.0, 20.0), vec2(32.0, 32.0)),
                        Spinner::new().color(ACCENT),
                    );
                    ui.painter().text(
                        center + vec2(0.0, 20.0),
                        Align2::CENTER_CENTER,
                        tr!("Считываю размеры файлов…", "Reading file sizes…"),
                        FontId::proportional(16.0),
                        WHITE,
                    );
                }
            });
        if self.menu && input.menu == false {
            ctx.request_repaint()
        }
        self.menu = input.menu;
        self.perform(ctx, input.action);
    }
}

fn capacity(ui: &mut Ui, total: u64, free: u64) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 31.0), Sense::hover());
    let p = ui.painter();
    let used = total.saturating_sub(free);
    let center = rect.center().y - 3.0;
    let left = p.text(
        pos2(rect.left() + 2.0, center),
        Align2::LEFT_CENTER,
        localized!("Занято {} из {}", "{} used of {}", size(used), size(total)),
        FontId::proportional(14.0),
        WHITE,
    );
    let right = p.text(
        pos2(rect.right() - 2.0, center),
        Align2::RIGHT_CENTER,
        localized!("Свободно {}", "{} free", size(free)),
        FontId::proportional(14.0),
        MUTED,
    );
    let bar = Rect::from_min_max(
        pos2(left.right() + 15.0, center - 3.0),
        pos2(right.left() - 15.0, center + 3.0),
    );
    p.rect_filled(bar, 3.0, DIVIDER);
    p.rect_filled(
        bar.split_left_right_at_fraction(used as f32 / total.max(1) as f32)
            .0,
        3.0,
        ACCENT,
    );
}

fn sidebar(
    ui: &mut Ui,
    current: &Entry,
    path: &Path,
    filter: &mut String,
    jump: Option<usize>,
    input: &mut Interaction,
) {
    let folder = current.folder.as_ref().unwrap();
    ui.label(
        RichText::new(tr!("На карте", "Mapped size"))
            .color(MUTED)
            .size(14.0),
    );
    ui.label(RichText::new(size(current.bytes)).font(bold(30.0)));
    ui.label(
        RichText::new(localized!("Файлов  {}", "Files  {}", count(folder.files))).color(MUTED),
    );
    ui.add_space(9.0);
    ui.add(
        TextEdit::singleline(filter)
            .desired_width(f32::INFINITY)
            .margin(vec2(9.0, 7.0))
            .hint_text(localized!(
                "{}   Фильтр по имени",
                "{}   Filter by name",
                icon::MAGNIFYING_GLASS
            )),
    );
    ui.add_space(6.0);
    let query = filter.to_lowercase();
    let matches: Vec<_> = if query.is_empty() {
        Vec::new()
    } else {
        folder
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.name.to_string_lossy().to_lowercase().contains(&query))
            .map(|(index, _)| index)
            .collect()
    };
    let length = if query.is_empty() {
        folder.items.len()
    } else {
        matches.len()
    };
    let mut scroll = ScrollArea::vertical()
        .id_salt((path, &query))
        .auto_shrink([false, false]);
    ui.spacing_mut().item_spacing.y = 2.0;
    if let Some(index) = jump {
        scroll = scroll.vertical_scroll_offset(index as f32 * 43.0)
    }
    if length == 0 {
        ui.label(RichText::new(tr!("Нет объектов", "No items")).color(MUTED));
        return;
    }
    scroll.show_rows(ui, 41.0, length, |ui, rows| {
        for row in rows {
            let index = if query.is_empty() { row } else { matches[row] };
            let item = &folder.items[index];
            let target = path.join(item.name.as_ref());
            let (_, rect) = ui.allocate_space(vec2(ui.available_width() - 5.0, 41.0));
            let response = ui.interact(rect, ui.id().with(("row", &target)), Sense::click());
            let painter = ui.painter();
            if response.hovered() {
                painter.rect_filled(rect, 6.0, DIVIDER);
            }
            let shade = map::color(index).gamma_multiply(1.35);
            let y = rect.center().y - 3.0;
            let glyph = if item.folder.is_some() {
                icon::FOLDER
            } else {
                icon::FILE
            };
            painter.text(
                pos2(rect.left() + 5.0, y),
                Align2::LEFT_CENTER,
                glyph,
                FontId::proportional(18.0),
                shade,
            );
            let number = painter.text(
                pos2(rect.right() - 4.0, y),
                Align2::RIGHT_CENTER,
                size(item.bytes),
                FontId::proportional(13.0),
                WHITE,
            );
            text(
                painter,
                pos2(rect.left() + 30.0, y),
                number.left() - rect.left() - 36.0,
                item.name.to_string_lossy().into_owned(),
                14.0,
                WHITE,
            );
            let bar = Rect::from_min_max(
                pos2(rect.left() + 30.0, y + 14.0),
                pos2(rect.right() - 4.0, y + 17.0),
            );
            painter.rect_filled(bar, 1.5, DIVIDER);
            let ratio = item.bytes as f32 / current.bytes.max(1) as f32;
            painter.rect_filled(bar.split_left_right_at_fraction(ratio).0, 1.5, shade);
            input.item(response, &target, item);
        }
    });
}
