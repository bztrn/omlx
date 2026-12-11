// SPDX-License-Identifier: Apache-2.0
//! Tokenizer for the Python expression subset (Python 3.12 rules).

use super::expr::ParseFailure;
use super::value::PyInt;
use super::{PyErr, PyErrKind};

/// Most brackets open at once; opening one more is a `SyntaxError`.
pub const MAX_BRACKET_DEPTH: usize = 200;

const MAX_INT_DIGITS: usize = 4300;

const OPS2: [&str; 10] = ["**", "//", "<<", ">>", "<=", ">=", "==", "!=", "->", ":="];
const OPS1: [&str; 22] = [
    "+", "-", "*", "/", "%", "@", "|", "^", "&", "~", "<", ">", "(", ")", "[", "]", "{", "}", ",",
    ":", ";", "=",
];

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Tok {
    Name(String),
    Int(PyInt),
    Float(f64),
    Imag(f64),
    Str { text: String, u: bool },
    Bytes(Vec<u8>),
    Op(&'static str),
    Newline,
    End,
}

pub(crate) fn syntax(msg: impl Into<String>) -> PyErr {
    PyErr::new(PyErrKind::SyntaxError, msg)
}

fn is_id_start(c: char) -> bool {
    c == '_' || c.is_alphabetic()
}

fn is_id_char(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

struct Lexer {
    s: Vec<char>,
    i: usize,
    toks: Vec<Tok>,
    brackets: Vec<char>,
    max_depth: usize,
    f_string: bool,
}

/// Splits `text` into tokens, ending with `Newline` and `End`, and reports the
/// deepest bracket nesting.
pub(crate) fn tokenize(text: &str) -> Result<(Vec<Tok>, usize), ParseFailure> {
    if text.contains('\0') {
        return Err(ParseFailure::Invalid(syntax(
            "source code string cannot contain null bytes",
        )));
    }
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut lx = Lexer {
        s: normalized.chars().collect(),
        i: 0,
        toks: Vec::new(),
        brackets: Vec::new(),
        max_depth: 0,
        f_string: false,
    };
    match lx.run() {
        Ok(()) => Ok((lx.toks, lx.max_depth)),
        Err(e) if lx.f_string => Err(ParseFailure::Unsupported(e)),
        Err(e) => Err(ParseFailure::Invalid(e)),
    }
}

impl Lexer {
    fn peek(&self, k: usize) -> Option<char> {
        self.s.get(self.i + k).copied()
    }

    fn starts_with(&self, k: usize, word: &str) -> bool {
        word.chars()
            .enumerate()
            .all(|(j, c)| self.peek(k + j) == Some(c))
    }

    fn run(&mut self) -> Result<(), PyErr> {
        let mut line_start = true;
        loop {
            if line_start && self.brackets.is_empty() {
                let mut col = 0usize;
                while let Some(c) = self.peek(0) {
                    match c {
                        ' ' | '\t' => col += 1,
                        '\x0c' => col = 0,
                        _ => break,
                    }
                    self.i += 1;
                }
                match self.peek(0) {
                    None | Some('\n') | Some('#') => {
                        self.skip_comment();
                        if self.peek(0).is_none() {
                            break;
                        }
                        self.i += 1;
                        continue;
                    }
                    Some(_) if col > 0 => return Err(syntax("unexpected indent")),
                    Some(_) => line_start = false,
                }
            }
            let Some(c) = self.peek(0) else { break };
            match c {
                ' ' | '\t' | '\x0c' => self.i += 1,
                '#' => self.skip_comment(),
                '\\' => {
                    if self.peek(1) != Some('\n') {
                        return Err(syntax(
                            "unexpected character after line continuation character",
                        ));
                    }
                    self.i += 2;
                }
                '\n' => {
                    self.i += 1;
                    if self.brackets.is_empty() {
                        self.toks.push(Tok::Newline);
                        line_start = true;
                    }
                }
                '0'..='9' => self.number()?,
                '.' if self.peek(1).is_some_and(|d| d.is_ascii_digit()) => self.number()?,
                '.' => {
                    if self.starts_with(0, "...") {
                        self.i += 3;
                        self.toks.push(Tok::Op("..."));
                    } else {
                        self.i += 1;
                        self.toks.push(Tok::Op("."));
                    }
                }
                '\'' | '"' => self.string("")?,
                c if is_id_start(c) => self.name()?,
                _ => self.op(c)?,
            }
        }
        if !self.brackets.is_empty() {
            return Err(syntax("unexpected EOF while parsing"));
        }
        if !matches!(self.toks.last(), None | Some(Tok::Newline)) {
            self.toks.push(Tok::Newline);
        }
        self.toks.push(Tok::End);
        Ok(())
    }

    fn skip_comment(&mut self) {
        if self.peek(0) == Some('#') {
            while self.peek(0).is_some_and(|c| c != '\n') {
                self.i += 1;
            }
        }
    }

    fn op(&mut self, c: char) -> Result<(), PyErr> {
        let two: String = self.s[self.i..(self.i + 2).min(self.s.len())]
            .iter()
            .collect();
        if let Some(op) = OPS2.iter().find(|op| **op == two) {
            self.i += 2;
            self.toks.push(Tok::Op(op));
            return Ok(());
        }
        let mut buf = [0u8; 4];
        let one: &str = c.encode_utf8(&mut buf);
        let Some(op) = OPS1.iter().find(|op| **op == one) else {
            return Err(syntax(format!("invalid character '{c}'")));
        };
        match c {
            '(' | '[' | '{' => {
                if self.brackets.len() >= MAX_BRACKET_DEPTH {
                    return Err(syntax("too many nested parentheses"));
                }
                self.brackets.push(c);
                self.max_depth = self.max_depth.max(self.brackets.len());
            }
            ')' | ']' | '}' => {
                let open = match c {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                if self.brackets.pop() != Some(open) {
                    return Err(syntax(format!("unmatched '{c}'")));
                }
            }
            _ => {}
        }
        self.i += 1;
        self.toks.push(Tok::Op(op));
        Ok(())
    }

    fn name(&mut self) -> Result<(), PyErr> {
        let start = self.i;
        while self.peek(0).is_some_and(is_id_char) {
            self.i += 1;
        }
        let word: String = self.s[start..self.i].iter().collect();
        if matches!(self.peek(0), Some('\'' | '"')) {
            let lower = word.to_ascii_lowercase();
            match lower.as_str() {
                "r" | "u" | "b" | "br" | "rb" => return self.string(&word),
                "f" | "fr" | "rf" => {
                    self.f_string = true;
                    return Err(syntax("f-strings are not supported"));
                }
                _ => {}
            }
        }
        self.toks.push(Tok::Name(word));
        Ok(())
    }

    fn digits_tail(&mut self, radix: u32) -> Result<(), PyErr> {
        loop {
            while self.peek(0).is_some_and(|c| c.is_digit(radix)) {
                self.i += 1;
            }
            if self.peek(0) != Some('_') {
                return Ok(());
            }
            self.i += 1;
            if !self.peek(0).is_some_and(|c| c.is_digit(radix)) {
                return Err(syntax("invalid decimal literal"));
            }
        }
    }

    fn end_of_number(&self, kind: &str) -> Result<(), PyErr> {
        let Some(c) = self.peek(0) else { return Ok(()) };
        let keyword_follows = match c {
            'a' => self.starts_with(1, "nd"),
            'e' => self.starts_with(1, "lse"),
            'f' => self.starts_with(1, "or"),
            'i' => matches!(self.peek(1), Some('f' | 'n' | 's')),
            'o' => self.starts_with(1, "r"),
            'n' => self.starts_with(1, "ot"),
            _ => false,
        };
        if !keyword_follows && c.is_ascii() && (c == '_' || c.is_ascii_alphanumeric()) {
            return Err(syntax(format!("invalid {kind} literal")));
        }
        Ok(())
    }

    fn text(&self, start: usize) -> String {
        self.s[start..self.i]
            .iter()
            .filter(|c| **c != '_')
            .collect()
    }

    fn number(&mut self) -> Result<(), PyErr> {
        let start = self.i;
        if self.peek(0) == Some('0') {
            let radix = match self.peek(1) {
                Some('x' | 'X') => Some((16, "hexadecimal")),
                Some('o' | 'O') => Some((8, "octal")),
                Some('b' | 'B') => Some((2, "binary")),
                _ => None,
            };
            if let Some((radix, kind)) = radix {
                self.i += 2;
                return self.radix_int(radix, kind);
            }
        }
        let mut is_float = false;
        if self.peek(0) == Some('.') {
            is_float = true;
            self.i += 1;
            self.digits_tail(10)?;
        } else {
            let leading_zero = self.peek(0) == Some('0');
            self.digits_tail(10)?;
            let digits = self.text(start);
            let nonzero = leading_zero && digits.bytes().any(|b| b != b'0');
            if self.peek(0) == Some('.') {
                is_float = true;
                self.i += 1;
                if self.peek(0).is_some_and(|c| c.is_ascii_digit()) {
                    self.digits_tail(10)?;
                }
            } else if nonzero && !matches!(self.peek(0), Some('e' | 'E' | 'j' | 'J')) {
                return Err(syntax(
                    "leading zeros in decimal integer literals are not permitted",
                ));
            }
        }
        if matches!(self.peek(0), Some('e' | 'E')) {
            let mark = self.i;
            self.i += 1;
            if matches!(self.peek(0), Some('+' | '-')) {
                self.i += 1;
                if !self.peek(0).is_some_and(|c| c.is_ascii_digit()) {
                    return Err(syntax("invalid decimal literal"));
                }
            }
            if self.peek(0).is_some_and(|c| c.is_ascii_digit()) {
                is_float = true;
                self.digits_tail(10)?;
            } else {
                self.i = mark;
                self.end_of_number("decimal")?;
                return self.push_decimal(start, is_float);
            }
        }
        if matches!(self.peek(0), Some('j' | 'J')) {
            let value = self.float_value(start)?;
            self.i += 1;
            self.end_of_number("imaginary")?;
            self.toks.push(Tok::Imag(value));
            return Ok(());
        }
        self.end_of_number("decimal")?;
        self.push_decimal(start, is_float)
    }

    fn float_value(&self, start: usize) -> Result<f64, PyErr> {
        self.text(start)
            .parse()
            .map_err(|_| syntax("invalid decimal literal"))
    }

    fn push_decimal(&mut self, start: usize, is_float: bool) -> Result<(), PyErr> {
        if is_float {
            let value = self.float_value(start)?;
            self.toks.push(Tok::Float(value));
            return Ok(());
        }
        let digits = self.text(start);
        if digits.len() > MAX_INT_DIGITS {
            return Err(syntax(
                "Exceeds the limit (4300 digits) for integer string conversion",
            ));
        }
        let int = PyInt::from_decimal(&digits).ok_or_else(|| syntax("invalid decimal literal"))?;
        self.toks.push(Tok::Int(int));
        Ok(())
    }

    fn radix_int(&mut self, radix: u32, kind: &str) -> Result<(), PyErr> {
        let invalid = || syntax(format!("invalid {kind} literal"));
        let start = self.i;
        loop {
            if self.peek(0) == Some('_') {
                self.i += 1;
            }
            if !self.peek(0).is_some_and(|c| c.is_digit(radix)) {
                if radix < 10 && self.peek(0).is_some_and(|c| c.is_ascii_digit()) {
                    return Err(syntax(format!("invalid digit in {kind} literal")));
                }
                return Err(invalid());
            }
            while self.peek(0).is_some_and(|c| c.is_digit(radix)) {
                self.i += 1;
            }
            if self.peek(0) != Some('_') {
                break;
            }
        }
        if radix < 10 && self.peek(0).is_some_and(|c| c.is_ascii_digit()) {
            return Err(syntax(format!("invalid digit in {kind} literal")));
        }
        self.end_of_number(kind)?;
        let digits = self.text(start);
        let int = radix_to_decimal(&digits, radix).ok_or_else(|| {
            syntax("Exceeds the limit (4300 digits) for integer string conversion")
        })?;
        self.toks.push(Tok::Int(int));
        Ok(())
    }

    fn string(&mut self, prefix: &str) -> Result<(), PyErr> {
        let lower = prefix.to_ascii_lowercase();
        let raw = lower.contains('r');
        let bytes = lower.contains('b');
        let Some(quote) = self.peek(0) else {
            return Err(syntax("unterminated string literal"));
        };
        let triple = self.peek(1) == Some(quote) && self.peek(2) == Some(quote);
        let qlen = if triple { 3 } else { 1 };
        self.i += qlen;
        let start = self.i;
        let mut end_run = 0;
        let body_end = loop {
            let Some(c) = self.peek(0) else {
                return Err(syntax("unterminated string literal"));
            };
            self.i += 1;
            if c == '\n' && !triple {
                return Err(syntax("unterminated string literal"));
            }
            if c == quote {
                end_run += 1;
                if end_run == qlen {
                    break self.i - qlen;
                }
                continue;
            }
            end_run = 0;
            if c == '\\' {
                if self.peek(0).is_none() {
                    return Err(syntax("unterminated string literal"));
                }
                self.i += 1;
            }
        };
        let body = &self.s[start..body_end];
        let tok = if bytes {
            if body.iter().any(|c| !c.is_ascii()) {
                return Err(syntax("bytes can only contain ASCII literal characters"));
            }
            let value = if raw {
                body.iter().map(|c| *c as u8).collect()
            } else {
                decode_bytes(body)?
            };
            Tok::Bytes(value)
        } else {
            let text = if raw {
                body.iter().collect()
            } else {
                decode_str(body)?
            };
            Tok::Str {
                text,
                u: prefix.starts_with('u'),
            }
        };
        self.toks.push(tok);
        Ok(())
    }
}

fn radix_to_decimal(digits: &str, radix: u32) -> Option<PyInt> {
    const BASE: u64 = 1_000_000_000;
    let digits = digits.trim_start_matches('0');
    let bits_per_digit = match radix {
        16 => 4,
        8 => 3,
        _ => 1,
    };
    // 2**14300 already has more than 4300 decimal digits.
    if digits.len() * bits_per_digit > 14_300 {
        return None;
    }
    let mut limbs: Vec<u64> = vec![0];
    for c in digits.chars() {
        let mut carry = u64::from(c.to_digit(radix)?);
        for limb in &mut limbs {
            let v = *limb * u64::from(radix) + carry;
            *limb = v % BASE;
            carry = v / BASE;
        }
        if carry > 0 {
            limbs.push(carry);
        }
    }
    let mut text = String::new();
    for (k, limb) in limbs.iter().rev().enumerate() {
        if k == 0 {
            text.push_str(&limb.to_string());
        } else {
            text.push_str(&format!("{limb:09}"));
        }
    }
    if text.len() > MAX_INT_DIGITS {
        return None;
    }
    PyInt::from_decimal(&text)
}

fn hex_escape(body: &[char], i: &mut usize, n: usize) -> Result<u32, PyErr> {
    let bad = || syntax("(unicode error) truncated escape");
    let digits = body.get(*i..*i + n).ok_or_else(bad)?;
    let mut v = 0u32;
    for c in digits {
        v = v * 16 + c.to_digit(16).ok_or_else(bad)?;
    }
    *i += n;
    Ok(v)
}

fn octal_escape(body: &[char], i: &mut usize) -> u32 {
    let mut v = 0u32;
    let mut n = 0;
    while n < 3 {
        let Some(d) = body.get(*i).and_then(|c| c.to_digit(8)) else {
            break;
        };
        v = v * 8 + d;
        *i += 1;
        n += 1;
    }
    v
}

fn simple_escape(c: char) -> Option<u32> {
    Some(match c {
        '\\' => 0x5c,
        '\'' => 0x27,
        '"' => 0x22,
        'a' => 0x07,
        'b' => 0x08,
        'f' => 0x0c,
        'n' => 0x0a,
        'r' => 0x0d,
        't' => 0x09,
        'v' => 0x0b,
        _ => return None,
    })
}

fn decode_str(body: &[char]) -> Result<String, PyErr> {
    let mut out = String::with_capacity(body.len());
    let mut i = 0;
    while i < body.len() {
        let c = body[i];
        i += 1;
        if c != '\\' {
            out.push(c);
            continue;
        }
        let Some(&e) = body.get(i) else {
            break;
        };
        i += 1;
        let code = match e {
            '\n' => continue,
            '0'..='7' => {
                i -= 1;
                octal_escape(body, &mut i)
            }
            'x' => hex_escape(body, &mut i, 2)?,
            'u' => hex_escape(body, &mut i, 4)?,
            'U' => hex_escape(body, &mut i, 8)?,
            'N' => return Err(syntax("(unicode error) \\N escapes are not supported")),
            other => match simple_escape(other) {
                Some(code) => code,
                None => {
                    out.push('\\');
                    out.push(other);
                    continue;
                }
            },
        };
        if code > 0x10FFFF {
            return Err(syntax("(unicode error) illegal Unicode character"));
        }
        // Lone surrogates cannot live in a Rust string; they become U+FFFD.
        out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
    }
    Ok(out)
}

fn decode_bytes(body: &[char]) -> Result<Vec<u8>, PyErr> {
    let mut out = Vec::with_capacity(body.len());
    let mut i = 0;
    while i < body.len() {
        let c = body[i];
        i += 1;
        if c != '\\' {
            out.push(c as u8);
            continue;
        }
        let Some(&e) = body.get(i) else {
            break;
        };
        i += 1;
        let code = match e {
            '\n' => continue,
            '0'..='7' => {
                i -= 1;
                octal_escape(body, &mut i) & 0xff
            }
            'x' => hex_escape(body, &mut i, 2)?,
            other => match simple_escape(other) {
                Some(code) => code,
                None => {
                    out.push(b'\\');
                    out.push(other as u8);
                    continue;
                }
            },
        };
        out.push(code as u8);
    }
    Ok(out)
}
