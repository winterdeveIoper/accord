//! Files on their way in and out: pasted, dropped on the terminal or copied
//! ones to send, and those saved from messages.

use std::{
    io::{Cursor, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};

/// As many as Discord takes with one message.
pub const MOST: usize = 10;

/// A file to go with the message being written.
#[derive(Debug)]
pub struct Attached {
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
    /// A pasted picture's file, deleted once this goes.
    _picture: Option<tempfile::TempPath>,
}

impl Attached {
    pub fn new(path: PathBuf) -> Option<Self> {
        let about = std::fs::metadata(&path).ok()?;
        Some(Self {
            name: path.file_name()?.to_string_lossy().into_owned(),
            size: about.is_file().then_some(about.len())?,
            path,
            _picture: None,
        })
    }

    fn picture(pixels: arboard::ImageData<'_>) -> Result<Self> {
        let (width, height) = (pixels.width as u32, pixels.height as u32);
        let pixels = image::RgbaImage::from_raw(width, height, pixels.bytes.into_owned())
            .context("the picture is broken")?;
        let mut png = Cursor::new(Vec::new());
        pixels.write_to(&mut png, image::ImageFormat::Png)?;
        let png = png.into_inner();
        let mut file = tempfile::Builder::new().suffix(".png").tempfile()?;
        file.write_all(&png)?;
        let path = file.into_temp_path();
        Ok(Self {
            name: "image.png".into(),
            size: png.len() as u64,
            path: path.to_path_buf(),
            _picture: Some(path),
        })
    }
}

/// What was copied.
pub enum Copied {
    Files(Vec<Attached>),
    Text(String),
}

/// Reads the clipboard, which waits on the app that copied.
pub fn copied() -> Result<Copied> {
    let mut clipboard = arboard::Clipboard::new()?;
    if let Ok(files) = clipboard.get().file_list() {
        let files: Vec<_> = files.into_iter().filter_map(Attached::new).collect();
        if !files.is_empty() {
            return Ok(Copied::Files(files));
        }
    }
    // Before a picture: office suites copy one beside their text.
    if let Ok(text) = clipboard.get_text() {
        return Ok(Copied::Text(text));
    }
    let picture = clipboard.get_image().context("nothing to paste")?;
    Ok(Copied::Files(vec![Attached::picture(picture)?]))
}

/// The files `text` is the paths of, as a terminal types those dropped on it:
/// quoted when there are spaces in them. None if it's anything else too.
pub fn dropped(text: &str) -> Option<Vec<Attached>> {
    let text = text.trim();
    let file = |path: &str| {
        let path = Path::new(path);
        path.is_absolute().then(|| Attached::new(path.into()))?
    };
    if let Some(whole) = file(text) {
        return Some(vec![whole]);
    }
    // shortcut: macOS' terminals put backslashes before spaces instead, which
    // this doesn't undo; take them off once someone runs it there.
    let mut files = Vec::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let path;
        if matches!(first, '"' | '\'') {
            (path, rest) = rest[1..].split_once(first)?;
        } else {
            (path, rest) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        }
        files.push(file(path)?);
        rest = rest.trim_start();
    }
    (!files.is_empty()).then_some(files)
}

/// The person's folder for downloads.
pub fn downloads() -> Option<PathBuf> {
    let folders = directories::UserDirs::new()?;
    folders.download_dir().map(Path::to_path_buf)
}

/// A new, empty file in `folder` to save `name` as: beside one that has the
/// name already, never over it.
pub fn claim(folder: &Path, name: &str) -> Result<PathBuf> {
    let name = safe_name(name);
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (&*name, String::new()),
    };
    std::fs::create_dir_all(folder)?;
    let mut at = 0;
    loop {
        let path = folder.join(match at {
            0 => name.clone(),
            at => format!("{stem} ({at}){extension}"),
        });
        match std::fs::File::create_new(&path) {
            Ok(_) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => at += 1,
            Err(error) => return Err(error.into()),
        }
    }
}

/// `name`, which someone else chose, as a file's name and nothing more: no
/// folders, nothing Windows reads as a device, and no text that shows backwards.
fn safe_name(name: &str) -> String {
    let name: String = crate::text::clean(name)
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\n' => '_',
            c => c,
        })
        .collect();
    let name = name.trim_matches([' ', '.']);
    // The end is kept, as it says what kind of file it is.
    let skipped = name.chars().count().saturating_sub(120);
    let name: String = name.chars().skip(skipped).collect();
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let stem = stem.to_ascii_uppercase();
    let port = |of| {
        stem.strip_prefix(of)
            .is_some_and(|n: &str| n.chars().count() == 1)
    };
    let device = matches!(&*stem, "CON" | "PRN" | "AUX" | "NUL") || port("COM") || port("LPT");
    match &*name {
        "" => "file".into(),
        name if device => format!("_{name}"),
        name => name.into(),
    }
}

/// Marks a saved file as from the internet, as browsers do, so that Windows
/// warns before it runs one.
pub fn mark(path: &Path) {
    if cfg!(windows) {
        let mut stream = path.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        // A disk without room for the mark, such as a USB stick, goes without.
        let _ = std::fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copied_picture_becomes_a_png_until_its_sent() {
        let pixels = [255, 0, 0, 255, 0, 0, 255, 128];
        let picture = Attached::picture(arboard::ImageData {
            width: 2,
            height: 1,
            bytes: pixels.as_slice().into(),
        });
        let picture = picture.unwrap();
        let path = picture.path.clone();
        let read = image::open(&path).unwrap().into_rgba8();
        assert_eq!(
            (read.dimensions(), read.as_raw().as_slice()),
            ((2, 1), &pixels[..])
        );
        drop(picture);
        assert!(!path.exists());
    }

    #[test]
    fn a_name_cannot_leave_its_folder_or_replace_a_file() {
        for (name, safe) in [
            ("page.html", "page.html"),
            ("../../.ssh/config", "_.._.ssh_config"),
            ("C:\\Windows\\a.exe", "C__Windows_a.exe"),
            ("a.txt:hidden", "a.txt_hidden"),
            ("con.txt", "_con.txt"),
            ("COM1", "_COM1"),
            ("gpj.\u{202e}exe. ", "gpj.exe"),
            ("..", "file"),
        ] {
            assert_eq!(safe_name(name), safe);
        }
        let folder = tempfile::tempdir().unwrap();
        let names = [(); 3].map(|()| claim(folder.path(), "a.b.txt").unwrap());
        let names = names.map(|path| path.file_name().unwrap().to_string_lossy().into_owned());
        assert_eq!(names, ["a.b.txt", "a.b (1).txt", "a.b (2).txt"]);
    }

    #[test]
    fn knows_dropped_files_from_text() {
        let folder = tempfile::tempdir().unwrap();
        let [one, two] = ["one.html", "two words.png"].map(|name| {
            let path = folder.path().join(name);
            std::fs::write(&path, "abc").unwrap();
            path.display().to_string()
        });
        let names = |text: &str| {
            let files = dropped(text)?;
            assert!(files.iter().all(|file| file.size == 3));
            Some(files.into_iter().map(|file| file.name).collect::<Vec<_>>())
        };
        let both = Some(vec!["one.html".to_owned(), "two words.png".into()]);
        assert_eq!(names(&format!("{one} \"{two}\"\r\n")), both);
        assert_eq!(names(&format!("'{one}' '{two}' ")), both);
        assert_eq!(names(&two), Some(vec!["two words.png".into()]));
        for text in [
            format!("see {one}"),
            format!("{one}.gone"),
            "\"".into(),
            String::new(),
        ] {
            assert_eq!(names(&text), None, "{text}");
        }
        assert_eq!(names(&folder.path().display().to_string()), None);
    }
}
