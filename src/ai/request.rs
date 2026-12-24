//! Cancellable, bounded streaming chat over Windows HTTP, without redirects.

use super::chat::{Connection, MAX_REPLY, Message, Stream};
use crate::events::{AppEvent, EventSender};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use windows::Foundation::{IAsyncOperation, IAsyncOperationWithProgress, Uri};
use windows::Storage::Streams::{DataReader, InputStreamOptions, UnicodeEncoding};
use windows::Web::Http::Filters::{
    HttpBaseProtocolFilter, HttpCacheReadBehavior, HttpCacheWriteBehavior, HttpCookieUsageBehavior,
};
use windows::Web::Http::{
    HttpClient, HttpCompletionOption, HttpMethod, HttpProgress, HttpRequestMessage,
    HttpResponseMessage, HttpStringContent,
};
use windows::core::{HSTRING, Result};

/// The most a reply may be long, in the provider's tokens.
const MAX_TOKENS: u32 = 4096;

/// How long the server may think before two pieces of a reply.
const IDLE: Duration = Duration::from_secs(120);

#[derive(Debug)]
pub enum News {
    Chunk(u64, String),
    Done(u64, End),
}

/// How a reply ended when nobody stopped it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum End {
    Whole,
    /// Nothing to show.
    Nothing,
    /// It asked for a tool, and this chat has none.
    Tool,
    /// Stopped at its length limit.
    Length,
    /// The connection failed, or was cut before the reply's end.
    Cut,
}

/// What is waiting on the network. Closing the client doesn't end it, and a
/// server that stops in the middle of a reply would keep its thread for good.
#[derive(Default)]
struct Flying {
    send: Mutex<Option<IAsyncOperationWithProgress<HttpResponseMessage, HttpProgress>>>,
    load: Mutex<Option<IAsyncOperation<u32>>>,
}

impl Flying {
    /// Ends only what is still running; a wait that is over is forgotten.
    fn cancel(&self) {
        let send = self.send.lock().ok().and_then(|mut slot| slot.take());
        if let Some(op) = send {
            let _ = op.Cancel();
        }
        let load = self.load.lock().ok().and_then(|mut slot| slot.take());
        if let Some(op) = load {
            let _ = op.Cancel();
        }
    }
}

#[derive(Default)]
pub struct Request {
    stopped: Arc<AtomicBool>,
    flying: Arc<Flying>,
}

impl Request {
    pub fn cancel(&self) {
        self.stopped.store(true, Ordering::Release);
        self.flying.cancel();
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub fn start(id: u64, connection: Connection, messages: Vec<Message>, tx: EventSender) -> Request {
    let request = Request::default();
    let stopped = request.stopped.clone();
    let flying = request.flying.clone();
    crate::net::spawn("ai-chat", move || {
        let (alive_tx, alive_rx) = mpsc::channel::<bool>();
        let timeout_stop = stopped.clone();
        let timeout_flying = flying.clone();
        // Ends a reply only when the server goes quiet, however long the reply
        // is. The timer ends as soon as the request does; it never polls.
        crate::net::spawn("ai-timeout", move || {
            loop {
                match alive_rx.recv_timeout(IDLE) {
                    Ok(true) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Ok(false) => {}
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        timeout_stop.store(true, Ordering::Release);
                        timeout_flying.cancel();
                        break;
                    }
                }
            }
        });
        let end =
            run(id, connection, messages, &tx, &stopped, &flying, &alive_tx).unwrap_or(End::Cut);
        let _ = alive_tx.send(true);
        tx.send(AppEvent::AiChat(News::Done(id, end)));
    });
    request
}

fn run(
    id: u64,
    connection: Connection,
    messages: Vec<Message>,
    tx: &EventSender,
    stopped: &AtomicBool,
    flying: &Flying,
    alive: &mpsc::Sender<bool>,
) -> Result<End> {
    if !connection.valid() || stopped.load(Ordering::Acquire) {
        return Ok(End::Cut);
    }
    let filter = HttpBaseProtocolFilter::new()?;
    filter.SetAllowAutoRedirect(false)?;
    filter.SetAllowUI(false)?;
    filter.SetCookieUsageBehavior(HttpCookieUsageBehavior::NoCookies)?;
    filter
        .CacheControl()?
        .SetReadBehavior(HttpCacheReadBehavior::NoCache)?;
    filter
        .CacheControl()?
        .SetWriteBehavior(HttpCacheWriteBehavior::NoCache)?;
    let client = HttpClient::Create(&filter)?;
    let body = serde_json::json!({
        "model": connection.model.trim(), "messages": messages,
        "stream": true, "max_tokens": MAX_TOKENS
    })
    .to_string();
    let request = HttpRequestMessage::Create(
        &HttpMethod::Post()?,
        &Uri::CreateUri(&HSTRING::from(connection.endpoint.trim()))?,
    )?;
    request.SetContent(
        &HttpStringContent::CreateFromStringWithEncodingAndMediaType(
            &HSTRING::from(body),
            UnicodeEncoding::Utf8,
            &HSTRING::from("application/json"),
        )?,
    )?;
    if !connection.key.is_empty() {
        request.Headers()?.TryAppendWithoutValidation(
            &HSTRING::from("Authorization"),
            &HSTRING::from(format!("Bearer {}", connection.key)),
        )?;
    }
    // Each wait is put where `cancel` finds it before it is waited for, and
    // looked for a stop after: a cancel in between is never missed. Over, it
    // is forgotten, so that a stop later leaves it alone.
    let sending =
        client.SendRequestWithOptionAsync(&request, HttpCompletionOption::ResponseHeadersRead)?;
    if let Ok(mut slot) = flying.send.lock() {
        *slot = Some(sending.clone());
    }
    if stopped.load(Ordering::Acquire) {
        return Ok(End::Cut);
    }
    let response = sending.join()?;
    if let Ok(mut slot) = flying.send.lock() {
        *slot = None;
    }
    if !response.IsSuccessStatusCode()? || stopped.load(Ordering::Acquire) {
        return Ok(End::Cut);
    }
    let reader =
        DataReader::CreateDataReader(&response.Content()?.ReadAsInputStreamAsync()?.join()?)?;
    reader.SetInputStreamOptions(InputStreamOptions::Partial)?;
    let mut parser = Stream::default();
    let mut total = 0;
    loop {
        if stopped.load(Ordering::Acquire) {
            return Ok(End::Cut);
        }
        let loading = reader.LoadAsync(4096)?;
        if let Ok(mut slot) = flying.load.lock() {
            *slot = Some(loading.clone());
        }
        if stopped.load(Ordering::Acquire) {
            return Ok(End::Cut);
        }
        let size = loading.join()?;
        if let Ok(mut slot) = flying.load.lock() {
            *slot = None;
        }
        let _ = alive.send(false);
        if size == 0 {
            break;
        }
        let mut bytes = vec![0; size as usize];
        reader.ReadBytes(&mut bytes)?;
        let Ok(chunks) = parser.push(&bytes) else {
            return Ok(End::Cut);
        };
        let chunk = chunks.concat();
        total += chunk.len();
        if total > MAX_REPLY {
            return Ok(End::Cut);
        }
        if !chunk.is_empty() && !stopped.load(Ordering::Acquire) {
            tx.send(AppEvent::AiChat(News::Chunk(id, chunk)));
        }
        if parser.complete() {
            break;
        }
    }
    if !parser.complete() || stopped.load(Ordering::Acquire) {
        return Ok(End::Cut);
    }
    Ok(match parser.finish() {
        Some("length") => End::Length,
        Some("tool_calls" | "function_call") => End::Tool,
        _ if total == 0 => End::Nothing,
        _ => End::Whole,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// What a made-up provider on this PC answers with: each piece after
    /// `pause` ms, then its end (`true`) or a connection closed early.
    type Script = Vec<(u64, &'static str)>;

    /// An HTTP/1.1 server on the loopback address only, for `count` requests.
    fn server(count: usize, script: Arc<Script>, ends: bool) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for _ in 0..count {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut got = [0u8; 4096];
                let _ = stream.read(&mut got);
                let mut say = |bytes: &[u8]| stream.write_all(bytes).is_ok();
                if !say(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n") {
                    continue;
                }
                for (pause, data) in script.iter() {
                    std::thread::sleep(Duration::from_millis(*pause));
                    if !say(format!("{:X}\r\n{data}\r\n", data.len()).as_bytes()) {
                        break;
                    }
                }
                if ends {
                    let _ = say(b"0\r\n\r\n");
                }
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
        });
        port
    }

    fn connection(port: u16) -> Connection {
        Connection {
            endpoint: format!("http://127.0.0.1:{port}/v1/chat/completions"),
            model: "made-up".into(),
            key: String::new(),
        }
    }

    /// Runs one request to the end; what was said, how it ended, how long.
    fn ask(port: u16, stop_after: Option<&str>) -> (Vec<String>, End, Duration) {
        // No window: nothing is told, the events are read from the channel.
        let (tx, rx) = EventSender::new(windows::Win32::Foundation::HWND(std::ptr::null_mut()));
        let started = std::time::Instant::now();
        let request = start(7, connection(port), Vec::new(), tx);
        let (mut pieces, mut end) = (Vec::new(), End::Cut);
        while let Ok(event) = rx.recv_timeout(Duration::from_secs(20)) {
            match event {
                AppEvent::AiChat(News::Chunk(_, text)) => {
                    pieces.push(text.clone());
                    if stop_after == Some(text.as_str()) {
                        request.cancel();
                    }
                }
                AppEvent::AiChat(News::Done(_, how)) => {
                    end = how;
                    break;
                }
                _ => {}
            }
        }
        (pieces, end, started.elapsed())
    }

    const FIRST: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"}}]}\n\n";
    const SECOND: &str = "data: {\"choices\":[{\"delta\":{\"content\":\" there\"}}]}\n\n";
    const END: &str = "data: [DONE]\n\n";

    #[test]
    #[ignore = "opens a socket on this PC's loopback address"]
    fn live_chat_streams_a_whole_reply() {
        let port = server(
            1,
            Arc::new(vec![(50, FIRST), (200, SECOND), (50, END)]),
            true,
        );
        let (pieces, end, _) = ask(port, None);
        assert_eq!(pieces, ["Hello", " there"]);
        assert_eq!(end, End::Whole);
    }

    #[test]
    #[ignore = "opens a socket on this PC's loopback address"]
    fn live_chat_stops_on_cancel_even_while_the_server_says_nothing() {
        // The server goes quiet for 8 s after the first piece: only `Cancel`
        // on the wait itself gets the thread back before that is over.
        let port = server(1, Arc::new(vec![(50, FIRST), (8000, END)]), true);
        let (pieces, end, took) = ask(port, Some("Hello"));
        assert_eq!(pieces, ["Hello"]);
        assert_eq!(end, End::Cut);
        assert!(took < Duration::from_secs(5), "took {took:?}");
    }

    #[test]
    #[ignore = "opens a socket on this PC's loopback address"]
    fn live_chat_does_not_take_a_cut_off_reply_for_a_whole_one() {
        let port = server(1, Arc::new(vec![(50, FIRST), (100, SECOND)]), false);
        let (pieces, end, _) = ask(port, None);
        assert_eq!(pieces, ["Hello", " there"]);
        assert_eq!(end, End::Cut);
    }

    #[test]
    #[ignore = "opens a socket on this PC's loopback address"]
    fn live_chat_says_when_the_assistant_asked_for_a_tool() {
        let asked = "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n";
        let port = server(1, Arc::new(vec![(50, asked), (50, END)]), true);
        let (pieces, end, _) = ask(port, None);
        assert!(pieces.is_empty());
        assert_eq!(end, End::Tool);
    }
}
