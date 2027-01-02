// SPDX-License-Identifier: Apache-2.0
//! Targets in a design that the file inserts.

use cadmpeg_f3d_native::records::feature::extrude::limit_face::{
    DesignExtrudeOutsideTarget, DesignFaceName, DesignOccurrencePlace,
};
use cadmpeg_f3d_native::records::mesh::{DesignOccurrenceKey, DesignRelaxedGuidText};
use cadmpeg_f3d_native::records::sketch_links::PersistentSubentityTag;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_f3d_native::records::xref::{XrefPlacementSource, XrefReference};
use cadmpeg_ir::attributes::AttributeTarget;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, PickContext, StepRef};
use cadmpeg_ir::ids::{FaceId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::transform::Transform;

use super::*;

const ASSUMED: F3dLossCode = F3dLossCode::FeatureExtrudeTargetExternalFinalStateAssumed;
const REFERENCE: &str = "f3d:xref:reference#0-occurrence-0";
const OCCURRENCE: &str = "f3d:model:occurrence#xref-0-0";
const KEY: &str = "11111111-1111-4111-8111-111111111111";

fn reference() -> XrefReference {
    XrefReference {
        current_pose: None,
        operation_pose: None,
        contained_poses: Vec::new(),
        owned_poses: Vec::new(),
        nested_contained_poses: Vec::new(),
        hidden_contained: Vec::new(),
        id: REFERENCE.into(),
        ordinal: 0,
        occurrence_ordinal: 0,
        placement_source: Some(XrefPlacementSource {
            frame_bytes: Vec::<u8>::new().into(),
            occurrence_guid: Some(DesignRelaxedGuidText::try_from(KEY.to_owned()).unwrap()),
            stream: STREAM.into(),
            carrier_record_index: 12,
            owner: None,
        }),
        from: "root.f3d".to_owned().try_into().unwrap(),
        relative_path: "part.f3d".to_owned().try_into().unwrap(),
        neutron_role: KEY.to_owned().try_into().unwrap(),
        neutron_data: String::new(),
        transform: None,
    }
}

fn face(document: &Document, name: &str) -> FaceId {
    let mut faces = document.ir.geometry.faces.iter();
    let named = faces.find(|face| face.id.as_str().ends_with(name));
    named.unwrap().id.clone()
}

fn tag(ordinal: u32, face: FaceId) -> PersistentSubentityTag {
    PersistentSubentityTag {
        id: format!("f3d:part.f3d@design:persistent-subentity-tag#{ordinal}:0"),
        target: AttributeTarget::Face(face),
        selector: 1,
        token: cadmpeg_core::text::NonBlankString::new("4").unwrap(),
        token_integer: 0,
        discriminator: 0,
        design_references: vec![71],
        ordinal: 0,
    }
}

/// An Extrude to a face of a cube of 10 mm that the file inserts. The insert
/// turns the top of the cube into the plane y = -7 mm.
fn to_inserted() -> Document {
    let mut document =
        over_face(to(DesignExtrudeExtent::OneSidedToFace), UP, false).groups([end(1, 130, 131)]);
    let target = DesignExtrudeOutsideTarget {
        group_record_index: 130,
        record_index: 131,
        own: DesignOccurrencePlace {
            keys: Vec::new(),
            placement: SketchPlacementMatrix::IDENTITY,
        },
        target: DesignOccurrencePlace {
            keys: vec![DesignOccurrenceKey::try_from(KEY.to_owned()).unwrap()],
            placement: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, -1.0, 0.3],
                [0.0, 1.0, 0.0, 0.4],
                [0.0, 0.0, 0.0, 1.0],
            ]
            .try_into()
            .unwrap(),
        },
        names: vec![DesignFaceName {
            token: "4".into(),
            token_integer: 0,
            discriminator: 0,
            design_reference: 71,
        }],
        end_origin: FinitePoint3::new(Point3::new(1.0, -7.0, 2.0)).unwrap(),
        end_normal: UnitVector3::normalized(Vector3::new(0.0, 1.0, 0.0)).unwrap(),
    };
    let scope = &mut document.records.design_parameter_scopes[0];
    let stored = scope.extrude_mut().unwrap();
    stored.extrude_outside_targets = vec![target];
    shifted_mut(stored.extrude_prologue.as_mut().unwrap())
        .unwrap()
        .direction_face_extend_values = [1, 1];
    document.records.xref_references = vec![reference()];

    document.ir.geometry = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    let top = face(&document, "top");
    document.face_tags = vec![tag(5, top)];
    let mut root = ProductDefinition::new(crate::tree::file_root_id(), Storage::Embedded);
    let occurrence = OccurrenceId::mint(OCCURRENCE).unwrap();
    root.occurrences = vec![occurrence.clone()];
    let part = ProductDefinitionId::mint("f3d:xref:product-definition#part.f3d").unwrap();
    let mut inserted = ProductDefinition::new(part.clone(), Storage::Embedded);
    let bodies = document.ir.geometry.bodies.iter();
    inserted.bodies = bodies.map(|body| body.id.clone()).collect();
    document.definitions = vec![root, inserted];
    let transform = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, -1.0, 3.0],
        [0.0, 1.0, 0.0, 4.0],
    ]);
    let mut placed = Occurrence::new(occurrence, part, transform);
    placed.native_ref = cadmpeg_ir::native::native_record_id(REFERENCE.to_owned());
    document.occurrences = vec![placed];
    document
}

fn pick(stated: &Stated) -> &Picked {
    let [pick] = selected(target(limits(stated).1).0) else {
        panic!("one target: {:?}", limits(stated).1)
    };
    pick
}

#[test]
fn a_target_that_an_inserted_design_holds_is_its_face_in_the_occurrence() {
    let document = to_inserted();
    let stated = document.stated();
    let occurrence = OccurrenceId::mint(OCCURRENCE).unwrap();
    let path = OccurrencePath(vec![PathStep::new(StepRef::Occurrence(occurrence))]);
    let pick = pick(&stated);
    assert_eq!(pick.context, Some(PickContext::Occurrence(path)));
    let top = face(&document, "top");
    assert_eq!(pick.resolved, Some(vec![EntityRef::Face(top)]));
    assert!(stated.noted(ASSUMED));
    assert!(!stated.noted(F3dLossCode::FeatureExtrudeEndFromStoredFaceAssumed));
}

#[test]
fn a_target_that_no_sole_face_of_the_insert_confirms_stays_a_pick() {
    type Change = fn(&mut Document);
    fn outside(document: &mut Document) -> &mut DesignExtrudeOutsideTarget {
        let scope = &mut document.records.design_parameter_scopes[0];
        &mut scope.extrude_mut().unwrap().extrude_outside_targets[0]
    }
    let changes: [(&str, Change); 9] = [
        ("another insert", |document| {
            let key = "22222222-2222-4222-8222-222222222222".to_owned();
            outside(document).target.keys = vec![key.try_into().unwrap()];
        }),
        ("two inserts with the key", |document| {
            let mut second = reference();
            second.id = "f3d:xref:reference#0-occurrence-1".into();
            document.records.xref_references.push(second);
        }),
        ("an insert that moved since the pick", |document| {
            document.occurrences[0].transform = None;
        }),
        ("an end in a parallel plane", |document| {
            let apart = FinitePoint3::new(Point3::new(1.0, -6.0, 2.0)).unwrap();
            outside(document).end_origin = apart;
        }),
        ("an end in an inclined plane", |document| {
            let inclined = UnitVector3::normalized(Vector3::new(0.0, 1.0, 1.0)).unwrap();
            outside(document).end_normal = inclined;
        }),
        ("another name", |document| {
            outside(document).names[0].design_reference = 72;
        }),
        ("two faces with the name", |document| {
            let bottom = face(document, "bottom");
            document.face_tags.push(tag(6, bottom));
        }),
        ("a body that the design lost", |document| {
            document.definitions[1].bodies.clear();
        }),
        ("another group", |document| {
            outside(document).group_record_index = 140;
        }),
    ];
    for (name, change) in changes {
        let mut document = to_inserted();
        change(&mut document);
        let stated = document.stated();
        let pick = pick(&stated);
        assert!(pick.context.is_none() && pick.resolved.is_none(), "{name}");
        assert!(!stated.noted(ASSUMED), "{name}");
    }

    let stated = length(to_inserted(), "Side1Offset", 2.0).stated();
    assert!(pick(&stated).resolved.is_none() && !stated.noted(ASSUMED));
}
