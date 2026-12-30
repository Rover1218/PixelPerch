//! Fast searchable emoji catalog adapted from Switchblade (`src/emoji/`).
//! Trigger with `:keyword` (e.g. `:fire`, `:check`) or `emoji <word>` in Search.

use crate::search::score;

pub struct EmojiEntry {
    pub glyph: &'static str,
    pub name: &'static str,
    pub keywords: &'static [&'static str],
}

pub const CATALOG: &[EmojiEntry] = &[
    EmojiEntry { glyph: "🔥", name: "Fire", keywords: &["fire", "hot", "lit", "flame"] },
    EmojiEntry { glyph: "✅", name: "Check Mark", keywords: &["check", "done", "ok", "yes", "green", "pass"] },
    EmojiEntry { glyph: "❌", name: "Cross Mark", keywords: &["cross", "no", "fail", "error", "wrong", "x"] },
    EmojiEntry { glyph: "⚠️", name: "Warning", keywords: &["warning", "warn", "alert", "caution"] },
    EmojiEntry { glyph: "🚀", name: "Rocket", keywords: &["rocket", "launch", "ship", "deploy", "fast"] },
    EmojiEntry { glyph: "🎉", name: "Party Popper", keywords: &["party", "tada", "celebrate", "confetti", "win"] },
    EmojiEntry { glyph: "❤️", name: "Red Heart", keywords: &["heart", "love", "like", "red"] },
    EmojiEntry { glyph: "👍", name: "Thumbs Up", keywords: &["thumbs", "up", "ok", "approve", "lgtm", "yes"] },
    EmojiEntry { glyph: "👎", name: "Thumbs Down", keywords: &["thumbs", "down", "no", "reject"] },
    EmojiEntry { glyph: "🙏", name: "Folded Hands", keywords: &["thanks", "please", "pray", "gratitude"] },
    EmojiEntry { glyph: "😂", name: "Face with Tears of Joy", keywords: &["laugh", "lol", "joy", "funny", "haha"] },
    EmojiEntry { glyph: "😊", name: "Smiling Face", keywords: &["smile", "happy", "blush"] },
    EmojiEntry { glyph: "🤔", name: "Thinking Face", keywords: &["think", "hmm", "wonder", "question"] },
    EmojiEntry { glyph: "👀", name: "Eyes", keywords: &["eyes", "look", "review", "watch", "see"] },
    EmojiEntry { glyph: "💡", name: "Light Bulb", keywords: &["idea", "tip", "bulb", "insight"] },
    EmojiEntry { glyph: "🐛", name: "Bug", keywords: &["bug", "issue", "defect", "fix"] },
    EmojiEntry { glyph: "🔧", name: "Wrench", keywords: &["wrench", "fix", "tool", "config", "settings"] },
    EmojiEntry { glyph: "⚡", name: "High Voltage", keywords: &["zap", "fast", "perf", "lightning", "power"] },
    EmojiEntry { glyph: "🔒", name: "Locked", keywords: &["lock", "security", "private", "secret"] },
    EmojiEntry { glyph: "📌", name: "Pushpin", keywords: &["pin", "note", "important", "bookmark"] },
    EmojiEntry { glyph: "📝", name: "Memo", keywords: &["memo", "note", "docs", "write", "edit"] },
    EmojiEntry { glyph: "📦", name: "Package", keywords: &["package", "box", "release", "build", "crate"] },
    EmojiEntry { glyph: "🧪", name: "Test Tube", keywords: &["test", "lab", "experiment", "qa"] },
    EmojiEntry { glyph: "⏱️", name: "Stopwatch", keywords: &["timer", "clock", "time", "benchmark", "speed"] },
    EmojiEntry { glyph: "☕", name: "Hot Beverage", keywords: &["coffee", "tea", "break", "cafe"] },
    EmojiEntry { glyph: "✨", name: "Sparkles", keywords: &["sparkles", "magic", "new", "clean", "ai"] },
    EmojiEntry { glyph: "🎯", name: "Bullseye", keywords: &["target", "goal", "focus", "hit"] },
    EmojiEntry { glyph: "🧠", name: "Brain", keywords: &["brain", "smart", "think", "ai", "ml"] },
    EmojiEntry { glyph: "🔍", name: "Magnifying Glass", keywords: &["search", "find", "zoom", "inspect"] },
    EmojiEntry { glyph: "📎", name: "Paperclip", keywords: &["clip", "attach", "file", "link"] },
];

/// Searches emojis when the query starts with `:` (e.g. `:fire`) or `emoji ` (e.g. `emoji rocket`).
pub fn search(query: &str) -> Vec<(u32, &'static EmojiEntry)> {
    let q = query.trim();
    let needle = if let Some(rest) = q.strip_prefix(':') {
        rest.trim()
    } else if let Some(rest) = q.strip_prefix("emoji ").or_else(|| q.strip_prefix("EMOJI ")) {
        rest.trim()
    } else if q.eq_ignore_ascii_case("emoji") {
        ""
    } else {
        return Vec::new();
    };

    if needle.is_empty() {
        return CATALOG.iter().take(6).map(|e| (5, e)).collect();
    }

    let mut out = Vec::new();
    for entry in CATALOG {
        let best = score(entry.name, needle)
            .into_iter()
            .chain(entry.keywords.iter().filter_map(|k| score(k, needle)))
            .min();
        if let Some(s) = best {
            out.push((s + 1, entry));
        }
    }
    out.sort_by_key(|(s, _)| *s);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colon_and_emoji_prefix_find_matching_emojis() {
        let hits = search(":fire");
        assert_eq!(hits[0].1.glyph, "🔥");
        let hits2 = search("emoji rocket");
        assert_eq!(hits2[0].1.glyph, "🚀");
        assert!(search("fire").is_empty(), "plain word must not crowd normal app search");
    }
}
