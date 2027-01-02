//! The user's own players (#481): apps on this PC, programs or websites that
//! the Music tab offers beside its built-in buttons while nothing plays.

use crate::ai::{apps_among, has_word, opens};
use crate::config::AiApp;

/// The most there is room for beside the built-in ones.
pub const MOST: usize = 4;
/// The longest name a button shows.
const MAX_NAME: usize = 24;

/// Names that tell a music player among the apps on this PC, as whole words.
const PLAYERS: [&str; 30] = [
    "aimp", "foobar2000", "vlc", "musicbee", "winamp", "mediamonkey", "tidal", "deezer", "qobuz", "itunes", "amazon music", "plexamp", "clementine", "strawberry", "mpc-hc",
    "mpc-be", "potplayer", "kmplayer", "gom player", "mpv", "audacious", "cider", "dopamine", "soundcloud", "spotify", "apple music", "media player", "youtube music", "audible", "roon",
];

/// Those of them that can be opened, with names a button has room for.
pub fn shown(own: &[AiApp]) -> Vec<(String, String)> {
    own.iter().filter(|a| opens(&a.target)).take(MOST).map(|a| (a.name.chars().take(MAX_NAME).collect(), a.target.clone())).collect()
}

/// What can be added from the apps (name, AppUserModelID) Windows lists: the
/// music players among them, or `all`.
pub fn to_add(apps: &[(String, String)], own: &[AiApp], all: bool) -> Vec<AiApp> {
    apps_among(apps, own, |name| all || has_word(name, &PLAYERS))
}

pub fn has_room(own: &[AiApp]) -> bool {
    own.len() < MOST
}

/// The list with `new` at its end, unless it is there, there is no room, or
/// it is nothing that can be opened.
pub fn after_adding(own: &[AiApp], new: AiApp) -> Option<Vec<AiApp>> {
    let there = own.iter().any(|a| a.target.eq_ignore_ascii_case(&new.target));
    (!there && has_room(own) && opens(&new.target)).then(|| own.iter().cloned().chain([new]).collect())
}

/// An app of the Applications folder, as the config names it.
#[cfg(test)]
pub fn app(name: &str, id: &str) -> AiApp {
    AiApp { name: name.into(), target: format!("{}{id}", crate::ai::APPS_FOLDER) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pc() -> Vec<(String, String)> {
        ["VLC media player", "Notepad", "AIMP", "Roonstone", "foobar2000"].map(|n| (n.to_string(), format!("{}.exe", n.replace(' ', "")))).to_vec()
    }

    #[test]
    fn players_on_this_pc_are_offered_first_and_every_app_when_asked() {
        let names = |own: &[AiApp], all| to_add(&pc(), own, all).into_iter().map(|a| a.name).collect::<Vec<_>>();
        assert_eq!(names(&[], false), ["AIMP", "foobar2000", "VLC media player"]);
        assert_eq!(names(&[app("AIMP", "aimp.exe")], false), ["foobar2000", "VLC media player"], "added already");
        assert_eq!(names(&[], true), ["AIMP", "foobar2000", "Notepad", "Roonstone", "VLC media player"]);
    }

    #[test]
    fn a_player_is_added_once_while_there_is_room() {
        let one = after_adding(&[], app("AIMP", "AIMP.exe")).expect("added");
        assert_eq!(after_adding(&one, app("AIMP", "aimp.exe")), None, "there already");
        assert_eq!(after_adding(&one, AiApp { name: "x".into(), target: "cmd /c x".into() }), None, "not openable");
        let full: Vec<AiApp> = (0..MOST).map(|i| app("P", &format!("p{i}.exe"))).collect();
        assert!(!has_room(&full) && after_adding(&full, app("AIMP", "AIMP.exe")).is_none());
    }

    #[test]
    fn only_what_can_be_opened_gets_a_button_and_long_names_are_cut() {
        let own = [
            AiApp { name: "bad".into(), target: r"C:\x.bat".into() },
            AiApp { name: "A player with a really long name".into(), target: r"D:\Music\player.exe".into() },
            AiApp { name: "Radio".into(), target: "https://radio.example.com/".into() },
        ];
        let got = shown(&own);
        assert_eq!(got.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["A player with a really l", "Radio"]);
        assert_eq!(got[1].1, "https://radio.example.com/");
    }

    #[test]
    fn they_are_written_so_the_config_reads_them_back() {
        let own = vec![app("AIMP", "AIMP.exe"), AiApp { name: "Radio".into(), target: "https://radio.example.com/".into() }];
        let text = crate::settings::edit::set_value("[music]\nlyrics = true\n", "music", "players", &crate::ai::apps_toml(&own));
        let music = crate::config::parse(&text).expect("parses").music;
        assert!(music.lyrics && music.players == own);
        assert!(crate::config::parse("").unwrap().music.players.is_empty());
    }
}
