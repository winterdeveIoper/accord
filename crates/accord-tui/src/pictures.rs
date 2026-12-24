//! Pictures and video in the terminal: sixels where it draws them (`sixel`),
//! or else two pixels to a character, an upper half block coloured over its
//! background, which every terminal with true colour draws.

use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};
use yapfast_core::{chat, picture};
use yapfast_discord::{
    message::{Attachment, Message, Shown},
    ready::lottie_sticker,
};

use crate::sixel::{Paint, cell};

/// The most downloaded for one picture.
pub const LIMIT: usize = 16 << 20;
/// How many decoded pictures stay: a few KB each as half blocks, and up to
/// 140 KB as sixels.
const KEPT: usize = 200;
const KEPT_SIXELS: usize = 60;

/// Starts the text that stands for a row of a picture drawn as sixels, until
/// [`placed`] takes it out. [`crate::text::clean`] keeps it out of messages.
pub const MARK: char = '\u{10fffd}';

/// A picture's address, and the pixels it's shrunk to fit.
pub type Key = (String, (u32, u32));

pub struct Picture {
    id: u64,
    /// In characters.
    pub columns: u16,
    pub rows: u16,
    drawn: Drawn,
}

enum Drawn {
    Blocks {
        width: usize,
        rgba: Vec<u8>,
    },
    /// With the rows drawn last, as they mostly stay.
    Sixels(Paint, Mutex<(u16, u16, Arc<str>)>),
}

impl Picture {
    /// Decodes with the dimension and memory limits of the window's.
    pub fn decode(address: &str, data: &[u8], (width, height): (u32, u32)) -> Option<Self> {
        let decoded = match lottie_sticker(address) {
            true => chat::decode_lottie(data, width, height)?,
            false => chat::decode_picture(data, width, height)?,
        };
        let rgba = decoded.rgba.straight_rgba();
        let width = decoded.width as usize;
        if width == 0 || rgba.len() != width * decoded.height as usize * 4 {
            return None;
        }
        Some(Self::new(rgba, width, Paint::new))
    }

    /// A frame of a video, shrunk to fit `bounds` if it isn't yet.
    pub fn frame(rgba: &[u8], (width, height): (u32, u32), bounds: (u32, u32)) -> Option<Self> {
        let (from, to) = (width as usize, picture::fit(width, height, bounds));
        if from == 0 || rgba.len() < from * height as usize * 4 {
            return None;
        }
        if width <= bounds.0 && height <= bounds.1 {
            return Some(Self::new(rgba.to_vec(), from, Paint::quick));
        }
        let (pixels, _) = rgba.as_chunks::<4>();
        let shrunk = (0..to.1).flat_map(|y| {
            let row = (y * height / to.1) as usize * from;
            (0..to.0).flat_map(move |x| pixels[row + (x * width / to.0) as usize])
        });
        Some(Self::new(shrunk.collect(), to.0 as usize, Paint::quick))
    }

    fn new(rgba: Vec<u8>, width: usize, paint: fn(&[u8], usize) -> Paint) -> Self {
        static IDS: AtomicU64 = AtomicU64::new(0);
        let ((across, down), sixels) = cell();
        let height = rgba.len() / 4 / width;
        let cells = |pixels: usize, of: u32| pixels.div_ceil(of as usize).min(1000) as u16;
        Self {
            id: IDS.fetch_add(1, Ordering::Relaxed),
            columns: cells(width, across),
            rows: cells(height, down),
            drawn: match sixels {
                true => Drawn::Sixels(paint(&rgba, width), Mutex::new((0, 0, "".into()))),
                false => Drawn::Blocks { width, rgba },
            },
        }
    }

    pub fn lines(&self) -> Vec<Line<'static>> {
        let (width, rgba) = match &self.drawn {
            Drawn::Blocks { width, rgba } => (*width, rgba),
            Drawn::Sixels(..) => {
                let rows = 0..self.rows;
                return rows
                    .map(|row| Line::from(format!("{MARK}{}:{row}", self.id)))
                    .collect();
            }
        };
        let rows = rgba.chunks_exact(width * 4).collect::<Vec<_>>();
        let color =
            |pixel: &[u8]| (pixel[3] >= 128).then(|| Color::Rgb(pixel[0], pixel[1], pixel[2]));
        let drawn = rows.chunks(2).map(|pair| {
            Line::from_iter((0..width).map(|x| {
                let at = |row: &&[u8]| color(&row[x * 4..x * 4 + 4]);
                match (at(&pair[0]), pair.get(1).and_then(at)) {
                    (Some(top), Some(bottom)) => Span::styled("▀", Style::new().fg(top).bg(bottom)),
                    (Some(top), None) => Span::styled("▀", Style::new().fg(top)),
                    (None, Some(bottom)) => Span::styled("▄", Style::new().fg(bottom)),
                    (None, None) => Span::raw(" "),
                }
            }))
        });
        drawn.collect()
    }

    /// `rows` rows of characters from `top`, as sixels.
    pub fn sixels(&self, top: u16, rows: u16) -> Option<Arc<str>> {
        let Drawn::Sixels(paint, last) = &self.drawn else {
            return None;
        };
        let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
        if (last.0, last.1) != (top, rows) {
            let down = cell().0.1 as usize;
            let drawn = paint.sixels(usize::from(top) * down, usize::from(rows) * down);
            *last = (top, rows, drawn.into());
        }
        Some(last.2.clone())
    }
}

/// Rows of a picture among lines of text, for sixels to go over.
#[derive(Debug, PartialEq, Eq)]
pub struct Placed {
    pub id: u64,
    /// Where they start among the lines, in characters.
    pub x: u16,
    pub y: u16,
    /// The first of the picture's rows there, and how many.
    pub top: u16,
    pub rows: u16,
}

/// Takes the pictures' marks out of `lines`, and says where they were.
pub fn placed(lines: &mut [Line<'_>]) -> Vec<Placed> {
    let mut found: Vec<Placed> = Vec::new();
    for (y, line) in lines.iter_mut().enumerate() {
        let mut x = 0;
        for span in &mut line.spans {
            let mark = span.content.strip_prefix(MARK);
            let Some((id, row)) = mark.and_then(|mark| mark.split_once(':')) else {
                x += span.width();
                continue;
            };
            let (Ok(id), Ok(top)) = (id.parse(), row.parse()) else {
                continue;
            };
            let (x, y) = (x as u16, y as u16);
            span.content = "".into();
            match found.last_mut() {
                Some(last)
                    if (last.id, last.x) == (id, x)
                        && last.y + last.rows == y
                        && last.top + last.rows == top =>
                {
                    last.rows += 1;
                }
                _ => found.push(Placed {
                    id,
                    x,
                    y,
                    top,
                    rows: 1,
                }),
            }
        }
    }
    found
}

/// Whether `line` has a row of a picture in it.
pub fn pictured(line: &Line<'_>) -> bool {
    let mut spans = line.spans.iter();
    spans.any(|span| matches!(&*span.content, "▀" | "▄") || span.content.starts_with(MARK))
}

#[derive(Default)]
pub struct Pictures {
    /// None for one still coming, or that couldn't be had.
    kept: HashMap<Key, Option<Arc<Picture>>>,
    order: VecDeque<Key>,
    /// Those on screen and not asked for yet.
    wanted: Vec<Key>,
    pub hidden: bool,
}

impl Pictures {
    pub fn want(&mut self, key: Key) {
        if self.hidden || self.kept.contains_key(&key) {
            return;
        }
        let most = if cell().1 { KEPT_SIXELS } else { KEPT };
        if self.order.len() >= most
            && let Some(old) = self.order.pop_front()
        {
            self.kept.remove(&old);
        }
        self.order.push_back(key.clone());
        self.kept.insert(key.clone(), None);
        self.wanted.push(key);
    }

    pub fn wanted(&mut self) -> Vec<Key> {
        std::mem::take(&mut self.wanted)
    }

    pub fn take(&mut self, key: &Key, picture: Picture) {
        if let Some(kept) = self.kept.get_mut(key) {
            *kept = Some(Arc::new(picture));
        }
    }

    pub fn by_id(&self, id: u64) -> Option<&Picture> {
        let mut kept = self.kept.values().flatten();
        kept.find(|picture| picture.id == id)
            .map(|picture| &**picture)
    }

    pub fn get(&self, key: &Key) -> Option<&Picture> {
        self.kept.get(key)?.as_deref().filter(|_| !self.hidden)
    }
}

/// The pixels `columns` by `rows` characters have.
pub fn bounds(columns: u32, rows: u32) -> (u32, u32) {
    let ((across, down), _) = cell();
    (columns.max(2) * across, rows.max(1) * down)
}

/// The still picture of a file, scaled by Discord's proxy where it is one.
fn address(file: &Attachment) -> Option<&str> {
    let still = file.still_url.as_deref().or(file.preview_url.as_deref());
    still.or(file.image.then_some(&*file.url))
}

/// How a file shows among a message's lines: its picture, and the lines it
/// takes, known before it comes when Discord says its size, so that nothing
/// moves when it does.
pub fn place(file: &Attachment, columns: usize) -> Option<(Key, usize)> {
    let (width, height) = match file.shown {
        Shown::Thumbnail(_) => (20, 8),
        Shown::Sticker => (32, 16),
        _ => (50, 14),
    };
    let bounds = bounds(width.min(columns as u32), height);
    let lines = file.dimensions.map_or(1, |(width, height)| {
        picture::fit(width, height, bounds).1.div_ceil(cell().0.1)
    });
    Some(((address(file)?.to_owned(), bounds), lines as usize))
}

/// The pictures `v` shows in full, by address and name.
pub fn viewable(message: &Message) -> Vec<(String, String)> {
    let files = message.attachments.iter();
    let shown = files.filter_map(|file| {
        let large = file.view_url.as_deref().or_else(|| address(file))?;
        Some((large.to_owned(), file.name.clone()))
    });
    shown.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_pixels_to_a_character_and_clear_ones_left_out() {
        let (red, blue, clear) = ([255, 0, 0, 255], [0, 0, 255, 255], [0; 4]);
        let rgba = [red, clear, blue, blue, red, clear].concat();
        let picture = Picture::new(rgba, 2, Paint::quick);
        assert_eq!((picture.columns, picture.rows), (2, 2));
        let lines = picture.lines();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].to_string(), "▀▄");
        assert_eq!(lines[0].spans[0].style.fg, Some(Color::Rgb(255, 0, 0)));
        assert_eq!(lines[0].spans[0].style.bg, Some(Color::Rgb(0, 0, 255)));
        assert_eq!(lines[1].to_string(), "▀ ");
    }

    #[test]
    fn a_video_frame_is_shrunk_to_fit() {
        let rgba = [[1, 2, 3, 255]; 8 * 4].concat();
        let frame = Picture::frame(&rgba, (8, 4), (4, 4)).unwrap();
        assert_eq!((frame.columns, frame.rows), (4, 1));
        assert!(Picture::frame(&rgba, (9, 4), (4, 4)).is_none());
    }

    #[test]
    fn pictures_are_found_where_their_rows_are() {
        let mark = |id: u64, row: u16| Span::raw(format!("{MARK}{id}:{row}"));
        let mut lines = [
            Line::from("text"),
            Line::from(vec!["▎ ".into(), mark(7, 3)]),
            Line::from(vec!["▎ ".into(), mark(7, 4)]),
            Line::from(vec!["  ".into(), mark(8, 0)]),
            Line::from(vec!["  ".into(), mark(7, 0)]),
        ];
        let at = |id, y, top, rows| Placed {
            id,
            x: 2,
            y,
            top,
            rows,
        };
        let found = placed(&mut lines);
        assert_eq!(found, [at(7, 1, 3, 2), at(8, 3, 0, 1), at(7, 4, 0, 1)]);
        assert_eq!(lines[1].to_string(), "▎ ");
    }
}
