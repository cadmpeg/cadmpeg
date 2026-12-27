// SPDX-License-Identifier: Apache-2.0
use super::*;

#[test]
fn endpoint_quarter_replaces_the_value_for_repeats() {
    let cache = ScalarCache::default();
    for (token, value) in [(0x0d, 0.25), (0x10, -1.0)] {
        let frame = endpoint(&[token, 0xe6, 0xe6, 0xe4], &cache).expect("eight slots");
        assert_eq!(frame.values, [value; 8]);
        assert_eq!(frame.token_count, 4);
        assert_eq!(frame.tokens[0].expect("literal").end, 1);
    }
    assert!(endpoint(&[0xe4, 0x0d, 0xe6, 0xe6], &cache).is_none());
    assert!(endpoint(&[0x0d, 0xe6, 0xe6], &cache).is_none());
    assert!(endpoint(&[0x0d, 0xe6, 0xe6, 0xe5], &cache).is_none());
}

#[test]
fn named_endpoint_prefix_stops_before_the_next_field() {
    let cache = ScalarCache::default();
    let bytes = [0x0d, 0xe6, 0xe6, 0xe4, 0xe0, 0x01];
    let (frame, end) = endpoint_prefix(&bytes, &cache).expect("complete prefix");
    assert_eq!(frame.values, [0.25; 8]);
    assert_eq!(end, 4);
    assert!(endpoint(&bytes, &cache).is_none());
    assert!(endpoint_prefix(&[0x0d, 0xe6, 0xe6, 0xed], &cache).is_none());
}

#[test]
fn sampled_body_requires_whole_rows_and_finite_complete_tokens() {
    let cache = ScalarCache::default();
    let bytes = [0x0d, 0xe6, 0x10, 0xe6, 0x0f, 0xe6];
    assert!(complete_samples(&bytes, &cache));
    for refused in [
        bytes.get(..5).expect("five bytes").to_vec(),
        [bytes.as_slice(), &[0xe0]].concat(),
        vec![0xe7, 12],
        vec![0xed, 0x7f, 0xf0, 0, 0, 0, 0, 0, 0],
    ] {
        assert!(!complete_samples(&refused, &cache));
    }
}
