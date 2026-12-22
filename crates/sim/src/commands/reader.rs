//! `com.mojang.brigadier.StringReader` and the exception a command throws.

use std::sync::Arc;

/// Why a command did not run or failed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ErrorKind {
    /// The text does not parse.
    Syntax,
    /// The command ran and the game itself refuses it.
    Failed,
    /// The game would run it and the simulator cannot.
    Unsupported,
}

/// `CommandSyntaxException`: the game's translation key with its arguments, and the cursor.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CommandError {
    pub kind: ErrorKind,
    pub message: String,
    pub cursor: Option<usize>,
}

impl CommandError {
    /// `SimpleCommandExceptionType.create`.
    pub(crate) fn failed(message: impl Into<String>) -> CommandError {
        CommandError { kind: ErrorKind::Failed, message: message.into(), cursor: None }
    }

    pub(crate) fn unsupported(message: impl Into<String>) -> CommandError {
        CommandError { kind: ErrorKind::Unsupported, message: message.into(), cursor: None }
    }
}

pub(crate) type Parsed<T> = Result<T, CommandError>;

/// `StringReader`: the whole input and a cursor into it.
#[derive(Clone, Debug)]
pub(crate) struct Reader {
    text: Arc<[char]>,
    pub(crate) cursor: usize,
}

impl Reader {
    pub(crate) fn new(text: &str) -> Reader {
        Reader { text: text.chars().collect(), cursor: 0 }
    }

    /// `createWithContext`: an error at the cursor.
    pub(crate) fn error(&self, message: impl Into<String>) -> CommandError {
        CommandError { kind: ErrorKind::Syntax, message: message.into(), cursor: Some(self.cursor) }
    }

    /// Moves the cursor back to `start` and makes an error there.
    pub(crate) fn error_at(&mut self, start: usize, message: impl Into<String>) -> CommandError {
        self.cursor = start;
        self.error(message)
    }

    pub(crate) fn can_read(&self, n: usize) -> bool {
        self.cursor + n <= self.text.len()
    }

    /// `peek`, or `None` at the end.
    pub(crate) fn peek(&self) -> Option<char> {
        self.text.get(self.cursor).copied()
    }

    pub(crate) fn peek_at(&self, offset: usize) -> Option<char> {
        self.text.get(self.cursor + offset).copied()
    }

    pub(crate) fn skip(&mut self) {
        self.cursor += 1;
    }

    pub(crate) fn slice(&self, from: usize, to: usize) -> String {
        self.text[from.min(self.text.len())..to.min(self.text.len())].iter().collect()
    }

    pub(crate) fn remaining(&self) -> String {
        self.slice(self.cursor, self.text.len())
    }

    pub(crate) fn to_end(&mut self) -> String {
        let s = self.remaining();
        self.cursor = self.text.len();
        s
    }

    /// Reads on while `keep` holds.
    pub(crate) fn read_while(&mut self, keep: impl Fn(char) -> bool) -> String {
        let start = self.cursor;
        while self.peek().is_some_and(&keep) {
            self.skip();
        }
        self.slice(start, self.cursor)
    }

    /// `skipWhitespace`, by `Character.isWhitespace`, which leaves out the no-break spaces.
    pub(crate) fn skip_whitespace(&mut self) {
        let space = |c: char| {
            c.is_whitespace() && !matches!(c, '\u{85}' | '\u{a0}' | '\u{2007}' | '\u{202f}')
                || ('\u{1c}'..='\u{1f}').contains(&c)
        };
        self.read_while(space);
    }

    /// The number text and where it starts.
    fn number(&mut self, kind: &str) -> Parsed<(String, usize)> {
        let start = self.cursor;
        let n = self.read_while(|c| c.is_ascii_digit() || c == '.' || c == '-');
        if n.is_empty() { Err(self.error(format!("parsing.{kind}.expected"))) } else { Ok((n, start)) }
    }

    fn read_number<T: std::str::FromStr>(&mut self, kind: &str) -> Parsed<T> {
        let (n, start) = self.number(kind)?;
        n.parse().map_err(|_| self.error_at(start, format!("parsing.{kind}.invalid: {n}")))
    }

    pub(crate) fn read_int(&mut self) -> Parsed<i32> {
        self.read_number("int")
    }

    pub(crate) fn read_double(&mut self) -> Parsed<f64> {
        self.read_number("double")
    }

    pub(crate) fn read_float(&mut self) -> Parsed<f32> {
        self.read_number("float")
    }

    pub(crate) fn read_bool(&mut self) -> Parsed<bool> {
        let start = self.cursor;
        match self.read_string()?.as_str() {
            "" => Err(self.error("parsing.bool.expected")),
            "true" => Ok(true),
            "false" => Ok(false),
            other => Err(self.error_at(start, format!("parsing.bool.invalid: {other}"))),
        }
    }

    pub(crate) fn read_unquoted(&mut self) -> String {
        self.read_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+'))
    }

    /// `readStringUntil`: only the quote and the backslash are escaped.
    fn read_until(&mut self, quote: char) -> Parsed<String> {
        let mut out = String::new();
        let mut escaped = false;
        while let Some(c) = self.peek() {
            self.skip();
            if escaped {
                if c != quote && c != '\\' {
                    let at = self.cursor - 1;
                    return Err(self.error_at(at, format!("parsing.quote.escape: {c}")));
                }
                out.push(c);
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == quote {
                return Ok(out);
            } else {
                out.push(c);
            }
        }
        Err(self.error("parsing.quote.expected.end"))
    }

    pub(crate) fn read_string(&mut self) -> Parsed<String> {
        match self.peek() {
            Some(q @ ('"' | '\'')) => {
                self.skip();
                self.read_until(q)
            }
            _ => Ok(self.read_unquoted()),
        }
    }

    pub(crate) fn expect(&mut self, c: char) -> Parsed<()> {
        if self.peek() != Some(c) {
            return Err(self.error(format!("parsing.expected: {c}")));
        }
        self.skip();
        Ok(())
    }
}
