//! "Tidy desktop": loose files on the desktop into a folder for their kind
//! (Images, Documents…), shown first and moved only when asked. Nothing is
//! deleted or written over, and one Undo puts everything back, after a
//! restart too: the last tidy is kept in `data\tidy-undo.json`.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use windows::Win32::Storage::FileSystem::{MOVE_FILE_FLAGS, MoveFileExW};
use windows::core::HSTRING;

use crate::config::data_dir;
use crate::events::{AppEvent, EventSender};
use crate::{kept, log, net};

/// The folders, and the endings of the files that go in each. Programs
/// (.exe, .msi) stay: portable ones are run from where they are.
const KINDS: [(&str, &[&str]); 5] = [
    ("Images", &["png", "jpg", "jpeg", "gif", "bmp", "webp", "heic", "svg", "tif", "tiff", "ico"]),
    ("Documents", &["pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt", "rtf", "odt", "ods", "odp", "csv", "md", "epub"]),
    ("Videos", &["mp4", "mkv", "mov", "avi", "wmv", "webm", "m4v"]),
    ("Music", &["mp3", "wav", "flac", "aac", "m4a", "ogg", "wma"]),
    ("Archives", &["zip", "rar", "7z", "tar", "gz", "bz2", "xz"]),
];

/// A thing on the desktop.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
    pub hidden: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Move {
    pub from: PathBuf,
    pub to: PathBuf,
}

/// What moving did: what can be undone, what was left, and the folders
/// that were made for it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Moved {
    pub done: Vec<Move>,
    #[serde(skip)]
    pub skipped: usize,
    pub made: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum News {
    /// What would move, and the last tidy if it can still be undone.
    Planned(Vec<Move>, Option<Moved>),
    Moved(Moved),
    /// Put back, and left where they were because their place was taken.
    Undone { back: usize, skipped: usize },
}

/// The folder a file goes in; `None` for what stays (shortcuts, unknown kinds).
pub fn bucket(name: &str) -> Option<&'static str> {
    let ending = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
    KINDS.iter().find(|(_, endings)| endings.contains(&ending.as_str())).map(|(folder, _)| *folder)
}

/// What would move where. `taken` says whether a path is in use already.
pub fn plan_with(desktop: &Path, entries: &[Entry], taken: &dyn Fn(&Path) -> bool) -> Vec<Move> {
    let mut chosen: Vec<PathBuf> = Vec::new();
    let mut out = Vec::new();
    for e in entries.iter().filter(|e| !e.dir && !e.hidden) {
        let Some(folder) = bucket(&e.name) else { continue };
        let dir = desktop.join(folder);
        let path = Path::new(&e.name);
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let ending = path.extension().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        // "a.png", then "a (2).png", "a (3).png"…: never a name in use.
        let free = |to: &PathBuf| !taken(to) && !chosen.iter().any(|c| c.as_os_str().eq_ignore_ascii_case(to.as_os_str()));
        let Some(to) = (1..1000).map(|n| dir.join(if n == 1 { e.name.clone() } else { format!("{stem} ({n}).{ending}") })).find(free) else { continue };
        chosen.push(to.clone());
        out.push(Move { from: desktop.join(&e.name), to });
    }
    out
}

/// What is on `desktop` and where it would go.
pub fn plan(desktop: &Path) -> Vec<Move> {
    use std::os::windows::fs::MetadataExt;
    const HIDDEN_OR_SYSTEM: u32 = 0x2 | 0x4;
    let entries: Vec<Entry> = match std::fs::read_dir(desktop) {
        Ok(list) => list
            .flatten()
            .filter_map(|d| {
                let meta = d.metadata().ok()?;
                Some(Entry { name: d.file_name().to_string_lossy().into_owned(), dir: meta.is_dir(), hidden: meta.file_attributes() & HIDDEN_OR_SYSTEM != 0 })
            })
            .collect(),
        Err(e) => {
            log::debug(&format!("reading the desktop failed: {e}"));
            Vec::new()
        }
    };
    plan_with(desktop, &entries, &|p| p.exists())
}

/// "Images" and how many go there, in the order of `KINDS`.
pub fn summary(moves: &[Move]) -> Vec<(String, usize)> {
    let folder_of = |m: &Move| m.to.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
    KINDS
        .iter()
        .map(|(folder, _)| (folder.to_string(), moves.iter().filter(|m| folder_of(m).as_deref() == Some(*folder)).count()))
        .filter(|(_, n)| *n > 0)
        .collect()
}

/// Moves a file only where nothing is: Windows refuses otherwise.
fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    unsafe { MoveFileExW(&HSTRING::from(from), &HSTRING::from(to), MOVE_FILE_FLAGS(0)) }.map_err(io::Error::from)
}

/// Moves each file, never over another one.
pub fn apply(moves: &[Move]) -> Moved {
    let mut out = Moved::default();
    for m in moves {
        if let Some(dir) = m.to.parent().filter(|d| !d.exists()) {
            match std::fs::create_dir(dir) {
                Ok(()) => out.made.push(dir.to_path_buf()),
                Err(e) => log::debug(&format!("making a tidy folder failed: {e}")),
            }
        }
        match move_file(&m.from, &m.to) {
            Ok(()) => out.done.push(m.clone()),
            Err(e) => {
                log::debug(&format!("a file stayed on the desktop: {e}"));
                out.skipped += 1;
            }
        }
    }
    // A folder made for files that then couldn't move goes again.
    out.made.retain(|d| std::fs::remove_dir(d).is_err());
    out
}

/// Puts back what `apply` moved; a file whose old place is taken stays.
/// Returns how many went back, and what is left to undo: the files that
/// stayed and are still there, and the folders that aren't empty yet.
pub fn undo(moved: &Moved) -> (usize, Moved) {
    let mut back = 0;
    let mut left = Moved::default();
    for m in moved.done.iter().rev() {
        match move_file(&m.to, &m.from) {
            Ok(()) => back += 1,
            Err(e) => {
                log::debug(&format!("a tidied file stayed in its folder: {e}"));
                left.skipped += 1;
                if m.to.exists() {
                    left.done.insert(0, m.clone());
                }
            }
        }
    }
    // Only folders made for this, and only once empty again.
    left.made = moved.made.iter().filter(|d| std::fs::remove_dir(d).is_err() && d.exists()).cloned().collect();
    (back, left)
}

fn undo_file() -> PathBuf {
    data_dir().join("tidy-undo.json")
}

/// The last tidy, while some of it can still be undone.
pub fn last(file: &Path) -> Option<Moved> {
    Some(kept::load::<Moved>(file)).filter(|m| !m.done.is_empty())
}

/// Keeps what Undo can still put back, or forgets it once there is none.
pub fn remember(file: &Path, moved: &Moved) {
    let kept = if moved.done.is_empty() {
        std::fs::remove_file(file).or_else(|e| if e.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
    } else {
        kept::save(file, moved)
    };
    if let Err(e) = kept {
        log::debug(&format!("keeping the tidy's Undo failed: {e}"));
    }
}

pub fn desktop() -> Option<PathBuf> {
    crate::setup::install::known(&windows::Win32::UI::Shell::FOLDERID_Desktop)
}

fn tell(tx: &EventSender, n: News) {
    tx.send(AppEvent::Tool(super::News::Tidy(n)));
}

/// Looks at the desktop on a thread of its own; answers `Planned`.
pub fn look(tx: EventSender) {
    net::spawn("tidy look", move || tell(&tx, News::Planned(desktop().map(|d| plan(&d)).unwrap_or_default(), last(&undo_file()))));
}

/// Moves the files; a tidy that moved something replaces the kept Undo.
pub fn go(tx: EventSender, moves: Vec<Move>) {
    net::spawn("tidy move", move || {
        let moved = apply(&moves);
        if !moved.done.is_empty() {
            remember(&undo_file(), &moved);
        }
        tell(&tx, News::Moved(moved));
    });
}

pub fn back(tx: EventSender, moved: Moved) {
    net::spawn("tidy undo", move || {
        let (back, left) = undo(&moved);
        remember(&undo_file(), &left);
        tell(&tx, News::Undone { back, skipped: left.skipped });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn file(name: &str) -> Entry {
        Entry { name: name.into(), dir: false, hidden: false }
    }

    fn desk() -> PathBuf {
        PathBuf::from(r"C:\Users\A\Desktop")
    }

    fn targets(moves: &[Move]) -> Vec<String> {
        moves.iter().map(|m| m.to.strip_prefix(desk()).unwrap().display().to_string()).collect()
    }

    #[test]
    fn files_go_to_a_folder_for_their_kind() {
        assert_eq!(bucket("Holiday.JPG"), Some("Images"));
        assert_eq!(bucket("report.pdf"), Some("Documents"));
        assert_eq!(bucket("setup.exe"), None);
        assert_eq!(bucket("tool.MSI"), None);
        let moves = plan_with(&desk(), &[file("a.png"), file("b.docx"), file("c.mp3")], &|_| false);
        assert_eq!(targets(&moves), [r"Images\a.png", r"Documents\b.docx", r"Music\c.mp3"]);
        assert_eq!(moves[0].from, desk().join("a.png"));
        assert_eq!(summary(&moves), [("Images".to_string(), 1), ("Documents".to_string(), 1), ("Music".to_string(), 1)]);
    }

    #[test]
    fn shortcuts_folders_hidden_and_unknown_files_stay() {
        let entries = [
            file("Chrome.lnk"),
            file("Site.url"),
            file("notes"),
            file("project.blend"),
            file("PortableApp.exe"),
            file("setup.msi"),
            Entry { name: "Images.png".into(), dir: true, hidden: false },
            Entry { name: "desktop.ini".into(), dir: false, hidden: true },
            Entry { name: "secret.png".into(), dir: false, hidden: true },
        ];
        assert_eq!(plan_with(&desk(), &entries, &|_| false), []);
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let taken: HashSet<PathBuf> = [desk().join(r"Images\a.png"), desk().join(r"Images\a (2).png")].into();
        let moves = plan_with(&desk(), &[file("a.png"), file("b")], &|p| taken.contains(p));
        assert_eq!(targets(&moves), [r"Images\a (3).png"]);
    }

    /// A fresh folder in the temp folder, with these files in it.
    fn real_desk(name: &str, files: &[&str]) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pixelperch-tidy-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for f in files {
            std::fs::write(d.join(f), f.as_bytes()).unwrap();
        }
        d
    }

    #[test]
    fn moving_and_undoing_puts_everything_back() {
        let d = real_desk("back", &["a.png", "b.pdf", "c.lnk"]);
        let entries = [file("a.png"), file("b.pdf"), file("c.lnk")];
        let moved = apply(&plan_with(&d, &entries, &|p| p.exists()));
        assert_eq!((moved.done.len(), moved.skipped), (2, 0));
        assert_eq!(std::fs::read(d.join(r"Images\a.png")).unwrap(), b"a.png");
        assert!(!d.join("a.png").exists() && d.join("c.lnk").exists());
        assert_eq!(undo(&moved), (2, Moved::default()));
        assert_eq!(std::fs::read(d.join("a.png")).unwrap(), b"a.png");
        // The folders it made, now empty, are gone again.
        assert!(!d.join("Images").exists() && !d.join("Documents").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn undo_leaves_a_file_whose_old_place_is_taken() {
        let d = real_desk("taken", &["a.png"]);
        let moved = apply(&plan_with(&d, &[file("a.png")], &|p| p.exists()));
        std::fs::write(d.join("a.png"), b"new").unwrap();
        let (back, left) = undo(&moved);
        assert_eq!((back, left.skipped), (0, 1));
        // What stayed can still be undone later, in its folder that isn't empty.
        assert_eq!((left.done, left.made), (moved.done.clone(), vec![d.join("Images")]));
        assert_eq!(std::fs::read(d.join("a.png")).unwrap(), b"new");
        assert_eq!(std::fs::read(d.join(r"Images\a.png")).unwrap(), b"a.png");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn undo_forgets_a_file_that_is_gone_from_its_folder() {
        let d = real_desk("gone", &["a.png", "b.png"]);
        let moved = apply(&plan_with(&d, &[file("a.png"), file("b.png")], &|p| p.exists()));
        std::fs::remove_file(d.join(r"Images\b.png")).unwrap();
        let (back, left) = undo(&moved);
        assert_eq!((back, left.skipped, left.done.len()), (1, 1, 0));
        assert!(d.join("a.png").exists() && !d.join("Images").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_last_tidy_is_kept_until_nothing_is_left_to_undo() {
        let file = kept::test_file("tidy-undo");
        let _ = std::fs::remove_file(&file);
        assert_eq!(last(&file), None);
        let moved = Moved { done: vec![Move { from: desk().join("a.png"), to: desk().join(r"Images\a.png") }], skipped: 2, made: vec![desk().join("Images")] };
        remember(&file, &moved);
        // Read back as after a restart; how many stayed is not kept.
        assert_eq!(last(&file), Some(Moved { skipped: 0, ..moved }));
        remember(&file, &Moved::default());
        assert_eq!(last(&file), None);
        assert!(!file.exists());
    }

    #[test]
    fn a_file_that_appeared_in_the_way_is_not_written_over() {
        let d = real_desk("over", &["a.png"]);
        let moves = plan_with(&d, &[file("a.png")], &|p| p.exists());
        std::fs::create_dir_all(d.join("Images")).unwrap();
        std::fs::write(d.join(r"Images\a.png"), b"mine").unwrap();
        let moved = apply(&moves);
        assert_eq!((moved.done.len(), moved.skipped), (0, 1));
        assert_eq!(std::fs::read(d.join(r"Images\a.png")).unwrap(), b"mine");
        assert!(d.join("a.png").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
