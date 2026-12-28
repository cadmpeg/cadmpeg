// SPDX-License-Identifier: Apache-2.0

use crate::test_support::decode_valid;
use std::collections::BTreeSet;
use std::f64::consts::FRAC_PI_2;
use std::fmt::Write as _;
use std::io::Cursor;

use crate::test_support::test_archive::archive;
use crate::FcstdCodec;
use cadmpeg_ir::design::construction::{
    kinds, Construction, FrameAxis, PostStep, Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, AngleSector, Contact, DefiningRole, DistanceAxis, EntityDefinition, EntityForm,
    Operand, Planar, PlanarCurve, RadialMeasure, SketchConstraint, SketchEntity, SketchPlane,
    SketchRelation, SolveState,
};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::selection::{
    Anchor, NativeOwner, Ordered, PickTarget, Picks, PrincipalEntity, Selection,
};
use cadmpeg_ir::{CadIr, Codec, DecodeOptions};

mod external_geometry;
mod operand_shapes;

const BODY_SKETCH: &str = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="PartDesign::Body" name="Body" id="1"/>
 <Object type="App::Origin" name="Origin" id="2"/>
 <Object type="App::Plane" name="XY_Plane" id="3"/>
 <Object type="Sketcher::SketchObject" name="Sketch" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Body"><Properties Count="3">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="Sketch"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="Sketch"/></Property>
  <Property name="Origin" type="App::PropertyLink"><Link value="Origin"/></Property>
 </Properties></Object>
 <Object name="Origin"><Properties Count="1">
  <Property name="OriginFeatures" type="App::PropertyLinkList"><LinkList count="1"><Link value="XY_Plane"/></LinkList></Property>
 </Properties></Object>
 <Object name="XY_Plane"><Properties Count="1">
  <Property name="Role" type="App::PropertyString"><String value="XY_Plane"/></Property>
 </Properties></Object>
 <Object name="Sketch"><Properties Count="7">
  <Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="XY_Plane" sub=""/></LinkSubList></Property>
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="5"/></Property>
  <Property name="MapReversed" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="AttachmentOffset" type="App::PropertyPlacement"><PropertyPlacement Px="1" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="FullyConstrained" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="3">
   <Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="10" EndY="0"/><Construction value="0"/></Geometry>
   <Geometry type="Part::GeomLineSegment"><LineSegment StartX="10" StartY="0" EndX="10" EndY="5"/><Construction value="1"/></Geometry>
   <Geometry type="Part::GeomCircle"><Circle CenterX="5" CenterY="5" CenterZ="0" NormalX="0" NormalY="0" NormalZ="1" Radius="2"/><Construction value="0"/></Geometry>
  </GeometryList></Property>
  <Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="7">
   <Constrain Name="width" Type="6" First="0" FirstPos="0" Value="10"/>
   <Constrain Name="" Type="7" First="0" FirstPos="2" Value="10"/>
   <Constrain Name="width" Type="11" First="2" FirstPos="0" Value="2"/>
   <Constrain Name="" Type="9" First="0" FirstPos="1" Second="1" SecondPos="2" Value="1.5707963267948966"/>
   <Constrain Name="" Type="1" First="0" FirstPos="2" Second="1" SecondPos="1"/>
   <Constrain Name="" Type="2" First="0" FirstPos="0"/>
   <Constrain Name="" Type="5" First="0" FirstPos="2" Second="1" SecondPos="1" Value="0"/>
  </ConstraintList></Property>
 </Properties></Object>
</ObjectData></Document>"#;

fn decode(document: &str) -> CadIr {
    decode_valid(&archive(document))
}

fn entity_id(suffix: &str) -> SketchEntityId {
    SketchEntityId::mint(format!("fcstd:design:sketch-entity#Sketch:{suffix}")).unwrap()
}

fn entity<'a>(ir: &'a CadIr, suffix: &str) -> &'a SketchEntity<Planar> {
    let id = entity_id(suffix);
    ir.design
        .sketch_entities
        .iter()
        .find(|entity| entity.id == id)
        .unwrap_or_else(|| panic!("{suffix}: {:?}", ir.design.sketch_entities))
}

fn parameter(ir: &CadIr, index: usize) -> &DesignParameter {
    let id = format!("fcstd:design:parameter#Sketch:constraint:{index}");
    ir.design
        .parameters
        .iter()
        .find(|parameter| parameter.id.as_str() == id)
        .unwrap_or_else(|| panic!("{id}"))
}

fn bound(ir: &CadIr, index: usize) -> Dimension<cadmpeg_ir::scalar::Length> {
    Dimension::Parameter(parameter(ir, index).id.clone())
}

fn point(suffix: &str) -> Operand<Planar> {
    Operand::Entity(entity_id(suffix))
}

fn relations(ir: &CadIr) -> Vec<&SketchRelation<Planar>> {
    ir.design
        .sketch_constraints
        .iter()
        .map(|constraint| &constraint.relation)
        .collect()
}

#[test]
fn a_body_sketch_on_the_origin_plane_picks_the_body_principal_plane() {
    let ir = decode(BODY_SKETCH);
    let [sketch] = ir.design.sketches.as_slice() else {
        panic!("{:?}", ir.design.sketches);
    };
    let owner = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id == sketch.owner)
        .unwrap();
    assert_eq!(
        owner.definition.operation,
        FeatureOperation::Sketch(sketch.id.clone())
    );
    assert_eq!(sketch.solve.state, Some(SolveState::NotFull));
    assert_eq!(sketch.solve.status, EvaluationStatus::Current);
    let SketchPlane::Placed(plane) = &sketch.plane else {
        panic!("{:?}", sketch.plane);
    };
    let [input] = plane.inputs.as_slice() else {
        panic!("{:?}", plane.inputs);
    };
    let Some(cadmpeg_ir::design::construction::InputReference::Picks(selection)) = &input.reference
    else {
        panic!("{input:?}");
    };
    let Picks::Named(members) = &selection.picks else {
        panic!("{selection:?}");
    };
    let [picked] = members.as_slice() else {
        panic!("{members:?}");
    };
    let PickTarget::Principal { entity, container } = &picked.target else {
        panic!("{picked:?}");
    };
    assert_eq!(*entity, PrincipalEntity::XyPlane);
    assert_eq!(
        container
            .as_ref()
            .map(cadmpeg_ir::design::ids::ContainerId::as_str),
        Some("fcstd:design:container#Body")
    );
    assert_eq!(
        plane.after,
        [
            PostStep::Flip(Dimension::Literal(true)),
            PostStep::Translate {
                axis: FrameAxis::X,
                distance: Dimension::Literal(cadmpeg_ir::scalar::Length::new(1.0).unwrap()),
            },
        ]
    );
    let mode = plane.mode.as_ref().unwrap();
    assert_eq!(
        mode.method,
        NativeNameValue::Text(cadmpeg_core::nonblank_literal!("FlatFace"))
    );
}

#[test]
fn sketch_entities_keep_construction_and_the_points_constraints_name() {
    let ir = decode(BODY_SKETCH);
    assert_eq!(entity(&ir, "1").construction, Some(false));
    assert_eq!(entity(&ir, "2").construction, Some(true));
    for (suffix, role) in [
        ("1:start", DefiningRole::Start),
        ("1:end", DefiningRole::End),
        ("2:start", DefiningRole::Start),
    ] {
        let point = entity(&ir, suffix);
        assert!(
            point
                .roles
                .iter()
                .any(|entity_role| entity_role.role == role),
            "{suffix}: {point:?}"
        );
    }
    assert!(ir
        .design
        .sketch_entities
        .iter()
        .all(|entity| !entity.id.as_str().contains(":reference-")));
}

#[test]
fn constraints_state_the_stored_form_of_each_freecad_relation() {
    let ir = decode(BODY_SKETCH);
    let line = entity_id("1");
    let [length, coordinate, radius, angle, coincident, horizontal, tangent] = relations(&ir)[..]
    else {
        panic!("{:?}", ir.design.sketch_constraints);
    };
    assert_eq!(
        *length,
        SketchRelation::Distance {
            a: point("1:start"),
            b: point("1:end"),
            along: Some(DistanceAxis::Aligned),
            doubled: None,
            value: bound(&ir, 1),
        }
    );
    assert_eq!(
        *coordinate,
        SketchRelation::Distance {
            a: Operand::Frame(PrincipalEntity::Origin),
            b: point("1:end"),
            along: Some(DistanceAxis::Horizontal),
            doubled: None,
            value: bound(&ir, 2),
        }
    );
    assert_eq!(
        *radius,
        SketchRelation::Radial {
            of: entity_id("3"),
            measure: RadialMeasure::Radius,
            value: bound(&ir, 3),
        }
    );
    let SketchRelation::Angle {
        between: AngleOperands::Between([first, second]),
        sector,
        ..
    } = angle
    else {
        panic!("{angle:?}");
    };
    assert_eq!(*first, Operand::Entity(line.clone()));
    assert_eq!(*second, Operand::Entity(entity_id("2")));
    assert_eq!(
        *sector,
        Some(AngleSector::Directed {
            second_reversed: true,
            clockwise: false,
        })
    );
    assert_eq!(
        *coincident,
        SketchRelation::Coincident {
            a: point("1:end"),
            b: point("2:start"),
        }
    );
    assert_eq!(
        *horizontal,
        SketchRelation::Horizontal {
            a: Operand::Entity(line),
            b: None,
        }
    );
    assert_eq!(
        *tangent,
        SketchRelation::Tangent {
            a: Operand::Entity(entity_id("1")),
            b: Operand::Entity(entity_id("2")),
            contact: Some(Contact::Ends([entity_id("1:end"), entity_id("2:start")])),
        }
    );
}

#[test]
fn a_repeated_constraint_name_names_the_first_constraint_only() {
    let ir = decode(BODY_SKETCH);
    let name = |index| {
        parameter(&ir, index)
            .name
            .as_ref()
            .map(|name| name.as_str().to_owned())
    };
    assert_eq!(name(1).as_deref(), Some("width"));
    assert_eq!(name(2), None);
    assert_eq!(name(3), None);
    let shadowed = &parameter(&ir, 3).native_options;
    assert_eq!(
        shadowed.get(&cadmpeg_ir::codec_name!("fcstd:constraint_name")),
        Some(&NativeOption::Text(Dimension::Literal(
            cadmpeg_core::nonblank_literal!("width")
        )))
    );
    assert!(parameter(&ir, 1).native_options.is_empty());
    assert!(ir
        .design
        .sketch_constraints
        .iter()
        .all(|constraint: &SketchConstraint<Planar>| constraint.name.is_none()));
}

#[test]
fn a_cadir_write_carries_every_sketch_record() {
    let ir = decode(BODY_SKETCH);
    let (written, omitted) = super::super::tests::cadir_round_trip(&ir);
    let carried = ir
        .design
        .sketches
        .iter()
        .map(|sketch| sketch.id.as_str().to_owned())
        .chain(
            ir.design
                .sketch_entities
                .iter()
                .map(|entity| entity.id.as_str().to_owned()),
        )
        .chain(
            ir.design
                .sketch_constraints
                .iter()
                .map(|constraint| constraint.id.as_str().to_owned()),
        )
        .chain(
            ir.design
                .parameters
                .iter()
                .map(|parameter| parameter.id.as_str().to_owned()),
        )
        .collect::<BTreeSet<_>>();
    assert_eq!(carried.intersection(&omitted).count(), 0, "{omitted:?}");
    assert_eq!(written.design.sketches, ir.design.sketches);
    assert_eq!(written.design.sketch_entities, ir.design.sketch_entities);
    assert_eq!(
        written.design.sketch_constraints,
        ir.design.sketch_constraints
    );
}

fn placement<'a>(ir: &'a CadIr, object: &str) -> &'a Construction<kinds::Frame> {
    let id = format!("fcstd:design:sketch#{object}");
    let sketch = ir
        .design
        .sketches
        .iter()
        .find(|sketch| sketch.id.as_str() == id)
        .unwrap_or_else(|| panic!("{id}: {:?}", ir.design.sketches));
    let SketchPlane::Placed(plane) = &sketch.plane else {
        panic!("{:?}", sketch.plane);
    };
    plane
}

fn input_picks(ir: &CadIr, object: &str) -> Vec<Vec<PickTarget>> {
    placement(ir, object)
        .inputs
        .iter()
        .map(|input| {
            let Some(cadmpeg_ir::design::construction::InputReference::Picks(selection)) =
                &input.reference
            else {
                panic!("{input:?}");
            };
            let Picks::Named(members) = &selection.picks else {
                panic!("{selection:?}");
            };
            members
                .as_slice()
                .iter()
                .map(|picked| picked.target.clone())
                .collect()
        })
        .collect()
}

fn support(ir: &CadIr, object: &str) -> PickTarget {
    let [input] = input_picks(ir, object)
        .try_into()
        .unwrap_or_else(|inputs| panic!("{inputs:?}"));
    let [picked] = input.try_into().unwrap_or_else(|picks| panic!("{picks:?}"));
    picked
}

fn roles(ir: &CadIr, object: &str) -> Vec<Option<(Subject, Relation)>> {
    placement(ir, object)
        .inputs
        .iter()
        .map(|input| {
            input
                .role
                .as_ref()
                .map(|role| (role.subject, role.relation.clone()))
        })
        .collect()
}

fn attached_sketches(attached: &[(&str, &str, u32)]) -> String {
    let objects = attached
        .iter()
        .enumerate()
        .map(|(index, (name, _, _))| {
            format!(
                "\n <Object type=\"Sketcher::SketchObject\" name=\"{name}\" id=\"{}\"/>",
                index + 5
            )
        })
        .collect::<Vec<_>>()
        .concat();
    let data = attached
        .iter()
        .map(|(name, links, mode)| {
            format!(
                r#"<Object name="{name}"><Properties Count="3">
  <Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="{}">{links}</LinkSubList></Property>
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="{mode}"/></Property>
  <Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
 </Properties></Object>
"#,
                links.matches("<Link ").count()
            )
        })
        .collect::<Vec<_>>()
        .concat();
    let group = attached
        .iter()
        .map(|(name, _, _)| format!(r#"<Link value="{name}"/>"#))
        .collect::<Vec<_>>()
        .concat();
    let count = 4 + attached.len();
    BODY_SKETCH
        .replace(
            r#"<Objects Count="4">"#,
            &format!(r#"<Objects Count="{count}">"#),
        )
        .replace(
            r#" <Object type="Sketcher::SketchObject" name="Sketch" id="4"/>"#,
            &format!(r#" <Object type="Sketcher::SketchObject" name="Sketch" id="4"/>{objects}"#),
        )
        .replace(
            r#"<ObjectData Count="4">"#,
            &format!(r#"<ObjectData Count="{count}">"#),
        )
        .replace(
            r#"<LinkList count="1"><Link value="Sketch"/></LinkList>"#,
            &format!(
                r#"<LinkList count="{}"><Link value="Sketch"/>{group}</LinkList>"#,
                1 + attached.len()
            ),
        )
        .replace("</ObjectData>", &format!("{data}</ObjectData>"))
}

fn document(objects: &[(&str, &str, String)]) -> String {
    let heads =
        objects
            .iter()
            .enumerate()
            .fold(String::new(), |mut out, (index, (kind, name, _))| {
                write!(
                    out,
                    "\n <Object type=\"{kind}\" name=\"{name}\" id=\"{}\"/>",
                    index + 1
                )
                .unwrap();
                out
            });
    let data = objects
        .iter()
        .fold(String::new(), |mut out, (_, name, properties)| {
            write!(
                out,
                "\n <Object name=\"{name}\"><Properties Count=\"{}\">{properties}</Properties></Object>",
                properties.matches("<Property ").count()
            ).unwrap();
            out
        });
    let count = objects.len();
    format!(
        "<Document SchemaVersion=\"4\" FileVersion=\"1\">\n<Objects Count=\"{count}\">{heads}\n</Objects>\n<ObjectData Count=\"{count}\">{data}\n</ObjectData></Document>"
    )
}

fn body(members: &[&str]) -> String {
    body_tip(members, members.last().unwrap())
}

fn body_tip(members: &[&str], tip: &str) -> String {
    let links = members.iter().fold(String::new(), |mut out, member| {
        write!(out, r#"<Link value="{member}"/>"#).unwrap();
        out
    });
    format!(
        r#"<Property name="Group" type="App::PropertyLinkList"><LinkList count="{}">{links}</LinkList></Property><Property name="Tip" type="App::PropertyLink"><Link value="{tip}"/></Property>"#,
        members.len(),
    )
}

fn sketch_on(support: &str, mode: u32, externals: &[(&str, &str)]) -> String {
    let mut properties = format!(
        r#"<Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="{}">{support}</LinkSubList></Property><Property name="MapMode" type="App::PropertyEnumeration"><Integer value="{mode}"/></Property><Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>"#,
        support.matches("<Link ").count()
    );
    if !externals.is_empty() {
        let links = externals
            .iter()
            .fold(String::new(), |mut out, (object, sub)| {
                write!(out, r#"<Link obj="{object}" sub="{sub}"/>"#).unwrap();
                out
            });
        let geometry = externals
            .iter()
            .enumerate()
            .fold(String::new(), |mut out, (index, (object, sub))| {
                write!(
                    out,
                    r#"<Geometry type="Part::GeomLineSegment" id="{}" ref="{object}.{sub}"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="{object}.{sub}" Flags="0"/></GeoExtensions><LineSegment StartX="0" StartY="0" EndX="1" EndY="1"/></Geometry>"#,
                    index + 1
                ).unwrap();
                out
            });
        write!(
            properties,
            r#"<Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="{}">{links}</LinkSubList></Property><Property name="ExternalGeo" type="Part::PropertyGeometryList"><GeometryList count="{}"><Geometry type="Part::GeomLineSegment" id="-1"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="" Flags="0"/></GeoExtensions><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry><Geometry type="Part::GeomLineSegment" id="-2"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="" Flags="0"/></GeoExtensions><LineSegment StartX="0" StartY="0" EndX="0" EndY="1"/></Geometry>{geometry}</GeometryList></Property>"#,
            externals.len(),
            externals.len() + 2
        ).unwrap();
    }
    properties
}

fn link(object: &str, sub: &str) -> String {
    format!(r#"<Link obj="{object}" sub="{sub}"/>"#)
}

fn support_selection<'a>(ir: &'a CadIr, object: &str) -> &'a Selection<Ordered> {
    let [input] = placement(ir, object).inputs.as_slice() else {
        panic!("{:?}", placement(ir, object));
    };
    let Some(cadmpeg_ir::design::construction::InputReference::Picks(selection)) = &input.reference
    else {
        panic!("{input:?}");
    };
    selection
}

fn support_anchor(ir: &CadIr, object: &str) -> Anchor {
    support_selection(ir, object).at.clone()
}

fn source_anchor(ir: &CadIr, object: &str, index: usize) -> Anchor {
    source_selection(ir, object, index).at.clone()
}

fn source_selection<'a>(ir: &'a CadIr, object: &str, index: usize) -> &'a Selection<Ordered> {
    let suffix = format!("#{object}:external:{index}");
    let entity = ir
        .design
        .sketch_entities
        .iter()
        .find(|entity| entity.id.as_str().ends_with(&suffix))
        .unwrap_or_else(|| panic!("{suffix}: {:?}", ir.design.sketch_entities));
    let EntityDefinition::Defined { form, .. } = &entity.definition else {
        panic!("{entity:?}");
    };
    let EntityForm::Derived(derivation) = form.as_ref() else {
        panic!("{entity:?}");
    };
    &derivation.source
}

fn after(object: &str) -> Anchor {
    Anchor::Pinned(Position::After(Member::Feature(
        cadmpeg_ir::design::ids::FeatureId::mint(format!("fcstd:design:feature#{object}")).unwrap(),
    )))
}

#[test]
fn a_body_sketch_attached_to_an_earlier_solid_feature_reads_the_state_after_it() {
    let ir = decode(&document(&[
        (
            "PartDesign::Body",
            "Body",
            body(&["Pad", "Pocket", "Sketch"]),
        ),
        ("PartDesign::Pad", "Pad", String::new()),
        ("PartDesign::Pocket", "Pocket", String::new()),
        (
            "Sketcher::SketchObject",
            "Sketch",
            sketch_on(&link("Pad", "Face1"), 5, &[]),
        ),
    ]));
    assert_eq!(support_anchor(&ir, "Sketch"), after("Pad"));
}

#[test]
fn a_body_sketch_reads_each_stateless_member_at_its_input() {
    let ir = decode(&document(&[
        (
            "PartDesign::Body",
            "Body",
            body(&["Base", "Sketch", "Later", "Pad"]),
        ),
        ("Sketcher::SketchObject", "Base", sketch_on("", 0, &[])),
        (
            "Sketcher::SketchObject",
            "Sketch",
            sketch_on(&link("Later", ""), 5, &[("Base", "Edge1")]),
        ),
        ("Sketcher::SketchObject", "Later", sketch_on("", 0, &[])),
        ("PartDesign::Pad", "Pad", String::new()),
    ]));
    let Picks::Named(members) = &support_selection(&ir, "Sketch").picks else {
        panic!("{:?}", support_selection(&ir, "Sketch"));
    };
    let [picked] = members.as_slice() else {
        panic!("{members:?}");
    };
    assert!(
        matches!(&picked.target, PickTarget::SketchFrame { sketch, .. } if sketch.as_str().ends_with("#Later")),
        "{picked:?}"
    );
    assert_eq!(support_anchor(&ir, "Sketch"), Anchor::Input);
    assert_eq!(source_anchor(&ir, "Sketch", 0), Anchor::Input);
}

#[test]
fn a_body_sketch_attached_to_a_later_solid_feature_picks_it_by_native_name() {
    let document = document(&[
        ("PartDesign::Body", "Body", body(&["Sketch", "Pad"])),
        (
            "Sketcher::SketchObject",
            "Sketch",
            sketch_on(&link("Pad", "Face1"), 5, &[]),
        ),
        ("PartDesign::Pad", "Pad", String::new()),
    ]);
    let ir = decode(&document);
    assert_eq!(
        native_paths(&support_selection(&ir, "Sketch").picks),
        ["Pad.Face1"]
    );
    assert!(charges(
        &document,
        crate::loss::FreecadLossCode::DesignSketchSupportUnread,
        "its support is the native pick of each reference"
    ));
}

#[test]
fn a_sketch_attached_into_another_body_reads_the_state_after_its_target() {
    let ir = decode(&document(&[
        ("PartDesign::Body", "Body", body(&["Base", "Pad"])),
        ("Sketcher::SketchObject", "Base", sketch_on("", 0, &[])),
        ("PartDesign::Pad", "Pad", String::new()),
        ("PartDesign::Body", "Body001", body(&["Sketch"])),
        (
            "Sketcher::SketchObject",
            "Sketch",
            sketch_on(&link("Pad", "Face1"), 5, &[("Base", "Edge1")]),
        ),
    ]));
    assert_eq!(support_anchor(&ir, "Sketch"), after("Pad"));
    assert_eq!(source_anchor(&ir, "Sketch", 0), after("Base"));
}

#[test]
fn a_body_sketch_attached_to_a_group_member_reads_its_result() {
    let ir = decode(&document(&[
        ("PartDesign::Body", "Body", body(&["Sketch"])),
        (
            "Sketcher::SketchObject",
            "Sketch",
            sketch_on(&link("Block", "Face1"), 5, &[("Loose", "Edge1")]),
        ),
        ("Part::Box", "Block", String::new()),
        ("Sketcher::SketchObject", "Loose", sketch_on("", 0, &[])),
    ]));
    assert_eq!(support_anchor(&ir, "Sketch"), after("Block"));
    assert_eq!(
        native_paths(&source_selection(&ir, "Sketch", 0).picks),
        ["Loose.Edge1"]
    );
}

#[test]
fn a_group_sketch_reads_the_result_of_the_one_group_member_it_picks() {
    let ir = decode(&document(&[
        ("PartDesign::Body", "Body", body(&["Pad"])),
        ("PartDesign::Pad", "Pad", String::new()),
        ("Part::Box", "Block", String::new()),
        ("Sketcher::SketchObject", "Loose", sketch_on("", 0, &[])),
        (
            "Sketcher::SketchObject",
            "Sketch",
            sketch_on(
                &link("Block", "Face1"),
                5,
                &[("Loose", "Edge1"), ("Pad", "Edge1")],
            ),
        ),
    ]));
    assert_eq!(support_anchor(&ir, "Sketch"), after("Block"));
    assert_eq!(source_anchor(&ir, "Sketch", 0), Anchor::Current);
    assert_eq!(source_anchor(&ir, "Sketch", 1), Anchor::Current);
}

#[test]
fn a_group_sketch_picks_an_edge_of_a_body_sketch_after_the_tip_within_that_sketch() {
    let document = document(&[
        (
            "PartDesign::Body",
            "Body",
            body_tip(&["Pad", "Later"], "Pad"),
        ),
        ("PartDesign::Pad", "Pad", String::new()),
        ("Sketcher::SketchObject", "Later", sketch_on("", 0, &[])),
        (
            "Sketcher::SketchObject",
            "Sketch",
            sketch_on("", 0, &[("Later", "Edge1")]),
        ),
    ]);
    let ir = decode(&document);
    let source = source_selection(&ir, "Sketch", 0);
    assert_eq!(source.at, Anchor::Current);
    let Picks::Named(members) = &source.picks else {
        panic!("{source:?}");
    };
    let [picked] = members.as_slice() else {
        panic!("{members:?}");
    };
    assert_eq!(
        picked.target,
        PickTarget::Native {
            within: Some(NativeOwner::Feature(
                cadmpeg_ir::design::ids::FeatureId::mint("fcstd:design:feature#Later").unwrap()
            ))
        }
    );
    assert!(
        matches!(
            picked.native.as_ref().map(|native| &native.value),
            Some(NativeNameValue::Text(sub)) if sub.as_str() == "Edge1"
        ),
        "{picked:?}"
    );
    assert!(!charges(
        &document,
        crate::loss::FreecadLossCode::DesignSketchSourceUnread,
        ""
    ));
}

#[test]
fn a_group_sketch_attached_to_a_body_sketch_after_the_tip_picks_a_plane_of_its_frame() {
    let document = document(&[
        (
            "PartDesign::Body",
            "Body",
            body_tip(&["Pad", "Later"], "Pad"),
        ),
        ("PartDesign::Pad", "Pad", String::new()),
        ("Sketcher::SketchObject", "Later", sketch_on("", 0, &[])),
        (
            "Sketcher::SketchObject",
            "Sketch",
            sketch_on(&link("Later", ""), 5, &[]),
        ),
    ]);
    let ir = decode(&document);
    assert_eq!(
        support(&ir, "Sketch"),
        PickTarget::SketchFrame {
            sketch: cadmpeg_ir::design::ids::SketchId::mint("fcstd:design:sketch#Later").unwrap(),
            entity: PrincipalEntity::XyPlane
        }
    );
    assert_eq!(support_anchor(&ir, "Sketch"), Anchor::Current);
    assert!(!charges(
        &document,
        crate::loss::FreecadLossCode::DesignSketchSupportUnread,
        "#Sketch is attached"
    ));
}

#[test]
fn a_group_sketch_attached_to_a_feature_after_the_tip_picks_it_by_native_name() {
    let document = document(&[
        (
            "PartDesign::Body",
            "Body",
            body_tip(&["Pad", "Pocket"], "Pad"),
        ),
        ("PartDesign::Pad", "Pad", String::new()),
        ("PartDesign::Pocket", "Pocket", String::new()),
        (
            "Sketcher::SketchObject",
            "Sketch",
            sketch_on(&link("Pocket", "Face1"), 5, &[]),
        ),
    ]);
    let ir = decode(&document);
    assert_eq!(
        native_paths(&support_selection(&ir, "Sketch").picks),
        ["Pocket.Face1"]
    );
    assert_eq!(support_anchor(&ir, "Sketch"), Anchor::Current);
    assert!(charges(
        &document,
        crate::loss::FreecadLossCode::DesignSketchSupportUnread,
        "its support is the native pick of each reference"
    ));
}

#[test]
fn a_deactivated_attachment_decides_no_anchor() {
    let ir = decode(&document(&[
        ("PartDesign::Body", "Body", body(&["Base", "Sketch", "Pad"])),
        ("Sketcher::SketchObject", "Base", sketch_on("", 0, &[])),
        (
            "Sketcher::SketchObject",
            "Sketch",
            sketch_on(&link("Pad", "Face1"), 0, &[("Base", "Edge1")]),
        ),
        ("PartDesign::Pad", "Pad", String::new()),
    ]));
    assert!(placement(&ir, "Sketch").inputs.is_empty());
    assert_eq!(source_anchor(&ir, "Sketch", 0), Anchor::Input);
}

#[test]
fn a_sketch_attached_to_an_app_link_picks_it_by_native_name() {
    let document = document(&[
        ("PartDesign::Body", "Body", body(&["Sketch"])),
        (
            "Sketcher::SketchObject",
            "Sketch",
            sketch_on(&link("Instance", "Face1"), 5, &[("Instance", "Edge1")]),
        ),
        ("Part::Feature", "Prototype", String::new()),
        (
            "App::Link",
            "Instance",
            r#"<Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" name="Prototype"/></Property>"#.to_owned(),
        ),
    ]);
    let ir = decode(&document);
    let [input] = placement(&ir, "Sketch").inputs.as_slice() else {
        panic!("{:?}", placement(&ir, "Sketch"));
    };
    let Some(cadmpeg_ir::design::construction::InputReference::Picks(selection)) = &input.reference
    else {
        panic!("{input:?}");
    };
    assert_eq!(native_paths(&selection.picks), ["Instance.Face1"]);
    assert_eq!(source_anchor(&ir, "Sketch", 0), Anchor::Input);
    assert!(charges(
        &document,
        crate::loss::FreecadLossCode::DesignSketchSupportUnread,
        "its support is the native pick of each reference"
    ));
}

#[test]
fn a_sketch_attached_to_a_sketch_picks_a_plane_of_its_frame() {
    let attached = |name: &str, mode: &str| {
        format!(
            r#"<Object name="{name}"><Properties Count="3">
  <Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Sketch" sub=""/></LinkSubList></Property>
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="{mode}"/></Property>
  <Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
 </Properties></Object>
"#
        )
    };
    let document = BODY_SKETCH
        .replace(
            r#"<Objects Count="4">"#,
            r#"<Objects Count="7">"#,
        )
        .replace(
            r#" <Object type="Sketcher::SketchObject" name="Sketch" id="4"/>"#,
            r#" <Object type="Sketcher::SketchObject" name="Sketch" id="4"/>
 <Object type="Sketcher::SketchObject" name="OnXz" id="5"/>
 <Object type="Sketcher::SketchObject" name="OnXy" id="6"/>
 <Object type="Sketcher::SketchObject" name="OnFace" id="7"/>"#,
        )
        .replace(r#"<ObjectData Count="4">"#, r#"<ObjectData Count="7">"#)
        .replace(
            r#"<LinkList count="1"><Link value="Sketch"/></LinkList>"#,
            r#"<LinkList count="4"><Link value="Sketch"/><Link value="OnXz"/><Link value="OnXy"/><Link value="OnFace"/></LinkList>"#,
        )
        .replace(
            "</ObjectData>",
            &format!(
                "{}{}{}</ObjectData>",
                attached("OnXz", "3"),
                attached("OnXy", "2"),
                attached("OnFace", "5"),
            ),
        );
    let ir = decode(&document);
    let sketch = cadmpeg_ir::design::ids::SketchId::mint("fcstd:design:sketch#Sketch").unwrap();
    for (object, entity) in [
        ("OnXz", PrincipalEntity::XzPlane),
        ("OnXy", PrincipalEntity::XyPlane),
        ("OnFace", PrincipalEntity::XyPlane),
    ] {
        assert_eq!(
            support(&ir, object),
            PickTarget::SketchFrame {
                sketch: sketch.clone(),
                entity
            },
            "{object}"
        );
    }
}

fn native_paths(picks: &Picks<Ordered>) -> Vec<String> {
    let Picks::Named(members) = picks else {
        panic!("{picks:?}");
    };
    members
        .as_slice()
        .iter()
        .map(|picked| {
            assert!(
                matches!(picked.target, PickTarget::Native { within: None }),
                "{picked:?}"
            );
            match picked.native.as_ref().map(|native| &native.value) {
                Some(NativeNameValue::Text(path)) => path.as_str().to_owned(),
                other => panic!("{other:?}"),
            }
        })
        .collect()
}

fn charges(document: &str, code: crate::loss::FreecadLossCode, subject: &str) -> bool {
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let code = code.note("").code;
    decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == code && loss.message.contains(subject))
}

#[test]
fn a_sketch_on_an_object_no_design_record_restates_has_an_unread_support() {
    let document = BODY_SKETCH
        .replace(r#"<Objects Count="4">"#, r#"<Objects Count="5">"#)
        .replace(
            r#" <Object type="Sketcher::SketchObject" name="Sketch" id="4"/>"#,
            r#" <Object type="Sketcher::SketchObject" name="Sketch" id="4"/>
 <Object type="Part::FeaturePython" name="Wall" id="5"/>"#,
        )
        .replace(r#"<ObjectData Count="4">"#, r#"<ObjectData Count="5">"#)
        .replace(
            r#"<Link obj="XY_Plane" sub=""/>"#,
            r#"<Link obj="Wall" sub=""/>"#,
        )
        .replace(
            "</ObjectData>",
            r#"<Object name="Wall"><Properties Count="0"/></Object></ObjectData>"#,
        );
    assert!(charges(
        &document,
        crate::loss::FreecadLossCode::DesignSketchSupportUnread,
        "fcstd:design:sketch#Sketch"
    ));
}

/// A support that names an axis of a sketch or a plane of a coordinate system
/// picks that part of the frame, as an operand of an operation does.
#[test]
fn a_link_to_an_axis_or_a_plane_of_a_frame_picks_that_part() {
    use super::{pick_link, Reading, Targets};
    use cadmpeg_ir::design::selection::{DatumPart, PickTarget, PrincipalEntity};
    let feature = |name: &str| {
        cadmpeg_ir::design::ids::FeatureId::mint(format!("fcstd:design:feature#{name}")).unwrap()
    };
    let sketch = cadmpeg_ir::design::ids::SketchId::mint("fcstd:design:sketch#Sketch").unwrap();
    let mut targets = Targets::default();
    targets
        .features
        .insert("Sketch".into(), (feature("Sketch"), false));
    targets
        .features
        .insert("System".into(), (feature("System"), true));
    targets.sketches.insert("Sketch".into(), sketch.clone());
    targets.frames.insert("System".into());
    let target = |object: &str, part: &str, reading| {
        pick_link(&targets, object, Some(&part.to_owned()), reading)
            .unwrap()
            .target
    };
    assert_eq!(
        target("Sketch", "V_Axis", Reading::Shape),
        PickTarget::SketchFrame {
            sketch,
            entity: PrincipalEntity::YAxis
        }
    );
    assert_eq!(
        target("System", "XZ_Plane", Reading::Plane),
        PickTarget::Datum {
            feature: feature("System"),
            part: Some(DatumPart::Principal(PrincipalEntity::XzPlane))
        }
    );
    for (object, part) in [
        ("Sketch", "V_Axis"),
        ("System", "X_Axis"),
        ("System", "Edge1"),
    ] {
        assert!(matches!(
            target(object, part, Reading::Plane),
            PickTarget::Native { within: Some(_) }
        ));
    }
}

#[test]
fn an_offset_of_a_translate_attachment_is_left_to_the_resolved_frame() {
    let document = BODY_SKETCH.replace(r#"<Integer value="5"/>"#, r#"<Integer value="1"/>"#);
    assert!(charges(
        &document,
        crate::loss::FreecadLossCode::DesignSketchOffsetUnstated,
        "fcstd:design:sketch#Sketch"
    ));
    let ir = decode(&document);
    let SketchPlane::Placed(plane) = &ir.design.sketches[0].plane else {
        panic!("{:?}", ir.design.sketches);
    };
    assert!(plane.after.is_empty(), "{:?}", plane.after);
}

#[test]
fn a_curve_with_no_planar_form_states_its_native_kind() {
    let document = BODY_SKETCH
        .replace(r#"<GeometryList count="3">"#, r#"<GeometryList count="4">"#)
        .replace(
            "</GeometryList>",
            r#"<Geometry type="Part::GeomOffsetCurve"><OffsetCurve Offset="1"/><Construction value="0"/></Geometry></GeometryList>"#,
        );
    assert!(charges(
        &document,
        crate::loss::FreecadLossCode::DesignSketchEntityNative,
        "fcstd:design:sketch-entity#Sketch:4"
    ));
    let ir = decode(&document);
    assert!(
        matches!(
            &entity(&ir, "4").definition,
            EntityDefinition::Defined { form, .. } if matches!(form.as_ref(), EntityForm::Native(_))
        ),
        "{:?}",
        entity(&ir, "4")
    );
}

#[test]
fn a_constraint_form_no_typed_relation_holds_stays_native() {
    let document = BODY_SKETCH
        .replace(r#"<ConstraintList count="7">"#, r#"<ConstraintList count="8">"#)
        .replace(
            "</ConstraintList>",
            r#"<Constrain Name="" Type="4" First="0" FirstPos="1" Second="1" SecondPos="2"/></ConstraintList>"#,
        );
    assert!(charges(
        &document,
        crate::loss::FreecadLossCode::DesignSketchRelationNative,
        "fcstd:design:sketch-constraint#Sketch:8"
    ));
    let ir = decode(&document);
    assert!(
        relations(&ir)
            .iter()
            .any(|relation| matches!(relation, SketchRelation::Native { kind, .. } if kind.as_str() == "fcstd:parallel")),
        "{:?}",
        relations(&ir)
    );
}

fn with_constraint(geometry: &[&str], constraint: &str) -> String {
    BODY_SKETCH
        .replace(
            r#"<GeometryList count="3">"#,
            &format!(r#"<GeometryList count="{}">"#, 3 + geometry.len()),
        )
        .replace(
            "</GeometryList>",
            &format!("{}</GeometryList>", geometry.concat()),
        )
        .replace(
            r#"<ConstraintList count="7">"#,
            r#"<ConstraintList count="8">"#,
        )
        .replace(
            "</ConstraintList>",
            &format!("{constraint}</ConstraintList>"),
        )
}

#[test]
fn a_perpendicularity_at_two_ends_states_the_curves_and_the_shared_point() {
    let arc = r#"<Geometry type="Part::GeomArcOfCircle"><ArcOfCircle CenterX="10" CenterY="7" Radius="2" StartAngle="4.71238898038469" EndAngle="6.283185307179586"/><Construction value="0"/></Geometry>"#;
    for (first, first_position, second, second_position, curves, ends) in [
        (3, 1, 1, 2, ["4", "2"], ["4:start", "2:end"]),
        (1, 2, 3, 1, ["2", "4"], ["2:end", "4:start"]),
        (0, 2, 1, 1, ["1", "2"], ["1:end", "2:start"]),
    ] {
        let document = with_constraint(
            &[arc],
            &format!(
                r#"<Constrain Name="square" Type="10" First="{first}" FirstPos="{first_position}" Second="{second}" SecondPos="{second_position}" Value="4.71238898038469" IsActive="0"/>"#
            ),
        );
        assert!(!charges(
            &document,
            crate::loss::FreecadLossCode::DesignSketchRelationNative,
            "fcstd:design:sketch-constraint#Sketch:8"
        ));
        let ir = decode(&document);
        let constraint = |id: &str| {
            ir.design
                .sketch_constraints
                .iter()
                .find(|constraint| constraint.id.as_str() == id)
                .unwrap_or_else(|| panic!("{id}"))
        };
        let perpendicular = constraint("fcstd:design:sketch-constraint#Sketch:8");
        assert_eq!(
            perpendicular.relation,
            SketchRelation::Perpendicular {
                a: point(curves[0]),
                b: point(curves[1]),
            }
        );
        assert_eq!(perpendicular.name.as_deref(), Some("square"));
        assert!(perpendicular
            .native_options
            .contains_key(&cadmpeg_ir::codec_name!("fcstd:value")));
        let shared = constraint("fcstd:design:sketch-constraint#Sketch:8:ends");
        assert_eq!(
            shared.relation,
            SketchRelation::Coincident {
                a: point(ends[0]),
                b: point(ends[1]),
            }
        );
        assert_eq!(shared.name, None);
        for constraint in [perpendicular, shared] {
            assert_eq!(constraint.active, Some(Dimension::Literal(false)));
        }
    }
}

#[test]
fn a_constraint_names_the_ends_and_the_center_of_each_conic() {
    const EPS_POINT: f64 = 1.0e-9;
    let rotated = |[x, y]: [f64; 2], angle: f64, origin: [f64; 2]| {
        [
            origin[0] + x * angle.cos() - y * angle.sin(),
            origin[1] + x * angle.sin() + y * angle.cos(),
        ]
    };
    let ellipse = |t: f64| rotated([11.0 * t.cos(), 4.0 * t.sin()], 0.53, [30.0, 0.0]);
    let hyperbola = |t: f64| rotated([7.0 * t.cosh(), 3.0 * t.sinh()], 0.47, [30.0, 30.0]);
    let parabola = |t: f64| rotated([t * t / 16.0, t], 0.67, [60.0, 20.0]);
    for (curve, positions) in [
        (
            r#"<Geometry type="Part::GeomArcOfEllipse"><ArcOfEllipse CenterX="30" CenterY="0" NormalX="0" NormalY="0" NormalZ="1" MajorRadius="11" MinorRadius="4" AngleXU="0.53" StartAngle="-0.42" EndAngle="1.37"/><Construction value="0"/></Geometry>"#,
            [ellipse(-0.42), ellipse(1.37), [30.0, 0.0]],
        ),
        (
            r#"<Geometry type="Part::GeomArcOfHyperbola"><ArcOfHyperbola CenterX="30" CenterY="30" NormalX="0" NormalY="0" NormalZ="1" MajorRadius="7" MinorRadius="3" AngleXU="0.47" StartAngle="-0.63" EndAngle="0.88"/><Construction value="0"/></Geometry>"#,
            [hyperbola(-0.63), hyperbola(0.88), [30.0, 30.0]],
        ),
        (
            r#"<Geometry type="Part::GeomArcOfParabola"><ArcOfParabola CenterX="60" CenterY="20" NormalX="0" NormalY="0" NormalZ="1" Focal="4" AngleXU="0.67" StartAngle="-2.1" EndAngle="2.4"/><Construction value="0"/></Geometry>"#,
            [parabola(-2.1), parabola(2.4), [60.0, 20.0]],
        ),
    ] {
        for (position, (name, expected)) in ["start", "end", "center"]
            .into_iter()
            .zip(positions)
            .enumerate()
        {
            let document = with_constraint(
                &[curve],
                &format!(
                    r#"<Constrain Name="" Type="14" First="0" FirstPos="1" Second="1" SecondPos="2" Third="3" ThirdPos="{}"/>"#,
                    position + 1
                ),
            );
            let ir = decode(&document);
            let held = entity(&ir, &format!("4:{name}"));
            let EntityDefinition::Free(PlanarCurve::Point(at)) = &held.definition else {
                panic!("{name}: {held:?}")
            };
            assert!((at.get().u - expected[0]).abs() < EPS_POINT, "{held:?}");
            assert!((at.get().v - expected[1]).abs() < EPS_POINT, "{held:?}");
            assert!(relations(&ir).iter().any(|relation| matches!(
                relation,
                SketchRelation::Symmetric { about, .. } if *about == point(&format!("4:{name}"))
            )));
            let vertex = name == "center" && curve.contains("Parabola");
            assert_eq!(
                charges(
                    &document,
                    crate::loss::FreecadLossCode::DesignSketchLocusAssumed,
                    "fcstd:design:sketch-constraint#Sketch:8"
                ),
                vertex
            );
            assert!(!charges(
                &document,
                crate::loss::FreecadLossCode::SketchNativeConstraint,
                ""
            ));
        }
    }
}

#[test]
fn a_constraint_on_a_point_the_curve_does_not_store_states_the_curve() {
    let document = BODY_SKETCH
        .replace(r#"<ConstraintList count="7">"#, r#"<ConstraintList count="8">"#)
        .replace(
            "</ConstraintList>",
            r#"<Constrain Name="" Type="1" First="2" FirstPos="1" Second="0" SecondPos="1"/></ConstraintList>"#,
        );
    assert!(charges(
        &document,
        crate::loss::FreecadLossCode::DesignSketchLocusUnplaced,
        "fcstd:design:sketch-constraint#Sketch:8"
    ));
}

#[test]
fn a_sketch_attached_by_the_shape_of_a_sketch_picks_the_sketch_with_no_role() {
    let whole = r#"<Link obj="Sketch" sub=""/>"#;
    let document = attached_sketches(&[("Inertial", whole, 45), ("Normal", whole, 7)]);
    let ir = decode(&document);
    let sketch = cadmpeg_ir::design::ids::SketchId::mint("fcstd:design:sketch#Sketch").unwrap();
    for (object, mode) in [("Inertial", "InertialCS"), ("Normal", "NormalToEdge")] {
        assert_eq!(roles(&ir, object), [None], "{object}");
        assert_eq!(support(&ir, object), PickTarget::Sketch(sketch.clone()));
        assert!(
            charges(
                &document,
                crate::loss::FreecadLossCode::DesignSketchSupportUnread,
                &format!("fcstd:design:sketch#{object} is attached in mode {mode}")
            ),
            "{object}"
        );
    }
}

#[test]
fn parallel_plane_and_folding_attachments_state_their_relations() {
    let document = attached_sketches(&[
        (
            "Parallel",
            r#"<Link obj="Sketch" sub=""/><Link obj="Sketch" sub="Vertex1"/>"#,
            53,
        ),
        (
            "Folded",
            r#"<Link obj="Sketch" sub="Edge1"/><Link obj="Sketch" sub="Edge2"/><Link obj="Sketch" sub="Edge3"/><Link obj="Sketch" sub="Edge4"/>"#,
            15,
        ),
    ]);
    let ir = decode(&document);
    assert_eq!(
        roles(&ir, "Parallel"),
        [
            Some((Subject::Whole, Relation::Parallel)),
            Some((Subject::Whole, Relation::Coincident)),
        ]
    );
    let sketch = cadmpeg_ir::design::ids::SketchId::mint("fcstd:design:sketch#Sketch").unwrap();
    let picks = input_picks(&ir, "Parallel");
    assert_eq!(
        picks[0],
        [PickTarget::SketchFrame {
            sketch,
            entity: PrincipalEntity::XyPlane
        }]
    );
    assert!(
        matches!(picks[1][..], [PickTarget::Native { .. }]),
        "{picks:?}"
    );
    assert_eq!(
        roles(&ir, "Folded"),
        [Some((Subject::Whole, Relation::Fold))]
    );
    assert_eq!(input_picks(&ir, "Folded")[0].len(), 4);
}

#[test]
fn an_attachment_mode_with_no_support_is_a_source_setting() {
    let document = BODY_SKETCH.replace(
        r#"<LinkSubList count="1"><Link obj="XY_Plane" sub=""/></LinkSubList>"#,
        r#"<LinkSubList count="0"/>"#,
    );
    let ir = decode(&document);
    let sketch = &ir.design.sketches[0];
    assert!(placement(&ir, "Sketch").inputs.is_empty());
    assert_eq!(
        sketch
            .source_settings
            .get(&cadmpeg_ir::codec_name!("fcstd:MapMode")),
        Some(&NativeOption::Text(Dimension::Literal(
            cadmpeg_core::nonblank_literal!("FlatFace")
        )))
    );
}

#[test]
fn an_offset_component_an_expression_binds_binds_its_step() {
    let document = BODY_SKETCH
        .replace(r#"<Properties Count="7">"#, r#"<Properties Count="8">"#)
        .replace(
            r#"Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>"#,
            r#"Pz="6" Q0="0" Q1="0" Q2="0.25881904510252074" Q3="0.9659258262890683" A="0.5235987755982988" Ox="0" Oy="0" Oz="1"/></Property>
  <Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="2">
   <Expression path=".AttachmentOffset.Base.z" expression="2 * 3"/>
   <Expression path=".AttachmentOffset.Rotation.Angle" expression="30"/>
  </ExpressionEngine></Property>"#,
        );
    let ir = decode(&document);
    let named = |name: &str| {
        ir.design
            .parameters
            .iter()
            .find(|parameter| {
                parameter
                    .name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
                    == Some(name)
            })
            .unwrap_or_else(|| panic!("{name}: {:?}", ir.design.parameters))
            .id
            .clone()
    };
    let (z, angle) = (
        named("AttachmentOffset.Base.z"),
        named("AttachmentOffset.Rotation.Angle"),
    );
    let length = |value: f64| Dimension::Literal(cadmpeg_ir::scalar::Length::new(value).unwrap());
    let zero = || Dimension::Literal(cadmpeg_ir::scalar::Angle::new(0.0).unwrap());
    assert_eq!(
        placement(&ir, "Sketch").after,
        [
            PostStep::Flip(Dimension::Literal(true)),
            PostStep::Translate {
                axis: FrameAxis::X,
                distance: length(1.0),
            },
            PostStep::Translate {
                axis: FrameAxis::Y,
                distance: length(0.0),
            },
            PostStep::Translate {
                axis: FrameAxis::Z,
                distance: Dimension::Parameter(z),
            },
            PostStep::Rotate {
                axis: FrameAxis::Z,
                angle: Dimension::Parameter(angle),
            },
            PostStep::Rotate {
                axis: FrameAxis::Y,
                angle: zero(),
            },
            PostStep::Rotate {
                axis: FrameAxis::X,
                angle: zero(),
            },
        ]
    );
}

#[test]
fn an_out_of_range_pitch_expression_disagrees_with_the_stored_rotation() {
    let document = BODY_SKETCH
        .replace(r#"<Properties Count="7">"#, r#"<Properties Count="8">"#)
        .replace(
            r#"Q0="0" Q1="0" Q2="0" Q3="1"/></Property>"#,
            r#"Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1">
   <Expression path=".AttachmentOffset.Rotation.Pitch" expression="120"/>
  </ExpressionEngine></Property>"#,
        );
    let ir = decode(&document);
    let report = cadmpeg_check::validate::validate_neutral(&ir).unwrap();
    let parameter = ir
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "AttachmentOffset.Rotation.Pitch")
        })
        .unwrap();
    assert!(
        report.findings.iter().any(|finding| {
            finding.entity.as_deref() == Some(parameter.id.as_str())
                && finding.rule.as_str()
                    == "design.parameter-cached-value-disagrees-expression-value"
                && finding.message.contains("2.094")
        }),
        "{:?}",
        report.findings
    );
}

#[test]
fn an_offset_axis_an_expression_binds_stays_its_stored_value() {
    let document = BODY_SKETCH
        .replace(r#"<Properties Count="7">"#, r#"<Properties Count="8">"#)
        .replace(
            r#"Q0="0" Q1="0" Q2="0" Q3="1"/></Property>"#,
            r#"Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1">
   <Expression path=".AttachmentOffset.Rotation.Axis.x" expression="0"/>
  </ExpressionEngine></Property>"#,
        );
    assert!(charges(
        &document,
        crate::loss::FreecadLossCode::DesignSketchOffsetUnbound,
        ".AttachmentOffset.Rotation.Axis.x = 0"
    ));
}

#[test]
fn a_bound_offset_of_a_translate_attachment_is_charged_at_the_identity() {
    let document = BODY_SKETCH
        .replace(r#"<Properties Count="7">"#, r#"<Properties Count="8">"#)
        .replace(r#"<Integer value="5"/>"#, r#"<Integer value="1"/>"#)
        .replace(
            r#"Px="1" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>"#,
            r#"Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1">
   <Expression path=".AttachmentOffset.Base.z" expression="0"/>
  </ExpressionEngine></Property>"#,
        );
    assert!(charges(
        &document,
        crate::loss::FreecadLossCode::DesignSketchOffsetUnstated,
        "offsets its Translate attachment"
    ));
}

#[test]
fn an_ellipse_stored_smaller_radius_first_keeps_its_curve_and_its_axes() {
    let document = BODY_SKETCH
        .replace(r#"<GeometryList count="3">"#, r#"<GeometryList count="5">"#)
        .replace(
            "</GeometryList>",
            r#"<Geometry type="Part::GeomArcOfEllipse"><ArcOfEllipse CenterX="20" CenterY="0" MajorRadius="2" MinorRadius="4" MajorAngle="0" StartAngle="0.25" EndAngle="1.5"/><Construction value="0"/></Geometry>
   <Geometry type="Part::GeomLineSegment"><LineSegment StartX="18" StartY="0" EndX="22" EndY="0"/><Construction value="1"/></Geometry>
  </GeometryList>"#,
        )
        .replace(r#"<ConstraintList count="7">"#, r#"<ConstraintList count="8">"#)
        .replace(
            "</ConstraintList>",
            r#"<Constrain Name="" Type="15" First="4" FirstPos="0" Second="3" SecondPos="0" InternalAlignmentType="1"/></ConstraintList>"#,
        );
    let ir = decode(&document);
    let EntityDefinition::Free(PlanarCurve::Ellipse {
        major,
        radii,
        range: Some([start, end]),
        ..
    }) = &entity(&ir, "4").definition
    else {
        panic!("{:?}", entity(&ir, "4"));
    };
    assert_eq!(
        radii.map(cadmpeg_ir::scalar::PositiveLength::get),
        [4.0, 2.0]
    );
    assert!(major.get()[0].abs() < 1e-15 && major.get()[1] == 1.0);
    assert_eq!(
        [start.get(), end.get()],
        [0.25 - FRAC_PI_2, 1.5 - FRAC_PI_2]
    );
    assert!(
        entity(&ir, "5")
            .roles
            .iter()
            .any(|role| role.role == DefiningRole::MinorAxis),
        "{:?}",
        entity(&ir, "5")
    );
}

#[test]
fn a_deactivated_or_named_internal_alignment_is_a_native_relation() {
    let document = ellipse_sketch(
        r#"<Constrain Name="" Type="15" First="4" FirstPos="0" Second="3" SecondPos="0" InternalAlignmentType="1" IsActive="0"/>"#,
    );
    let ir = decode(&document);
    assert!(
        !entity(&ir, "5")
            .roles
            .iter()
            .any(|role| role.role == DefiningRole::MajorAxis),
        "{:?}",
        entity(&ir, "5")
    );
    let constraint = ir
        .design
        .sketch_constraints
        .iter()
        .find(|constraint| matches!(&constraint.relation, SketchRelation::Native { kind, .. } if kind.as_str() == "fcstd:internal_alignment"))
        .unwrap_or_else(|| panic!("{:?}", relations(&ir)));
    assert_eq!(constraint.active, Some(Dimension::Literal(false)));
    assert_eq!(
        constraint
            .native_options
            .get(&cadmpeg_ir::codec_name!("fcstd:alignment")),
        Some(&NativeOption::Text(Dimension::Literal(
            cadmpeg_core::nonblank_literal!("EllipseMajorDiameter")
        )))
    );
}

#[test]
fn a_distance_of_a_point_and_a_line_is_aligned() {
    let distance = r#"<Constrain Name="" Type="6" First="2" FirstPos="3" Second="0" SecondPos="0" Value="5"/>"#;
    let ir = decode(&with_constraint(&[], distance));
    let aligned = SketchRelation::Distance {
        a: point("3:center"),
        b: Operand::Entity(entity_id("1")),
        along: Some(DistanceAxis::Aligned),
        doubled: None,
        value: bound(&ir, 8),
    };
    assert_eq!(*relations(&ir)[7], aligned);
}

fn ellipse_sketch(constraint: &str) -> String {
    BODY_SKETCH
        .replace(r#"<GeometryList count="3">"#, r#"<GeometryList count="5">"#)
        .replace(
            "</GeometryList>",
            r#"<Geometry type="Part::GeomEllipse"><Ellipse CenterX="20" CenterY="0" MajorRadius="4" MinorRadius="2" MajorAxisX="1" MajorAxisY="0"/><Construction value="0"/></Geometry>
   <Geometry type="Part::GeomLineSegment"><LineSegment StartX="16" StartY="0" EndX="24" EndY="0"/><Construction value="1"/></Geometry>
  </GeometryList>"#,
        )
        .replace(r#"<ConstraintList count="7">"#, r#"<ConstraintList count="8">"#)
        .replace(
            "</ConstraintList>",
            &format!("{constraint}</ConstraintList>"),
        )
}

#[test]
fn a_native_relation_keeps_an_unresolved_operand_in_order() {
    let document = BODY_SKETCH
        .replace(r#"<ConstraintList count="7">"#, r#"<ConstraintList count="8">"#)
        .replace(
            "</ConstraintList>",
            r#"<Constrain Name="" Type="16" First="0" FirstPos="2" Second="9" SecondPos="1" Third="1" ThirdPos="0" Value="1.5"/></ConstraintList>"#,
        );
    assert!(!charges(
        &document,
        crate::loss::FreecadLossCode::DesignSketchRelationNative,
        "fcstd:design:sketch-constraint#Sketch:8 names GeoId 9 at PointPos 1"
    ));
    let ir = decode(&document);
    let relation = relations(&ir).into_iter().find(|relation| matches!(relation, SketchRelation::Native { kind, .. } if kind.as_str() == "fcstd:snells_law")).unwrap();
    let SketchRelation::Native { operands, .. } = relation else {
        panic!("unexpected branch")
    };
    assert_eq!(operands.len(), 3);
    assert!(matches!(&operands[0], Operand::Entity(_)));
    assert!(
        matches!(&operands[1], Operand::Model(selection) if matches!(&selection.picks, Picks::Named(picks) if matches!(&picks.as_slice()[0].native.as_ref().unwrap().value, NativeNameValue::Text(name) if name.as_str() == "GeoId 9, PointPos 1")))
    );
    assert!(matches!(&operands[2], Operand::Entity(_)));
}

#[test]
fn object_plane_datum_attachments_on_identity_origin_and_body_features_resolve_principal_frames() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="9">
 <Object type="App::Origin" name="Origin"/>
 <Object type="App::Line" name="X_Axis"/>
 <Object type="PartDesign::Body" name="Body"/>
 <Object type="PartDesign::AdditiveBox" name="Box"/>
 <Object type="PartDesign::AdditiveBox" name="RotatedBox"/>
 <Object type="PartDesign::CoordinateSystem" name="LCS_Origin"/>
 <Object type="PartDesign::CoordinateSystem" name="LCS_Zero"/>
 <Object type="PartDesign::CoordinateSystem" name="LCS_OffsetYZ"/>
 <Object type="PartDesign::CoordinateSystem" name="LCS_Rotated"/>
</Objects>
<ObjectData Count="9">
 <Object name="Origin"><Properties Count="1">
  <Property name="OriginFeatures" type="App::PropertyLinkList"><LinkList count="1"><Link value="X_Axis"/></LinkList></Property>
 </Properties></Object>
 <Object name="X_Axis"><Properties Count="2">
  <Property name="Role" type="App::PropertyString"><String value="X_Axis"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
 <Object name="Body"><Properties Count="3">
  <Property name="Origin" type="App::PropertyLink"><Link value="Origin"/></Property>
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="6"><Link value="Box"/><Link value="RotatedBox"/><Link value="LCS_Origin"/><Link value="LCS_Zero"/><Link value="LCS_OffsetYZ"/><Link value="LCS_Rotated"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="RotatedBox"/></Property>
 </Properties></Object>
 <Object name="Box"><Properties Count="4">
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
 <Object name="RotatedBox"><Properties Count="4">
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0.5" Q1="0.5" Q2="0.5" Q3="0.5"/></Property>
 </Properties></Object>
 <Object name="LCS_Origin"><Properties Count="4">
  <Property name="Support" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="X_Axis" sub=""/></LinkSubList></Property>
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="2"/></Property>
  <Property name="AttachmentOffset" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
 <Object name="LCS_Zero"><Properties Count="4">
  <Property name="Support" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Box" sub=""/></LinkSubList></Property>
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="2"/></Property>
  <Property name="AttachmentOffset" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
 <Object name="LCS_OffsetYZ"><Properties Count="4">
  <Property name="Support" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Box" sub=""/></LinkSubList></Property>
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="4"/></Property>
  <Property name="AttachmentOffset" type="App::PropertyPlacement"><PropertyPlacement Px="12" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="12" Pz="0" Q0="0.5" Q1="0.5" Q2="0.5" Q3="0.5"/></Property>
 </Properties></Object>
 <Object name="LCS_Rotated"><Properties Count="4">
  <Property name="Support" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="RotatedBox" sub=""/></LinkSubList></Property>
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="2"/></Property>
  <Property name="AttachmentOffset" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0.5" Q1="0.5" Q2="0.5" Q3="0.5"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let decoded = crate::FcstdCodec
        .decode(
            &mut std::io::Cursor::new(crate::test_support::test_archive::archive(document)),
            &cadmpeg_ir::DecodeOptions::default(),
        )
        .unwrap();
    let ir = decoded.ir();
    crate::test_support::test_archive::assert_valid_document(ir);
    let datum_role = |name: &str| {
        let f = ir
            .design
            .features
            .iter()
            .find(|f| f.id.as_str() == format!("fcstd:design:feature#{name}"))
            .unwrap();
        let cadmpeg_ir::design::feature::FeatureOperation::Datum(d) = &f.definition.operation
        else {
            panic!("{name}")
        };
        let cadmpeg_ir::design::ops::datum::DatumElement::Frame(frame) = &d.element else {
            panic!("{name}")
        };
        let input = &frame.inputs[0];
        let target = match &input.reference {
            Some(cadmpeg_ir::design::construction::InputReference::Picks(sel)) => {
                match &sel.picks {
                    Picks::Named(picks) => Some(picks.as_slice()[0].target.clone()),
                    _ => None,
                }
            }
            _ => None,
        };
        (input.role.clone(), target)
    };
    assert!(matches!(
        datum_role("LCS_Origin"),
        (
            Some(cadmpeg_ir::design::construction::InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident
            }),
            Some(PickTarget::Principal {
                entity: PrincipalEntity::Frame,
                ..
            })
        )
    ));
    // Duplicate zero-offset restatement in the same container falls back to no-role.
    assert_eq!(datum_role("LCS_Zero").0, None);
    assert!(matches!(
        datum_role("LCS_OffsetYZ"),
        (
            Some(cadmpeg_ir::design::construction::InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident
            }),
            Some(PickTarget::Principal {
                entity: PrincipalEntity::YzPlane,
                ..
            })
        )
    ));
    // Non-identity placement stays honestly unstated.
    assert_eq!(datum_role("LCS_Rotated").0, None);
}

#[test]
fn arch_feature_python_with_shape_projects_as_design_feature_for_sketch_external_geometry() {
    let edge_brep = "CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 0
Curves 1
1 0 0 0 1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 3
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 10 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 10 0 1001000 +3 0 -2 0 *
+1 0 *";
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="Part::FeaturePython" name="Window"/>
 <Object type="Sketcher::SketchObject" name="Sketch"/>
</Objects>
<ObjectData Count="2">
 <Object name="Window"><Properties Count="2">
  <Property name="Proxy" type="App::PropertyPythonObject"><Python value="IldpbmRvdyI=" encoded="yes" module="ArchWindow" class="_Window"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Window.brp"/></Property>
 </Properties></Object>
 <Object name="Sketch"><Properties Count="3">
  <Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
  <Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Window" sub="Edge1"/></LinkSubList></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let decoded = crate::test_support::test_archive::decode_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Window.brp", edge_brep.as_bytes()),
    ])
    .unwrap();
    crate::test_support::test_archive::assert_valid_document(decoded.ir());
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .all(|loss| loss.code.local_code() != "design.sketch-source-unread"),
        "{:?}",
        decoded.report().losses
    );
}

#[test]
fn object_xy_on_profile_feature_with_matching_placement_resolves_profile_sketch_frame() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="6">
 <Object type="PartDesign::Body" name="Body"/>
 <Object type="Sketcher::SketchObject" name="Profile"/>
 <Object type="PartDesign::Pad" name="AlignedPad"/>
 <Object type="PartDesign::Pad" name="ShiftedPad"/>
 <Object type="PartDesign::CoordinateSystem" name="LCS_Aligned"/>
 <Object type="PartDesign::CoordinateSystem" name="LCS_Shifted"/>
</Objects>
<ObjectData Count="6">
 <Object name="Body"><Properties Count="2">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="5"><Link value="Profile"/><Link value="AlignedPad"/><Link value="ShiftedPad"/><Link value="LCS_Aligned"/><Link value="LCS_Shifted"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="ShiftedPad"/></Property>
 </Properties></Object>
 <Object name="Profile"><Properties Count="1">
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0.4999999999999999" Q1="0.4999999999999999" Q2="0.4999999999999999" Q3="0.5000000000000001"/></Property>
 </Properties></Object>
 <Object name="AlignedPad"><Properties Count="3">
  <Property name="Profile" type="App::PropertyLinkSub"><LinkSub value="Profile" count="0"/></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0.5" Q1="0.5" Q2="0.5" Q3="0.5"/></Property>
 </Properties></Object>
 <Object name="ShiftedPad"><Properties Count="3">
  <Property name="Profile" type="App::PropertyLinkSub"><LinkSub value="Profile" count="0"/></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="10" Py="0" Pz="0" Q0="0.5" Q1="0.5" Q2="0.5" Q3="0.5"/></Property>
 </Properties></Object>
 <Object name="LCS_Aligned"><Properties Count="4">
  <Property name="Support" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="AlignedPad" sub=""/></LinkSubList></Property>
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="2"/></Property>
  <Property name="AttachmentOffset" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0.5" Q1="0.5" Q2="0.5" Q3="0.5"/></Property>
 </Properties></Object>
 <Object name="LCS_Shifted"><Properties Count="4">
  <Property name="Support" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="ShiftedPad" sub=""/></LinkSubList></Property>
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="2"/></Property>
  <Property name="AttachmentOffset" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="10" Py="0" Pz="0" Q0="0.5" Q1="0.5" Q2="0.5" Q3="0.5"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let decoded = crate::FcstdCodec
        .decode(
            &mut std::io::Cursor::new(crate::test_support::test_archive::archive(document)),
            &cadmpeg_ir::DecodeOptions::default(),
        )
        .unwrap();
    let ir = decoded.ir();
    crate::test_support::test_archive::assert_valid_document(ir);
    let datum_input = |name: &str| {
        let f = ir
            .design
            .features
            .iter()
            .find(|f| f.id.as_str() == format!("fcstd:design:feature#{name}"))
            .unwrap();
        let cadmpeg_ir::design::feature::FeatureOperation::Datum(d) = &f.definition.operation
        else {
            panic!("{name}")
        };
        let cadmpeg_ir::design::ops::datum::DatumElement::Frame(frame) = &d.element else {
            panic!("{name}")
        };
        let input = &frame.inputs[0];
        let target = match &input.reference {
            Some(cadmpeg_ir::design::construction::InputReference::Picks(sel)) => {
                match &sel.picks {
                    Picks::Named(picks) => Some(picks.as_slice()[0].target.clone()),
                    _ => None,
                }
            }
            _ => None,
        };
        (input.role.clone(), target)
    };
    assert!(matches!(
        datum_input("LCS_Aligned"),
        (
            Some(cadmpeg_ir::design::construction::InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident
            }),
            Some(PickTarget::SketchFrame {
                sketch,
                entity: PrincipalEntity::Frame
            })
        ) if sketch.as_str() == "fcstd:design:sketch#Profile"
    ));
    assert_eq!(datum_input("LCS_Shifted").0, None);
    let op_losses: Vec<&str> = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "feature.operand-not-transferred")
        .map(|loss| loss.message.as_str())
        .collect();
    assert_eq!(op_losses.len(), 1, "{op_losses:?}");
    assert!(op_losses[0].contains("#LCS_Shifted"), "{op_losses:?}");
}

#[test]
fn inertial_cs_states_origin_centroid_only_when_frame_matches_edge_inertia() {
    // Two orthogonal unit-weight line segments forming a symmetric T in XY:
    //   (-10, 0, 0) -> (10, 0, 0)  (length 20, midpoint (0, 0, 0))
    //   (0, 0, 0)   -> (0, 10, 0)  (length 10, midpoint (0, 5, 0))
    // Total length = 30, centroid = (0, 50/30, 0) = (0, 5/3, 0).
    // Principal axes are X, Y, Z.
    let t_brep = "CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 0
Curves 2
1 -10 0 0 1 0 0
1 0 0 0 0 1 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 7
Ve 0.001 -10 0 0 0 0 1001000 *
Ve 0.001 10 0 0 0 0 1001000 *
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 0 10 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 20 0 1001000 +7 0 -6 0 *
Ed 0.001 1 1 0 1 2 0 0 10 0 1001000 +5 0 -4 0 *
Co 1001000 +3 0 +2 0 *
+1 0 *";
    let cy = 5.0_f64 / 3.0;
    let document = format!(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="Sketcher::SketchObject" name="Support" id="1"/>
 <Object type="Sketcher::SketchObject" name="Aligned" id="2"/>
 <Object type="Sketcher::SketchObject" name="Shifted" id="3"/>
 <Object type="Sketcher::SketchObject" name="Tilted" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Support"><Properties Count="3">
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Support.brp"/></Property>
 </Properties></Object>
 <Object name="Aligned"><Properties Count="4">
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="{cy:.16}" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Support" sub=""/></LinkSubList></Property>
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="45"/></Property>
  <Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
 </Properties></Object>
 <Object name="Shifted"><Properties Count="4">
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="5" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Support" sub=""/></LinkSubList></Property>
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="45"/></Property>
  <Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
 </Properties></Object>
 <Object name="Tilted"><Properties Count="4">
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="{cy:.16}" Pz="0" Q0="0.3826834323650898" Q1="0" Q2="0" Q3="0.9238795325112867"/></Property>
  <Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Support" sub=""/></LinkSubList></Property>
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="45"/></Property>
  <Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
 </Properties></Object>
</ObjectData></Document>"#
    );
    let archive = crate::test_support::test_archive::archive_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Support.brp", t_brep.as_bytes()),
    ]);
    let decoded = cadmpeg_ir::codec::Codec::decode(
        &crate::FcstdCodec,
        &mut std::io::Cursor::new(archive),
        &cadmpeg_ir::codec::DecodeOptions::default(),
    )
    .unwrap();
    crate::test_support::test_archive::assert_valid_document(decoded.ir());
    let sketch_role = |name: &str| {
        let sketch = decoded
            .ir()
            .design
            .sketches
            .iter()
            .find(|s| s.id.as_str() == format!("fcstd:design:sketch#{name}"))
            .unwrap();
        let cadmpeg_ir::design::ops::sketch::SketchPlane::Placed(frame) = &sketch.plane else {
            panic!("{name}")
        };
        assert_eq!(frame.inputs.len(), 1);
        frame.inputs[0].role.clone()
    };
    assert_eq!(
        sketch_role("Aligned"),
        Some(cadmpeg_ir::design::construction::InputRole {
            subject: Subject::Origin,
            relation: Relation::Centroid,
        })
    );
    assert_eq!(sketch_role("Shifted"), None);
    assert_eq!(sketch_role("Tilted"), None);
    let unread: Vec<&str> = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "design.sketch-support-unread")
        .map(|loss| loss.message.as_str())
        .collect();
    assert_eq!(unread.len(), 2, "{unread:?}");
    assert!(unread.iter().any(|m| m.contains("#Shifted")), "{unread:?}");
    assert!(unread.iter().any(|m| m.contains("#Tilted")), "{unread:?}");
}

#[test]
fn sketch_link_to_whole_body_picks_container_result() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3">
 <Object type="PartDesign::Body" name="Body" id="1"/>
 <Object type="Part::Box" name="Box" id="2"/>
 <Object type="Sketcher::SketchObject" name="Sketch" id="3"/>
</Objects>
<ObjectData Count="3">
 <Object name="Body"><Properties Count="2">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="Box"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="Box"/></Property>
 </Properties></Object>
 <Object name="Box"><Properties Count="3">
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
 </Properties></Object>
 <Object name="Sketch"><Properties Count="3">
  <Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Body" sub=""/></LinkSubList></Property>
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let ir = decode(document);
    let sketch = ir
        .design
        .sketches
        .iter()
        .find(|s| s.id.as_str() == "fcstd:design:sketch#Sketch")
        .unwrap();
    let SketchPlane::Placed(plane) = &sketch.plane else {
        panic!("expected placed sketch")
    };
    let Picks::Named(members) = &plane.inputs[0]
        .reference
        .as_ref()
        .and_then(|r| match r {
            cadmpeg_ir::design::construction::InputReference::Picks(s) => Some(s),
            cadmpeg_ir::design::construction::InputReference::Built(_) => None,
        })
        .expect("input picks")
        .picks
    else {
        panic!("expected named picks")
    };
    assert!(
        matches!(
            &members.as_slice()[0].target,
            PickTarget::ContainerResult(id) if id.as_str() == "fcstd:design:container#Body"
        ),
        "got {:?}",
        members.as_slice()[0].target
    );
}
