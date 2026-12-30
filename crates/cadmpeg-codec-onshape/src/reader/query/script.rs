// SPDX-License-Identifier: Apache-2.0
//! The plain-text form of a stored query: `var` bindings of `sketchEntityQuery` and `makeQuery`
//! calls (`dummyQuery` among them) that end in `query = <expression>;`. It states the value that the compressed form
//! expands to, so both forms feed one region reader.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

// resource-cap: MAX_TOKENS = 2
const MAX_TOKENS: usize = crate::archive::ROWS * 16;

use cadmpeg_core::serde_erase::json;
use serde_json::{Map, Value};

use crate::reader::refusal::{Reading, Refusal};

const CACHE_BYTES: usize = 4 * 1024 * 1024;

fn refused() -> Refusal {
    Refusal::form("this stored query expression is not supported yet")
}

pub(super) fn is_script(source: &str) -> bool {
    !source.contains("qCompressed(")
        && (source.contains("makeQuery(")
            || source.contains("sketchEntityQuery(")
            || source.contains("dummyQuery("))
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Word(String),
    Text(String),
    Number(String),
    Punct(char),
}

fn tokens(source: &str) -> Reading<Vec<Token>> {
    let mut out = Vec::new();
    let mut chars = source.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '"' {
            chars.next();
            let mut text = String::new();
            loop {
                match chars.next().ok_or_else(refused)? {
                    '"' => break,
                    '\\' => match chars.next().ok_or_else(refused)? {
                        '"' => text.push('"'),
                        '\\' => text.push('\\'),
                        '/' => text.push('/'),
                        'n' => text.push('\n'),
                        't' => text.push('\t'),
                        'r' => text.push('\r'),
                        _ => return Err(refused()),
                    },
                    other => text.push(other),
                }
            }
            out.push(Token::Text(text));
        } else if c.is_ascii_alphabetic() || c == '_' {
            let mut word = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_ascii_alphanumeric() || c == '_' || c == '.' {
                    word.push(c);
                    chars.next();
                } else {
                    break;
                }
            }
            out.push(Token::Word(word));
        } else if c.is_ascii_digit() || c == '-' {
            let mut number = String::new();
            number.push(c);
            chars.next();
            while let Some(&c) = chars.peek() {
                if c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-') {
                    number.push(c);
                    chars.next();
                } else {
                    break;
                }
            }
            out.push(Token::Number(number));
        } else if matches!(
            c,
            '{' | '}' | '[' | ']' | '(' | ')' | ',' | ';' | '=' | '+' | ':'
        ) {
            out.push(Token::Punct(c));
            chars.next();
        } else {
            return Err(refused());
        }
        if out.len() > MAX_TOKENS {
            return Err("the stored query exceeds the row limit".into());
        }
    }
    Ok(out)
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    vars: BTreeMap<String, (Value, usize)>,
    nodes: usize,
    cached: usize,
}

pub(super) fn resolved(source: &str) -> Reading<Value> {
    let mut parser = Parser {
        tokens: tokens(source)?,
        at: 0,
        vars: BTreeMap::new(),
        nodes: 0,
        cached: 0,
    };
    parser.program()
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn punct(&mut self, c: char) -> bool {
        if self.peek() == Some(&Token::Punct(c)) {
            if let Some(next) = self.at.checked_add(1) {
                self.at = next;
                return true;
            }
        }
        false
    }

    fn expect(&mut self, c: char) -> Reading<()> {
        if self.punct(c) {
            Ok(())
        } else {
            Err(refused())
        }
    }

    fn word(&mut self, word: &str) -> bool {
        if self.peek() == Some(&Token::Word(word.to_owned())) {
            if let Some(next) = self.at.checked_add(1) {
                self.at = next;
                return true;
            }
        }
        false
    }

    fn program(&mut self) -> Reading<Value> {
        let braced = self.punct('{');
        let mut result = None;
        loop {
            if self.word("var") {
                let Some(Token::Word(name)) = self.peek().cloned() else {
                    return Err(refused());
                };
                self.at = self.at.checked_add(1).ok_or_else(refused)?;
                self.expect('=')?;
                let value = self.expression(0)?;
                self.expect(';')?;
                let size = json::to_vec(&value).map_err(|_| refused())?.len();
                if self.vars.insert(name, (value, size)).is_some()
                    || self.vars.len() > crate::archive::ROWS
                {
                    return Err(refused());
                }
            } else if self.word("query") {
                self.expect('=')?;
                result = Some(self.expression(0)?);
                self.expect(';')?;
                break;
            } else {
                break;
            }
        }
        if braced {
            self.expect('}')?;
        }
        if self.at != self.tokens.len() {
            return Err(refused());
        }
        result.ok_or_else(refused)
    }

    fn expression(&mut self, depth: usize) -> Reading<Value> {
        self.nodes = self.nodes.checked_add(1).ok_or_else(refused)?;
        if depth > 64 || self.nodes > crate::archive::ROWS {
            return Err("the stored query exceeds the nesting or row limit".into());
        }
        let next_depth = depth.checked_add(1).ok_or_else(refused)?;
        let token = self.peek().cloned().ok_or_else(refused)?;
        self.at = self.at.checked_add(1).ok_or_else(refused)?;
        match token {
            Token::Text(text) => Ok(Value::String(text)),
            Token::Number(number) => {
                let whole = number.strip_suffix(".0").unwrap_or(&number);
                if let Ok(integer) = whole.parse::<i64>() {
                    return Ok(Value::from(integer));
                }
                let value: f64 = number.parse().map_err(|_| refused())?;
                serde_json::Number::from_f64(value)
                    .map(Value::Number)
                    .ok_or_else(refused)
            }
            Token::Punct('[') => {
                let mut items = Vec::new();
                while !self.punct(']') {
                    if !items.is_empty() {
                        self.expect(',')?;
                    }
                    items.push(self.expression(next_depth)?);
                }
                Ok(Value::Array(items))
            }
            Token::Punct('{') => {
                let mut map = Map::new();
                while !self.punct('}') {
                    if !map.is_empty() {
                        self.expect(',')?;
                    }
                    let Some(Token::Text(key)) = self.peek().cloned() else {
                        return Err(refused());
                    };
                    self.at = self.at.checked_add(1).ok_or_else(refused)?;
                    self.expect(':')?;
                    let value = self.expression(next_depth)?;
                    if map.insert(key, value).is_some() {
                        return Err("the stored query repeats a field".into());
                    }
                }
                Ok(Value::Object(map))
            }
            Token::Word(word) => self.word_expression(&word, depth),
            Token::Punct(_) => Err(refused()),
        }
    }

    fn word_expression(&mut self, word: &str, depth: usize) -> Reading<Value> {
        match word {
            "true" => return Ok(Value::Bool(true)),
            "false" => return Ok(Value::Bool(false)),
            "id" => {
                self.expect('+')?;
                return match self.peek().cloned() {
                    Some(Token::Text(text)) => {
                        self.at = self.at.checked_add(1).ok_or_else(refused)?;
                        Ok(Value::String(text))
                    }
                    _ => Err(refused()),
                };
            }
            _ => {}
        }
        if let Some(kind) = word.strip_prefix("EntityType.") {
            return Ok(Value::String(kind.to_owned()));
        }
        if !self.punct('(') {
            let (value, size) = self.vars.get(word).cloned().ok_or_else(refused)?;
            self.cached = self.cached.checked_add(size).ok_or_else(refused)?;
            if self.cached > CACHE_BYTES {
                return Err("the stored query exceeds the reference limit".into());
            }
            return Ok(value);
        }
        let next_depth = depth.checked_add(1).ok_or_else(refused)?;
        let mut args = Vec::new();
        while !self.punct(')') {
            if !args.is_empty() {
                self.expect(',')?;
            }
            args.push(self.expression(next_depth)?);
        }
        call(word, &args)
    }
}

fn string(value: &Value) -> Reading<&str> {
    value.as_str().ok_or_else(refused)
}

fn call(name: &str, args: &[Value]) -> Reading<Value> {
    let mut object = Map::new();
    match (name, args) {
        ("makeId", [id]) => return Ok(Value::String(string(id)?.to_owned())),
        ("sketchEntityQuery", [operation, entity, id]) => {
            string(operation)?;
            object.insert("queryType".into(), "SKETCH_ENTITY".into());
            object.insert("entityType".into(), string(entity)?.into());
            object.insert("historyType".into(), "CREATION".into());
            object.insert("operationId".into(), Value::Array(vec![operation.clone()]));
            object.insert("sketchEntityId".into(), string(id)?.into());
        }
        ("makeQuery", [operation, query_type, entity, extra @ ..]) if extra.len() <= 1 => {
            string(operation)?;
            object.insert("queryType".into(), string(query_type)?.into());
            object.insert("entityType".into(), string(entity)?.into());
            object.insert("historyType".into(), "CREATION".into());
            object.insert("operationId".into(), Value::Array(vec![operation.clone()]));
            if let Some(extra) = extra.first() {
                for (key, value) in extra.as_object().ok_or_else(refused)? {
                    if object.insert(key.clone(), value.clone()).is_some() {
                        return Err("the stored query repeats a field".into());
                    }
                }
            }
        }
        ("dummyQuery", [operation, entity, ..]) if args.len() <= 3 => {
            string(operation)?;
            object.insert("queryType".into(), "DUMMY".into());
            object.insert("entityType".into(), string(entity)?.into());
            object.insert("historyType".into(), "CREATION".into());
            object.insert("operationId".into(), Value::Array(vec![operation.clone()]));
            if let Some(position) = args.get(2) {
                if !position.is_number() {
                    return Err(refused());
                }
                object.insert("dummyParameter".into(), position.clone());
            }
        }
        ("topologyDisambiguation", [entities]) => {
            object.insert("disambiguationType".into(), "TOPOLOGY".into());
            object.insert("entities".into(), entities.clone());
        }
        _ => return Err(refused()),
    }
    Ok(Value::Object(object))
}
