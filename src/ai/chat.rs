//! User-chosen chat endpoint, bounded messages and an account-sealed connection.

use crate::clipboard::secret::protect;
use serde::{Deserialize, Serialize};
use std::io::{self, Read};

pub const MAX_INPUT: usize = 4096;
pub const MAX_REPLY: usize = 64 * 1024;
pub const MAX_CONTEXT: usize = 96 * 1024;
pub const MAX_TURNS: usize = 12;

#[derive(Default, Serialize, Deserialize)]
pub struct Connection {
    pub endpoint: String,
    pub model: String,
    pub key: String,
}

impl Connection {
    pub fn load() -> Self {
        let file = crate::config::data_dir().join("ai-connection.bin");
        let bytes = (|| {
            let mut bytes = Vec::new();
            std::fs::File::open(file)
                .ok()?
                .take(32 * 1024 + 1)
                .read_to_end(&mut bytes)
                .ok()?;
            (bytes.len() <= 32 * 1024).then_some(bytes)
        })();
        bytes
            .and_then(|b| protect(&b, false))
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> io::Result<()> {
        let bytes = serde_json::to_vec(self)?;
        let sealed = protect(&bytes, true).ok_or_else(|| io::Error::other("not encrypted"))?;
        crate::kept::write_plain(
            &crate::config::data_dir().join("ai-connection.bin"),
            &sealed,
        )
    }

    pub fn valid(&self) -> bool {
        valid_endpoint(&self.endpoint)
            && !self.model.trim().is_empty()
            && self.model.len() <= 128
            && !self.model.chars().any(char::is_control)
            && self.key.len() <= 4096
            && !self.key.chars().any(char::is_control)
    }
}

/// HTTP is deliberately limited to literal loopback addresses, never DNS names.
pub fn valid_endpoint(url: &str) -> bool {
    if url.len() > 2048
        || !url.is_ascii()
        || url
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
        || url.contains(['@', '?', '#', '\\', '%'])
    {
        return false;
    }
    let (tls, rest) = if let Some(s) = url.strip_prefix("https://") {
        (true, s)
    } else if let Some(s) = url.strip_prefix("http://") {
        (false, s)
    } else {
        return false;
    };
    let Some((authority, path)) = rest.split_once('/') else {
        return false;
    };
    if !(path == "chat/completions" || path.ends_with("/chat/completions")) || path.contains("//") {
        return false;
    }
    let (host, port) = if let Some(s) = authority.strip_prefix('[') {
        let Some((ip, suffix)) = s.split_once(']') else {
            return false;
        };
        if ip.parse::<std::net::Ipv6Addr>().is_err() {
            return false;
        }
        let port = if suffix.is_empty() {
            None
        } else {
            suffix.strip_prefix(':')
        };
        if !suffix.is_empty() && port.is_none() {
            return false;
        }
        (format!("[{ip}]"), port)
    } else {
        let (h, p) = authority
            .split_once(':')
            .map_or((authority, None), |(h, p)| (h, Some(p)));
        if h.is_empty()
            || !h
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        {
            return false;
        }
        (h.to_string(), p)
    };
    if port.is_some_and(|p| p.parse::<u16>().ok().is_none_or(|n| n == 0)) {
        return false;
    }
    tls || host == "127.0.0.1" || host == "[::1]"
}

#[derive(Clone, Debug, Serialize)]
pub struct Message {
    pub role: &'static str,
    pub content: String,
}

/// What the assistant is told about itself: without it, models that expect
/// tools say "let me look that up" and stop.
pub const TOLD: &str = "You answer in a chat inside a desktop app. You have no tools: you cannot open, read or create files, run commands or browse the web. Asked to do such a thing, say so in one sentence and give what can be given as text instead, for example the content of a file.";

/// Drop complete oldest turns, not one half of a conversation. What the
/// assistant was told about itself (the first message) stays.
pub fn trim_context(messages: &mut Vec<Message>) {
    while messages.len() > MAX_TURNS * 2
        || messages.iter().map(|m| m.content.len()).sum::<usize>() > MAX_CONTEXT
    {
        let first = usize::from(messages.first().is_some_and(|m| m.role == "system"));
        if messages.len() < first + 2 {
            break;
        }
        messages.drain(first..first + 2);
    }
}

/// SSE can arrive split anywhere, including inside a UTF-8 character.
#[derive(Default)]
pub struct Stream {
    pending: Vec<u8>,
    total: usize,
    done: bool,
    /// Why the provider stopped, in its words (`finish_reason`).
    finish: Option<String>,
}

impl Stream {
    pub fn complete(&self) -> bool {
        self.done
    }
    pub fn finish(&self) -> Option<&str> {
        self.finish.as_deref()
    }
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<String>, ()> {
        self.total += bytes.len();
        if self.total > 1024 * 1024 {
            return Err(());
        }
        self.pending.extend_from_slice(bytes);
        let mut chunks = Vec::new();
        while let Some(end) = self.pending.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=end).collect();
            let line = std::str::from_utf8(&line).map_err(|_| ())?.trim_end();
            if self.done || line.is_empty() {
                continue;
            }
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let data = data.trim();
            if data == "[DONE]" {
                self.done = true;
                continue;
            }
            let value: serde_json::Value = serde_json::from_str(data).map_err(|_| ())?;
            if value.get("error").is_some() {
                return Err(());
            }
            if let Some(reason) = value
                .pointer("/choices/0/finish_reason")
                .and_then(|v| v.as_str())
            {
                self.finish = Some(reason.to_string());
            }
            if let Some(text) = value
                .pointer("/choices/0/delta/content")
                .and_then(|v| v.as_str())
            {
                chunks.push(text.to_string());
            }
        }
        if self.pending.len() > 128 * 1024 {
            return Err(());
        }
        Ok(chunks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remote_requires_tls_and_local_http_requires_a_literal_loopback() {
        for url in [
            "https://api.example.com/v1/chat/completions",
            "http://127.0.0.1:11434/v1/chat/completions",
            "http://[::1]:1234/v1/chat/completions",
        ] {
            assert!(valid_endpoint(url), "{url}");
        }
        for url in [
            "http://example.com/v1/chat/completions",
            "http://localhost/v1/chat/completions",
            "https://user@host/v1/chat/completions",
            "https://host:0/v1/chat/completions",
            "https://host/v1/chat/completions?key=x",
            "https://host\\evil/v1/chat/completions",
        ] {
            assert!(!valid_endpoint(url), "{url}");
        }
    }
    #[test]
    fn streaming_handles_split_unicode_and_rejects_errors() {
        let bytes = "data: {\"choices\":[{\"delta\":{\"content\":\"سلام\"}}]}\r\n\n".as_bytes();
        let mut stream = Stream::default();
        let mut output = Vec::new();
        for b in bytes {
            output.extend(stream.push(&[*b]).unwrap());
        }
        assert_eq!(output, ["سلام"]);
        assert!(stream.push(b"data: {\"error\":{}}\n").is_err());
    }
    #[test]
    fn a_cut_stream_is_not_a_complete_reply() {
        let mut stream = Stream::default();
        assert_eq!(
            stream
                .push(b"data: {\"choices\":[{\"delta\":{\"content\":\"hello\"}}]}\n\n")
                .unwrap(),
            ["hello"]
        );
        assert!(!stream.complete());
        stream.push(b"data: [DONE]\r\n\r\n").unwrap();
        assert!(stream.complete());
        assert!(
            stream
                .push(b"data: {\"choices\":[{\"delta\":{\"content\":\"ignored\"}}]}\n")
                .unwrap()
                .is_empty()
        );
    }
    #[test]
    fn context_is_bounded_in_complete_turns() {
        let mut messages: Vec<_> = (0..40)
            .map(|i| Message {
                role: if i % 2 == 0 { "user" } else { "assistant" },
                content: "hello".into(),
            })
            .collect();
        trim_context(&mut messages);
        assert_eq!(messages.len(), MAX_TURNS * 2);
        assert_eq!(messages[0].role, "user");
    }
    #[test]
    fn the_assistant_is_told_about_itself_for_as_long_as_the_chat_lasts() {
        let mut messages = vec![Message {
            role: "system",
            content: TOLD.into(),
        }];
        messages.extend((0..40).map(|i| Message {
            role: if i % 2 == 0 { "user" } else { "assistant" },
            content: "hello".into(),
        }));
        trim_context(&mut messages);
        assert!(messages.len() <= MAX_TURNS * 2 && messages.len() % 2 == 1);
        assert_eq!(messages[0].role, "system");
        assert_eq!(messages[1].role, "user");
    }
    #[test]
    fn a_reply_says_why_it_stopped() {
        let mut stream = Stream::default();
        stream
            .push(b"data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\ndata: [DONE]\n\n")
            .unwrap();
        assert_eq!(stream.finish(), Some("tool_calls"));
        assert!(stream.complete());
    }
}
