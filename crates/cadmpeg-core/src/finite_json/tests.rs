// SPDX-License-Identifier: Apache-2.0
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use serde::ser::{SerializeStruct as _, Serializer};
use serde::Serialize;

use super::{
    canonical_json_sha256_erased, write_pretty_json_erased, FiniteJsonError, JsonFloats,
    JsonStructs,
};

fn written_with<T: Serialize + ?Sized>(floats: JsonFloats, value: &T) -> String {
    let mut out = Vec::new();
    write_pretty_json_erased(None, floats, None, &mut out, &|adapter| {
        value.serialize(adapter)
    })
    .unwrap();
    String::from_utf8(out).unwrap()
}

fn written(value: &serde_json::Value) -> String {
    written_with(JsonFloats::Canonical, value)
}

#[test]
fn writes_the_text_of_the_serde_json_pretty_writer() {
    let mut deep = crate::json!({"leaf": [1, {"k": "v"}]});
    for level in 0..150 {
        deep = if level % 2 == 0 {
            crate::json!([deep, level])
        } else {
            crate::json!({"a": deep, "b": []})
        };
    }
    let samples = [
        crate::json!(null),
        crate::json!([]),
        crate::json!({}),
        crate::json!({"a": [], "b": {}, "c": [1, 2.5, "x"], "d": {"e": [[], {}]}}),
        crate::json!([[[1]], {"k": {"l": [true, false, null]}}, "s\"\\\n"]),
        deep,
    ];
    for sample in &samples {
        let expected = serde_json::to_string_pretty(sample).unwrap();
        assert_eq!(written(sample), expected);
    }
}

#[derive(Serialize)]
struct Unit;

#[derive(Serialize)]
struct Newtype(u8);

#[derive(Serialize)]
struct Pair(i8, &'static str);

#[derive(Serialize)]
struct Empty {}

#[derive(Serialize)]
enum Shape {
    Bare,
    Wrapped(f32),
    Pair(u16, i128),
    NoItems(),
    Named { side: u128, label: char },
    NoFields {},
}

#[derive(Serialize)]
struct Every {
    unit: (),
    unit_struct: Unit,
    newtype: Newtype,
    pair: Pair,
    empty: Empty,
    none: Option<u8>,
    some: Option<i64>,
    shapes: Vec<Shape>,
    #[serde(with = "serde_bytes_like")]
    bytes: Vec<u8>,
    no_bytes: Vec<u8>,
    integer_keys: BTreeMap<i32, bool>,
    bool_keys: BTreeMap<bool, u8>,
    unit_keys: BTreeMap<Shape2, u8>,
    newtype_keys: BTreeMap<Key, u8>,
    empty_map: BTreeMap<String, u8>,
    raw: Box<serde_json::value::RawValue>,
    text: String,
    float: f64,
    negative_zero: f64,
    single: f32,
    tuple: (u32, u64, u16),
    empty_tuple: [u8; 0],
    #[serde(skip_serializing_if = "Option::is_none")]
    skipped: Option<u8>,
}

#[derive(Serialize, PartialEq, Eq, PartialOrd, Ord)]
enum Shape2 {
    One,
    Two,
}

#[derive(Serialize, PartialEq, Eq, PartialOrd, Ord)]
struct Key(u64);

mod serde_bytes_like {
    pub(super) fn serialize<S: serde::Serializer>(
        bytes: &[u8],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(bytes)
    }
}

fn every() -> Every {
    Every {
        unit: (),
        unit_struct: Unit,
        newtype: Newtype(7),
        pair: Pair(-3, "two\tlines\u{1}"),
        empty: Empty {},
        none: None,
        some: Some(i64::MIN),
        shapes: vec![
            Shape::Bare,
            Shape::Wrapped(1.5),
            Shape::Pair(9, -170_141_183_460_469_231_731_687_303_715_884_105_728),
            Shape::NoItems(),
            Shape::Named {
                side: u128::MAX,
                label: '\u{e9}',
            },
            Shape::NoFields {},
        ],
        bytes: vec![0, 255, 16],
        no_bytes: Vec::new(),
        integer_keys: BTreeMap::from([(-1, true), (40, false)]),
        bool_keys: BTreeMap::from([(false, 0), (true, 1)]),
        unit_keys: BTreeMap::from([(Shape2::One, 1), (Shape2::Two, 2)]),
        newtype_keys: BTreeMap::from([(Key(5), 5)]),
        empty_map: BTreeMap::new(),
        raw: serde_json::value::RawValue::from_string("{\"a\":[1, 2]}".to_owned()).unwrap(),
        text: "quote \" back \\ slash / \u{7f} \u{2028}".to_owned(),
        float: 1e-300,
        negative_zero: -0.0,
        single: 0.1,
        tuple: (1, u64::MAX, 3),
        empty_tuple: [],
        skipped: None,
    }
}

#[test]
fn writes_every_serde_shape_as_serde_json_does() {
    let every = every();
    let expected = serde_json::to_string_pretty(&every)
        .unwrap()
        .replace("-0.0", "0.0");
    assert_eq!(written_with(JsonFloats::SerdeJson, &every), expected);
    assert_eq!(written_with(JsonFloats::Canonical, &every), expected);
    let widened = expected.replace("\"single\": 0.1", "\"single\": 0.10000000149011612");
    assert_eq!(written_with(JsonFloats::Value, &every), widened);
}

/// A map keyed by floats.
struct FloatKeys;

impl Serialize for FloatKeys {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap as _;
        let mut map = serializer.serialize_map(Some(2))?;
        map.serialize_entry(&2.5_f64, &1)?;
        map.serialize_entry(&0.25_f32, &2)?;
        map.end()
    }
}

/// A map keyed by a NaN.
struct NanKey;

impl Serialize for NanKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map([(f64::NAN, 1)])
    }
}

#[test]
fn writes_float_keys_as_serde_json_does() {
    let value = (BTreeMap::from([(Key(1), 0.5_f64)]), FloatKeys);
    let expected = serde_json::to_string_pretty(&value).unwrap();
    assert_eq!(written_with(JsonFloats::SerdeJson, &value), expected);
}

fn refusal<T: Serialize + ?Sized>(floats: JsonFloats, value: &T) -> String {
    let mut out = Vec::new();
    let refusal = write_pretty_json_erased(None, floats, None, &mut out, &|adapter| {
        value.serialize(adapter)
    })
    .unwrap_err();
    match refusal {
        FiniteJsonError::Serialize(error) => error.to_string(),
        FiniteJsonError::NonFinite(value) => format!("non-finite {value}"),
        other => format!("{other:?}"),
    }
}

#[test]
fn refuses_what_serde_json_refuses() {
    let unit_key = BTreeMap::from([((), 1)]);
    assert_eq!(
        refusal(JsonFloats::SerdeJson, &unit_key),
        serde_json::to_string_pretty(&unit_key)
            .unwrap_err()
            .to_string()
    );
    let nan_key = NanKey;
    assert_eq!(
        refusal(JsonFloats::SerdeJson, &nan_key),
        serde_json::to_string_pretty(&nan_key)
            .unwrap_err()
            .to_string()
    );
    assert_eq!(refusal(JsonFloats::Canonical, &nan_key), "non-finite NaN");
    assert_eq!(
        refusal(JsonFloats::Canonical, &[1.0, f64::INFINITY]),
        "non-finite inf"
    );
    assert_eq!(
        written_with(JsonFloats::SerdeJson, &[f64::NAN]),
        serde_json::to_string_pretty(&[f64::NAN]).unwrap()
    );
}

#[test]
fn refuses_a_value_that_writes_nothing() {
    struct Nothing;
    impl Serialize for Nothing {
        fn serialize<S: Serializer>(&self, _serializer: S) -> Result<S::Ok, S::Error> {
            Err(serde::ser::Error::custom("nothing"))
        }
    }
    assert_eq!(refusal(JsonFloats::Canonical, &[Nothing]), "nothing");
}

/// A writer that keeps each write apart.
#[derive(Clone, Default)]
struct Writes(Rc<RefCell<Vec<Vec<u8>>>>);

impl Writes {
    fn text(&self) -> String {
        String::from_utf8(self.0.borrow().concat()).unwrap()
    }
}

impl std::io::Write for Writes {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().push(bytes.to_vec());
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A value that records the text its writer had when it began.
struct Seen<'a> {
    writes: &'a Writes,
    seen: &'a RefCell<Vec<String>>,
}

impl Serialize for Seen<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.seen.borrow_mut().push(self.writes.text());
        serializer.serialize_u8(1)
    }
}

#[test]
fn hands_on_each_value_before_its_serialization_begins() {
    let writes = Writes::default();
    let seen = RefCell::new(Vec::new());
    let value = crate::json!(null);
    let seen_value = Seen {
        writes: &writes,
        seen: &seen,
    };
    let document = (
        BTreeMap::from([("first", &seen_value)]),
        [&seen_value, &seen_value],
        &value,
    );
    let mut writer = writes.clone();
    write_pretty_json_erased(None, JsonFloats::Canonical, None, &mut writer, &|adapter| {
        document.serialize(adapter)
    })
    .unwrap();
    let text = writes.text();
    let seen = seen.into_inner();
    assert_eq!(seen.len(), 3);
    for prefix in &seen {
        assert!(text.starts_with(prefix.as_str()));
        assert!(text[prefix.len()..].starts_with('1'));
    }
}

#[test]
fn hands_on_a_raw_value_in_a_write_of_its_own() {
    struct Raw;
    impl Serialize for Raw {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            let mut raw = serializer.serialize_struct("$serde_json::private::RawValue", 1)?;
            raw.serialize_field("$serde_json::private::RawValue", "{\n  \"x\": 1\n}")?;
            raw.end()
        }
    }
    let writes = Writes::default();
    let mut writer = writes.clone();
    write_pretty_json_erased(None, JsonFloats::Canonical, None, &mut writer, &|adapter| {
        [Raw, Raw].serialize(adapter)
    })
    .unwrap();
    let chunks = writes.0.borrow();
    let raw = chunks
        .iter()
        .filter(|chunk| chunk.as_slice() == b"{\n  \"x\": 1\n}")
        .count();
    assert_eq!(raw, 2);
}

/// Records the text the writer had at each struct callback.
struct Marks<'a> {
    writes: &'a Writes,
    marks: RefCell<Vec<(&'static str, usize)>>,
}

impl JsonStructs for Marks<'_> {
    fn begin(&self, name: &'static str) {
        self.marks
            .borrow_mut()
            .push((name, self.writes.text().len()));
    }

    fn end(&self) {
        self.marks
            .borrow_mut()
            .push(("end", self.writes.text().len()));
    }

    fn map(&self) {
        self.marks
            .borrow_mut()
            .push(("map", self.writes.text().len()));
    }
}

#[test]
fn hands_on_the_text_before_each_struct_callback() {
    let writes = Writes::default();
    let marks = Marks {
        writes: &writes,
        marks: RefCell::new(Vec::new()),
    };
    let value = (
        Pair(1, "a"),
        Empty {},
        BTreeMap::from([(1, every())]),
        Empty {},
    );
    let mut writer = writes.clone();
    write_pretty_json_erased(
        None,
        JsonFloats::SerdeJson,
        Some(&marks),
        &mut writer,
        &|adapter| value.serialize(adapter),
    )
    .unwrap();
    let text = writes.text();
    for (mark, at) in marks.marks.into_inner() {
        match mark {
            "end" => assert!(text[..at].ends_with('}')),
            _ => assert!(text[at..].starts_with('{')),
        }
    }
}

/// Text longer than a walk holds: strings with and without escapes, text
/// written through `Display`, and a stored raw JSON value, beside short
/// members.
#[derive(Serialize)]
struct Long {
    plain: String,
    escaped: String,
    #[serde(serialize_with = "display")]
    displayed: String,
    raw: Box<serde_json::value::RawValue>,
    short: Vec<u8>,
}

fn display<S: Serializer>(text: &str, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(&format_args!("{text}"))
}

fn long() -> Long {
    let size = 3 * super::DIGEST_BUFFER_BYTES;
    Long {
        plain: "a".repeat(size),
        escaped: "\"q\"\n".repeat(size / 3),
        displayed: "d".repeat(size + 1),
        raw: serde_json::value::RawValue::from_string(format!("[{}0]", "0,".repeat(size))).unwrap(),
        short: vec![1, 2, 3],
    }
}

#[test]
fn writes_text_longer_than_it_holds_as_serde_json_does() {
    use sha2::Digest as _;
    let long = long();
    let expected = serde_json::to_string_pretty(&long).unwrap();
    assert_eq!(written_with(JsonFloats::Canonical, &long), expected);
    let digest = canonical_json_sha256_erased(None, &|adapter| long.serialize(adapter)).unwrap();
    assert_eq!(
        digest,
        <[u8; 32]>::from(sha2::Sha256::digest(expected.as_bytes()))
    );
}

#[test]
fn digests_the_written_text() {
    use sha2::Digest as _;
    let every = every();
    let text = written_with(JsonFloats::Canonical, &every);
    let digest = canonical_json_sha256_erased(None, &|adapter| every.serialize(adapter)).unwrap();
    assert_eq!(
        digest,
        <[u8; 32]>::from(sha2::Sha256::digest(text.as_bytes()))
    );
}
