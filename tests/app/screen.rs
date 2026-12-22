//! What the user sees of the window: its pixels, and colours to look for in them.

use super::session::Session;
use std::path::Path;
use std::{env, fs};
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

pub type Color = [u8; 3];

/// The client area as it was on the screen.
pub struct Shot {
    width: usize,
    height: usize,
    scale: f32,
    pixels: Vec<Color>,
}

/// An area in DIPs from the top left of the window.
pub struct Area {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Shot {
    /// Takes a picture once the window has come to rest, and keeps it as `name`.bmp for people
    /// if `MINCHING_SCREENSHOTS` names a folder.
    pub fn take(session: &Session, name: &str) -> Self {
        session.wait_until_idle();
        assert!(session.is_in_front(), "another window covers Minching");
        let mut size = RECT::default();
        let mut origin = POINT::default();
        unsafe {
            GetClientRect(session.window, &mut size).unwrap();
            let _ = ClientToScreen(session.window, &mut origin);
            let _ = DwmFlush();
        }
        let shot = Self {
            width: size.right as usize,
            height: size.bottom as usize,
            scale: session.scale(),
            pixels: screen_pixels(origin, size.right, size.bottom),
        };
        if let Some(folder) = env::var_os("MINCHING_SCREENSHOTS") {
            shot.save(&Path::new(&folder).join(name).with_extension("bmp"));
        }
        shot
    }

    /// The size in DIPs.
    pub fn size(&self) -> (f32, f32) {
        (
            self.width as f32 / self.scale,
            self.height as f32 / self.scale,
        )
    }

    /// Everything but the edge, where Windows 11 draws its border and rounds the corners.
    pub fn inside(&self) -> Area {
        const EDGE: f32 = 10.0;
        let (width, height) = self.size();
        Area {
            left: EDGE,
            top: EDGE,
            right: width - EDGE,
            bottom: height - EDGE,
        }
    }

    /// The pixels of an area with their positions in DIPs.
    pub fn pixels(&self, area: &Area) -> impl Iterator<Item = (f32, f32, Color)> {
        let across = self.steps(area.left, area.right, self.width);
        let down = self.steps(area.top, area.bottom, self.height);
        down.flat_map(move |y| {
            across.clone().map(move |x| {
                let color = self.pixels[y * self.width + x];
                (x as f32 / self.scale, y as f32 / self.scale, color)
            })
        })
    }

    fn steps(&self, from: f32, to: f32, most: usize) -> std::ops::Range<usize> {
        let step = |dips: f32| ((dips * self.scale).round().max(0.0) as usize).min(most);
        step(from)..step(to)
    }

    pub fn count(&self, area: &Area, color: Color) -> usize {
        self.pixels(area).filter(|pixel| pixel.2 == color).count()
    }

    /// 32 bits for each pixel, because that format needs no padding.
    fn save(&self, path: &Path) {
        let (header, data) = (54u32, 4 * self.pixels.len() as u32);
        let mut file = Vec::from(b"BM");
        for field in [header + data, 0, header, 40] {
            file.extend(field.to_le_bytes());
        }
        // A negative height means that the first row is the top one.
        for field in [self.width as i32, -(self.height as i32)] {
            file.extend(field.to_le_bytes());
        }
        file.extend([1, 0, 32, 0]);
        for field in [0, data, 0, 0, 0, 0] {
            file.extend(field.to_le_bytes());
        }
        for [r, g, b] in &self.pixels {
            file.extend([*b, *g, *r, 255]);
        }
        fs::write(path, file)
            .unwrap_or_else(|error| panic!("could not write {}: {error}", path.display()));
    }
}

fn screen_pixels(origin: POINT, width: i32, height: i32) -> Vec<Color> {
    let mut pixels = vec![0u8; 4 * width as usize * height as usize];
    let mut info = BITMAPINFO::default();
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = width;
    info.bmiHeader.biHeight = -height;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    let rows = unsafe {
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let before = SelectObject(memory, bitmap.into());
        let (x, y) = (origin.x, origin.y);
        let copied = BitBlt(memory, 0, 0, width, height, Some(screen), x, y, SRCCOPY);
        SelectObject(memory, before);
        let target = pixels.as_mut_ptr().cast();
        let lines = height as u32;
        let rows = GetDIBits(
            memory,
            bitmap,
            0,
            lines,
            Some(target),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        copied.expect("no picture of the screen");
        rows
    };
    assert_eq!(rows, height, "the picture of the screen is incomplete");
    pixels
        .chunks_exact(4)
        .map(|bgra| [bgra[2], bgra[1], bgra[0]])
        .collect()
}

/// How far a colour is from grey. The design's own colours stay below 16.
pub fn saturation(color: Color) -> u8 {
    color.iter().max().unwrap() - color.iter().min().unwrap()
}

pub fn parse_color(hex: &str) -> Color {
    let value = hex
        .strip_prefix('#')
        .and_then(|digits| u32::from_str_radix(digits, 16).ok())
        .unwrap_or_else(|| panic!("{hex:?} is not a colour"));
    let [_, r, g, b] = value.to_be_bytes();
    [r, g, b]
}
