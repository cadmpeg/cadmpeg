// SPDX-License-Identifier: Apache-2.0
//! Reader for the ISO 10303-21 text of the `STEP_DATA` stream.
//!
//! The reader admits the simple entity instances `#n=NAME(arguments);` of the
//! `DATA` section, with the parameter forms the Alibre schema writes: null
//! `$`, omitted `*`, integers, reals, strings, enumerations, instance
//! references, lists, and typed parameters. It also admits the complex entity
//! instance `#n=( NAME(arguments) NAME(arguments) ... );` of the external
//! mapping of ISO 10303-21, whose partial records follow one another with no
//! separator.

use cadmpeg_core::bytes::find_from;
use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

/// Deepest list nesting the reader admits.
// resource-cap: MAX_DEPTH = 2
const MAX_DEPTH: usize = 16;
/// Most octets of one string parameter.
// resource-cap: MAX_STRING_OCTETS = 2
const MAX_STRING_OCTETS: usize = 32_767;
/// Most parameters, list elements and typed parameters counted together, in
/// one entity instance.
// resource-cap: MAX_INSTANCE_PARAMETERS = 2
const MAX_INSTANCE_PARAMETERS: usize = 65_536;

/// One parameter of an entity instance.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    /// The null value `$` or the omitted value `*`.
    Null,
    /// An integer.
    Int(i64),
    /// A real number.
    Real(f64),
    /// A string without its quotes.
    Str(String),
    /// An enumeration or logical value without its dots.
    Enum(String),
    /// A reference `#n` to another instance.
    Ref(u32),
    /// A parenthesized list.
    List(Vec<Value>),
    /// A typed parameter `NAME(arguments)`.
    Typed(String, Vec<Value>),
}

impl Value {
    pub(crate) fn as_ref(&self) -> Option<u32> {
        match self {
            Self::Ref(id) => Some(*id),
            _ => None,
        }
    }

    pub(crate) fn as_list(&self) -> Option<&[Value]> {
        match self {
            Self::List(items) => Some(items),
            _ => None,
        }
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(text) => Some(text),
            _ => None,
        }
    }

    /// An integer or a real as a real.
    pub(crate) fn as_real(&self) -> Option<f64> {
        match self {
            Self::Real(value) => Some(*value),
            // The text of the integer parses to its nearest real, with no cast.
            Self::Int(value) => value.to_string().parse().ok(),
            _ => None,
        }
    }

    pub(crate) fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(value) => Some(*value),
            _ => None,
        }
    }

    /// A logical value `.T.` or `.F.`.
    pub(crate) fn as_logical(&self) -> Option<bool> {
        match self {
            Self::Enum(word) if word == "T" => Some(true),
            Self::Enum(word) if word == "F" => Some(false),
            _ => None,
        }
    }

    /// The references of a list value.
    pub(crate) fn refs(&self) -> Option<Vec<u32>> {
        self.as_list()?.iter().map(Self::as_ref).collect()
    }
}

/// One entity instance.
///
/// A simple instance has its `name` and `args`, and no `parts`. A complex
/// instance has an empty `name`, no `args`, and its partial records in
/// `parts`, in the order of the stream, so a lookup of a simple instance by
/// name never matches it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Instance {
    pub(crate) id: u32,
    pub(crate) name: String,
    pub(crate) args: Vec<Value>,
    /// The partial records `(name, arguments)` of a complex instance.
    pub(crate) parts: Vec<(String, Vec<Value>)>,
}

impl Instance {
    pub(crate) fn arg(&self, index: usize) -> Option<&Value> {
        self.args.get(index)
    }

    /// Whether the instance is a complex entity instance.
    pub(crate) fn is_complex(&self) -> bool {
        !self.parts.is_empty()
    }

    /// The arguments of the partial record `name` of a complex instance.
    pub(crate) fn part(&self, name: &str) -> Option<&[Value]> {
        self.parts
            .iter()
            .find(|(part, _)| part == name)
            .map(|(_, args)| args.as_slice())
    }

    /// The names of the partial records of a complex instance, joined by a
    /// space, or the name of a simple instance.
    pub(crate) fn label(&self) -> String {
        if self.is_complex() {
            self.parts
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            self.name.clone()
        }
    }
}

/// The instances of a `DATA` section and the schema names of the header.
#[derive(Debug, Default)]
pub(crate) struct Part21 {
    pub(crate) schemas: Vec<String>,
    pub(crate) instances: BTreeMap<u32, Instance>,
}

impl Part21 {
    pub(crate) fn get(&self, id: u32) -> Option<&Instance> {
        self.instances.get(&id)
    }

    /// The instance `id` when it is an entity named `name`.
    pub(crate) fn of(&self, id: u32, name: &str) -> Option<&Instance> {
        self.get(id).filter(|instance| instance.name == name)
    }

    /// The instance numbers that a parameter refers to and that no instance
    /// holds, each with the first instance that refers to it.
    pub(crate) fn missing_references(&self) -> BTreeMap<u32, u32> {
        let mut missing = BTreeMap::new();
        for instance in self.instances.values() {
            let parts = instance.parts.iter().map(|(_, args)| args.as_slice());
            let mut open: Vec<&[Value]> = parts.chain([instance.args.as_slice()]).collect();
            while let Some(values) = open.pop() {
                for value in values {
                    match value {
                        Value::Ref(id) if !self.instances.contains_key(id) => {
                            missing.entry(*id).or_insert(instance.id);
                        }
                        Value::List(items) | Value::Typed(_, items) => open.push(items),
                        _ => {}
                    }
                }
            }
        }
        missing
    }

    /// Whether the header names the Alibre schema.
    pub(crate) fn is_alibre(&self) -> bool {
        self.schemas.iter().any(|name| name == "ALIBRE_SCHEMA")
    }
}

struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
    /// The instance the cursor reads.
    instance: Option<u32>,
    /// The parameters read since the last instance began.
    parameters: usize,
}

impl<'a> Cursor<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn bump(&mut self) {
        self.at += 1;
    }

    /// A refusal of the stream that names the instance and the byte.
    fn refuse(&self, what: impl std::fmt::Display) -> CodecError {
        let at = self.at;
        match self.instance {
            Some(id) => CodecError::malformed(format_args!(
                "STEP_DATA {what}, in instance #{id} at byte {at}"
            )),
            None => CodecError::malformed(format_args!("STEP_DATA {what}, at byte {at}")),
        }
    }

    /// The refusal where `what` belongs: the stream ends here, or it holds
    /// something else.
    fn expected(&self, what: &str) -> CodecError {
        if self.at >= self.bytes.len() {
            self.refuse(format_args!("is cut off before {what}"))
        } else {
            self.refuse(format_args!("does not hold {what}"))
        }
    }

    fn skip_space(&mut self) -> Result<(), CodecError> {
        loop {
            match self.peek() {
                Some(byte) if byte.is_ascii_whitespace() => self.bump(),
                Some(b'/') if self.bytes.get(self.at + 1) == Some(&b'*') => {
                    match find_from(self.bytes, b"*/", self.at + 2) {
                        Some(end) => self.at = end + 2,
                        None => return Err(self.refuse("is cut off inside a comment")),
                    }
                }
                _ => return Ok(()),
            }
        }
    }

    fn word(&mut self) -> &'a str {
        let start = self.at;
        while self
            .peek()
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            self.at += 1;
        }
        std::str::from_utf8(&self.bytes[start..self.at]).unwrap_or("")
    }

    fn require(&mut self, byte: u8, what: &str) -> Result<(), CodecError> {
        self.skip_space()?;
        if self.peek() == Some(byte) {
            self.bump();
            Ok(())
        } else {
            Err(self.expected(what))
        }
    }

    /// The octets of a string after its opening quote, through the closing
    /// one. A doubled quote is one quote.
    fn string(&mut self) -> Result<String, CodecError> {
        let mut out: Vec<u8> = Vec::new();
        loop {
            let Some(quote) = find_from(self.bytes, b"'", self.at) else {
                self.at = self.bytes.len();
                return Err(self.refuse("is cut off inside a string"));
            };
            let doubled = self.bytes.get(quote + 1) == Some(&b'\'');
            let end = if doubled { quote + 1 } else { quote };
            let run = &self.bytes[self.at..end];
            if run.len() > MAX_STRING_OCTETS - out.len() {
                return Err(self.refuse(format_args!(
                    "holds a string of more than {MAX_STRING_OCTETS} octets (MAX_STRING_OCTETS)"
                )));
            }
            out.extend_from_slice(run);
            self.at = end + 1;
            if !doubled {
                return Ok(out.iter().map(|byte| char::from(*byte)).collect());
            }
        }
    }

    fn number(&mut self) -> Result<Value, CodecError> {
        let start = self.at;
        while self.peek().is_some_and(|byte| {
            byte.is_ascii_digit() || matches!(byte, b'+' | b'-' | b'.' | b'E' | b'e')
        }) {
            self.at += 1;
        }
        let text = std::str::from_utf8(&self.bytes[start..self.at]).unwrap_or("");
        // A number at the end of the stream may lack digits.
        if self.at >= self.bytes.len() {
            return Err(self.refuse("is cut off inside a number"));
        }
        if text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'-' || byte == b'+')
        {
            if let Ok(value) = text.parse::<i64>() {
                return Ok(Value::Int(value));
            }
        }
        match text.parse::<f64>() {
            Ok(value) if value.is_finite() => Ok(Value::Real(value)),
            _ => {
                self.at = start;
                Err(self.refuse("holds a number that does not read"))
            }
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, CodecError> {
        if depth > MAX_DEPTH {
            return Err(self.refuse(format_args!(
                "nests lists deeper than {MAX_DEPTH} levels (MAX_DEPTH)"
            )));
        }
        self.parameters += 1;
        if self.parameters > MAX_INSTANCE_PARAMETERS {
            return Err(self.refuse(format_args!(
                "holds more than {MAX_INSTANCE_PARAMETERS} parameters (MAX_INSTANCE_PARAMETERS)"
            )));
        }
        self.skip_space()?;
        match self.peek() {
            Some(b'$' | b'*') => {
                self.bump();
                Ok(Value::Null)
            }
            Some(b'\'') => {
                self.bump();
                Ok(Value::Str(self.string()?))
            }
            Some(b'.') => {
                self.bump();
                let word = self.word().to_owned();
                self.require(b'.', "the closing dot of an enumeration")?;
                Ok(Value::Enum(word))
            }
            Some(b'#') => {
                self.bump();
                let word = self.word();
                // A number at the end of the stream may lack digits.
                if self.at >= self.bytes.len() {
                    return Err(self.refuse("is cut off inside a reference"));
                }
                word.parse::<u32>()
                    .map(Value::Ref)
                    .map_err(|_| self.refuse("holds a reference that is no instance number"))
            }
            Some(b'(') => {
                self.bump();
                Ok(Value::List(self.list(depth)?))
            }
            Some(byte) if byte.is_ascii_digit() || matches!(byte, b'-' | b'+') => self.number(),
            Some(byte) if byte.is_ascii_alphabetic() => {
                let name = self.word().to_owned();
                self.require(b'(', "the arguments of a typed parameter")?;
                Ok(Value::Typed(name, self.list(depth)?))
            }
            _ => Err(self.expected("a parameter")),
        }
    }

    /// The partial records of a complex instance after its opening
    /// parenthesis, through the closing one. A partial record is a name and
    /// its parenthesized arguments, and the records have no separator.
    fn partial_records(
        &mut self,
        ctx: &DecodeContext<'_>,
    ) -> Result<Vec<(String, Vec<Value>)>, CodecError> {
        let mut parts = Vec::new();
        loop {
            self.skip_space()?;
            match self.peek() {
                Some(b')') => {
                    self.bump();
                    break;
                }
                Some(byte) if byte.is_ascii_alphabetic() => {
                    let name = self.word().to_owned();
                    self.require(b'(', "the arguments of a partial record")?;
                    if parts.len() >= MAX_INSTANCE_PARAMETERS {
                        return Err(self.refuse(format_args!(
                            "holds more than {MAX_INSTANCE_PARAMETERS} partial records (MAX_INSTANCE_PARAMETERS)"
                        )));
                    }
                    ctx.charge_entities(1, "admit STEP_DATA partial record")?;
                    parts.push((name, self.list(0)?));
                }
                _ => return Err(self.expected("the ')' of a complex instance")),
            }
        }
        if parts.is_empty() {
            return Err(self.refuse("holds a complex instance with no partial record"));
        }
        Ok(parts)
    }

    /// The parameters after an opening parenthesis, through the closing one.
    fn list(&mut self, depth: usize) -> Result<Vec<Value>, CodecError> {
        let mut items = Vec::new();
        self.skip_space()?;
        if self.peek() == Some(b')') {
            self.bump();
            return Ok(items);
        }
        loop {
            items.push(self.value(depth + 1)?);
            self.skip_space()?;
            match self.peek() {
                Some(b',') => self.bump(),
                Some(b')') => {
                    self.bump();
                    return Ok(items);
                }
                _ => return Err(self.expected("',' or ')' in a list")),
            }
        }
    }
}

/// The place of the `DATA;` that opens the data section: the first one
/// outside a string and a comment, or the first one where the quotes of the
/// header do not pair.
fn data_section(bytes: &[u8]) -> Option<usize> {
    const OPENS: &[u8] = b"DATA;";
    let mut at = 0;
    while let Some(byte) = bytes.get(at) {
        let rest = &bytes[at..];
        let after = match byte {
            b'\'' => find_from(bytes, b"'", at + 1).map(|end| end + 1),
            b'/' if rest.starts_with(b"/*") => find_from(bytes, b"*/", at + 2).map(|end| end + 2),
            _ if rest.starts_with(OPENS) => return Some(at),
            _ => Some(at + 1),
        };
        let Some(after) = after else {
            break;
        };
        at = after;
    }
    find_from(bytes, OPENS, 0)
}

fn header_schemas(header: &[u8]) -> Vec<String> {
    let Some(at) = find_from(header, b"FILE_SCHEMA", 0) else {
        return Vec::new();
    };
    let mut cursor = Cursor {
        bytes: header,
        at,
        instance: None,
        parameters: 0,
    };
    let mut names = Vec::new();
    cursor.at += b"FILE_SCHEMA".len();
    while let Some(byte) = cursor.peek() {
        match byte {
            b'\'' => {
                cursor.bump();
                if let Ok(name) = cursor.string() {
                    names.push(name);
                }
            }
            b';' => break,
            _ => cursor.bump(),
        }
    }
    names
}

/// Reads the schema names and the entity instances of a Part 21 stream.
pub(crate) fn parse(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<Part21, CodecError> {
    let data = data_section(bytes)
        .ok_or_else(|| CodecError::malformed("STEP_DATA has no DATA section"))?;
    let mut part = Part21 {
        schemas: header_schemas(&bytes[..data]),
        instances: BTreeMap::new(),
    };
    let mut cursor = Cursor {
        bytes,
        at: data + b"DATA;".len(),
        instance: None,
        parameters: 0,
    };
    loop {
        cursor.skip_space()?;
        match cursor.peek() {
            Some(b'#') => {
                cursor.bump();
                let id = cursor
                    .word()
                    .parse::<u32>()
                    .map_err(|_| cursor.expected("the number of an instance"))?;
                cursor.require(b'=', "'=' after an instance number")?;
                cursor.instance = Some(id);
                cursor.skip_space()?;
                cursor.parameters = 0;
                let (name, args, parts) = if cursor.peek() == Some(b'(') {
                    cursor.bump();
                    (String::new(), Vec::new(), cursor.partial_records(ctx)?)
                } else {
                    let name = cursor.word().to_owned();
                    cursor.require(b'(', "the arguments of an instance")?;
                    (name, cursor.list(0)?, Vec::new())
                };
                cursor.require(b';', "';' after an instance")?;
                ctx.charge_entities(1, "admit STEP_DATA instance")?;
                ctx.charge_entities(
                    u64::try_from(cursor.parameters).map_err(|_| {
                        CodecError::malformed("STEP_DATA parameter count does not fit 64 bits")
                    })?,
                    "admit STEP_DATA parameters",
                )?;
                if part
                    .instances
                    .insert(
                        id,
                        Instance {
                            id,
                            name,
                            args,
                            parts,
                        },
                    )
                    .is_some()
                {
                    return Err(cursor.refuse("states the instance a second time"));
                }
                cursor.instance = None;
            }
            _ => break,
        }
    }
    // A stream cut at an instance boundary has no ENDSEC and is refused, not
    // taken for a complete section.
    let end = cursor.at;
    if cursor.word() != "ENDSEC" {
        if cursor.at < bytes.len() {
            cursor.at = end;
        }
        return Err(cursor.expected("an instance or the ENDSEC of the DATA section"));
    }
    cursor.require(b';', "';' after ENDSEC")?;
    Ok(part)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};

    fn with_ctx<T>(run: impl FnOnce(&DecodeContext<'_>) -> T) -> T {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
        run(&ctx)
    }

    #[test]
    fn reads_instances_and_parameter_forms() {
        let part = with_ctx(|ctx| {
            parse(
                ctx,
                b"HEADER;\nFILE_SCHEMA (('ALIBRE_SCHEMA','X'));\nENDSEC;\nDATA;\n\
                  #1=A('it''s',.T.,$,(#2,#3),-1.5E1,7,B(2.));\n#2=C();\nENDSEC;",
            )
            .unwrap()
        });
        assert!(part.is_alibre());
        let first = part.get(1).unwrap();
        assert_eq!(first.name, "A");
        assert_eq!(first.arg(0), Some(&Value::Str("it's".into())));
        assert_eq!(first.arg(1).and_then(Value::as_logical), Some(true));
        assert_eq!(first.arg(2), Some(&Value::Null));
        assert_eq!(first.arg(3).and_then(Value::refs), Some(vec![2, 3]));
        assert_eq!(first.arg(4).and_then(Value::as_real), Some(-15.0));
        assert_eq!(first.arg(5).and_then(Value::as_int), Some(7));
        assert_eq!(
            first.arg(6),
            Some(&Value::Typed("B".into(), vec![Value::Real(2.0)]))
        );
        assert_eq!(part.get(2).unwrap().args.len(), 0);
    }

    #[test]
    fn refuses_a_repeated_instance_and_deep_nesting() {
        with_ctx(|ctx| {
            assert!(parse(ctx, b"DATA;#1=A();#1=A();ENDSEC;").is_err());
            let deep = format!("DATA;#1=A({}{});", "(".repeat(40), ")".repeat(40));
            assert!(parse(ctx, deep.as_bytes()).is_err());
        });
    }

    #[test]
    fn refuses_a_section_without_endsec() {
        with_ctx(|ctx| {
            assert!(parse(ctx, b"DATA;#1=A();").is_err());
            assert!(parse(ctx, b"DATA;#1=A();#2=B();ENDSEC").is_err());
            assert!(parse(ctx, b"DATA;#1=A();\nENDSEC;\n").is_ok());
        });
    }

    #[test]
    fn bounds_the_parameters_of_an_instance_and_the_octets_of_a_string() {
        with_ctx(|ctx| {
            let many = format!(
                "DATA;#1=A({});ENDSEC;",
                vec!["1"; MAX_INSTANCE_PARAMETERS + 1].join(",")
            );
            assert!(parse(ctx, many.as_bytes()).is_err());
            let fits = format!(
                "DATA;#1=A({});ENDSEC;",
                vec!["1"; MAX_INSTANCE_PARAMETERS - 1].join(",")
            );
            assert!(parse(ctx, fits.as_bytes()).is_ok());
            let long = format!("DATA;#1=A('{}');ENDSEC;", "x".repeat(MAX_STRING_OCTETS + 1));
            assert!(parse(ctx, long.as_bytes()).is_err());
            let exact = format!("DATA;#1=A('{}');ENDSEC;", "x".repeat(MAX_STRING_OCTETS));
            assert!(parse(ctx, exact.as_bytes()).is_ok());
        });
    }

    const COMPLEX: &str =
        "#104=(\nBOUNDED_CURVE()\nB_SPLINE_CURVE(2,(#245,#246,#247),.CIRCULAR_ARC.,.F.,.F.)\n\
         RATIONAL_B_SPLINE_CURVE((1.,0.707106781186548,1.))\nREPRESENTATION_ITEM($)\n);";

    #[test]
    fn reads_a_complex_instance_as_partial_records() {
        let text = format!("DATA;#1=A(2);{COMPLEX}#105=B(#104);ENDSEC;");
        let part = with_ctx(|ctx| parse(ctx, text.as_bytes()).unwrap());
        let complex = part.get(104).unwrap();
        assert!(complex.is_complex());
        assert_eq!(complex.name, "");
        assert!(complex.args.is_empty());
        assert_eq!(complex.parts.len(), 4);
        assert_eq!(
            complex.label(),
            "BOUNDED_CURVE B_SPLINE_CURVE RATIONAL_B_SPLINE_CURVE REPRESENTATION_ITEM"
        );
        assert_eq!(complex.part("BOUNDED_CURVE"), Some(&[][..]));
        let curve = complex.part("B_SPLINE_CURVE").unwrap();
        assert_eq!(curve[0].as_int(), Some(2));
        assert_eq!(curve[1].refs(), Some(vec![245, 246, 247]));
        assert_eq!(curve[2], Value::Enum("CIRCULAR_ARC".into()));
        let weights = complex.part("RATIONAL_B_SPLINE_CURVE").unwrap();
        assert_eq!(weights[0].as_list().map(<[Value]>::len), Some(3));
        assert_eq!(
            complex.part("REPRESENTATION_ITEM"),
            Some(&[Value::Null][..])
        );
        assert_eq!(complex.part("CURVE"), None);
        // A complex instance matches no simple name, and the instances around
        // it read as before.
        assert!(part.of(104, "B_SPLINE_CURVE").is_none());
        assert!(!part.get(1).unwrap().is_complex());
        assert_eq!(part.get(1).unwrap().label(), "A");
        assert_eq!(
            part.get(105).unwrap().arg(0).and_then(Value::as_ref),
            Some(104)
        );
    }

    #[test]
    fn refuses_a_malformed_complex_instance() {
        with_ctx(|ctx| {
            // Not closed.
            assert!(parse(ctx, b"DATA;#1=(A() B();ENDSEC;").is_err());
            // A partial record without its arguments.
            assert!(parse(ctx, b"DATA;#1=(A() B);ENDSEC;").is_err());
            // A separator between the partial records.
            assert!(parse(ctx, b"DATA;#1=(A(),B());ENDSEC;").is_err());
            // No partial record.
            assert!(parse(ctx, b"DATA;#1=( );ENDSEC;").is_err());
            // No terminating semicolon.
            assert!(parse(ctx, b"DATA;#1=(A() B())ENDSEC;").is_err());
            assert!(parse(ctx, b"DATA;#1=(A() B());ENDSEC;").is_ok());
        });
    }

    #[test]
    fn counts_the_parameters_of_a_complex_instance() {
        with_ctx(|ctx| {
            let many = format!(
                "DATA;#1=(A({}) B());ENDSEC;",
                vec!["1"; MAX_INSTANCE_PARAMETERS + 1].join(",")
            );
            assert!(parse(ctx, many.as_bytes()).is_err());
            // The parameters of every partial record count together.
            let half = vec!["1"; MAX_INSTANCE_PARAMETERS / 2 + 1].join(",");
            let split = format!("DATA;#1=(A({half}) B({half}));ENDSEC;");
            assert!(parse(ctx, split.as_bytes()).is_err());
            let deep = format!("DATA;#1=(A({}{}));ENDSEC;", "(".repeat(40), ")".repeat(40));
            assert!(parse(ctx, deep.as_bytes()).is_err());
        });
    }

    #[test]
    fn bounds_escaped_quotes_in_strings() {
        with_ctx(|ctx| {
            let exact = format!("DATA;#1=A('{}');ENDSEC;", "''".repeat(MAX_STRING_OCTETS));
            assert!(parse(ctx, exact.as_bytes()).is_ok());
            let over = format!(
                "DATA;#1=A('{}');ENDSEC;",
                "''".repeat(MAX_STRING_OCTETS + 1)
            );
            assert!(parse(ctx, over.as_bytes()).is_err());
        });
    }

    #[test]
    fn bounds_empty_complex_partial_records() {
        with_ctx(|ctx| {
            let exact = format!(
                "DATA;#1=({});ENDSEC;",
                "A()".repeat(MAX_INSTANCE_PARAMETERS)
            );
            assert!(parse(ctx, exact.as_bytes()).is_ok());
            let over = format!(
                "DATA;#1=({});ENDSEC;",
                "A()".repeat(MAX_INSTANCE_PARAMETERS + 1)
            );
            assert!(parse(ctx, over.as_bytes()).is_err());
        });
    }

    #[track_caller]
    fn refusal(text: &str) -> String {
        with_ctx(|ctx| parse(ctx, text.as_bytes()).unwrap_err().to_string())
    }

    /// A refusal names what is wrong, the instance, and the byte.
    #[track_caller]
    fn refuses(text: &str, what: &str) {
        let message = refusal(text);
        assert!(message.contains(what), "{message}");
    }

    #[test]
    fn a_refusal_names_the_limit_the_instance_and_the_byte() {
        let nested = |levels: usize| {
            format!(
                "DATA;#1=A();#7=B({}{});ENDSEC;",
                "(".repeat(levels),
                ")".repeat(levels)
            )
        };
        with_ctx(|ctx| assert!(parse(ctx, nested(MAX_DEPTH).as_bytes()).is_ok()));
        refuses(
            &nested(MAX_DEPTH + 1),
            "nests lists deeper than 16 levels (MAX_DEPTH), in instance #7 at byte ",
        );
        refuses(
            &format!(
                "DATA;#3=A({});ENDSEC;",
                vec!["1"; MAX_INSTANCE_PARAMETERS + 1].join(",")
            ),
            "holds more than 65536 parameters (MAX_INSTANCE_PARAMETERS), in instance #3 at byte ",
        );
        refuses(
            &format!("DATA;#4=A('{}');ENDSEC;", "x".repeat(MAX_STRING_OCTETS + 1)),
            "holds a string of more than 32767 octets (MAX_STRING_OCTETS), in instance #4 at byte ",
        );
        refuses(
            &format!(
                "DATA;#5=({});ENDSEC;",
                "A()".repeat(MAX_INSTANCE_PARAMETERS + 1)
            ),
            "holds more than 65536 partial records (MAX_INSTANCE_PARAMETERS), in instance #5 at byte ",
        );
        refuses(
            "DATA;#6=A();#6=B();ENDSEC;",
            "states the instance a second time, in instance #6 at byte 19",
        );
    }

    /// Lists nest far deeper than the limit, and a list holds far more than
    /// the limit: each is refused where the limit is passed.
    #[test]
    fn a_limit_stops_the_reader_where_it_is_passed() {
        refuses(
            &format!("DATA;#1=A({}", "(".repeat(1_000_000)),
            "(MAX_DEPTH), in instance #1 at byte 26",
        );
        refuses(
            &format!("DATA;#1=A({}", "T(".repeat(1_000_000)),
            "(MAX_DEPTH), in instance #1 at byte ",
        );
        refuses(
            &format!("DATA;#1=A({}", "1,".repeat(1_000_000)),
            "(MAX_INSTANCE_PARAMETERS), in instance #1 at byte ",
        );
    }

    #[test]
    fn a_stream_that_is_cut_off_names_where() {
        for (text, what) in [
            ("DATA;", "is cut off before an instance or the ENDSEC"),
            (
                "DATA;#1=A();",
                "is cut off before an instance or the ENDSEC",
            ),
            (
                "DATA;#1=A();END",
                "is cut off before an instance or the ENDSEC",
            ),
            ("DATA;#1=A();ENDSEC", "is cut off before ';' after ENDSEC"),
            ("DATA;#", "is cut off before the number of an instance"),
            ("DATA;#1", "is cut off before '=' after an instance number"),
            (
                "DATA;#1=",
                "is cut off before the arguments of an instance, in instance #1",
            ),
            (
                "DATA;#1=A(",
                "is cut off before a parameter, in instance #1",
            ),
            ("DATA;#1=A(1", "is cut off inside a number, in instance #1"),
            (
                "DATA;#1=A(#1",
                "is cut off inside a reference, in instance #1",
            ),
            (
                "DATA;#1=A(#12 ",
                "is cut off before ',' or ')' in a list, in instance #1",
            ),
            (
                "DATA;#1=A('it''s",
                "is cut off inside a string, in instance #1",
            ),
            (
                "DATA;#1=A(.T",
                "is cut off before the closing dot of an enumeration",
            ),
            (
                "DATA;#1=A($)",
                "is cut off before ';' after an instance, in instance #1",
            ),
            (
                "DATA;#1=(A()",
                "is cut off before the ')' of a complex instance",
            ),
            ("DATA;/* x *", "is cut off inside a comment"),
        ] {
            let message = refusal(text);
            assert!(message.contains(what), "{text}: {message}");
        }
    }

    #[test]
    fn a_stream_with_another_mark_names_what_belongs_there() {
        for (text, what) in [
            (
                "DATA;#1=A();X;ENDSEC;",
                "does not hold an instance or the ENDSEC",
            ),
            (
                "DATA;#1=A(1 2);ENDSEC;",
                "does not hold ',' or ')' in a list",
            ),
            ("DATA;#1=A(,);ENDSEC;", "does not hold a parameter"),
            (
                "DATA;#1=A(1-2);ENDSEC;",
                "holds a number that does not read",
            ),
            (
                "DATA;#1=A(#x);ENDSEC;",
                "holds a reference that is no instance number",
            ),
            (
                "DATA;#1=A(#4294967296);ENDSEC;",
                "holds a reference that is no instance number",
            ),
        ] {
            let message = refusal(text);
            assert!(message.contains(what), "{text}: {message}");
        }
    }

    #[test]
    fn a_comment_stands_between_any_two_tokens() {
        let part = with_ctx(|ctx| {
            parse(ctx, b"DATA;/**/#1=/* a */A(/***/1/* ; */,'/*');ENDSEC;").unwrap()
        });
        assert_eq!(
            part.get(1).unwrap().args,
            [Value::Int(1), Value::Str("/*".into())]
        );
    }

    #[test]
    fn the_data_section_opens_outside_strings_and_comments() {
        for header in [
            "FILE_NAME('DATA;#9=X();');",
            "/* DATA; */",
            "FILE_NAME('it''s DATA;');",
            // The quotes of this header do not pair.
            "FILE_NAME(it's);",
        ] {
            let text = format!("HEADER;{header}ENDSEC;DATA;#1=A();ENDSEC;");
            let part = with_ctx(|ctx| parse(ctx, text.as_bytes()).unwrap());
            assert_eq!(part.instances.len(), 1, "{header}");
            assert!(part.of(1, "A").is_some(), "{header}");
        }
    }

    #[test]
    fn a_reference_to_no_instance_is_listed_once() {
        let part = with_ctx(|ctx| {
            parse(
                ctx,
                b"DATA;#1=A(#2,(#8,T(#9)));#2=B(#9);#3=(C(#7) D(#1));ENDSEC;",
            )
            .unwrap()
        });
        assert_eq!(
            part.missing_references(),
            BTreeMap::from([(7, 3), (8, 1), (9, 1)])
        );
    }

    #[test]
    fn an_integer_beyond_i32_reads_as_a_real() {
        assert_eq!(Value::Int(10_000_000_000).as_real(), Some(1e10));
    }
}
