//! Turns streamed text into whole lines, leaving out any reasoning a model writes into its
//! answer.

/// Hands over each finished line of a reply as its pieces arrive.
#[derive(Default)]
pub struct Lines {
    buf: String,
    /// Inside `<think>`: what a local model writes there is not its answer, and may well look
    /// like an action line.
    thinking: bool,
}

const TAGS: [(&str, &str); 2] = [("<think>", "</think>"), ("<thinking>", "</thinking>")];

impl Lines {
    pub fn push(&mut self, delta: &str, on_line: &(dyn Fn(&str) + Sync)) {
        self.buf.push_str(delta);
        while let Some(i) = self.buf.find('\n') {
            let line: String = self.buf.drain(..=i).collect();
            self.line(line.trim_end_matches(['\n', '\r']), on_line);
        }
    }

    /// Hands over what is left when the reply ends without a line break.
    pub fn finish(mut self, on_line: &(dyn Fn(&str) + Sync)) {
        let rest = std::mem::take(&mut self.buf);
        if !rest.trim().is_empty() {
            self.line(rest.trim_end_matches('\r'), on_line);
        }
    }

    fn line(&mut self, line: &str, on_line: &(dyn Fn(&str) + Sync)) {
        let mut rest = line;
        loop {
            if self.thinking {
                let Some(end) = TAGS
                    .iter()
                    .filter_map(|(_, close)| rest.find(close).map(|i| i + close.len()))
                    .min()
                else {
                    return;
                };
                self.thinking = false;
                rest = &rest[end..];
                if rest.trim().is_empty() {
                    return;
                }
            }
            // Only at the start of a line: typed text may hold such a tag.
            let trimmed = rest.trim_start();
            match TAGS.iter().find(|(open, _)| trimmed.starts_with(open)) {
                Some((open, _)) => {
                    self.thinking = true;
                    rest = &trimmed[open.len()..];
                }
                None => {
                    on_line(rest);
                    return;
                }
            }
        }
    }
}

/// `text` without its reasoning.
pub fn answer(text: &str) -> String {
    let out = std::sync::Mutex::new(Vec::new());
    let on_line = |l: &str| {
        if let Ok(mut v) = out.lock() {
            v.push(l.to_string());
        }
    };
    let mut lines = Lines::default();
    lines.push(text, &on_line);
    lines.finish(&on_line);
    out.into_inner().unwrap_or_default().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(parts: &[&str]) -> Vec<String> {
        let got = std::sync::Mutex::new(Vec::new());
        let on = |l: &str| got.lock().unwrap().push(l.to_string());
        let mut lines = Lines::default();
        for p in parts {
            lines.push(p, &on);
        }
        lines.finish(&on);
        got.into_inner().unwrap()
    }

    #[test]
    fn lines_come_out_whole() {
        assert_eq!(
            feed(&[
                "wp \"Open",
                " Notepad\"\nkey w",
                "in\r\n",
                "type \"nó",
                "tes\"\nwait 2"
            ]),
            ["wp \"Open Notepad\"", "key win", "type \"nótes\"", "wait 2"]
        );
    }

    #[test]
    fn reasoning_is_left_out() {
        assert_eq!(
            feed(&[
                "<think>\nclick e",
                "4\nkey enter\n</th",
                "ink>\n\nclick e2\n"
            ]),
            ["", "click e2"]
        );
        assert_eq!(
            feed(&["<think>short</think>key win\ndone"]),
            ["key win", "done"]
        );
        // The tag inside a text to type is part of the text.
        assert_eq!(feed(&["type \"a <think> b\""]), ["type \"a <think> b\""]);
        assert_eq!(answer("<think>\nclick e1\n</think>\ndone"), "done");
        // Reasoning that never ends gives no actions at all.
        assert!(feed(&["<think>\nclick e1\nkey enter"]).is_empty());
    }
}
