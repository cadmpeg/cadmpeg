// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::parameter::{Token, TokenValue};
use cadmpeg_ir::native::bytes::NativeBytes;

/// The record of the comma-separated `parameters`, where an empty field is
/// omitted and a word is a string.
fn record(parameters: &str) -> ParameterRecord {
    let tokens = parameters
        .split(',')
        .map(|field| Token {
            value: match field.parse() {
                Ok(value) => TokenValue::Integer(value),
                Err(_) if field.is_empty() => TokenValue::Omitted,
                Err(_) => TokenValue::String(NativeBytes::from(field.as_bytes().to_vec())),
            },
            span: 0..0,
        })
        .collect::<Vec<_>>();
    ParameterRecord::from_test_tokens(1, 1..2, Vec::new(), tokens.len(), tokens, Vec::new())
}

/// The place and the count of each attribute, and the end of the last one.
type Walked = (Vec<(usize, Option<usize>)>, usize);

fn walk(parameters: &str, form: i64) -> Option<Walked> {
    let record = record(parameters);
    let (attributes, end) = attributes(&record, form, record.parameter_end())?;
    let attributes = attributes
        .iter()
        .map(|attribute| (attribute.at, attribute.count));
    Some((attributes.collect(), end))
}

#[test]
fn each_form_places_its_values_after_the_count() {
    let plain = Some((vec![(4, Some(2)), (7, Some(1))], 10));
    assert_eq!(walk("322,name,1,2,10,1,2,11,1,", 0), plain);
    let valued = Some((vec![(4, Some(2)), (9, Some(1))], 13));
    assert_eq!(walk("322,name,1,2,10,1,2,5,6,11,1,,7", 1), valued);
    let shown = Some((vec![(4, Some(2)), (11, Some(1))], 16));
    assert_eq!(walk("322,name,1,2,10,1,2,5,0,6,0,11,1,1,7,0", 2), shown);
}

#[test]
fn the_end_of_the_record_defaults_the_last_field_alone() {
    assert_eq!(walk("322,name,1,1,10,1", 0), Some((vec![(4, Some(1))], 7)));
    assert_eq!(
        walk("322,name,1,1,10,1,1,7", 2),
        Some((vec![(4, Some(1))], 9))
    );
    assert_eq!(walk("322,name,1,2,10,1", 0), None);
    assert_eq!(walk("322,name,1,1,10,1", 1), None);
    assert_eq!(walk("322,name,1,1,10,1,2,7", 1), None);
}

#[test]
fn a_definition_without_values_keeps_an_attribute_of_no_usable_count() {
    assert_eq!(
        walk("322,name,1,2,10,1,-1,11,1,1", 0),
        Some((vec![(4, None), (7, Some(1))], 10))
    );
    assert_eq!(walk("322,name,1,1,10,1,-1", 1), None);
    let definition = record("322,name,1,2,10,1,-1,11,1,1");
    assert_eq!(
        values_per_row(&definition, definition.parameter_end()),
        Err(UnstatableAttributeTable::ValueCount { attribute: 0 })
    );
}

#[test]
fn an_instance_holds_whole_rows() {
    let rows = |parameters: &str, form| {
        let record = record(parameters);
        instance_values(&record, form, 2, record.parameter_end())
    };
    assert_eq!(rows("422,7,8", 0), Ok(1..3));
    assert_eq!(rows("422,2,7,8,9,10", 1), Ok(2..6));
    assert_eq!(rows("422,0", 1), Ok(2..2));
    assert_eq!(
        rows("422,2,7,8,9", 1),
        Err(UnstatableAttributeTable::RowsNotHeld {
            declared: 2,
            available: 3
        })
    );
    assert_eq!(
        rows("422,name,7,8", 1),
        Err(UnstatableAttributeTable::RowCount)
    );
}
