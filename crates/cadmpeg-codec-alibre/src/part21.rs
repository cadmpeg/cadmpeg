// SPDX-License-Identifier: Apache-2.0
//! Reader for the ISO 10303-21 text of the `STEP_DATA` stream.
//!
//! The reader admits the simple entity instances `#n=NAME(arguments);` of the
//! `DATA` section, with the parameter forms the Alibre schema writes: null
//! `$`, omitted `*`, integers, reals, strings, enumerations, instance
//! references, lists, and typed parameters. It also admits the complex entity
//! instance `#n=( NAME(arguments) NAME(arguments) ... );` of the external
//! mapping of ISO 10303-21, whose partial records follow one another with no
//! separator. A text that breaks the grammar is refused as a whole.

use std::collections::BTreeMap;

use cadmpeg_core::bytes::find_iter;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::part21::lex::{Lexer, Token, TokenKind};
use cadmpeg_ir::part21::strings::{decode, DirectText};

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

    /// Whether the header names the Alibre schema.
    pub(crate) fn is_alibre(&self) -> bool {
        self.schemas.iter().any(|name| name == "ALIBRE_SCHEMA")
    }
}

/// The text of the stored octets of a string. The octets themselves are the
/// text where a reverse solidus starts no escape.
fn text(stored: &[u8]) -> Result<String, CodecError> {
    let doubled_quotes = find_iter(stored, b"''").count();
    if stored.len() - doubled_quotes > MAX_STRING_OCTETS {
        return Err(CodecError::malformed(format_args!(
            "STEP_DATA string exceeds {MAX_STRING_OCTETS} octets (MAX_STRING_OCTETS)"
        )));
    }
    Ok(decode(stored, DirectText::Latin1).unwrap_or_else(|_| {
        let letters: String = stored.iter().map(|byte| char::from(*byte)).collect();
        letters.replace("''", "'")
    }))
}

fn instance_number(id: u64) -> Result<u32, CodecError> {
    u32::try_from(id)
        .map_err(|_| CodecError::malformed("STEP_DATA instance number does not fit 32 bits"))
}

struct Reader<'a, 'ctx, 'arena> {
    lexer: Lexer<'a, 'ctx, 'arena>,
    ctx: &'ctx DecodeContext<'arena>,
    /// The parameters read since the last instance began.
    parameters: usize,
}

impl Reader<'_, '_, '_> {
    fn token(&mut self) -> Result<Token, CodecError> {
        match self.lexer.next_token() {
            Ok(Some(token)) => Ok(token),
            Ok(None) => Err(CodecError::malformed(
                "STEP_DATA ends without the ENDSEC of the DATA section",
            )),
            Err(error) => {
                let message = format!("STEP_DATA {error}");
                Err(error
                    .into_resource_error()
                    .unwrap_or_else(|| CodecError::malformed(message)))
            }
        }
    }

    fn require(&mut self, kind: &TokenKind, what: &str) -> Result<(), CodecError> {
        let token = self.token()?;
        if token.kind == *kind {
            Ok(())
        } else {
            Err(CodecError::malformed(format_args!(
                "STEP_DATA expects {what} at byte {}",
                token.span.start
            )))
        }
    }

    /// The schema names of the header, through the start of the `DATA` section.
    fn header(&mut self) -> Result<Vec<String>, CodecError> {
        let mut schemas = Vec::new();
        let mut in_schema = false;
        loop {
            match self.token()?.kind {
                TokenKind::Name(name) if name == "FILE_SCHEMA" => in_schema = true,
                TokenKind::Name(name) if name == "DATA" => {
                    self.require(&TokenKind::Semicolon, "';' after DATA")?;
                    return Ok(schemas);
                }
                TokenKind::String(stored) if in_schema => schemas.push(text(&stored)?),
                TokenKind::Semicolon => in_schema = false,
                _ => {}
            }
        }
    }

    fn value(&mut self, token: Token, depth: usize) -> Result<Value, CodecError> {
        if depth > MAX_DEPTH {
            return Err(CodecError::malformed("STEP_DATA nests lists too deeply"));
        }
        self.parameters += 1;
        if self.parameters > MAX_INSTANCE_PARAMETERS {
            return Err(CodecError::malformed(format_args!(
                "STEP_DATA instance holds more than {MAX_INSTANCE_PARAMETERS} parameters (MAX_INSTANCE_PARAMETERS)"
            )));
        }
        match token.kind {
            TokenKind::Omitted | TokenKind::Derived => Ok(Value::Null),
            TokenKind::Integer(value) => Ok(Value::Int(value)),
            TokenKind::Real(value) => Ok(Value::Real(value.get())),
            TokenKind::String(stored) => Ok(Value::Str(text(&stored)?)),
            TokenKind::Enumeration(word) => Ok(Value::Enum(word)),
            TokenKind::Instance(id) => Ok(Value::Ref(instance_number(id)?)),
            TokenKind::LParen => Ok(Value::List(self.list(depth)?)),
            TokenKind::Name(name) => {
                self.require(&TokenKind::LParen, "the arguments of a typed parameter")?;
                Ok(Value::Typed(name, self.list(depth)?))
            }
            _ => Err(CodecError::malformed(format_args!(
                "STEP_DATA parameter is not valid at byte {}",
                token.span.start
            ))),
        }
    }

    /// The parameters after an opening parenthesis, through the closing one.
    fn list(&mut self, depth: usize) -> Result<Vec<Value>, CodecError> {
        let mut items = Vec::new();
        let mut token = self.token()?;
        if token.kind == TokenKind::RParen {
            return Ok(items);
        }
        loop {
            items.push(self.value(token, depth + 1)?);
            let next = self.token()?;
            match next.kind {
                TokenKind::Comma => token = self.token()?,
                TokenKind::RParen => return Ok(items),
                _ => {
                    return Err(CodecError::malformed(format_args!(
                        "STEP_DATA list is not closed at byte {}",
                        next.span.start
                    )))
                }
            }
        }
    }

    /// The partial records of a complex instance after its opening
    /// parenthesis, through the closing one. A partial record is a name and
    /// its parenthesized arguments, and the records have no separator.
    fn partial_records(&mut self) -> Result<Vec<(String, Vec<Value>)>, CodecError> {
        let mut parts = Vec::new();
        loop {
            let token = self.token()?;
            match token.kind {
                TokenKind::RParen => break,
                TokenKind::Name(name) => {
                    self.require(&TokenKind::LParen, "the arguments of a partial record")?;
                    if parts.len() >= MAX_INSTANCE_PARAMETERS {
                        return Err(CodecError::malformed(
                            "STEP_DATA complex instance exceeds MAX_INSTANCE_PARAMETERS partial records",
                        ));
                    }
                    self.ctx
                        .charge_entities(1, "admit STEP_DATA partial record")?;
                    parts.push((name, self.list(0)?));
                }
                _ => {
                    return Err(CodecError::malformed(format_args!(
                        "STEP_DATA complex instance is not closed at byte {}",
                        token.span.start
                    )))
                }
            }
        }
        if parts.is_empty() {
            return Err(CodecError::malformed(
                "STEP_DATA complex instance has no partial record",
            ));
        }
        Ok(parts)
    }

    /// The instance `#id` after its number, through its semicolon.
    fn instance(&mut self, id: u32) -> Result<Instance, CodecError> {
        self.require(&TokenKind::Equals, "'=' after an instance number")?;
        self.parameters = 0;
        let token = self.token()?;
        let instance = match token.kind {
            TokenKind::LParen => Instance {
                id,
                name: String::new(),
                args: Vec::new(),
                parts: self.partial_records()?,
            },
            TokenKind::Name(name) => {
                self.require(&TokenKind::LParen, "the arguments of an instance")?;
                Instance {
                    id,
                    name,
                    args: self.list(0)?,
                    parts: Vec::new(),
                }
            }
            _ => {
                return Err(CodecError::malformed(format_args!(
                    "STEP_DATA instance #{id} has no entity name at byte {}",
                    token.span.start
                )))
            }
        };
        self.require(&TokenKind::Semicolon, "';' after an instance")?;
        self.ctx.charge_entities(1, "admit STEP_DATA instance")?;
        self.ctx.charge_entities(
            u64::try_from(self.parameters).map_err(|_| {
                CodecError::malformed("STEP_DATA parameter count does not fit 64 bits")
            })?,
            "admit STEP_DATA parameters",
        )?;
        Ok(instance)
    }
}

/// Reads the schema names and the entity instances of a Part 21 stream.
pub(crate) fn parse(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<Part21, CodecError> {
    let mut reader = Reader {
        lexer: Lexer::new(bytes, ctx),
        ctx,
        parameters: 0,
    };
    let schemas = reader.header()?;
    let mut instances = BTreeMap::new();
    // A stream cut at an instance boundary has no ENDSEC and is refused, not
    // taken for a complete section.
    loop {
        let token = reader.token()?;
        match token.kind {
            TokenKind::Instance(id) => {
                let id = instance_number(id)?;
                if instances.insert(id, reader.instance(id)?).is_some() {
                    return Err(CodecError::malformed(format_args!(
                        "STEP_DATA repeats instance #{id}"
                    )));
                }
            }
            TokenKind::Name(name) if name == "ENDSEC" => {
                reader.require(&TokenKind::Semicolon, "';' after ENDSEC")?;
                return Ok(Part21 { schemas, instances });
            }
            _ => {
                return Err(CodecError::malformed(format_args!(
                    "STEP_DATA has no instance and no ENDSEC at byte {}",
                    token.span.start
                )))
            }
        }
    }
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
    fn a_string_holds_the_characters_of_its_escapes() {
        let part = with_ctx(|ctx| {
            parse(
                ctx,
                b"DATA;#1=A('\\X\\B0','\\X2\\2205\\X0\\','C:\\\\caf\\X\\E9.AD_PRT','cut\r\nline','C:\\part''s');ENDSEC;",
            )
            .unwrap()
        });
        let texts: Vec<_> = part
            .get(1)
            .unwrap()
            .args
            .iter()
            .map(|value| value.as_str().unwrap())
            .collect();
        assert_eq!(
            texts,
            [
                "\u{b0}",
                "\u{2205}",
                "C:\\caf\u{e9}.AD_PRT",
                "cutline",
                "C:\\part's"
            ]
        );
    }

    #[test]
    fn the_data_section_starts_at_its_own_keyword() {
        let part = with_ctx(|ctx| {
            parse(
                ctx,
                b"ISO-10303-21;HEADER;/* DATA; */FILE_NAME('DATA;','',(''),(''),'','','');\
                  FILE_SCHEMA(('ALIBRE_SCHEMA'));ENDSEC;DATA;#1=A(1\n2);ENDSEC;",
            )
            .unwrap()
        });
        assert!(part.is_alibre());
        assert_eq!(part.schemas, ["ALIBRE_SCHEMA"]);
        assert_eq!(part.get(1).unwrap().arg(0), Some(&Value::Int(12)));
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

    #[test]
    fn an_integer_beyond_i32_reads_as_a_real() {
        assert_eq!(Value::Int(10_000_000_000).as_real(), Some(1e10));
    }
}
