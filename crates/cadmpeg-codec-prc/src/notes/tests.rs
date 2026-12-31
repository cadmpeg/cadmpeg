// SPDX-License-Identifier: Apache-2.0
//! Markup and leader lowering from typed model records.

#![allow(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::unreachable,
    reason = "Fixtures count with small constants."
)]

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{ShellId, SurfaceId};
use cadmpeg_ir::pmi::{PmiDefinition, PmiTarget};
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::topology::{Face, FaceLoops, Sense};
use cadmpeg_ir::views::SavedView;

use super::*;
use crate::model::common::{
    prc_type, AdditionalTargetData, ContentPrcBase, ContentPrcRefBase, GraphicsContent,
    MarkupLinkedItem, PrcBaseWithGraphics, ReferenceData, ReferenceOnPrcBase, ReferenceOnTopology,
    SurfacePlane,
};
use crate::model::tess::{ContentBaseTessData, FileStructureTessellation, TessMarkup};
use crate::model::tree::AnnotationEntity;
use crate::model::tree::{FileStructureTree, Leader, Markup, MarkupData, PartDefinition, View};
use crate::model::PrcFileStructure;
use crate::product::ProductTree;

const MATRIX: u32 = 0x0800_0000;
const EXTRA: u32 = 0x0400_0000;
const TRIANGLES: u32 = 2;
const TEXT: u32 = 14;
const FACE_VIEW: u32 = 6;

fn extra(entity: u32, inner: u32) -> u32 {
    EXTRA | (entity << 21) | inner
}

fn base(name: &str, unique_id: u32) -> PrcBaseWithGraphics {
    PrcBaseWithGraphics {
        ref_base: ContentPrcRefBase {
            base: ContentPrcBase {
                name: name.to_owned(),
                ..ContentPrcBase::default()
            },
            unique_id,
            ..ContentPrcRefBase::default()
        },
        same_graphics: false,
        graphics: GraphicsContent::default(),
    }
}

fn reference(target_type: u32, unique_id: u32) -> ReferenceOnPrcBase {
    ReferenceOnPrcBase {
        target_type,
        file_structure_uuid: None,
        unique_id,
    }
}

/// A drawing of one stroke, one triangle, and one text run per token. Each run
/// is placed by a block with no inner codes, which some producers write.
fn drawing(tokens: &[&str]) -> TessMarkup {
    let mut codes = vec![0, 6, extra(TRIANGLES, 0), 9];
    let mut coordinates = vec![
        0.0, 0.0, 0.0, 10.0, 0.0, 0.0, // stroke
        0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, // triangle
    ];
    for index in 0..tokens.len() {
        let x = 20.0 * index as f64;
        codes.extend([MATRIX, 16]);
        coordinates.extend([
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, x, 2.0, 3.0, 1.0,
        ]);
        codes.extend([extra(TEXT, 1), 2, index as u32]);
        coordinates.extend([5.0, 3.0]);
        codes.extend([MATRIX, 0]);
    }
    TessMarkup {
        base: ContentBaseTessData {
            is_calculated: false,
            coordinates,
        },
        codes,
        text_strings: tokens.iter().map(|t| (*t).to_owned()).collect(),
        label: String::new(),
        behavior: 0,
    }
}

fn markup(unique_id: u32, kind: u32, subtype: u32, tessellation: u32) -> Markup {
    Markup {
        base: base("M", unique_id),
        kind,
        subtype,
        linked_items: Vec::new(),
        leaders: Vec::new(),
        biased_index_tessellation: tessellation,
        user_data_bits: 0,
    }
}

fn lower(data: MarkupData, drawings: Vec<TessMarkup>) -> (CadIr, Vec<LossNote>) {
    lower_into(CadIr::empty(), data, drawings)
}

fn lower_into(ir: CadIr, data: MarkupData, drawings: Vec<TessMarkup>) -> (CadIr, Vec<LossNote>) {
    lower_views_into(ir, data, Vec::new(), drawings)
}

fn lower_views_into(
    mut ir: CadIr,
    data: MarkupData,
    views: Vec<View>,
    drawings: Vec<TessMarkup>,
) -> (CadIr, Vec<LossNote>) {
    let tree = FileStructureTree {
        parts: vec![PartDefinition {
            markups: data,
            views,
            ..PartDefinition::default()
        }],
        ..FileStructureTree::default()
    };
    let model = PrcStreamModel {
        file_structures: vec![PrcFileStructure {
            tree: Some(tree),
            tessellation: Some(FileStructureTessellation {
                items: drawings.into_iter().map(TessItem::Markup).collect(),
                ..FileStructureTessellation::default()
            }),
            ..PrcFileStructure::default()
        }],
        ..PrcStreamModel::default()
    };
    let arena = DecodeArena::new();
    let ctx =
        DecodeContext::for_loaded_input(&arena, &DecodePolicy::default(), 0).expect("context");
    let mut losses = Vec::new();
    let tree = ProductTree {
        unit_mm: 1.0,
        ..ProductTree::default()
    };
    lower_notes(&ctx, 0, &model, &tree, &mut ir, &mut losses).expect("lower");
    (ir, losses)
}

fn presentation<'a>(ir: &'a CadIr, text: &str) -> &'a PmiAnnotation {
    ir.model
        .pmi
        .iter()
        .find(|a| {
            matches!(&a.definition, PmiDefinition::Presentation(p) if p.text.as_deref() == Some(text))
        })
        .expect("presentation")
}

#[test]
fn a_face_link_counts_context_and_body_from_one_and_the_face_from_zero() {
    let face = |context, body, index| {
        let id = crate::ids::face_id(0, 0, context, body, index).expect("face id");
        Face::new(
            id,
            ShellId::mint("prc:model:shell#s").expect("shell id"),
            SurfaceId::mint("prc:model:surface#s").expect("surface id"),
            Sense::Forward,
            FaceLoops::unspecified(Vec::new()),
        )
    };
    let mut ir = CadIr::empty();
    // The named face, and the one that the indices read from zero would name.
    ir.geometry.faces = vec![face(0, 1, 1), face(1, 2, 1)];
    let named = ir.geometry.faces[0].id.clone();
    let link = |unique_id, context, body| MarkupLinkedItem {
        base: base("L", unique_id),
        biased_index_local_coordinate_system: 0,
        reference: Some(ReferenceData::Topology(ReferenceOnTopology {
            target_type: prc_type::TOPO_FACE,
            target: Some(AdditionalTargetData {
                file_structure_uuid: None,
                topo_context_index: context,
                body_index: body,
                indices: vec![1],
            }),
        })),
        extended_reference: None,
        markup_follows_target: false,
        leader_follows_target: false,
        user_data_bits: 0,
    };
    let mut note = markup(1, 1, 0, 1);
    note.linked_items = vec![
        reference(prc_type::MISC_MARKUP_LINKED_ITEM, 40),
        reference(prc_type::MISC_MARKUP_LINKED_ITEM, 41),
    ];
    let data = MarkupData {
        linked_items: vec![link(40, 1, 2), link(41, 0, 0)],
        markups: vec![note],
        ..MarkupData::default()
    };
    let (ir, losses) = lower_into(ir, data, vec![drawing(&["N"])]);
    let targets = &ir.model.pmi[0].targets;
    assert_eq!(targets.len(), 2);
    assert_eq!(targets[0].entity, PmiTarget::Face { face: named });
    assert!(losses
        .iter()
        .any(|note| PrcLossCode::MarkupFaceOrderAssumed.matches(note)));
    assert!(matches!(targets[1].entity, PmiTarget::Unresolved { .. }));
    assert!(losses
        .iter()
        .any(|note| PrcLossCode::MarkupLinkUnresolved.matches(note)));
}

#[test]
fn a_frame_links_its_datum_and_keeps_the_drawing() {
    let mut datum = markup(30, 7, 1, 1);
    datum.leaders = vec![reference(prc_type::MKP_LEADER, 20)];
    datum.linked_items = vec![reference(prc_type::MISC_MARKUP_LINKED_ITEM, 10)];
    let data = MarkupData {
        linked_items: vec![MarkupLinkedItem {
            base: base("", 10),
            biased_index_local_coordinate_system: 0,
            reference: Some(ReferenceData::PrcBase(reference(prc_type::RI_PLANE, 99))),
            extended_reference: None,
            markup_follows_target: true,
            leader_follows_target: false,
            user_data_bits: 0,
        }],
        leaders: vec![Leader {
            base: base("", 20),
            first_linked_item: None,
            second_linked_item: None,
            biased_index_tessellation: 3,
            user_data_bits: 0,
        }],
        markups: vec![datum, markup(31, 9, 1, 2)],
        annotation_entities: Vec::new(),
    };
    let (ir, losses) = lower(
        data,
        vec![
            drawing(&["A"]),
            drawing(&["⟂", "⌀", "0.05", "Ⓜ", "A", "⌖", "0.1", "A"]),
            drawing(&[]),
        ],
    );

    let datum = presentation(&ir, "A");
    assert!(datum
        .targets
        .iter()
        .any(|t| matches!(t.entity, PmiTarget::Unresolved { .. })));
    let PmiDefinition::Presentation(shown) = &datum.definition else {
        unreachable!()
    };
    // The markup stroke and the leader stroke.
    assert_eq!(shown.curves.len(), 2);
    assert_eq!(shown.semantics.len(), 1);
    assert!(ir.model.tessellations.iter().any(
        |t| matches!(&t.of, Meshed::Presentation { presentation } if *presentation == datum.id)
    ));

    let frame = presentation(&ir, "⟂ ⌀ 0.05 Ⓜ A ⌖ 0.1 A");
    let PmiDefinition::Presentation(shown) = &frame.definition else {
        unreachable!()
    };
    let tolerance = ir
        .model
        .pmi
        .iter()
        .find(|a| Some(&a.id) == shown.semantics.first())
        .expect("tolerance");
    let PmiDefinition::GeometricTolerance {
        datum_system,
        zones,
        modifiers,
        ..
    } = &tolerance.definition
    else {
        panic!("not a geometric tolerance")
    };
    assert!(datum_system.is_some());
    assert_eq!((zones.len(), modifiers.len()), (1, 1));
    for code in [
        PrcLossCode::MarkupLinkUnresolved,
        PrcLossCode::MarkupFollowStateOmitted,
        PrcLossCode::MarkupValueUnitUnstated,
    ] {
        assert!(losses.iter().any(|note| code.matches(note)));
    }
    // The hand-built model holds no product structure.
    let mut ir = ir;
    ir.finalize();
    let report = cadmpeg_check::validate::validate_neutral(&ir).expect("check");
    assert!(
        report
            .findings
            .iter()
            .all(|finding| finding.rule.as_str() == "products.document-states-no-root-definition"),
        "{:?}",
        report.findings
    );
}

#[test]
fn a_view_shows_a_markup_as_the_graphics_of_its_linked_item_state() {
    for (bits, shown) in [(0x0001, true), (0x0000, false)] {
        let mut link = MarkupLinkedItem {
            base: base("", 10),
            biased_index_local_coordinate_system: 0,
            reference: Some(ReferenceData::PrcBase(reference(prc_type::MKP_MARKUP, 1))),
            extended_reference: None,
            markup_follows_target: false,
            leader_follows_target: false,
            user_data_bits: 0,
        };
        link.base.graphics.behavior_bit_field = bits;
        let view = View {
            base: base("V", 30),
            annotations: Vec::new(),
            annotation_plane: SurfacePlane::default(),
            scene_display_parameters: None,
            for_annotations: None,
            is_default: None,
            is_direction: None,
            linked_items: vec![reference(prc_type::MISC_MARKUP_LINKED_ITEM, 10)],
            filters: Vec::new(),
            user_data_bits: 0,
        };
        let data = MarkupData {
            linked_items: vec![link],
            markups: vec![markup(1, 2, 11, 1)],
            ..MarkupData::default()
        };
        let id = crate::ids::saved_view_id(0, 0, "part", 0, 0).expect("view id");
        let mut ir = CadIr::empty();
        ir.model.saved_views.push(SavedView {
            id: id.clone(),
            definition: None,
            name: None,
            home: false,
            camera: None,
            section: None,
            native_ref: None,
        });

        let (ir, _) = lower_views_into(ir, data, vec![view], vec![drawing(&["N"])]);

        let settings = &presentation(&ir, "N").source_settings;
        let listed = |setting: &str| settings.keys().any(|key| key.as_str() == setting);
        assert_eq!(listed("prc:shown_in_views"), shown);
        assert_eq!(listed("prc:hidden_in_views"), !shown);
    }
}

#[test]
fn text_of_no_fixed_form_stays_text() {
    let data = MarkupData {
        markups: vec![markup(1, 2, 11, 1)],
        ..MarkupData::default()
    };
    let (ir, losses) = lower(data, vec![drawing(&["4x", "M8x1"])]);
    assert_eq!(ir.model.pmi.len(), 1);
    presentation(&ir, "4x M8x1");
    assert!(losses
        .iter()
        .any(|note| PrcLossCode::PmiSemanticsUnavailable.matches(note)));
}

#[test]
fn a_stroke_of_one_point_is_counted_as_not_transferred() {
    let stroke = TessMarkup {
        base: ContentBaseTessData {
            is_calculated: false,
            coordinates: vec![0.0, 0.0, 0.0],
        },
        codes: vec![0, 3],
        text_strings: Vec::new(),
        label: String::new(),
        behavior: 0,
    };
    let data = MarkupData {
        markups: vec![markup(1, 2, 11, 1)],
        ..MarkupData::default()
    };
    let (_, losses) = lower(data, vec![stroke]);
    assert!(losses
        .iter()
        .any(|note| PrcLossCode::MarkupPrimitiveUnsupported.matches(note)));
}

#[test]
fn a_drawing_in_a_screen_block_or_one_that_is_missing_is_reported() {
    let mut screen = drawing(&[]);
    screen.codes = vec![extra(FACE_VIEW, 2), 0, 0, 6, extra(FACE_VIEW, 0), 0];
    screen.base.coordinates = vec![0.0, 0.0, 0.0, 10.0, 0.0, 0.0];
    let data = MarkupData {
        markups: vec![markup(1, 1, 0, 1), markup(2, 1, 0, 9)],
        ..MarkupData::default()
    };
    let (_, losses) = lower(data, vec![screen]);
    for code in [
        PrcLossCode::MarkupScreenSpaceOnly,
        PrcLossCode::MarkupTessIncomplete,
    ] {
        assert!(losses.iter().any(|note| code.matches(note)), "{code:?}");
    }
}

#[test]
fn annotation_sets_nested_past_the_limit_are_followed_to_it() {
    let mut entity = AnnotationEntity::Reference {
        base: base("leaf", 1),
        linked_items: Vec::new(),
        user_data_bits: 0,
    };
    for _ in 0..200 {
        entity = AnnotationEntity::Set {
            base: base("set", 2),
            entities: vec![entity],
            user_data_bits: 0,
        };
    }
    let data = MarkupData {
        annotation_entities: vec![entity],
        ..MarkupData::default()
    };
    let (_, losses) = lower(data, Vec::new());
    assert!(losses.is_empty(), "{losses:?}");
}
