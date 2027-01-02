//! The icons in a folder's look (#539): each thing has the one Explorer shows
//! for it, a shortcut that of its app. The list is there at once, with plain
//! glyphs. The icons of what is on view come after it, are kept on shared
//! pictures, and go with the look.
//!
//! Windows' shell never lets go of an icon it has read, so a helper reads
//! them (`icon_helper.rs`).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_READONLY;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

use super::News;
use super::content::{Item, elsewhere};
use crate::events::{AppEvent, EventSender};
use crate::log;
use crate::render::device::RenderDevice;
use crate::render::sheet::{Picture, together};
use crate::taskbar::icon_helper::icon_pixels_aside;
use crate::taskbar::pins::program_file;

/// Rows whose icons are asked for together: those on view and a few more.
const AT_ONCE: usize = 32;
/// Icons read within this time come together: each time takes a picture of
/// its own, 64 KB at least.
const SOON: Duration = Duration::from_millis(150);
/// Files with an icon of their own. All others look like the rest of their
/// kind, which is read once.
const OWN: [&str; 13] = ["lnk", "exe", "url", "ico", "cur", "ani", "scr", "msc", "cpl", "com", "pif", "website", "appref-ms"];

/// What an icon belongs to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    /// One thing in the folder, by its name.
    Own(String),
    /// All files with this ending.
    Kind(String),
    /// All folders without a look of their own.
    Folders,
}

impl Source {
    /// What the icon of `name` belongs to; `None` leaves it its glyph.
    pub fn of(name: &str, folder: bool, attributes: u32) -> Option<Source> {
        if folder {
            // Explorer looks for another icon only in folders marked like this.
            let own = attributes & FILE_ATTRIBUTE_READONLY.0 != 0;
            return Some(if own { Source::Own(name.into()) } else { Source::Folders });
        }
        let kind = Path::new(name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        match OWN.contains(&kind.as_str()) {
            // Looking into it would download it.
            true if elsewhere(attributes) => None,
            true => Some(Source::Own(name.into())),
            false => Some(Source::Kind(kind)),
        }
    }
}

/// An icon, and the pixels it has (premultiplied BGRA).
#[derive(Debug)]
pub struct Read {
    of: Source,
    size: (u32, u32),
    pixels: Vec<u8>,
}

/// An icon's source, and where it is read from.
type Ask = (Source, String);

pub struct Icons {
    folder: String,
    /// Gone with this, the thread that reads ends.
    ask: Sender<Vec<Ask>>,
    asked: HashSet<Source>,
    here: HashMap<Source, Picture>,
}

impl Icons {
    /// For the things in `folder`, `px` large.
    pub fn start(folder: &str, px: i32, tx: &EventSender) -> Icons {
        let (ask, asked) = channel();
        let (tx, of) = (tx.clone(), folder.to_string());
        let spawned = std::thread::Builder::new().name("preview-icons".into()).spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            let tell = |icons| tx.send(AppEvent::Preview(News::Icons { folder: of.clone(), icons }));
            read_asked(&asked, |path| icon_of(path, px), tell);
        });
        if let Err(e) = spawned {
            log::debug(&format!("the thread for a folder's icons failed: {e}"));
        }
        Icons { folder: folder.to_string(), ask, asked: HashSet::new(), here: HashMap::new() }
    }

    pub fn get(&self, item: &Item) -> Option<&Picture> {
        self.here.get(item.icon.as_ref()?)
    }

    /// Asks for the icons of `page` rows from `top` on, and of those near them.
    pub fn on_view(&mut self, items: &[Item], top: usize, page: usize) {
        let new = wanted(items, top, page, &mut self.asked);
        let asks: Vec<Ask> = new.into_iter().filter_map(|i| Some((i.icon.clone()?, Path::new(&self.folder).join(&i.name).to_string_lossy().into_owned()))).collect();
        if !asks.is_empty() {
            let _ = self.ask.send(asks);
        }
    }

    /// Icons that were read; false when they are another folder's.
    pub fn take(&mut self, folder: &str, icons: Vec<Read>, dev: &RenderDevice) -> bool {
        if folder != self.folder {
            return false;
        }
        let pixels: Vec<_> = icons.iter().map(|i| (i.size.0, i.size.1, i.pixels.as_slice())).collect();
        match together(dev, &pixels) {
            Ok(pics) => self.here.extend(icons.iter().map(|i| i.of.clone()).zip(pics)),
            Err(e) => log::debug(&format!("a folder's icons failed: {e}")),
        }
        true
    }
}

/// The first thing for each icon that is wanted now and wasn't asked for:
/// what is on view comes first.
fn wanted<'a>(items: &'a [Item], top: usize, page: usize, asked: &mut HashSet<Source>) -> Vec<&'a Item> {
    let end = (top + page).min(items.len());
    let top = top.min(end);
    let (first, last) = (top / AT_ONCE * AT_ONCE, end.next_multiple_of(AT_ONCE).min(items.len()));
    let rows = (top..end).chain(first..top).chain(end..last);
    rows.map(|i| &items[i]).filter(|i| i.icon.as_ref().is_some_and(|s| asked.insert(s.clone()))).collect()
}

/// A shortcut whose own icon is gone has that of its program.
fn icon_of(path: &str, px: i32) -> Option<(u32, u32, Vec<u8>)> {
    let program = || program_file(path).filter(|p| p != path);
    icon_pixels_aside(path, px).or_else(|| icon_pixels_aside(&program()?, px))
}

/// Reads what is asked for until nobody is left to ask. What was asked last is
/// on view now, and comes first.
fn read_asked(asked: &Receiver<Vec<Ask>>, icon: impl Fn(&str) -> Option<(u32, u32, Vec<u8>)>, tell: impl Fn(Vec<Read>)) {
    while let Ok(first) = asked.recv() {
        let mut waiting = VecDeque::from(first);
        let (mut read, mut since) = (Vec::new(), Instant::now());
        while let Some((of, path)) = waiting.pop_front() {
            if let Some((w, h, pixels)) = icon(&path) {
                read.push(Read { of, size: (w, h), pixels });
            }
            if since.elapsed() >= SOON && !read.is_empty() {
                tell(std::mem::take(&mut read));
                since = Instant::now();
            }
            match asked.try_recv() {
                Ok(more) => waiting = more.into_iter().chain(waiting).collect(),
                Err(TryRecvError::Empty) => {}
                // The look is gone.
                Err(TryRecvError::Disconnected) => return,
            }
        }
        if !read.is_empty() {
            tell(read);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;

    use super::*;

    fn item(name: &str) -> Item {
        Item { name: name.into(), folder: false, icon: Source::of(name, false, 0) }
    }

    fn names(items: &[&Item]) -> Vec<String> {
        items.iter().map(|i| i.name.clone()).collect()
    }

    #[test]
    fn shortcuts_and_programs_have_their_own_icon_and_others_that_of_their_kind() {
        let own = |n: &str| Some(Source::Own(n.into()));
        assert_eq!(Source::of("Firefox.LNK", false, 0), own("Firefox.LNK"));
        assert_eq!(Source::of("Steam game.url", false, 0), own("Steam game.url"));
        assert_eq!(Source::of("a.txt", false, 0), Source::of("B.TXT", false, 0));
        assert_eq!(Source::of("LICENSE", false, 0), Some(Source::Kind(String::new())));
        assert_eq!(Source::of("src", true, 0), Some(Source::Folders));
        assert_eq!(Source::of("Music", true, FILE_ATTRIBUTE_READONLY.0), own("Music"));
        // A folder is no file with an ending.
        assert_eq!(Source::of("tools.exe", true, 0), Some(Source::Folders));
    }

    #[test]
    fn nothing_is_downloaded_for_its_icon() {
        let away = FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0;
        assert_eq!(Source::of("setup.exe", false, away), None);
        assert_eq!(Source::of("a.docx", false, away), Some(Source::Kind("docx".into())), "its name says enough");
    }

    #[test]
    fn what_is_on_view_is_asked_for_first_and_everything_once() {
        let items: Vec<Item> = (0..100).map(|i| item(&format!("{i}.lnk"))).collect();
        let mut asked = HashSet::new();
        let first = names(&wanted(&items, 10, 5, &mut asked));
        assert_eq!(first.len(), AT_ONCE);
        assert_eq!(first[..7], ["10.lnk", "11.lnk", "12.lnk", "13.lnk", "14.lnk", "0.lnk", "1.lnk"]);
        assert!(wanted(&items, 12, 5, &mut asked).is_empty(), "here already, or on their way");
        assert_eq!(wanted(&items, 30, 5, &mut asked).len(), AT_ONCE);
        assert_eq!(names(&wanted(&items, 98, 20, &mut asked)), ["98.lnk", "99.lnk", "96.lnk", "97.lnk"]);
        assert!(wanted(&[], 0, 20, &mut asked).is_empty() && wanted(&items[..3], 9, 2, &mut asked).is_empty());
        // A hundred texts have one icon.
        let texts: Vec<Item> = (0..100).map(|i| item(&format!("{i}.txt"))).collect();
        assert_eq!(names(&wanted(&texts, 0, 20, &mut asked)), ["0.txt"]);
    }

    #[test]
    fn what_was_asked_last_is_read_next() {
        let (ask, asked) = channel();
        let ask = RefCell::new(Some(ask));
        let asks = |n: &[&str]| n.iter().map(|n| (Source::Own(n.to_string()), n.to_string())).collect::<Vec<_>>();
        ask.borrow().as_ref().unwrap().send(asks(&["a", "b", "none"])).unwrap();
        let (order, told) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        let icon = |path: &str| {
            order.borrow_mut().push(path.to_string());
            match path {
                // Scrolled on meanwhile.
                "a" => ask.borrow().as_ref().unwrap().send(asks(&["x", "y"])).unwrap(),
                "none" => return None,
                _ => {}
            }
            Some((1, 1, vec![0; 4]))
        };
        let tell = |icons: Vec<Read>| {
            told.borrow_mut().extend(icons.into_iter().map(|i| i.of));
            // Seen: the look closes.
            ask.take();
        };
        read_asked(&asked, icon, tell);
        assert_eq!(*order.borrow(), ["a", "x", "y", "b", "none"]);
        assert_eq!(told.borrow().len(), 4, "one without an icon keeps its glyph");
    }

    #[test]
    fn once_the_look_is_gone_nothing_more_is_read() {
        let (ask, asked) = channel();
        ask.send(vec![(Source::Folders, "a".to_string()), (Source::Kind("b".into()), "b".to_string())]).unwrap();
        let ask = RefCell::new(Some(ask));
        let read = RefCell::new(0);
        let icon = |_: &str| {
            *read.borrow_mut() += 1;
            ask.take();
            Some((1, 1, vec![0; 4]))
        };
        read_asked(&asked, icon, |_| panic!("nobody is there"));
        assert_eq!(*read.borrow(), 1);
    }
}
