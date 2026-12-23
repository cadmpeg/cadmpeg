// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::test_support::service_decode_context;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use super::member_source;
use crate::f3z::merge::MemberDefinition;
use crate::loss::F3dLossCode;
use crate::records::feature::owner::DesignScopeOwner;
use crate::records::feature::scope_joint::{Operand, OperandContainer, ScopeJoint};
use crate::test_support::rigid_group_fixture::rigid_scope;

const ORIGIN: &str = "00000000-0000-0000-0000-000000000000";
const SCOPE: &str = "f3d:k1@Design1/BulkStream.dat:design-parameter-scope#100";

fn along_x(x: f64) -> Transform {
    Transform::affine([
        [1.0, 0.0, 0.0, x],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap()
}

fn component(name: &str) -> ProductDefinitionId {
    ProductDefinitionId::mint(format!("f3d:k1@model:component#{name}")).unwrap()
}

fn occurrence(id: &str) -> OccurrenceId {
    OccurrenceId::mint(id).unwrap()
}

/// The x displacement of the occurrence `id`.
fn displacement(ir: &CadIr, id: &str) -> f64 {
    ir.model
        .occurrences
        .iter()
        .find(|row| row.id.as_str() == id)
        .and_then(|row| row.transform)
        .map_or(0.0, |transform| transform.rows()[0][3])
}

/// An archive that places its member twice. The member places the component
/// `sub` at each of `placements` and one `part`, and `sub` owns the rigid group
/// of its own origin, at 5 mm along x, and that part.
fn archive(placements: &[f64]) -> (CadIr, Vec<ScopeJoint>, BTreeMap<OccurrenceId, String>) {
    let ctx = service_decode_context();
    let definition = crate::ids::member_definition_id(None, "k1").unwrap();
    let part = occurrence("f3d:k1@model:occurrence#part");
    let mut occurrences = placements
        .iter()
        .enumerate()
        .map(|(at, x)| {
            Occurrence::new(
                occurrence(&format!("f3d:k1@model:occurrence#sub-{at}")),
                component("sub"),
                Some(along_x(*x)),
            )
        })
        .collect::<Vec<_>>();
    occurrences.push(Occurrence::new(part.clone(), component("part"), None));
    let mut group = ScopeJoint::fixed(
        "f3d:k1@model:joint#group",
        SCOPE,
        [
            Operand::root(ORIGIN.to_owned(), Vec::new()),
            Operand::occurrence(part, "part".to_owned(), Vec::new()),
        ],
    );
    group.connectors[0].frame = along_x(5.0);
    let member = MemberDefinition {
        asset: None,
        definition: definition.clone(),
        scope: "k1".to_owned(),
        occurrences,
        joints: vec![group],
        table: crate::xref::XrefTable::default(),
    };

    let mut ir = CadIr::empty();
    let mut root = ProductDefinition::new(
        crate::tree::file_root_id(),
        Storage::File {
            document: cadmpeg_ir::products::ExternalDocument::default(),
            source: None,
        },
    );
    let mut document = ProductDefinition::new(
        definition.clone(),
        Storage::File {
            document: cadmpeg_ir::products::ExternalDocument::path("member.f3d"),
            source: Some(member_source()),
        },
    );
    let mut joints = Vec::new();
    let mut scopes = BTreeMap::new();
    for (key, x) in [("k1", 1000.0), ("k2", 2000.0)] {
        let placing = occurrence(&format!("f3d:model:occurrence#{key}"));
        let (instance, stated) = member.instantiate(&ctx, key, &placing).unwrap();
        root.occurrences.push(placing.clone());
        document
            .occurrences
            .extend(instance.occurrences.iter().map(|row| row.id.clone()));
        ir.model.occurrences.push(Occurrence::new(
            placing.clone(),
            definition.clone(),
            Some(along_x(x)),
        ));
        ir.model.occurrences.extend(instance.occurrences);
        joints.extend(stated);
        scopes.insert(placing, format!("f3d:{key}"));
    }
    ir.model.product_definitions = vec![
        root,
        document,
        ProductDefinition::new(component("sub"), Storage::Embedded),
        ProductDefinition::new(component("part"), Storage::Embedded),
    ];
    let mut scope = rigid_scope(SCOPE, None);
    scope.product_owner = Some(DesignScopeOwner::Component(component("sub")));
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .set_arena(&ctx, "design_parameter_scopes", &[scope])
        .unwrap();
    (ir, joints, scopes)
}

/// The group of an archive member takes the origin of its component in the
/// coordinates of the member: neither an occurrence that places the member nor
/// the second instance of the member takes part.
#[test]
fn a_group_of_an_archive_member_places_its_members_from_the_origin_of_its_component() {
    for (placements, placed, origin) in [
        (&[50.0][..], 55.0, None),
        (&[50.0, 0.0][..], 5.0, Some("f3d:k1@model:occurrence#sub-1")),
        (
            &[50.0, 90.0][..],
            0.0,
            Some("f3d:k1@model:occurrence#sub-0"),
        ),
    ] {
        let (mut ir, mut joints, scopes) = archive(placements);
        let mut losses = Vec::new();
        crate::design::assembly::rigid_group_poses::state_member_poses(
            &service_decode_context(),
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &mut ir,
            &mut joints,
            &BTreeSet::new(),
            &scopes,
            &mut losses,
        )
        .unwrap();
        let part = displacement(&ir, "f3d:k1@model:occurrence#part");
        assert!((part - placed).abs() < 1e-9, "{placements:?}: {part}");
        assert!((displacement(&ir, "f3d:model:occurrence#k1") - 1000.0).abs() < 1e-9);
        let [joint] = joints.as_slice() else {
            panic!("one joint: {joints:?}")
        };
        assert_eq!(
            joint.connectors[0].origin,
            origin.map(|id| OperandContainer::Occurrence {
                occurrence: occurrence(id),
                occurrence_path: Vec::new(),
            })
        );
        assert_eq!(joint.connectors[1].origin, None);
        let codes = crate::test_support::loss_codes(&losses);
        let assumed = F3dLossCode::AssemblyRigidGroupOriginUnplaced.kind();
        assert_eq!(codes, vec![assumed; usize::from(origin.is_some())]);
    }
}
