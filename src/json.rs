//! Minimal iterative RFC 8259 JSON parser with zero external dependencies.
//!
//! Designed for untrusted API responses: enforces strict input, depth, token,
//! string, and container caps and avoids recursion and panicking paths.

const MAX_INPUT_BYTES: usize = 2 * 1024 * 1024;
const MAX_DEPTH: usize = 32;
const MAX_TOKENS: usize = 100_000;
const MAX_STRING_BYTES: usize = 64 * 1024;
const MAX_CONTAINER_ITEMS: usize = 4096;

/// Parsed JSON value.
#[derive(Clone, Debug, PartialEq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<JsonValue>),
    Object(Vec<(String, JsonValue)>),
}

impl JsonValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(n) => Some(*n),
            _ => None,
        }
    }

    /// Returns the number as `u64` if it is finite, non-negative, integral, and `<= u64::MAX`.
    pub fn as_u64(&self) -> Option<u64> {
        // 2^64 is exactly representable in IEEE-754 f64; u64::MAX rounds up to 2^64.
        const TWO_POW_64: f64 = 18_446_744_073_709_551_616.0;
        let n = self.as_f64()?;
        if !n.is_finite() || n < 0.0 || n.fract() != 0.0 || n >= TWO_POW_64 {
            return None;
        }
        Some(n as u64)
    }

    pub fn as_u32(&self) -> Option<u32> {
        u32::try_from(self.as_u64()?).ok()
    }

    pub fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            Self::Array(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&[(String, JsonValue)]> {
        match self {
            Self::Object(entries) => Some(entries.as_slice()),
            _ => None,
        }
    }

    /// Looks up `key` in a JSON object.
    ///
    /// Duplicate-key policy: **last matching key wins**.
    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        let entries = self.as_object()?;
        entries.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v)
    }
}

enum Frame {
    Array(Vec<JsonValue>),
    Object {
        entries: Vec<(String, JsonValue)>,
        pending_key: Option<String>,
    },
}

enum State {
    Value { allow_empty_array_close: bool },
    ObjectKey { allow_empty_close: bool },
    ObjectColon,
    AfterValue,
    Done,
}

struct Parser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    tokens: usize,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            tokens: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn advance(&mut self) {
        self.pos = self.pos.saturating_add(1);
    }

    fn count_token(&mut self) -> Result<(), &'static str> {
        let next = self.tokens.checked_add(1).ok_or("token limit exceeded")?;
        if next > MAX_TOKENS {
            return Err("token limit exceeded");
        }
        self.tokens = next;
        Ok(())
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                self.advance();
            } else {
                break;
            }
        }
    }

    fn expect_literal(&mut self, lit: &[u8]) -> Result<(), &'static str> {
        let end = self.pos.checked_add(lit.len()).ok_or("unexpected EOF")?;
        let slice = self.bytes.get(self.pos..end).ok_or("unexpected EOF")?;
        if slice != lit {
            return Err("invalid literal");
        }
        self.pos = end;
        Ok(())
    }

    fn parse_hex4(&mut self) -> Result<u16, &'static str> {
        let mut value: u16 = 0;
        for _ in 0..4 {
            let b = self.peek().ok_or("unterminated unicode escape")?;
            let digit = match b {
                b'0'..=b'9' => u16::from(b - b'0'),
                b'a'..=b'f' => u16::from(b - b'a' + 10),
                b'A'..=b'F' => u16::from(b - b'A' + 10),
                _ => return Err("invalid hex digit in unicode escape"),
            };
            value = (value << 4) | digit;
            self.advance();
        }
        Ok(value)
    }

    fn push_str_bounded(out: &mut String, piece: &str) -> Result<(), &'static str> {
        let new_len = out
            .len()
            .checked_add(piece.len())
            .ok_or("string exceeds maximum length")?;
        if new_len > MAX_STRING_BYTES {
            return Err("string exceeds maximum length");
        }
        out.push_str(piece);
        Ok(())
    }

    fn push_char_bounded(out: &mut String, ch: char) -> Result<(), &'static str> {
        let new_len = out
            .len()
            .checked_add(ch.len_utf8())
            .ok_or("string exceeds maximum length")?;
        if new_len > MAX_STRING_BYTES {
            return Err("string exceeds maximum length");
        }
        out.push(ch);
        Ok(())
    }

    fn parse_unicode_escape(&mut self) -> Result<char, &'static str> {
        let code = self.parse_hex4()?;
        if code == 0x0000 {
            return Err("null escape is not allowed");
        }
        if (0xDC00..=0xDFFF).contains(&code) {
            return Err("unexpected low surrogate");
        }
        if (0xD800..=0xDBFF).contains(&code) {
            if self.peek() != Some(b'\\') {
                return Err("missing low surrogate");
            }
            self.advance();
            if self.peek() != Some(b'u') {
                return Err("missing low surrogate");
            }
            self.advance();
            let low = self.parse_hex4()?;
            if !(0xDC00..=0xDFFF).contains(&low) {
                return Err("invalid low surrogate");
            }
            let high_bits = u32::from(code - 0xD800) << 10;
            let low_bits = u32::from(low - 0xDC00);
            let scalar = 0x10000 + high_bits + low_bits;
            return char::from_u32(scalar).ok_or("invalid surrogate pair");
        }
        char::from_u32(u32::from(code)).ok_or("invalid unicode scalar")
    }

    fn parse_string(&mut self) -> Result<String, &'static str> {
        if self.peek() != Some(b'"') {
            return Err("expected string");
        }
        self.advance();

        let mut out = String::new();
        let mut run_start = self.pos;

        while let Some(b) = self.peek() {
            if b < 0x20 {
                return Err("unescaped control character in string");
            }
            if b == b'"' {
                if run_start < self.pos {
                    let piece = self
                        .src
                        .get(run_start..self.pos)
                        .ok_or("invalid UTF-8 boundary")?;
                    Self::push_str_bounded(&mut out, piece)?;
                }
                self.advance();
                return Ok(out);
            }
            if b == b'\\' {
                if run_start < self.pos {
                    let piece = self
                        .src
                        .get(run_start..self.pos)
                        .ok_or("invalid UTF-8 boundary")?;
                    Self::push_str_bounded(&mut out, piece)?;
                }
                self.advance();
                let esc = self.peek().ok_or("unterminated escape sequence")?;
                self.advance();
                let ch = match esc {
                    b'"' => '"',
                    b'\\' => '\\',
                    b'/' => '/',
                    b'b' => '\u{0008}',
                    b'f' => '\u{000C}',
                    b'n' => '\n',
                    b'r' => '\r',
                    b't' => '\t',
                    b'u' => self.parse_unicode_escape()?,
                    _ => return Err("invalid escape sequence"),
                };
                Self::push_char_bounded(&mut out, ch)?;
                run_start = self.pos;
            } else {
                self.advance();
            }
        }

        Err("unterminated string")
    }

    fn parse_number(&mut self) -> Result<f64, &'static str> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.advance();
        }

        match self.peek() {
            Some(b'0') => {
                self.advance();
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err("leading zero in number");
                }
            }
            Some(b'1'..=b'9') => {
                self.advance();
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.advance();
                }
            }
            _ => return Err("invalid number"),
        }

        if self.peek() == Some(b'.') {
            self.advance();
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err("missing fractional digits");
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.advance();
            }
        }

        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.advance();
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.advance();
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err("missing exponent digits");
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.advance();
            }
        }

        let num_str = self
            .src
            .get(start..self.pos)
            .ok_or("invalid number slice")?;
        let val = num_str.parse::<f64>().map_err(|_| "invalid number")?;
        if !val.is_finite() {
            return Err("non-finite number");
        }
        Ok(val)
    }
}

fn finish_value(
    value: JsonValue,
    stack: &mut [Frame],
    root: &mut Option<JsonValue>,
    state: &mut State,
) -> Result<(), &'static str> {
    match stack.last_mut() {
        None => {
            *root = Some(value);
            *state = State::Done;
            Ok(())
        }
        Some(Frame::Array(items)) => {
            if items.len() >= MAX_CONTAINER_ITEMS {
                return Err("array exceeds maximum item count");
            }
            items.push(value);
            *state = State::AfterValue;
            Ok(())
        }
        Some(Frame::Object {
            entries,
            pending_key,
        }) => {
            let key = pending_key.take().ok_or("missing object key")?;
            if entries.len() >= MAX_CONTAINER_ITEMS {
                return Err("object exceeds maximum item count");
            }
            entries.push((key, value));
            *state = State::AfterValue;
            Ok(())
        }
    }
}

/// Parses strict RFC 8259 UTF-8 JSON bytes into a [`JsonValue`] iteratively.
pub fn parse_json(input: &[u8]) -> Result<JsonValue, &'static str> {
    if input.len() > MAX_INPUT_BYTES {
        return Err("input exceeds maximum size");
    }
    let src = std::str::from_utf8(input).map_err(|_| "invalid UTF-8")?;

    let mut parser = Parser::new(src);
    let mut stack: Vec<Frame> = Vec::new();
    let mut root: Option<JsonValue> = None;
    let mut state = State::Value {
        allow_empty_array_close: false,
    };

    loop {
        parser.skip_ws();
        match state {
            State::Value {
                allow_empty_array_close,
            } => {
                let b = parser.peek().ok_or("unexpected EOF expecting value")?;
                match b {
                    b']' if allow_empty_array_close => {
                        parser.count_token()?;
                        parser.advance();
                        match stack.pop() {
                            Some(Frame::Array(items)) => {
                                finish_value(
                                    JsonValue::Array(items),
                                    &mut stack,
                                    &mut root,
                                    &mut state,
                                )?;
                            }
                            _ => return Err("unexpected closing bracket"),
                        }
                    }
                    b'[' => {
                        parser.count_token()?;
                        if stack.len() >= MAX_DEPTH {
                            return Err("maximum nesting depth exceeded");
                        }
                        parser.advance();
                        stack.push(Frame::Array(Vec::new()));
                        state = State::Value {
                            allow_empty_array_close: true,
                        };
                    }
                    b'{' => {
                        parser.count_token()?;
                        if stack.len() >= MAX_DEPTH {
                            return Err("maximum nesting depth exceeded");
                        }
                        parser.advance();
                        stack.push(Frame::Object {
                            entries: Vec::new(),
                            pending_key: None,
                        });
                        state = State::ObjectKey {
                            allow_empty_close: true,
                        };
                    }
                    b'"' => {
                        parser.count_token()?;
                        let s = parser.parse_string()?;
                        finish_value(JsonValue::String(s), &mut stack, &mut root, &mut state)?;
                    }
                    b't' => {
                        parser.count_token()?;
                        parser.expect_literal(b"true")?;
                        finish_value(JsonValue::Bool(true), &mut stack, &mut root, &mut state)?;
                    }
                    b'f' => {
                        parser.count_token()?;
                        parser.expect_literal(b"false")?;
                        finish_value(JsonValue::Bool(false), &mut stack, &mut root, &mut state)?;
                    }
                    b'n' => {
                        parser.count_token()?;
                        parser.expect_literal(b"null")?;
                        finish_value(JsonValue::Null, &mut stack, &mut root, &mut state)?;
                    }
                    b'-' | b'0'..=b'9' => {
                        parser.count_token()?;
                        let n = parser.parse_number()?;
                        finish_value(JsonValue::Number(n), &mut stack, &mut root, &mut state)?;
                    }
                    _ => return Err("unexpected token expecting value"),
                }
            }
            State::ObjectKey { allow_empty_close } => {
                let b = parser.peek().ok_or("unexpected EOF expecting object key")?;
                match b {
                    b'}' if allow_empty_close => {
                        parser.count_token()?;
                        parser.advance();
                        match stack.pop() {
                            Some(Frame::Object {
                                entries,
                                pending_key: None,
                            }) => {
                                finish_value(
                                    JsonValue::Object(entries),
                                    &mut stack,
                                    &mut root,
                                    &mut state,
                                )?;
                            }
                            _ => return Err("unexpected closing brace"),
                        }
                    }
                    b'"' => {
                        parser.count_token()?;
                        let key = parser.parse_string()?;
                        match stack.last_mut() {
                            Some(Frame::Object { pending_key, .. }) => {
                                *pending_key = Some(key);
                            }
                            _ => return Err("unexpected object key"),
                        }
                        state = State::ObjectColon;
                    }
                    _ => return Err("expected object key"),
                }
            }
            State::ObjectColon => {
                if parser.peek() != Some(b':') {
                    return Err("expected colon after object key");
                }
                parser.count_token()?;
                parser.advance();
                state = State::Value {
                    allow_empty_array_close: false,
                };
            }
            State::AfterValue => {
                let b = parser.peek().ok_or("unexpected EOF in container")?;
                match stack.last() {
                    Some(Frame::Array(_)) => match b {
                        b',' => {
                            parser.count_token()?;
                            parser.advance();
                            state = State::Value {
                                allow_empty_array_close: false,
                            };
                        }
                        b']' => {
                            parser.count_token()?;
                            parser.advance();
                            match stack.pop() {
                                Some(Frame::Array(items)) => {
                                    finish_value(
                                        JsonValue::Array(items),
                                        &mut stack,
                                        &mut root,
                                        &mut state,
                                    )?;
                                }
                                _ => return Err("unexpected closing bracket"),
                            }
                        }
                        _ => return Err("expected comma or closing bracket"),
                    },
                    Some(Frame::Object { .. }) => match b {
                        b',' => {
                            parser.count_token()?;
                            parser.advance();
                            state = State::ObjectKey {
                                allow_empty_close: false,
                            };
                        }
                        b'}' => {
                            parser.count_token()?;
                            parser.advance();
                            match stack.pop() {
                                Some(Frame::Object {
                                    entries,
                                    pending_key: None,
                                }) => {
                                    finish_value(
                                        JsonValue::Object(entries),
                                        &mut stack,
                                        &mut root,
                                        &mut state,
                                    )?;
                                }
                                _ => return Err("unexpected closing brace"),
                            }
                        }
                        _ => return Err("expected comma or closing brace"),
                    },
                    None => return Err("internal parser state error"),
                }
            }
            State::Done => {
                if parser.peek().is_some() {
                    return Err("trailing data after JSON value");
                }
                return root.ok_or("empty JSON input");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_object_array_scalars_and_escapes() {
        let raw = br#"{
            "str": "hello\nworld\t\"\\\/\b\f",
            "num": -12.5e+2,
            "int": 42,
            "zero": 0,
            "flag": true,
            "off": false,
            "empty": null,
            "arr": [1, [], {}, "x"],
            "dup": 1,
            "dup": 2
        }"#;
        let val = parse_json(raw).expect("valid json");
        assert_eq!(
            val.get("str").and_then(JsonValue::as_str),
            Some("hello\nworld\t\"\\/\u{0008}\u{000C}")
        );
        assert_eq!(val.get("num").and_then(JsonValue::as_f64), Some(-1250.0));
        assert_eq!(val.get("int").and_then(JsonValue::as_u64), Some(42));
        assert_eq!(val.get("int").and_then(JsonValue::as_u32), Some(42));
        assert_eq!(val.get("zero").and_then(JsonValue::as_u64), Some(0));
        assert_eq!(val.get("flag").and_then(JsonValue::as_bool), Some(true));
        assert_eq!(val.get("off").and_then(JsonValue::as_bool), Some(false));
        assert_eq!(val.get("empty"), Some(&JsonValue::Null));
        assert_eq!(
            val.get("arr")
                .and_then(JsonValue::as_array)
                .map(|a| a.len()),
            Some(4)
        );
        // Duplicate-key policy: last matching key wins.
        assert_eq!(val.get("dup").and_then(JsonValue::as_u64), Some(2));
    }

    #[test]
    fn parses_surrogate_pair_emoji() {
        let val = parse_json(br#""\uD83D\uDE00""#).expect("valid surrogate pair");
        assert_eq!(val.as_str(), Some("😀"));
    }

    #[test]
    fn depth_32_accepted_depth_33_rejected() {
        let ok_bytes = format!("{}1{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
        assert!(parse_json(ok_bytes.as_bytes()).is_ok());

        let too_deep = format!(
            "{}1{}",
            "[".repeat(MAX_DEPTH + 1),
            "]".repeat(MAX_DEPTH + 1)
        );
        assert!(parse_json(too_deep.as_bytes()).is_err());

        let obj_ok = format!("{}1{}", r#"{"a":"#.repeat(MAX_DEPTH), "}".repeat(MAX_DEPTH));
        assert!(parse_json(obj_ok.as_bytes()).is_ok());

        let obj_deep = format!(
            "{}1{}",
            r#"{"a":"#.repeat(MAX_DEPTH + 1),
            "}".repeat(MAX_DEPTH + 1)
        );
        assert!(parse_json(obj_deep.as_bytes()).is_err());
    }

    #[test]
    fn rejects_invalid_escapes_and_surrogates() {
        for bad in [
            br#""\uD800""#.as_slice(),
            br#""\uDC00""#.as_slice(),
            br#""\uD83Dabc""#.as_slice(),
            br#""\uD83D\u0041""#.as_slice(),
            br#""\uD83D\uD83D""#.as_slice(),
            br#""\u0000""#.as_slice(),
            br#""\u123""#.as_slice(),
            br#""\x20""#.as_slice(),
            b"\"raw\nctrl\"".as_slice(),
            b"\"raw\0ctrl\"".as_slice(),
        ] {
            assert!(parse_json(bad).is_err(), "expected error for {bad:?}");
        }
    }

    #[test]
    fn rejects_invalid_utf8_trailing_garbage_comments_and_commas() {
        for bad in [
            &[b'"', 0xFF, b'"'][..],
            b"1 2".as_slice(),
            b"true false".as_slice(),
            b"[1,]".as_slice(),
            br#"{"a":1,}"#.as_slice(),
            b"/*c*/1".as_slice(),
            b"//c\n1".as_slice(),
            b"".as_slice(),
            b"   ".as_slice(),
        ] {
            assert!(parse_json(bad).is_err(), "expected error for {bad:?}");
        }
    }

    #[test]
    fn rejects_invalid_numbers() {
        for bad in [
            b"01".as_slice(),
            b"-01".as_slice(),
            b"+1".as_slice(),
            b"1.".as_slice(),
            b".5".as_slice(),
            b"1e".as_slice(),
            b"1e+".as_slice(),
            b"NaN".as_slice(),
            b"Infinity".as_slice(),
            b"-Infinity".as_slice(),
            b"1e309".as_slice(),
        ] {
            assert!(parse_json(bad).is_err(), "expected error for {bad:?}");
        }
    }

    #[test]
    fn as_u64_rejects_negative_fractional_and_two_pow_64() {
        assert_eq!(JsonValue::Number(-1.0).as_u64(), None);
        assert_eq!(JsonValue::Number(1.5).as_u64(), None);
        assert_eq!(JsonValue::Number(f64::NAN).as_u64(), None);
        assert_eq!(JsonValue::Number(f64::INFINITY).as_u64(), None);
        assert_eq!(
            JsonValue::Number(18_446_744_073_709_551_616.0).as_u64(),
            None
        );
    }

    #[test]
    fn enforces_input_string_container_and_token_limits() {
        let too_big = vec![b' '; MAX_INPUT_BYTES + 1];
        assert!(parse_json(&too_big).is_err());

        let long_str = format!("\"{}\"", "a".repeat(MAX_STRING_BYTES + 1));
        assert!(parse_json(long_str.as_bytes()).is_err());

        let mut many_items = String::from("[");
        for i in 0..=MAX_CONTAINER_ITEMS {
            if i > 0 {
                many_items.push(',');
            }
            many_items.push('0');
        }
        many_items.push(']');
        assert!(parse_json(many_items.as_bytes()).is_err());

        // 26 nested arrays of 2000 numbers exceed MAX_TOKENS without hitting MAX_CONTAINER_ITEMS.
        let mut many_tokens = String::from("[");
        for g in 0..26 {
            if g > 0 {
                many_tokens.push(',');
            }
            many_tokens.push('[');
            for i in 0..2000 {
                if i > 0 {
                    many_tokens.push(',');
                }
                many_tokens.push('0');
            }
            many_tokens.push(']');
        }
        many_tokens.push(']');
        assert!(many_tokens.len() < MAX_INPUT_BYTES);
        assert!(parse_json(many_tokens.as_bytes()).is_err());
    }
}
