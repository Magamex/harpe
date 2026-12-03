//! In-memory per-panel message queue.
//!
//! A message is sent only when the panel transitions to `Done`, or explicitly
//! with the steer confirmation. Nothing is persisted and the queue never talks
//! to the daemon; the mux owns the attached pane and its Enter bytes.

use std::collections::VecDeque;

pub const MAX_MESSAGES: usize = 5;
pub const MAX_MESSAGE_CHARS: usize = 2_000;
pub const MAX_MESSAGE_LINES: usize = 40;

/// Bracketed-paste markers understood by agents that requested mode 2004.
const PASTE_START: &[u8] = b"\x1b[200~";
const PASTE_END: &[u8] = b"\x1b[201~";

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
    /// A multiline message met a panel that no longer accepts bracketed paste.
    Unsupported,
}

/// Shared message rules: accept `\n`, reject every other control and trim the
/// outer whitespace (trailing newlines included) while keeping inner blank
/// lines. The exact limits are rejected, never silently truncated.
pub fn validate(text: &str) -> Result<String, &'static str> {
    if text.chars().any(|ch| ch.is_control() && ch != '\n') {
        return Err("el mensaje no admite controles");
    }
    let text = text.trim();
    if text.is_empty() {
        return Err("mensaje vacío");
    }
    if text.chars().count() > MAX_MESSAGE_CHARS {
        return Err("el mensaje supera 2.000 caracteres");
    }
    if text.split('\n').count() > MAX_MESSAGE_LINES {
        return Err("el mensaje supera 40 líneas");
    }
    Ok(text.to_owned())
}

/// Clean pasted text: `\r\n` becomes `\n`, other controls are dropped and the
/// result is capped at the message limits. The flag says the cap was reached.
pub fn normalize_paste(text: &str) -> (String, bool) {
    let normalized = text.replace("\r\n", "\n");
    let mut out = String::new();
    let mut chars = 0usize;
    let mut lines = 1usize;
    let mut truncated = false;
    for ch in normalized.chars() {
        if ch.is_control() && ch != '\n' {
            continue;
        }
        if ch == '\n' {
            if chars >= MAX_MESSAGE_CHARS || lines >= MAX_MESSAGE_LINES {
                truncated = true;
                break;
            }
            lines += 1;
        } else if chars >= MAX_MESSAGE_CHARS {
            truncated = true;
            break;
        }
        out.push(ch);
        chars += 1;
    }
    (out, truncated)
}

/// Exact bytes for a queued/broadcast message: the Enter key stays outside the
/// bracketed-paste block. Text is forwarded literally, so a `[201~` inside it
/// cannot inject an extra escape.
pub fn paste_bytes(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len() + PASTE_START.len() + PASTE_END.len() + 1);
    bytes.extend_from_slice(PASTE_START);
    bytes.extend_from_slice(text.as_bytes());
    bytes.extend_from_slice(PASTE_END);
    bytes.push(b'\r');
    bytes
}

/// First line for list rows, with the remaining count when multiline.
pub fn preview(text: &str) -> String {
    let first = text.split('\n').next().unwrap_or("");
    let extra = text.split('\n').count().saturating_sub(1);
    if extra == 0 {
        first.to_owned()
    } else {
        format!("{first} (+{extra} líneas)")
    }
}

impl Queue {
    pub fn enqueue(&mut self, text: &str) -> Result<(), &'static str> {
        self.enqueue_with(text, true)
    }

    /// Same rules as `enqueue`, plus the preflight that a multiline message
    /// needs a panel that accepts bracketed paste.
    pub fn enqueue_with(&mut self, text: &str, supports_paste: bool) -> Result<(), &'static str> {
        let text = validate(text)?;
        if !supports_paste && text.contains('\n') {
            return Err("el panel no acepta pegado");
        }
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

    /// Replace the text of one queued message without changing its id or
    /// position. Validation and paste support match `enqueue_with`; on any
    /// error the original message is untouched.
    pub fn replace(
        &mut self,
        id: u64,
        text: &str,
        supports_paste: bool,
    ) -> Result<(), &'static str> {
        let index = self
            .entries
            .iter()
            .position(|message| message.id == id)
            .ok_or("el mensaje ya no está")?;
        let text = validate(text)?;
        if !supports_paste && text.contains('\n') {
            return Err("el panel no acepta pegado");
        }
        self.entries[index].text = text;
        Ok(())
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

    /// Whether the next poll would pop a message for this state, without
    /// removing it. Used to gate delegated text before `decide` takes it.
    pub fn ready(&self, state: &str) -> bool {
        state == "Done" && !self.sent_in_idle && !self.entries.is_empty()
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
/// cleared the flag and leaves on the next poll. A multiline message on a panel
/// without bracketed paste is discarded instead of typing raw newlines.
pub fn decide(queue: &mut Queue, state: &str, prev: &str, supports_paste: bool) -> Drain {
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
    if message.text.contains('\n') && !supports_paste {
        return Drain::Unsupported;
    }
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
        assert_eq!(decide(&mut queue, "Working", "Done", true), Drain::None);
        assert_eq!(
            decide(&mut queue, "Done", "Working", true),
            Drain::Send("uno".to_owned())
        );
        assert_eq!(decide(&mut queue, "Done", "Done", true), Drain::None);
        assert_eq!(decide(&mut queue, "Working", "Done", true), Drain::None);
        assert_eq!(
            decide(&mut queue, "Done", "Working", true),
            Drain::Send("dos".to_owned())
        );
        assert!(queue.is_empty());
    }

    #[test]
    fn working_does_not_send_and_done_does_once() {
        let mut queue = Queue::default();
        queue.enqueue("uno").unwrap();
        assert_eq!(decide(&mut queue, "Working", "Working", true), Drain::None);
        assert_eq!(queue.len(), 1);
        assert_eq!(
            decide(&mut queue, "Done", "Working", true),
            Drain::Send("uno".to_owned())
        );
        assert_eq!(decide(&mut queue, "Done", "Done", true), Drain::None);
    }

    #[test]
    fn leaving_done_resets_for_the_next_message() {
        let mut queue = Queue::default();
        queue.enqueue("uno").unwrap();
        queue.enqueue("dos").unwrap();
        assert_eq!(
            decide(&mut queue, "Done", "Working", true),
            Drain::Send("uno".to_owned())
        );
        assert_eq!(decide(&mut queue, "Working", "Done", true), Drain::None);
        assert_eq!(
            decide(&mut queue, "Done", "Working", true),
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
    fn limits_reject_the_sixth_and_exact_chars_are_accepted() {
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
        one.enqueue(&"x".repeat(MAX_MESSAGE_CHARS)).unwrap();
        assert_eq!(one.entries()[0].text.chars().count(), MAX_MESSAGE_CHARS);
        assert_eq!(
            one.enqueue(&"x".repeat(MAX_MESSAGE_CHARS + 1)).unwrap_err(),
            "el mensaje supera 2.000 caracteres"
        );
    }

    #[test]
    fn exact_char_and_line_limits_are_enforced() {
        let forty_lines = (1..=MAX_MESSAGE_LINES)
            .map(|line| format!("l{line}"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(validate(&forty_lines).is_ok());
        let forty_one = format!("{forty_lines}\nl41");
        assert_eq!(
            validate(&forty_one).unwrap_err(),
            "el mensaje supera 40 líneas"
        );

        let exact = "x".repeat(MAX_MESSAGE_CHARS);
        assert_eq!(validate(&exact).unwrap().chars().count(), MAX_MESSAGE_CHARS);
        assert_eq!(
            validate(&"x".repeat(MAX_MESSAGE_CHARS + 1)).unwrap_err(),
            "el mensaje supera 2.000 caracteres"
        );
    }

    #[test]
    fn controls_and_whitespace_only_are_rejected() {
        for text in ["a\rb", "a\tb", "\u{1b}[31m", "   ", "\n\n", "\r\n"] {
            assert!(validate(text).is_err(), "{text:?} should be rejected");
        }
        assert!(validate("uno\ndos").is_ok());
    }

    #[test]
    fn pasted_text_is_capped_and_reports_the_cut() {
        let (text, truncated) = normalize_paste(&"x".repeat(MAX_MESSAGE_CHARS + 500));
        assert_eq!(text.chars().count(), MAX_MESSAGE_CHARS);
        assert!(truncated);

        let forty_one = (1..=MAX_MESSAGE_LINES + 1)
            .map(|line| format!("l{line}"))
            .collect::<Vec<_>>()
            .join("\n");
        let (text, truncated) = normalize_paste(&forty_one);
        assert_eq!(text.split('\n').count(), MAX_MESSAGE_LINES);
        assert!(truncated);

        assert_eq!(
            normalize_paste(&"x".repeat(MAX_MESSAGE_CHARS)),
            ("x".repeat(MAX_MESSAGE_CHARS), false)
        );
        assert_eq!(normalize_paste("a\r\nb\tc"), ("a\nbc".to_owned(), false));
    }

    #[test]
    fn trailing_newlines_are_trimmed_and_inner_blanks_kept() {
        assert_eq!(validate("\nuno\ndos\n\n").unwrap(), "uno\ndos");
        assert_eq!(validate("uno\n\ndos").unwrap(), "uno\n\ndos");
        assert_eq!(validate("  uno  ").unwrap(), "uno");
    }

    #[test]
    fn paste_bytes_are_exact_and_a_literal_marker_adds_no_escape() {
        assert_eq!(paste_bytes("uno"), b"\x1b[200~uno\x1b[201~\r");
        let literal = paste_bytes("a[201~b");
        assert_eq!(literal, b"\x1b[200~a[201~b\x1b[201~\r");
        assert_eq!(literal.iter().filter(|byte| **byte == 0x1b).count(), 2);
    }

    #[test]
    fn multiline_without_paste_is_unsupported_and_one_line_falls_back() {
        let mut queue = Queue::default();
        assert_eq!(
            queue.enqueue_with("uno\ndos", false).unwrap_err(),
            "el panel no acepta pegado"
        );
        assert!(queue.is_empty());

        queue.enqueue("uno\ndos").unwrap();
        assert_eq!(
            decide(&mut queue, "Done", "Working", false),
            Drain::Unsupported
        );
        assert!(queue.is_empty());

        queue.enqueue("uno").unwrap();
        assert_eq!(
            decide(&mut queue, "Done", "Working", false),
            Drain::Send("uno".to_owned())
        );
    }

    #[test]
    fn sent_in_idle_blocks_a_second_send_until_the_panel_leaves_done() {
        let mut queue = Queue::default();
        queue.enqueue("uno").unwrap();
        queue.enqueue("dos").unwrap();
        assert_eq!(
            decide(&mut queue, "Done", "Working", false),
            Drain::Send("uno".to_owned())
        );
        assert_eq!(decide(&mut queue, "Done", "Done", false), Drain::None);
        assert_eq!(queue.len(), 1);
        assert_eq!(decide(&mut queue, "Working", "Done", false), Drain::None);
        assert_eq!(
            decide(&mut queue, "Done", "Working", false),
            Drain::Send("dos".to_owned())
        );
    }

    #[test]
    fn ready_reports_a_pop_without_removing_the_message() {
        let mut queue = Queue::default();
        queue.enqueue("uno").unwrap();
        assert!(!queue.ready("Working"));
        assert!(queue.ready("Done"));
        assert_eq!(queue.len(), 1);
        assert_eq!(
            decide(&mut queue, "Done", "Working", false),
            Drain::Send("uno".to_owned())
        );
        assert!(!queue.ready("Done"));
    }

    #[test]
    fn replace_keeps_id_and_order_and_accepts_valid_text() {
        let mut queue = Queue::default();
        queue.enqueue("uno").unwrap();
        queue.enqueue("dos").unwrap();
        let first = queue.entries()[0].id;
        let second = queue.entries()[1].id;
        queue.replace(first, "uno editado", false).unwrap();
        queue.replace(second, "dos editado", true).unwrap();
        assert_eq!(queue.entries()[0].id, first);
        assert_eq!(queue.entries()[1].id, second);
        assert_eq!(queue.entries()[0].text, "uno editado");
        assert_eq!(queue.entries()[1].text, "dos editado");
        assert_eq!(
            decide(&mut queue, "Done", "Working", false),
            Drain::Send("uno editado".to_owned())
        );
    }

    #[test]
    fn replace_rejects_invalid_text_and_paste_without_changing_the_original() {
        let mut queue = Queue::default();
        queue.enqueue("original").unwrap();
        let id = queue.entries()[0].id;
        for text in ["", "   ", "\u{1b}", "a\rb", "a\tb"] {
            assert!(queue.replace(id, text, true).is_err(), "{text:?}");
            assert_eq!(queue.entries()[0].text, "original");
        }
        assert_eq!(
            queue
                .replace(id, &"x".repeat(MAX_MESSAGE_CHARS + 1), true)
                .unwrap_err(),
            "el mensaje supera 2.000 caracteres"
        );
        let forty_one = (1..=MAX_MESSAGE_LINES + 1)
            .map(|line| format!("l{line}"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            queue.replace(id, &forty_one, true).unwrap_err(),
            "el mensaje supera 40 líneas"
        );
        assert_eq!(
            queue.replace(id, "uno\ndos", false).unwrap_err(),
            "el panel no acepta pegado"
        );
        assert_eq!(queue.entries()[0].text, "original");
    }

    #[test]
    fn replace_a_missing_message_is_an_error() {
        let mut queue = Queue::default();
        queue.enqueue("uno").unwrap();
        assert_eq!(
            queue.replace(999, "otro", true).unwrap_err(),
            "el mensaje ya no está"
        );
        assert_eq!(queue.entries()[0].text, "uno");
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
        assert_eq!(decide(&mut queue, "Done", "Working", true), Drain::None);
    }
}
