//! Real pictures, for terminals that draw sixels, as Windows Terminal does.
//! Others get half blocks (`pictures`).

use std::{fmt::Write as _, sync::OnceLock};

/// A character's size in pixels, on a terminal with sixels.
static CELL: OnceLock<Option<(u32, u32)>> = OnceLock::new();

/// The pixels a character stands for in a picture, and whether they're drawn
/// as sixels rather than half blocks.
pub fn cell() -> ((u32, u32), bool) {
    match CELL.get().copied().flatten() {
        Some(size) => (size, true),
        None => ((1, 2), false),
    }
}

/// Finds out what the terminal draws, before anything else reads its input.
/// `ACCORD_PICTURES` as `blocks` or `sixel` overrides it.
pub fn detect() {
    let size = match std::env::var("ACCORD_PICTURES").as_deref() {
        Ok("blocks") => None,
        Ok("sixel") => Some(ask().1.unwrap_or(CELL_SIZE)),
        _ => {
            let (sixels, size) = ask();
            sixels.then(|| size.unwrap_or(CELL_SIZE))
        }
    };
    let _ = CELL.set(size);
}

/// The VT340's, which Windows Terminal scales sixels by whatever its font.
const CELL_SIZE: (u32, u32) = (10, 20);

#[cfg(windows)]
fn ask() -> (bool, Option<(u32, u32)>) {
    use std::{
        io::Write,
        time::{Duration, Instant},
    };

    use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind};

    // The character's size, then what the terminal can do, which every
    // terminal answers: once that's here there's no more to wait for.
    let mut out = std::io::stdout();
    if out.write_all(b"\x1b[16t\x1b[c").is_err() || out.flush().is_err() {
        return (false, None);
    }
    let until = Instant::now() + Duration::from_millis(700);
    let mut answer = String::new();
    // Windows gives the answer as typed keys.
    while let Some(left) = until.checked_duration_since(Instant::now())
        && event::poll(left).unwrap_or(false)
    {
        let Ok(Event::Key(key)) = event::read() else {
            continue;
        };
        if key.kind == KeyEventKind::Release {
            continue;
        }
        // Its escapes may come as no key at all.
        if let KeyCode::Char(c) = key.code {
            answer.push(c);
        }
        if answer.ends_with('c') {
            break;
        }
    }
    read_answer(&answer)
}

// shortcut: elsewhere crossterm keeps the answer to itself, so the terminals
// known to draw sixels are named; ask through /dev/tty if one is missed.
#[cfg(not(windows))]
fn ask() -> (bool, Option<(u32, u32)>) {
    let of = |name| std::env::var(name).unwrap_or_default();
    let sixels = matches!(&*of("TERM_PROGRAM"), "WezTerm" | "iTerm.app" | "mintty")
        || of("TERM").starts_with("foot")
        || of("TERM").starts_with("mlterm");
    let size = ratatui::crossterm::terminal::window_size().ok();
    let size = size.filter(|size| size.width > 0 && size.columns > 0 && size.rows > 0);
    let size = size.map(|size| {
        let cell = |pixels: u16, cells: u16| u32::from(pixels / cells).clamp(4, 64);
        (cell(size.width, size.columns), cell(size.height, size.rows))
    });
    (sixels, size)
}

/// Whether the terminal's answer has sixels in it (4), and a character's size.
#[cfg_attr(not(windows), allow(dead_code))]
fn read_answer(answer: &str) -> (bool, Option<(u32, u32)>) {
    let (mut sixels, mut size) = (false, None);
    for part in answer.split('[') {
        let part = part.trim_end_matches('\x1b');
        if let Some(part) = part
            .strip_prefix('?')
            .and_then(|part| part.strip_suffix('c'))
        {
            sixels = part.split(';').any(|feature| feature == "4");
        } else if let Some(part) = part
            .strip_prefix("6;")
            .and_then(|part| part.strip_suffix('t'))
            && let Some((height, width)) = part.split_once(';')
            && let (Ok(height), Ok(width)) = (height.parse(), width.parse())
            && (4..=64).contains(&height)
            && (4..=64).contains(&width)
        {
            size = Some((width, height));
        }
    }
    (sixels, size)
}

/// A picture in at most 255 colours.
pub struct Paint {
    width: usize,
    colors: Vec<[u8; 3]>,
    /// A colour for each pixel; [`CLEAR`] for none.
    pixels: Vec<u8>,
}

const CLEAR: u8 = 255;

impl Paint {
    /// With the colours that suit the picture best.
    pub fn new(rgba: &[u8], width: usize) -> Self {
        let seen: Vec<u8> = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[3] >= 128)
            .flatten()
            .copied()
            .collect();
        // It learns nothing from fewer pixels than it has colours.
        if seen.len() < 4 * 1024 {
            return Self::quick(rgba, width);
        }
        let chosen = color_quant::NeuQuant::new(10, usize::from(CLEAR), &seen);
        let colors = chosen.color_map_rgb();
        let (colors, _) = colors.as_chunks::<3>();
        // Neighbours are mostly alike, so each colour is looked up once a run.
        let mut last = ([0; 4], CLEAR);
        let pixels = rgba.as_chunks::<4>().0.iter().map(|pixel| {
            if pixel[3] < 128 {
                return CLEAR;
            }
            if last.0 != *pixel {
                last = (*pixel, chosen.index_of(pixel) as u8);
            }
            last.1
        });
        Self {
            width,
            pixels: pixels.collect(),
            colors: colors.to_vec(),
        }
    }

    /// In a fixed set of colours, dithered: fast enough for video.
    pub fn quick(rgba: &[u8], width: usize) -> Self {
        const BAYER: [[i32; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
        // Eyes tell greens apart best.
        const LEVELS: [i32; 3] = [6, 7, 6];
        let step = |level: i32, of: i32| (level * 255 / (of - 1)) as u8;
        let colors = (0..LEVELS.iter().product()).map(|color| {
            [
                step(color / (LEVELS[1] * LEVELS[2]), LEVELS[0]),
                step(color / LEVELS[2] % LEVELS[1], LEVELS[1]),
                step(color % LEVELS[2], LEVELS[2]),
            ]
        });
        let pixels = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .map(|(at, pixel)| {
                if pixel[3] < 128 {
                    return CLEAR;
                }
                let (x, y) = (at % width, at / width);
                let push = BAYER[y % 4][x % 4];
                let level = |at: usize| {
                    let most = LEVELS[at] - 1;
                    // Rounds up as often as the value is past the level below.
                    ((i32::from(pixel[at]) * most * 16 + push * 255 + 127) / (255 * 16)).min(most)
                };
                ((level(0) * LEVELS[1] + level(1)) * LEVELS[2] + level(2)) as u8
            });
        Self {
            width,
            pixels: pixels.collect(),
            colors: colors.collect(),
        }
    }

    /// The bytes it takes.
    pub fn size(&self) -> usize {
        self.pixels.len() + self.colors.len() * 3
    }

    /// The rows of pixels from `top`, `height` at most, as a sixel sequence.
    pub fn sixels(&self, top: usize, height: usize) -> String {
        let rows = self.pixels.chunks_exact(self.width).skip(top).take(height);
        let rows: Vec<_> = rows.collect();
        let mut out = String::with_capacity(rows.len() * self.width);
        // 1:1 pixels, and clear ones left as they are.
        let _ = write!(out, "\x1bP0;1;0q\"1;1;{};{}", self.width, rows.len());
        for (at, color) in self.colors.iter().enumerate() {
            let [r, g, b] = color.map(|part| (u32::from(part) * 100 + 127) / 255);
            let _ = write!(out, "#{at};2;{r};{g};{b}");
        }
        // For each colour, the six-pixel columns it's in.
        let mut masks = vec![0_u8; 256 * self.width];
        for (at, band) in rows.chunks(6).enumerate() {
            if at > 0 {
                out.push('-');
            }
            let mut used = [false; 256];
            for (y, row) in band.iter().enumerate() {
                for (x, color) in row.iter().enumerate() {
                    masks[usize::from(*color) * self.width + x] |= 1 << y;
                    used[usize::from(*color)] = true;
                }
            }
            let mut first = true;
            for color in (0..256).filter(|color| used[*color]) {
                let mask = &mut masks[color * self.width..][..self.width];
                if color != usize::from(CLEAR) {
                    if !first {
                        out.push('$');
                    }
                    first = false;
                    let _ = write!(out, "#{color}");
                    let end = mask
                        .iter()
                        .rposition(|bits| *bits != 0)
                        .map_or(0, |x| x + 1);
                    for run in mask[..end].chunk_by(|a, b| a == b) {
                        let c = char::from(b'?' + run[0]);
                        if run.len() > 3 {
                            let _ = write!(out, "!{}{c}", run.len());
                        } else {
                            run.iter().for_each(|_| out.push(c));
                        }
                    }
                }
                mask.fill(0);
            }
        }
        out.push_str("\x1b\\");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_terminals_answer() {
        let windows = "\x1b[6;20;10t\x1b[?61;4;6;7;14;21;22;23;24;28;32;42;52c";
        assert_eq!(read_answer(windows), (true, Some((10, 20))));
        // The console Claude's Terminal panel runs on: 42 isn't 4.
        assert_eq!(
            read_answer("\x1b[?61;6;7;21;22;23;24;28;32;42c"),
            (false, None)
        );
        assert_eq!(read_answer("[6;20;10t[?61;4c"), (true, Some((10, 20))));
        assert_eq!(read_answer(""), (false, None));
        assert_eq!(read_answer("\x1b[6;0;0t\x1b[?4c"), (true, None));
    }

    #[test]
    fn draws_each_colour_where_it_is() {
        let (red, clear) = ([255, 0, 0, 255], [0; 4]);
        // Two bands: seven rows of red then clear.
        let rgba = [red, clear].concat().repeat(7);
        let paint = Paint::quick(&rgba, 2);
        let at = 5 * 7 * 6;
        assert_eq!(paint.colors[at], [255, 0, 0]);
        let drawn = paint.sixels(0, 7);
        assert!(drawn.starts_with("\x1bP0;1;0q\"1;1;2;7#0;2;0;0;0"));
        let body = &drawn[drawn.rfind(';').unwrap()..];
        // Six rows are `~`, one is `@`; the clear column isn't drawn.
        assert!(body.ends_with(&format!("#{at}~-#{at}@\x1b\\")), "{body}");
        // From the last row only.
        assert!(paint.sixels(6, 9).contains("\"1;1;2;1#"));
    }

    #[test]
    fn a_photo_keeps_its_colours() {
        let photo: Vec<u8> = (0..64 * 64_u32)
            .flat_map(|at| [(at % 64 * 4) as u8, (at / 64 * 4) as u8, 90, 255])
            .collect();
        for paint in [Paint::new(&photo, 64), Paint::quick(&photo, 64)] {
            let mut off = 0;
            for (pixel, color) in photo.as_chunks::<4>().0.iter().zip(&paint.pixels) {
                let color = paint.colors[usize::from(*color)];
                off += (0..3)
                    .map(|at| pixel[at].abs_diff(color[at]) as usize)
                    .sum::<usize>();
            }
            assert!(off / (64 * 64) < 75, "{}", off / (64 * 64));
        }
    }
}
