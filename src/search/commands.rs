//! Quick actions in Search: “timer 15 min”, “screenshot”, “create note”…
//! found by their words in English and Spanish, done by the island.

use super::{Found, Target};
use crate::i18n::tr;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Command {
    Capture,
    Timer(u32),
    Note,
    Clipboard,
    Settings,
    Downloads,
}

impl Command {
    pub fn valid(self) -> bool {
        !matches!(self, Self::Timer(n) if !(1..=1440).contains(&n))
    }

    pub fn result(self) -> Found {
        let name = match self {
            Self::Capture => tr("Capture a region").into(),
            Self::Timer(n) => format!("{} · {n} min", tr("Start timer")),
            Self::Note => tr("Create note").into(),
            Self::Clipboard => tr("Search clipboard").into(),
            Self::Settings => tr("PixelPerch settings").into(),
            Self::Downloads => tr("Open Downloads").into(),
        };
        Found { name, detail: "PixelPerch".into(), target: Target::Command(self) }
    }
}

pub fn matches(query: &str) -> Vec<Found> {
    let text = query.trim().to_lowercase();
    if text.len() < 2 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (command, aliases) in [
        (Command::Capture, &["captura", "capturar", "captura de pantalla", "screenshot", "capture"][..]),
        (Command::Note, &["crear nota", "nueva nota", "create note", "new note"]),
        (Command::Clipboard, &["buscar en portapapeles", "buscar en el portapapeles", "portapapeles", "search clipboard", "clipboard"]),
        (Command::Settings, &["ajustes", "configuración", "configuracion", "abrir ajustes", "pixelperch settings", "settings"]),
        (Command::Downloads, &["abrir descargas", "descargas", "open downloads", "downloads"]),
    ] {
        if aliases.iter().any(|s| s.starts_with(&text)) {
            out.push(command.result());
        }
    }
    let tokens: Vec<_> = text.split_whitespace().collect();
    if let [first, rest @ ..] = tokens.as_slice() {
        if ["temporizador", "timer"].iter().any(|s| s.starts_with(first)) {
            let n = match rest {
                [] => Some(15),
                [n] => n.parse().ok(),
                [n, unit] if ["m", "min", "mins", "minutos", "minutes"].contains(unit) => n.parse().ok(),
                _ => None,
            };
            if let Some(cmd) = n.map(Command::Timer).filter(|c| c.valid()) {
                out.push(cmd.result());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timer_duration_and_aliases() {
        assert_eq!(matches("Temporizador 23 min")[0].target, Target::Command(Command::Timer(23)));
        assert!(matches("timer 0").is_empty());
        assert!(matches("timer 99999999 min").is_empty());
        assert_eq!(matches("screenshot")[0].target, Target::Command(Command::Capture));
    }
}
