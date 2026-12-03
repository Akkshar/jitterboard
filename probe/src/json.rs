//! Just enough JSON writing for the result file (no serde needed).

pub enum J {
    Null,
    Bool(bool),
    Num(f64),
    Int(i64),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(&'static str, J)>),
}

impl J {
    pub fn str(s: impl Into<String>) -> J {
        J::Str(s.into())
    }

    pub fn opt_str(s: Option<impl Into<String>>) -> J {
        s.map_or(J::Null, |s| J::Str(s.into()))
    }

    pub fn opt_num(v: Option<f64>) -> J {
        v.map_or(J::Null, J::Num)
    }

    pub fn render(&self) -> String {
        let mut s = String::new();
        self.write(&mut s, 0);
        s.push('\n');
        s
    }

    fn write(&self, out: &mut String, depth: usize) {
        let pad = |out: &mut String, d: usize| {
            out.push('\n');
            for _ in 0..d {
                out.push_str("  ");
            }
        };
        match self {
            J::Null => out.push_str("null"),
            J::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            J::Int(i) => out.push_str(&i.to_string()),
            J::Num(f) => {
                if f.is_finite() {
                    // Trim to 3 decimals; integers print without a fraction.
                    let r = (f * 1000.0).round() / 1000.0;
                    if r.fract() == 0.0 && r.abs() < 1e15 {
                        out.push_str(&format!("{}", r as i64));
                    } else {
                        out.push_str(&format!("{r}"));
                    }
                } else {
                    out.push_str("null");
                }
            }
            J::Str(s) => escape(out, s),
            J::Arr(items) => {
                // Short arrays of scalars stay on one line (histogram pairs).
                let flat = items.iter().all(|i| matches!(i, J::Int(_) | J::Num(_) | J::Str(_) | J::Null | J::Bool(_)));
                out.push('[');
                for (k, item) in items.iter().enumerate() {
                    if k > 0 {
                        out.push(',');
                        if flat {
                            out.push(' ');
                        }
                    }
                    if !flat {
                        pad(out, depth + 1);
                    }
                    item.write(out, depth + 1);
                }
                if !flat && !items.is_empty() {
                    pad(out, depth);
                }
                out.push(']');
            }
            J::Obj(fields) => {
                out.push('{');
                for (k, (name, v)) in fields.iter().enumerate() {
                    if k > 0 {
                        out.push(',');
                    }
                    pad(out, depth + 1);
                    escape(out, name);
                    out.push_str(": ");
                    v.write(out, depth + 1);
                }
                if !fields.is_empty() {
                    pad(out, depth);
                }
                out.push('}');
            }
        }
    }
}

fn escape(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_nested() {
        let j = J::Obj(vec![
            ("a", J::Int(1)),
            ("b", J::Arr(vec![J::Int(2), J::Int(3)])),
            ("c", J::str("x\"y\n")),
            ("d", J::Num(1.23456)),
            ("e", J::Null),
        ]);
        assert_eq!(
            j.render(),
            "{\n  \"a\": 1,\n  \"b\": [2, 3],\n  \"c\": \"x\\\"y\\n\",\n  \"d\": 1.235,\n  \"e\": null\n}\n"
        );
    }
}
