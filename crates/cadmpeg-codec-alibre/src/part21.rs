// SPDX-License-Identifier: Apache-2.0
//! Reader for the ISO 10303-21 text of the `STEP_DATA` stream.
//!
//! The reader admits the simple entity instances `#n=NAME(arguments);` of the
//! `DATA` section, with the parameter forms the Alibre schema writes: null
//! `$`, omitted `*`, integers, reals, strings, enumerations, instance
//! references, lists, and typed parameters. It also admits the complex entity
//! instance `#n=( NAME(arguments) NAME(arguments) ... );` of the external
//! mapping of ISO 10303-21, whose partial records follow one another with no
//! separator. A statement that breaks the grammar is left out and named in
//! [`Part21::unread`]. A text whose statements have no known end is refused.

use std::collections::btree_map::Entry;
use std::collections::BTreeMap;
use std::ops::Range;

use cadmpeg_core::bytes::{find, find_iter};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::part21::lex::{LexError, Lexer, LiteralAdmission, Token, TokenKind};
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
/// Most statements that [`Unread`] names.
// resource-cap: MAX_UNREAD_EXAMPLES = 4
const MAX_UNREAD_EXAMPLES: usize = 16;

const NO_ENDSEC: &str = "STEP_DATA ends without the ENDSEC of the DATA section";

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

/// The statements that do not read and that the reader leaves out.
#[derive(Debug, Default)]
pub(crate) struct Unread {
    count: usize,
    /// The first [`MAX_UNREAD_EXAMPLES`] of them, each with its reason.
    examples: Vec<String>,
}

impl Unread {
    fn leave_out(&mut self, statement: &str, reason: &str) {
        self.count += 1;
        if self.examples.len() < MAX_UNREAD_EXAMPLES {
            self.examples.push(format!("{statement} ({reason})"));
        }
    }

    /// The text of one loss for all of them, when there is one.
    pub(crate) fn message(&self) -> Option<String> {
        let more = match self.count - self.examples.len() {
            0 => String::new(),
            more => format!(" and {more} more"),
        };
        (self.count > 0).then(|| {
            format!(
                "{} statement(s) of the STEP_DATA stream do not read and are left out: {}{more}",
                self.count,
                self.examples.join("; ")
            )
        })
    }
}

/// The instances of a `DATA` section and the schema names of the header.
#[derive(Debug, Default)]
pub(crate) struct Part21 {
    pub(crate) schemas: Vec<String>,
    pub(crate) instances: BTreeMap<u32, Instance>,
    pub(crate) unread: Unread,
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

fn token_error(error: LexError) -> CodecError {
    let message = format!("STEP_DATA {error}");
    error
        .into_resource_error()
        .unwrap_or_else(|| CodecError::malformed(message))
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
            Ok(None) => Err(CodecError::malformed(NO_ENDSEC)),
            Err(error) => Err(token_error(error)),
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
    ///
    /// A header whose tokens do not lead to the `DATA` section is searched for
    /// the letters of `FILE_SCHEMA` and `DATA;`, and `unread` names it.
    fn header(&mut self, unread: &mut Unread) -> Result<Vec<String>, CodecError> {
        const DATA: &[u8] = b"DATA;";
        let mut schemas = Vec::new();
        let reason = match self.header_statements(&mut schemas) {
            Ok(()) => return Ok(schemas),
            Err(CodecError::Malformed(reason)) => reason,
            Err(error) => return Err(error),
        };
        let input = self.lexer.input();
        let Some(data) = find(input, DATA) else {
            return Err(CodecError::malformed("STEP_DATA has no DATA section"));
        };
        unread.leave_out("the header", &reason);
        schemas.clear();
        if let Some(schema) = find(&input[..data], b"FILE_SCHEMA") {
            self.lexer.seek(schema);
            match self.header_statements(&mut schemas) {
                Ok(()) | Err(CodecError::Malformed(_)) => {}
                Err(error) => return Err(error),
            }
        }
        self.lexer.seek(data + DATA.len());
        Ok(schemas)
    }

    /// Adds the names of `FILE_SCHEMA` to `schemas`, through the start of the
    /// `DATA` section.
    fn header_statements(&mut self, schemas: &mut Vec<String>) -> Result<(), CodecError> {
        let mut in_schema = false;
        loop {
            match self.token()?.kind {
                TokenKind::Name(name) if name == "FILE_SCHEMA" => in_schema = true,
                TokenKind::Name(name) if name == "DATA" => {
                    return self.require(&TokenKind::Semicolon, "';' after DATA");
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
            TokenKind::UninterpretedLiteral(_) => {
                let at = token.span.start;
                self.long_integer(token.span)
                    .map(Value::Real)
                    .ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "STEP_DATA literal is not valid at byte {at}"
                        ))
                    })
            }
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

    /// The nearest real of the integer at `span`, which is outside 64 bits.
    fn long_integer(&self, span: Range<usize>) -> Option<f64> {
        let literal: String = self.lexer.input()[span]
            .iter()
            .filter(|byte| !byte.is_ascii_control())
            .map(|byte| char::from(*byte))
            .collect();
        let digits = literal.strip_prefix(['+', '-']).unwrap_or(&literal);
        if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        literal.parse().ok().filter(|value: &f64| value.is_finite())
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

    /// The instance that `first` starts, or `None` for the end of the section.
    fn statement(&mut self, first: Token) -> Result<Option<Instance>, CodecError> {
        match first.kind {
            TokenKind::Instance(id) => self.instance(instance_number(id)?).map(Some),
            TokenKind::Name(name) if name == "ENDSEC" => {
                self.require(&TokenKind::Semicolon, "';' after ENDSEC")?;
                Ok(None)
            }
            _ => Err(CodecError::malformed(format_args!(
                "STEP_DATA has no instance and no ENDSEC at byte {}",
                first.span.start
            ))),
        }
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
///
/// Of the statements that state one instance number, the first that reads
/// stands.
pub(crate) fn parse(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<Part21, CodecError> {
    let mut reader = Reader {
        lexer: Lexer::new(bytes, ctx),
        ctx,
        parameters: 0,
    };
    reader
        .lexer
        .set_literal_admission(LiteralAdmission::Metadata);
    let mut unread = Unread::default();
    let schemas = reader.header(&mut unread)?;
    let mut instances = BTreeMap::new();
    loop {
        let (start, number, statement) = match reader.lexer.next_token() {
            Ok(Some(token)) => {
                let number = match token.kind {
                    TokenKind::Instance(number) => Some(number),
                    _ => None,
                };
                (token.span.start, number, reader.statement(token))
            }
            // A stream cut at an instance boundary has no ENDSEC and is
            // refused, not taken for a complete section.
            Ok(None) => return Err(CodecError::malformed(NO_ENDSEC)),
            Err(error) => (error.offset(), None, Err(token_error(error))),
        };
        let reason = match statement {
            Ok(None) => {
                return Ok(Part21 {
                    schemas,
                    instances,
                    unread,
                })
            }
            Ok(Some(instance)) => match instances.entry(instance.id) {
                Entry::Vacant(entry) => {
                    entry.insert(instance);
                    continue;
                }
                Entry::Occupied(_) => "STEP_DATA repeats the instance number".to_owned(),
            },
            Err(CodecError::Malformed(reason)) => reason,
            Err(error) => return Err(error),
        };
        let label = number.map_or_else(|| format!("byte {start}"), |number| format!("#{number}"));
        unread.leave_out(&label, &reason);
        let end = reader.lexer.statement_end(start).map_err(token_error)?;
        reader.lexer.seek(end);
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

    /// Whether `record`, which states instance 1, reads. The instances around it
    /// read in both cases, and a record that does not read is named.
    #[track_caller]
    fn reads(ctx: &DecodeContext<'_>, record: &str) -> bool {
        let text = format!("DATA;#7=BEFORE();{record}#8=AFTER(#1);ENDSEC;");
        let part = parse(ctx, text.as_bytes()).unwrap();
        assert!(part.of(7, "BEFORE").is_some());
        assert_eq!(part.of(8, "AFTER").unwrap().arg(0), Some(&Value::Ref(1)));
        let read = part.get(1).is_some();
        assert_eq!(part.instances.len(), 2 + usize::from(read));
        assert_eq!(part.unread.count, usize::from(!read));
        assert_eq!(
            part.unread
                .message()
                .is_some_and(|message| message.contains(": #1 (")),
            !read
        );
        read
    }

    #[test]
    fn leaves_out_the_copy_of_an_instance_and_deep_nesting() {
        with_ctx(|ctx| {
            let part = parse(ctx, b"DATA;#1=A();#1=B();#2=C();ENDSEC;").unwrap();
            assert!(part.of(1, "A").is_some());
            assert!(part.of(2, "C").is_some());
            assert_eq!(part.unread.count, 1);
            let deep = format!("#1=A({}{});", "(".repeat(40), ")".repeat(40));
            assert!(!reads(ctx, &deep));
        });
    }

    #[test]
    fn leaves_out_a_record_with_a_defect_and_reads_the_others() {
        with_ctx(|ctx| {
            assert!(reads(ctx, "#1=A(.T.);"));
            for record in [
                "#1=A(.T);",
                "#1=A(1,,2);",
                "#1=A(1.0E);",
                "#1=A(\"0F);\");",
                "#1 A();",
                "#1=A(&);",
                "#1=A('x;')",
            ] {
                assert!(!reads(ctx, record), "{record}");
            }
            // A statement that names no instance.
            let part = parse(ctx, b"DATA;#0=A();?;WORD;#2=C();ENDSEC;").unwrap();
            assert!(part.of(2, "C").is_some());
            assert_eq!(part.instances.len(), 1);
            assert_eq!(part.unread.count, 3);
            // A string or a comment that is not closed hides where its statement ends.
            assert!(parse(ctx, b"DATA;#1=A('x);#2=C();ENDSEC;").is_err());
            assert!(parse(ctx, b"DATA;#1=A();/* #2=C();ENDSEC;").is_err());
        });
    }

    #[test]
    fn names_a_bounded_number_of_the_statements_it_leaves_out() {
        let text = format!("DATA;{}ENDSEC;", "#1=;".repeat(MAX_UNREAD_EXAMPLES + 3));
        let part = with_ctx(|ctx| parse(ctx, text.as_bytes()).unwrap());
        assert_eq!(part.unread.count, MAX_UNREAD_EXAMPLES + 3);
        assert_eq!(part.unread.examples.len(), MAX_UNREAD_EXAMPLES);
        assert!(part.unread.message().unwrap().ends_with(" and 3 more"));
    }

    #[test]
    fn a_header_with_a_defect_still_names_its_schema_and_its_data() {
        with_ctx(|ctx| {
            for header in [
                "HEADER;FILE_NAME(?);FILE_SCHEMA(('ALIBRE_SCHEMA'));ENDSEC;",
                "HEADER;FILE_SCHEMA(('ALIBRE_SCHEMA'));FILE_NAME(?);ENDSEC;",
                // The apostrophe of a name that is not doubled.
                "HEADER;FILE_NAME('it's','',(''),(''),'','','');FILE_SCHEMA(('ALIBRE_SCHEMA'));ENDSEC;",
            ] {
                let text = format!("{header}DATA;#1=A();ENDSEC;");
                let part = parse(ctx, text.as_bytes()).unwrap();
                assert_eq!(part.schemas, ["ALIBRE_SCHEMA"], "{header}");
                assert!(part.of(1, "A").is_some(), "{header}");
                let message = part.unread.message().unwrap();
                assert!(message.contains(": the header ("), "{message}");
            }
            assert!(parse(ctx, b"HEADER;FILE_NAME(?);ENDSEC;").is_err());
        });
    }

    #[test]
    fn an_integer_outside_64_bits_reads_as_its_nearest_real() {
        let part = with_ctx(|ctx| {
            parse(
                ctx,
                b"DATA;#1=A(9223372036854775807,9223372036854775808,-1234567\n8901234567890);ENDSEC;",
            )
            .unwrap()
        });
        assert_eq!(
            part.get(1).unwrap().args,
            [
                Value::Int(i64::MAX),
                Value::Real(9_223_372_036_854_775_808.0),
                Value::Real(-1.234_567_890_123_456_8e19),
            ]
        );
        assert_eq!(part.unread.message(), None);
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
            let list = |count| vec!["1"; count].join(",");
            assert!(!reads(
                ctx,
                &format!("#1=A({});", list(MAX_INSTANCE_PARAMETERS + 1))
            ));
            assert!(reads(
                ctx,
                &format!("#1=A({});", list(MAX_INSTANCE_PARAMETERS - 1))
            ));
            let string = |octets| "x".repeat(octets);
            assert!(!reads(
                ctx,
                &format!("#1=A('{}');", string(MAX_STRING_OCTETS + 1))
            ));
            assert!(reads(
                ctx,
                &format!("#1=A('{}');", string(MAX_STRING_OCTETS))
            ));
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
    fn leaves_out_a_malformed_complex_instance() {
        with_ctx(|ctx| {
            for (record, defect) in [
                ("#1=(A() B();", "not closed"),
                ("#1=(A() B);", "a partial record without its arguments"),
                ("#1=(A(),B());", "a separator between the partial records"),
                ("#1=( );", "no partial record"),
                ("#1=(A() B())", "no terminating semicolon"),
            ] {
                assert!(!reads(ctx, record), "{defect}");
            }
            assert!(reads(ctx, "#1=(A() B());"));
        });
    }

    #[test]
    fn counts_the_parameters_of_a_complex_instance() {
        with_ctx(|ctx| {
            let many = vec!["1"; MAX_INSTANCE_PARAMETERS + 1].join(",");
            assert!(!reads(ctx, &format!("#1=(A({many}) B());")));
            // The parameters of every partial record count together.
            let half = vec!["1"; MAX_INSTANCE_PARAMETERS / 2 + 1].join(",");
            assert!(!reads(ctx, &format!("#1=(A({half}) B({half}));")));
            let deep = format!("#1=(A({}{}));", "(".repeat(40), ")".repeat(40));
            assert!(!reads(ctx, &deep));
        });
    }

    #[test]
    fn bounds_escaped_quotes_in_strings() {
        with_ctx(|ctx| {
            let quotes = |count| format!("#1=A('{}');", "''".repeat(count));
            assert!(reads(ctx, &quotes(MAX_STRING_OCTETS)));
            assert!(!reads(ctx, &quotes(MAX_STRING_OCTETS + 1)));
        });
    }

    #[test]
    fn bounds_empty_complex_partial_records() {
        with_ctx(|ctx| {
            let records = |count| format!("#1=({});", "A()".repeat(count));
            assert!(reads(ctx, &records(MAX_INSTANCE_PARAMETERS)));
            assert!(!reads(ctx, &records(MAX_INSTANCE_PARAMETERS + 1)));
        });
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
