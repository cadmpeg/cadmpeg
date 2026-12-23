// SPDX-License-Identifier: Apache-2.0
//! The source of a projection whose selection recipe names no single entity.

use std::io::Cursor;

use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, EntityForm, Planar, SketchEntity};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{Picked, Picks};
use cadmpeg_ir::{Codec, DecodeOptions, DecodeResult, Exactness};

use super::configuration_wire::replaced;
use crate::loss::F3dLossCode;
use crate::test_support::native_fixture::f3d_native;
use crate::test_support::zip_fixture::with_scan;
use crate::F3dCodec;

const CONTROLLER: &[u8] = include_bytes!("../../../../corpus/f3d/1WireRGBWController.f3d");
const BULK_STREAM: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";

/// The recipe member of a projection of one face to four lines.
const MEMBER: u32 = 97_814;

fn decode(bytes: &[u8]) -> DecodeResult {
    F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap()
}

/// The one pick of the source of a derived curve.
fn pick(entity: &SketchEntity<Planar>) -> Option<&Picked> {
    let EntityDefinition::Defined { form, .. } = &entity.definition else {
        return None;
    };
    let EntityForm::Derived(derivation) = form.as_ref() else {
        return None;
    };
    let Picks::Named(picks) = &derivation.source.picks else {
        return None;
    };
    let [pick] = picks.as_slice() else {
        return None;
    };
    Some(pick)
}

/// The curves whose source names `record`.
fn curves_of(decoded: &DecodeResult, record: u32) -> Vec<&SketchEntity<Planar>> {
    let name = NativeNameValue::Integers(vec![i64::from(record)]);
    let entities = &decoded.ir().design.sketch_entities;
    entities
        .iter()
        .filter(|entity| {
            pick(entity)
                .and_then(|pick| pick.native.as_ref())
                .is_some_and(|native| native.value == name)
        })
        .collect()
}

/// The resolved source and its exactness, for each of `curves`.
fn sources(
    decoded: &DecodeResult,
    curves: &[&SketchEntity<Planar>],
) -> Vec<(Option<Vec<EntityRef>>, Option<Exactness>)> {
    let field = "definition.value.form.value.source.picks.value.0.resolved";
    let exactness = decoded.source_fidelity().annotations.exactness();
    let entities = &decoded.ir().design.sketch_entities;
    curves
        .iter()
        .map(|curve| {
            let entity = entities
                .iter()
                .find(|entity| entity.id == curve.id)
                .unwrap();
            let note = exactness.get(entity.id.as_str());
            (
                pick(entity).unwrap().resolved.clone(),
                note.and_then(|note| note.fields().get(field)).copied(),
            )
        })
        .collect()
}

fn assumed(decoded: &DecodeResult) -> usize {
    let code = F3dLossCode::DesignSketchDerivationSourceAssumed.kind();
    let losses = &decoded.report().losses;
    losses.iter().filter(|loss| loss.code == code).count()
}

/// A length that holds the recipe member and ends before the next recipe.
const MEMBER_SPAN: usize = 1024;

/// The one position of `needle` in the recipe member at `start`.
fn position(bytes: &[u8], start: usize, needle: &[u8]) -> usize {
    let mut found = bytes[start..start + MEMBER_SPAN]
        .windows(needle.len())
        .enumerate()
        .filter(|(_, window)| *window == needle)
        .map(|(offset, _)| start + offset);
    let position = found.next().unwrap();
    assert_eq!(found.next(), None);
    position
}

#[test]
fn a_recipe_that_names_no_single_face_takes_the_face_that_gives_the_solved_curves() {
    let stated = decode(CONTROLLER);
    let curves = curves_of(&stated, MEMBER);
    assert_eq!(curves.len(), 4);
    let face = pick(curves[0]).unwrap().resolved.clone().unwrap();
    assert!(matches!(face.as_slice(), [EntityRef::Face(_)]));
    assert_eq!(
        sources(&stated, &curves),
        vec![(Some(face.clone()), Some(Exactness::Derived)); 4]
    );
    assert_eq!(assumed(&stated), 0);

    let mut stream = with_scan(CONTROLLER, |scan| {
        scan.entry_bytes(BULK_STREAM).unwrap().to_vec()
    });
    let header = f3d_native(stated.ir())
        .design_record_headers
        .iter()
        .find(|header| header.record_index == MEMBER && header.id.contains("/Design1/"))
        .map(|header| usize::try_from(header.byte_offset).unwrap())
        .unwrap();

    // A program that fits no face, with each reference as stored.
    let name = b"bounded_face_recipe_data";
    let word = position(&stream, header, name) + name.len() + 8;
    assert_eq!(stream[word..word + 4], 4_u32.to_le_bytes());
    stream[word] = 9;
    let open = decode(&replaced(CONTROLLER, BULK_STREAM, &stream));
    assert_eq!(
        sources(&open, &curves),
        vec![(Some(face), Some(Exactness::Inferred)); 4]
    );
    assert_eq!(assumed(&open), 1);

    // The reference that names the face now names no face.
    let token = position(&stream, header, b"\x01\0\0\x001\0\0\0\0\x01\0\0\0\xc2\x01") + 4;
    stream[token] = b'8';
    let unnamed = decode(&replaced(CONTROLLER, BULK_STREAM, &stream));
    assert_eq!(sources(&unnamed, &curves), vec![(None, None); 4]);
    assert_eq!(assumed(&unnamed), 0);
}
