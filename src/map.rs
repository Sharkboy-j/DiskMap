use crate::{Action, Interaction, scan::Entry, size, text};
use eframe::egui::{self, Align2, Color32, FontId, Rect, Sense, Ui, pos2, vec2};
use egui_phosphor::regular as icon;
use std::path::Path;

const COLORS: [Color32; 8] = [
    Color32::from_rgb(52, 107, 196),
    Color32::from_rgb(15, 137, 130),
    Color32::from_rgb(134, 87, 190),
    Color32::from_rgb(194, 100, 54),
    Color32::from_rgb(178, 72, 115),
    Color32::from_rgb(38, 129, 165),
    Color32::from_rgb(85, 130, 73),
    Color32::from_rgb(98, 97, 182),
];

pub fn color(index: usize) -> Color32 {
    COLORS[index % COLORS.len()]
}

struct Region<'a> {
    path: &'a Path,
    items: &'a [Entry],
    start: usize,
    bytes: u64,
    depth: usize,
    palette: usize,
}

pub fn show(ui: &mut Ui, current: &Entry, path: &Path, interaction: &mut Interaction) {
    let rect = ui.available_rect_before_wrap();
    let items = &current.folder.as_ref().unwrap().items;
    let end = items.partition_point(|item| item.bytes > 0);
    if end == 0 {
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            tr!("Нет данных о занятом месте", "No disk usage data"),
            FontId::proportional(16.0),
            crate::MUTED,
        );
        return;
    }
    Region {
        path,
        items: &items[..end],
        start: 0,
        bytes: current.bytes,
        depth: 0,
        palette: 0,
    }
    .draw(ui, rect, interaction);
}

impl Region<'_> {
    fn draw(&self, ui: &mut Ui, rect: Rect, interaction: &mut Interaction) {
        if self.items.len() == 1 {
            self.tile(ui, rect, interaction);
            return;
        }

        // Разрез вдоль длинной стороны, как можно ближе к половине суммарного размера.
        let mut count = 1;
        let mut first = self.items[0].bytes;
        while count < self.items.len() - 1 && first + self.items[count].bytes / 2 < self.bytes / 2 {
            first += self.items[count].bytes;
            count += 1;
        }
        let fraction = first as f32 / self.bytes as f32;
        let across = rect.split_left_right_at_fraction(fraction);
        let down = rect.split_top_bottom_at_fraction(fraction);
        let candidates = if rect.width() / 1.65 >= rect.height() {
            [across, down]
        } else {
            [down, across]
        };
        let fits = |r: Rect| r.width() >= 58.0 && r.height() >= 35.0;
        let compact = |r: Rect| r.width() >= 48.0 && r.height() >= 21.0;
        let split = candidates
            .into_iter()
            .find(|&(a, b)| fits(a) && fits(b))
            .or_else(|| {
                candidates
                    .into_iter()
                    .find(|&(a, b)| compact(a) && compact(b))
            });
        if let Some((left, right)) = split {
            Self {
                items: &self.items[..count],
                bytes: first,
                ..*self
            }
            .draw(ui, left, interaction);
            Self {
                items: &self.items[count..],
                bytes: self.bytes - first,
                start: self.start + count,
                ..*self
            }
            .draw(ui, right, interaction);
        } else if count == 1 && fraction > 0.85 {
            self.tile(ui, rect, interaction);
        } else {
            let frame = rect.shrink(1.5);
            let response = ui.interact(
                frame,
                ui.id().with(("rest", self.path, self.start)),
                Sense::click(),
            );
            let shade = color(self.palette + self.start).gamma_multiply(if response.hovered() {
                0.85
            } else {
                0.54
            });
            ui.painter().rect_filled(frame, 5.0, shade);
            let name = localized!("Ещё {}", "{} more", self.items.len());
            labels(ui, frame, &name, self.bytes, false);
            if response.clicked() {
                interaction.action = Some(Action::Browse(self.path.to_owned(), self.start));
            }
            response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(localized!(
                    "{name} · {}\nПоказать в списке",
                    "{name} · {}\nShow in list",
                    size(self.bytes)
                ));
        }
    }

    fn tile(&self, ui: &mut Ui, rect: Rect, interaction: &mut Interaction) {
        let item = &self.items[0];
        let path = self.path.join(item.name.as_ref());
        let frame = rect.shrink(1.5);
        let index = self.palette + self.start;
        let shade = color(index);
        let children = item
            .folder
            .as_ref()
            .map_or(&[][..], |folder| &folder.items[..]);
        let nested = self.depth < 4
            && frame.width() >= 172.0
            && frame.height() >= 122.0
            && children.first().is_some_and(|entry| entry.bytes > 0);
        let hit = if nested {
            Rect::from_min_size(frame.min, vec2(frame.width(), 28.0))
        } else {
            frame
        };
        let response = ui.interact(hit, ui.id().with(("tile", &path)), Sense::click());
        let highlighted = response.hovered()
            || interaction.hover.as_deref() == Some(&path)
            || response.context_menu_opened();
        let fill = if nested {
            shade.gamma_multiply(0.52)
        } else {
            shade
        };
        let painter = ui.painter();
        painter.rect_filled(frame, 6.0, fill);
        if highlighted {
            painter.rect_filled(frame, 6.0, Color32::from_white_alpha(26));
        }
        let name = item.name.to_string_lossy();
        if nested {
            let center = hit.center().y;
            let right = painter.text(
                pos2(hit.right() - 9.0, center),
                Align2::RIGHT_CENTER,
                size(item.bytes),
                crate::bold(13.0),
                Color32::WHITE,
            );
            text(
                painter,
                pos2(hit.left() + 8.0, center),
                right.left() - hit.left() - 22.0,
                format!("{}  {name}", icon::FOLDER),
                13.0,
                Color32::WHITE,
            );
            let mut inside = frame.shrink(2.0);
            inside.min.y = hit.bottom();
            let end = children.partition_point(|entry| entry.bytes > 0);
            Region {
                path: &path,
                items: &children[..end],
                bytes: item.bytes,
                start: 0,
                depth: self.depth + 1,
                palette: index + 1,
            }
            .draw(ui, inside, interaction);
        } else {
            labels(ui, frame, &name, item.bytes, item.folder.is_some());
        }
        if highlighted {
            ui.painter().rect_stroke(frame, 6.0, (1.5, Color32::WHITE));
        }
        interaction.item(response, &path, item);
    }
}

fn labels(ui: &Ui, frame: Rect, name: &str, bytes: u64, directory: bool) {
    let painter = ui.painter().with_clip_rect(frame);
    let scale = (frame.width() / 8.0)
        .min(frame.height() / 3.5)
        .clamp(11.0, 27.0);
    let center = frame.center();
    let width = frame.width() - 6.0;
    let number = size(bytes);
    let mut font = crate::bold(scale);
    let mut line = painter.layout_no_wrap(number.clone(), font.clone(), Color32::WHITE);
    if line.size().x > width {
        font.size *= width / line.size().x;
        line = painter.layout_no_wrap(number, font, Color32::WHITE);
    }
    if frame.height() < 32.0 {
        painter.galley(center - line.size() / 2.0, line, Color32::WHITE);
        return;
    }
    let name_size = (scale * 0.68).clamp(10.0, 16.0);
    let gap = if frame.height() > 60.0 { 4.0 } else { 0.0 };
    let top = center.y - (name_size + gap + line.size().y) / 2.0;
    let label = if directory && width > 88.0 {
        format!("{}  {name}", icon::FOLDER)
    } else {
        name.into()
    };
    let galley = crate::truncated(
        &painter,
        label,
        name_size,
        width,
        Color32::from_white_alpha(224),
    );
    painter.galley(
        pos2(center.x - galley.size().x / 2.0, top),
        galley,
        Color32::WHITE,
    );
    painter.galley(
        pos2(center.x - line.size().x / 2.0, top + name_size + gap),
        line,
        Color32::WHITE,
    );
}
