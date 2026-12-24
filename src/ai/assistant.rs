//! Native, opt-in chat beside the existing assistant launcher.

use super::chat::{Connection, MAX_INPUT, MAX_REPLY, Message, TOLD, trim_context};
use super::request::{self, News, Request};
use crate::events::AppEvent;
use crate::i18n::tr;
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId};
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::textbox::TextBox;
use std::time::Instant;
use windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY;

#[cfg(test)]
#[path = "assistant_tests.rs"]
mod tests;

#[derive(Clone, Debug, PartialEq)]
pub enum ChatAction {
    Launcher,
    Chat,
    Settings,
    Field(usize),
    Save,
    Send,
    Stop,
    Copy,
    Clear,
}

pub struct Assistant {
    launcher: super::panel::AiPanel,
    chat: bool,
    settings: bool,
    loaded: bool,
    fields: [Field; 4],
    selected: Option<usize>,
    messages: Vec<Message>,
    /// Never send earlier turns to a different provider or model.
    conversation: Option<(String, String)>,
    output: TextBox,
    request: Option<Request>,
    generation: u64,
    said: &'static str,
    /// Reply text arrived that is not drawn yet.
    unshown: bool,
    shown_at: Option<Instant>,
}

impl Default for Assistant {
    fn default() -> Self {
        Self {
            launcher: Default::default(),
            chat: false,
            settings: false,
            loaded: false,
            fields: [
                Field::with_room(2048),
                Field::with_room(128),
                Field::with_room(4096),
                Field::with_room(MAX_INPUT),
            ],
            selected: None,
            messages: Vec::new(),
            conversation: None,
            output: TextBox::default(),
            request: None,
            generation: 0,
            said: "",
            unshown: false,
            shown_at: None,
        }
    }
}

/// The row of view buttons; what follows is drawn below it.
const HEADER: f32 = 36.0;
/// Streamed text is put on screen at most this often.
const SHOW_MS: u64 = 50;

/// The launcher is drawn below the row of view buttons: a press of the island,
/// given to it, is this much higher up in its own picture.
fn below_header(y: f32) -> f32 {
    y - HEADER
}

fn button(
    p: &mut Painter,
    hits: &mut Vec<HitRegion>,
    r: RectF,
    label: &str,
    on: bool,
    action: ChatAction,
) {
    let color = p.theme.text;
    p.round_rect(
        r,
        8.0,
        crate::config::Rgba(color.0, color.1, color.2, if on { 0x30 } else { 0x18 }),
    );
    p.text(
        label,
        r,
        &TextStyle {
            size: 12.0,
            color,
            align: Align::Center,
            ..TextStyle::default()
        },
    );
    hits.push(HitRegion {
        rect: r,
        action: Action::AiChat(action),
        drag: false,
    });
}

impl Assistant {
    fn connection(&self) -> Connection {
        Connection {
            endpoint: self.fields[0].text.trim().to_string(),
            model: self.fields[1].text.trim().to_string(),
            key: self.fields[2].text.clone(),
        }
    }

    fn release(&mut self) {
        for field in &mut self.fields {
            field.release();
        }
        self.selected = None;
    }

    fn stop(&mut self) {
        if let Some(request) = self.request.take() {
            request.cancel();
        }
        self.generation = self.generation.wrapping_add(1);
    }

    fn refresh(&mut self) {
        // What the assistant was told about itself is not part of the talk.
        let text = self
            .messages
            .iter()
            .filter(|m| m.role != "system")
            .map(|m| {
                format!(
                    "{}\n{}",
                    if m.role == "user" {
                        tr("You")
                    } else {
                        tr("Assistant")
                    },
                    m.content
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        self.output.set(&text);
    }

    fn prepare_conversation(&mut self, connection: &Connection) {
        let destination = (connection.endpoint.clone(), connection.model.clone());
        if self.conversation.as_ref() != Some(&destination) {
            self.messages.clear();
            self.conversation = Some(destination);
        }
    }

    fn send(&mut self, ctx: &mut Ctx) {
        if self.request.is_some() || self.fields[3].text.trim().is_empty() {
            return;
        }
        let connection = self.connection();
        if !connection.valid() {
            self.said = k!("Check the endpoint and model.");
            self.settings = true;
            return;
        }
        self.prepare_conversation(&connection);
        if !self.messages.first().is_some_and(|m| m.role == "system") {
            self.messages.insert(
                0,
                Message {
                    role: "system",
                    content: TOLD.into(),
                },
            );
        }
        // A stopped or failed reply leaves its question behind, asked again.
        if self.messages.last().is_some_and(|m| m.role == "user") {
            self.messages.pop();
        }
        self.messages.push(Message {
            role: "user",
            content: self.fields[3].text.trim().to_string(),
        });
        trim_context(&mut self.messages);
        let context = self.messages.clone();
        self.messages.push(Message {
            role: "assistant",
            content: String::new(),
        });
        self.fields[3].text.clear();
        self.release();
        self.generation = self.generation.wrapping_add(1);
        self.said = k!("Waiting for a reply…");
        self.request = Some(request::start(
            self.generation,
            connection,
            context,
            ctx.tx.clone(),
        ));
        self.refresh();
    }

    fn chat_action(&mut self, action: &ChatAction, ctx: &mut Ctx) {
        match action {
            ChatAction::Launcher => {
                self.release();
                self.chat = false;
            }
            ChatAction::Chat => {
                self.chat = true;
            }
            ChatAction::Settings => {
                self.release();
                self.settings = !self.settings;
            }
            ChatAction::Field(i) if *i < self.fields.len() => {
                self.release();
                self.selected = Some(*i);
                self.fields[*i].focus(ctx.hwnd);
            }
            ChatAction::Save => {
                self.said = if !self.connection().valid() {
                    k!("Check the endpoint and model.")
                } else if self.connection().save().is_err() {
                    k!("The connection could not be saved.")
                } else {
                    self.settings = false;
                    k!("Connection saved.")
                };
                self.release();
            }
            ChatAction::Send => self.send(ctx),
            ChatAction::Stop => {
                self.stop();
                // What came is kept to read and copy; an empty reply is not.
                if self
                    .messages
                    .last()
                    .is_some_and(|m| m.role == "assistant" && m.content.is_empty())
                {
                    self.messages.pop();
                }
                self.said = k!("Stopped.");
                self.unshown = true;
            }
            ChatAction::Clear => {
                self.stop();
                self.messages.clear();
                self.output.set("");
                self.said = "";
                self.unshown = false;
                self.shown_at = None;
            }
            ChatAction::Copy => {
                if let Some(m) = self
                    .messages
                    .iter()
                    .rev()
                    .find(|m| m.role == "assistant" && !m.content.is_empty())
                {
                    self.said = if crate::clipboard::watch::write(
                        ctx.hwnd,
                        crate::clipboard::watch::Payload::Text(&m.content),
                    )
                    .is_ok()
                    {
                        k!("Copied.")
                    } else {
                        k!("The reply could not be copied.")
                    };
                }
            }
            _ => {}
        }
    }

    /// A reply that didn't end whole is not sent back as a turn later; what
    /// was typed stays, so it is still on screen and is asked again.
    fn discard_incomplete(&mut self) {
        if self.messages.last().is_some_and(|m| m.role == "assistant") {
            self.messages.pop();
        }
    }

    fn reply_ended(&mut self, end: request::End) {
        self.request.take();
        self.said = match end {
            request::End::Whole => "",
            request::End::Nothing => k!("No text came back. Ask again."),
            request::End::Tool => {
                k!("It wanted to use a tool. This chat has none: ask for the answer as text.")
            }
            request::End::Length => {
                k!("The reply stopped at its length limit. Ask for a shorter one.")
            }
            request::End::Cut => k!("The reply could not be completed."),
        };
        if matches!(end, request::End::Nothing | request::End::Cut) {
            self.discard_incomplete();
        } else {
            trim_context(&mut self.messages);
        }
        self.unshown = true;
        self.shown_at = None;
    }

    fn draw_field(
        &self,
        p: &mut Painter,
        hits: &mut Vec<HitRegion>,
        r: RectF,
        i: usize,
        label: &str,
    ) {
        let color = p.theme.text;
        let label_r = RectF { w: 90.0, ..r };
        p.text(
            label,
            label_r,
            &TextStyle {
                size: 12.0,
                color: p.theme.subtext,
                ..TextStyle::default()
            },
        );
        let field = RectF {
            x: r.x + 96.0,
            w: r.w - 96.0,
            ..r
        };
        p.round_rect(
            field,
            7.0,
            crate::config::Rgba(color.0, color.1, color.2, 0x18),
        );
        let inner = field.inset(7.0);
        if i == 2 {
            let masked = "•".repeat(self.fields[i].text.chars().count().min(32));
            p.text(
                &masked,
                inner,
                &TextStyle {
                    size: 12.0,
                    color,
                    ..TextStyle::default()
                },
            );
        } else {
            self.fields[i].draw(p, inner, "", 12.0);
        }
        hits.push(HitRegion {
            rect: field,
            action: Action::AiChat(ChatAction::Field(i)),
            drag: false,
        });
    }
}

impl Panel for Assistant {
    fn id(&self) -> PanelId {
        PanelId::Ai
    }
    fn on_open(&mut self, ctx: &mut Ctx) {
        if !self.loaded {
            let connection = Connection::load();
            self.fields[0].text = connection.endpoint;
            self.fields[1].text = connection.model;
            self.fields[2].text = connection.key;
            self.loaded = true;
        }
        self.launcher.on_open(ctx);
    }
    fn on_close(&mut self, ctx: &mut Ctx) {
        // A reply goes on while the island is closed or another tab is open:
        // it is kept, and is there when this one is opened again.
        self.release();
        self.launcher.on_close(ctx);
    }
    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let tab = RectF {
            h: 28.0,
            w: 100.0,
            ..area
        };
        button(
            p,
            hits,
            tab,
            tr("Launchers"),
            !self.chat,
            ChatAction::Launcher,
        );
        button(
            p,
            hits,
            RectF {
                x: tab.x + 108.0,
                ..tab
            },
            tr("Chat"),
            self.chat,
            ChatAction::Chat,
        );
        let body = RectF {
            y: area.y + HEADER,
            h: area.h - HEADER,
            ..area
        };
        if !self.chat {
            self.launcher.draw(p, body, hits);
            return;
        }
        if self.unshown {
            self.refresh();
            self.unshown = false;
            self.shown_at = Some(Instant::now());
        }
        button(
            p,
            hits,
            RectF {
                x: area.x + area.w - 106.0,
                w: 106.0,
                ..tab
            },
            tr("Connection"),
            self.settings,
            ChatAction::Settings,
        );
        if self.settings {
            for (i, label) in [tr("Endpoint"), tr("Model"), tr("API key")]
                .iter()
                .enumerate()
            {
                self.draw_field(
                    p,
                    hits,
                    RectF {
                        y: body.y + i as f32 * 32.0,
                        h: 28.0,
                        ..body
                    },
                    i,
                    label,
                );
            }
            button(
                p,
                hits,
                RectF {
                    y: body.y + 100.0,
                    w: 90.0,
                    h: 28.0,
                    ..body
                },
                tr("Save"),
                true,
                ChatAction::Save,
            );
        } else {
            let controls = RectF {
                y: body.y + body.h - 62.0,
                h: 28.0,
                ..body
            };
            let output = RectF {
                h: (controls.y - body.y - 6.0).max(0.0),
                ..body
            };
            self.output.draw(
                p,
                output,
                tr("Only messages you send go to your chosen provider. Chat stays in memory."),
                12.0,
            );
            let input = RectF {
                w: controls.w - 86.0,
                ..controls
            };
            let color = p.theme.text;
            p.round_rect(
                input,
                8.0,
                crate::config::Rgba(color.0, color.1, color.2, 0x18),
            );
            self.fields[3].draw(p, input.inset(4.0), tr("Write a message…"), 12.0);
            hits.push(HitRegion {
                rect: input,
                action: Action::AiChat(ChatAction::Field(3)),
                drag: false,
            });
            button(
                p,
                hits,
                RectF {
                    x: controls.x + controls.w - 80.0,
                    w: 80.0,
                    ..controls
                },
                if self.request.is_some() {
                    tr("Stop")
                } else {
                    tr("Send")
                },
                true,
                if self.request.is_some() {
                    ChatAction::Stop
                } else {
                    ChatAction::Send
                },
            );
            let foot = RectF {
                y: controls.y + 34.0,
                h: 24.0,
                w: 64.0,
                ..body
            };
            button(p, hits, foot, tr("Copy"), true, ChatAction::Copy);
            button(
                p,
                hits,
                RectF {
                    x: foot.x + 70.0,
                    ..foot
                },
                tr("Clear"),
                true,
                ChatAction::Clear,
            );
        }
        let status = RectF {
            x: body.x + 142.0,
            y: body.y + body.h - 28.0,
            w: body.w - 142.0,
            h: 24.0,
        };
        p.text(
            tr(self.said),
            status,
            &TextStyle {
                size: 11.0,
                color: p.theme.subtext,
                ..TextStyle::default()
            },
        );
    }
    fn on_action(&mut self, action: &Action, ctx: &mut Ctx) -> bool {
        if let Action::AiChat(a) = action {
            self.chat_action(a, ctx);
            return true;
        }
        if !self.chat {
            return self.launcher.on_action(action, ctx);
        }
        false
    }
    fn on_event(&mut self, event: &AppEvent, ctx: &mut Ctx) -> bool {
        match event {
            AppEvent::AiChat(News::Chunk(id, chunk))
                if *id == self.generation && self.request.is_some() =>
            {
                if let Some(message) = self.messages.last_mut().filter(|m| m.role == "assistant") {
                    if message.content.len() + chunk.len() <= MAX_REPLY {
                        message.content.push_str(chunk);
                    }
                }
                self.said = k!("Receiving a reply…");
                self.unshown = true;
                // Often enough to look live; a long reply is not laid out again
                // for every small piece of it.
                if self
                    .shown_at
                    .is_none_or(|at| at.elapsed().as_millis() as u64 >= SHOW_MS)
                {
                    self.refresh();
                    self.unshown = false;
                    self.shown_at = Some(Instant::now());
                }
                true
            }
            AppEvent::AiChat(News::Done(id, end))
                if *id == self.generation && self.request.is_some() =>
            {
                self.reply_ended(*end);
                true
            }
            _ => self.launcher.on_event(event, ctx),
        }
    }
    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        let Some(i) = self.selected.filter(|i| self.fields[*i].has_keyboard()) else {
            return false;
        };
        if c == '\u{1b}' {
            self.release();
        } else if c == '\r' && i == 3 {
            self.send(ctx);
        } else if c == '\u{16}' {
            if let Some(text) = crate::clipboard::watch::read_text(ctx.hwnd) {
                self.fields[i].paste(&text);
            }
        } else {
            self.fields[i].type_char(c);
        }
        true
    }
    fn on_key(&mut self, _key: VIRTUAL_KEY, _ctx: &mut Ctx) -> bool {
        false
    }
    fn holds_open(&self) -> bool {
        self.fields.iter().any(Field::has_keyboard) || (!self.chat && self.launcher.holds_open())
    }
    fn tick_ms(&self) -> Option<u32> {
        if self.unshown {
            Some(SHOW_MS as u32)
        } else if !self.chat {
            self.launcher.tick_ms()
        } else {
            None
        }
    }
    fn on_press(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if self.chat {
            // Only to select text in the reply.
            return !self.settings && self.output.press(x, y);
        }
        // The launcher is drawn below the row of view buttons.
        self.launcher.on_press(x, below_header(y), ctx)
    }
    fn on_press_move(&mut self, x: f32, y: f32) {
        if self.chat {
            self.output.drag(x, y);
        } else {
            self.launcher.on_press_move(x, below_header(y));
        }
    }
    fn on_press_end(&mut self, let_go: bool, ctx: &mut Ctx) -> bool {
        if self.chat {
            false
        } else {
            self.launcher.on_press_end(let_go, ctx)
        }
    }
    fn on_wheel(&mut self, delta: i32) -> bool {
        if self.chat && !self.settings {
            self.output.on_wheel(delta);
            return true;
        }
        false
    }
}
