// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

use crate::feature::node::Node;
use crate::feature::operation::Operation;
use cadmpeg_asm::brep::records::BodyNativeKey;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::CadIr;

use super::{project, MemberLink, CLASS_ID};
use crate::feature::body_selection::tests::{body, carrier, metadata, root};
use crate::feature::body_selection::Scope;
use crate::feature::tests::{test_feature, test_label, test_property};
use crate::feature::{
    FeatureInventory, PmDcFeature, PmDcFeatureLabel, PmDcFeatureProperty, PmDcFeaturePropertyKind,
    PmDcKernelEntityLink, PmDcKernelEntityLinkPayload, BODY_SET_TYPE, BOOLEAN_TYPE,
    KERNEL_ENTITY_LINK_TYPE,
};
use crate::native::ActiveCarrierRecord;
use crate::pmdc::{PmDcListMetadata, PmDcReference, PmDcReferenceList};
use crate::record_identity::{Located, RecordTypeId};

/// The record ordinal of the stored kernel carrier that the source links select.
pub(crate) const STORED_CARRIER: u32 = 20;

/// Two paired source and result selections of one composite in design segment
/// `dc`, with the current carrier in segment `seg`.
pub(crate) struct Fixture {
    pub(crate) feature: PmDcFeature,
    pub(crate) label: PmDcFeatureLabel,
    pub(crate) properties: Vec<PmDcFeatureProperty>,
    pub(crate) links: Vec<PmDcKernelEntityLink>,
    pub(crate) members: Vec<MemberLink>,
    pub(crate) keys: Vec<BodyNativeKey>,
    pub(crate) carrier: ActiveCarrierRecord,
    pub(crate) metadata: Vec<crate::native::SegmentMetaRecord>,
    pub(crate) roots: Vec<crate::design::scope::PmDcModelRoot>,
    pub(crate) bodies: Vec<BodyId>,
}

fn list(references: Vec<PmDcReference>) -> PmDcReferenceList {
    PmDcReferenceList::new(
        2,
        Some(PmDcListMetadata::U32([
            u32::try_from(references.len()).expect("fixture length"),
            0,
        ])),
        references,
    )
    .expect("fixture list")
}

fn typed(ordinal: u32, kind: PmDcFeaturePropertyKind, type_id: [u8; 16]) -> PmDcFeatureProperty {
    let mut property = test_property(ordinal, kind);
    property.identity.type_id = RecordTypeId::from_bytes(type_id);
    property.identity.segment_token = cadmpeg_ir::identity_key!("dc");
    property
}

fn link(
    segment: cadmpeg_ir::ids::IdentityKey,
    ordinal: u32,
    header_id: u16,
    selection_source: u32,
    body: u32,
    entity_id: u32,
) -> PmDcKernelEntityLink {
    Located::new(
        PmDcKernelEntityLinkPayload {
            save_version_major: 16,
            header_value: 0,
            header_id,
            selection_source,
            state: 3,
            body: PmDcReference::from_packed(body),
            entity_id,
            entity_type: 38,
        },
        RecordTypeId::from_bytes(KERNEL_ENTITY_LINK_TYPE),
        segment,
        ordinal,
    )
}

pub(crate) fn fixture() -> Fixture {
    let mut feature = test_feature(0, 3, &[(0, 1), (1, 2), (2, 3)]);
    feature.identity.segment_token = cadmpeg_ir::identity_key!("dc");
    let mut label = test_label(0, 1, CLASS_ID, &[]);
    label.identity.segment_token = cadmpeg_ir::identity_key!("dc");
    let stored = 0x8000_0000 | (STORED_CARRIER + 1);
    let links = vec![
        link(cadmpeg_ir::identity_key!("dc"), 10, 1, 100, stored, 3),
        link(cadmpeg_ir::identity_key!("dc"), 11, 2, 101, stored, 4),
        link(cadmpeg_ir::identity_key!("seg"), 30, 5, 100, 0x8000_0001, 7),
        link(cadmpeg_ir::identity_key!("seg"), 31, 6, 101, 0x8000_0001, 8),
    ];
    let references = [
        PmDcReference::new(1, false).expect("external reference"),
        PmDcReference::new(2, false).expect("external reference"),
    ];
    let properties = vec![
        typed(
            1,
            PmDcFeaturePropertyKind::BodySet {
                value: 0,
                items: list(vec![
                    PmDcReference::from_packed(0x8000_000b),
                    PmDcReference::from_packed(0x8000_000c),
                ]),
            },
            BODY_SET_TYPE,
        ),
        typed(
            2,
            PmDcFeaturePropertyKind::BodySet {
                value: 0,
                items: list(references.to_vec()),
            },
            BODY_SET_TYPE,
        ),
        typed(
            3,
            PmDcFeaturePropertyKind::Boolean {
                name: String::new(),
                name_value: 0,
                value: true,
            },
            BOOLEAN_TYPE,
        ),
    ];
    let members = [0_u32, 1]
        .into_iter()
        .zip(references)
        .zip(&links[2..])
        .map(|((index, reference), link)| MemberLink {
            id: format!("test:composite-member#{index}"),
            set: properties[1].id(),
            index,
            link: link.id(),
            reference,
        })
        .collect();
    let keys = [(7, "target"), (8, "other")]
        .into_iter()
        .zip(0_u32..)
        .map(|((asm_body_key, name), record_index)| BodyNativeKey {
            source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
                cadmpeg_asm::asm_format!("inventor"),
            ),
            record_index,
            body: body(name),
            body_ordinal: 0,
            source_brep: Some("Bseg:record:0".into()),
            asm_body_key: Some(asm_body_key),
        })
        .collect();
    Fixture {
        feature,
        label,
        properties,
        links,
        members,
        keys,
        carrier: carrier(),
        metadata: vec![metadata()],
        roots: vec![root()],
        bodies: vec![body("target"), body("other")],
    }
}

impl Fixture {
    pub(crate) fn inventory(&self) -> FeatureInventory {
        let mut inventory = FeatureInventory {
            features: vec![self.feature.clone()],
            labels: vec![self.label.clone()],
            properties: self.properties.clone(),
            kernel_entity_links: self.links.clone(),
            ..FeatureInventory::default()
        };
        inventory.record_types.insert(
            cadmpeg_ir::identity_key!("dc"),
            [(
                STORED_CARRIER,
                Some(crate::pmdc::type_id_string(
                    crate::kernel::KERNEL_RECORD_TYPE_ID,
                )),
            )]
            .into_iter()
            .collect(),
        );
        inventory
    }

    /// A document that holds the two current bodies and the native feature.
    pub(crate) fn model(&self, _ctx: &DecodeContext<'_>) -> CadIr {
        let mut ir = CadIr::empty();
        for id in &self.bodies {
            ir.geometry.bodies.push(cadmpeg_ir::topology::Body {
                id: id.clone(),
                kind: cadmpeg_ir::topology::BodyKind::default(),
                transform: None,
                name: None,
                color: None,
                visible: None,
                unstated: None,
            });
        }
        ir
    }

    fn node(&self) -> Node {
        Node::feature(
            &self.feature.identity,
            self.feature.id(),
            0,
            Some(&self.label),
        )
        .expect("node")
    }

    pub(crate) fn project(
        &self,
        ctx: &DecodeContext<'_>,
        ir: &CadIr,
    ) -> (super::Projection, crate::feature::operation::Operations) {
        let scope = Scope {
            metadata: &self.metadata,
            roots: &self.roots,
        };
        project_records(
            ctx,
            &self.inventory(),
            &self.members,
            &self.carrier,
            &scope,
            &self.keys,
            (&self.node(), ir),
        )
    }
}

/// Projects the composite records against the current geometry.
fn project_records(
    ctx: &DecodeContext<'_>,
    inventory: &FeatureInventory,
    members: &[MemberLink],
    carrier: &ActiveCarrierRecord,
    scope: &Scope<'_>,
    keys: &[BodyNativeKey],
    part: (&Node, &CadIr),
) -> (super::Projection, crate::feature::operation::Operations) {
    let (node, ir) = part;
    let nodes = std::slice::from_ref(node);
    let mut operations = crate::feature::operation::Operations::new();
    let projection = project(
        ctx,
        &super::Inputs {
            inventory,
            members,
            carrier,
            scope,
            keys,
            bodies: &ir.geometry.bodies,
            nodes,
        },
        &mut operations,
    )
    .expect("composite projection");
    (projection, operations)
}

pub(crate) fn with_context<T>(run: impl FnOnce(&DecodeContext<'_>) -> T) -> T {
    cadmpeg_core::decode::test_support::with_decode_context(
        &[],
        &cadmpeg_core::decode::DecodePolicy::service(),
        run,
    )
}

#[test]
fn composite_projects_stored_geometry_with_ordered_result_bodies() {
    with_context(|ctx| {
        let fixture = fixture();
        let ir = fixture.model(ctx);
        let (projection, operations) = fixture.project(ctx, &ir);
        assert_eq!(projection.results.len(), 1);
        assert!(projection.losses.is_empty());
        let node = fixture.node();
        assert!(
            matches!(operations.get(&node.record), Some(Operation::Stored { keys, .. }) if keys == &[fixture.links[2].id(), fixture.links[3].id()])
        );
        for (slot, ordinal) in [(0, 0), (1, 1), (2, 2)] {
            assert_eq!(
                fixture.feature.properties.references()[slot].record_ordinal(),
                Some(fixture.properties[ordinal].identity.record_ordinal)
            );
        }
        let options =
            cadmpeg_core::serde_erase::json::to_value(&projection.options[&node.id]).unwrap();
        assert_eq!(
            options["inventor:composite_source_body_set"]["value"]["value"],
            fixture.properties[0].id()
        );
        assert_eq!(
            options["inventor:composite_result_body_set"]["value"]["value"],
            fixture.properties[1].id()
        );
        assert_eq!(
            options["inventor:composite_control"]["value"]["value"],
            fixture.properties[2].id()
        );
        let [result] = projection.results.as_slice() else {
            panic!("one result")
        };
        assert_eq!(result.output_of, node.id);
        assert_eq!(result.native_ref, fixture.properties[1].id());
        assert_eq!(
            result
                .bodies
                .iter()
                .map(|body| body.as_str().to_owned())
                .collect::<Vec<_>>(),
            [fixture.links[2].id(), fixture.links[3].id()]
        );
        let joined = projection.bodies.into_iter().collect::<HashMap<_, _>>();
        assert_eq!(
            result
                .bodies
                .iter()
                .map(|name| joined.get(name.as_str()).expect("joined body").clone())
                .collect::<Vec<_>>(),
            [body("target"), body("other")]
        );
    });
}

#[test]
fn composite_losses_report_missing_and_ambiguous_owners_once() {
    with_context(|ctx| {
        let fixture = fixture();
        let ir = fixture.model(ctx);
        let scope = Scope {
            metadata: &fixture.metadata,
            roots: &fixture.roots,
        };
        let mut inventory = fixture.inventory();
        inventory.features.clear();
        let (projection, _) = project_records(
            ctx,
            &inventory,
            &fixture.members,
            &fixture.carrier,
            &scope,
            &fixture.keys,
            (&fixture.node(), &ir),
        );
        assert_eq!(
            projection.losses[0].message,
            "1 Composite feature(s) remain native: label owner requires one typed feature record."
        );
        let mut inventory = fixture.inventory();
        let mut duplicate = inventory.labels[0].clone();
        duplicate.identity.record_ordinal += 1;
        inventory.labels.push(duplicate);
        let (projection, _) = project_records(
            ctx,
            &inventory,
            &fixture.members,
            &fixture.carrier,
            &scope,
            &fixture.keys,
            (&fixture.node(), &ir),
        );
        assert_eq!(projection.losses.len(), 1);
        assert_eq!(
            projection.losses[0].message,
            "1 Composite feature(s) remain native: label owner requires one feature label."
        );
        assert!(project_records(
            ctx,
            &FeatureInventory::default(),
            &[],
            &fixture.carrier,
            &scope,
            &[],
            (&fixture.node(), &ir)
        )
        .0
        .losses
        .is_empty());
    });
}
