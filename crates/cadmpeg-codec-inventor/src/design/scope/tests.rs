// SPDX-License-Identifier: Apache-2.0

use crate::test_support::located;
use crate::test_support::test_fixtures::push_utf16;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};

use super::{
    parse_model_root, parse_parameter_table, project_model_nodes, resolve_scopes, BrepSegmentName,
    BrepSegmentRole, ParameterScope, PmDcModelRoot, PmDcParameterTable, MODEL_ROOT_TYPE,
    PARAMETER_TABLE_TYPE,
};
use crate::pmdc::PmDcReference;
use crate::record_identity::RecordTypeId;

const DOCUMENT_SEGMENT: &str = "PmBRepSegment";
const FLAT_SEGMENT: &str = "MbBrepSegment";

fn push_u16(bytes: &mut Vec<u8>, value: u16) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

/// The model-root words ahead of its value list.
fn model_root_header() -> Vec<u8> {
    let mut bytes = Vec::new();
    push_u32(&mut bytes, 0);
    push_u16(&mut bytes, 2);
    push_u32(&mut bytes, 0x8000_0002);
    push_u32(&mut bytes, 0x40);
    bytes.extend_from_slice(&[0x11; 16]);
    push_utf16(&mut bytes, "Part");
    push_u16(&mut bytes, 2);
    push_u16(&mut bytes, 0x3000);
    push_u32(&mut bytes, 0);
    bytes
}

/// A model-root payload whose parameter table is the one-based `table`.
fn model_root_bytes(table: u32, repeat: u32, segment: &str) -> Vec<u8> {
    let mut bytes = model_root_header();
    for index in 0..15 {
        push_u32(
            &mut bytes,
            match index {
                3 => table,
                9 => repeat,
                12 => 1,
                _ => 0,
            },
        );
    }
    push_utf16(&mut bytes, segment);
    bytes.extend_from_slice(&1.0_f64.to_le_bytes());
    push_u32(&mut bytes, 0);
    bytes
}

/// A parameter-table payload with context `context` and one named member.
fn parameter_table_bytes(context: u32, member: u32, name: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_u32(&mut bytes, 0);
    push_u16(&mut bytes, 1);
    push_u32(&mut bytes, 0);
    push_u32(&mut bytes, 0x100);
    push_u32(&mut bytes, context);
    push_u16(&mut bytes, 2);
    push_u16(&mut bytes, 0x3000);
    push_u32(&mut bytes, 1);
    push_u32(&mut bytes, 1);
    push_u32(&mut bytes, 0);
    push_u32(&mut bytes, member);
    push_u16(&mut bytes, 6);
    push_u16(&mut bytes, 0x3000);
    push_u32(&mut bytes, 1);
    push_u32(&mut bytes, 0);
    push_u32(&mut bytes, 0);
    push_utf16(&mut bytes, name);
    push_u32(&mut bytes, member);
    bytes.extend_from_slice(&[0x5a; 6]);
    bytes
}

fn with_view<T>(bytes: &[u8], test: impl FnOnce(&DecodeContext<'_>, View<'_>) -> T) -> T {
    let arena = DecodeArena::new();
    let (ctx, view) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::service())
        .expect("synthetic payload fits policy");
    test(&ctx, view)
}

fn root(ordinal: u32, table: u32, segment: &str) -> PmDcModelRoot {
    let payload = with_view(&model_root_bytes(table, table, segment), |ctx, view| {
        parse_model_root(ctx, view, 19).expect("model root parses")
    });
    located(payload, MODEL_ROOT_TYPE, ordinal)
}

fn table(ordinal: u32, context: u32) -> PmDcParameterTable {
    let payload = with_view(
        &parameter_table_bytes(context, 0x8000_0010, "Thickness"),
        |ctx, view| parse_parameter_table(ctx, view, 19).expect("parameter table parses"),
    );
    located(payload, PARAMETER_TABLE_TYPE, ordinal)
}

fn segments() -> Vec<BrepSegmentName> {
    vec![
        BrepSegmentName {
            display_name: DOCUMENT_SEGMENT.into(),
            role: BrepSegmentRole::Document,
        },
        BrepSegmentName {
            display_name: FLAT_SEGMENT.into(),
            role: BrepSegmentRole::FlatPattern,
        },
    ]
}

#[test]
fn tables_take_the_scope_of_the_model_root_that_owns_them() {
    let roots = vec![
        root(0, 0x8000_0003, DOCUMENT_SEGMENT),
        root(10, 0x8000_000c, FLAT_SEGMENT),
    ];
    let tables = vec![table(2, 0x8000_0001), table(11, 0x8000_000b), table(20, 0)];
    let scopes = resolve_scopes(&roots, &tables, &segments()).expect("scopes resolve");
    let of = |context: u32, ordinal: u32, name: &str| {
        scopes.of(
            "segment",
            PmDcReference::from_packed(context),
            ordinal,
            name,
        )
    };
    assert_eq!(
        of(0x8000_0003, 15, "Thickness"),
        Some(&ParameterScope::Document)
    );
    let Some(ParameterScope::FlatPattern(owner)) = of(0x8000_000c, 15, "Thickness") else {
        panic!("flat-pattern table is owned by its model feature");
    };
    // A table with a null context, or a parameter the table does not list under
    // its own name and ordinal, has no established scope.
    assert_eq!(of(0x8000_0015, 15, "Thickness"), None);
    assert_eq!(of(0, 15, "Thickness"), None);
    assert_eq!(of(0x8000_0003, 15, "BendRadius"), None);
    assert_eq!(of(0x8000_0003, 16, "Thickness"), None);

    // The flat-pattern root projects the native feature that owns its table,
    // after the document features.
    with_view(&[], |ctx, _| {
        let features = project_model_nodes(ctx, &roots, &segments(), 7).expect("features project");
        assert_eq!(features.len(), 1);
        assert_eq!(features[0].ordinal, 7);
        assert_eq!(&features[0].id, owner);
        assert_eq!(features[0].record, "inventor:pmdc:model-root#segment-10");
        assert!(matches!(
            features[0].kind,
            crate::feature::node::NodeKind::FlatPattern
        ));
        assert_eq!(
            features[0].native(&crate::feature::operation::Operations::new()),
            None
        );
    });

    // Two document roots in one segment establish no scope and no feature.
    let ambiguous = vec![
        root(0, 0x8000_0003, DOCUMENT_SEGMENT),
        root(5, 0x8000_0003, DOCUMENT_SEGMENT),
        root(10, 0x8000_000c, FLAT_SEGMENT),
    ];
    let scopes = resolve_scopes(&ambiguous, &tables, &segments()).expect("scopes resolve");
    assert_eq!(
        scopes.of(
            "segment",
            PmDcReference::from_packed(0x8000_0003),
            15,
            "Thickness"
        ),
        None
    );
    with_view(&[], |ctx, _| {
        assert!(project_model_nodes(ctx, &ambiguous, &segments(), 7)
            .expect("features project")
            .is_empty());
    });
}

#[test]
fn assembly_table_nodes_name_the_browser_root_as_their_owner() {
    use super::{resolve_assembly_scopes, ParameterScopes};
    use crate::design::ASSEMBLY_ROOT_TYPE;
    use crate::record_identity::RecordIdentity;

    let root = |ordinal: u32| RecordIdentity {
        segment_token: cadmpeg_ir::identity_key!("segment"),
        record_ordinal: ordinal,
        type_id: RecordTypeId::from_bytes(ASSEMBLY_ROOT_TYPE),
    };
    // The table at ordinal 5 whose context is the one-based reference 1, so
    // the browser root at ordinal 0; its name map lists the parameter at
    // ordinal 15 under the name "Thickness".
    let tables = vec![table(5, 1)];
    let context = PmDcReference::new(6, true).expect("table reference");
    let mut scopes = ParameterScopes::default();
    resolve_assembly_scopes(&[root(0)], &tables, &mut scopes);
    assert_eq!(
        scopes.of("segment", context, 15, "Thickness"),
        Some(&ParameterScope::Document)
    );
    assert!(scopes.of("segment", context, 15, "Other").is_none());
    assert!(scopes.of("segment", context, 16, "Thickness").is_none());
    // No browser root: no table resolves.
    let mut scopes = ParameterScopes::default();
    resolve_assembly_scopes(&[], &tables, &mut scopes);
    assert!(scopes.of("segment", context, 15, "Thickness").is_none());
    // Two browser roots in one segment: no table resolves.
    let mut scopes = ParameterScopes::default();
    resolve_assembly_scopes(&[root(0), root(1)], &tables, &mut scopes);
    assert!(scopes.of("segment", context, 15, "Thickness").is_none());
    // A table whose context names no browser root resolves no owner.
    let mut scopes = ParameterScopes::default();
    resolve_assembly_scopes(&[root(0)], &[table(5, 2)], &mut scopes);
    assert!(scopes.of("segment", context, 15, "Thickness").is_none());
}
