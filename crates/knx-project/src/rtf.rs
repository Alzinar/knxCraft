//! Reads the text of comments, which ETS stores as RTF.

/// Groups whose content is not part of the text.
const HIDDEN: [&str; 6] = [
    "fonttbl",
    "colortbl",
    "stylesheet",
    "info",
    "pict",
    "generator",
];

/// The text without its formatting. Text that is not RTF stays as it is.
pub(crate) fn plain_text(source: &str) -> String {
    if !source.trim_start().starts_with("{\\rtf") {
        return source.trim().to_owned();
    }
    let mut out = String::new();
    let mut rest = source.chars().peekable();
    // For each open group: is it hidden, and how many characters stand in for
    // a Unicode one.
    let mut groups = vec![(false, 1_usize)];
    let mut skip = 0;
    let mut high_surrogate = None;
    while let Some(c) = rest.next() {
        let (hidden, replacements) = groups.last().copied().unwrap_or((false, 1));
        let mut found = None;
        match c {
            '{' => groups.push((hidden, replacements)),
            '}' => {
                groups.pop();
                skip = 0;
            }
            '\r' | '\n' => {}
            '\\' => match rest.next() {
                Some('\'') => {
                    let digits: String = rest.by_ref().take(2).collect();
                    found = u8::from_str_radix(&digits, 16).ok().map(char::from);
                }
                Some('*') => hide(&mut groups),
                Some('~') => found = Some('\u{a0}'),
                Some(letter) if letter.is_ascii_alphabetic() => {
                    let mut word = String::from(letter);
                    while let Some(c) = rest.next_if(char::is_ascii_alphabetic) {
                        word.push(c);
                    }
                    let mut number = String::new();
                    while let Some(c) =
                        rest.next_if(|c| c.is_ascii_digit() || (*c == '-' && number.is_empty()))
                    {
                        number.push(c);
                    }
                    rest.next_if_eq(&' ');
                    let number = number.parse::<i32>().ok();
                    match (word.as_str(), number) {
                        ("par" | "line", _) => found = Some('\n'),
                        ("tab", _) => found = Some('\t'),
                        ("uc", Some(count)) => {
                            if let Some(group) = groups.last_mut() {
                                group.1 = usize::try_from(count).unwrap_or(1);
                            }
                        }
                        ("u", Some(code)) => {
                            // Written as a signed number with 16 bits.
                            let unit = code as u16;
                            let units = high_surrogate.take().into_iter().chain([unit]);
                            match char::decode_utf16(units).next() {
                                Some(Ok(c)) if !hidden => out.push(c),
                                Some(Err(_)) => high_surrogate = Some(unit),
                                _ => {}
                            }
                            skip = replacements;
                            continue;
                        }
                        (word, _) if HIDDEN.contains(&word) => hide(&mut groups),
                        _ => {}
                    }
                }
                other => found = other.filter(|c| matches!(c, '\\' | '{' | '}')),
            },
            c => found = Some(c),
        }
        let Some(c) = found else { continue };
        if skip > 0 {
            skip -= 1;
        } else if !hidden {
            out.push(c);
        }
    }
    out.trim().to_owned()
}

/// Text without formatting as ETS stores comments. An empty one stays empty.
pub(crate) fn rich_text(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let mut out = String::from(r"{\rtf1\ansi\uc1\pard ");
    for c in text.replace("\r\n", "\n").chars() {
        match c {
            '\\' | '{' | '}' => out.extend(['\\', c]),
            '\n' | '\r' => out.push_str(r"\par "),
            '\t' => out.push_str(r"\tab "),
            ' '..='~' => out.push(c),
            c => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    // Signed, with a character for programs without Unicode.
                    out.push_str(&format!(r"\u{}?", *unit as i16));
                }
            }
        }
    }
    out.push_str(r"\par}");
    out
}

fn hide(groups: &mut [(bool, usize)]) {
    if let Some(group) = groups.last_mut() {
        group.0 = true;
    }
}

#[cfg(test)]
mod tests {
    use super::{plain_text, rich_text};

    #[test]
    fn formatting_is_removed() {
        let source = r"{\rtf1\ansi\deff0{\fonttbl{\f0\fnil Arial;}}{\*\generator X;}
\pard\f0\fs20 K\'fcche \{links\}\par Preis \u8364?\b  fett\b0\par}";
        assert_eq!(plain_text(source), "Küche {links}\nPreis € fett");
        assert_eq!(plain_text(r"{\rtf1 \u-10179?\u-8704?!}"), "😀!");
    }

    #[test]
    fn written_text_reads_the_same() {
        for text in [
            "",
            "Küche {a}\\b",
            "1\n\n2\tx",
            "Preis € 😀 5?",
            "\u{a0}x 7",
        ] {
            assert_eq!(plain_text(&rich_text(text)), text.trim());
        }
        assert_eq!(
            rich_text("ä\r\nb"),
            r"{\rtf1\ansi\uc1\pard \u228?\par b\par}"
        );
    }

    #[test]
    fn other_text_stays() {
        assert_eq!(plain_text(" C:\\x {a} "), "C:\\x {a}");
        assert_eq!(plain_text(r"{\rtf1 broken \'"), "broken");
        assert_eq!(plain_text(r"{\rtf1 a}}}\u"), "a");
    }
}
