//! `MinMaxBounds`: `5`, `1..`, `..9` and `1..9`.

use super::reader::{Parsed, Reader};

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Range<T> {
    pub(crate) min: Option<T>,
    pub(crate) max: Option<T>,
}

impl<T: std::str::FromStr + PartialOrd + Copy> Range<T> {
    /// `Bounds.fromReader`: any error is told where the range starts.
    pub(crate) fn read(r: &mut Reader) -> Parsed<Range<T>> {
        let start = r.cursor;
        let range = Range::read_bounds(r).map_err(|e| r.error_at(start, e))?;
        if range.min.is_none() && range.max.is_none() {
            return Err(r.error_at(start, "argument.range.empty"));
        }
        Ok(range)
    }

    /// `Ints.fromReader` and `Doubles.fromReader`, which refuse a range upside down.
    pub(crate) fn read_ordered(r: &mut Reader) -> Parsed<Range<T>> {
        let start = r.cursor;
        let range = Range::read(r)?;
        match (range.min, range.max) {
            (Some(a), Some(b)) if a > b => Err(r.error_at(start, "argument.range.swapped")),
            _ => Ok(range),
        }
    }

    fn read_bounds(r: &mut Reader) -> Result<Range<T>, String> {
        let min = Range::read_number(r)?;
        let mut max = min;
        if r.peek() == Some('.') && r.peek_at(1) == Some('.') {
            r.skip();
            r.skip();
            max = Range::read_number(r)?;
        }
        Ok(Range { min, max })
    }

    /// `readNumber`: a point is part of it unless another follows.
    fn read_number(r: &mut Reader) -> Result<Option<T>, String> {
        let mut text = String::new();
        while let Some(c) = r.peek() {
            if !(c.is_ascii_digit() || c == '-' || c == '.' && r.peek_at(1) != Some('.')) {
                break;
            }
            text.push(c);
            r.skip();
        }
        if text.is_empty() { Ok(None) } else { text.parse().map(Some).map_err(|_| format!("parsing.number.invalid: {text}")) }
    }

    pub(crate) fn holds(&self, v: T) -> bool {
        self.min.is_none_or(|m| m <= v) && self.max.is_none_or(|m| m >= v)
    }
}
