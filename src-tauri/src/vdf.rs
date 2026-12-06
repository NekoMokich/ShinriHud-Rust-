use serde_json::{Map, Value};

/// Minimal VDF (Valve KeyValues) parser. Keys are lowercased to match the
/// behaviour of the `vdf-extra` package used by the Electron build.
pub fn parse(input: &str) -> Option<Value> {
    let mut parser = Parser {
        chars: input.chars().collect(),
        pos: 0,
    };
    let value = parser.parse_object(false)?;
    Some(value)
}

pub fn find_string<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    match value {
        Value::Object(map) => {
            if let Some(found) = map.get(key) {
                if let Some(text) = found.as_str() {
                    return Some(text);
                }
            }
            for child in map.values() {
                if let Some(found) = find_string(child, key) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(items) => items.iter().find_map(|item| find_string(item, key)),
        _ => None,
    }
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn advance(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += 1;
        Some(ch)
    }

    fn skip_space(&mut self) {
        loop {
            match self.peek() {
                Some(ch) if ch.is_whitespace() => {
                    self.pos += 1;
                }
                Some('/') if self.chars.get(self.pos + 1) == Some(&'/') => {
                    self.pos += 2;
                    while let Some(ch) = self.peek() {
                        self.pos += 1;
                        if ch == '\n' {
                            break;
                        }
                    }
                }
                _ => break,
            }
        }
    }

    fn parse_object(&mut self, nested: bool) -> Option<Value> {
        let mut map = Map::new();
        loop {
            self.skip_space();
            let ch = self.peek()?;
            if nested && ch == '}' {
                self.advance();
                break;
            }
            if ch == '}' && !nested {
                // Tolerate a stray closing brace at the top level.
                self.advance();
                continue;
            }
            let key = self.read_token()?;
            if key.is_empty() {
                continue;
            }
            self.skip_space();
            match self.peek() {
                Some('{') => {
                    self.advance();
                    let child = self.parse_object(true)?;
                    map.insert(key.to_lowercase(), child);
                }
                Some(_) => {
                    let value = self.read_token()?;
                    map.insert(key.to_lowercase(), Value::String(value));
                }
                None => break,
            }
        }
        Some(Value::Object(map))
    }

    fn read_token(&mut self) -> Option<String> {
        self.skip_space();
        let first = self.peek()?;
        if first == '"' {
            self.advance();
            let mut out = String::new();
            while let Some(ch) = self.advance() {
                match ch {
                    '"' => return Some(out),
                    '\\' => {
                        if let Some(next) = self.advance() {
                            out.push(match next {
                                'n' => '\n',
                                't' => '\t',
                                'r' => '\r',
                                other => other,
                            });
                        }
                    }
                    other => out.push(other),
                }
            }
            return Some(out);
        }
        let mut out = String::new();
        while let Some(ch) = self.peek() {
            if ch.is_whitespace() || ch == '{' || ch == '}' || ch == '"' {
                break;
            }
            out.push(ch);
            self.pos += 1;
        }
        Some(out)
    }
}
