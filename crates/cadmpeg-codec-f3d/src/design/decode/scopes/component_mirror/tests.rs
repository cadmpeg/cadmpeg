// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::{
    step, StreamTypes, IDENTITY_TYPE_GUID, ITEM_TYPE_GUID, PATH_WRAPPER_TYPE_GUID,
    PLACEMENT_TYPE_GUID, PLANE_SELECTION_TYPE_GUID, TYPED_OCCURRENCE_PATH_TYPE_GUID,
    WIDE_PATH_LOCATOR_TYPE_GUID,
};
use crate::test_support::{indexed_header, lp_utf16, optional_reference};
use cadmpeg_f3d_native::records::feature::assembly_features::{
    DesignComponentMirrorStep, DesignDerivedInstanceAuxiliaryPair,
    DesignDerivedInstanceConstruction, DesignDerivedInstancePlacement,
    DesignDerivedInstanceReference,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

const SCOPE: u32 = 900;
const ITEM: u64 = 400;
const PLACEMENT: u64 = 410;
const SELECTION: u64 = 406;
const IDENTITY: u64 = 409;
const LOCATOR: u64 = 420;
const PATH: u64 = 421;
const WRAPPER: u64 = 422;
const RELATION: u64 = 700;
const OUTER: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
const INNER: &str = "bbbbbbbb-cccc-4ddd-8eee-ffffffffffff";
/// The frame of the plane x = 5 cm.
const PLANE: [[f64; 4]; 4] = [
    [0.0, 0.0, 1.0, 5.0],
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

struct Mirror {
    typed: bool,
    matrix: Option<[[f64; 4]; 4]>,
    keys: &'static [&'static str],
    owner: u64,
    item_type: &'static str,
    /// The count of the property block in front of the members of the item and
    /// of its placement.
    properties: Option<u32>,
    placement_version: u32,
    wrapper_version: u32,
    path_version: u32,
}

const MIRROR: Mirror = Mirror {
    typed: false,
    matrix: Some(PLANE),
    keys: &[OUTER],
    owner: ITEM,
    item_type: ITEM_TYPE_GUID,
    properties: None,
    placement_version: 16,
    wrapper_version: 1,
    path_version: 4,
};

fn record(bytes: &mut Vec<u8>, index: u64) {
    indexed_header(bytes, *b"731", u32::try_from(index).unwrap());
    bytes.extend_from_slice(&[0; 10]);
}

fn word(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

impl Mirror {
    fn reference(&self, bytes: &mut Vec<u8>, target: u64, guid: &str) {
        optional_reference(bytes, target, self.typed.then_some(guid));
    }

    fn property_block(&self, bytes: &mut Vec<u8>) {
        if let Some(count) = self.properties {
            *bytes.last_mut().unwrap() = 1;
            word(bytes, count);
        }
    }

    fn bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        record(&mut bytes, ITEM);
        self.property_block(&mut bytes);
        self.reference(&mut bytes, PLACEMENT, PLACEMENT_TYPE_GUID);
        bytes.extend_from_slice(&[0, 0, 1]);
        word(&mut bytes, 1);

        record(&mut bytes, SELECTION);
        self.reference(&mut bytes, IDENTITY, IDENTITY_TYPE_GUID);
        word(&mut bytes, 1);

        record(&mut bytes, IDENTITY);
        bytes.extend_from_slice(&645_u64.to_le_bytes());

        self.placement(&mut bytes);

        record(&mut bytes, LOCATOR);
        bytes.extend_from_slice(&[0; 38]);
        self.reference(
            &mut bytes,
            u64::from(SCOPE),
            "66E375EA-40F1-4115-8D83-0F23DD30593E",
        );
        self.reference(&mut bytes, WRAPPER, PATH_WRAPPER_TYPE_GUID);
        bytes.extend_from_slice(&[0; 6]);

        record(&mut bytes, PATH);
        word(&mut bytes, u32::try_from(self.keys.len()).unwrap());
        for key in self.keys {
            lp_utf16(&mut bytes, key);
        }
        let identity = "11111111-1111-1111-1111-111111111111";
        crate::test_support::push_typed_path_suffix(&mut bytes, [identity, identity]);

        record(&mut bytes, WRAPPER);
        bytes.push(0);
        word(&mut bytes, 1);
        self.reference(&mut bytes, PATH, TYPED_OCCURRENCE_PATH_TYPE_GUID);

        indexed_header(&mut bytes, *b"735", 1002);
        bytes
    }

    /// The placement: the members that version 4 and version 16 store around
    /// the marker and the matrix, and the base level.
    fn placement(&self, bytes: &mut Vec<u8>) {
        record(bytes, PLACEMENT);
        self.property_block(bytes);
        let older = self.placement_version == 4;
        let (before, after) = match self.placement_version {
            4 => (27, 23),
            13 => (43, 35),
            _ => (37, 35),
        };
        bytes.extend(std::iter::repeat_n(0, before));
        match self.matrix {
            None => bytes.push(1),
            Some(matrix) => {
                bytes.push(0);
                for value in matrix.into_iter().flatten() {
                    bytes.extend_from_slice(&value.to_le_bytes());
                }
            }
        }
        bytes.extend(std::iter::repeat_n(0, after));
        word(bytes, 2);
        bytes.extend(std::iter::repeat_n(0, if older { 4 } else { 5 }));
        word(bytes, 1);
        self.reference(bytes, SELECTION, PLANE_SELECTION_TYPE_GUID);
        bytes.extend_from_slice(&[0; 2]);
        word(bytes, 1);
        self.reference(bytes, 500, "2DF7DA30-A4E4-4260-AFD1-D9C7154CB44B");
        word(bytes, 0);
        word(bytes, 4);
        bytes.extend_from_slice(&[0; 26]);
        self.reference(bytes, 501, "5FBE538E-139B-46D4-BCAF-CC796D1E1F78");
        bytes.extend_from_slice(if older { &[1, 0] } else { &[1, 0, 0] });
        self.reference(bytes, 502, "6CCF41D5-40BE-48ED-A834-18F3EAED6C57");
        bytes.push(0);
        self.reference(bytes, self.owner, ITEM_TYPE_GUID);
    }

    fn read(&self, pairs: usize) -> Option<DesignComponentMirrorStep> {
        self.read_with_losses(pairs, &mut Vec::new())
    }

    fn read_with_losses(
        &self,
        pairs: usize,
        losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    ) -> Option<DesignComponentMirrorStep> {
        let bytes = self.bytes();
        let types = StreamTypes::from_iter([
            (ITEM, (self.item_type, 0)),
            (PLACEMENT, (PLACEMENT_TYPE_GUID, self.placement_version)),
            (SELECTION, (PLANE_SELECTION_TYPE_GUID, 1)),
            (IDENTITY, (IDENTITY_TYPE_GUID, 0)),
            (LOCATOR, (WIDE_PATH_LOCATOR_TYPE_GUID, 5)),
            (PATH, (TYPED_OCCURRENCE_PATH_TYPE_GUID, self.path_version)),
            (WRAPPER, (PATH_WRAPPER_TYPE_GUID, self.wrapper_version)),
        ]);
        let construction = DesignDerivedInstanceConstruction {
            reference: DesignDerivedInstanceReference::plain(ITEM),
            placements: Vec::new(),
            auxiliary_pairs: vec![
                DesignDerivedInstanceAuxiliaryPair {
                    auxiliary: DesignDerivedInstanceReference::plain(LOCATOR),
                    relation: DesignDerivedInstanceReference::plain(RELATION),
                };
                pairs
            ],
            repeated_references: Vec::new(),
            primary_reference: DesignDerivedInstanceReference::plain(RELATION),
            context_placement: DesignDerivedInstancePlacement::Identity { flag_offset: 0 },
            trailer_guid: "00000000-0000-0000-0000-000000000000"
                .to_owned()
                .try_into()
                .unwrap(),
            sources: Vec::new(),
            component_mirror: None,
        };
        let scope = DesignParameterScope::try_empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#0",
            DesignFeatureKind::DerivedInstance,
            SCOPE,
        )
        .unwrap();
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        step(
            &ctx,
            &bytes,
            &records,
            &scope,
            &types,
            &construction,
            losses,
        )
        .unwrap()
    }
}

fn keys(step: &DesignComponentMirrorStep) -> Vec<&str> {
    step.seed_path
        .iter()
        .map(cadmpeg_f3d_native::records::mesh::DesignOccurrenceKey::as_str)
        .collect()
}

#[test]
fn a_step_names_its_seed_and_the_plane_of_its_item_in_both_reference_forms() {
    for typed in [false, true] {
        let step = Mirror { typed, ..MIRROR }.read(1).unwrap();
        assert_eq!(keys(&step), [OUTER]);
        let plane = step.plane.unwrap();
        assert_eq!(u64::from(plane.selection_record_index), SELECTION);
        assert_eq!(plane.identity, Some(645));
        assert_eq!(plane.placement.rows(), PLANE);
    }
}

#[test]
fn an_empty_property_block_and_an_older_placement_name_the_plane() {
    for (properties, placement_version, read) in [
        (Some(0), 16, true),
        (None, 4, true),
        (Some(0), 4, true),
        (Some(1), 4, false),
        (None, 13, true),
        (None, 3, false),
    ] {
        let step = Mirror {
            typed: true,
            properties,
            placement_version,
            ..MIRROR
        }
        .read(1)
        .unwrap();
        let plane = step
            .plane
            .map(|plane| (plane.selection_record_index, plane.placement.rows()));
        let held = (u32::try_from(SELECTION).unwrap(), PLANE);
        assert_eq!(
            plane,
            read.then_some(held),
            "{properties:?} {placement_version}"
        );
    }
}

#[test]
fn an_identity_placement_states_the_model_frame() {
    let step = Mirror {
        matrix: None,
        ..MIRROR
    }
    .read(1)
    .unwrap();
    assert_eq!(
        step.plane.unwrap().placement,
        cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix::IDENTITY
    );
}

#[test]
fn a_nested_seed_keeps_its_containers_first() {
    let step = Mirror {
        keys: &[OUTER, INNER],
        ..MIRROR
    }
    .read(1)
    .unwrap();
    assert_eq!(keys(&step), [OUTER, INNER]);
}

#[test]
fn a_step_without_an_auxiliary_pair_names_no_seed() {
    let step = MIRROR.read(0).unwrap();
    assert!(step.seed_path.is_empty());
    assert!(step.plane.is_some());
}

#[test]
fn a_placement_of_another_owner_gives_no_plane() {
    let step = Mirror {
        owner: 399,
        ..MIRROR
    }
    .read(1)
    .unwrap();
    assert_eq!(keys(&step), [OUTER]);
    assert!(step.plane.is_none());
}

#[test]
fn an_item_of_another_type_makes_no_mirror_step() {
    assert!(Mirror {
        item_type: "8ACBA2E5-5A4C-4438-8351-276DE96E6982",
        ..MIRROR
    }
    .read(1)
    .is_none());
}

#[test]
fn a_path_of_another_type_version_names_no_seed() {
    for mirror in [
        Mirror {
            wrapper_version: 2,
            ..MIRROR
        },
        Mirror {
            path_version: 3,
            ..MIRROR
        },
    ] {
        assert!(mirror.read(1).unwrap().seed_path.is_empty());
    }
}

#[test]
fn a_seed_path_that_is_not_read_is_reported_with_its_record() {
    let mut losses = Vec::new();
    let step = Mirror {
        keys: &[],
        ..MIRROR
    }
    .read_with_losses(1, &mut losses)
    .unwrap();
    assert!(step.seed_path.is_empty());
    let [loss] = losses.as_slice() else {
        panic!("one loss, not {losses:?}")
    };
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::FeatureOccurrencePathUnresolved.kind()
    );
    assert!(loss.message.contains(&format!("path record {PATH} ")));
    assert!(loss.message.contains("design-parameter-scope#0"));
}
