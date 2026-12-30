// SPDX-License-Identifier: Apache-2.0
//! Every physically dependent entity the writer emits has a parent.

use crate::test_support::decode;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::path::{Path, PathBuf};

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::CadIr;

use crate::test_support::test_drawing_and_trimming::reversed_face_use_multi_pcurve_loop_file;
use crate::test_support::test_drawing_and_trimming::test_mixed_sense::{
    composite_edge_outer_loop_model, edge_direction_parameter_curve_boundary_model,
    edge_direction_parameter_curve_brep_model, mixed_sense_outer_loop_model,
    reversed_closed_outer_edge_model,
};
use crate::{IgesCodec, IgesVersion};

struct WrittenEntity {
    entity_type: u32,
    form: i64,
    subordinate: [u8; 2],
    transform: u32,
    tokens: Vec<String>,
}

fn field(card: &[u8], columns: std::ops::Range<usize>) -> &str {
    std::str::from_utf8(&card[columns])
        .expect("ASCII field")
        .trim()
}

fn written_entities(bytes: &[u8]) -> BTreeMap<u32, WrittenEntity> {
    let cards = bytes
        .split(|byte| *byte == b'\n')
        .filter(|card| card.len() >= 80)
        .collect::<Vec<_>>();
    let mut parameters = BTreeMap::<u32, String>::new();
    for card in cards.iter().filter(|card| card[72] == b'P') {
        let owner = field(card, 64..72)
            .parse::<u32>()
            .expect("Directory pointer");
        parameters
            .entry(owner)
            .or_default()
            .push_str(std::str::from_utf8(&card[..64]).expect("ASCII data"));
    }
    let directory = cards
        .iter()
        .filter(|card| card[72] == b'D')
        .collect::<Vec<_>>();
    let mut entities = BTreeMap::new();
    for pair in directory.chunks_exact(2) {
        let sequence = field(pair[0], 73..80)
            .parse::<u32>()
            .expect("Directory sequence");
        let text = parameters.remove(&sequence).expect("Parameter Data record");
        let mut tokens = Vec::new();
        let mut cursor = 0;
        let bytes = text.as_bytes();
        loop {
            let start = cursor;
            while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
                cursor += 1;
            }
            if let Some(string) = crate::card::counted_string(bytes, cursor) {
                cursor = string.payload.expect("complete Hollerith text").end;
            }
            while bytes.get(cursor).is_some_and(|b| !matches!(b, b',' | b';')) {
                cursor += 1;
            }
            tokens.push(text[start..cursor].trim().to_owned());
            if bytes.get(cursor) == Some(&b';') {
                break;
            }
            assert_eq!(bytes.get(cursor), Some(&b','));
            cursor += 1;
        }
        entities.insert(
            sequence,
            WrittenEntity {
                entity_type: field(pair[0], 0..8).parse().expect("entity type"),
                form: field(pair[1], 32..40).parse().expect("form"),
                subordinate: [pair[0][66], pair[0][67]],
                transform: field(pair[0], 48..56).parse().unwrap_or(0),
                tokens,
            },
        );
    }
    entities
}

fn pointers(entity: &WrittenEntity) -> Vec<u32> {
    let token = |index: usize| -> i64 {
        entity
            .tokens
            .get(index)
            .and_then(|token| token.parse().ok())
            .expect("integer field")
    };
    let mut indices = Vec::new();
    let primary = match entity.entity_type {
        106 => Some(4 + 2 * usize::try_from(token(2)).expect("tuple count")),
        212 => Some(2 + 12 * usize::try_from(token(1)).expect("string count")),
        214 => Some(7 + 2 * usize::try_from(token(1)).expect("tail count")),
        202 => {
            indices.extend([1, 2, 3, 7, 8]);
            Some(9)
        }
        206 => {
            indices.extend([1, 2, 3]);
            Some(6)
        }
        216 => {
            indices.extend([1, 2, 3, 4, 5]);
            Some(6)
        }
        218 => {
            indices.extend(1..=2 + usize::from(entity.form == 1));
            Some(3 + usize::from(entity.form == 1))
        }
        222 => {
            indices.extend([1, 2]);
            if entity.form == 1 {
                indices.push(5);
            }
            Some(5 + usize::from(entity.form == 1))
        }
        406 => Some(2 + usize::try_from(token(1)).expect("property count")),
        _ => None,
    };
    if let Some(primary) = primary {
        if entity.tokens.len() > primary {
            let associated = usize::try_from(token(primary)).expect("associativity count");
            indices.extend(primary + 1..primary + 1 + associated);
            let properties = primary + 1 + associated;
            let count = usize::try_from(token(properties)).expect("property count");
            indices.extend(properties + 1..properties + 1 + count);
        }
    }
    match entity.entity_type {
        102 => indices.extend(2..2 + usize::try_from(token(1)).expect("count")),
        141 => {
            indices.push(3);
            let mut index = 5;
            for _ in 0..token(4) {
                let pcurves = usize::try_from(token(index + 2)).expect("count");
                indices.push(index);
                indices.extend(index + 3..index + 3 + pcurves);
                index += 3 + pcurves;
            }
        }
        120 => indices.extend([1, 2]),
        122 => indices.push(1),
        142 => indices.extend([2, 3, 4]),
        143 => {
            indices.push(2);
            indices.extend(4..4 + usize::try_from(token(3)).expect("count"));
        }
        144 => {
            indices.extend([1, 4]);
            indices.extend(5..5 + usize::try_from(token(3)).expect("count"));
        }
        186 => {
            indices.push(1);
            let voids = usize::try_from(token(3)).expect("count");
            indices.extend((0..voids).map(|void| 4 + 2 * void));
        }
        190 => indices.extend(1..entity.tokens.len()),
        196 => indices.extend([1, 3, 4]),
        504 => {
            let count = usize::try_from(token(1)).expect("count");
            for edge in 0..count {
                let start = 2 + 5 * edge;
                indices.extend([start, start + 1, start + 3]);
            }
        }
        508 => {
            let mut index = 2;
            for _ in 0..token(1) {
                let pcurves = usize::try_from(token(index + 4)).expect("count");
                indices.push(index + 1);
                indices.extend((0..pcurves).map(|pcurve| index + 6 + 2 * pcurve));
                index += 5 + 2 * pcurves;
            }
        }
        510 => {
            indices.push(1);
            indices.extend(4..4 + usize::try_from(token(2)).expect("count"));
        }
        514 => {
            let count = usize::try_from(token(1)).expect("count");
            indices.extend((0..count).map(|face| 2 + 2 * face));
        }
        100 | 104 | 106 | 110 | 116 | 123 | 124 | 126 | 128 | 202 | 206 | 212 | 214 | 216 | 218
        | 222 | 314 | 406 | 502 => {}
        _ => panic!("the written file has an entity type this check does not read"),
    }
    let mut pointers = indices
        .into_iter()
        .map(|index| u32::try_from(token(index)).expect("Directory pointer"))
        .collect::<Vec<_>>();
    if entity.transform != 0 {
        pointers.push(entity.transform);
    }
    pointers
}

fn decoded(bytes: Vec<u8>) -> CadIr {
    decode(bytes).ir().clone()
}

fn dependents_without_parents(bytes: &[u8]) -> (usize, usize) {
    let entities = written_entities(bytes);
    let referenced = entities
        .values()
        .flat_map(pointers)
        .collect::<BTreeSet<_>>();
    let dependents = entities
        .iter()
        .filter(|(_, entity)| matches!(&entity.subordinate, b"01" | b"03"))
        .map(|(sequence, _)| sequence)
        .collect::<Vec<_>>();
    let orphans = dependents
        .iter()
        .filter(|sequence| !referenced.contains(sequence))
        .count();
    (dependents.len(), orphans)
}

/// Write the valid neutral model `ir` as IGES 5.3 and require a parent for
/// every entity whose subordinate status is physically dependent.
fn assert_dependents_have_parents(ir: &CadIr) {
    let validation =
        cadmpeg_check::validate::validate_neutral(ir).expect("validate the neutral model");
    assert!(validation.is_ok());
    let generated =
        crate::writer::tests::synthesize(ir, IgesVersion::V5_3).expect("write the model");
    let (dependents, orphans) = dependents_without_parents(&generated.bytes);
    assert!(dependents > 0);
    assert_eq!(orphans, 0, "a physically dependent entity has a parent");
}

fn iges_files(directory: &Path) -> Vec<PathBuf> {
    let mut files = std::fs::read_dir(directory)
        .expect("read the fixture directory")
        .map(|entry| entry.expect("read a fixture entry").path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "igs" || extension == "iges")
        })
        .collect::<Vec<_>>();
    files.sort();
    files
}

#[test]
fn every_regenerated_fixture_writes_no_dependent_entity_without_a_parent() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files = [
        manifest.join("tests/golden/fixtures"),
        manifest.join("../cadmpeg/tests/fixtures/measure"),
    ]
    .iter()
    .flat_map(|directory| iges_files(directory))
    .collect::<Vec<_>>();
    let mut written = Vec::new();
    let mut orphaned = Vec::new();
    for file in files {
        let bytes = std::fs::read(&file).expect("read the fixture");
        let Ok(result) = IgesCodec.decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        else {
            continue;
        };
        let Ok(generated) = crate::writer::tests::synthesize(result.ir(), IgesVersion::V5_3) else {
            continue;
        };
        let name = file
            .file_name()
            .expect("fixture file name")
            .to_string_lossy()
            .into_owned();
        if dependents_without_parents(&generated.bytes).1 != 0 {
            orphaned.push(name.clone());
        }
        written.push(name);
    }
    assert!(written
        .iter()
        .any(|name| name == "measure_implicit_outer_plane.igs"));
    assert!(
        orphaned.is_empty(),
        "these fixtures write a physically dependent entity without a parent: {orphaned:?}"
    );
}

#[test]
fn reversed_face_use_writes_no_dependent_entity_without_a_parent() {
    assert_dependents_have_parents(&decoded(reversed_face_use_multi_pcurve_loop_file()));
}

#[test]
fn reversed_closed_outer_edge_writes_no_dependent_entity_without_a_parent() {
    assert_dependents_have_parents(&reversed_closed_outer_edge_model());
}

#[test]
fn mixed_sense_outer_loop_writes_no_dependent_entity_without_a_parent() {
    assert_dependents_have_parents(&mixed_sense_outer_loop_model());
}

#[test]
fn composite_edges_of_a_composed_boundary_write_no_dependent_entity_without_a_parent() {
    assert_dependents_have_parents(&composite_edge_outer_loop_model());
}

#[test]
fn edge_direction_parameter_curve_of_a_boundary_writes_no_dependent_entity_without_a_parent() {
    assert_dependents_have_parents(&edge_direction_parameter_curve_boundary_model());
}

#[test]
fn edge_direction_parameter_curves_of_a_brep_loop_write_no_dependent_entity_without_a_parent() {
    assert_dependents_have_parents(&edge_direction_parameter_curve_brep_model());
}

#[test]
fn native_constructions_write_their_support_curves_as_constituents() {
    for file in [
        crate::test_support::test_surface_fixtures::line_surface_of_revolution_file(),
        crate::test_support::test_surface_fixtures::hyperbola_surface_of_revolution_file(),
        crate::test_support::test_tabulated_surfaces::placed_tabulated_hyperbola_file(),
        crate::test_support::test_procedural_surfaces::cacheless_line_tabulated_surface_file(),
    ] {
        let ir = decoded(file);
        let generated =
            crate::writer::tests::synthesize(&ir, IgesVersion::V5_3).expect("write the model");
        assert!(generated.losses.iter().all(|loss| loss.code
            != crate::loss::IgesLossCode::WriterSupportGeometryNotRepresented.kind()));
        assert_eq!(dependents_without_parents(&generated.bytes).1, 0);
    }
}
