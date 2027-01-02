use crate::{Error, Result};
use serde_json::Value;
use serde_json::ser::Formatter;
use std::io::{self, Write};

struct PythonFormatter;

impl Formatter for PythonFormatter {
    fn begin_array_value<W: ?Sized + Write>(&mut self, writer: &mut W, first: bool) -> io::Result<()> {
        if first { Ok(()) } else { writer.write_all(b", ") }
    }

    fn begin_object_key<W: ?Sized + Write>(&mut self, writer: &mut W, first: bool) -> io::Result<()> {
        if first { Ok(()) } else { writer.write_all(b", ") }
    }

    fn begin_object_value<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        writer.write_all(b": ")
    }

    fn write_string_fragment<W: ?Sized + Write>(&mut self, writer: &mut W, fragment: &str) -> io::Result<()> {
        for c in fragment.chars() {
            if c.is_ascii() && c != '\x7f' {
                writer.write_all(&[c as u8])?;
            } else {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    write!(writer, "\\u{unit:04x}")?;
                }
            }
        }
        Ok(())
    }
}

pub fn dumps(value: &Value) -> String {
    let mut out = Vec::new();
    let mut serializer = serde_json::Serializer::with_formatter(&mut out, PythonFormatter);
    serde::Serialize::serialize(value, &mut serializer).expect("serializing a JSON value cannot fail");
    String::from_utf8(out).expect("Python-style JSON is ASCII")
}

pub fn loads(text: &str) -> Result<Value> {
    serde_json::from_str(text).map_err(|e| Error::new("JSONDecodeError", e.to_string()))
}

pub fn get<'a>(value: &'a Value, key: &str) -> Result<&'a Value> {
    match value {
        Value::Object(map) => map.get(key).ok_or_else(|| Error::key(key)),
        _ => Err(Error::new("TypeError", format!("cannot read '{key}' from a non-object"))),
    }
}

pub fn get_str<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    get(value, key)?
        .as_str()
        .ok_or_else(|| Error::new("TypeError", format!("'{key}' is not a string")))
}

pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn dumps_matches_python_defaults() {
        let value = json!({"b": [1, "x"], "a": "é\u{1F600}\n\x7f"});
        assert_eq!(dumps(&value), r#"{"b": [1, "x"], "a": "\u00e9\ud83d\ude00\n\u007f"}"#);
    }
}
