//! In-memory per-panel message queue.
//!
//! A message is sent only when the panel transitions to `Done`, or explicitly
//! with the steer confirmation. Nothing is persisted and the queue never talks
//! to the daemon; the mux owns the attached pane and its Enter bytes.

use std::collections::VecDeque;

pub const MAX_MESSAGES: usize = 5;
pub const MAX_MESSAGE_CHARS: usize = 500;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub id: u64,
    pub text: String,
}

#[derive(Clone, Debug, Default)]
pub struct Queue {
    entries: VecDeque<Message>,
    sent_in_idle: bool,
    next_id: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Drain {
    None,
    Send(String),
}

/// Shared message rules: trim, reject empty/control text and cap at 500.
pub fn validate(text: &str) -> Result<String, &'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Err("mensaje vacío");
    }
    if text.chars().any(char::is_control) {
        return Err("el mensaje no admite controles");
    }
    Ok(text.chars().take(MAX_MESSAGE_CHARS).collect())
}

impl Queue {
    pub fn enqueue(&mut self, text: &str) -> Result<(), &'static str> {
        let text = validate(text)?;
        if self.entries.len() >= MAX_MESSAGES {
            return Err("cola llena (5/5): enviá o borrá uno");
        }
        self.next_id = self.next_id.saturating_add(1);
        self.entries.push_back(Message {
            id: self.next_id,
            text,
        });
        // A message queued while the panel is already Done must be able to
        // leave on the next poll; the explicit steer path is separate.
        self.sent_in_idle = false;
        Ok(())
    }

    pub fn remove(&mut self, index: usize) -> bool {
        if index >= self.entries.len() {
            return false;
        }
        self.entries.remove(index);
        true
    }

    pub fn discard(&mut self) -> usize {
        let count = self.entries.len();
        self.entries.clear();
        self.sent_in_idle = false;
        count
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn entries(&self) -> &VecDeque<Message> {
        &self.entries
    }
}

/// One message per idle transition. Staying in `Done` does not repeat; leaving
/// `Done` clears the flag. A message enqueued while already `Done` has already
/// cleared the flag and leaves on the next poll.
pub fn decide(queue: &mut Queue, state: &str, prev: &str) -> Drain {
    if state != "Done" {
        queue.sent_in_idle = false;
        return Drain::None;
    }
    if queue.sent_in_idle {
        return Drain::None;
    }
    if prev == "Done" && queue.entries.is_empty() {
        return Drain::None;
    }
    let Some(message) = queue.entries.pop_front() else {
        return Drain::None;
    };
    queue.sent_in_idle = true;
    Drain::Send(message.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_message_per_done_transition_fifo() {
        let mut queue = Queue::default();
        queue.enqueue("uno").unwrap();
        queue.enqueue("dos").unwrap();
        assert_eq!(decide(&mut queue, "Working", "Done"), Drain::None);
        assert_eq!(
            decide(&mut queue, "Done", "Working"),
            Drain::Send("uno".to_owned())
        );
        assert_eq!(decide(&mut queue, "Done", "Done"), Drain::None);
        assert_eq!(decide(&mut queue, "Working", "Done"), Drain::None);
        assert_eq!(
            decide(&mut queue, "Done", "Working"),
            Drain::Send("dos".to_owned())
        );
        assert!(queue.is_empty());
    }

    #[test]
    fn working_does_not_send_and_done_does_once() {
        let mut queue = Queue::default();
        queue.enqueue("uno").unwrap();
        assert_eq!(decide(&mut queue, "Working", "Working"), Drain::None);
        assert_eq!(queue.len(), 1);
        assert_eq!(
            decide(&mut queue, "Done", "Working"),
            Drain::Send("uno".to_owned())
        );
        assert_eq!(decide(&mut queue, "Done", "Done"), Drain::None);
    }

    #[test]
    fn leaving_done_resets_for_the_next_message() {
        let mut queue = Queue::default();
        queue.enqueue("uno").unwrap();
        queue.enqueue("dos").unwrap();
        assert_eq!(
            decide(&mut queue, "Done", "Working"),
            Drain::Send("uno".to_owned())
        );
        assert_eq!(decide(&mut queue, "Working", "Done"), Drain::None);
        assert_eq!(
            decide(&mut queue, "Done", "Working"),
            Drain::Send("dos".to_owned())
        );
    }

    #[test]
    fn discard_returns_how_many_were_lost() {
        let mut queue = Queue::default();
        queue.enqueue("uno").unwrap();
        queue.enqueue("dos").unwrap();
        assert_eq!(queue.discard(), 2);
        assert!(queue.is_empty());
        assert_eq!(queue.discard(), 0);
    }

    #[test]
    fn limits_reject_the_sixth_and_cut_at_five_hundred() {
        let mut queue = Queue::default();
        for index in 0..MAX_MESSAGES {
            queue.enqueue(&format!("m{index}")).unwrap();
        }
        assert_eq!(
            queue.enqueue("sexto").unwrap_err(),
            "cola llena (5/5): enviá o borrá uno"
        );
        assert_eq!(queue.len(), MAX_MESSAGES);
        assert_eq!(queue.entries()[0].text, "m0");

        let mut one = Queue::default();
        one.enqueue(&"x".repeat(MAX_MESSAGE_CHARS + 1)).unwrap();
        assert_eq!(one.entries()[0].text.chars().count(), MAX_MESSAGE_CHARS);
        assert!(one.enqueue("").is_err());
        assert!(one.enqueue("\u{1b}").is_err());
        assert!(one.enqueue("a\nb").is_err());
    }

    #[test]
    fn remove_keeps_order_and_empty_does_not_send() {
        let mut queue = Queue::default();
        queue.enqueue("uno").unwrap();
        queue.enqueue("dos").unwrap();
        queue.enqueue("tres").unwrap();
        assert!(queue.remove(1));
        assert_eq!(queue.entries()[0].text, "uno");
        assert_eq!(queue.entries()[1].text, "tres");
        assert!(!queue.remove(9));
        queue.remove(0);
        queue.remove(0);
        assert!(queue.is_empty());
        assert_eq!(decide(&mut queue, "Done", "Working"), Drain::None);
    }
}
