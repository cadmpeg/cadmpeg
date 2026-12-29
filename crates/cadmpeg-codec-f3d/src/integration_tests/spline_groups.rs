// SPDX-License-Identifier: Apache-2.0
//! The points at the poles of a control-point spline, from the stored records.

use std::io::{Cursor, Read};

use cadmpeg_f3d_native::records::entity_header::{BaseTypeGuid, DESIGN_MODULE_SKETCH};
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveGeometry;
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityDefinition, PlanarCurve, SketchRelation,
};
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_test_support::design::{cube, frame, polygon, push_defining_point, push_sketch};

use super::configuration_wire::replaced;
use super::{assert_valid, decode};
use crate::loss::F3dLossCode;
use crate::test_support::native_fixture::f3d_native;
use crate::test_support::streams_fixture::design_metastream_with_records;
use crate::test_support::{indexed_header, push_marked_reference, round_trip};

const POLES: [[f64; 2]; 3] = [[0.0, 0.0], [10.0, 20.0], [30.0, 10.0]];
const SPLINE_TYPE: (&str, u32) = ("D82E012F-6DDD-4AED-BDE1-C0F7F9100B9B", 3);
const GROUP_TYPE: (&str, u32) = ("73762C3B-82DC-4632-93B0-B8FE1CC5282F", 0);
const SPLINE_GROUP: u64 = 0x8000_0000;

fn entry(archive: &[u8], suffix: &str) -> (String, Vec<u8>) {
    let mut zip = zip::ZipArchive::new(Cursor::new(archive)).unwrap();
    for index in 0..zip.len() {
        let mut member = zip.by_index(index).unwrap();
        let name = member.name().unwrap().to_string();
        if name.ends_with(suffix) {
            let mut bytes = Vec::new();
            member.read_to_end(&mut bytes).unwrap();
            return (name, bytes);
        }
    }
    panic!("no member ends with {suffix}");
}

/// The members of a degree-2 spline with the poles [`POLES`], after the
/// properties of its curve record.
fn spline_members(record: u32, owner: u32) -> Vec<u8> {
    let mut bytes = u64::MAX.to_le_bytes().to_vec();
    bytes.extend(3_u32.to_le_bytes());
    bytes.extend(b"365");
    bytes.extend(record.to_le_bytes());
    bytes.extend([0; 69]);
    bytes.extend([1, 0]);
    bytes.extend(2_u32.to_le_bytes());
    bytes.extend(1.0e-8_f64.to_le_bytes());
    let mut run = |count: u32, values: &[f64]| {
        for word in [count, count, 8] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend(values.iter().flat_map(|value| value.to_le_bytes()));
    };
    run(6, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
    run(0, &[]);
    let coordinates = POLES.map(|[u, v]| [u / 10.0, v / 10.0, 0.0]);
    run(3, coordinates.as_flattened());
    push_marked_reference(&mut bytes, owner);
    bytes
}

/// The record of the group of `members`, in the order of its return run.
fn spline_group(tag: [u8; 3], record: u32, members: &[u32], owner: u32) -> Vec<u8> {
    let count = u32::try_from(members.len()).unwrap().to_le_bytes();
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, tag, record);
    bytes.extend([0; 8]);
    bytes.push(1);
    bytes.extend(count);
    for member in members.iter().rev() {
        push_marked_reference(&mut bytes, *member);
        bytes.extend(0_u32.to_le_bytes());
    }
    bytes.push(0);
    push_marked_reference(&mut bytes, owner);
    bytes.extend(SPLINE_GROUP.to_le_bytes());
    bytes.extend(count);
    for member in members {
        push_marked_reference(&mut bytes, *member);
    }
    bytes.push(0);
    bytes
}

fn tag(row: usize) -> [u8; 3] {
    (256 + row).to_string().into_bytes().try_into().unwrap()
}

/// A sketch with the control polygon of a spline, its points at [`POLES`], the
/// spline, and the group of the three curves.
fn control_point_spline() -> Vec<u8> {
    let mut ir = cube();
    push_sketch(
        &mut ir,
        "Spline",
        frame(UnitVector3::Z_AXIS),
        polygon(&POLES),
    );
    for (index, at) in POLES.into_iter().enumerate() {
        let (starts, ends) = (
            format!("Spline-{index}"),
            format!("Spline-{}", (index + 2) % 3),
        );
        push_defining_point(
            &mut ir,
            "Spline",
            &format!("Pole-{index}"),
            at,
            &[(&starts, DefiningRole::Start), (&ends, DefiningRole::End)],
        );
    }
    let archive = round_trip::write(&ir, "write the triangle");
    let native = f3d_native(decode(archive.clone()).ir());
    let line = |from: [f64; 2], to: [f64; 2]| {
        native
            .sketch_curve_identities
            .iter()
            .find(|curve| match &curve.geometry {
                Some(SketchCurveGeometry::Line { start, end, .. }) => {
                    [start, end].map(|end| [end.get().x, end.get().y]) == [from, to]
                }
                _ => false,
            })
            .expect("a line of the triangle")
    };
    let polygon = [line(POLES[0], POLES[1]), line(POLES[1], POLES[2])];
    let closing = line(POLES[2], POLES[0]);
    let owner = closing.owner_reference.expect("the sketch of the line");

    let (bulk_name, mut bulk) = entry(&archive, "FusionDesignSegmentType1/BulkStream.dat");
    let (meta_name, meta) = entry(&archive, "FusionDesignSegmentType1/MetaStream.dat");
    let parsed = crate::metastream::parse(&meta, "MetaStream.dat").unwrap();
    let mut records = parsed
        .records
        .iter()
        .map(|record| (record.entity_id, record.bulk_offset))
        .collect::<Vec<_>>();
    let start = closing.byte_offset;
    let end = records
        .iter()
        .map(|(_, offset)| *offset)
        .filter(|offset| *offset > start)
        .min()
        .expect("a record after the line");
    let at = |offset: u64| usize::try_from(offset).unwrap();
    let mut spline = bulk[at(start)..at(start + u64::from(closing.geometry_offset))].to_vec();
    spline[4..7].copy_from_slice(&tag(parsed.types.len()));
    spline.extend(spline_members(closing.record_index, owner));
    let (old, new) = (end - start, u64::try_from(spline.len()).unwrap());
    bulk.splice(at(start)..at(end), spline);
    for (_, offset) in &mut records {
        if *offset > start {
            *offset = *offset - old + new;
        }
    }
    let group = records.iter().map(|(record, _)| *record).max().unwrap() + 1;
    records.push((group, u64::try_from(bulk.len()).unwrap()));
    let members = [polygon[0], polygon[1], closing].map(|curve| curve.record_index);
    bulk.extend(spline_group(
        tag(parsed.types.len() + 1),
        u32::try_from(group).unwrap(),
        &members,
        owner,
    ));

    let closing = u64::from(closing.record_index);
    let entities = parsed
        .types
        .iter()
        .map(|row| {
            let mut entities = row.entities.values().copied().collect::<Vec<_>>();
            entities.retain(|entity| *entity != closing);
            entities
        })
        .collect::<Vec<_>>();
    let mut types = parsed
        .types
        .iter()
        .zip(&entities)
        .map(|(row, entities)| {
            let base = match &row.base_type_guid {
                BaseTypeGuid::Guid { value, .. } => value.as_str(),
                BaseTypeGuid::Absent | BaseTypeGuid::EmptyRoot { .. } => "",
            };
            (
                row.type_guid.as_str(),
                base,
                row.version,
                row.module.as_str(),
                entities.as_slice(),
            )
        })
        .collect::<Vec<_>>();
    let (splines, groups) = ([closing], [group]);
    for ((guid, version), entities) in [(SPLINE_TYPE, &splines), (GROUP_TYPE, &groups)] {
        types.push((guid, "", version, DESIGN_MODULE_SKETCH, entities));
    }
    let meta = design_metastream_with_records(&types, &records);
    replaced(&replaced(&archive, &bulk_name, &bulk), &meta_name, &meta)
}

#[test]
fn a_stored_control_point_spline_has_a_point_at_each_pole() {
    let result = decode(control_point_spline());
    assert_valid(&result);
    let native = f3d_native(result.ir());
    let [group] = native.sketch_relations.as_slice() else {
        panic!("one relation: {:#?}", native.sketch_relations);
    };
    assert_eq!(group.definition.state(), SPLINE_GROUP);
    assert_eq!(group.resolved_return_members().len(), 3);

    let design = &result.ir().design;
    let splines = design
        .sketch_entities
        .iter()
        .filter(|entity| {
            matches!(
                entity.definition,
                EntityDefinition::Free(PlanarCurve::Nurbs(_))
            )
        })
        .collect::<Vec<_>>();
    let [spline] = splines.as_slice() else {
        panic!("one spline: {:#?}", design.sketch_entities);
    };
    let mut poles = design
        .sketch_entities
        .iter()
        .flat_map(|entity| entity.roles.iter().map(move |role| (entity, role)))
        .filter_map(|(entity, role)| match (&entity.definition, &role.role) {
            (EntityDefinition::Free(PlanarCurve::Point(at)), DefiningRole::Pole(index))
                if role.of == spline.id =>
            {
                Some((*index, at.get()))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    poles.sort_by_key(|(index, _)| *index);
    assert_eq!(poles.len(), POLES.len());
    for ((index, at), expected) in poles.into_iter().zip((0..).zip(POLES)) {
        let (pole, [u, v]) = expected;
        assert_eq!(index, pole);
        assert!((at.u - u).hypot(at.v - v) < 1e-9, "{index}: {at:?}");
    }
    assert!(design
        .sketch_constraints
        .iter()
        .all(|constraint| !matches!(constraint.relation, SketchRelation::Native { .. })));
    let native_relation = F3dLossCode::DesignSketchRelationNative.kind();
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != native_relation));
}
