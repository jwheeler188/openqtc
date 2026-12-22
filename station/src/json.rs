//! Just enough to write JSON.
use std::fmt::Write;

#[derive(Clone, Debug, PartialEq)]
pub enum J {
    Null,
    B(bool),
    N(f64),
    S(String),
    A(Vec<J>),
    O(Vec<(&'static str, J)>),
}

impl J {
    pub fn text(&self) -> String {
        let mut o = String::new();
        self.put(&mut o);
        o
    }
    fn put(&self, o: &mut String) {
        match self {
            J::B(b) => write!(o, "{b}").unwrap(),
            J::N(n) if n.is_finite() => write!(o, "{n}").unwrap(),
            J::Null | J::N(_) => o.push_str("null"),
            J::S(s) => {
                o.push('"');
                for c in s.chars() {
                    match c {
                        '"' | '\\' => o.extend(['\\', c]),
                        c if (c as u32) < 32 || c == '\u{2028}' || c == '\u{2029}' => write!(o, "\\u{:04x}", c as u32).unwrap(),
                        c => o.push(c),
                    }
                }
                o.push('"');
            }
            J::A(v) => {
                o.push('[');
                for (i, x) in v.iter().enumerate() {
                    if i > 0 {
                        o.push(',');
                    }
                    x.put(o);
                }
                o.push(']');
            }
            J::O(v) => {
                o.push('{');
                for (i, (k, x)) in v.iter().enumerate() {
                    if i > 0 {
                        o.push(',');
                    }
                    write!(o, "\"{k}\":").unwrap();
                    x.put(o);
                }
                o.push('}');
            }
        }
    }
}
impl From<&str> for J {
    fn from(s: &str) -> J {
        J::S(s.into())
    }
}
impl From<String> for J {
    fn from(s: String) -> J {
        J::S(s)
    }
}
impl From<f64> for J {
    fn from(n: f64) -> J {
        J::N(n)
    }
}
impl From<u64> for J {
    fn from(n: u64) -> J {
        J::N(n as f64)
    }
}
impl From<bool> for J {
    fn from(b: bool) -> J {
        J::B(b)
    }
}
impl<T: Into<J>> From<Option<T>> for J {
    fn from(v: Option<T>) -> J {
        v.map_or(J::Null, Into::into)
    }
}
impl<T: Into<J>> From<Vec<T>> for J {
    fn from(v: Vec<T>) -> J {
        J::A(v.into_iter().map(Into::into).collect())
    }
}

#[test]
fn escapes() {
    let j = J::O(vec![("a", "q\"\\\n\u{1}é".into()), ("b", vec![1.5, f64::NAN].into()), ("c", None::<bool>.into())]);
    assert_eq!(j.text(), "{\"a\":\"q\\\"\\\\\\u000a\\u0001é\",\"b\":[1.5,null],\"c\":null}");
}
