// SPDX-License-Identifier: Apache-2.0

use crate::test_support::directory_target;
use std::collections::BTreeMap;

#[test]
fn affine_parameter_map_retains_finite_ratio_of_overflowing_span() {
    let (scale, offset) = crate::entities::affine_parameter_map([-f64::MAX, f64::MAX], [0.0, 1.0])
        .expect("finite affine map");
    assert!((scale * f64::MAX - 0.5).abs() < 8.0 * f64::EPSILON);
    assert!((offset - 0.5).abs() < 8.0 * f64::EPSILON);
}

#[test]
fn affine_parameter_map_retains_identity_between_overflowing_spans() {
    assert_eq!(
        crate::entities::affine_parameter_map([-f64::MAX, f64::MAX], [-f64::MAX, f64::MAX]),
        Some((1.0, 0.0))
    );
}

#[test]
fn diagnostic_error_text_keeps_a_non_resource_error() {
    assert_eq!(
        super::non_resource_error(cadmpeg_core::CodecError::Malformed("invalid source".into()))
            .unwrap(),
        "malformed container: invalid source"
    );
}

#[test]
fn invalid_entity_parameters_report_projection_losses() {
    use crate::loss::IgesLossCode;
    use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    let cases = [
        (110, 0, "110,0;", "endpoint coordinate"),
        (150, 0, "150,0;", "primitive dimensions"),
        (502, 1, "502,0;", "vertex-list count"),
        (308, 0, "308,0;", "subfigure"),
        (130, 0, "130,0;", "offset distance flag"),
        (108, 0, "108,0;", "plane coefficients"),
        (142, 0, "142,0;", "curve-on-surface"),
        (112, 0, "112,0;", "spline header"),
        (102, 0, "102,0;", "child count"),
        (212, 0, "212,0;", "text count"),
    ];
    for (entity_type, form, parameters, reason) in cases {
        let bytes = owned_test_file(&[OwnedTestEntity::new(
            entity_type,
            form,
            "INVALID",
            "00000000",
            parameters,
        )]);
        let result = crate::IgesCodec
            .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
            .unwrap();
        let code = if matches!(entity_type, 308 | 212) {
            IgesLossCode::EntityNotProjected.kind()
        } else {
            IgesLossCode::GeometryNotProjected.kind()
        };
        let named = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.message.contains(reason))
            .collect::<Vec<_>>();
        let [loss] = named.as_slice() else {
            panic!("{entity_type}: one loss names the reason: {named:#?}");
        };
        if matches!(entity_type, 150 | 212) {
            assert_eq!(loss.code, code, "{entity_type}");
        } else {
            assert!(
                cadmpeg_ir::unknown::part::gives_up(&loss.code),
                "{entity_type}: {loss:#?}"
            );
            assert!(loss.message.contains(&code.to_string()), "{}", loss.message);
        }
    }
}

pub(super) fn curve_entry(sequence: u32) -> crate::directory::DirectoryEntry {
    crate::directory::DirectoryEntry {
        source_offset: u64::from(sequence) * 80,
        label: *b"CURVE   ",
        ..directory_target(sequence, 100)
    }
}

#[test]
fn an_entity_that_needs_a_given_up_entity_is_dropped_with_it_and_others_keep_their_charge() {
    use cadmpeg_ir::unknown::part::{dropped_with, gives_up, Cause};

    let image = super::CardImage::new(&[], crate::representation::Representation::FixedAscii);
    let ids = super::GivenUpIds::new(&image, &[], &[]).unwrap();
    let mut entries = (1..=21).step_by(2).map(curve_entry).collect::<Vec<_>>();
    entries[7].entity_type = 508;
    let entry = |sequence: u32| &entries[usize::try_from(sequence / 2).unwrap()];
    let note = |sequence| super::geometry_note(entry(sequence), format_args!("D{sequence}"));
    let needing = |losses: &mut Vec<_>, sequence, needs, cause| {
        super::give_up_needing(
            losses,
            entry(sequence),
            super::projected_record(entry(sequence)),
            Some(needs),
            cause,
            note(sequence),
        );
    };
    let mut losses = Vec::new();
    super::give_up(&mut losses, entry(1), Cause::Unreadable, note(1));
    needing(&mut losses, 3, 1, Cause::Unreadable);
    needing(&mut losses, 5, 3, Cause::Undecoded);
    needing(&mut losses, 7, 17, Cause::Unreadable);
    needing(&mut losses, 9, 11, Cause::Undecoded);
    needing(&mut losses, 11, 9, Cause::Undecoded);
    needing(&mut losses, 13, 1, Cause::Undecoded);
    super::give_up(&mut losses, entry(13), Cause::Unreadable, note(13));
    needing(&mut losses, 15, 1, Cause::Undecoded);
    needing(&mut losses, 19, 15, Cause::Undecoded);
    needing(&mut losses, 21, 23, Cause::Undecoded);
    let by_sequence = entries
        .iter()
        .map(|entry| (entry.sequence, entry))
        .collect::<BTreeMap<_, _>>();

    super::settle_needs(&mut losses, &by_sequence, &ids).unwrap();

    let charged = losses
        .iter()
        .filter(|loss| gives_up(&loss.code))
        .map(|loss| (super::entity_tag(loss).unwrap(), loss.code.clone()))
        .collect::<Vec<_>>();
    assert_eq!(
        charged,
        [
            (1, Cause::Unreadable.kind()),
            (7, Cause::Unreadable.kind()),
            (9, Cause::Undecoded.kind()),
            (13, Cause::Unreadable.kind()),
            (21, Cause::Unreadable.kind()),
        ]
    );
    let whys = losses
        .iter()
        .filter(|loss| loss.code == crate::loss::IgesLossCode::GeometryNotProjected.kind())
        .map(|loss| super::entity_tag(loss).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(whys, [1, 7, 9, 13, 21]);
    let part = |sequence| ids.entity(entry(sequence)).unwrap();
    let curve = |sequence: u32| crate::ids::curve(&crate::ids::Stem::directory(sequence));
    let notes = losses
        .iter()
        .filter(|loss| cadmpeg_ir::unknown::part::needs(loss).is_some())
        .map(|loss| loss.message.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        notes,
        [
            dropped_with(curve(3), part(1)).message,
            dropped_with(curve(5), curve(3)).message,
            dropped_with(curve(11), part(9)).message,
            dropped_with(curve(19), part(1)).message,
        ]
    );
}
