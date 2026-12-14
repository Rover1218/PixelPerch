//! A backup in one `.pixelperch` file: the config and pinned playlists,
//! and notes, tasks and reminders when chosen. A restore is staged and
//! applied at the next start, before any tab reads its files.

use crate::i18n::tr;
use crate::{
    calendar::remind::Reminder,
    config, kept,
    music::playlists::{self, Playlist},
    notes::Note,
    todo::Todo,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};
use windows::core::Interface;
use windows::{
    Win32::{
        Foundation::HWND,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
        UI::Shell::{Common::COMDLG_FILTERSPEC, FOS_FORCEFILESYSTEM, FileOpenDialog, FileSaveDialog, IFileDialog, IFileOpenDialog, IFileSaveDialog, SIGDN_FILESYSPATH},
    },
    core::{HSTRING, PCWSTR, w},
};

const MAX: u64 = 32 * 1024 * 1024;
const PENDING: &str = "restore-pending.json";
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Backup {
    format: u8,
    config: String,
    playlists: Vec<Playlist>,
    notes: Option<Vec<Note>>,
    todos: Option<Vec<Todo>>,
    reminders: Option<Vec<Reminder>>,
}
fn saved<T: DeserializeOwned + Default>(dir: &Path, name: &str) -> io::Result<T> {
    match kept::read(&dir.join(name)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e),
    }
}
impl Backup {
    pub fn collect(dir: &Path, include: [bool; 3]) -> io::Result<Self> {
        let config = match fs::read_to_string(dir.join("config.toml")) {
            Ok(s) => s,
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e),
        };
        let b = Self {
            format: 1,
            config,
            playlists: saved(dir, "playlists.json")?,
            notes: include[0].then(|| saved(dir, "notes.json")).transpose()?,
            todos: include[1].then(|| saved(dir, "todos.json")).transpose()?,
            reminders: include[2].then(|| saved(dir, "reminders.json")).transpose()?,
        };
        b.validate()?;
        Ok(b)
    }
    fn validate(&self) -> io::Result<()> {
        if self.format != 1 || self.playlists.len() > playlists::MOST || !self.playlists.iter().all(playlists::valid) {
            return Err(io::Error::other("Invalid PixelPerch backup"));
        }
        config::parse(&self.config).map_err(|e| io::Error::other(e.to_string()))?;
        Ok(())
    }
    pub fn read(path: &Path) -> io::Result<Self> {
        let mut bytes = Vec::new();
        fs::File::open(path)?.take(MAX + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX {
            return Err(io::Error::other("Maximum backup size: 32 MiB"));
        }
        let b: Self = serde_json::from_slice(&bytes)?;
        b.validate()?;
        Ok(b)
    }
    pub fn write(&self, path: &Path) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(self)?;
        if bytes.len() as u64 > MAX {
            return Err(io::Error::other("Maximum backup size: 32 MiB"));
        }
        // The temporary file belongs to this export; leave the previous backup intact on error.
        let tmp = path.with_file_name(format!(".pixelperch-export-{}.tmp", std::process::id()));
        let mut f = fs::File::create_new(&tmp)?;
        let result = (|| {
            use std::io::Write;
            f.write_all(&bytes)?;
            f.sync_all()?;
            drop(f);
            fs::rename(&tmp, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
    pub fn summary(&self) -> String {
        let mut lines = vec![tr("Settings and tabs").to_string(), format!("Playlists: {}", self.playlists.len())];
        for (label, count) in
            [(tr("Notes"), self.notes.as_ref().map(Vec::len)), (tr("Tasks"), self.todos.as_ref().map(Vec::len)), (tr("Reminders"), self.reminders.as_ref().map(Vec::len))]
        {
            if let Some(n) = count {
                lines.push(format!("{label}: {n}"));
            }
        }
        lines.join("\r\n")
    }
    pub fn stage(&self, dir: &Path) -> io::Result<()> {
        self.validate()?;
        kept::save(&dir.join(PENDING), self)
    }
}
/// Apply before any panel reads its files. A pending operation survives interruption and retries on startup.
pub fn finish(dir: &Path) -> io::Result<()> {
    let pending = dir.join(PENDING);
    if !pending.exists() {
        return Ok(());
    }
    let b: Backup = serde_json::from_slice(&kept::read(&pending)?)?;
    b.validate()?;
    kept::save(&dir.join("playlists.json"), &b.playlists)?;
    if let Some(v) = b.notes {
        kept::save(&dir.join("notes.json"), &v)?;
    }
    if let Some(v) = b.todos {
        kept::save(&dir.join("todos.json"), &v)?;
    }
    if let Some(v) = b.reminders {
        kept::save(&dir.join("reminders.json"), &v)?;
    }
    let tmp = dir.join("restore-config.tmp");
    fs::write(&tmp, b.config)?;
    fs::rename(tmp, dir.join("config.toml"))?;
    fs::remove_file(pending)
}
pub fn pick(save: bool, owner: Option<HWND>) -> windows::core::Result<Option<PathBuf>> {
    unsafe {
        let d: IFileDialog = if save {
            let a: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
            a.SetFileName(w!("PixelPerch.pixelperch"))?;
            a.cast()?
        } else {
            let a: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            a.cast()?
        };
        d.SetOptions(d.GetOptions()? | FOS_FORCEFILESYSTEM)?;
        d.SetDefaultExtension(w!("pixelperch"))?;
        d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("PixelPerch"), pszSpec: w!("*.pixelperch") }])?;
        d.SetTitle(&HSTRING::from(if save { tr("Export backup") } else { tr("Restore backup") }))?;
        if let Err(e) = d.Show(owner) {
            if e.code().0 as u32 == 0x800704c7 {
                return Ok(None);
            }
            return Err(e);
        }
        let raw = d.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let result = PCWSTR(raw.0).to_string();
        CoTaskMemFree(Some(raw.0.cast()));
        Ok(Some(result?.into()))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restores_selected_data_and_preserves_excluded_files() {
        let dir = std::env::temp_dir().join(format!("pp-backup-roundtrip-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("config.toml"), "[music]\nlyrics = true\n").unwrap();
        kept::save(&dir.join("notes.json"), &vec![Note { text: "demo".into(), at_ms: 3 }]).unwrap();
        let b = Backup::collect(&dir, [true, false, false]).unwrap();
        let p = dir.join("export.pixelperch");
        b.write(&p).unwrap();
        fs::write(dir.join("config.toml"), "").unwrap();
        fs::write(dir.join("todos.json"), "[]").unwrap();
        Backup::read(&p).unwrap().stage(&dir).unwrap();
        finish(&dir).unwrap();
        finish(&dir).unwrap();
        assert!(fs::read_to_string(dir.join("config.toml")).unwrap().contains("lyrics = true"));
        assert_eq!(fs::read_to_string(dir.join("todos.json")).unwrap(), "[]");
        assert_eq!(saved::<Vec<Note>>(&dir, "notes.json").unwrap()[0].text, "demo");
        fs::remove_dir_all(dir).unwrap();
    }
}
