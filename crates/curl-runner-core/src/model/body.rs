//! Response body that parses its JSON on first read.
//!
//! Most runs never look at a body (no `expect.body`, `store`, snapshot,
//! diff, or body output), so the text is kept as received and parsed only
//! when something derefs it. Reads see exactly what an eager parse gave:
//! TS `parseResponseBody` with JS number semantics.

use super::Json;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::ops::{Deref, DerefMut};
use std::sync::OnceLock;

/// A response body: JSON text awaiting its parse, or a settled value.
/// Derefs to the [`Json`] value, parsing on first access.
pub struct Body {
    /// Trimmed text that looks like JSON; empty once settled.
    text: String,
    value: OnceLock<Json>,
}

impl Body {
    /// Body as TS sees it: UTF-8 (lossy), JS-trimmed, then JSON when the
    /// content type says so or it looks like JSON, else a string. Only the
    /// JSON parse is deferred.
    pub fn from_bytes(bytes: Vec<u8>, content_type: Option<&str>) -> Self {
        let text = match String::from_utf8(bytes) {
            Ok(s) => s,
            Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
        };
        let text = trim_owned(text);
        let json_ct = content_type.is_some_and(|ct| ct.contains("application/json"));
        if !text.is_empty() && (json_ct || text.starts_with('{') || text.starts_with('[')) {
            Body {
                text,
                value: OnceLock::new(),
            }
        } else {
            Body::from(Json::String(text))
        }
    }

    /// The value, parsing the text on first call.
    pub fn get(&self) -> &Json {
        self.value.get_or_init(|| parse(&self.text))
    }

    /// The value for in-place edits, parsing first if needed.
    pub fn get_mut(&mut self) -> &mut Json {
        if self.value.get().is_none() {
            let v = parse_owned(std::mem::take(&mut self.text));
            self.value = OnceLock::from(v);
        }
        self.text = String::new();
        self.value.get_mut().expect("set above")
    }

    /// Whether the JSON text has been parsed (or there was none to parse).
    pub fn is_parsed(&self) -> bool {
        self.value.get().is_some()
    }

    /// The value, by move (parses unless already parsed).
    pub fn into_json(mut self) -> Json {
        match self.value.take() {
            Some(v) => v,
            None => parse_owned(std::mem::take(&mut self.text)),
        }
    }

    /// Drop the text once it has been parsed.
    pub(crate) fn release_text(&mut self) {
        if self.is_parsed() {
            self.text = String::new();
        }
    }
}

/// Trim JS whitespace in place, reusing the allocation when nothing leads.
fn trim_owned(mut s: String) -> String {
    let t = crate::jsval::trim(&s);
    if t.len() == s.len() {
        return s;
    }
    let start = t.as_ptr() as usize - s.as_ptr() as usize;
    let end = start + t.len();
    s.truncate(end);
    s.drain(..start);
    s
}

fn try_parse(text: &str) -> Option<Json> {
    let mut v = serde_json::from_str::<Json>(text).ok()?;
    js_numbers(&mut v);
    Some(v)
}

fn parse(text: &str) -> Json {
    try_parse(text).unwrap_or_else(|| Json::String(text.to_owned()))
}

fn parse_owned(text: String) -> Json {
    try_parse(&text).unwrap_or(Json::String(text))
}

/// JS has one number type: whole floats become integers (`2.0` -> `2`).
/// Rewrites in place.
fn js_numbers(v: &mut Json) {
    match v {
        Json::Number(n) if n.is_f64() => {
            if let Some(f) = n.as_f64()
                && f.fract() == 0.0
                && f.abs() < 9.007_199_254_740_992e15
            {
                *v = Json::from(f as i64);
            }
        }
        Json::Array(a) => a.iter_mut().for_each(js_numbers),
        Json::Object(o) => o.values_mut().for_each(js_numbers),
        _ => {}
    }
}

impl From<Json> for Body {
    fn from(v: Json) -> Self {
        Body {
            text: String::new(),
            value: OnceLock::from(v),
        }
    }
}

impl Deref for Body {
    type Target = Json;
    fn deref(&self) -> &Json {
        self.get()
    }
}

impl DerefMut for Body {
    fn deref_mut(&mut self) -> &mut Json {
        self.get_mut()
    }
}

impl Clone for Body {
    fn clone(&self) -> Self {
        match self.value.get() {
            Some(v) => Body::from(v.clone()),
            None => Body {
                text: self.text.clone(),
                value: OnceLock::new(),
            },
        }
    }
}

impl PartialEq for Body {
    fn eq(&self, other: &Self) -> bool {
        self.get() == other.get()
    }
}

impl PartialEq<Json> for Body {
    fn eq(&self, other: &Json) -> bool {
        self.get() == other
    }
}

impl fmt::Debug for Body {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.get(), f)
    }
}

impl Serialize for Body {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.get().serialize(s)
    }
}

impl<'de> Deserialize<'de> for Body {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Json::deserialize(d).map(Body::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn body(s: &str, ct: Option<&str>) -> Body {
        Body::from_bytes(s.as_bytes().to_vec(), ct)
    }

    #[test]
    fn json_text_waits_for_first_read() {
        let b = body("{\"x\":1}", None);
        assert!(!b.is_parsed());
        assert_eq!(*b, json!({"x": 1}));
        assert!(b.is_parsed());
    }

    #[test]
    fn plain_text_needs_no_parse() {
        let b = body("hello", Some("text/plain"));
        assert!(b.is_parsed());
        assert_eq!(*b, json!("hello"));
    }

    #[test]
    fn clone_of_unparsed_stays_unparsed() {
        let b = body("[1]", None);
        let c = b.clone();
        assert!(!b.is_parsed() && !c.is_parsed());
        assert_eq!(b, c);
    }

    #[test]
    fn whole_floats_become_integers_at_any_depth() {
        let b = body("{\"a\":[1.0,{\"b\":2.5,\"c\":3e2}],\"d\":-0.0}", None);
        assert_eq!(
            b.into_json(),
            json!({"a": [1, {"b": 2.5, "c": 300}], "d": 0})
        );
    }

    #[test]
    fn invalid_json_is_its_text() {
        assert_eq!(body("{oops", None).into_json(), json!("{oops"));
        assert_eq!(*body("{oops", None), json!("{oops"));
    }

    #[test]
    fn trims_without_losing_text() {
        assert_eq!(body("  [1]\n", None).into_json(), json!([1]));
        assert_eq!(body("\u{feff} x \u{a0}", None).into_json(), json!("x"));
    }

    #[test]
    fn release_text_keeps_the_value() {
        let mut b = body("{\"k\":true}", None);
        b.release_text();
        assert_eq!(*b, json!({"k": true}));
        b.release_text();
        assert_eq!(b.clone().into_json(), json!({"k": true}));
    }

    #[test]
    fn edits_in_place_after_parsing() {
        let mut b = body("{\"a\":1}", None);
        b.get_mut()["a"] = json!(2);
        assert!(b.is_parsed());
        assert_eq!(*b, json!({"a": 2}));
    }

    #[test]
    fn serializes_as_the_parsed_value() {
        let b = body("{\"z\":1,\"a\":2.0}", None);
        assert_eq!(serde_json::to_string(&b).unwrap(), "{\"z\":1,\"a\":2}");
        let back: Body = serde_json::from_str("null").unwrap();
        assert_eq!(back, Json::Null);
    }
}
