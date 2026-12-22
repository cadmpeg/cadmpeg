// SPDX-License-Identifier: Apache-2.0
//! The profile an extrude picks: its whole sketch, whose curves of state
//! `0` are construction and bound no region, and the note charged where the
//! sketch's closed regions differ from the stored profile (§6 "Sources";
//! §6.1 "Flags" and "Profiles and regions").

use std::collections::HashSet;

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::swept::Extrude;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::document::CadIr;

use super::super::read::selections::Hops;
use super::{assert_no_design_findings, no_ids, noted, timeline_feature};
use crate::design_read::DesignRead;
use crate::loss::SldprtLossCode;

pub(super) fn entity(key: &str) -> SketchEntityId {
    SketchEntityId::mint(format!("sldprt:model:sketch-entity#test:{key}")).unwrap()
}

/// The rectangle and circle as codec-owned readings.
pub(crate) fn read_fixture(diameter: f64) -> (CadIr, DesignRead) {
    let keywords = format!(
        r#"<Keywords Name="Block">
        <Feature Name="Front" id="2"/><Feature Name="Top" id="3"/><Feature Name="Right" id="4"/>
        <Sketch Name="Origin" Type="OriginProfileFeature" id="106"/>
        <Sketch Name="Sketch1" Type="ProfileFeature" id="8">
            <Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension>
            <Dimension Name="D3">&lt;MOD-DIAM&gt;{diameter}</Dimension>
        </Sketch>
        <Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="D1">10</Dimension></Extrusion>
    </Keywords>"#
    );
    let ir = super::part_with_history(
        keywords.as_bytes(),
        &[
            ("moRefPlane_c", "Front", 2),
            ("moRefPlane_c", "Top", 3),
            ("moRefPlane_c", "Right", 4),
            ("moOriginProfileFeature_c", "Origin", 106),
            ("moProfileFeature_c", "Sketch1", 8),
            ("moExtrusion_c", "Boss", 7),
        ],
    );
    read_fixture_for(ir)
}

/// Add the standard sketch readings to a part with the same named history.
pub(crate) fn read_fixture_for(ir: CadIr) -> (CadIr, DesignRead) {
    use crate::design_read::nodes::{Node, Profile, Role};
    use crate::design_read::relations::{
        SketchConstraint, SketchConstraintDefinitionInput as Kind, SketchLocus, SketchNativeOperand,
    };
    use crate::design_read::sketches::{
        Sketch, SketchEntity, SketchGeometry, SketchGeometryDefinition as Geometry,
        SketchPlacement, SketchProfiles,
    };
    use cadmpeg_ir::design::ids::{SketchConstraintId, SketchId};
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_ir::scalar::Length;

    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let histories = &native.feature_histories;
    let mut nodes = crate::design_read::nodes::read(
        histories,
        &crate::resolved_features::datums::Datums::default(),
        &native.feature_input_lanes,
    )
    .unwrap();
    let sketch_id = SketchId::mint("sldprt:model:sketch#test").unwrap();
    let node = nodes
        .iter_mut()
        .find(|node| node.name.as_deref() == Some("Sketch1"))
        .unwrap();
    let owner = node.id.clone();
    let native_ref = node.native_ref.clone();
    node.role = Role::Sketch(Some(sketch_id.clone()));
    let boss: &mut Node = nodes
        .iter_mut()
        .find(|node| node.name.as_deref() == Some("Boss"))
        .unwrap();
    boss.role = Role::Extrude(Profile::Record(native_ref));
    let parameters = crate::history::parameters::project_parameters(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        histories,
    )
    .unwrap();
    let parameter = |name: &str| {
        parameters
            .iter()
            .find(|parameter| parameter.owner.as_ref() == Some(&owner) && parameter.name == name)
            .unwrap()
            .id
            .clone()
    };
    let (width, height, diameter) = (parameter("D1"), parameter("D2"), parameter("D3"));
    let sketch = Sketch {
        id: sketch_id.clone(),
        name: Some("Sketch1".into()),
        configuration: None,
        placement: SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        profiles: SketchProfiles::default(),
        native_ref: None,
    };
    let make = |key: &str, geometry: Geometry| {
        SketchEntity::new(
            entity(key),
            sketch_id.clone(),
            SketchGeometry::try_from(geometry).unwrap(),
        )
    };
    let corners = [
        ("a", 0.0, 0.0),
        ("b", 50.0, 0.0),
        ("c", 50.0, 30.0),
        ("d", 0.0, 30.0),
    ];
    let mut entities = Vec::new();
    for (key, u, v) in corners {
        entities.push(
            make(
                key,
                Geometry::Point {
                    position: Point2::new(u, v),
                },
            )
            .with_native_ref(Some(format!("native:{key}"))),
        );
    }
    for (index, (key, u, v)) in corners.iter().enumerate() {
        let (next, x, y) = corners[(index + 1) % corners.len()];
        entities.push(
            make(
                &format!("l{index}"),
                Geometry::Line {
                    start: Point2::new(*u, *v),
                    end: Point2::new(x, y),
                },
            )
            .with_native_ref(Some(format!("native:l{index}")))
            .with_endpoint_refs(vec![format!("native:{key}"), format!("native:{next}")]),
        );
    }
    entities.push(make(
        "hole",
        Geometry::Circle {
            center: Point2::new(25.0, 15.0),
            radius: Length::new(5.0).unwrap(),
        },
    ));
    let constraint = |id: usize, kind: Kind, driving| SketchConstraint {
        id: SketchConstraintId::mint(format!("sldprt:model:sketch-constraint#test:{id}")).unwrap(),
        sketch: sketch_id.clone(),
        definition: kind.try_into().unwrap(),
        driving,
        native_ref: None,
    };
    let constraints = vec![
        constraint(
            0,
            Kind::CoincidentLoci {
                loci: vec![
                    SketchLocus::End(entity("l0")),
                    SketchLocus::Start(entity("l1")),
                ],
            },
            None,
        ),
        constraint(
            1,
            Kind::HorizontalDistance {
                first: SketchLocus::Start(entity("l1")),
                second: SketchLocus::Start(entity("l0")),
                parameter: width,
            },
            Some(true),
        ),
        constraint(
            2,
            Kind::Native {
                native_kind: cadmpeg_core::nonblank_literal!("sgPntPntVertDist"),
                native_flags: None,
                native_properties: std::collections::BTreeMap::default(),
                entities: Vec::new(),
                parameter: Some(height),
                operands: [1, 2]
                    .into_iter()
                    .map(|object_index| SketchNativeOperand {
                        native_kind: cadmpeg_core::nonblank_literal!("5681"),
                        object_index: Some(object_index),
                        native_ref: None,
                    })
                    .collect(),
            },
            Some(true),
        ),
        constraint(
            4,
            Kind::Diameter {
                entity: entity("hole"),
                parameter: diameter,
            },
            Some(true),
        ),
        constraint(
            3,
            Kind::Native {
                native_kind: cadmpeg_core::nonblank_literal!("sldprt:sketch-relation:17"),
                native_flags: None,
                native_properties: std::collections::BTreeMap::default(),
                entities: vec![entity("l2")],
                parameter: None,
                operands: Vec::new(),
            },
            None,
        ),
    ];
    (
        ir,
        DesignRead {
            nodes,
            parameters,
            sketches: vec![sketch],
            sketch_entities: entities,
            sketch_constraints: constraints,
            ..DesignRead::default()
        },
    )
}

/// Sets the profile loops of the fixture's sketch, each a list of entity
/// keys and their `reversed` flags.
pub(super) fn set_read_profiles(read: &mut DesignRead, loops: &[&[(&str, bool)]]) {
    read.sketches[0].profiles = loops
        .iter()
        .map(|uses| {
            uses.iter()
                .map(
                    |(key, reversed)| crate::design_read::sketches::SketchEntityUse {
                        entity: entity(key),
                        reversed: *reversed,
                    },
                )
                .collect()
        })
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
}

/// Projects the fixture's design with `outside` read from curve records of
/// state `0`, states it in `ir`, and returns the typed extrude and the
/// projection's notes.
pub(super) fn project_read(
    ir: &mut CadIr,
    read: &DesignRead,
    outside: &HashSet<SketchEntityId>,
) -> (Extrude, super::super::typed::Typed<'static>) {
    let (extrude, typed) = project_read_with_loss(ir, read, outside);
    assert!(typed.loss.is_none(), "{:?}", typed.loss);
    (extrude, typed)
}

fn project_read_with_loss(
    ir: &mut CadIr,
    read: &DesignRead,
    outside: &HashSet<SketchEntityId>,
) -> (Extrude, super::super::typed::Typed<'static>) {
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let mut timeline = super::super::tree::timeline(&native.feature_histories).unwrap();
    let definition = ir.design.scopes[0].definition.clone();
    let entries = super::super::parameters::Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline,
    )
    .unwrap();
    let mut typed = super::super::typed::project(
        &ir.model.tessellations,
        read,
        &super::super::read::Read::new(
            &native.feature_histories,
            &[],
            &crate::resolved_features::datums::Datums::default(),
            &crate::resolved_features::datums::Datums::default(),
            Hops::default(),
            super::objects(&native.feature_histories, &native.feature_input_lanes),
            ir.tolerances.angular.get(),
        ),
        &mut timeline,
        &entries,
        &super::super::typed::Scope {
            ctx: &cadmpeg_core::decode::test_support::service_decode_context(),
            definition: &definition,
            outside_profile: outside,
            geometry: &ir.geometry,
            linear: ir.tolerances.linear.get(),
            configured: &[],
            active: None,
            built: None,
            sheet: crate::design_v11::sheet_metal::Inputs::default(),
        },
        no_ids(),
    )
    .expect("the session admits the evaluation");
    let FeatureOperation::Extrude(extrude) =
        &timeline_feature(&timeline, "Boss").definition.operation
    else {
        panic!("the extrude is typed");
    };
    let extrude = extrude.as_ref().clone();
    let (parameters, _, _) = entries.parameters(
        &definition,
        &super::super::parameters::Readings {
            decoded: super::super::parameters::Decoded::new(
                &read.parameters,
                &[],
                &crate::resolved_features::assembly::ConfigurationMaps::new(),
            ),
            length_unit: Some(UnitSymbol::Mm),
            length_places: None,
            bound: std::mem::take(&mut typed.bound),
            conic_ratio: std::mem::take(&mut typed.conic_ratio),
            measured: std::mem::take(&mut typed.measured),
            driven: std::mem::take(&mut typed.references),
            manager: std::collections::HashMap::new(),
            confirmed: HashSet::new(),
            exact: std::collections::HashMap::new(),
        },
    );
    ir.design.features = timeline.features;
    ir.design.parameters = parameters;
    ir.design.sketches = std::mem::take(&mut typed.sketches.records);
    cadmpeg_ir::design::projection::name_sketch_owners(&mut ir.design, "sldprt");
    ir.design.sketch_entities = std::mem::take(&mut typed.sketches.entities);
    ir.design.sketch_constraints = std::mem::take(&mut typed.sketches.constraints);
    (extrude, typed)
}

pub(crate) fn project_extrude(
    ir: &mut CadIr,
    read: &DesignRead,
    outside: &HashSet<SketchEntityId>,
) -> Extrude {
    project_read(ir, read, outside).0
}

fn targets(extrude: &Extrude) -> Vec<PickTarget> {
    let Picks::Named(picks) = &extrude.profile.picks else {
        panic!("the profile names its picks");
    };
    picks
        .as_slice()
        .iter()
        .map(|pick| pick.target.clone())
        .collect()
}

/// The fixture's rectangle and the circle inside it: the decoder resolved
/// both loops, and the extrude still picks the whole sketch, which keeps its
/// meaning when an edit adds a loop.
#[test]
fn an_extrude_picks_its_whole_sketch() {
    let (mut ir, mut read) = read_fixture(10.0);
    set_read_profiles(
        &mut read,
        &[
            &[("l0", false), ("l1", false), ("l2", false), ("l3", false)],
            &[("hole", false)],
        ],
    );
    let (extrude, typed) = project_read(&mut ir, &read, &HashSet::new());
    let sketch = read.sketches[0].id.clone();
    assert_eq!(targets(&extrude), vec![PickTarget::Sketch(sketch)]);
    assert!(
        typed.state_construction.is_empty(),
        "{:?}",
        typed.state_construction
    );
    assert!(noted(
        &typed.operation_notes(),
        SldprtLossCode::DesignExtrudeProfileDiffers
    )
    .is_none());
    assert_no_design_findings(&ir);
}

/// A diagonal read from a curve record of state `0` is construction, so it
/// bounds no region of the whole-sketch pick, and is reported; the rectangle
/// and the circle state no flag.
#[test]
fn a_curve_of_state_zero_is_construction() {
    let (mut ir, mut read) = read_fixture(10.0);
    read.sketch_entities.push(line(
        &read.sketches[0].id,
        "diagonal",
        [0.0, 0.0],
        [50.0, 30.0],
    ));
    set_read_profiles(
        &mut read,
        &[
            &[("l0", false), ("l1", false), ("l2", false), ("l3", false)],
            &[("hole", false)],
        ],
    );
    let (extrude, typed) = project_read(&mut ir, &read, &HashSet::from([entity("diagonal")]));
    let construction = |key: &str| {
        ir.design
            .sketch_entities
            .iter()
            .find(|candidate| candidate.id == entity(key))
            .unwrap()
            .construction
    };
    assert_eq!(construction("diagonal"), Some(true));
    assert_eq!(construction("l0"), None);
    assert_eq!(construction("hole"), None);
    assert_eq!(
        targets(&extrude),
        vec![PickTarget::Sketch(read.sketches[0].id.clone())]
    );
    let note = crate::design_v11::typed::state_construction(&typed.state_construction)
        .expect("the construction reading is reported");
    assert_eq!(
        note.code,
        SldprtLossCode::DesignSketchConstructionAssumed.kind()
    );
    assert!(note.message.contains(entity("diagonal").as_str()));
    assert!(noted(
        &typed.operation_notes(),
        SldprtLossCode::DesignExtrudeProfileDiffers
    )
    .is_none());
    assert_no_design_findings(&ir);
}

/// Adds the upper half of a ring about (100, 0), radii 5 and 10, to the
/// fixture's sketch: two arcs and the two lines that join their ends.
fn add_c_ring(read: &mut DesignRead) {
    use crate::design_read::sketches::{SketchEntity, SketchGeometryDefinition as Geometry};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::{Angle, Length};
    let sketch = read.sketches[0].id.clone();
    let arc = |key: &str, radius: f64| {
        SketchEntity::new(
            entity(key),
            sketch.clone(),
            Geometry::Arc {
                center: Point2::new(100.0, 0.0),
                radius: Length::new(radius).unwrap(),
                start_angle: Angle::new(0.0).unwrap(),
                end_angle: Angle::new(std::f64::consts::PI).unwrap(),
            }
            .try_into()
            .unwrap(),
        )
    };
    for added in [
        arc("outer", 10.0),
        arc("inner", 5.0),
        line(&sketch, "left", [90.0, 0.0], [95.0, 0.0]),
        line(&sketch, "right", [105.0, 0.0], [110.0, 0.0]),
    ] {
        read.sketch_entities.push(added);
    }
}

fn line(
    sketch: &cadmpeg_ir::design::ids::SketchId,
    key: &str,
    from: [f64; 2],
    to: [f64; 2],
) -> crate::design_read::sketches::SketchEntity {
    use crate::design_read::sketches::{SketchEntity, SketchGeometryDefinition as Geometry};
    use cadmpeg_ir::math::Point2;
    SketchEntity::new(
        entity(key),
        sketch.clone(),
        Geometry::Line {
            start: Point2::new(from[0], from[1]),
            end: Point2::new(to[0], to[1]),
        }
        .try_into()
        .unwrap(),
    )
}

const PROFILE: &[&[(&str, bool)]] = &[
    &[("l0", false), ("l1", false), ("l2", false), ("l3", false)],
    &[("hole", false)],
    &[
        ("outer", false),
        ("left", false),
        ("inner", true),
        ("right", false),
    ],
];

/// The stored profile holds the rectangle, its circle and a C-shaped ring,
/// and the sketch holds nothing else: the whole-sketch pick's regions are
/// that profile, and no note is charged.
#[test]
fn a_sketch_whose_regions_are_the_stored_profile_charges_nothing() {
    let (mut ir, mut read) = read_fixture(10.0);
    add_c_ring(&mut read);
    set_read_profiles(&mut read, PROFILE);
    let (_, typed) = project_read(&mut ir, &read, &HashSet::new());
    assert!(noted(
        &typed.operation_notes(),
        SldprtLossCode::DesignExtrudeProfileDiffers
    )
    .is_none());
}

/// A line joins the ends of the C-shaped ring's inner arc, which the stored
/// profile leaves out: the whole-sketch pick also takes the half disc the
/// line closes, outside the stored profile, and the note names the extrude
/// and the extra region.
#[test]
fn a_line_closing_a_c_ring_charges_an_extra_region() {
    let (mut ir, mut read) = read_fixture(10.0);
    add_c_ring(&mut read);
    read.sketch_entities.push(line(
        &read.sketches[0].id,
        "chord",
        [95.0, 0.0],
        [105.0, 0.0],
    ));
    set_read_profiles(&mut read, PROFILE);
    let (extrude, typed) = project_read(&mut ir, &read, &HashSet::new());
    assert_eq!(
        targets(&extrude),
        vec![PickTarget::Sketch(read.sketches[0].id.clone())]
    );
    let notes = typed.operation_notes();
    let note = noted(&notes, SldprtLossCode::DesignExtrudeProfileDiffers)
        .expect("the difference from the stored profile is reported");
    assert_eq!(
        note.code,
        SldprtLossCode::DesignExtrudeProfileDiffers.kind()
    );
    assert_eq!(note.severity, cadmpeg_ir::report::Severity::Warning);
    let boss = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Boss"))
        .unwrap();
    assert!(note.message.contains(boss.id.as_str()), "{}", note.message);
    assert!(
        note.message
            .contains("(extra region outside the stored profile)"),
        "{}",
        note.message
    );
    assert_no_design_findings(&ir);
}

/// The top edge of the rectangle is read from a curve record of state `0`,
/// and the rectangle closes only through it: it stays profile geometry and
/// is not reported as construction. The stored profile holds only the
/// circle, which the pick leaves out of the rectangle, so the note names the
/// rectangle's region as extra and the circle's as missing.
#[test]
fn a_curve_of_state_zero_that_closes_the_profile_stays_profile_geometry() {
    let (mut ir, mut read) = read_fixture(10.0);
    set_read_profiles(&mut read, &[&[("hole", false)]]);
    let (_, typed) = project_read(&mut ir, &read, &HashSet::from([entity("l2")]));
    let l2 = ir
        .design
        .sketch_entities
        .iter()
        .find(|candidate| candidate.id == entity("l2"))
        .unwrap();
    assert_eq!(l2.construction, None);
    assert!(
        typed.state_construction.is_empty(),
        "{:?}",
        typed.state_construction
    );
    let notes = typed.operation_notes();
    let note = noted(&notes, SldprtLossCode::DesignExtrudeProfileDiffers)
        .expect("the difference from the stored profile is reported");
    assert!(
        note.message
            .contains("(extra region outside the stored profile; missing region, the pick leaves out a region of the stored profile)"),
        "{}",
        note.message
    );
}

/// A sketch whose decoder read no profile loop is not compared, and the
/// note says why.
#[test]
fn an_extrude_whose_sketch_has_no_stored_loop_is_reported_unchecked() {
    let (mut ir, mut read) = read_fixture(10.0);
    set_read_profiles(&mut read, &[]);
    let (extrude, typed) = project_read(&mut ir, &read, &HashSet::new());
    assert_eq!(
        targets(&extrude),
        vec![PickTarget::Sketch(read.sketches[0].id.clone())]
    );
    assert!(noted(
        &typed.operation_notes(),
        SldprtLossCode::DesignExtrudeProfileDiffers
    )
    .is_none());
    let note = noted(
        &typed.operations,
        SldprtLossCode::DesignExtrudeProfileUnchecked,
    )
    .expect("the uncompared profile is reported");
    assert_eq!(
        note.code,
        SldprtLossCode::DesignExtrudeProfileUnchecked.kind()
    );
    assert_eq!(note.severity, cadmpeg_ir::report::Severity::Info);
    assert!(
        note.message.contains("(no stored profile loop)"),
        "{}",
        note.message
    );
    assert!(noted(&typed.operations, SldprtLossCode::DesignExtrudeSketchEmpty).is_none());
}

/// Every curve of the sketch is read from a curve record of state `0`, and
/// no other curve closes through them: all are construction, the sketch
/// holds no profile curve, and the note says the pick takes no region.
#[test]
fn an_extrude_whose_sketch_holds_no_profile_curve_is_reported_empty() {
    let (mut ir, mut read) = read_fixture(10.0);
    set_read_profiles(&mut read, &[]);
    let outside = ["l0", "l1", "l2", "l3", "hole"]
        .into_iter()
        .map(entity)
        .collect::<HashSet<_>>();
    let (_, typed) = project_read(&mut ir, &read, &outside);
    let note = noted(&typed.operations, SldprtLossCode::DesignExtrudeSketchEmpty)
        .expect("the empty profile is reported");
    assert_eq!(note.code, SldprtLossCode::DesignExtrudeSketchEmpty.kind());
    assert_eq!(note.severity, cadmpeg_ir::report::Severity::Warning);
    let boss = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Boss"))
        .unwrap();
    assert!(note.message.contains(boss.id.as_str()), "{}", note.message);
    assert!(noted(
        &typed.operations,
        SldprtLossCode::DesignExtrudeProfileUnchecked
    )
    .is_none());
    assert!(noted(&typed.operations, SldprtLossCode::SketchRecordsUnread).is_none());
}

/// The feature picks a sketch the read states no entity of, whose records
/// the decoder read as none: the note names the sketch beside the feature
/// that picks it, with what the sketch object gives of it.
#[test]
fn a_picked_sketch_that_holds_no_entity_charges_its_unread_records() {
    let (mut ir, mut read) = read_fixture(10.0);
    read.sketch_entities.clear();
    read.sketch_constraints.clear();
    set_read_profiles(&mut read, &[]);
    let (_, typed) = project_read(&mut ir, &read, &HashSet::new());
    let sketch = read.sketches[0].id.clone();
    let note = noted(&typed.operations, SldprtLossCode::SketchRecordsUnread)
        .expect("the unread records of the picked sketch are reported");
    assert_eq!(note.code, SldprtLossCode::SketchRecordsUnread.kind());
    assert_eq!(note.severity, cadmpeg_ir::report::Severity::Warning);
    let boss = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Boss"))
        .unwrap();
    assert!(
        note.message
            .starts_with("1 sketch that an extrude or a revolve picks holds no entity"),
        "{}",
        note.message
    );
    assert!(
        note.message.contains(
            "no curve record of the sketch object gives a curve or a point of the sketch, \
             so the curves the pick takes are unread"
        ),
        "{}",
        note.message
    );
    assert!(note.message.contains(sketch.as_str()), "{}", note.message);
    assert!(note.message.contains(boss.id.as_str()), "{}", note.message);
    assert!(note.message.contains("\"Boss\""), "{}", note.message);
}

#[test]
fn an_extrude_of_a_numbered_sketch_alias_picks_the_shared_sketch() {
    use crate::design_read::nodes::{Profile, Role};
    let ir = super::part_with_history(
        br#"<Keywords Name="Block">
          <Feature Name="Front" id="2"/><Feature Name="Top" id="3"/><Feature Name="Right" id="4"/>
          <Sketch Name="Origin" Type="OriginProfileFeature" id="106"/>
          <Sketch Name="Sketch1" Type="ProfileFeature" id="8"><Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension><Dimension Name="D3">&lt;MOD-DIAM&gt;10</Dimension></Sketch>
          <Sketch Name="Sketch1&lt;3&gt;" Type="ProfileFeature" id="9"><Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension><Dimension Name="D3">&lt;MOD-DIAM&gt;10</Dimension></Sketch>
          <Extrusion Name="Boss" Type="BossExtrude" id="10"><Dimension Name="D1">10</Dimension></Extrusion>
        </Keywords>"#,
        &[("moRefPlane_c", "Front", 2), ("moRefPlane_c", "Top", 3), ("moRefPlane_c", "Right", 4),
          ("moOriginProfileFeature_c", "Origin", 106), ("moProfileFeature_c", "Sketch1", 8),
          ("moProfileFeature_c", "Sketch1<3>", 9), ("moExtrusion_c", "Boss", 10)],
    );
    let (mut ir, mut read) = read_fixture_for(ir);
    let base = read
        .nodes
        .iter()
        .find(|node| node.name.as_deref() == Some("Sketch1"))
        .unwrap()
        .id
        .clone();
    let alias = read
        .nodes
        .iter_mut()
        .find(|node| node.name.as_deref() == Some("Sketch1<3>"))
        .unwrap();
    alias.repeats = Some(base);
    let alias_record = alias.native_ref.clone();
    let boss = read
        .nodes
        .iter_mut()
        .find(|node| node.name.as_deref() == Some("Boss"))
        .unwrap();
    boss.role = Role::Extrude(Profile::Record(alias_record));
    let (extrude, typed) = project_read_with_loss(&mut ir, &read, &HashSet::new());
    assert!(typed.loss.as_ref().is_some_and(|loss| loss
        .message
        .contains("the sketch feature names no planar sketch")));
    assert_eq!(
        targets(&extrude),
        vec![PickTarget::Sketch(read.sketches[0].id.clone())]
    );
}
