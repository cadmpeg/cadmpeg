// SPDX-License-Identifier: Apache-2.0

use crate::resolved_features::stream_votes::StreamVotes;
use crate::test_support::carchive::walk_of;
use std::collections::HashSet;

use cadmpeg_ir::design::configuration::{DesignConfiguration, Overrides};
use cadmpeg_ir::design::construction::{
    AnyConstruction, AxisValue, ConstructionInput, FrameValue, InputReference, PlaneValue,
    Relation, ScalarDimension,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::selection::{
    Anchor, NativeOwner, PickContext, PickTarget, Picked, Picks, Selection,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::scalar::UnitVector3;

use super::super::configurations::Configurations;
use super::super::read::selections::Hops;
use super::{assert_no_design_findings, no_ids, part_with_history, timeline_feature};
use crate::loss::SldprtLossCode;
use crate::native::SldprtNative;
use crate::resolved_features::curves::node_plane_frames;
use crate::resolved_features::datums::{Axis, Datums, Plane, PlaneFace};
use crate::resolved_features::profiles::ExactProfiles;
use crate::test_support::datums::frame;

fn plane_at(z: f64) -> Plane {
    Plane {
        frame: Some(frame([0.0, 0.0, z], [0.0, 0.0, 2.0], [1.0, 0.0, 0.0])),
        ..Plane::default()
    }
}

struct Part {
    ir: CadIr,
    native: SldprtNative,
    datums: Datums,
    walked: Option<ExactProfiles>,
}

impl Part {
    fn stated(&self) -> crate::design_read::DesignRead {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        crate::design_read::DesignRead {
            nodes: crate::node_read::read(
                &self.native.feature_histories,
                &self.datums,
                &[],
                &crate::resolved_features::stream_votes::StreamVotes::default(),
            )
            .unwrap(),
            parameters: crate::history::parameters::project_parameters(
                &ctx,
                &self.native.feature_histories,
            )
            .unwrap(),
            ..Default::default()
        }
    }

    fn record(&self, name: &str) -> String {
        self.native.feature_histories[0]
            .features
            .iter()
            .find(|record| record.name == name)
            .unwrap()
            .id
            .clone()
    }

    fn store(&mut self, name: &str, plane: Plane) {
        let record = self.record(name);
        self.datums.planes.insert(record, plane);
        let axes = std::mem::take(&mut self.datums.axes);
        self.datums
            .place(
                &self.native.feature_histories,
                &[],
                &mut StreamVotes::default(),
            )
            .unwrap();
        self.datums.axes = axes;
    }

    fn read<'a>(&'a self, datums: &'a Datums) -> super::super::read::Read<'a> {
        let lanes = match &self.walked {
            Some(_) => self.native.feature_input_lanes.as_slice(),
            None => &[],
        };
        let mut objects = super::objects(&self.native.feature_histories, lanes);
        if let Some(walked) = &self.walked {
            objects.witnessed.exact_profiles = walked;
        }
        super::super::read::Read::new(
            &self.native.feature_histories,
            lanes,
            datums,
            &self.datums,
            Hops::default(),
            objects,
            self.ir.tolerances,
        )
    }

    fn typed(&self) -> Projected<'_> {
        self.typed_with(&[])
    }

    fn typed_with(&self, stated: &[(&str, &Datums)]) -> Projected<'_> {
        let configured = stated
            .iter()
            .map(|(key, datums)| (configuration_id(key), self.read(datums)))
            .collect::<Vec<_>>();
        let Self {
            ir, native, datums, ..
        } = self;
        let mut timeline = super::super::tree::timeline(&native.feature_histories).unwrap();
        let entries = super::super::parameters::Entries::new(
            &native.feature_histories,
            &native.feature_histories,
            &timeline,
        )
        .unwrap();
        let typed = super::super::typed::project(
            &ir.model.tessellations,
            &self.stated(),
            &self.read(datums),
            &mut timeline,
            &entries,
            &super::super::typed::Scope {
                ctx: &cadmpeg_core::decode::test_support::service_decode_context(),
                definition: &ir.design.scopes[0].definition,
                outside_profile: &HashSet::new(),
                geometry: &ir.geometry,
                linear: ir.tolerances.linear.get(),
                configured: &configured,
                active: configured.first().map(|(id, _)| id),
                built: None,
                sheet: crate::design_v11::sheet_metal::Inputs::default(),
            },
            no_ids(),
        )
        .expect("the session admits the evaluation");
        (timeline, entries, typed)
    }
}

fn configuration_id(key: &str) -> ConfigurationId {
    ConfigurationId::mint(format!("sldprt:model:configuration#{key}")).unwrap()
}

fn stated_otherwise(
    part: &Part,
    other: &Datums,
) -> (Vec<Feature>, Option<cadmpeg_ir::report::loss::LossNote>) {
    stated_in(part, &part.datums, other)
}

fn stated_in(
    part: &Part,
    active: &Datums,
    other: &Datums,
) -> (Vec<Feature>, Option<cadmpeg_ir::report::loss::LossNote>) {
    let (mut timeline, _, typed) = part.typed_with(&[("Active", active), ("Other", other)]);
    let record = |key: &str| {
        DesignConfiguration::new(
            configuration_id(key),
            part.ir.design.scopes[0].definition.clone(),
            Overrides::default(),
        )
    };
    let mut configurations = Configurations {
        records: vec![record("Active"), record("Other")],
        active: Some(configuration_id("Active")),
    };
    let note = super::super::configurations::definitions::project(
        &mut configurations,
        &mut timeline.features,
        &typed.configured,
        &typed.active,
        &super::objects(&[], &[]),
        &part.stated(),
        &[],
    );
    (timeline.features, note)
}

fn configuration(name: &str, plane: Plane) -> Datums {
    let mut configured = part();
    configured.store(name, plane);
    configured.datums
}

type Projected<'a> = (
    super::super::tree::Timeline,
    super::super::parameters::Entries<'a>,
    super::super::typed::Typed<'a>,
);

fn part() -> Part {
    let keywords = br#"<Keywords Name="Datums">
        <Feature Name="Front" id="2"/>
        <Feature Name="Top" id="3"/>
        <Feature Name="Right" id="4"/>
        <Sketch Name="Origin" Type="OriginProfileFeature" id="106"/>
        <Feature Name="Plane1" Type="RefPlane" id="30"/>
        <Feature Name="Axis1" Type="RefAxis" id="31"/>
        <Feature Name="Plane2" Type="RefPlane" id="32"/>
        <Feature Name="Plane3" Type="RefPlane" id="33"/>
        <Feature Name="Point1" Type="RefPoint" id="34"/>
        <Feature Name="Csys1" Type="CoordSys" id="35"/>
        <Feature Name="Plane4" Type="RefPlane" id="36"/>
        <Feature Name="Plane5" Type="RefPlane" id="37">
            <Dimension Name="D1">30deg</Dimension>
        </Feature>
    </Keywords>"#;
    let ir = part_with_history(
        keywords,
        &[
            ("moRefPlane_c", "Front", 2),
            ("moRefPlane_c", "Top", 3),
            ("moRefPlane_c", "Right", 4),
            ("moOriginProfileFeature_c", "Origin", 106),
            ("moRefPlane_c", "Plane1", 30),
            ("moRefAxis_c", "Axis1", 31),
            ("moRefPlane_c", "Plane2", 32),
            ("moRefPlane_c", "Plane3", 33),
            ("moRefPoint_c", "Point1", 34),
            ("moCoordSys_c", "Csys1", 35),
            ("moRefPlane_c", "Plane4", 36),
            ("moRefPlane_c", "Plane5", 37),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let mut part = Part {
        ir,
        native,
        datums: Datums::default(),
        walked: None,
    };
    let plane1 = part.record("Plane1");
    part.store("Plane1", plane_at(5.0));
    part.store(
        "Plane3",
        Plane {
            d1: Length::new(10.0),
            source: Some(plane1),
            ..Plane::default()
        },
    );
    part.store(
        "Plane4",
        Plane {
            constructed: true,
            ..plane_at(5.0)
        },
    );
    part.store("Plane5", plane_at(5.0));
    let axis = part.record("Axis1");
    part.datums.axes.insert(
        axis,
        Axis {
            line: Some((Point3::new(1.0, 2.0, 3.0), Vector3::new(0.0, 3.0, 0.0))),
            planes: None,
        },
    );
    let point = part.record("Point1");
    part.datums.points.insert(point, Point3::new(1.0, 1.0, 1.0));
    let frame = part.record("Csys1");
    part.datums.frames.insert(
        frame,
        (
            Point3::new(4.0, 5.0, 6.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(-1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ),
    );
    part
}

fn input<'a>(timeline: &'a super::super::tree::Timeline, name: &str) -> &'a ConstructionInput {
    let DatumElement::Plane(plane) = element(timeline, name) else {
        panic!("{name} is a plane datum");
    };
    let [input] = plane.inputs.as_slice() else {
        panic!("one input: {:?}", plane.inputs);
    };
    input
}

fn pick(input: &ConstructionInput) -> &Picked {
    let Some(InputReference::Picks(selection)) = &input.reference else {
        panic!("a picked reference");
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("named picks");
    };
    let [pick] = picks.as_slice() else {
        panic!("one pick: {picks:?}");
    };
    pick
}

fn element<'a>(timeline: &'a super::super::tree::Timeline, name: &str) -> &'a DatumElement {
    let FeatureOperation::Datum(datum) = &timeline_feature(timeline, name).definition.operation
    else {
        panic!("{name} is a typed datum");
    };
    &datum.element
}

fn assert_unread(inputs: &[ConstructionInput]) {
    let [input] = inputs else {
        panic!("one input: {inputs:?}");
    };
    assert_eq!(input.role, None, "{input:?}");
    assert!(
        matches!(
            &input.reference,
            Some(InputReference::Picks(Selection {
                at: Anchor::Input,
                picks: Picks::Unread,
                native: None,
            }))
        ),
        "{input:?}"
    );
}

/// Whether a loss of `code` names the feature that is called `name`.
fn names(
    typed: &super::super::typed::Typed<'_>,
    timeline: &super::super::tree::Timeline,
    code: SldprtLossCode,
    name: &str,
) -> bool {
    let feature = super::timeline_feature(timeline, name).id.as_str();
    let mut notes = typed.operations.iter();
    notes.any(|note| note.code == code.kind() && note.entity.as_deref() == Some(feature))
}

#[test]
fn a_decoded_reference_plane_and_axis_are_typed_datums() {
    let part = part();
    let (timeline, entries, typed) = part.typed();
    let mut ir = part.ir.clone();
    let DatumElement::Plane(plane) = element(&timeline, "Plane1") else {
        panic!("a plane datum");
    };
    assert_eq!(
        plane.resolved,
        Some(PlaneValue {
            origin: FinitePoint3::new(Point3::new(0.0, 0.0, 5.0)).unwrap(),
            normal: UnitVector3::normalized(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
            x_axis: UnitVector3::normalized(Vector3::new(1.0, 0.0, 0.0)).unwrap(),
        })
    );
    let DatumElement::Axis(axis) = element(&timeline, "Axis1") else {
        panic!("an axis datum");
    };
    assert_eq!(
        axis.resolved,
        Some(AxisValue {
            origin: FinitePoint3::new(Point3::new(1.0, 2.0, 3.0)).unwrap(),
            direction: UnitVector3::normalized(Vector3::new(0.0, 1.0, 0.0)).unwrap(),
        })
    );
    assert_unread(&plane.inputs);
    assert_unread(&axis.inputs);
    let definition = ir.design.scopes[0].definition.clone();
    let (parameters, _, _) = entries.parameters(
        &definition,
        &super::super::parameters::Readings {
            turns: std::collections::HashSet::new(),
            decoded: super::super::parameters::Decoded::new(
                &part.stated().parameters,
                &[],
                &crate::resolved_features::assembly::ConfigurationMaps::new(),
            ),
            length_unit: Some(cadmpeg_ir::design::units::UnitSymbol::Mm),
            length_places: None,
            bound: typed.bound,
            conic_ratio: std::collections::HashSet::new(),
            measured: typed.measured,
            driven: typed.references,
            manager: std::collections::HashMap::new(),
            confirmed: std::collections::HashSet::new(),
            exact: std::collections::HashMap::new(),
        },
    );
    ir.design.features = timeline.features;
    ir.design.parameters = parameters;
    ir.design.sketches = typed.sketches.records;
    cadmpeg_ir::changes::projection::name_sketch_owners(
        &mut ir.design,
        &cadmpeg_ir::codec_id!("sldprt"),
    );
    ir.design.sketch_entities = typed.sketches.entities;
    ir.design.sketch_constraints = typed.sketches.constraints;
    assert_no_design_findings(&ir);
}

#[test]
fn an_offset_plane_is_offset_from_the_datum_it_names_by_its_distance() {
    let part = part();
    let (timeline, _, _) = part.typed();
    let input = input(&timeline, "Plane3");
    assert_eq!(input.role.as_ref().unwrap().relation, Relation::Offset);
    assert_eq!(
        input.value,
        Some(ScalarDimension::Length(Dimension::Literal(
            Length::new(10.0).unwrap()
        )))
    );
    let plane1 = &timeline_feature(&timeline, "Plane1").id;
    assert_eq!(
        pick(input).target,
        PickTarget::Datum {
            feature: plane1.clone(),
            part: None,
        }
    );
}

#[test]
fn an_offset_plane_has_the_u_axis_of_the_frame_its_object_stores() {
    for (normal, u_axis, expected) in [
        (
            [0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0],
            Vector3::new(0.0, 1.0, 0.0),
        ),
        (
            [0.0, 0.0, -1.0],
            [0.0, 1.0, 0.0],
            Vector3::new(1.0, 0.0, 0.0),
        ),
    ] {
        let mut part = part();
        let plane1 = part.record("Plane1");
        part.store(
            "Plane3",
            Plane {
                d1: Length::new(10.0),
                source: Some(plane1),
                frame: Some(frame([0.0, 0.0, 15.0], normal, u_axis)),
                ..Plane::default()
            },
        );
        let (timeline, _, _) = part.typed();
        let DatumElement::Plane(plane) = element(&timeline, "Plane3") else {
            panic!("a plane datum");
        };
        let value = plane.resolved.as_ref().expect("a resolved plane");
        assert_eq!(value.origin.get(), Point3::new(0.0, 0.0, 15.0));
        assert_eq!(*value.x_axis.as_raw(), expected);
        let nodes = part.stated().nodes;
        let (origin, _, u_axis) =
            node_plane_frames(&nodes)[&timeline_feature(&timeline, "Plane3").id].as_tuple();
        assert_eq!((origin, u_axis), (value.origin.get(), expected));
    }
}

#[test]
fn a_decoded_point_and_coordinate_system_are_typed_datums() {
    let part = part();
    let (timeline, _, _) = part.typed();
    let DatumElement::Points(points) = element(&timeline, "Point1") else {
        panic!("a point datum");
    };
    assert_eq!(
        points
            .iter()
            .map(|point| point.resolved)
            .collect::<Vec<_>>(),
        vec![Some(FinitePoint3::new(Point3::new(1.0, 1.0, 1.0)).unwrap())]
    );
    let DatumElement::Frame(frame) = element(&timeline, "Csys1") else {
        panic!("a frame datum");
    };
    assert_eq!(
        frame.resolved,
        Some(FrameValue {
            origin: FinitePoint3::new(Point3::new(4.0, 5.0, 6.0)).unwrap(),
            x_axis: UnitVector3::normalized(Vector3::new(0.0, 1.0, 0.0)).unwrap(),
            y_axis: UnitVector3::normalized(Vector3::new(-1.0, 0.0, 0.0)).unwrap(),
            z_axis: UnitVector3::normalized(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        })
    );
    assert_unread(&points[0].inputs);
    assert_unread(&frame.inputs);
}

#[test]
fn a_datum_whose_record_is_unread_states_an_unread_input_and_is_named() {
    let part = part();
    let (timeline, _, typed) = part.typed();
    let DatumElement::Plane(plane) = element(&timeline, "Plane2") else {
        panic!("a plane datum");
    };
    assert_unread(&plane.inputs);
    assert_eq!(plane.resolved, None);
    let unresolved = |name| {
        names(
            &typed,
            &timeline,
            SldprtLossCode::DesignDatumUnresolved,
            name,
        )
    };
    assert!(unresolved("Plane2"));
    assert!(!unresolved("Plane1"));
}

#[test]
fn a_plane_whose_frame_readings_disagreed_reports_disagreement() {
    let mut part = part();
    let plane_id = part.record("Plane2");
    part.datums.planes.entry(plane_id).or_default().frame_form =
        crate::resolved_features::datums::PlaneDataForm::Disagreed;
    let (timeline, _, typed) = part.typed();
    let plane = super::timeline_feature(&timeline, "Plane2").id.as_str();
    let mut notes = typed.operations.iter();
    let note = notes.find(|note| {
        note.code == SldprtLossCode::DesignDatumUnresolved.kind()
            && note.entity.as_deref() == Some(plane)
    });
    let message = &note.expect("a loss names the plane").message;
    assert!(message.contains("disagreed"), "{message}");
    assert!(!message.contains("states neither"), "{message}");
}

#[test]
fn an_axis_is_coincident_with_the_two_planes_its_object_names() {
    let mut part = part();
    let axis = part.record("Axis1");
    let named = |part: &mut Part, planes| {
        part.datums.axes.get_mut(&axis).unwrap().planes = Some(planes);
        let (timeline, _, _) = part.typed();
        let DatumElement::Axis(axis) = element(&timeline, "Axis1") else {
            panic!("an axis datum");
        };
        assert!(axis.resolved.is_some());
        (
            timeline_feature(&timeline, "Plane1").id.clone(),
            axis.clone(),
        )
    };
    let (plane1, axis) = named(&mut part, [30, 4]);
    assert!(axis
        .inputs
        .iter()
        .all(
            |input| input.role.as_ref().unwrap().relation == Relation::Coincident
                && input.value.is_none()
        ));
    let right = part.record("Right");
    let right = crate::history::project::neutral_feature_id(&right).unwrap();
    assert_eq!(
        axis.inputs
            .iter()
            .map(|input| pick(input).target.clone())
            .collect::<Vec<_>>(),
        [plane1, right].map(|feature| PickTarget::Datum {
            feature,
            part: None
        })
    );
}

#[test]
fn an_axis_with_a_plane_the_history_does_not_hold_states_an_unread_input() {
    let mut part = part();
    let axis = part.record("Axis1");
    for planes in [[30, 4000], [30, 30]] {
        part.datums.axes.get_mut(&axis).unwrap().planes = Some(planes);
        let (timeline, _, _) = part.typed();
        let DatumElement::Axis(axis) = element(&timeline, "Axis1") else {
            panic!("an axis datum");
        };
        assert_unread(&axis.inputs);
        assert!(axis.resolved.is_some());
    }
}

#[test]
fn a_plane_with_a_constructed_axis_is_typed_and_named() {
    let part = part();
    let (timeline, _, typed) = part.typed();
    assert!(matches!(
        element(&timeline, "Plane4"),
        DatumElement::Plane(_)
    ));
    let code = SldprtLossCode::DesignDatumPlaneAxisConstructed;
    assert!(names(&typed, &timeline, code, "Plane4"));
    assert!(!names(&typed, &timeline, code, "Plane1"));
}

#[test]
fn a_plane_with_an_angular_d1_is_typed_and_named() {
    let part = part();
    let (timeline, _, typed) = part.typed();
    assert!(matches!(
        element(&timeline, "Plane5"),
        DatumElement::Plane(_)
    ));
    let code = SldprtLossCode::DesignDatumPlaneAxisAngled;
    assert!(names(&typed, &timeline, code, "Plane5"));
    assert!(!names(&typed, &timeline, code, "Plane1"));
}

/// The constraints of a plane give its references with their relations. The
/// angle is that of `D1` where the dimension holds it. A reference to a feature
/// that the part does not hold leaves the plane as it was.
#[test]
fn a_plane_that_constraints_place_states_its_references() {
    use crate::carchive::reader::{PlaneRelation, WalkedEntity, WalkedPlane, WalkedPlaneReference};

    let placed = |angle: f64, second: u32| {
        let mut part = part();
        let reference = |relation, source| WalkedPlaneReference {
            relation: Some(relation),
            entity: Some(WalkedEntity::Datum(source)),
            line: None,
        };
        let plane = WalkedPlane {
            name: "Plane5".to_owned(),
            number: None,
            references: vec![
                reference(PlaneRelation::Angle(angle), 30),
                reference(PlaneRelation::Coincident, second),
            ],
        };
        let mut exact = ExactProfiles::default();
        walk_of(&mut exact, &part.native.feature_input_lanes[0].id).plane_references = vec![plane];
        part.walked = Some(exact);
        let (timeline, _, _) = part.typed();
        let DatumElement::Plane(plane) = element(&timeline, "Plane5") else {
            panic!("a plane")
        };
        plane.inputs.clone()
    };
    let relation =
        |input: &ConstructionInput| input.role.as_ref().map(|role| role.relation.clone());
    let inputs = placed(30.0_f64.to_radians(), 31);
    let [angle, axis] = &inputs[..] else {
        panic!("two references")
    };
    assert_eq!(relation(angle), Some(Relation::Angle));
    assert!(matches!(
        angle.value,
        Some(ScalarDimension::Angle(Dimension::Parameter(_)))
    ));
    assert!(matches!(pick(angle).target, PickTarget::Datum { .. }));
    assert_eq!(relation(axis), Some(Relation::Coincident));
    let other = placed(0.2, 31);
    assert!(matches!(
        other[0].value,
        Some(ScalarDimension::Angle(Dimension::Literal(_)))
    ));
    assert_unread(&placed(0.2, 999));
}

/// The reference of a point places it at the center of an edge, or at a distance
/// along a curve. The distance is that of `D1` where the dimension holds it. A
/// reference to a feature that the part does not hold leaves the point as it was.
#[test]
fn a_point_states_the_reference_that_places_it() {
    use crate::carchive::reader::{PointPlace, WalkedEntity, WalkedPoint};

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Extrusion Name="Boss" Type="BossExtrude" id="7"/><Feature Name="Axis1" Type="RefAxis" id="31"/><Feature Name="Point1" Type="RefPoint" id="34"><Dimension Name="D1">10mm</Dimension></Feature></Keywords>"#,
        &[
            ("moExtrusion_c", "Boss", 7),
            ("moRefAxis_c", "Axis1", 31),
            ("moRefPoint_c", "Point1", 34),
        ],
    );
    let axis = || WalkedEntity::Datum(31);
    let edge = || {
        let side = |local: u32| vec![74, 7, 9, 0, local];
        WalkedEntity::Edge(vec![side(1), side(2)])
    };
    let placed = |place, entity| {
        let native = crate::test_support::native::sldprt_native(&ir);
        let lane = &native.feature_input_lanes[0];
        let name = lane.names.iter().find(|name| name.value == "Point1");
        let point = WalkedPoint {
            end: usize::try_from(name.unwrap().offset).unwrap(),
            place,
            entity: Some(entity),
        };
        let mut exact = ExactProfiles::default();
        walk_of(&mut exact, &lane.id).point_references = vec![point];
        let part = Part {
            ir: ir.clone(),
            native,
            datums: Datums::default(),
            walked: Some(exact),
        };
        let (timeline, _, _) = part.typed();
        let DatumElement::Points(points) = element(&timeline, "Point1") else {
            panic!("a point")
        };
        points[0].inputs.clone()
    };
    for (place, entity, relation, held) in [
        (PointPlace::EdgeCenter, edge(), Relation::Center, None),
        (
            PointPlace::AlongCurve(0.01),
            edge(),
            Relation::AtParameter,
            Some(true),
        ),
        (
            PointPlace::AlongCurve(0.02),
            axis(),
            Relation::AtParameter,
            Some(false),
        ),
    ] {
        let datum = entity == axis();
        let inputs = placed(place, entity);
        let [input] = &inputs[..] else {
            panic!("one reference")
        };
        assert_eq!(
            input.role.as_ref().map(|role| &role.relation),
            Some(&relation)
        );
        let target = &pick(input).target;
        assert_eq!(matches!(target, PickTarget::Datum { .. }), datum);
        assert_eq!(matches!(target, PickTarget::Entity(_)), !datum);
        let by_dimension = input
            .value
            .as_ref()
            .map(|value| matches!(value, ScalarDimension::Length(Dimension::Parameter(_))));
        assert_eq!(by_dimension, held);
    }
    let missing = WalkedEntity::Datum(999);
    assert_unread(&placed(PointPlace::AlongCurve(0.01), missing));
    // An axis has no center.
    assert_unread(&placed(PointPlace::EdgeCenter, axis()));
}

/// A plane through the origin of the part, and through a point of a sketch.
#[test]
fn a_plane_through_a_sketch_point_names_the_point() {
    use crate::carchive::reader::{PlaneRelation, WalkedEntity, WalkedPlane, WalkedPlaneReference};
    use crate::design_read::nodes::Role;
    use crate::design_read::sketches::{
        Sketch, SketchEntity, SketchGeometry, SketchGeometryDefinition, SketchPlacement,
        SketchProfiles,
    };
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::math::Point2;

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Sketch Name="Origin" Type="OriginProfileFeature" id="1"/><Sketch Name="Sketch1" id="8"/><Feature Name="Plane1" Type="RefPlane" id="30"/></Keywords>"#,
        &[
            ("moOriginProfileFeature_c", "Origin", 1),
            ("moProfileFeature_c", "Sketch1", 8),
            ("moRefPlane_c", "Plane1", 30),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let histories = &native.feature_histories;
    let lanes = &native.feature_input_lanes;
    let mut nodes = crate::node_read::read(
        histories,
        &Datums::default(),
        lanes,
        &crate::resolved_features::stream_votes::StreamVotes::default(),
    )
    .unwrap();
    let sketch = SketchId::mint("synthetic:test:sketch#one").unwrap();
    let mut records = histories[0].features.iter();
    let record = records.find(|record| record.name == "Sketch1").unwrap();
    let node = nodes.iter_mut().find(|node| node.native_ref == record.id);
    node.unwrap().role = Role::Sketch(Some(sketch.clone()));
    let point = SketchEntityId::mint("synthetic:test:entity#point").unwrap();
    let position = SketchGeometryDefinition::Point {
        position: Point2::new(5.0, 7.0),
    };
    let entity = SketchEntity::new(
        point.clone(),
        sketch.clone(),
        SketchGeometry::try_from(position).unwrap(),
    );
    let read = crate::design_read::DesignRead {
        nodes,
        sketches: vec![Sketch {
            id: sketch,
            name: None,
            configuration: None,
            placement: SketchPlacement::try_resolved(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
            profiles: SketchProfiles::default(),
            native_ref: None,
        }],
        sketch_entities: vec![entity.with_read_construction(false)],
        ..Default::default()
    };
    let placed = |sketch, held| {
        let plane = WalkedPlane {
            name: "Plane1".to_owned(),
            number: None,
            references: vec![WalkedPlaneReference {
                relation: Some(PlaneRelation::Coincident),
                entity: Some(WalkedEntity::SketchPoint {
                    sketch,
                    slot: None,
                    held,
                }),
                line: None,
            }],
        };
        let mut exact = ExactProfiles::default();
        walk_of(&mut exact, &lanes[0].id).plane_references = vec![plane];
        let mut objects = super::objects(histories, lanes);
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, _) = super::typed_timeline_with_read(&ir, &native, None, objects, &read);
        let DatumElement::Plane(plane) = element(&timeline, "Plane1") else {
            panic!("a plane")
        };
        plane.inputs.clone()
    };
    let origin = placed(1, None);
    assert!(matches!(
        pick(&origin[0]).target,
        PickTarget::Datum { .. } | PickTarget::Principal { .. }
    ));
    let at = placed(8, Some([0.005, 0.007, 0.0]));
    assert_eq!(pick(&at[0]).target, PickTarget::SketchEntity(point));
    assert_unread(&placed(8, Some([0.005, 0.009, 0.0])));
}

/// An older plane at an angle stores the angle only in its dimension.
#[test]
fn a_plane_at_an_angle_takes_the_angle_of_its_dimension() {
    use crate::carchive::reader::{PlaneRelation, WalkedEntity, WalkedPlane, WalkedPlaneReference};

    let mut part = part();
    let reference = |relation, source| WalkedPlaneReference {
        relation: Some(relation),
        entity: Some(WalkedEntity::Datum(source)),
        line: None,
    };
    let plane = WalkedPlane {
        name: "Plane5".to_owned(),
        number: None,
        references: vec![
            reference(PlaneRelation::DimensionAngle, 30),
            reference(PlaneRelation::Coincident, 31),
        ],
    };
    let mut exact = ExactProfiles::default();
    walk_of(&mut exact, &part.native.feature_input_lanes[0].id).plane_references = vec![plane];
    part.walked = Some(exact);
    let (timeline, _, _) = part.typed();
    let DatumElement::Plane(plane) = element(&timeline, "Plane5") else {
        panic!("a plane")
    };
    let [angle, _] = &plane.inputs[..] else {
        panic!("two references")
    };
    assert!(matches!(
        angle.value,
        Some(ScalarDimension::Angle(Dimension::Parameter(_)))
    ));
}

#[test]
fn a_datum_states_its_geometry_in_a_configuration() {
    let part = part();
    let moved = configuration("Plane1", plane_at(10.0));
    let (features, note) = stated_otherwise(&part, &moved);
    assert!(note.is_none(), "{note:#?}");
    let resolved = |name: &str| {
        let feature = features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap();
        let FeatureOperation::Datum(datum) = &feature.definition.operation else {
            panic!("{name} is a datum");
        };
        let DatumElement::Plane(plane) = &datum.element else {
            panic!("{name} is a plane");
        };
        let origin = |plane: &PlaneValue| Point3::from(plane.origin).z;
        (
            plane.resolved.as_ref().map(origin),
            plane
                .resolved_in
                .get(&configuration_id("Other"))
                .map(origin),
        )
    };
    assert_eq!(resolved("Plane1"), (Some(5.0), Some(10.0)));
    assert_eq!(resolved("Plane5"), (Some(5.0), Some(5.0)));
}

/// The value of a plane with no reference is its definition (§5.9): no
/// configuration has a value of its own, and one that differs is named.
#[test]
fn a_fixed_plane_has_one_value_in_every_configuration() {
    let fixed = |z| Plane {
        fixed: true,
        ..plane_at(z)
    };
    let mut part = part();
    part.store("Plane1", fixed(5.0));
    for (z, differs) in [(5.0, false), (10.0, true)] {
        let (features, note) = stated_otherwise(&part, &configuration("Plane1", fixed(z)));
        let feature = features
            .iter()
            .find(|feature| feature.name.as_deref() == Some("Plane1"))
            .unwrap();
        let FeatureOperation::Datum(datum) = &feature.definition.operation else {
            panic!("Plane1 is a datum");
        };
        let DatumElement::Plane(plane) = &datum.element else {
            panic!("Plane1 is a plane");
        };
        assert!(plane.inputs.is_empty() && plane.resolved_in.is_empty());
        let named = note.is_some_and(|note| note.message.contains(feature.id.as_str()));
        assert_eq!(named, differs);
    }
}

#[test]
fn a_datum_with_no_geometry_in_a_configuration_is_named() {
    let part = part();
    let unread = configuration("Plane1", Plane::default());
    let (features, note) = stated_otherwise(&part, &unread);
    let note = note.unwrap();
    assert_eq!(
        note.code,
        SldprtLossCode::DesignConfigurationDefinitionUnstated.kind()
    );
    let id = |name: &str| {
        let mut found = features
            .iter()
            .filter(|feature| feature.name.as_deref() == Some(name));
        found.next().unwrap().id.to_string()
    };
    assert!(note.message.contains(&id("Plane1")), "{note:#?}");
    assert!(!note.message.contains(&id("Plane5")), "{note:#?}");
}

#[test]
fn a_datum_that_the_active_lane_states_otherwise_is_named() {
    let part = part();
    let moved = configuration("Plane1", plane_at(10.0));
    let (features, note) = stated_in(&part, &moved, &part.datums);
    let mut features = features.iter();
    let plane = features.find(|feature| feature.name.as_deref() == Some("Plane1"));
    let named = format!(
        "{} in {}",
        plane.unwrap().id.as_str(),
        configuration_id("Active").as_str()
    );
    let note = note.unwrap();
    assert!(note.message.contains(&named), "{note:#?}");
}

#[test]
fn an_offset_plane_with_the_frame_of_its_reference_in_a_configuration_is_the_same() {
    let part = part();
    let offset = |support| Plane {
        d1: Length::new(10.0),
        support,
        ..Plane::default()
    };
    let unstated = configuration("Plane3", offset(None));
    let support = frame([7.0, 0.0, 5.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
    let same = configuration("Plane3", offset(Some(support)));
    for datums in [&unstated, &same] {
        let (_, note) = stated_otherwise(&part, datums);
        assert!(note.is_none(), "{note:#?}");
    }

    let support = frame([0.0, 0.0, 8.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let datums = configuration("Plane3", offset(Some(support)));
    let (features, note) = stated_otherwise(&part, &datums);
    let mut features = features.iter();
    let plane = features.find(|feature| feature.name.as_deref() == Some("Plane3"));
    let note = note.unwrap();
    assert!(
        note.message.contains(plane.unwrap().id.as_str()),
        "{note:#?}"
    );
}

#[test]
fn a_plane_or_frame_off_square_beyond_the_angular_tolerance_states_no_value() {
    let mut part = part();
    let skew = 5e-10;
    assert!(part.ir.tolerances.angular.get() < skew);
    part.store(
        "Plane1",
        Plane {
            fixed: true,
            frame: Some(frame([0.0, 0.0, 5.0], [0.0, 0.0, 1.0], [1.0, 0.0, skew])),
            ..Plane::default()
        },
    );
    let csys = part.record("Csys1");
    part.datums.frames.insert(
        csys,
        (
            Point3::new(4.0, 5.0, 6.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(skew, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ),
    );
    let (timeline, _, typed) = part.typed();
    let DatumElement::Plane(plane) = element(&timeline, "Plane1") else {
        panic!("a plane datum");
    };
    assert_unread(&plane.inputs);
    assert_eq!(plane.resolved, None);
    let DatumElement::Frame(frame) = element(&timeline, "Csys1") else {
        panic!("a frame datum");
    };
    assert_unread(&frame.inputs);
    assert_eq!(frame.resolved, None);
    for name in ["Plane1", "Csys1"] {
        let code = SldprtLossCode::DesignDatumUnresolved;
        assert!(names(&typed, &timeline, code, name), "{name}");
    }
}

fn face_offset(face: PlaneFace) -> Plane {
    Plane {
        d1: Length::new(7.0),
        face: Some(face),
        ..plane_at(5.0)
    }
}

const ALIAS: PlaneFace = PlaneFace::Alias {
    identity: 0x4c41_ac95,
    owner: 31,
};

fn assert_picks_the_alias(input: &ConstructionInput) {
    assert_eq!(input.role.as_ref().unwrap().relation, Relation::Offset);
    assert_eq!(
        input.value,
        Some(ScalarDimension::Length(Dimension::Literal(
            Length::new(7.0).unwrap()
        )))
    );
    let pick = pick(input);
    assert_eq!(pick.target, PickTarget::Native { within: None });
    let native_name = pick.native.as_ref().unwrap();
    assert_eq!(native_name.codec, cadmpeg_ir::codec_id!("sldprt"));
    assert_eq!(
        native_name.value,
        cadmpeg_ir::design::names::NativeNameValue::Integers(vec![0x4c41_ac95, 31])
    );
}

#[test]
fn an_offset_plane_from_a_legacy_face_alias_picks_the_alias_by_its_stored_identifiers() {
    let mut part = part();
    part.store("Plane2", face_offset(ALIAS));
    let (timeline, _, typed) = part.typed();
    assert_picks_the_alias(input(&timeline, "Plane2"));
    assert!(
        typed
            .operations
            .iter()
            .all(|note| note.code != SldprtLossCode::DesignDatumUnresolved.kind()),
        "{:?}",
        typed.operations
    );
    let feature = timeline_feature(&timeline, "Plane2");
    assert_eq!(super::dressup::named_natively(feature, &typed), 1);
}

#[test]
fn an_offset_plane_names_the_owner_of_its_legacy_face_alias() {
    let mut part = part();
    let owner = part.record("Plane1");
    part.store(
        "Plane2",
        Plane {
            face_owner: Some(owner),
            ..face_offset(ALIAS)
        },
    );
    let (timeline, _, typed) = part.typed();
    let owner = &timeline_feature(&timeline, "Plane1").id;
    let plane = timeline_feature(&timeline, "Plane2");
    let selected = pick(input(&timeline, "Plane2"));
    assert_eq!(
        selected.target,
        PickTarget::Native {
            within: Some(NativeOwner::Feature(owner.clone()))
        }
    );
    assert_eq!(
        selected.native.as_ref().unwrap().value,
        cadmpeg_ir::design::names::NativeNameValue::Integers(vec![0x4c41_ac95, 31])
    );
    assert!(typed.named.contains(&(owner.clone(), plane.id.clone())));
}

#[test]
fn an_offset_plane_picks_the_alias_its_record_stores_whatever_frame_lies_beside_it() {
    let mut part = part();
    part.store(
        "Plane2",
        Plane {
            support: Some(frame([0.0, 0.0, -2.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])),
            ..face_offset(ALIAS)
        },
    );
    let (timeline, _, _) = part.typed();
    assert_picks_the_alias(input(&timeline, "Plane2"));
}

#[test]
fn an_offset_plane_from_a_surface_component_face_is_offset_from_an_unread_pick() {
    let mut part = part();
    part.store("Plane2", face_offset(PlaneFace::Components(vec![5])));
    let (timeline, _, typed) = part.typed();
    let input = input(&timeline, "Plane2");
    assert_eq!(input.role.as_ref().unwrap().relation, Relation::Offset);
    assert!(matches!(
        &input.reference,
        Some(InputReference::Picks(Selection {
            picks: Picks::Unread,
            ..
        }))
    ));
    let DatumElement::Plane(plane) = element(&timeline, "Plane2") else {
        panic!("a plane datum");
    };
    assert!(plane.resolved.is_some());
    assert!(
        typed
            .operations
            .iter()
            .all(|note| note.code != SldprtLossCode::DesignDatumUnresolved.kind()),
        "{:?}",
        typed.operations
    );
    let feature = timeline_feature(&timeline, "Plane2");
    let operand = super::dressup::unread(feature, &typed);
    assert!(operand.contains("the reference of an offset plane"));
}

#[test]
fn an_offset_plane_from_a_face_of_another_document_picks_it_in_context() {
    use crate::carchive::reader::{
        ComponentPath, WalkedContext, WalkedFaceHop, WalkedFaceReference,
    };

    let mut part = part();
    part.store("Plane2", face_offset(PlaneFace::Components(vec![5])));
    let lane = &part.native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Plane2");
    let start = usize::try_from(name.unwrap().offset).unwrap() + 1;
    let context = |at, own, instance: &str| WalkedContext {
        at,
        own,
        path: std::sync::Arc::new(ComponentPath {
            assembly: "C:\\work\\Rig.SLDASM".to_owned(),
            instances: vec![instance.to_owned()],
            configuration: None,
        }),
    };
    let face = WalkedFaceReference {
        start,
        end: start + 1,
        marker: start,
        hops: vec![WalkedFaceHop {
            class: "moEndFaceSurfIdRep_c".to_owned(),
            fid: 9,
            ts: 3,
            own: vec![0; 8],
            wraps: None,
        }],
    };
    let mut walked = ExactProfiles::default();
    walk_of(&mut walked, &lane.id).face_refs = vec![face];
    let places = vec![
        context(start, false, "Frame-1"),
        context(start, true, "Plate-1"),
    ];
    walk_of(&mut walked, &lane.id).contexts = places;
    part.walked = Some(walked);
    let (timeline, _, typed) = part.typed();
    let Some(InputReference::Picks(reference)) = &input(&timeline, "Plane2").reference else {
        panic!("a picked reference")
    };
    let Picks::Named(picks) = &reference.picks else {
        panic!("a named face")
    };
    assert!(matches!(
        picks.as_slice(),
        [Picked {
            target: PickTarget::Native { within: None },
            context: Some(PickContext::InContext {
                own: Some(_),
                target: Some(_),
                ..
            }),
            ..
        }]
    ));
    let noted = |code: SldprtLossCode| typed.operations.iter().any(|note| note.code == code.kind());
    assert!(noted(SldprtLossCode::DesignInContextCopyUnread));
    assert!(!noted(SldprtLossCode::DesignOperandNative));
    assert!(typed
        .operations
        .iter()
        .all(|note| !note.message.contains("the reference of an offset plane")));
}

#[test]
fn an_offset_plane_from_a_frame_of_no_datum_is_offset_from_that_plane() {
    let mut part = part();
    let support = frame([0.0, 0.0, 9.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    part.store(
        "Plane2",
        Plane {
            d1: Length::new(7.0),
            support: Some(support),
            ..Plane::default()
        },
    );
    let (timeline, _, _) = part.typed();
    let Some(InputReference::Built(plane)) = &input(&timeline, "Plane2").reference else {
        panic!("a built reference");
    };
    let AnyConstruction::Plane(plane) = plane.as_ref() else {
        panic!("a built plane");
    };
    assert!(plane.inputs.is_empty());
    assert_eq!(
        plane.resolved.as_ref().map(|value| value.origin.get()),
        Some(Point3::new(0.0, 0.0, 9.0))
    );
}

#[test]
fn offset_planes_keep_resolved_frames_and_live_inputs() {
    for flipped in [false, true] {
        let mut part = part();
        let front = part.record("Front");
        part.store(
            "Plane1",
            Plane {
                d1: Length::new(5.0),
                source: Some(front),
                head: Some((
                    Point3::new(0.0, 0.0, if flipped { -5.0 } else { 5.0 }),
                    Vector3::new(0.0, 0.0, 1.0),
                )),
                ..Plane::default()
            },
        );
        let (timeline, _, _) = part.typed();
        for (name, z) in [
            ("Plane1", if flipped { -5.0 } else { 5.0 }),
            ("Plane3", if flipped { 5.0 } else { 15.0 }),
        ] {
            let DatumElement::Plane(plane) = element(&timeline, name) else {
                panic!("a plane datum");
            };
            assert_eq!(
                plane.resolved.as_ref().map(|value| value.origin.get()),
                Some(Point3::new(0.0, 0.0, z))
            );
            assert_eq!(plane.inputs.len(), 1);
            assert_eq!(
                plane.inputs[0].role.as_ref().unwrap().relation,
                Relation::Offset
            );
            assert!(matches!(
                plane.inputs[0].reference,
                Some(InputReference::Picks(Selection {
                    picks: Picks::Named(_),
                    ..
                }))
            ));
        }
    }
}

#[test]
fn an_offset_frame_uses_distance_independent_of_normal_length() {
    let part = part();
    let (timeline, _, _) = part.typed();
    let DatumElement::Plane(plane) = element(&timeline, "Plane3") else {
        panic!("a plane datum");
    };
    assert_eq!(
        plane.resolved.as_ref().map(|value| value.origin.get()),
        Some(Point3::new(0.0, 0.0, 15.0))
    );
}
