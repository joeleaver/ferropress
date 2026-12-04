//! A JSON text's canonical spelling, for telling whether two fences hold the same
//! block: whitespace dropped, object keys sorted, strings spelled one way. Unlike a
//! parse into [`serde_json::Value`], it keeps numbers exactly as written and refuses
//! an object with a key twice, so two texts are only alike when no digit and no key
//! of either is lost on the way into a block.

/// `text` in canonical form, or `None` when it isn't JSON, or has a duplicate key.
pub(super) fn canonical(text: &str) -> Option<String> {
    let mut p = Parser {
        s: text.as_bytes(),
        text,
        at: 0,
        depth: 0,
    };
    let mut out = String::with_capacity(text.len());
    p.value(&mut out)?;
    p.ws();
    (p.at == p.s.len()).then_some(out)
}

/// The deepest nesting read; past it the text is not called canonical (the fence is
/// then refused), so a hostile fence can't exhaust the stack.
const MAX_DEPTH: usize = 128;

struct Parser<'a> {
    s: &'a [u8],
    text: &'a str,
    at: usize,
    depth: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while matches!(self.s.get(self.at), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn eat(&mut self, b: u8) -> bool {
        self.ws();
        let hit = self.s.get(self.at) == Some(&b);
        if hit {
            self.at += 1;
        }
        hit
    }

    fn value(&mut self, out: &mut String) -> Option<()> {
        self.ws();
        match *self.s.get(self.at)? {
            b'{' => self.nested(out, Self::object),
            b'[' => self.nested(out, Self::array),
            b'"' => {
                let s = self.string()?;
                out.push_str(&serde_json::to_string(&s).ok()?);
                Some(())
            }
            b't' => self.literal("true", out),
            b'f' => self.literal("false", out),
            b'n' => self.literal("null", out),
            _ => self.number(out),
        }
    }

    fn nested(
        &mut self,
        out: &mut String,
        f: fn(&mut Self, &mut String) -> Option<()>,
    ) -> Option<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return None;
        }
        self.at += 1;
        let r = f(self, out);
        self.depth -= 1;
        r
    }

    fn object(&mut self, out: &mut String) -> Option<()> {
        let mut members: Vec<(String, String)> = Vec::new();
        if !self.eat(b'}') {
            loop {
                self.ws();
                let key = self.string()?;
                if !self.eat(b':') {
                    return None;
                }
                let mut value = String::new();
                self.value(&mut value)?;
                members.push((key, value));
                if self.eat(b'}') {
                    break;
                }
                if !self.eat(b',') {
                    return None;
                }
            }
        }
        members.sort_by(|a, b| a.0.cmp(&b.0));
        if members.windows(2).any(|w| w[0].0 == w[1].0) {
            return None;
        }
        out.push('{');
        for (i, (key, value)) in members.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&serde_json::to_string(key).ok()?);
            out.push(':');
            out.push_str(value);
        }
        out.push('}');
        Some(())
    }

    fn array(&mut self, out: &mut String) -> Option<()> {
        out.push('[');
        if !self.eat(b']') {
            let mut first = true;
            loop {
                if !first {
                    out.push(',');
                }
                first = false;
                self.value(out)?;
                if self.eat(b']') {
                    break;
                }
                if !self.eat(b',') {
                    return None;
                }
            }
        }
        out.push(']');
        Some(())
    }

    /// A string token, decoded (escapes resolved) by serde_json itself.
    fn string(&mut self) -> Option<String> {
        if self.s.get(self.at) != Some(&b'"') {
            return None;
        }
        let start = self.at;
        self.at += 1;
        loop {
            match *self.s.get(self.at)? {
                b'"' => break,
                b'\\' => self.at += 2,
                _ => self.at += 1,
            }
        }
        self.at += 1;
        serde_json::from_str(self.text.get(start..self.at)?).ok()
    }

    fn literal(&mut self, word: &str, out: &mut String) -> Option<()> {
        let end = self.at + word.len();
        (self.s.get(self.at..end)? == word.as_bytes()).then_some(())?;
        self.at = end;
        out.push_str(word);
        Some(())
    }

    /// A number token, checked against JSON's grammar and kept as written.
    fn number(&mut self, out: &mut String) -> Option<()> {
        let start = self.at;
        let digits = |p: &mut Self| {
            let from = p.at;
            while p.s.get(p.at).is_some_and(u8::is_ascii_digit) {
                p.at += 1;
            }
            p.at > from
        };
        if self.s.get(self.at) == Some(&b'-') {
            self.at += 1;
        }
        if self.s.get(self.at) == Some(&b'0') {
            self.at += 1;
        } else if !digits(self) {
            return None;
        }
        if self.s.get(self.at) == Some(&b'.') {
            self.at += 1;
            digits(self).then_some(())?;
        }
        if matches!(self.s.get(self.at), Some(b'e' | b'E')) {
            self.at += 1;
            if matches!(self.s.get(self.at), Some(b'+' | b'-')) {
                self.at += 1;
            }
            digits(self).then_some(())?;
        }
        out.push_str(self.text.get(start..self.at)?);
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::canonical;

    #[test]
    fn spacing_key_order_and_escapes_are_one_spelling() {
        assert_eq!(
            canonical("{ \"b\" : [1, {\"y\":null,\"x\":true}],\n \"a\": \"\\u00e9\" }").as_deref(),
            Some("{\"a\":\"é\",\"b\":[1,{\"x\":true,\"y\":null}]}")
        );
    }

    #[test]
    fn numbers_stay_as_written() {
        for n in [
            "12345678901234567890123",
            "0.10000000000000000000001",
            "-0",
            "1e2",
            "1.0",
        ] {
            assert_eq!(canonical(n).as_deref(), Some(n));
        }
    }

    #[test]
    fn duplicate_keys_and_bad_json_are_refused() {
        for bad in [
            "{\"a\":1,\"a\":2}",
            "{\"d\":{\"k\":1,\"k\":2}}",
            "{\"a\":1} x",
            "",
            "01",
            "1.",
            "{\"a\" 1}",
            "[1,]",
            "\"open",
            "tru",
            "\"\\ud800\"",
            "\"\\q\"",
        ] {
            assert_eq!(canonical(bad), None, "{bad}");
        }
        assert_eq!(canonical(&"[".repeat(200)), None);
    }
}
