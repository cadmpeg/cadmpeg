use super::with_reader;
use crate::carchive::reader::Stop;
use crate::carchive::rules::feature::template_flat_block_end;

/// The 269 bytes of a `moTemplateFlatPattern_c` block: 237 filler bytes, u32 `4` four times, i32 `-1`, u32 `0`, `count`
/// and an identifier.
fn template_flat_block(count: u32) -> Vec<u8> {
    let mut bytes = vec![0x13; 237];
    for word in [4_u32, 4, 4, 4] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend([0xff; 4]);
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(count.to_le_bytes());
    bytes.extend(77_u32.to_le_bytes());
    bytes
}

#[test]
fn a_template_flat_pattern_block_holds_a_count_of_one_or_more() {
    for count in [1, 2, 3, 4, 90] {
        let bytes = template_flat_block(count);
        assert_eq!(bytes.len(), 269);
        assert_eq!(
            with_reader(&bytes, template_flat_block_end),
            Ok(269),
            "{count}"
        );
    }
}

#[test]
fn a_template_flat_pattern_block_refuses_a_zero_count_and_a_changed_run() {
    let zero = template_flat_block(0);
    assert!(matches!(
        with_reader(&zero, template_flat_block_end),
        Err(Stop::Bad(_))
    ));
    for at in [237, 252, 256] {
        let mut bytes = template_flat_block(2);
        bytes[at] ^= 0x01;
        assert!(
            matches!(
                with_reader(&bytes, template_flat_block_end),
                Err(Stop::Bad(_))
            ),
            "{at}"
        );
    }
    assert!(matches!(
        with_reader(&template_flat_block(2)[..250], template_flat_block_end),
        Err(Stop::Bad(_))
    ));
}
