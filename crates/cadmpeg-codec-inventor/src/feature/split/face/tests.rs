// SPDX-License-Identifier: Apache-2.0
use crate::feature::operation::{Operation, SplitFaceTool};
use crate::feature::split::tests::property_by_index;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use crate::test_support::split::{face_fixture as fixture, face_item, set_kind, set_slot};

use crate::{
    feature::{
        history::{History, HistoryNodeKind, HistoryPlacement},
        split,
        tests::{reference, reference_list},
        work_plane::tests::work_plane,
        PmDcFeature, PmDcFeatureEnumFamily, PmDcFeatureProperty, PmDcFeaturePropertyKind,
        PmDcFeatureReferenceFamily, ProjectionIndex,
    },
    pmdc::PmDcReferenceList,
    record_identity::{Located, RecordTypeId},
};

#[test]
fn face_split_preserves_both_controls_and_uses_the_input_body_as_result() {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    for (version, side) in [19, 16, 23, 31]
        .into_iter()
        .flat_map(|version| [false, true].map(|side| (version, side)))
    {
        let (source, properties) = fixture(side);
        let mut payload = (*source).clone();
        payload.save_version_major = version;
        let source = Located::new(
            payload,
            source.identity.type_id.clone(),
            source.identity.segment_token.clone(),
            source.identity.record_ordinal,
        );
        let plane = work_plane(42, [0.0, 0.0, 1.5], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let plane_id = crate::feature::history_feature_id(&plane.identity).expect("plane id");
        let index = ProjectionIndex {
            properties: properties
                .iter()
                .map(|p| {
                    (
                        (p.identity.segment_token.as_str(), p.identity.record_ordinal),
                        Some(p),
                    )
                })
                .collect(),
            work_planes: [((plane.identity.segment_token.as_str(), 42), Some(&plane))]
                .into_iter()
                .collect(),
            ..ProjectionIndex::default()
        };
        let placement = |ordinal, kind| HistoryPlacement {
            ordinal,
            kind,
            below_end_of_part: false,
            model_history: true,
            model_root: 0,
            holder: crate::feature::history::WorkGeometryHolder::User,
        };
        let history = History {
            placements: [
                (42, placement(0, HistoryNodeKind::WorkPlane)),
                (30, placement(1, HistoryNodeKind::Feature)),
            ]
            .into_iter()
            .collect(),
            ..History::default()
        };
        let mut losses = Vec::new();
        let result = split::project(&ctx, &source, None, &index, &history, &mut losses)
            .expect("projection")
            .expect("feature");
        let operations = index.operations.borrow();
        let Operation::SplitFace {
            targets,
            tool: SplitFaceTool::Plane { plane },
        } = operations.get(&source.id()).expect("split face")
        else {
            panic!("split face")
        };
        assert_eq!(targets, &properties[11].id());
        assert_eq!(plane, &plane_id);
        assert!(
            matches!(properties[4].kind, PmDcFeaturePropertyKind::Boolean { value, .. } if value == side)
        );
        assert_eq!(result.native_ref, properties[5].id());
        assert_eq!(
            result
                .bodies
                .iter()
                .map(cadmpeg_core::text::NonBlankString::as_str)
                .collect::<Vec<_>>(),
            vec![properties[7].id()]
        );
        let assumed = version != 19;
        assert_eq!(losses.len(), if assumed { 2 } else { 1 });
        if assumed {
            assert_eq!(
                losses[0].code,
                crate::loss::InventorLossCode::FeatureSplitFaceControlsAssumed
                    .note("test")
                    .code
            );
        }
        assert_eq!(
            losses[usize::from(assumed)].code,
            crate::loss::InventorLossCode::FeatureSplitFaceSelectionNative
                .note("test")
                .code
        );
    }
}

#[test]
fn face_split_reads_several_items_and_charges_the_count() {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let (source, properties) = several_face_items(&[9]);
    let plane = work_plane(42, [0.0, 0.0, 1.5], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let index = ProjectionIndex {
        properties: properties
            .iter()
            .map(|p| {
                (
                    (p.identity.segment_token.as_str(), p.identity.record_ordinal),
                    Some(p),
                )
            })
            .collect(),
        work_planes: [((plane.identity.segment_token.as_str(), 42), Some(&plane))]
            .into_iter()
            .collect(),
        ..ProjectionIndex::default()
    };
    let placement = |ordinal, kind| HistoryPlacement {
        ordinal,
        kind,
        below_end_of_part: false,
        model_history: true,
        model_root: 0,
        holder: crate::feature::history::WorkGeometryHolder::User,
    };
    let history = History {
        placements: [
            (42, placement(0, HistoryNodeKind::WorkPlane)),
            (30, placement(1, HistoryNodeKind::Feature)),
        ]
        .into_iter()
        .collect(),
        ..History::default()
    };
    let mut losses = Vec::new();
    split::project(&ctx, &source, None, &index, &history, &mut losses)
        .expect("projection")
        .expect("feature");
    assert_eq!(
        losses
            .iter()
            .map(|loss| loss.code.local_code())
            .collect::<Vec<_>>(),
        [
            "feature.split-face-count-assumed",
            "feature.split-face-selection-native"
        ]
    );
}

/// The face fixture with a second face item that lists `selectors`.
fn several_face_items(selectors: &[u32]) -> (PmDcFeature, Vec<PmDcFeatureProperty>) {
    let (source, mut properties) = fixture(false);
    let mut second = crate::feature::tests::test_property(75, face_item(selectors));
    second.identity.type_id = RecordTypeId::from_bytes(crate::feature::FACE_ITEM_TYPE);
    properties.push(second);
    set_kind(
        &mut properties,
        11,
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::FaceCollection,
            items: reference_list(&[74, 76]),
        },
    );
    (source, properties)
}

fn admit(
    source: &PmDcFeature,
    properties: &[PmDcFeatureProperty],
) -> Result<Operation, split::NativeReason> {
    split::noted(
        source,
        property_by_index(properties),
        |_| Some(crate::feature::history_feature_id(&source.identity).expect("synthetic plane")),
        |_| None,
    )
}

fn sketch_face_fixture() -> (
    PmDcFeature,
    Vec<PmDcFeatureProperty>,
    crate::feature::PmDcFeatureLabel,
    crate::sketch::PmDcSketch,
    crate::sketch::PmDcSketchEntity,
    crate::feature::PmDcEntityStyleLink,
    crate::sketch::read::ReadSketch,
    crate::sketch::read::ReadEntity,
    crate::feature::PmDcKernelEntityLink,
    crate::feature::profile::ProfileBody,
) {
    use crate::feature::profile::{EdgeName, ProfileBody, ProfileEdge, ProfileWire};
    use crate::feature::tests::test_property;
    use crate::feature::{
        PmDcEntityStyleLinkPayload, PmDcFeatureLabelPayload, PmDcFeatureLabelPayloadWire,
        PmDcKernelEntityLinkPayload, PmDcLinkedHeader, ENTITY_STYLE_LINK_TYPE,
        KERNEL_ENTITY_LINK_TYPE,
    };
    use crate::pmdc::PmDcContentHeader;
    use crate::sketch::read::{ReadCurve, ReadEntity, ReadSketch, SketchAxes};
    use crate::sketch::{PmDcSketchEntity, PmDcSketchPayload};
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_ir::design::ids::{FeatureId, SketchId};
    use cadmpeg_ir::design::ops::sketch::PlanarCurve;
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_ir::units::FinitePoint2;

    let (mut source, mut properties) = fixture(false);
    set_kind(
        &mut properties,
        2,
        PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::Auxiliary,
            type_value: 4,
            value: 1,
        },
    );
    set_slot(&mut source, 5, reference(0));
    set_kind(
        &mut properties,
        3,
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::BoundaryPatch,
            items: reference_list(&[75]),
        },
    );
    let mut selection = test_property(
        74,
        PmDcFeaturePropertyKind::ProfileSelection {
            entity_link: reference(81),
            value: 0,
        },
    );
    selection.identity.type_id = RecordTypeId::from_bytes(crate::feature::PROFILE_SELECTION_TYPE);
    properties.push(selection);

    let token = source.identity.segment_token.clone();
    let sketch_ordinal = 20;
    let raw_entity_ordinal = 25;
    let body_ordinal = 90;
    let link_ordinal = 80;
    let sketch_record = Located::new(
        PmDcSketchPayload {
            save_version_major: 25,
            header: PmDcContentHeader {
                flags: 0,
                flags_extension: None,
                context: reference(0),
                next: reference(0),
                header_value: 0,
                header_id: 0,
                source_index: 1,
                stamps: Vec::new(),
            },
            state: 0,
            count_value: 0,
            entities: PmDcReferenceList::new(8, None, Vec::new()).expect("empty entity list"),
            transform: reference(0),
            direction: reference(0),
            values: [0; 2],
            auxiliary: None,
        },
        RecordTypeId::try_from("114d8790d011f8d10008cabc0663dc09".to_owned()).expect("sketch GUID"),
        token.clone(),
        sketch_ordinal,
    );
    let raw_entity: PmDcSketchEntity = json::from_value(cadmpeg_core::json!({
        "id": format!("inventor:pmdc:sketch-entity#{}-{raw_entity_ordinal}", token.as_str()),
        "type_id": "3bdf52ced011d0d20008ccbc0663dc09",
        "segment_token": token.as_str(),
        "record_ordinal": raw_entity_ordinal,
        "save_version_major": 25,
        "header": {
            "header_value": 0,
            "header_id": 0,
            "flags": 0,
            "source_index": 0,
            "next": {"index": 0, "qualified": false},
            "context": {"index": 0, "qualified": false},
        },
        "entity_flags": 0,
        "sketch": {"index": sketch_ordinal + 1, "qualified": true},
        "kind": {
            "form": "line",
            "points": {"marker": 2, "metadata": null, "references": []},
            "auxiliary": [],
            "origin": [0.0, 0.0],
            "direction": [1.0, 0.0],
        },
    }))
    .expect("raw sketch entity");
    let entity_style_link = Located::new(
        PmDcEntityStyleLinkPayload {
            save_version_major: 25,
            header: PmDcLinkedHeader {
                header_value: 0,
                header_id: 0,
                values: [0; 2],
                flags_extension: None,
                owner: reference(raw_entity_ordinal + 1),
                parent: reference(0),
                next: reference(0),
            },
            value: 0,
            associative_id: 7,
            entity_type: 2,
        },
        RecordTypeId::from_bytes(ENTITY_STYLE_LINK_TYPE),
        token.clone(),
        26,
    );
    let label = Located::new(
        PmDcFeatureLabelPayload::try_from(PmDcFeatureLabelPayloadWire {
            save_version_major: 25,
            header: PmDcLinkedHeader {
                header_value: 0,
                header_id: 0,
                values: [0; 2],
                flags_extension: None,
                owner: reference(source.identity.record_ordinal + 1),
                parent: reference(0),
                next: reference(0),
            },
            index: 100,
            class_id: super::super::CLASS_ID.into(),
            name: "Split1".into(),
            name_units: None,
            participants: reference_list(&[sketch_ordinal + 1]),
        })
        .expect("valid label"),
        RecordTypeId::from_bytes(crate::feature::FEATURE_LABEL_TYPE),
        token.clone(),
        100,
    );
    let axes = SketchAxes::new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .expect("sketch axes");
    let sketch_id = SketchId::mint(format!(
        "inventor:design:sketch#{}-{sketch_ordinal}",
        token.as_str()
    ))
    .expect("sketch id");
    let neutral_sketch = ReadSketch {
        id: sketch_id.clone(),
        owner: FeatureId::mint("test:design:feature#sketch").expect("owner"),
        name: None,
        frame: cadmpeg_ir::design::construction::FrameValue::from_normal_and_u_axis(
            axes.origin,
            axes.normal,
            axes.u_axis,
        ),
        axes,
        profiles: Vec::new(),
        native_ref: None,
    };
    let entity = ReadEntity {
        id: crate::sketch::entity_id(&raw_entity).expect("entity id"),
        sketch: sketch_id,
        curve: ReadCurve::geometric(PlanarCurve::Line {
            start: FinitePoint2::new(Point2::new(0.0, 0.0)).expect("start"),
            end: FinitePoint2::new(Point2::new(10.0, 0.0)).expect("end"),
        }),
        construction: false,
        native_ref: Some(raw_entity.id()),
        endpoint_refs: Vec::new(),
    };
    let link = Located::new(
        PmDcKernelEntityLinkPayload {
            save_version_major: 25,
            header_value: 0,
            header_id: 0,
            selection_source: 0,
            state: 4,
            body: reference(body_ordinal + 1),
            entity_id: 500,
            entity_type: 43,
        },
        RecordTypeId::from_bytes(KERNEL_ENTITY_LINK_TYPE),
        token.clone(),
        link_ordinal,
    );
    let body = ProfileBody {
        segment_token: token,
        record_ordinal: body_ordinal,
        wires: vec![ProfileWire {
            key: 500,
            edges: vec![ProfileEdge {
                name: Some(EdgeName {
                    naming_type: 43,
                    associative_id: 7,
                }),
                start: Point3::new(0.0, 0.0, 0.0),
                end: Point3::new(10.0, 0.0, 0.0),
                middle: Some(Point3::new(5.0, 0.0, 0.0)),
                spline: None,
            }],
        }],
    };
    (
        source,
        properties,
        label,
        sketch_record,
        raw_entity,
        entity_style_link,
        neutral_sketch,
        entity,
        link,
        body,
    )
}

#[test]
fn sketch_face_split_resolves_its_profile_wire_curves_and_keeps_result_body() {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let (
        source,
        properties,
        label,
        sketch_record,
        raw_entity,
        entity_style_link,
        neutral_sketch,
        entity,
        link,
        body,
    ) = sketch_face_fixture();
    let token = source.identity.segment_token.as_str();
    let entities = [entity.clone()];
    let raw_entities = [raw_entity];
    let style_links = [entity_style_link];
    let links = [link];
    let bodies = [body];
    let profiles = crate::feature::profile::ProfileIndex::new(
        &bodies,
        &links,
        &style_links,
        &raw_entities,
        &entities,
    );

    let sketch_record_id = sketch_record.id();
    let index = ProjectionIndex {
        properties: properties
            .iter()
            .map(|p| {
                (
                    (p.identity.segment_token.as_str(), p.identity.record_ordinal),
                    Some(p),
                )
            })
            .collect(),
        sketches: [((token, 20), Some(&sketch_record))].into_iter().collect(),
        sketch_ids: [(sketch_record_id.as_str(), neutral_sketch.id.clone())]
            .into_iter()
            .collect(),
        sketches_by_id: [(neutral_sketch.id.as_str(), &neutral_sketch)]
            .into_iter()
            .collect(),
        profiles,
        ..ProjectionIndex::default()
    };
    let placement = |ordinal, kind| HistoryPlacement {
        ordinal,
        kind,
        below_end_of_part: false,
        model_history: true,
        model_root: 0,
        holder: crate::feature::history::WorkGeometryHolder::User,
    };
    let history = History {
        placements: [
            (20, placement(0, HistoryNodeKind::Sketch)),
            (30, placement(1, HistoryNodeKind::Feature)),
        ]
        .into_iter()
        .collect(),
        ..History::default()
    };
    let mut losses = Vec::new();
    let result = split::project(&ctx, &source, Some(&label), &index, &history, &mut losses)
        .expect("projection")
        .expect("feature");
    let operations = index.operations.borrow();
    let Operation::SplitFace {
        targets,
        tool: SplitFaceTool::Sketch { native, curves },
    } = operations.get(&source.id()).expect("split face")
    else {
        panic!("sketch split face")
    };
    assert_eq!(targets, &properties[11].id());
    assert_eq!(native, &properties[3].id());
    assert_eq!(curves, &[entity.id]);
    assert_eq!(result.native_ref, properties[5].id());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::InventorLossCode::FeatureSplitFaceSelectionNative
            .note("test")
            .code
    );

    // Unresolved sketch history or missing label retains the feature natively.
    let mut losses = Vec::new();
    assert!(split::project(&ctx, &source, None, &index, &history, &mut losses).is_none());
    assert_eq!(
        losses[0].code,
        crate::loss::InventorLossCode::FeatureSplitModeTwoNative
            .note("test")
            .code
    );
    let mut losses = Vec::new();
    assert!(split::project(
        &ctx,
        &source,
        Some(&label),
        &index,
        &History::default(),
        &mut losses
    )
    .is_none());
    assert_eq!(
        losses[0].code,
        crate::loss::InventorLossCode::FeatureSplitModeTwoNative
            .note("test")
            .code
    );
}

/// The sketch face fixture turned into a solid split (mode 3) or a body trim
/// (mode 1).
fn sketch_body_split(mode: u16, results: &[u32]) -> (PmDcFeature, Vec<PmDcFeatureProperty>) {
    let (mut source, mut properties, ..) = sketch_face_fixture();
    set_kind(
        &mut properties,
        0,
        PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::Auxiliary,
            type_value: 3,
            value: mode,
        },
    );
    set_slot(&mut source, 2, reference(0));
    if mode == 3 {
        set_slot(&mut source, 9, reference(68));
        set_kind(
            &mut properties,
            6,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::ObjectCollection,
                items: reference_list(results),
            },
        );
    } else {
        set_kind(
            &mut properties,
            7,
            PmDcFeaturePropertyKind::SurfaceBody {
                body: crate::pmdc::PmDcReference::new(1, false).expect("metadata reference"),
            },
        );
    }
    (source, properties)
}

fn admit_sketch(
    source: &PmDcFeature,
    properties: &[PmDcFeatureProperty],
) -> Result<Operation, split::NativeReason> {
    split::noted(
        source,
        |index| {
            properties
                .iter()
                .find(|p| p.identity.record_ordinal + 1 == index)
        },
        |_| None,
        |_| {
            Some(vec![cadmpeg_ir::design::ids::SketchEntityId::mint(
                "test:design:sketch-entity#c",
            )
            .expect("curve")])
        },
    )
}

fn sketch_split_losses(source: &PmDcFeature, properties: &[PmDcFeatureProperty]) -> Vec<String> {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let (_, _, label, sketch_record, raw_entity, style_link, neutral, entity, link, body) =
        sketch_face_fixture();
    let token = source.identity.segment_token.as_str();
    let entities = [entity];
    let raw_entities = [raw_entity];
    let style_links = [style_link];
    let links = [link];
    let bodies = [body];
    let sketch_record_id = sketch_record.id();
    let index = ProjectionIndex {
        properties: properties
            .iter()
            .map(|p| {
                (
                    (p.identity.segment_token.as_str(), p.identity.record_ordinal),
                    Some(p),
                )
            })
            .collect(),
        sketches: [((token, 20), Some(&sketch_record))].into_iter().collect(),
        sketch_ids: [(sketch_record_id.as_str(), neutral.id.clone())]
            .into_iter()
            .collect(),
        sketches_by_id: [(neutral.id.as_str(), &neutral)].into_iter().collect(),
        profiles: crate::feature::profile::ProfileIndex::new(
            &bodies,
            &links,
            &style_links,
            &raw_entities,
            &entities,
        ),
        ..ProjectionIndex::default()
    };
    let placement = |ordinal, kind| HistoryPlacement {
        ordinal,
        kind,
        below_end_of_part: false,
        model_history: true,
        model_root: 0,
        holder: crate::feature::history::WorkGeometryHolder::User,
    };
    let history = History {
        placements: [
            (20, placement(0, HistoryNodeKind::Sketch)),
            (30, placement(1, HistoryNodeKind::Feature)),
        ]
        .into_iter()
        .collect(),
        ..History::default()
    };
    let mut losses = Vec::new();
    split::project(&ctx, source, Some(&label), &index, &history, &mut losses)
        .expect("projection")
        .expect("feature");
    losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .collect()
}

#[test]
fn solid_split_reads_a_sketch_tool_and_more_than_two_results() {
    let (source, properties) = sketch_body_split(3, &[70, 71]);
    assert!(matches!(
        admit_sketch(&source, &properties),
        Ok(Operation::SplitBody {
            tool: crate::feature::operation::SplitTool::Sketch { .. },
            ..
        })
    ));
    assert_eq!(
        sketch_split_losses(&source, &properties),
        ["feature.split-sketch-tool-assumed"]
    );
    let (source, properties) = sketch_body_split(3, &[69, 70, 71]);
    assert_eq!(
        sketch_split_losses(&source, &properties),
        [
            "feature.split-sketch-tool-assumed",
            "feature.split-result-count-assumed"
        ]
    );
    for results in [&[70][..], &[70, 71, 70]] {
        let (source, properties) = sketch_body_split(3, results);
        assert!(admit_sketch(&source, &properties).is_err(), "{results:?}");
    }
    // A sketch tool beside a work plane or a surface is refused.
    for slot in [5, 8] {
        for stored in [
            reference(70),
            crate::pmdc::PmDcReference::new(0, true).expect("qualified null"),
        ] {
            let (mut source, properties) = sketch_body_split(3, &[70, 71]);
            set_slot(&mut source, slot, stored);
            assert!(admit_sketch(&source, &properties).is_err(), "slot {slot}");
        }
    }
    // Sketch curves that do not resolve keep the record native.
    let (source, properties) = sketch_body_split(3, &[70, 71]);
    assert!(admit(&source, &properties).is_err());
}

#[test]
fn body_trim_reads_a_sketch_tool_and_keeps_its_side_native() {
    let (source, properties) = sketch_body_split(1, &[]);
    assert!(matches!(
        admit_sketch(&source, &properties),
        Ok(Operation::TrimAtSketch {
            keep: crate::feature::operation::TrimSide::Unread,
            ..
        })
    ));
    assert_eq!(
        sketch_split_losses(&source, &properties),
        [
            "feature.split-sketch-tool-assumed",
            "feature.split-trim-side-native"
        ]
    );
    for slot in 0..10 {
        let (mut source, properties) = sketch_body_split(1, &[]);
        let stored = source.properties.references()[slot];
        let other = if stored.index() == 0 { 70 } else { 0 };
        set_slot(&mut source, slot, reference(other));
        assert!(admit_sketch(&source, &properties).is_err(), "slot {slot}");
        set_slot(
            &mut source,
            slot,
            crate::pmdc::PmDcReference::new(stored.index(), !stored.qualified())
                .expect("reference"),
        );
        assert!(
            admit_sketch(&source, &properties).is_err(),
            "qualifier {slot}"
        );
    }
    // Sketch curves that do not resolve keep the record native.
    let (source, properties) = sketch_body_split(1, &[]);
    assert!(admit(&source, &properties).is_err());
}
