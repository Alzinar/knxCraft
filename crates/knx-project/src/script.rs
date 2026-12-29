//! Runs the calculations in product data, which are written in JavaScript.
//!
//! Real products only use assignments, arithmetic, comparisons, `if` and
//! `switch`, so this is all there is. Everything else is refused. A script
//! cannot hang or fill the memory: there are no loops and no functions, each part
//! runs at most once, and the length of scripts and texts, the number of
//! variables and the nesting are limited. The meaning is that of
//! JavaScript, or the script is refused.

use std::collections::HashMap;

/// For parentheses, blocks and other nested parts.
const MAX_DEPTH: usize = 100;
/// In bytes, for every text in a script or a variable.
const MAX_TEXT: usize = 10_000;
/// Together with `MAX_TEXT`, this limits the memory for all variables.
const MAX_VARIABLES: usize = 1_000;
/// In bytes. The longest one in the products at hand has less than 2,000.
const MAX_CODE: usize = 64_000;

/// Words with a meaning in JavaScript that is not supported here.
const RESERVED: [&str; 38] = [
    "arguments",
    "async",
    "await",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "delete",
    "do",
    "enum",
    "eval",
    "export",
    "extends",
    "finally",
    "for",
    "function",
    "implements",
    "import",
    "in",
    "Infinity",
    "instanceof",
    "interface",
    "let",
    "NaN",
    "new",
    "null",
    "return",
    "static",
    "super",
    "this",
    "throw",
    "try",
    "typeof",
    "undefined",
    "void",
    "while",
    "with",
];

/// The longest first, so that `===` is not read as `==`.
const SIGNS: [&str; 35] = [
    ">>>", "===", "!==", "**", "=>", "++", "--", "==", "!=", "<=", ">=", "&&", "||", "+=", "-=",
    "*=", "/=", "%=", "<<", ">>", "=", "<", ">", "+", "-", "*", "/", "%", "!", "?", ":", "(", ")",
    "{", "}",
];

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Number(f64),
    Text(String),
    Bool(bool),
}

use Value::{Bool, Number, Text};

/// Runs `code`, which can read and change the variables. `None` if it fails or
/// uses something that is not supported. Then the variables may have changed.
pub(crate) fn run(code: &str, variables: &mut HashMap<String, Value>) -> Option<()> {
    let is_long = |value: &Value| matches!(value, Text(text) if text.len() > MAX_TEXT);
    if code.len() > MAX_CODE || variables.len() > MAX_VARIABLES || variables.values().any(is_long) {
        return None;
    }
    let mut script = Script {
        tokens: tokens(code)?,
        position: 0,
        depth: 0,
        switches: 0,
        is_leaving: false,
        variables,
    };
    while script.position < script.tokens.len() {
        script.statement(true)?;
    }
    Some(())
}

#[derive(Debug, Clone, PartialEq)]
enum Kind {
    Number(f64),
    Text(String),
    Name(String),
    Sign(&'static str),
}

#[derive(Debug)]
struct Token {
    kind: Kind,
    /// A new line can end a statement like a semicolon.
    after_newline: bool,
}

fn tokens(code: &str) -> Option<Vec<Token>> {
    let mut rest = code;
    let mut after_newline = true;
    let mut found = Vec::new();
    while let Some(first) = rest.chars().next() {
        if first.is_whitespace() {
            after_newline |= matches!(first, '\n' | '\r');
            rest = &rest[first.len_utf8()..];
            continue;
        }
        if rest.starts_with("//") {
            rest = &rest[rest.find(['\n', '\r']).unwrap_or(rest.len())..];
            continue;
        }
        if let Some(comment) = rest.strip_prefix("/*") {
            let (comment, end) = comment.split_once("*/")?;
            after_newline |= comment.contains(['\n', '\r']);
            rest = end;
            continue;
        }
        let is_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '$');
        let word = &rest[..rest.find(|c| !is_name(c)).unwrap_or(rest.len())];
        let (kind, length) = if first.is_ascii_digit() || first == '.' {
            number(rest)?
        } else if !word.is_empty() {
            (Kind::Name(word.to_owned()), word.len())
        } else if matches!(first, '"' | '\'') {
            let (text, _) = rest[1..].split_once(first)?;
            if text.contains(['\\', '\n', '\r']) || text.len() > MAX_TEXT {
                return None;
            }
            (Kind::Text(text.to_owned()), text.len() + 2)
        } else if first == ';' {
            (Kind::Sign(";"), 1)
        } else if first == ',' {
            (Kind::Sign(","), 1)
        } else {
            let sign = SIGNS.into_iter().find(|sign| rest.starts_with(sign))?;
            (Kind::Sign(sign), sign.len())
        };
        found.push(Token {
            kind,
            after_newline,
        });
        after_newline = false;
        rest = &rest[length..];
    }
    Some(found)
}

/// A decimal number and its length.
fn number(text: &str) -> Option<(Kind, usize)> {
    let digits = |text: &str| {
        text.find(|c: char| !c.is_ascii_digit())
            .unwrap_or(text.len())
    };
    let mut length = digits(text);
    // Such as 010, which would be octal.
    if length > 1 && text.starts_with('0') {
        return None;
    }
    if text[length..].starts_with('.') {
        length += 1 + digits(&text[length + 1..]);
    }
    let after = text[length..].chars().next();
    if after.is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.')) {
        return None;
    }
    Some((Kind::Number(text[..length].parse().ok()?), length))
}

struct Script<'a> {
    tokens: Vec<Token>,
    position: usize,
    depth: usize,
    /// How many `switch` are around the current statement.
    switches: usize,
    /// After `break`, until the end of the `switch`.
    is_leaving: bool,
    variables: &'a mut HashMap<String, Value>,
}

/// Every part is read once from start to end. `runs` tells whether it also takes
/// effect, or is for example in the branch of an `if` that does not apply.
impl Script<'_> {
    fn next_is(&self, sign: &str) -> bool {
        matches!(self.tokens.get(self.position), Some(Token { kind: Kind::Sign(s), .. }) if *s == sign)
    }

    fn take(&mut self, sign: &str) -> bool {
        let found = self.next_is(sign);
        self.position += usize::from(found);
        found
    }

    fn expect(&mut self, sign: &str) -> Option<()> {
        self.take(sign).then_some(())
    }

    fn next_is_word(&self, word: &str) -> bool {
        matches!(self.tokens.get(self.position), Some(Token { kind: Kind::Name(n), .. }) if n == word)
    }

    fn take_word(&mut self, word: &str) -> bool {
        let found = self.next_is_word(word);
        self.position += usize::from(found);
        found
    }

    fn enter(&mut self) -> Option<()> {
        self.depth += 1;
        (self.depth <= MAX_DEPTH).then_some(())
    }

    fn end_of_statement(&mut self) -> Option<()> {
        if self.take(";") || self.next_is("}") {
            return Some(());
        }
        let next = self.tokens.get(self.position);
        next.is_none_or(|token| token.after_newline).then_some(())
    }

    fn statement(&mut self, runs: bool) -> Option<()> {
        self.enter()?;
        let runs = runs && !self.is_leaving;
        if self.take(";") {
        } else if self.take("{") {
            while !self.take("}") {
                self.statement(runs)?;
            }
        } else if self.take_word("if") {
            self.expect("(")?;
            let applies = is_true(&self.expression(runs)?);
            self.expect(")")?;
            self.statement(runs && applies)?;
            if self.take_word("else") {
                self.statement(runs && !applies)?;
            }
        } else if self.take_word("switch") {
            self.switch(runs)?;
        } else if self.take_word("break") {
            if self.switches == 0 {
                return None;
            }
            self.is_leaving |= runs;
            self.end_of_statement()?;
        } else if self.take_word("var") {
            loop {
                // Without a value, the variable would be undefined.
                self.assignment(runs, true)?;
                if !self.take(",") {
                    break;
                }
            }
            self.end_of_statement()?;
        } else {
            self.expression(runs)?;
            self.end_of_statement()?;
        }
        self.depth -= 1;
        Some(())
    }

    fn switch(&mut self, runs: bool) -> Option<()> {
        self.expect("(")?;
        let value = self.expression(runs)?;
        self.expect(")")?;
        self.expect("{")?;
        self.switches += 1;
        let mut has_matched = false;
        while !self.take("}") {
            let is_default = self.take_word("default");
            if is_default {
                has_matched = true;
            } else if self.take_word("case") {
                let compares = runs && !has_matched && !self.is_leaving;
                let case = self.expression(compares)?;
                has_matched |= compares && case == value;
            } else {
                return None;
            }
            self.expect(":")?;
            while !self.next_is_word("case") && !self.next_is_word("default") && !self.next_is("}")
            {
                self.statement(runs && has_matched)?;
            }
            // In front of a `case`, `default` would have to wait for the others.
            if is_default && !self.next_is("}") {
                return None;
            }
        }
        self.switches -= 1;
        // This `break` belongs to this `switch`, as the outer ones still ran.
        if runs {
            self.is_leaving = false;
        }
        Some(())
    }

    fn expression(&mut self, runs: bool) -> Option<Value> {
        self.assignment(runs, false)
    }

    /// `is_needed` if an expression without assignment is not allowed.
    fn assignment(&mut self, runs: bool, is_needed: bool) -> Option<Value> {
        const OPERATORS: [&str; 6] = ["=", "+=", "-=", "*=", "/=", "%="];
        let target = match self.tokens.get(self.position..self.position + 2) {
            Some([name, sign]) => match (&name.kind, &sign.kind) {
                (Kind::Name(name), Kind::Sign(sign)) if OPERATORS.contains(sign) => {
                    Some((name.clone(), *sign))
                }
                _ => None,
            },
            _ => None,
        };
        let Some((name, sign)) = target else {
            return if is_needed { None } else { self.choice(runs) };
        };
        if is_reserved(&name) {
            return None;
        }
        self.enter()?;
        self.position += 2;
        let before = match sign {
            "=" => None,
            _ if runs => Some(self.variables.get(&name)?.clone()),
            _ => Some(Bool(false)),
        };
        let mut value = self.assignment(runs, false)?;
        if let Some(before) = before {
            value = calculate(&sign[..1], &before, &value, runs)?;
        }
        if runs {
            self.variables.insert(name, value.clone());
            if self.variables.len() > MAX_VARIABLES {
                return None;
            }
        }
        self.depth -= 1;
        Some(value)
    }

    fn choice(&mut self, runs: bool) -> Option<Value> {
        let condition = self.binary(0, runs)?;
        if !self.take("?") {
            return Some(condition);
        }
        self.enter()?;
        let applies = is_true(&condition);
        let first = self.assignment(runs && applies, false)?;
        self.expect(":")?;
        let second = self.assignment(runs && !applies, false)?;
        self.depth -= 1;
        Some(if applies { first } else { second })
    }

    fn binary(&mut self, level: usize, runs: bool) -> Option<Value> {
        const LEVELS: [&[&str]; 6] = [
            &["||"],
            &["&&"],
            &["===", "!==", "==", "!="],
            &["<=", ">=", "<", ">"],
            &["+", "-"],
            &["*", "/", "%"],
        ];
        let Some(signs) = LEVELS.get(level) else {
            return self.single(runs);
        };
        let mut left = self.binary(level + 1, runs)?;
        while let Some(sign) = signs.iter().find(|sign| self.next_is(sign)) {
            self.position += 1;
            // The right side only counts if the left one does not decide.
            let decides = match *sign {
                "||" => is_true(&left),
                "&&" => !is_true(&left),
                _ => false,
            };
            let right = self.binary(level + 1, runs && !decides)?;
            left = match *sign {
                "||" | "&&" if decides => left,
                "||" | "&&" => right,
                sign => calculate(sign, &left, &right, runs)?,
            };
        }
        Some(left)
    }

    fn single(&mut self, runs: bool) -> Option<Value> {
        self.enter()?;
        let token = self.tokens.get(self.position)?.kind.clone();
        self.position += 1;
        let value = match token {
            Kind::Number(number) => Number(number),
            Kind::Text(text) => Text(text),
            Kind::Sign("(") => {
                let value = self.expression(runs)?;
                self.expect(")")?;
                value
            }
            Kind::Sign("!") => Bool(!is_true(&self.single(runs)?)),
            Kind::Sign("-") => Number(-to_number(&self.single(runs)?)?),
            Kind::Sign("+") => Number(to_number(&self.single(runs)?)?),
            Kind::Sign(_) => return None,
            Kind::Name(name) => match name.as_str() {
                "true" => Bool(true),
                "false" => Bool(false),
                "if" | "else" | "switch" | "case" | "default" | "break" | "var" => return None,
                name if is_reserved(name) => return None,
                name if runs => self.variables.get(name)?.clone(),
                _ => Bool(false),
            },
        };
        // A call. JavaScript also reads it as one on a new line.
        if self.next_is("(") {
            return None;
        }
        self.depth -= 1;
        Some(value)
    }
}

fn is_reserved(name: &str) -> bool {
    RESERVED.contains(&name)
}

/// If the result does not count, only the form of the script matters.
fn calculate(sign: &str, left: &Value, right: &Value, runs: bool) -> Option<Value> {
    if !runs {
        return Some(Bool(false));
    }
    let numbers = || Some((to_number(left)?, to_number(right)?));
    let are_equal = || match (left, right) {
        (Text(left), Text(right)) => Some(left == right),
        _ => numbers().map(|(left, right)| left == right),
    };
    let compare = |test: fn(f64, f64) -> bool| match (left, right) {
        // Texts are compared letter by letter, which no product needs.
        (Text(_), Text(_)) => None,
        _ => numbers().map(|(left, right)| Bool(test(left, right))),
    };
    let arithmetic = |result: fn(f64, f64) -> f64| {
        let (left, right) = numbers()?;
        Some(Number(result(left, right)))
    };
    match sign {
        "===" => Some(Bool(left == right)),
        "!==" => Some(Bool(left != right)),
        "==" => are_equal().map(Bool),
        "!=" => are_equal().map(|equal| Bool(!equal)),
        "<" => compare(|a, b| a < b),
        ">" => compare(|a, b| a > b),
        "<=" => compare(|a, b| a <= b),
        ">=" => compare(|a, b| a >= b),
        "+" if matches!(left, Text(_)) || matches!(right, Text(_)) => {
            let text = to_text(left)? + &to_text(right)?;
            (text.len() <= MAX_TEXT).then_some(Text(text))
        }
        "+" => arithmetic(|a, b| a + b),
        "-" => arithmetic(|a, b| a - b),
        "*" => arithmetic(|a, b| a * b),
        "/" => arithmetic(|a, b| a / b),
        "%" => arithmetic(|a, b| a % b),
        _ => None,
    }
}

fn is_true(value: &Value) -> bool {
    match value {
        Number(number) => *number != 0.0 && !number.is_nan(),
        Text(text) => !text.is_empty(),
        Bool(is_true) => *is_true,
    }
}

fn to_number(value: &Value) -> Option<f64> {
    match value {
        Number(number) => Some(*number),
        Bool(is_true) => Some(f64::from(u8::from(*is_true))),
        Text(text) if text.trim().is_empty() => Some(0.0),
        // JavaScript makes "not a number" of other texts, and knows more forms
        // of numbers. Nothing useful can come from the first.
        Text(text) => {
            let text = text.trim();
            let is_plain = text
                .chars()
                .all(|c| c.is_ascii_digit() || ".-+".contains(c));
            text.parse().ok().filter(|_| is_plain)
        }
    }
}

/// As JavaScript writes it. `None` for numbers that would need an exponent.
pub(crate) fn to_text(value: &Value) -> Option<String> {
    match value {
        Text(text) => Some(text.clone()),
        Bool(is_true) => Some(is_true.to_string()),
        Number(0.0) => Some("0".to_owned()),
        Number(number) => {
            let size = number.abs();
            (1e-6..1e21).contains(&size).then(|| number.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The variables a (5), b (25) and t ("x") after the script.
    fn run(code: &str) -> Option<[String; 3]> {
        let variables = [
            ("a", Number(5.0)),
            ("b", Number(25.0)),
            ("t", Text("x".into())),
        ];
        let mut variables = variables.map(|(n, v)| (n.to_owned(), v)).into();
        super::run(code, &mut variables)?;
        Some(["a", "b", "t"].map(|name| to_text(&variables[name]).unwrap_or("?".into())))
    }

    #[track_caller]
    fn check(code: &str, a: &str, b: &str) {
        let result = run(code).unwrap_or_else(|| panic!("refused: {code}"));
        assert_eq!([a, b], result[..2], "{code}");
    }

    #[test]
    fn calculates_like_javascript() {
        check("", "5", "25");
        check("// nothing\nb /* c */; a", "5", "25");
        // New lines instead of semicolons, as in real products.
        check("b = a * 2\nif (b < 11)\n  a = 1\n", "1", "10");
        check(
            "if (a > 0) b = 1\nelse b = 0;\n\nif (b > 9) a = 2\nelse a = 3",
            "3",
            "1",
        );
        check(
            "if (a < (b*0.1) ||\n a == b\n)\n {a=1}\n\nelse {b=0}",
            "5",
            "0",
        );
        check("a = 1 + 2 * 3 - 8 / 4 % 3; b = (1 + 2) * -3", "5", "-9");
        check("a = b\n- 1", "24", "25");
        check("a = b = 7", "7", "7");
        check("a += 2; b /= 10", "7", "2.5");
        check("a = a > 4 && b != 25 ? 1 : 2", "2", "25");
        check("a = !a; b = 3 || b", "false", "3");
        check("var c = 4, d = c; a = d", "4", "25");
        check("a = '1' + 2; b = '1' * 2", "12", "2");
        check("a = '5' == 5; b = '5' === 5", "true", "false");
        check("a = -0; b = b / 0", "0", "?");
        // What does not run may name anything.
        check("if (a == 5) b = 1; else b = unknown", "5", "1");
        check("a == 5 || unknown", "5", "25");
    }

    #[test]
    fn chooses_a_case() {
        let code = "switch (a) {\n case 4: b = 4; break\n case 5:\n  if (b == 25) { b = 5; break; }\n  b = 6\n case 6: b = 7; break;\n default: b = 8\n} a = 1";
        check(code, "1", "5");
        check(&format!("a = 4; {code}"), "1", "4");
        check(&format!("b = 1; {code}"), "1", "7");
        check(&format!("a = '5'; {code}"), "1", "8");
        let nested = "switch (a) { case 5: switch (b) { case 25: break; } b = 1; break; case 6: }";
        check(nested, "5", "1");
        check(
            "switch (a) { case 6: switch (b) { case 25: b = 2; break; } case 5: b = 1 }",
            "5",
            "1",
        );
    }

    #[test]
    fn refuses_everything_else() {
        for code in [
            "a = ",
            "a = 1 b = 2",
            "a = (1",
            "{ a = 1",
            "a = unknown",
            "a++",
            "a = 010",
            "a = 0x10",
            "a = 1e3",
            "a = 1.2.3",
            "break",
            "var c",
            "a = Math.round(b)",
            "a = b\n(b)",
            "a = [1]",
            "let c = 1",
            "for (;;) {}",
            "while (true) {}",
            "function f() { f() } f()",
            "a = /^(a+)+$/",
            "a = `x`",
            "a = 'x' * 1",
            "switch (a) { default: b = 1; case 5: b = 2 }",
            "a = 'ä",
            "ä = 1",
        ] {
            assert_eq!(run(code), None, "{code}");
        }
    }

    #[test]
    fn hostile_scripts_end_quickly() {
        // Would need 2^1000 bytes.
        assert_eq!(run(&"t = t + t;".repeat(1000)), None);
        assert_eq!(run(&format!("t = '{}'", "x".repeat(20_000))), None);
        for nested in [
            "(",
            "{",
            "!",
            "-",
            "a = ",
            "a ? ",
            "if (a) ",
            "switch (a) { case 5: ",
        ] {
            assert_eq!(run(&nested.repeat(1_000)), None, "{nested}");
        }
        for list in ["a = 1;", "a;\n", ";"] {
            assert!(run(&list.repeat(10_000)).is_some(), "{list}");
            assert_eq!(run(&list.repeat(100_000)), None, "{list}");
        }
        assert!(run(&format!("a = 1{}", " + 1".repeat(10_000))).is_some());
    }

    #[test]
    fn variables_cannot_fill_the_memory() {
        let copies = |count: usize| -> String { (0..count).map(|i| format!("v{i}=t;")).collect() };
        let run = |code: &str, length: usize| {
            let mut variables = HashMap::from([("t".to_owned(), Text("x".repeat(length)))]);
            super::run(code, &mut variables).map(|()| variables.len())
        };
        assert_eq!(run(&copies(999), MAX_TEXT), Some(1_000));
        assert_eq!(run(&copies(1_000), MAX_TEXT), None);
        assert_eq!(run(&copies(100_000), 1), None);
        assert_eq!(run("a = 1", MAX_TEXT + 1), None);
    }
}
