/// The brightness of each pixel of a part of the screen.
#[derive(Clone, PartialEq)]
pub struct Picture {
    pub width: usize,
    pub pixels: Vec<u8>,
}

/// What a picture shows, apart from where it shows it.
#[derive(Clone, Copy)]
pub struct Look {
    background: u8,
    /// How many pixels stand out from the background.
    ink: usize,
}

impl Picture {
    pub fn from_bgra(width: usize, bgra: &[u8]) -> Self {
        let pixels = bgra
            .chunks_exact(4)
            .map(|pixel| {
                let [b, g, r] = [pixel[0], pixel[1], pixel[2]].map(u32::from);
                ((r * 299 + g * 587 + b * 114) / 1000) as u8
            })
            .collect();
        Self { width, pixels }
    }

    pub fn look(&self) -> Look {
        const STANDS_OUT: u8 = 48;
        let mut counts = [0usize; 256];
        for &pixel in &self.pixels {
            counts[usize::from(pixel)] += 1;
        }
        let background = (0..=255u8)
            .max_by_key(|&level| counts[usize::from(level)])
            .unwrap_or_default();
        let ink = (0..=255u8)
            .filter(|level| level.abs_diff(background) > STANDS_OUT)
            .map(|level| counts[usize::from(level)])
            .sum();
        Look { background, ink }
    }

    /// How many columns lie between the first and the last one that differ, both included. A
    /// blinking caret changes only its own few columns, and a typed letter changes more.
    pub fn changed_width(&self, other: &Self) -> usize {
        if self.width != other.width || self.pixels.len() != other.pixels.len() {
            return self.width.max(other.width);
        }
        let mut changed: Option<(usize, usize)> = None;
        for (index, (a, b)) in self.pixels.iter().zip(&other.pixels).enumerate() {
            if a.abs_diff(*b) > 16 {
                let x = index % self.width;
                let (first, last) = changed.unwrap_or((x, x));
                changed = Some((first.min(x), last.max(x)));
            }
        }
        changed.map_or(0, |(first, last)| last - first + 1)
    }
}

impl Look {
    pub fn has_text(&self, area: usize) -> bool {
        self.ink > area / 200
    }

    /// Whether the text of `done` can be read already, even if the window is still fading in.
    pub fn is_like(&self, done: &Self) -> bool {
        self.background.abs_diff(done.background) <= 8
            && self.ink * 2 >= done.ink
            && self.ink <= done.ink * 2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: usize = 100;

    fn page(background: u8, ink: u8, columns: std::ops::Range<usize>) -> Picture {
        let pixels = (0..WIDTH * 10)
            .map(|index| match columns.contains(&(index % WIDTH)) {
                true => ink,
                false => background,
            })
            .collect();
        Picture {
            width: WIDTH,
            pixels,
        }
    }

    #[test]
    fn a_window_without_its_text_is_not_done() {
        for (background, ink) in [(255, 0), (30, 220)] {
            let done = page(background, ink, 10..30).look();
            let empty = page(background, ink, 0..0).look();
            let half_faded = page(background, background / 2 + ink / 2, 10..30).look();
            let other_window = page(ink, background, 10..30).look();
            assert!(done.has_text(WIDTH * 10) && !empty.has_text(WIDTH * 10));
            assert!(done.is_like(&done) && half_faded.is_like(&done));
            assert!(!empty.is_like(&done) && !other_window.is_like(&done));
        }
    }

    #[test]
    fn a_letter_changes_more_columns_than_a_caret() {
        let empty = page(255, 0, 0..0);
        assert_eq!(empty.changed_width(&empty), 0);
        assert_eq!(empty.changed_width(&page(255, 0, 40..42)), 2);
        assert_eq!(empty.changed_width(&page(255, 0, 40..52)), 12);
    }

    #[test]
    fn brightness_of_colours() {
        let picture = Picture::from_bgra(3, &[0, 0, 0, 0, 255, 255, 255, 0, 0, 0, 255, 0]);
        assert_eq!(picture.pixels, [0, 255, 76]);
    }
}
