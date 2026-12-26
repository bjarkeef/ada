//! Putting files from mail on this computer. Names and contents come from strangers.

use crate::error::Result;
use std::{
    fs::{self, OpenOptions},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

/// Kinds that are safe to hand straight to their usual app. Everything else is only saved, so that programs,
/// scripts and web pages never start from inside a mail.
const OPENS: &[&str] = &[
    "pdf", "png", "jpg", "jpeg", "gif", "webp", "heic", "tif", "tiff", "bmp", "txt", "csv", "docx", "xlsx", "pptx",
    "odt", "ods", "odp", "pages", "numbers", "key", "mp3", "m4a", "wav", "mp4", "mov",
];

pub fn opens(name: &str) -> bool {
    let name = safe_name(name);
    let kind = Path::new(&name).extension().and_then(|e| e.to_str());
    kind.is_some_and(|k| OPENS.contains(&k.to_ascii_lowercase().as_str()))
}

/// A name that stays inside the folder it is put in and means what it looks like, on Mac and Windows.
pub fn safe_name(raw: &str) -> String {
    let kept: String = raw
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c => c,
        })
        // Invisible marks can turn the name around, so that "fdp.exe" reads as "exe.pdf".
        .filter(|c| !c.is_control() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}'))
        .collect();
    let kept = kept.trim_matches(|c: char| c == '.' || c.is_whitespace());
    let (stem, kind) = match kept.rsplit_once('.') {
        Some((stem, kind)) if kind.len() <= 16 => (stem.trim_end(), format!(".{kind}")),
        _ => (kept, String::new()),
    };
    // Most file systems stop at 255 bytes. This leaves room for a number.
    let mut end = stem.len().min(180);
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    let stem = &stem[..end];
    // Windows gives these names to devices, whatever follows the dot.
    let first = stem
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let numbered = |n: &str| first.strip_prefix(n).is_some_and(|d| d.chars().count() == 1);
    let device = matches!(first.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered("COM") || numbered("LPT");
    match (stem.is_empty(), device) {
        (true, _) => format!("file{kind}"),
        (_, true) => format!("_{stem}{kind}"),
        _ => format!("{stem}{kind}"),
    }
}

/// Saves under a name that is not taken yet, and never over another file.
pub fn save(folder: &Path, name: &str, contents: &[u8]) -> Result<PathBuf> {
    fs::create_dir_all(folder)?;
    let name = safe_name(name);
    let (stem, kind) = match name.rsplit_once('.') {
        Some((stem, kind)) => (stem, format!(".{kind}")),
        None => (name.as_str(), String::new()),
    };
    for n in 0.. {
        let path = folder.join(if n == 0 {
            name.clone()
        } else {
            format!("{stem} ({n}){kind}")
        });
        let mut file = match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        };
        if let Err(e) = file.write_all(contents) {
            drop(file);
            let _ = fs::remove_file(&path);
            return Err(e.into());
        }
        drop(file);
        mark_as_downloaded(&path);
        return Ok(path);
    }
    unreachable!("the loop only ends by returning")
}

/// Tells the system the file came from outside, as browsers do, so its own checks run when it is opened.
#[cfg(windows)]
fn mark_as_downloaded(path: &Path) {
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    let _ = fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n");
}

#[cfg(target_os = "macos")]
fn mark_as_downloaded(path: &Path) {
    let now = std::time::UNIX_EPOCH.elapsed().map_or(0, |t| t.as_secs());
    let _ = std::process::Command::new("/usr/bin/xattr")
        .args(["-w", "com.apple.quarantine", &format!("0081;{now:x};Ada;")])
        .arg(path)
        .status();
}

#[cfg(not(any(windows, target_os = "macos")))]
fn mark_as_downloaded(_: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_harmless() {
        for (raw, safe) in [
            ("price list.pdf", "price list.pdf"),
            ("../../.bashrc", "-..-.bashrc"),
            ("C:\\Windows\\x.dll", "C--Windows-x.dll"),
            ("invoice\u{202e}fdp.exe", "invoicefdp.exe"),
            ("setup.exe. ", "setup.exe"),
            ("nul.txt", "_nul.txt"),
            ("com1", "_com1"),
            ("Company.pdf", "Company.pdf"),
            ("..", "file"),
            ("", "file"),
            ("tilbud æøå.docx", "tilbud æøå.docx"),
        ] {
            assert_eq!(safe_name(raw), safe);
        }
        assert!(safe_name(&format!("{}.pdf", "ø".repeat(400))).len() < 200);
    }

    #[test]
    fn only_documents_open() {
        assert!(opens("plan.PDF") && opens("a.b.docx"));
        for name in [
            "run.exe",
            "page.html",
            "macro.docm",
            "plan.pdf.exe",
            "plan.pdf\u{202e}.js",
            "pdf",
            "x.svg",
            "x.zip",
        ] {
            assert!(!opens(name), "{name}");
        }
    }

    #[test]
    fn never_writes_over_a_file() {
        let folder = std::env::temp_dir().join(format!("ada-test-{}", std::process::id()));
        let a = save(&folder, "a.txt", b"one").unwrap();
        let b = save(&folder, "a.txt", b"two").unwrap();
        assert_eq!(b.file_name().unwrap(), "a (1).txt");
        assert_eq!(
            (fs::read(a).unwrap(), fs::read(b).unwrap()),
            (b"one".to_vec(), b"two".to_vec())
        );
        fs::remove_dir_all(folder).unwrap();
    }
}
