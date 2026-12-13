//! Live styling for the few Markdown marks Safyre Notes shows while you
//! type: `#` headings, `- ` lists, `- [ ] ` tick boxes and `**bold**`.
//! The marks stay in the text; they are only drawn faint.

use std::ops::Range;

/// What a whole line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Plain,
    Heading(u8),
    Bullet,
    Task { done: bool },
}

/// How to draw part of a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// A Markdown mark (`#`, `- `, `**`): drawn faint.
    Mark,
    Bold,
    Heading(u8),
    /// The `- [ ] ` prefix: drawn as a round tick box.
    Checkbox {
        done: bool,
    },
}

/// A styled byte range of one line. Unstyled text has no span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub range: Range<usize>,
    pub style: Style,
}

/// The line's kind and its styled spans, in order.
pub fn line(line: &str) -> (LineKind, Vec<Span>) {
    let mut spans = Vec::new();
    let (kind, body_start) = if let Some(level) = heading_level(line) {
        let mark = level as usize + 1;
        spans.push(Span {
            range: 0..mark,
            style: Style::Mark,
        });
        if line.len() > mark {
            spans.push(Span {
                range: mark..line.len(),
                style: Style::Heading(level),
            });
        }
        return (LineKind::Heading(level), spans);
    } else if let Some(done) = task_state(line) {
        let end = line.len().min(6);
        spans.push(Span {
            range: 0..end,
            style: Style::Checkbox { done },
        });
        (LineKind::Task { done }, end)
    } else if line.starts_with("- ") {
        spans.push(Span {
            range: 0..2,
            style: Style::Mark,
        });
        (LineKind::Bullet, 2)
    } else {
        (LineKind::Plain, 0)
    };
    bold_spans(line, body_start, &mut spans);
    (kind, spans)
}

fn heading_level(line: &str) -> Option<u8> {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    ((1..=3).contains(&hashes) && line.as_bytes().get(hashes) == Some(&b' '))
        .then_some(hashes as u8)
}

fn task_state(line: &str) -> Option<bool> {
    let head = line.get(..6).unwrap_or(line);
    match head.trim_end_matches(' ') {
        "- [ ]" if head.len() == 6 || line.len() == 5 => Some(false),
        "- [x]" | "- [X]" if head.len() == 6 || line.len() == 5 => Some(true),
        _ => None,
    }
}

/// `**text**` pairs from `from` on; an unclosed or empty pair is plain.
fn bold_spans(line: &str, from: usize, spans: &mut Vec<Span>) {
    let mut i = from;
    while let Some(open) = line[i..].find("**").map(|o| o + i) {
        let inner = open + 2;
        let Some(close) = line[inner..].find("**").map(|c| c + inner) else {
            break;
        };
        if close == inner {
            i = inner;
            continue;
        }
        spans.push(Span {
            range: open..inner,
            style: Style::Mark,
        });
        spans.push(Span {
            range: inner..close,
            style: Style::Bold,
        });
        spans.push(Span {
            range: close..close + 2,
            style: Style::Mark,
        });
        i = close + 2;
    }
}

/// The line with its tick box flipped, if it is a task line.
pub fn toggle_task(line: &str) -> Option<String> {
    let done = task_state(line)?;
    let rest = line.get(5..).unwrap_or("");
    Some(format!("{}{}", if done { "- [ ]" } else { "- [x]" }, rest))
}

/// What the next line starts with after Enter at the end of `line`:
/// `"- "` or `"- [ ] "` to carry a list on, `""` to end a list (Enter on an
/// empty item), `None` for no list.
pub fn continue_line(line: &str) -> Option<String> {
    if task_state(line).is_some() {
        return Some(if line.len() <= 6 {
            String::new()
        } else {
            "- [ ] ".into()
        });
    }
    if line == "- " || line == "-" {
        return Some(String::new());
    }
    line.starts_with("- ").then(|| "- ".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heading_levels() {
        assert_eq!(line("# A").0, LineKind::Heading(1));
        assert_eq!(line("### A").0, LineKind::Heading(3));
        assert_eq!(line("#### A").0, LineKind::Plain);
        assert_eq!(line("#A").0, LineKind::Plain);
    }

    #[test]
    fn heading_mark_is_faint_and_text_is_heading() {
        let (_, spans) = line("## Plan");
        assert_eq!(
            spans,
            [
                Span {
                    range: 0..3,
                    style: Style::Mark
                },
                Span {
                    range: 3..7,
                    style: Style::Heading(2)
                }
            ]
        );
    }

    #[test]
    fn bullet() {
        let (kind, spans) = line("- milk");
        assert_eq!(kind, LineKind::Bullet);
        assert_eq!(
            spans,
            [Span {
                range: 0..2,
                style: Style::Mark
            }]
        );
    }

    #[test]
    fn task_open_and_done() {
        let (kind, spans) = line("- [ ] call mum");
        assert_eq!(kind, LineKind::Task { done: false });
        assert_eq!(
            spans,
            [Span {
                range: 0..6,
                style: Style::Checkbox { done: false }
            }]
        );
        assert_eq!(line("- [x] done").0, LineKind::Task { done: true });
        assert_eq!(line("- [X] done").0, LineKind::Task { done: true });
    }

    #[test]
    fn bold_spans() {
        let (kind, spans) = line("a **b** c");
        assert_eq!(kind, LineKind::Plain);
        assert_eq!(
            spans,
            [
                Span {
                    range: 2..4,
                    style: Style::Mark
                },
                Span {
                    range: 4..5,
                    style: Style::Bold
                },
                Span {
                    range: 5..7,
                    style: Style::Mark
                },
            ]
        );
    }

    #[test]
    fn bold_inside_a_list_item() {
        let (_, spans) = line("- **x**");
        assert_eq!(spans.len(), 4);
        assert_eq!(
            spans[2],
            Span {
                range: 4..5,
                style: Style::Bold
            }
        );
    }

    #[test]
    fn unclosed_bold_is_plain() {
        assert!(line("a **b c").1.is_empty());
        assert!(line("****").1.is_empty());
    }

    #[test]
    fn toggle_task_roundtrip() {
        assert_eq!(toggle_task("- [ ] x").as_deref(), Some("- [x] x"));
        assert_eq!(toggle_task("- [x] x").as_deref(), Some("- [ ] x"));
        assert_eq!(toggle_task("- [X] x").as_deref(), Some("- [ ] x"));
        assert_eq!(toggle_task("- x"), None);
    }

    #[test]
    fn continue_bullet() {
        assert_eq!(continue_line("- milk").as_deref(), Some("- "));
        assert_eq!(continue_line("- [x] milk").as_deref(), Some("- [ ] "));
        assert_eq!(continue_line("plain"), None);
        assert_eq!(continue_line("# Head"), None);
    }

    #[test]
    fn empty_bullet_ends_list() {
        assert_eq!(continue_line("- ").as_deref(), Some(""));
        assert_eq!(continue_line("- [ ] ").as_deref(), Some(""));
    }

    #[test]
    fn bare_task_box_spans_stay_in_the_line() {
        let (kind, spans) = line("- [ ]");
        assert_eq!(kind, LineKind::Task { done: false });
        assert_eq!(
            spans,
            [Span {
                range: 0..5,
                style: Style::Checkbox { done: false }
            }]
        );
    }

    #[test]
    fn non_ascii_text_keeps_byte_ranges_on_char_boundaries() {
        let (_, spans) = line("é **ü** ñ");
        let s = "é **ü** ñ";
        for sp in spans {
            assert!(s.is_char_boundary(sp.range.start) && s.is_char_boundary(sp.range.end));
        }
    }
}
