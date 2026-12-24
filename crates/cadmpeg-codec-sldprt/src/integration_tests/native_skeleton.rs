// SPDX-License-Identifier: Apache-2.0
//! A generated part carries the native skeleton: its object streams walk to
//! their end, and its default tree and stored body decode as a native part's
//! do.

use std::collections::BTreeSet;
use std::io::Cursor;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::feature::FeatureOperation as DesignOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, Operand, Planar, PlanarCurve, SketchRelation,
};
use cadmpeg_ir::design::options::{Boolean, BooleanOp, Targets};
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::export::{LoweringOutcome, LoweringReport};
use cadmpeg_ir::units::UnitVector3;

use crate::SldprtCodec;
use cadmpeg_test_support::design::{
    self, cube_with_constrained_sketches, cube_with_extrusion, cube_with_sketches,
};

const EPS_COORD: f64 = 1.0e-9;
const EPS_PARAMETER: f64 = 1.0e-9;
const EPS_VALUE_E12: f64 = 1.0e-12;
const EPS_VALUE_E9: f64 = 1.0e-9;
const EPS_SAME_POINT: f64 = 1.0e-9;

fn written_cube() -> Vec<u8> {
    let ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    let plan = SldprtCodec
        .plan(EncodeInput::new(&ir, None))
        .expect("the cube plans");
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).expect("the cube writes");
    bytes
}

#[test]
fn generated_part_object_streams_walk_to_their_end() {
    let bytes = written_cube();
    let scan = crate::test_support::container::scan(&bytes);
    let config = written_payload(&scan, "Contents/Config-0");
    let resolved = written_payload(&scan, "Contents/Config-0-ResolvedFeatures");
    let version =
        crate::carchive::walk_version(crate::container::declared_sw_version(&scan), config, None);
    walk_to_the_end(config, resolved, version);
    for stream in [
        "swXmlContents/KeyWords",
        "swXmlContents/Features",
        "Contents/OleItems",
        "Contents/eModelLic",
    ] {
        written_payload(&scan, stream);
    }
    assert!(scan
        .sections()
        .all(|section| section.name() != Some("Contents/SolidWorks")));
}

#[test]
fn generated_part_decodes_its_default_tree_and_stored_body() {
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(written_cube()), &DecodeOptions::default())
        .expect("the written cube decodes");
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| loss.code.local_code() != "feature.input-archive-walk-stopped"));
    let features = &decoded.ir().design.features;
    let named = |name: &str| {
        features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("{name} decodes"))
    };
    for plane in ["Front Plane", "Top Plane", "Right Plane", "Origin"] {
        named(plane);
    }
    assert!(matches!(
        named("Imported1").definition.operation,
        DesignOperation::Stored {
            origin: cadmpeg_ir::design::feature::StoredOrigin::Imported {},
            ..
        }
    ));
}

fn write(ir: &cadmpeg_ir::CadIr) -> Vec<u8> {
    write_with_losses(ir).0
}

fn write_with_losses(ir: &cadmpeg_ir::CadIr) -> (Vec<u8>, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let plan = SldprtCodec
        .plan(EncodeInput::new(ir, None))
        .expect("the part plans");
    let mut bytes = Vec::new();
    let report = plan.write_to(&mut bytes).expect("the part writes");
    (bytes, report.losses)
}

/// The payload of the section `name` of a written part.
#[track_caller]
fn written_payload<'a>(scan: &'a crate::container::ContainerScan<'_>, name: &str) -> &'a [u8] {
    scan.sections()
        .find(|section| section.name() == Some(name))
        .map_or_else(
            || panic!("{name} is written"),
            crate::container::Section::payload,
        )
}

/// The decoder's exact walk of `resolved` in file version `version` under the
/// class map of `config`, which reaches the end of `resolved`.
#[track_caller]
fn walk_to_the_end(config: &[u8], resolved: &[u8], version: Option<u32>) -> crate::carchive::Walk {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let count = crate::archive::resolved_count(resolved).expect("map count");
    let map = crate::archive::class_index_map(config, count, resolved, &ctx)
        .expect("class map")
        .expect("the Config-0 map reaches the ResolvedFeatures count");
    let walk = crate::carchive::walk_configuration(&ctx, &map, resolved, version, &[])
        .expect("walk")
        .expect("the class map reconciles");
    assert_eq!(walk.status, crate::carchive::Status::End);
    walk
}

/// The decoder's exact walk of the written part's `Config-0` and
/// `ResolvedFeatures`, and the `ResolvedFeatures` payload.
fn walk(bytes: &[u8]) -> (crate::carchive::Walk, Vec<u8>) {
    let scan = crate::test_support::container::scan(bytes);
    let config = written_payload(&scan, "Contents/Config-0");
    let resolved = written_payload(&scan, "Contents/Config-0-ResolvedFeatures");
    let walk = walk_to_the_end(config, resolved, Some(14000));
    (walk, resolved.to_vec())
}

fn classes(walk: &crate::carchive::Walk) -> Vec<&str> {
    walk.trace.iter().map(|object| &*object.class).collect()
}

fn loss<'a>(
    losses: &'a [cadmpeg_ir::report::loss::LossNote],
    code: &str,
) -> &'a cadmpeg_ir::report::loss::LossNote {
    losses
        .iter()
        .find(|loss| loss.code.local_code() == code)
        .unwrap_or_else(|| panic!("{code} in {losses:#?}"))
}

/// The model-space points of a decoded sketch entity's loci.
fn model_points(ir: &cadmpeg_ir::CadIr, name: &str) -> Vec<[f64; 3]> {
    use cadmpeg_ir::design::ops::sketch::SketchPlane;
    let owner = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("sketch feature {name} decodes"));
    let sketch = ir
        .design
        .sketches
        .iter()
        .find(|sketch| sketch.owner == owner.id)
        .unwrap_or_else(|| panic!("sketch {name} decodes"));
    let SketchPlane::Placed(placement) = &sketch.plane else {
        panic!("placed sketch")
    };
    let frame = placement.resolved.as_ref().expect("placement");
    let origin = frame.origin.get();
    let u_axis = frame.x_axis.as_raw();
    let v_axis = frame.y_axis.as_raw();
    let lift = |u: f64, v: f64| {
        [
            origin.x + u * u_axis.x + v * v_axis.x,
            origin.y + u * u_axis.y + v * v_axis.y,
            origin.z + u * u_axis.z + v * v_axis.z,
        ]
    };
    let mut points = Vec::new();
    for entity in ir
        .design
        .sketch_entities
        .iter()
        .filter(|entity| entity.sketch == sketch.id)
    {
        let geometry = match &entity.definition {
            EntityDefinition::Free(curve) => curve,
            EntityDefinition::Defined {
                solved: Some(curve),
                ..
            } => curve,
            EntityDefinition::Defined { .. } => continue,
        };
        match geometry {
            PlanarCurve::Line { start, end } => {
                points.push(lift(start.get().u, start.get().v));
                points.push(lift(end.get().u, end.get().v));
            }
            PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            } => {
                let (c, r) = (center.get(), radius.get());
                for angle in [start.get(), end.get()] {
                    points.push(lift(c.u + r * angle.cos(), c.v + r * angle.sin()));
                }
                points.push(lift(c.u, c.v));
            }
            PlanarCurve::Circle { center, .. } => {
                points.push(lift(center.get().u, center.get().v));
            }
            _ => {}
        }
    }
    points
}

#[test]
fn generated_sketches_are_native_profile_features_that_decode_back() {
    let bytes = write(&cube_with_sketches(10.0, 6.0));

    let (walk, _) = walk(&bytes);
    let count = |class: &str| {
        walk.trace
            .iter()
            .filter(|object| &*object.class == class)
            .count()
    };
    assert_eq!(count("moProfileFeature_c"), 2);
    assert_eq!(
        count("moSketchChain_c"),
        3,
        "one chain of the rectangle, one of the quarter disc and one of the circle"
    );
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("the part decodes");
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| loss.code.local_code() != "feature.input-archive-walk-stopped"));
    let close = |left: &[f64; 3], right: &[f64; 3]| {
        left.iter()
            .zip(right)
            .all(|(left, right)| (left - right).abs() < EPS_COORD)
    };
    let expect = |name: &str, expected: &[[f64; 3]]| {
        let points = model_points(decoded.ir(), name);
        for point in expected {
            assert!(
                points.iter().any(|candidate| close(candidate, point)),
                "{name}: {point:?} in {points:?}"
            );
        }
    };
    expect(
        "Rectangle",
        &[
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 6.0, 0.0],
            [0.0, 6.0, 0.0],
        ],
    );
    // The XZ sketch's v axis is the normal (+Y) cross u (+X): -Z.
    expect(
        "Arcs",
        &[
            [8.0, 0.0, -5.0],
            [5.0, 0.0, -8.0],
            [5.0, 0.0, -5.0],
            [-4.0, 0.0, -1.0],
        ],
    );
}

/// The tree of a generated part holds the sketches and the one extrusion of a
/// body as features. Where the body is the result of two extrusions, the tree
/// holds the body alone, and both stand behind one boundary that severs them
/// from their sketches.
#[test]
fn a_generated_part_reports_what_became_of_each_feature() {
    let lowering = |ir: &cadmpeg_ir::CadIr| {
        let plan = SldprtCodec
            .plan(EncodeInput::new(ir, None))
            .expect("the part plans");
        let report = plan.write_to(&mut Vec::new()).expect("the part writes");
        report
            .lowering()
            .cloned()
            .expect("the write states a lowering")
    };
    let row = |lowering: &LoweringReport, id: &FeatureId| {
        let row = lowering
            .features
            .iter()
            .find(|row| row.source_feature == *id)
            .expect("the feature has a row");
        (row.outcome, row.target_features.clone())
    };
    let named = |name: &str| vec![NonBlankString::new(name).expect("a name")];

    let mut ir = cube_with_extrusion();
    let [rectangle, arcs, boss] =
        ["Rectangle", "Arcs", "Boss"].map(|name| design::feature(&mut ir, name).id.clone());
    let written = lowering(&ir);
    for (id, name) in [(&rectangle, "Rectangle"), (&arcs, "Arcs"), (&boss, "Boss")] {
        assert_eq!(row(&written, id), (LoweringOutcome::Editable, named(name)));
    }
    assert!(written.freeze_boundaries.is_empty());

    let join = Boolean::Apply {
        op: BooleanOp::Join,
        targets: Some(Targets::All),
    };
    design::push_extrusion(&mut ir, "Second", "Arcs", join, 2.0);
    let second = design::feature(&mut ir, "Second").id.clone();
    let stored = lowering(&ir);
    for (id, name) in [(&rectangle, "Rectangle"), (&arcs, "Arcs")] {
        assert_eq!(row(&stored, id), (LoweringOutcome::Editable, named(name)));
    }
    for id in [&boss, &second] {
        assert_eq!(
            row(&stored, id),
            (LoweringOutcome::Frozen, named("Imported1"))
        );
    }
    let [boundary] = stored.freeze_boundaries.as_slice() else {
        panic!("one boundary: {stored:?}");
    };
    assert_eq!(boundary.boundary_targets, named("Imported1"));
    assert_eq!(boundary.trigger_feature, boss);
    assert_eq!(boundary.frozen_features, [boss, second]);
    let severed = boundary.severed_features.iter().collect::<BTreeSet<_>>();
    assert_eq!(severed, BTreeSet::from([&rectangle, &arcs]));
}

/// The unit cube with a sketch `Disc` of one 5 mm circle about `center`.
fn cube_with_one_circle(center: [f64; 2]) -> cadmpeg_ir::CadIr {
    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Disc",
        design::frame(UnitVector3::Z_AXIS),
        vec![design::circle(center, 5.0)],
    );
    ir
}

/// The end of the first Unicode `CString` holding `text` at or after `from`.
fn cstring_end(bytes: &[u8], text: &str, from: usize) -> usize {
    let mut encoded = vec![0xff, 0xfe, 0xff, u8::try_from(text.len()).expect("short")];
    encoded.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    from + bytes[from..]
        .windows(encoded.len())
        .position(|window| window == encoded.as_slice())
        .unwrap_or_else(|| panic!("{text} is written"))
        + encoded.len()
}

#[test]
fn a_circle_about_the_origin_is_written_as_native_one_circle_sketches_hold_it() {
    let ir = cube_with_one_circle([0.0, 0.0]);
    let (bytes, losses) = write_with_losses(&ir);
    // The centre's coincidence with the origin point is written, and named.
    let added = loss(&losses, "writer.native-sketch-origin-relation-added");
    assert!(
        added.message.starts_with("1 native sketch(es)") && added.message.ends_with(": Disc"),
        "{}",
        added.message
    );
    let (walk, resolved) = walk(&bytes);
    let classes = classes(&walk);
    for class in [
        "sgExtEnt_c",
        "moSketchExtRef_w",
        "moCompSketchEntHandle_c",
        "moPointBackedUpData_c",
    ] {
        assert!(classes.contains(&class), "{class} in {classes:?}");
    }
    let u32_at = |at: usize| u32::from_le_bytes(resolved[at..at + 4].try_into().expect("four"));
    let f64_at = |at: usize| f64::from_le_bytes(resolved[at..at + 8].try_into().expect("eight"));
    // The user sketch's point count and, after three u16, the identifier
    // before its records; then the centre's 142-byte record (kind at +17,
    // locus at +23, coordinates at +66) and the circle's point's. The origin
    // sketch's `sgSketch` comes first.
    let sketch = walk
        .trace
        .iter()
        .rfind(|object| &*object.class == "sgSketch")
        .expect("the sketch is written")
        .body;
    assert_eq!(u32_at(sketch), 3, "centre, circle point, origin projection");
    assert_eq!(u32_at(sketch + 10), 2);
    let centre = sketch + 14;
    assert_eq!(u32_at(centre + 17), 1);
    assert_eq!(resolved[centre + 23..centre + 27], [4, 0, 2, 0]);
    assert_eq!([f64_at(centre + 66), f64_at(centre + 74)], [0.0, 0.0]);
    let on = centre + 142;
    assert_eq!(u32_at(on + 17), 0);
    assert_eq!(resolved[on + 23..on + 27], [5, 0, 1, 0]);
    // The projection's record: its head's +35 pointer is the `sgExtEnt_c`;
    // after the chain, which ends with the origin point's name, the head
    // ends (u16 `4`, nine zero bytes, f64 `1`, eight zero bytes) and the
    // record writes (0, 0) and u16 `6`.
    let u16_at = |at: usize| u16::from_le_bytes(resolved[at..at + 2].try_into().expect("two"));
    let ext = walk
        .trace
        .iter()
        .rfind(|object| &*object.class == "sgExtEnt_c")
        .expect("the projection is written");
    let projection = ext.at - 35;
    assert_eq!(u32_at(projection + 17), 1, "projection kind");
    assert_eq!(resolved[projection + 23..projection + 27], [4, 0, 2, 0]);
    let chain_end = cstring_end(&resolved, "Point1@Origin", ext.at);
    assert_eq!(u16_at(chain_end), 4);
    assert_eq!(f64_at(chain_end + 11), 1.0);
    assert_eq!([f64_at(chain_end + 29), f64_at(chain_end + 37)], [0.0, 0.0]);
    assert_eq!(u16_at(chain_end + 45), 6, "projection word");
    // Its unit component holds u32 `10001` at +15, and the feature number
    // after the component is the origin sketch's object identifier, which
    // stands eight bytes after the origin sketch's name.
    let unit = walk
        .trace
        .iter()
        .filter(|object| object.at > ext.at)
        .find(|object| &*object.class == "moUnitComponent_c")
        .expect("the unit component is written")
        .body;
    assert_eq!(u32_at(unit + 15), 10_001);
    let origin_id = u32_at(cstring_end(&resolved, "Origin", 0) + 8);
    assert_eq!(
        u32_at(unit + 79),
        origin_id,
        "the projection names the origin"
    );
    // The curve record follows the end of the projection's record (60 bytes
    // after its word) and the curve list's 16-byte head; it writes kind `1`
    // and locus `04 00 02 00`.
    let curve = chain_end + 45 + 2 + 58 + 16;
    assert_eq!(u32_at(curve + 17), 1, "curve kind");
    assert_eq!(resolved[curve + 23..curve + 27], [4, 0, 2, 0]);
    // After the 112-byte curve record, the 22-byte list trailer and the
    // three empty dimension groups, the relation groups: the first two are
    // empty, and the third holds the coincidence (type `9`) of the
    // projection's point (slot `2`) and the centre's (slot `0`).
    let groups = curve + 112 + 22 + 6;
    assert_eq!(
        [u16_at(groups), u16_at(groups + 2), u16_at(groups + 4)],
        [0, 0, 1]
    );
    let relation = groups + 6;
    assert_eq!(u32_at(relation + 28), 9, "coincident");
    let slots = walk
        .trace
        .iter()
        .filter(|object| object.at >= relation + 42 && &*object.class == "sgPointHandle")
        .take(2)
        .map(|handle| u16_at(handle.body))
        .collect::<Vec<_>>();
    assert_eq!(slots, [2, 0]);
    // The circle's point lies at 17 degrees from the centre, as native
    // sketches hold it.
    let (sin, cos) = 17.0_f64.to_radians().sin_cos();
    let at = [f64_at(on + 66), f64_at(on + 74)];
    assert!(
        (at[0] - 0.005 * cos).abs() < 1.0e-15 && (at[1] - 0.005 * sin).abs() < 1.0e-15,
        "{at:?}"
    );
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("the part decodes");
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| loss.code.local_code() != "feature.input-archive-walk-stopped"));
    let circles = decoded
        .ir()
        .design
        .sketch_entities
        .iter()
        .filter_map(|entity| match &entity.definition {
            EntityDefinition::Free(PlanarCurve::Circle { center, radius })
            | EntityDefinition::Defined {
                solved: Some(PlanarCurve::Circle { center, radius }),
                ..
            } => Some((center.get(), radius.get())),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(
        matches!(circles.as_slice(), [(centre, radius)]
            if centre.u.abs() < EPS_PARAMETER && centre.v.abs() < EPS_PARAMETER && (radius - 5.0).abs() < EPS_PARAMETER),
        "{circles:?}"
    );
}

/// A circle away from the origin is written without the origin point's
/// projection and without the coincidence, so no note names an added
/// relation.
#[test]
fn a_circle_away_from_the_origin_adds_no_relation() {
    let ir = cube_with_one_circle([20.0, 0.0]);
    let (bytes, losses) = write_with_losses(&ir);
    assert!(
        losses
            .iter()
            .all(|loss| loss.code.local_code() != "writer.native-sketch-origin-relation-added"),
        "{losses:#?}"
    );
    let (walk, _) = walk(&bytes);
    assert!(!classes(&walk).contains(&"sgExtEnt_c"));
}

#[test]
fn native_sketch_relations_decode_back_and_dimensions_hold_their_values() {
    let bytes = write(&cube_with_constrained_sketches());

    let (walk, _) = walk(&bytes);
    let values = walk
        .parameters
        .iter()
        .filter_map(|parameter| Some((parameter.name.as_str()?, parameter.value)))
        .collect::<Vec<_>>();
    for (name, metres) in [("Turn", 0.003), ("Bore", 0.004)] {
        assert!(
            values
                .iter()
                .any(|(read, value)| *read == name && (value - metres).abs() < EPS_VALUE_E12),
            "{name} in {values:?}"
        );
    }

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("the part decodes");
    let decoded = decoded.ir();
    let end = |operand: &Operand<Planar>| match operand {
        Operand::Entity(id) => decoded
            .design
            .sketch_entities
            .iter()
            .find(|entity| &entity.id == id)
            .and_then(|entity| match entity.definition {
                EntityDefinition::Free(PlanarCurve::Line { end, .. }) => Some(end.get()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{id} is a line")),
        other => panic!("an entity: {other:?}"),
    };
    let relations = decoded
        .design
        .sketch_constraints
        .iter()
        .map(|constraint| &constraint.relation)
        .collect::<Vec<_>>();
    let one = |relation: &dyn Fn(&SketchRelation<Planar>) -> Option<[f64; 2]>| {
        let found = relations
            .iter()
            .copied()
            .filter_map(relation)
            .collect::<Vec<_>>();
        assert_eq!(found.len(), 1, "{relations:?}");
        found[0]
    };
    let horizontal = one(&|relation| match relation {
        SketchRelation::Horizontal { a, b: None } => Some([end(a).u, end(a).v]),
        _ => None,
    });
    let vertical = one(&|relation| match relation {
        SketchRelation::Vertical { a, b: None } => Some([end(a).u, end(a).v]),
        _ => None,
    });
    for (read, written) in [(horizontal, [10.0, 0.0]), (vertical, [10.0, 6.0])] {
        assert!(
            (read[0] - written[0]).hypot(read[1] - written[1]) < EPS_SAME_POINT,
            "{read:?}"
        );
    }
}

/// A driven (reference) dimension is no native sketch dimension, which is
/// driving: the sketch leaves out the dimension, each of its records is named
/// once, and the written part reads back with no parameter in its place.
/// The native tree has a form for the root scope only, and for no program and
/// no publication. Each of them is a loss (§3.4, Content the target cannot
/// hold).
#[test]
fn a_design_record_without_a_native_form_is_charged() {
    use cadmpeg_ir::design::configuration::Publication;
    use cadmpeg_ir::design::ids::{ParameterProgramId, PublicationId};
    use cadmpeg_ir::design::program::{ParameterProgram, ProgramBody};
    let mut ir = cube_with_extrusion();
    let scope = ir.design.scopes[0].definition.clone();
    ir.design.programs.push(ParameterProgram {
        id: ParameterProgramId::mint("synthetic:test:program#sizes").expect("an id"),
        scope: scope.clone(),
        owner: None,
        stage: None,
        name: None,
        body: ProgramBody::Neutral(Vec::new()),
    });
    ir.design.publications.push(Publication {
        id: PublicationId::mint("synthetic:test:publication#mount").expect("an id"),
        scope,
        name: cadmpeg_core::nonblank_literal!("Mount"),
        target: None,
    });
    let (_, losses) = write_with_losses(&ir);
    for arena in ["design.programs", "design.publications"] {
        assert_eq!(
            losses
                .iter()
                .filter(|loss| loss.message.contains(&format!("`{arena}`: 1 record(s)")))
                .map(|loss| loss.code.local_code())
                .collect::<Vec<_>>(),
            ["arena.omitted"],
            "{arena}: {losses:#?}"
        );
    }
}

#[test]
fn a_native_sketch_leaves_out_a_driven_dimension() {
    use cadmpeg_ir::design::parameter::ParameterDefinition;
    let mut ir = cube_with_constrained_sketches();
    for parameter in &mut ir.design.parameters {
        if parameter.id.as_str() == "synthetic:test:parameter#Bore" {
            parameter.definition = ParameterDefinition::Driven;
        }
    }
    let (bytes, losses) = write_with_losses(&ir);
    let (walk, _) = walk(&bytes);
    let names = walk
        .parameters
        .iter()
        .filter_map(|parameter| parameter.name.as_str())
        .collect::<Vec<_>>();
    assert!(names.contains(&"Turn"), "{names:?}");
    assert!(!names.contains(&"Bore"), "{names:?}");
    for (code, record) in [
        (
            "writer.sketch-constraints-omitted",
            "synthetic:test:constraint#bore",
        ),
        (
            "writer.design-records-omitted",
            "synthetic:test:parameter#Bore",
        ),
    ] {
        let named = losses
            .iter()
            .filter(|loss| loss.message.contains(record))
            .map(|loss| loss.code.local_code())
            .collect::<Vec<_>>();
        assert_eq!(named, [code], "{record}");
    }
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("the part decodes");
    assert!(decoded.ir().design.parameters.iter().all(|parameter| {
        parameter
            .name
            .as_ref()
            .is_none_or(|name| !name.as_str().contains("Bore"))
    }));
}

#[test]
fn a_blind_extrusion_is_a_native_feature_in_place_of_the_stored_body() {
    let bytes = write(&cube_with_extrusion());
    let scan = crate::test_support::container::scan(&bytes);
    let payload = |name: &str| {
        scan.sections()
            .find(|section| section.name() == Some(name))
            .map_or_else(
                || panic!("{name} is written"),
                crate::container::Section::payload,
            )
    };
    let config = payload("Contents/Config-0");
    let resolved = payload("Contents/Config-0-ResolvedFeatures");
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let count = crate::archive::resolved_count(resolved).expect("map count");
    let map = crate::archive::class_index_map(config, count, resolved, &ctx)
        .expect("class map")
        .expect("the Config-0 map reaches the ResolvedFeatures count");
    let walk = crate::carchive::walk_configuration(&ctx, &map, resolved, Some(14000), &[])
        .expect("walk")
        .expect("the class map reconciles");
    assert_eq!(walk.status, crate::carchive::Status::End);
    let classes = walk
        .trace
        .iter()
        .map(|object| &*object.class)
        .collect::<Vec<_>>();
    assert!(classes.contains(&"moExtrusion_c"));
    let items = classes
        .iter()
        .filter(|class| **class == "moHistoryFeatItemData_c")
        .count();
    assert_eq!(items, 3, "two sketches and the extrusion");
    assert!(!classes.contains(&"moBaseBody_c"));
    let depths = walk
        .parameters
        .iter()
        .filter(|parameter| parameter.name.as_str() == Some("D1"))
        .map(|parameter| parameter.value)
        .collect::<Vec<_>>();
    assert_eq!(depths, [0.01]);
    let end_spec = walk
        .trace
        .iter()
        .find(|object| &*object.class == "moEndSpec_c")
        .expect("the end specification is written");
    let direction = u32::from_le_bytes(
        resolved[end_spec.body + 10..end_spec.body + 14]
            .try_into()
            .expect("four bytes"),
    );
    assert_eq!(direction, 0, "the extrusion runs along the sketch normal");
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("the part decodes");
    let decoded_ir = decoded.ir();
    let extrude = decoded_ir
        .design
        .features
        .iter()
        .find_map(|feature| match &feature.definition.operation {
            DesignOperation::Extrude(extrude) => Some(extrude),
            _ => None,
        })
        .expect("the extrusion decodes");
    assert_eq!(extrude.output.boolean, Some(Boolean::NewBody));
    let Some(Span::Between { start, end }) = &extrude.span else {
        panic!("a blind span: {extrude:?}");
    };
    let (Limit::AtOrigin, Limit::Amount(depth)) = (start.as_ref(), end.as_ref()) else {
        panic!("a blind span: {extrude:?}");
    };
    let depth = decoded_ir
        .dimension_value(depth)
        .expect("the depth resolves")
        .expect("the depth has a value");
    assert!((depth.get() - 10.0).abs() < EPS_VALUE_E9, "{depth:?}");
    let Picks::Named(picks) = &extrude.profile.picks else {
        panic!("a named profile: {extrude:?}");
    };
    let [picked] = picks.as_slice() else {
        panic!("one profile: {picks:?}");
    };
    let sketch = decoded_ir
        .design
        .sketches
        .iter()
        .find(|sketch| picked.target == PickTarget::Sketch(sketch.id.clone()))
        .expect("the profile is a sketch");
    let owner = decoded_ir
        .design
        .features
        .iter()
        .find(|feature| feature.id == sketch.owner);
    assert_eq!(
        owner.and_then(|feature| feature.name.as_deref()),
        Some("Rectangle")
    );
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
}

/// A part the tree cannot write the extrusion of keeps its sketches, the
/// skeleton and the stored body.
#[test]
fn a_part_whose_extrusion_has_no_native_form_holds_its_stored_body() {
    let mut ir = cube_with_extrusion();
    design::extrude(&mut ir, "Boss").output.boolean = None;
    let (bytes, losses) = write_with_losses(&ir);
    assert!(
        losses
            .iter()
            .all(|loss| loss.code.local_code() != "writer.native-skeleton-omitted"),
        "{losses:#?}"
    );
    assert!(loss(&losses, "writer.features-omitted")
        .message
        .contains("synthetic:test:feature#Boss"));
    let (walk, _) = walk(&bytes);
    let classes = classes(&walk);
    assert!(classes.contains(&"moBaseBody_c"), "{classes:?}");
    assert!(!classes.contains(&"moExtrusion_c"), "{classes:?}");
    let sketches = classes
        .iter()
        .filter(|class| **class == "moProfileFeature_c")
        .count();
    assert_eq!(sketches, 2, "both sketches stay native");
}

/// An extrusion along the normal of a sketch whose normal opposes its
/// plane's runs against the plane's normal.
#[test]
fn an_extrusion_against_its_plane_normal_writes_the_reversed_direction_flag() {
    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Rectangle",
        design::frame(UnitVector3::new(Vector3::new(0.0, 0.0, -1.0)).expect("unit")),
        design::polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 6.0], [0.0, 6.0]]),
    );
    design::push_extrusion(&mut ir, "Boss", "Rectangle", Boolean::NewBody, 5.0);
    let (bytes, losses) = write_with_losses(&ir);
    let (walk, resolved) = walk(&bytes);
    assert!(classes(&walk).contains(&"moExtrusion_c"), "{losses:#?}");
    let end_spec = walk
        .trace
        .iter()
        .find(|object| &*object.class == "moEndSpec_c")
        .expect("the end specification is written");
    let direction = u32::from_le_bytes(
        resolved[end_spec.body + 10..end_spec.body + 14]
            .try_into()
            .expect("four bytes"),
    );
    assert_eq!(direction, 1, "the extrusion runs against the sketch normal");
}

/// The name and header identifier of the named object whose body starts at
/// `body` (sldprt.md §2.3): its name object, a `moNodeName_c` declaration or
/// tag and the name's `CString`, then the header, whose identifier is at
/// +8 and whose string marker is at +16.
fn named_header(stream: &[u8], body: usize) -> Option<(String, u32)> {
    let string = if stream.get(body..body + 2)? == [0xff, 0xff] {
        body + 6 + usize::from(u16::from_le_bytes([stream[body + 4], stream[body + 5]]))
    } else {
        body + 2
    };
    if stream.get(string..string + 3)? != [0xff, 0xfe, 0xff] {
        return None;
    }
    let units = usize::from(*stream.get(string + 3)?);
    let end = string + 4 + 2 * units;
    let name = String::from_utf16(
        &stream
            .get(string + 4..end)?
            .chunks_exact(2)
            .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
            .collect::<Vec<_>>(),
    )
    .ok()?;
    if stream.get(end + 16..end + 19)? != [0xff, 0xfe, 0xff] {
        return None;
    }
    let id = u32::from_le_bytes(stream.get(end + 8..end + 12)?.try_into().ok()?);
    Some((name, id))
}

/// The written part's binary objects hold the default nodes' native
/// identifiers, and a sketch on the Top plane names the plane by feature `3`
/// and plane word `2` (sldprt.md §2.3).
#[test]
fn the_object_streams_hold_the_default_node_identifiers_and_the_top_plane_pair() {
    let bytes = write(&cube_with_sketches(10.0, 6.0));
    let (walk, resolved) = walk(&bytes);
    let mut named = std::collections::BTreeMap::<&str, Vec<(String, u32)>>::new();
    for object in &walk.trace {
        if let Some(head) = named_header(&resolved, object.body) {
            named.entry(&object.class).or_default().push(head);
        }
    }
    let ids = |class: &str| {
        named
            .get(class)
            .map(|heads| heads.iter().map(|(_, id)| *id).collect::<Vec<_>>())
            .unwrap_or_default()
    };
    assert_eq!(
        named.get("moRefPlane_c").cloned().unwrap_or_default(),
        [
            ("Front Plane".to_owned(), 2),
            ("Top Plane".to_owned(), 3),
            ("Right Plane".to_owned(), 4)
        ]
    );
    for (class, id) in [
        ("moDetailCabinet_c", 1),
        ("moOriginProfileFeature_c", 5),
        ("moDocsFolder_c", 7),
        ("moCommentsFolder_c", 8),
        ("moSolidBodyFolder_c", 9),
        ("moSurfaceBodyFolder_c", 10),
        ("moMaterialFolder_c", 11),
        ("moEqnFolder_c", 16),
        ("moSensorFolder_c", 19),
        ("moFavoriteFolder_c", 20),
        ("moHistoryFolder_c", 21),
        ("moSelectionSetFolder_c", 22),
    ] {
        assert_eq!(ids(class), [id], "{class}");
    }
    let mut sketches = ids("moProfileFeature_c");
    sketches.sort_unstable();
    assert_eq!(sketches, [23, 24]);
    // Each sketch's `moCompRefPlane_c` opens with a `moUnitComponent_c`
    // (79 bytes of body in a part of `swVersion` 14000) and then names a
    // default plane by its u32 feature number, a u32 time stamp, u16 `0`, the
    // plane's u16 word, u16 `0` and a flag: `0` for the Front plane, `1` (a
    // rotation follows) for the Top plane.
    let mut planes = Vec::new();
    for (index, object) in walk.trace.iter().enumerate() {
        if &*object.class != "moCompRefPlane_c" {
            continue;
        }
        let sketch = walk.trace[..index]
            .iter()
            .rev()
            .find(|owner| &*owner.class == "moProfileFeature_c")
            .and_then(|owner| named_header(&resolved, owner.body))
            .map(|(name, _)| name);
        let unit = &walk.trace[index + 1];
        assert_eq!(&*unit.class, "moUnitComponent_c");
        assert_eq!(unit.at, object.body);
        let at = unit.body + 79;
        let u16_at = |offset: usize| u16::from_le_bytes([resolved[offset], resolved[offset + 1]]);
        assert_eq!(u16_at(at + 8), 0);
        assert_eq!(u16_at(at + 12), 0);
        planes.push((
            sketch,
            u32::from_le_bytes(resolved[at..at + 4].try_into().expect("four bytes")),
            u16_at(at + 10),
            resolved[at + 14],
        ));
    }
    assert!(
        planes.contains(&(Some("Rectangle".to_owned()), 2, 3, 0)),
        "the Rectangle sketch names the Front plane: {planes:?}"
    );
    assert!(
        planes.contains(&(Some("Arcs".to_owned()), 3, 2, 1)),
        "the Arcs sketch names the Top plane: {planes:?}"
    );
}

#[test]
fn a_part_that_holds_a_history_cadmpeg_wrote_decodes_as_its_native_tree() {
    use crate::test_support::container::{make_block, outer_header, scan};
    use cadmpeg_core::decode::View;

    let written = write(&cube_with_extrusion());
    let mut native = outer_header();
    for block in &scan(&written).blocks {
        let name = View::u32_le_at(&written, block.offset + 22).expect("a name length");
        let end = block.offset + 26 + usize::try_from(name + block.comp_sz).expect("an extent");
        native.extend(&written[block.offset..end]);
    }
    let mut released = native.clone();
    released.extend(make_block(
        0x42,
        "Contents/Keywords-0",
        br#"<Keywords><Extrusion Name="Other" Type="BossExtrude" id="90"><Dimension Name="D1">3mm</Dimension></Extrusion></Keywords>"#,
    ));
    let decode = |bytes: Vec<u8>| {
        SldprtCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("the part decodes")
    };
    let (native, released) = (decode(native), decode(released));
    assert!(native.ir().design.features.len() > 1);
    assert_eq!(native.ir().design, released.ir().design);
    assert_eq!(native.ir().geometry, released.ir().geometry);
    let (ignored, others): (Vec<_>, Vec<_>) = released
        .report()
        .losses
        .iter()
        .partition(|loss| loss.code.local_code() == "history.summary-ignored");
    assert_eq!(others, native.report().losses.iter().collect::<Vec<_>>());
    let [ignored] = ignored.as_slice() else {
        panic!("one loss: {ignored:?}");
    };
    assert_eq!(ignored.severity, cadmpeg_ir::report::Severity::Info);
    assert!(
        ignored.message.contains("Contents/Keywords-0"),
        "{}",
        ignored.message
    );
}
