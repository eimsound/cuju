//! Minimal RFC 8259 JSON validator (zero external dependencies).

pub(super) struct JsonParser<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> JsonParser<'a> {
    pub(super) fn validate(input: &'a str) -> Result<(), String> {
        let mut parser = Self {
            bytes: input.as_bytes(),
            position: 0,
        };
        parser.skip_ws();
        parser.parse_value()?;
        parser.skip_ws();
        if parser.position != parser.bytes.len() {
            return Err(format!("trailing bytes at offset {}", parser.position));
        }
        Ok(())
    }

    fn skip_ws(&mut self) {
        while self.position < self.bytes.len()
            && matches!(self.bytes[self.position], b' ' | b'\n' | b'\r' | b'\t')
        {
            self.position += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.position).copied()
    }

    fn parse_value(&mut self) -> Result<(), String> {
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.parse_object(),
            Some(b'[') => self.parse_array(),
            Some(b'"') => self.parse_string(),
            Some(b't') => self.expect_literal(b"true"),
            Some(b'f') => self.expect_literal(b"false"),
            Some(b'n') => self.expect_literal(b"null"),
            Some(b'-' | b'0'..=b'9') => self.parse_number(),
            other => Err(format!("unexpected byte {other:?} at {}", self.position)),
        }
    }

    fn expect_literal(&mut self, literal: &[u8]) -> Result<(), String> {
        if self.bytes[self.position..].starts_with(literal) {
            self.position += literal.len();
            Ok(())
        } else {
            Err(format!("expected literal at {}", self.position))
        }
    }

    fn parse_object(&mut self) -> Result<(), String> {
        self.position += 1; // '{'
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.position += 1;
            return Ok(());
        }
        loop {
            self.skip_ws();
            self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(format!("expected ':' at {}", self.position));
            }
            self.position += 1;
            self.parse_value()?;
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.position += 1,
                Some(b'}') => {
                    self.position += 1;
                    return Ok(());
                }
                other => {
                    return Err(format!(
                        "expected ',' or '}}' at {}, got {other:?}",
                        self.position
                    ));
                }
            }
        }
    }

    fn parse_array(&mut self) -> Result<(), String> {
        self.position += 1; // '['
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.position += 1;
            return Ok(());
        }
        loop {
            self.parse_value()?;
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.position += 1,
                Some(b']') => {
                    self.position += 1;
                    return Ok(());
                }
                other => {
                    return Err(format!(
                        "expected ',' or ']' at {}, got {other:?}",
                        self.position
                    ));
                }
            }
        }
    }

    fn parse_string(&mut self) -> Result<(), String> {
        if self.peek() != Some(b'"') {
            return Err(format!("expected '\"' at {}", self.position));
        }
        self.position += 1;
        while self.position < self.bytes.len() {
            let byte = self.bytes[self.position];
            self.position += 1;
            match byte {
                b'"' => return Ok(()),
                b'\\' => {
                    if self.position >= self.bytes.len() {
                        return Err(String::from("unterminated escape"));
                    }
                    let escape = self.bytes[self.position];
                    self.position += 1;
                    match escape {
                        b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => {}
                        b'u' => {
                            if self.position + 4 > self.bytes.len() {
                                return Err(String::from("short \\u escape"));
                            }
                            for &hex_byte in &self.bytes[self.position..self.position + 4] {
                                if !hex_byte.is_ascii_hexdigit() {
                                    return Err(format!(
                                        "bad hex digit in \\u at {}",
                                        self.position
                                    ));
                                }
                            }
                            self.position += 4;
                        }
                        _ => {
                            return Err(format!(
                                "invalid escape '\\{}' at {}",
                                escape as char, self.position
                            ));
                        }
                    }
                }
                0x00..=0x1F => {
                    return Err(format!(
                        "unescaped control byte 0x{byte:02x} at {}",
                        self.position - 1
                    ));
                }
                _ => {}
            }
        }
        Err(String::from("unterminated string"))
    }

    fn parse_number(&mut self) -> Result<(), String> {
        if self.peek() == Some(b'-') {
            self.position += 1;
        }
        match self.peek() {
            Some(b'0') => self.position += 1,
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.position += 1;
                }
            }
            _ => return Err(format!("invalid number at {}", self.position)),
        }
        if self.peek() == Some(b'.') {
            self.position += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(format!("missing fractional digits at {}", self.position));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.position += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.position += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.position += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(format!("missing exponent digits at {}", self.position));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.position += 1;
            }
        }
        Ok(())
    }
}
