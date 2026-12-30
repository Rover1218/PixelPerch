//! Clipboard Paste Deck (FIFO/LIFO multi-item queue) and Paste Together
//! adapted from Switchblade (`src/clipboard/paste_deck.blood`, `paste_together.blood`).

use std::collections::VecDeque;

const MAX_DECK_ITEMS: usize = 50;

/// Order in which queued items are popped when pasting one by one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeckOrder {
    /// First queued, first pasted (Switchblade default).
    #[default]
    Fifo,
    /// Last queued, first pasted.
    Lifo,
}

/// Queue of clipboard text items for sequential pasting or combined "Paste Together".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PasteDeck {
    items: VecDeque<String>,
    pub order: DeckOrder,
}

impl PasteDeck {
    pub fn new(order: DeckOrder) -> Self {
        Self { items: VecDeque::new(), order }
    }

    pub fn push(&mut self, text: impl Into<String>) {
        let text = text.into();
        if text.is_empty() {
            return;
        }
        if self.items.len() >= MAX_DECK_ITEMS {
            self.items.pop_front();
        }
        self.items.push_back(text);
    }

    pub fn pop_next(&mut self) -> Option<String> {
        match self.order {
            DeckOrder::Fifo => self.items.pop_front(),
            DeckOrder::Lifo => self.items.pop_back(),
        }
    }

    pub fn peek_next(&self) -> Option<&str> {
        match self.order {
            DeckOrder::Fifo => self.items.front().map(String::as_str),
            DeckOrder::Lifo => self.items.back().map(String::as_str),
        }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// Joins all queued items with `separator` (e.g. `"\n"` or `", "`) without clearing.
    pub fn join_together(&self, separator: &str) -> String {
        let iter: Box<dyn Iterator<Item = &String>> = match self.order {
            DeckOrder::Fifo => Box::new(self.items.iter()),
            DeckOrder::Lifo => Box::new(self.items.iter().rev()),
        };
        let parts: Vec<&str> = iter.map(String::as_str).collect();
        parts.join(separator)
    }

    /// Joins all queued items and clears the deck.
    pub fn take_together(&mut self, separator: &str) -> String {
        let joined = self.join_together(separator);
        self.clear();
        joined
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fifo_and_lifo_paste_order_work() {
        let mut deck = PasteDeck::new(DeckOrder::Fifo);
        deck.push("first");
        deck.push("second");
        deck.push("third");
        assert_eq!(deck.pop_next().as_deref(), Some("first"));
        assert_eq!(deck.join_together(", "), "second, third");
        assert_eq!(deck.take_together("\n"), "second\nthird");
        assert!(deck.is_empty());

        let mut stack = PasteDeck::new(DeckOrder::Lifo);
        stack.push("a");
        stack.push("b");
        assert_eq!(stack.pop_next().as_deref(), Some("b"));
    }
}
