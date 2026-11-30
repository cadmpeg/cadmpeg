// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::{Codec, DecodeOptions};

use super::operation::Locations;
use crate::design::pattern::{ReadGaps, ReadSpacing};
use crate::test_support::test_archive::{archive, assert_valid_document};
use crate::FcstdCodec;

fn finite(value: f64) -> FiniteReal {
    FiniteReal::new(value).unwrap()
}

fn step(spacing: &ReadSpacing, count: u32) -> Option<f64> {
    match spacing.locations(count).unwrap() {
        Locations::Even(step) => Some(step.get()),
        Locations::Each(_) => None,
    }
}

#[test]
fn audit_regression_distinct_tiny_pattern_steps_stay_explicit() {
    let gaps = |values: [f64; 2]| {
        ReadSpacing::Gaps(ReadGaps {
            offset: finite(1.0),
            spacings: values.map(|value| Some(finite(value))).to_vec(),
            pattern: Vec::new(),
            fits: true,
        })
    };
    assert_eq!(step(&gaps([1e-16, 2e-16]), 3), None);
    assert_eq!(step(&gaps([1e-16, 1e-16]), 3), Some(1e-16));
}

#[test]
fn an_even_run_has_one_step_and_no_locations() {
    let extent = ReadSpacing::Extent(finite(999_999.0));
    assert_eq!(step(&extent, 1_000_000), Some(1.0));
}

#[test]
fn the_arenas_stay_empty_where_they_cannot_hold_a_record() {
    let copied = |operands: &str| {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="2">
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="1" StartY="0" EndX="1" EndY="1"/></Geometry>
</GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="1">
<Constrain Type="1" {operands}/>
</ConstraintList></Property>
</Properties></Object></ObjectData></Document>"#
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .expect("the sketch decodes");
        let ir = result.ir();
        assert_valid_document(ir);
        assert_eq!(ir.design.containers.len(), 1);
        (ir.model.sketches.len(), ir.model.sketch_entities.len())
    };
    assert_eq!(
        copied(r#"First="0" FirstPos="2" Second="1" SecondPos="1""#),
        (1, 2)
    );
    assert_eq!(copied(r#"First="-2000" FirstPos="0""#), (0, 0));
}

#[test]
fn sketch_keeps_no_profiles_when_endpoint_matching_spends_the_work_limit() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="3">
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="1" StartY="0" EndX="0" EndY="1"/></Geometry>
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="1" EndX="0" EndY="0"/></Geometry>
</GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="3">
<Constrain Type="1" First="0" FirstPos="2" Second="1" SecondPos="1"/>
<Constrain Type="1" First="1" FirstPos="2" Second="2" SecondPos="1"/>
<Constrain Type="1" First="2" FirstPos="2" Second="0" SecondPos="1"/>
</ConstraintList></Property>
</Properties></Object></ObjectData></Document>"#;
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let xml = crate::container::admit_document(&ctx, document.as_bytes()).expect("document XML");
    let graph = crate::persistence::parse_document(&xml, crate::persistence::Vocabulary::Objects)
        .expect("persistence graph");
    let sketch = &graph.objects[0];
    let owned = graph
        .properties
        .iter()
        .filter(|property| property.owner == sketch.id().as_str())
        .collect::<Vec<_>>();
    let decode = |limit| {
        let mut losses = Vec::new();
        let read = super::super::parse_sketch(
            &ctx,
            sketch,
            &owned,
            &mut losses,
            &mut super::super::SketchLosses::default(),
        )
        .expect("sketch");
        let copies = super::sketch::sketch(
            &read.stored,
            None,
            &cadmpeg_core::decode::WorkBudget::new(limit),
            &mut losses,
        )
        .expect("copies");
        (copies, losses)
    };

    let (chained, losses) = decode(super::sketch::MAX_PROFILE_ENDPOINT_CANDIDATES);
    assert_eq!(chained.0.profiles.as_slice().len(), 1);
    assert!(losses.is_empty());

    let (bounded, losses) = decode(4);
    assert!(bounded.0.profiles.is_empty());
    assert_eq!(bounded.1.len(), 3);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code.local_code(),
        "sketch.profile-matching-bounded"
    );
    assert!(losses[0]
        .message
        .contains("MAX_PROFILE_ENDPOINT_CANDIDATES"));
}
