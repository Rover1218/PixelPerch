//! Tests for the native chat view and its bounded conversation state.

use super::{Assistant, Message, TOLD, below_header};
use crate::ai::request::End;
use crate::layout::RectF;
use crate::panels::Panel;

fn talk() -> Vec<Message> {
    vec![
        Message {
            role: "user",
            content: "earlier question".into(),
        },
        Message {
            role: "assistant",
            content: "earlier answer".into(),
        },
        Message {
            role: "user",
            content: "new question".into(),
        },
        Message {
            role: "assistant",
            content: "partial".into(),
        },
    ]
}

#[test]
fn a_reply_that_was_cut_is_dropped_and_its_question_stays() {
    let mut panel = Assistant::default();
    panel.messages = talk();
    panel.reply_ended(End::Cut);
    assert_eq!(panel.messages.len(), 3);
    assert_eq!(panel.messages[1].content, "earlier answer");
    assert_eq!(panel.messages[2].role, "user");
    assert_eq!(panel.messages[2].content, "new question");
    assert_eq!(panel.said, "The reply could not be completed.");
}

#[test]
fn the_end_of_a_reply_is_told_in_words() {
    for (end, said, kept) in [
        (End::Whole, "", 1),
        (End::Nothing, "No text came back. Ask again.", 0),
        (
            End::Tool,
            "It wanted to use a tool. This chat has none: ask for the answer as text.",
            1,
        ),
        (
            End::Length,
            "The reply stopped at its length limit. Ask for a shorter one.",
            1,
        ),
        (End::Cut, "The reply could not be completed.", 0),
    ] {
        let mut panel = Assistant::default();
        panel.messages = vec![Message {
            role: "assistant",
            content: "so far".into(),
        }];
        panel.reply_ended(end);
        assert_eq!(panel.said, said, "{end:?}");
        assert_eq!(panel.messages.len(), kept, "{end:?}");
        assert!(panel.request.is_none() && panel.unshown);
    }
}

#[test]
fn what_the_assistant_is_told_about_itself_is_not_shown() {
    let mut panel = Assistant::default();
    panel.messages = vec![
        Message {
            role: "system",
            content: TOLD.into(),
        },
        Message {
            role: "user",
            content: "Make a file".into(),
        },
        Message {
            role: "assistant",
            content: "I can't, but here is its text".into(),
        },
    ];
    panel.refresh();
    assert_eq!(
        panel.output.text(),
        "You\nMake a file\n\nAssistant\nI can't, but here is its text"
    );
}

#[test]
fn changing_the_provider_or_model_does_not_forward_earlier_messages() {
    let mut panel = Assistant::default();
    let mut connection = super::Connection {
        endpoint: "https://first.example/v1/chat/completions".into(),
        model: "model-a".into(),
        key: String::new(),
    };
    panel.prepare_conversation(&connection);
    panel.messages.push(Message {
        role: "user",
        content: "private earlier message".into(),
    });
    panel.prepare_conversation(&connection);
    assert_eq!(panel.messages.len(), 1);
    connection.model = "model-b".into();
    panel.prepare_conversation(&connection);
    assert!(panel.messages.is_empty());
    panel.messages.push(Message {
        role: "user",
        content: "another message".into(),
    });
    connection.endpoint = "https://second.example/v1/chat/completions".into();
    panel.prepare_conversation(&connection);
    assert!(panel.messages.is_empty());
}

#[test]
fn a_press_on_a_launcher_tile_stays_on_that_tile() {
    let mut panel = Assistant::default();
    let area = RectF {
        x: 20.0,
        y: 40.0,
        w: 528.0,
        h: 202.0,
    };
    crate::ui::painter::shot::take("native-chat-launcher", 528, 202, |p| {
        let mut hits = Vec::new();
        panel.draw(p, area, &mut hits);
    });
    let tiles = panel.launcher.tiles_at();
    assert!(tiles.len() > 1);
    for (i, r) in tiles.iter().enumerate() {
        // Near the top and the bottom of a tile, as the pointer sees it: either
        // would be on another tile, or on none, if the row of view buttons
        // were forgotten.
        for y in [r.y + 6.0, r.y + r.h - 6.0] {
            let felt = (r.x + 8.0, below_header(y + super::HEADER));
            let on = tiles.iter().position(|t| t.contains(felt.0, felt.1));
            assert_eq!(on, Some(i));
        }
    }
}

#[test]
fn picture_native_chat_at_normal_and_narrow_widths() {
    for width in [528, 472] {
        for view in ["launcher", "chat", "settings"] {
            let mut panel = Assistant::default();
            panel.chat = view != "launcher";
            panel.settings = view == "settings";
            panel.fields[0].text = "https://api.example.com/v1/chat/completions".into();
            panel.fields[1].text = "a-long-model-name-for-checking-overflow".into();
            panel.fields[2].text = "example-key-not-a-real-secret".into();
            panel.fields[3].text = "A question that is typed but not sent yet".into();
            panel.messages = vec![
                Message {
                    role: "user",
                    content: "What is a compact, user-triggered assistant?".into(),
                },
                Message {
                    role: "assistant",
                    content: "A sample reply. ".repeat(40),
                },
            ];
            panel.refresh();
            crate::ui::painter::shot::take(
                &format!("native-chat-{width}-{view}"),
                width,
                202,
                |p| {
                    let mut hits = Vec::new();
                    panel.draw(
                        p,
                        RectF {
                            x: 0.0,
                            y: 0.0,
                            w: width as f32,
                            h: 202.0,
                        },
                        &mut hits,
                    );
                    assert!(!hits.is_empty());
                },
            );
        }
    }
}
