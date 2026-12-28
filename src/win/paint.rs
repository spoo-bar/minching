//! Draws a frame: the note or the search, the window buttons and the footer.

use super::app::{App, Control, FOLDER_LINK, Target, Titles};
use super::frame::{self, BUTTONS};
use super::paragraph::{Checkbox, Paragraph};
use super::search::{ROW_LINE, ROW_PADDING, Row};
use super::system;
use super::view::{FOOTER_HEIGHT, FOOTER_MARGIN, LINE_HEIGHT};
use crate::date::Date;
use crate::theme::{Palette, Rgb};
use std::cell::RefCell;
use std::ops::Range;
use std::time::{Instant, SystemTime};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush};
use windows::Win32::Graphics::DirectWrite::{DWRITE_TEXT_RANGE, IDWriteTextLayout};
use windows::Win32::Graphics::Dxgi::{DXGI_MWA_NO_ALT_ENTER, IDXGIFactory};
use windows::core::{Interface, Result};
use windows_canvas::{
    Bitmap, Brush, ColorF, DrawingSession, GpuDevice, Rect, RoundedRect, SwapChain, Vector2,
};
use windows_text::{FontWeight, TextLayout};

/// Fluent's radius for controls inside a window.
const CORNER: f32 = 4.0;
/// Windows shows every Close button like this under the mouse, in both modes.
const CLOSE_FILL: Rgb = Rgb(0xC4, 0x2B, 0x1C);
const CLOSE_INK: Rgb = Rgb(0xFF, 0xFF, 0xFF);
const PARAGRAPH_GAP: f32 = 14.0;
/// Between a key and what it does, and between that and the next key.
const AFTER_KEY: f32 = 7.0;
const BETWEEN: f32 = 14.0;
const GENERAL_KEYS: [(&str, &str); 2] = [("Ctrl K", "Find or create"), ("Ctrl D", "Today")];

/// The wave below misspelled words, with the colour and scale that it was made for.
type Wave = ((Rgb, f32), Bitmap);

pub struct Painter {
    chain: SwapChain,
    brush: Brush,
    wave: RefCell<Option<Wave>>,
}

impl Painter {
    /// A window can have only one swap chain, so drop an old painter first.
    pub fn new(device: &GpuDevice, hwnd: HWND) -> Result<Self> {
        let (width, height) = frame::client_size(hwnd);
        // SAFETY: the shell drops its painter when the window is destroyed.
        let mut chain =
            unsafe { device.create_swap_chain_for_hwnd(hwnd.0, width.max(1), height.max(1))? };
        // Otherwise Alt+Enter switches to exclusive full screen, which is meant for games.
        let factory: IDXGIFactory = device.dxgi_factory().cast()?;
        unsafe { factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER)? };
        let dpi = frame::scale(hwnd) * 96.0;
        chain.set_dpi(dpi, dpi);
        let brush = chain.create_solid_brush(ColorF::BLACK)?;
        Ok(Self {
            chain,
            brush,
            wave: RefCell::default(),
        })
    }

    pub fn resized(mut self, hwnd: HWND) -> Result<Self> {
        let (width, height) = frame::client_size(hwnd);
        self.chain.resize(width, height)?;
        let dpi = frame::scale(hwnd) * 96.0;
        self.chain.set_dpi(dpi, dpi);
        Ok(self)
    }

    /// Draws and presents one frame. `false` means the graphics device was lost.
    pub fn draw(&mut self, app: &mut App) -> Result<bool> {
        let session = self.chain.begin_draw()?;
        let canvas = Canvas {
            session: &session,
            brush: &self.brush,
            wave: &self.wave,
            scale: app.view().scale(),
        };
        session.clear(color(app.palette.page, 1.0));
        canvas.note(app)?;
        let opacity = app.chrome.opacity(Instant::now());
        if opacity > 0.0 && !app.is_quick {
            canvas.buttons(app, opacity);
        }
        canvas.footer(app, opacity);
        drop(session);
        self.chain.present()
    }
}

fn color(Rgb(r, g, b): Rgb, opacity: f32) -> ColorF {
    ColorF {
        a: opacity,
        ..ColorF::from_rgb8(r, g, b)
    }
}

/// A wave as wide as the text column, in premultiplied BGRA, with its size in pixels.
fn wave_pixels(Rgb(red, green, blue): Rgb, scale: f32) -> (Vec<u8>, u32, u32) {
    const WIDTH: f32 = 640.0;
    const HEIGHT: f32 = 4.0;
    const STROKE: f32 = 1.0;
    let (width, height) = (
        (WIDTH * scale).ceil() as u32,
        (HEIGHT * scale).ceil() as u32,
    );
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for row in 0..height {
        for column in 0..width {
            let (x, y) = ((column as f32 + 0.5) / scale, (row as f32 + 0.5) / scale);
            // It goes up and down by 2 at 45 degrees.
            let line = 1.0 + (x % 4.0 - 2.0).abs();
            let distance = (y - line).abs() * std::f32::consts::FRAC_1_SQRT_2;
            let covered = ((STROKE / 2.0 - distance) * scale + 0.5).clamp(0.0, 1.0);
            let part = |channel: u8| (f32::from(channel) * covered).round() as u8;
            pixels.extend([part(blue), part(green), part(red), part(255)]);
        }
    }
    (pixels, width, height)
}

/// A title that leaves room for the rest of the footer.
fn shorten(title: &str) -> String {
    const LONGEST: usize = 40;
    if title.chars().count() <= LONGEST {
        return title.into();
    }
    let start: String = title.chars().take(LONGEST - 1).collect();
    format!("{}\u{2026}", start.trim_end())
}

fn notes(count: usize) -> String {
    match count {
        1 => "1 note".into(),
        count => format!("{count} notes"),
    }
}

/// What a row of the search says, and the note at its right end.
fn row_texts(row: &Row, today: Date) -> (String, String) {
    match row {
        Row::Note(found) => {
            let date = system::local_date(found.note.modified);
            (found.note.title.clone(), date.label(today))
        }
        Row::Tag(tag, count) => (format!("#{tag}"), notes(*count)),
        Row::CreateTagged(tag) => (format!("New note with #{tag}"), "Ctrl Enter".into()),
        Row::Delete(title) => (
            format!("Delete \u{201c}{title}\u{201d}"),
            "To the Recycle Bin".into(),
        ),
        Row::Create(title) => (
            format!("Create \u{201c}{title}\u{201d}"),
            "Ctrl Enter".into(),
        ),
    }
}

/// A key or what it does, on one line of the footer.
fn key_layout(text: &str, app: &App) -> TextLayout {
    TextLayout::new(text, &app.view().fonts().footer, 1000.0, FOOTER_HEIGHT)
}

fn set_brush(
    layout: &TextLayout,
    range: &Range<usize>,
    brush: &ID2D1SolidColorBrush,
) -> Result<()> {
    let units = |text: &str| text.encode_utf16().count() as u32;
    let range = DWRITE_TEXT_RANGE {
        startPosition: units(&layout.text()[..range.start]),
        length: units(&layout.text()[range.clone()]),
    };
    unsafe {
        layout
            .as_interface::<IDWriteTextLayout>()
            .SetDrawingEffect(brush, range)
    }
}

struct Canvas<'a> {
    session: &'a DrawingSession<'a>,
    brush: &'a Brush,
    wave: &'a RefCell<Option<Wave>>,
    scale: f32,
}

impl Canvas<'_> {
    fn paint(&self, rgb: Rgb, opacity: f32) -> &Brush {
        self.brush.set_color(color(rgb, opacity));
        self.brush
    }

    fn note(&self, app: &mut App) -> Result<()> {
        let palette = app.palette;
        let selection = app.selection().range();
        if !selection.is_empty() {
            for rect in app.range_rects(&selection) {
                self.session
                    .fill_rect(&rect, self.paint(palette.selection, 1.0));
            }
        }
        let dim = self.new_brush(palette.hint)?;
        let mut drawn = Ok(());
        app.draw_text(|origin, paragraph, titles| {
            let result = self.paragraph(origin, paragraph, titles, palette, &dim);
            if drawn.is_ok() {
                drawn = result;
            }
        });
        drawn?;
        let words = app.misspelled_rects();
        if !words.is_empty() {
            self.waves(&words, palette)?;
        }
        if let Some(composing) = app.composing() {
            for rect in app.range_rects(&composing) {
                let y = rect.bottom - 5.0;
                let line = Rect::from_xywh(rect.left, y, rect.width(), 1.0);
                self.session.fill_rect(&line, self.paint(palette.text, 1.0));
            }
        }
        if app.searching() {
            if app.text().len_chars() == 0 {
                let view = app.view();
                let ink = self.paint(palette.hint, 1.0);
                let format = &view.fonts().query.format;
                self.session
                    .draw_text("Find or create", format, &view.text_area(), ink);
            }
            self.rows(app)?;
        } else if app.text().len_chars() == 0 {
            self.hints(app);
        }
        if let Some((rest, area, format)) = app.suggested_text() {
            let ink = self.paint(palette.hint, 1.0);
            self.session.draw_text(&rest, &format, &area, ink);
        }
        if app.focused
            && let Some(rect) = app.caret_rect()
        {
            self.session
                .fill_rect(&rect, self.paint(palette.accent, 1.0));
        }
        Ok(())
    }

    /// Marks misspelled words. A picture of the wave is much faster to draw than its many lines.
    fn waves(&self, words: &[Rect], palette: Palette) -> Result<()> {
        const BELOW_BASELINE: f32 = 1.5;
        let mut wave = self.wave.borrow_mut();
        let key = (palette.accent, self.scale);
        let picture = match &mut *wave {
            Some((drawn, picture)) if *drawn == key => picture,
            wave => {
                let (pixels, width, height) = wave_pixels(palette.accent, self.scale);
                let picture = self.session.create_bitmap(&pixels, width, height)?;
                &mut wave.insert((key, picture)).1
            }
        };
        let snap = |dips: f32| (dips * self.scale).round() / self.scale;
        let (width, height) = (picture.width() / self.scale, picture.height() / self.scale);
        for word in words {
            let (left, top) = (snap(word.left), snap(word.bottom + BELOW_BASELINE));
            let whole = Rect::from_xywh(left, top, width, height);
            let part = Rect::from_xywh(left, top, word.width().min(width), height);
            self.session.with_clip(&part, || {
                self.session.draw_bitmap(picture, &whole, 1.0);
            });
        }
        Ok(())
    }

    /// For parts of a layout. windows-canvas gives no access to its own brushes for that.
    fn new_brush(&self, rgb: Rgb) -> Result<ID2D1SolidColorBrush> {
        let ColorF { r, g, b, a } = color(rgb, 1.0);
        let context: &ID2D1DeviceContext = self.session.as_interface();
        unsafe { context.CreateSolidColorBrush(&D2D1_COLOR_F { r, g, b, a }, None) }
    }

    fn paragraph(
        &self,
        origin: Vector2,
        paragraph: &Paragraph,
        titles: &Titles,
        palette: Palette,
        dim: &ID2D1SolidColorBrush,
    ) -> Result<()> {
        let at = |x| Vector2 {
            x: origin.x + x,
            y: origin.y,
        };
        if let Some((x, symbols)) = paragraph.symbols() {
            let ink = self.paint(palette.hint, 1.0);
            self.session.draw_text_layout(at(x), symbols, ink);
        }
        if let Some(checkbox) = paragraph.checkbox() {
            self.checkbox(origin, checkbox, palette);
        }
        for range in &paragraph.dimmed {
            set_brush(&paragraph.body, range, dim)?;
        }
        let ink = self.paint(palette.text, 1.0);
        let body = at(paragraph.body_x);
        self.session.draw_text_layout(body, &paragraph.body, ink);
        let snap = |dips: f32| (dips * self.scale).round() / self.scale;
        let thin = snap(1.0).max(1.0 / self.scale);
        for (line, link) in paragraph.underlines() {
            const DOTS: f32 = 3.0;
            let (left, y) = (snap(origin.x + line.left), snap(origin.y + line.top));
            let line = Rect::from_xywh(left, y, line.width(), thin);
            let ink = self.paint(palette.hint, 1.0);
            if link.is_none_or(|title| titles.exist(title)) {
                self.session.fill_rect(&line, ink);
                continue;
            }
            for dot in 0..(line.width() / DOTS) as usize {
                let x = snap(line.left + dot as f32 * DOTS);
                self.session
                    .fill_rect(&Rect::from_xywh(x, line.top, thin, thin), ink);
            }
        }
        Ok(())
    }

    fn checkbox(&self, origin: Vector2, Checkbox { area, done, .. }: Checkbox, palette: Palette) {
        const STROKE: f32 = 1.0;
        let area = area.offset(origin.x, origin.y);
        if done {
            let ink = self.paint(palette.accent, 1.0);
            self.session
                .fill_rounded_rect(&RoundedRect::uniform(area, CORNER), ink);
            let point = |x, y| Vector2 {
                x: area.left + x,
                y: area.top + y,
            };
            // The accent has enough contrast with the page, so the page's colour is readable on it.
            let tick = self.paint(palette.page, 1.0);
            let corner = point(8.5, 13.5);
            self.session.draw_line(point(5.0, 10.0), corner, tick, 1.5);
            self.session.draw_line(corner, point(15.0, 7.0), tick, 1.5);
            return;
        }
        let edge = Rect::new(
            area.left + STROKE / 2.0,
            area.top + STROKE / 2.0,
            area.right - STROKE / 2.0,
            area.bottom - STROKE / 2.0,
        );
        let edge = RoundedRect::uniform(edge, CORNER - STROKE / 2.0);
        let ink = self.paint(palette.hint, 1.0);
        self.session.draw_rounded_rect(&edge, ink, STROKE);
    }

    fn rows(&self, app: &mut App) -> Result<()> {
        let palette = app.palette;
        let fonts = app.view().fonts().clone();
        let today = system::local_date(SystemTime::now());
        for (row, rect, selected) in app.rows() {
            if selected {
                const MARK: Vector2 = Vector2 { x: 3.0, y: 16.0 };
                let ink = self.paint(palette.subtle, 1.0);
                self.session
                    .fill_rounded_rect(&RoundedRect::uniform(rect, CORNER), ink);
                let y = rect.top + (rect.height() - MARK.y) / 2.0;
                let mark = Rect::from_xywh(rect.left, y, MARK.x, MARK.y);
                let ink = self.paint(palette.accent, 1.0);
                self.session
                    .fill_rounded_rect(&RoundedRect::uniform(mark, MARK.x / 2.0), ink);
            }
            let (label, note) = row_texts(row, today);
            let left = rect.left + ROW_PADDING.x;
            let right = rect.right - ROW_PADDING.x;
            let top = rect.top + ROW_PADDING.y;
            let note = TextLayout::new(&note, &fonts.date, right - left, ROW_LINE);
            let note_x = right - note.metrics().width;
            let ink = self.paint(palette.hint, 1.0);
            self.session
                .draw_text_layout(Vector2 { x: note_x, y: top }, &note, ink);
            let room = (note_x - 24.0 - left).max(1.0);
            let at = |line: f32| Vector2 {
                x: left,
                y: top + line * ROW_LINE,
            };
            let label = TextLayout::new(&label, &fonts.row, room, ROW_LINE);
            let ink = self.paint(palette.text, 1.0);
            self.session.draw_text_layout(at(0.0), &label, ink);

            if let Row::Note(found) = row
                && let Some(excerpt) = found.excerpt()
            {
                let mut text = TextLayout::new(&excerpt.text, &fonts.excerpt, room, ROW_LINE);
                text.set_font_weight(excerpt.found.clone(), FontWeight::BOLD);
                set_brush(&text, &excerpt.found, &self.new_brush(palette.text)?)?;
                let ink = self.paint(palette.hint, 1.0);
                self.session.draw_text_layout(at(1.0), &text, ink);
            }
        }
        Ok(())
    }

    fn hints(&self, app: &App) {
        let body = &app.view().fonts().body.format;
        let mut area = app.view().text_area();
        let hint = self.paint(app.palette.hint, 1.0);
        self.session.draw_text("Start writing", body, &area, hint);
        if let Some(folder) = app.new_note_folder() {
            let text = format!("Your notes are saved as you type, as Markdown files in {folder}.");
            area.top += LINE_HEIGHT + PARAGRAPH_GAP;
            self.session.draw_text(&text, body, &area, hint);
        }
    }

    fn buttons(&self, app: &App, opacity: f32) {
        let palette = app.palette;
        for button in BUTTONS {
            let rect = frame::button_rect(button, app.view().size().x);
            let (fill, ink) = match app.hovered {
                Some(Control::Close) if button == Control::Close => (CLOSE_FILL, CLOSE_INK),
                Some(hovered) if button == hovered => (palette.subtle, palette.text),
                _ => (palette.page, palette.text),
            };
            self.session.fill_rect(&rect, self.paint(fill, opacity));
            self.glyph(app, button, rect, self.paint(ink, opacity));
        }
    }

    fn glyph(&self, app: &App, button: Control, rect: Rect, brush: &Brush) {
        let view = app.view();
        let x = view.snap(rect.left + (rect.width() - 10.0) / 2.0);
        let y = view.snap(rect.top + (rect.height() - 10.0) / 2.0);
        let stroke = view.snap(1.0).max(1.0 / view.scale());
        let line = |(x0, y0): (f32, f32), (x1, y1): (f32, f32)| {
            let from = Vector2 {
                x: x + x0,
                y: y + y0,
            };
            let to = Vector2 {
                x: x + x1,
                y: y + y1,
            };
            self.session.draw_line(from, to, brush, stroke);
        };
        let square = |x0, y0, size| {
            let square = Rect::from_xywh(x + x0, y + y0, size, size);
            let square = RoundedRect::uniform(square, 1.5);
            self.session.draw_rounded_rect(&square, brush, stroke);
        };
        match button {
            Control::Minimize => line((0.0, 5.5), (10.0, 5.5)),
            Control::Maximize if app.maximized => {
                square(0.5, 2.5, 7.0);
                line((2.5, 0.5), (10.0, 0.5));
                line((9.5, 0.5), (9.5, 8.0));
            }
            Control::Maximize => square(0.5, 0.5, 9.0),
            Control::Close => {
                line((0.0, 0.0), (10.0, 10.0));
                line((10.0, 0.0), (0.0, 10.0));
            }
            Control::FolderLink | Control::Row(_) => {}
        }
    }

    /// Shows what keys do, on one line that starts where `place` puts a line of that width.
    /// Returns where it ends.
    fn keys(
        &self,
        keys: &[(&str, &str)],
        app: &App,
        opacity: f32,
        place: impl FnOnce(f32) -> Vector2,
    ) -> f32 {
        struct Part {
            layout: TextLayout,
            ink: Rgb,
            width: f32,
            gap: f32,
        }
        let palette = app.palette;
        let part = |text, ink, gap| {
            let layout = key_layout(text, app);
            let width = layout.metrics().width;
            Part {
                layout,
                ink,
                width,
                gap,
            }
        };
        let parts: Vec<_> = keys
            .iter()
            .flat_map(|&(key, action)| {
                [
                    part(key, palette.text, AFTER_KEY),
                    part(action, palette.hint, BETWEEN),
                ]
            })
            .collect();
        let width = parts.iter().map(|part| part.width + part.gap).sum::<f32>() - BETWEEN;
        let mut at = place(width);
        let behind = Rect::from_xywh(at.x - 8.0, at.y - 4.0, width + 16.0, 28.0);
        self.session
            .fill_rect(&behind, self.paint(palette.page, opacity));
        for part in &parts {
            let ink = self.paint(part.ink, opacity);
            self.session.draw_text_layout(at, &part.layout, ink);
            at.x += part.width + part.gap;
        }
        at.x - BETWEEN
    }

    /// Shows keys at the left end of the footer. Returns where they end.
    fn keys_at_left(&self, keys: &[(&str, &str)], app: &App, opacity: f32) -> f32 {
        let place = Vector2 {
            x: FOOTER_MARGIN,
            y: app.view().footer_top(),
        };
        self.keys(keys, app, opacity, |_| place)
    }

    /// Shows keys at the right end of the footer. Leaves out the last ones that do not fit after
    /// `end`, where the left part ends.
    fn keys_at_right(&self, keys: &[(&str, &str)], app: &App, opacity: f32, end: f32) {
        let right = app.view().size().x - FOOTER_MARGIN;
        let room = right - (end + 24.0);
        let width = |keys: &[(&str, &str)]| -> f32 {
            let texts = keys.iter().flat_map(|&(key, action)| [key, action]);
            let texts: f32 = texts
                .map(|text| key_layout(text, app).metrics().width)
                .sum();
            texts + keys.len() as f32 * (AFTER_KEY + BETWEEN) - BETWEEN
        };
        let fitting = (1..=keys.len())
            .rev()
            .find(|&count| width(&keys[..count]) <= room);
        if let Some(count) = fitting {
            let place = |width| Vector2 {
                x: right - width,
                y: app.view().footer_top(),
            };
            self.keys(&keys[..count], app, opacity, place);
        }
    }

    /// The line at the bottom. A notice comes first, and most of the rest fades with `opacity`.
    fn footer(&self, app: &mut App, opacity: f32) {
        if let Some(notice) = app.notice() {
            self.footer_label(app, &notice, app.palette.text, 1.0);
        } else if app.is_quick {
            let end = self.keys_at_left(&[("Esc", "Save and close")], app, 1.0);
            self.keys_at_right(&[("Ctrl O", "Open full size")], app, 1.0, end);
        } else if app.searching() {
            let end =
                self.keys_at_left(&[("Enter", "Open"), ("Esc", "Back to your note")], app, 1.0);
            let keys = [("#", "Browse hashtags"), ("Ctrl D", "Today")];
            self.keys_at_right(&keys, app, 1.0, end);
        } else if let Some(next) = app.next_suggestion() {
            let next = next.map(|name| format!("Try {}", shorten(name)));
            let mut keys = vec![("Tab", "Complete")];
            keys.extend(next.as_deref().map(|next| ("Down", next)));
            self.keys_at_left(&keys, app, 1.0);
        } else if opacity > 0.0 {
            self.note_footer(app, opacity);
        }
    }

    /// What there is to say about a note while nothing else is going on.
    fn note_footer(&self, app: &mut App, opacity: f32) {
        let end = if let Some(target) = app.target_at_caret() {
            let action = match target {
                Target::Tag(tag, count) => format!("{} with #{tag}", notes(count)),
                Target::Note(title) => format!("Open {}", shorten(&title)),
                Target::NoNote(title) => format!("Create {}", shorten(&title)),
            };
            self.keys_at_left(&[("Ctrl Enter", &action)], app, opacity)
        } else if app.offers_folder() {
            let label = self.footer_label(app, FOLDER_LINK, app.palette.text, opacity);
            let y = app.view().snap(label.bottom - 3.0);
            let underline = Rect::from_xywh(label.left, y, label.width(), 1.0);
            let ink = self.paint(app.palette.hint, opacity);
            self.session.fill_rect(&underline, ink);
            self.way_back(app, opacity, label.right)
        } else {
            let label = match app.word_count() {
                1 => "1 word".into(),
                count => format!("{count} words"),
            };
            let label = self.footer_label(app, &label, app.palette.hint, opacity);
            self.way_back(app, opacity, label.right)
        };
        self.keys_at_right(&GENERAL_KEYS, app, opacity, end);
    }

    /// Shows a text at the left end of the footer. Returns where it is.
    fn footer_label(&self, app: &App, label: &str, ink: Rgb, opacity: f32) -> Rect {
        let rect = app.view().footer_label(label);
        let behind = Rect::new(
            rect.left - 8.0,
            rect.top - 4.0,
            rect.right + 8.0,
            rect.bottom + 4.0,
        );
        self.session
            .fill_rect(&behind, self.paint(app.palette.page, opacity));
        // Rounded up, because a label measured to fit exactly could still be cut short.
        let room = Rect {
            right: rect.right.ceil() + 1.0,
            ..rect
        };
        let font = &app.view().fonts().footer;
        self.session
            .draw_text(label, font, &room, self.paint(ink, opacity));
        rect
    }

    /// Shows the key that leads to the day before or to the previous note, if there is one, after
    /// `end`. Returns where the left part of the footer ends then.
    fn way_back(&self, app: &App, opacity: f32, end: f32) -> f32 {
        let day = app.earlier_day().map(|title| ("Alt Up", title));
        let back = || app.previous_title().map(|title| ("Alt Left", title));
        let Some((key, title)) = day.or_else(back) else {
            return end;
        };
        let place = Vector2 {
            x: end + 24.0,
            y: app.view().footer_top(),
        };
        self.keys(&[(key, &shorten(&title))], app, opacity, |_| place)
    }
}
