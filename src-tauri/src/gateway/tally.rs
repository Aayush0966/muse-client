// How much text each chat moves, so the user can see what Work mode costs.
// The gateway reports no token counts, so everything here is characters, and
// the page shows tokens as an estimate (chars / 4), always labelled "est.".
use serde::{Deserialize, Serialize};

use super::chat::Message;

/// One message from the user and everything it set off until the next one.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Turn {
    /// Everything the app sent: the user's text, mentions, intro, footer
    /// and tool results.
    pub input_chars: u64,
    /// Muse's finished replies.
    pub output_chars: u64,
    /// The part of the input that was tool results.
    pub tool_result_chars: u64,
    pub tool_rounds: u64,
    /// The part of the input that was the app's intro and footer.
    pub overhead_chars: u64,
}

impl Turn {
    fn add(&mut self, other: &Turn) {
        self.input_chars += other.input_chars;
        self.output_chars += other.output_chars;
        self.tool_result_chars += other.tool_result_chars;
        self.tool_rounds += other.tool_rounds;
        self.overhead_chars += other.overhead_chars;
    }
}

/// A chat's totals since the user last reset them.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Tally {
    pub total: Turn,
    pub last: Turn,
    /// Messages the user sent.
    pub messages: u64,
    /// When counting started (or was reset), in ms.
    pub since_ms: i64,
    /// The newest reply of Muse already counted. Kept across resets, so old
    /// replies are never counted again.
    pub seen: Option<i64>,
}

impl Tally {
    fn both(&mut self, turn: Turn) {
        self.total.add(&turn);
        self.last.add(&turn);
    }

    /// The user sent a message: a new turn starts.
    pub fn sent(&mut self, chars: usize, overhead: usize, now_ms: i64) {
        if self.since_ms == 0 {
            self.since_ms = now_ms;
        }
        self.messages += 1;
        self.last = Turn::default();
        self.both(Turn { input_chars: chars as u64, overhead_chars: overhead as u64, ..Turn::default() });
    }

    /// The app answered a round of tool requests.
    pub fn tool_round(&mut self, chars: usize) {
        self.both(Turn { input_chars: chars as u64, tool_result_chars: chars as u64, tool_rounds: 1, ..Turn::default() });
    }

    /// Count Muse's finished replies once. The first look at a chat only
    /// sets the mark: replies from before the app was counting are not news.
    pub fn replies(&mut self, messages: &[Message]) {
        let done = messages.iter().filter(|m| m.role == "assistant" && m.done);
        let newest = done.clone().map(|m| m.seq).max();
        let Some(seen) = self.seen else {
            self.seen = newest;
            return;
        };
        let chars: usize = done.filter(|m| m.seq > seen).map(|m| m.text.chars().count()).sum();
        self.both(Turn { output_chars: chars as u64, ..Turn::default() });
        self.seen = newest.max(Some(seen));
    }

    /// Back to zero, keeping the mark.
    pub fn reset(&mut self, now_ms: i64) {
        *self = Tally { since_ms: now_ms, seen: self.seen, ..Tally::default() };
    }
}

/// What the chat page shows.
#[derive(Serialize, Clone, PartialEq, Default, Debug)]
pub struct Shown {
    pub total: Turn,
    pub last: Turn,
    pub messages: u64,
    pub since_ms: i64,
    /// Characters of the history loaded on the page: a stand-in for the
    /// context Muse re-reads with the next message (it may have compacted).
    pub context_chars: u64,
    pub loaded: usize,
    /// Intro and footer the next message will carry.
    pub next_overhead_chars: u64,
    /// No real token counts exist: the page must say "est.".
    pub estimated: bool,
}

pub fn shown(tally: &Tally, messages: &[Message], next_overhead: usize) -> Shown {
    let context: usize =
        messages.iter().map(|m| m.text.chars().count() + m.tool_result.as_deref().map_or(0, |t| t.chars().count())).sum();
    Shown {
        total: tally.total.clone(),
        last: tally.last.clone(),
        messages: tally.messages,
        since_ms: tally.since_ms,
        context_chars: context as u64,
        loaded: messages.len(),
        next_overhead_chars: next_overhead as u64,
        estimated: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(seq: i64, text: &str, done: bool) -> Message {
        Message { seq, role: "assistant", done, text: text.into(), ..Message::default() }
    }

    #[test]
    fn counts_each_reply_once_and_never_old_ones() {
        let mut t = Tally::default();
        // First look: old history is not counted.
        t.replies(&[reply(1, "old reply", true)]);
        assert_eq!((t.total.output_chars, t.seen), (0, Some(1)));
        t.sent(10, 4, 1000);
        // A draft is not counted until it is done.
        t.replies(&[reply(1, "old reply", true), reply(2, "abc", false)]);
        assert_eq!(t.total.output_chars, 0);
        t.replies(&[reply(1, "old reply", true), reply(2, "abcd", true)]);
        t.replies(&[reply(1, "old reply", true), reply(2, "abcd", true)]);
        assert_eq!((t.total.output_chars, t.last.output_chars), (4, 4));
        t.tool_round(100);
        assert_eq!((t.total.input_chars, t.total.tool_result_chars, t.total.tool_rounds, t.total.overhead_chars), (110, 100, 1, 4));
        // A new message starts a new turn; totals keep going.
        t.sent(5, 0, 2000);
        assert_eq!((t.last.input_chars, t.last.output_chars, t.total.input_chars, t.messages), (5, 0, 115, 2));
        // Reset keeps the mark, so the same reply is not counted again.
        t.reset(3000);
        t.replies(&[reply(2, "abcd", true)]);
        assert_eq!((t.total, t.messages, t.seen, t.since_ms), (Turn::default(), 0, Some(2), 3000));
    }

    #[test]
    fn shown_is_always_an_estimate_of_the_loaded_history() {
        let mut m = reply(1, "hello", true);
        m.tool_result = Some("xyz".into());
        let s = shown(&Tally::default(), &[m], 7);
        assert!(s.estimated);
        assert_eq!((s.context_chars, s.loaded, s.next_overhead_chars), (8, 1, 7));
    }
}
