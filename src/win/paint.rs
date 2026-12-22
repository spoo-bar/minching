use super::app::{App, Control, FOLDER_LINK};
use super::frame::{self, BUTTONS};
use super::view::LINE_HEIGHT;
use crate::theme::Rgb;
use std::time::Instant;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dxgi::{DXGI_MWA_NO_ALT_ENTER, IDXGIFactory};
use windows::core::{Interface, Result};
use windows_canvas::{Brush, ColorF, DrawingSession, GpuDevice, Rect, SwapChain, Vector2};

const PARAGRAPH_GAP: f32 = 14.0;

pub struct Painter {
    chain: SwapChain,
    brush: Brush,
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
        Ok(Self { chain, brush })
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
        };
        session.clear(color(app.palette.page, 1.0));
        canvas.note(app);
        let opacity = app.chrome.opacity(Instant::now());
        if opacity > 0.0 {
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

struct Canvas<'a> {
    session: &'a DrawingSession<'a>,
    brush: &'a Brush,
}

impl Canvas<'_> {
    fn paint(&self, rgb: Rgb, opacity: f32) -> &Brush {
        self.brush.set_color(color(rgb, opacity));
        self.brush
    }

    fn note(&self, app: &mut App) {
        let palette = app.palette;
        let selection = app.selection().range();
        if !selection.is_empty() {
            for rect in app.range_rects(&selection) {
                self.session
                    .fill_rect(&rect, self.paint(palette.selection, 1.0));
            }
        }
        app.draw_text(|origin, layout| {
            self.session
                .draw_text_layout(origin, layout, self.paint(palette.text, 1.0));
        });
        if let Some(composing) = app.composing() {
            for rect in app.range_rects(&composing) {
                let y = rect.bottom - 5.0;
                let line = Rect::from_xywh(rect.left, y, rect.width(), 1.0);
                self.session.fill_rect(&line, self.paint(palette.text, 1.0));
            }
        }
        if app.text().len_chars() == 0 {
            self.hints(app);
        }
        if app.focused
            && let Some(rect) = app.caret_rect()
        {
            self.session
                .fill_rect(&rect, self.paint(palette.caret, 1.0));
        }
    }

    fn hints(&self, app: &App) {
        let body = &app.view().fonts().body;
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
            let fill = if app.hovered == Some(button) {
                palette.selection
            } else {
                palette.page
            };
            self.session.fill_rect(&rect, self.paint(fill, opacity));
            self.glyph(app, button, rect, self.paint(palette.text, opacity));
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
            self.session.draw_rect(&square, brush, stroke);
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
            Control::FolderLink => {}
        }
    }

    fn footer(&self, app: &mut App, opacity: f32) {
        let palette = app.palette;
        let offers_folder = app.offers_folder();
        let (label, ink, opacity) = if let Some(notice) = app.notice() {
            (notice, palette.text, 1.0)
        } else if opacity == 0.0 {
            return;
        } else if offers_folder {
            (FOLDER_LINK.into(), palette.text, opacity)
        } else {
            let label = match app.word_count() {
                1 => "1 word".into(),
                count => format!("{count} words"),
            };
            (label, palette.hint, opacity)
        };
        let rect = app.view().footer_label(&label);
        let behind = Rect::new(
            rect.left - 8.0,
            rect.top - 4.0,
            rect.right + 8.0,
            rect.bottom + 4.0,
        );
        self.session
            .fill_rect(&behind, self.paint(palette.page, opacity));
        let ink = self.paint(ink, opacity);
        let font = &app.view().fonts().footer;
        // Rounded up, because a label measured to fit exactly could still be cut short.
        let room = Rect {
            right: rect.right.ceil() + 1.0,
            ..rect
        };
        self.session.draw_text(&label, font, &room, ink);
        if offers_folder {
            let y = app.view().snap(rect.bottom - 3.0);
            let underline = Rect::from_xywh(rect.left, y, rect.width(), 1.0);
            self.session.fill_rect(&underline, ink);
        }
    }
}
