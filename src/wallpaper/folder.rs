//! Pictures from a folder of the user's, shown as one more section beside
//! the services' ones: which files can be used, and a name for each.

use std::path::{Path, PathBuf};

use super::sources::Picture;

/// The endings that may be pictures (WIC decides whether one opens).
pub const EXTENSIONS: [&str; 8] = ["jpg", "jpeg", "png", "bmp", "gif", "tif", "tiff", "webp"];

/// What a local picture's name starts with.
const PREFIX: &str = "file-";

/// A stable name for a file, safe as part of a path: its own name hashed,
/// so the same picture keeps the same id between runs.
pub fn id_of(file: &str) -> String {
    // FNV-1a, 64 bits: short, and the same on every run.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in file.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{PREFIX}{h:016x}")
}

/// Whether `id` names one of the folder's pictures.
pub fn is_local(id: &str) -> bool {
    id.strip_prefix(PREFIX).is_some_and(|h| h.len() == 16 && h.chars().all(|c| c.is_ascii_hexdigit()))
}

fn is_picture_file(p: &Path) -> bool {
    p.is_file() && p.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// The folder's pictures, by name.
pub fn list(dir: &Path) -> Vec<Picture> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| is_picture_file(p)).collect();
    files.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default());
    files
        .into_iter()
        .filter_map(|p| {
            let name = p.file_name()?.to_str()?;
            Some(Picture { id: id_of(name), title: name.to_string() })
        })
        .collect()
}

/// The file `id` names now, if it is still there.
pub fn path_of(dir: &Path, id: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.is_file() && p.file_name().is_some_and(|n| id_of(&n.to_string_lossy()) == id))
}

/// What local picture `id` is, as bytes; it is cut to the screen elsewhere.
pub fn read(dir: &Path, id: &str) -> Result<Vec<u8>, String> {
    let path = path_of(dir, id).ok_or_else(|| k!("Couldn't open the picture").to_string())?;
    std::fs::read(&path).map_err(|e| {
        crate::log::debug(&format!("reading {} failed: {e}", path.display()));
        k!("Couldn't open the picture").to_string()
    })
}

/// Which local picture a cut file of ours shows (`<id>_<w>x<h>.jpg`).
pub fn id_of_file(name: &str) -> Option<&str> {
    let id = name.strip_suffix(".jpg")?.rsplit_once('_')?.0;
    is_local(id).then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pixelperch-folder-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn pictures_are_listed_by_name_and_others_left_out() {
        let dir = temp("list");
        for name in ["b.png", "a.JPG", "notes.txt", "c.webp"] {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        std::fs::create_dir(dir.join("d.jpg")).unwrap();
        let got: Vec<String> = list(&dir).into_iter().map(|p| p.title).collect();
        assert_eq!(got, ["a.JPG", "b.png", "c.webp"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_id_leads_back_to_its_file_and_stays_the_same() {
        let dir = temp("id");
        std::fs::write(dir.join("holiday.jpg"), "x").unwrap();
        let id = id_of("holiday.jpg");
        assert_eq!(id, id_of("holiday.jpg"));
        assert!(is_local(&id) && !is_local("OHR.A_1") && !is_local("file-xyz"));
        assert_eq!(path_of(&dir, &id).unwrap(), dir.join("holiday.jpg"));
        std::fs::write(dir.join("other.jpg"), "x").unwrap();
        assert_ne!(id_of("other.jpg"), id);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_cut_file_of_ours_says_which_picture_it_was() {
        let id = id_of("holiday.jpg");
        assert_eq!(id_of_file(&format!("{id}_1920x1080.jpg")), Some(id.as_str()));
        for other in ["yours-1-0.jpg", "OHR.A_1_1920x1080.jpg", "file-0123_1x1.jpg"] {
            assert_eq!(id_of_file(other), None, "{other}");
        }
    }
}
