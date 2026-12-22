use std::borrow::Cow;
use std::fmt::{self, Write};

use crate::colors::COLOR_NUMBERS;

pub(crate) const RESET: &str = "\x1b[0m";
const LINK_END: &str = "\x1b]8;;\x1b\\";

#[derive(Default)]
struct Style<'a> {
    codes: String,
    link: &'a str,
}

impl Style<'_> {
    fn write_start(&self, out: &mut String) {
        out.push_str(&self.codes);
        if !self.link.is_empty() {
            push_link(out, self.link);
        }
    }
}

fn push_link(out: &mut String, url: &str) {
    out.push_str("\x1b]8;;");
    out.push_str(url);
    out.push_str("\x1b\\");
}

pub fn escape(text: &str) -> String {
    text.replace('[', "[[").replace(']', "]]")
}

pub fn strip(markup: &str) -> String {
    render(markup, false)
}

pub(crate) fn render(markup: &str, color: bool) -> String {
    let mut out = String::with_capacity(markup.len());
    render_into(&mut out, markup, color);
    out
}

pub(crate) fn render_into(out: &mut String, markup: &str, color: bool) {
    let markup: Cow<str> = if markup.chars().all(printable) {
        Cow::Borrowed(markup)
    } else {
        Cow::Owned(markup.chars().filter(|&c| printable(c)).collect())
    };
    let mut open: Vec<Style> = Vec::new();
    let mut rest = &*markup;
    while !rest.is_empty() {
        if rest.starts_with("[[") || rest.starts_with("]]") {
            out.push_str(&rest[..1]);
            rest = &rest[2..];
        } else if !rest.starts_with('[') {
            let head = rest.chars().next().map_or(1, char::len_utf8);
            let end = rest[head..]
                .find(['[', ']'])
                .map_or(rest.len(), |i| i + head);
            out.push_str(&rest[..end]);
            rest = &rest[end..];
        } else if let Some(tag_end) = rest[1..]
            .find(['[', ']'])
            .map(|i| i + 1)
            .filter(|&i| rest.as_bytes()[i] == b']')
        {
            let tag = &rest[1..tag_end];
            let after = &rest[tag_end + 1..];
            if tag == "/"
                && let Some(closed) = open.pop()
            {
                if color {
                    write_close(out, &closed, &open);
                }
                rest = after;
            } else if let Some((mut style, bare_link)) = parse_style(tag, color) {
                if bare_link {
                    let target = after.split('[').next().unwrap_or("");
                    if !target.contains(['\n', '\t']) {
                        style.link = target;
                    }
                }
                if color {
                    style.write_start(out);
                }
                open.push(style);
                rest = after;
            } else {
                out.push('[');
                rest = &rest[1..];
            }
        } else {
            out.push('[');
            rest = &rest[1..];
        }
    }
    if color && !open.is_empty() {
        if open.iter().any(|style| !style.link.is_empty()) {
            out.push_str(LINK_END);
        }
        out.push_str(RESET);
    }
}

fn write_close(out: &mut String, closed: &Style, open: &[Style]) {
    if !closed.link.is_empty() {
        out.push_str(LINK_END);
    }
    if !closed.codes.is_empty() {
        out.push_str(RESET);
        for style in open {
            out.push_str(&style.codes);
        }
    }
    if !closed.link.is_empty()
        && let Some(outer) = open.iter().rev().find(|style| !style.link.is_empty())
    {
        push_link(out, outer.link);
    }
}

fn printable(c: char) -> bool {
    c == '\n' || c == '\t' || !c.is_control()
}

#[derive(Clone, Copy)]
enum Code {
    Plain(u32),
    Indexed(u32, u32),
    Rgb(u32, u8, u8, u8),
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Plain(code) => write!(f, "{code}"),
            Self::Indexed(ground, n) => write!(f, "{ground};5;{n}"),
            Self::Rgb(ground, r, g, b) => write!(f, "{ground};2;{r};{g};{b}"),
        }
    }
}

// The codes are only built for color output, so stripping allocates nothing per tag.
fn parse_style(tag: &str, color: bool) -> Option<(Style<'_>, bool)> {
    let mut style = Style::default();
    let mut empty = true;
    let mut bare_link = false;
    let mut background = false;
    let mut need_color = false;
    for field in tag.split_whitespace() {
        empty = false;
        let word = if field.bytes().any(|b| b.is_ascii_uppercase()) {
            Cow::Owned(field.to_ascii_lowercase())
        } else {
            Cow::Borrowed(field)
        };
        let code = if word == "on" && !background {
            background = true;
            need_color = true;
            continue;
        } else if let Some(code) = color_code(&word, background) {
            need_color = false;
            code
        } else if need_color {
            return None;
        } else if let Some(code) = decoration(&word) {
            Code::Plain(code)
        } else if word == "link" {
            bare_link = true;
            continue;
        } else if word.len() > "link=".len() && word.starts_with("link=") {
            style.link = &field["link=".len()..];
            continue;
        } else {
            return None;
        };
        if color {
            let separator = if style.codes.is_empty() { "\x1b[" } else { ";" };
            let _ = write!(style.codes, "{separator}{code}");
        }
    }
    if !style.codes.is_empty() {
        style.codes.push('m');
    }
    (!empty && !need_color).then_some((style, bare_link))
}

fn decoration(word: &str) -> Option<u32> {
    Some(match word {
        "bold" => 1,
        "dim" => 2,
        "italic" => 3,
        "underline" => 4,
        "slowblink" => 5,
        "rapidblink" => 6,
        "invert" => 7,
        "conceal" => 8,
        "strikethrough" => 9,
        _ => return None,
    })
}

fn color_code(word: &str, background: bool) -> Option<Code> {
    let offset: u32 = if background { 10 } else { 0 };
    if word == "default" {
        return Some(Code::Plain(39 + offset));
    }
    if let Ok(index) = COLOR_NUMBERS.binary_search_by(|(name, _)| name.cmp(&word)) {
        let n = u32::from(COLOR_NUMBERS[index].1);
        return Some(match n {
            0..8 => Code::Plain(30 + offset + n),
            8..16 => Code::Plain(90 + offset + n - 8),
            _ => Code::Indexed(38 + offset, n),
        });
    }
    let (r, g, b) = parse_rgb(word)?;
    Some(Code::Rgb(38 + offset, r, g, b))
}

fn parse_rgb(word: &str) -> Option<(u8, u8, u8)> {
    if let Some(hex) = word.strip_prefix('#') {
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let value = u32::from_str_radix(hex, 16).ok()?;
        return Some(((value >> 16) as u8, (value >> 8) as u8, value as u8));
    }
    let list = word.strip_prefix("rgb(")?.strip_suffix(')')?;
    let mut parts = list.split(',').map(|part| {
        part.bytes()
            .all(|b| b.is_ascii_digit())
            .then_some(part)
            .and_then(|digits| digits.parse::<u8>().ok())
    });
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(r), Some(g), Some(b), None) => Some((r?, g?, b?)),
        _ => None,
    }
}
