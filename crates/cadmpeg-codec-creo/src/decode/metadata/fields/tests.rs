// SPDX-License-Identifier: Apache-2.0
use super::*;

#[test]
fn numeric_arrays_before_the_table_and_grouped_form_three_have_exact_bounds() {
    let mut bytes = b"\xe0\x00Sld_LargeText\0\xe3\xe0\x02transf_to_local\0\xf9\x04\x03\x0f\x18\xe5\x0f\x18\xe5\x0f\x18\xe5\xe0\x00next\0\xe1".to_vec();
    let mut walker = Walker::new(View::over_retained(&bytes)).unwrap();
    walker.event().unwrap();
    assert!(matches!(walker.event(), Some((_, Token::Values(_)))));
    let (field, token) = walker.event().unwrap();
    assert_eq!(
        (walker.name(field), token),
        (Some(&b"next"[..]), Token::Null)
    );
    bytes.truncate(
        bytes
            .len()
            .checked_sub(b"\xe0\x00next\0\xe1".len())
            .unwrap()
            .checked_sub(1)
            .unwrap(),
    );
    let mut walker = Walker::new(View::over_retained(&bytes)).unwrap();
    walker.event().unwrap();
    assert!(walker.event().is_none());
    let mut scalar = View::over_retained(b"\x2b\xf0\0\0");
    assert!(
        matches!(attributes::real(&mut scalar), Some(Value::Real(Some(value))) if value == 1.0)
    );
    assert!(scalar.unread().is_empty());
    assert!(attributes::real(&mut View::over_retained(b"\x2b\xf0\0")).is_none());
}

#[test]
fn an_array_reads_a_zero_repeat_count_as_no_element() {
    let bytes = b"\xe0\x00T\0\xe3\xe0\x01n\0\xf8\x02\x05\xe7\x00\x06";
    let mut walker = Walker::new(View::over_retained(bytes)).unwrap();
    walker.event().unwrap();
    let (_, token) = walker.event().unwrap();
    assert_eq!(token, Token::Values(b"\x05\xe7\x00\x06"));
}
