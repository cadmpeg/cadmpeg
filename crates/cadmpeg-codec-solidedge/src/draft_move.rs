// SPDX-License-Identifier: Apache-2.0
//! Draft (`JMAddDraftAssocFuntionEx`) and move-face (`SEMoveFaceAssocFunction`)
//! features (`docs/formats/solidedge.md` §7.8).

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::body::{MoveFaces, TransformStep, Transformation};
use cadmpeg_ir::design::ops::dressup::{Draft, DraftAngle, DraftSet};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::SetSelection;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, SlopeAngle};

use crate::feature_list::{project_part_functions, Listed};
use crate::loss::SolidEdgeLossCode;
use crate::proxy::{face_selection, PROXY_CLASS};
use crate::psm::{Cluster, Object, TypeTable};
use crate::reference_planes;
use crate::slots::{scalar_object, typed_list1_slot, typed_one_slot};

pub(crate) const DRAFT_FUNCTION: &str = "JMAddDraftAssocFuntionEx";
pub(crate) const MOVE_FACE_FUNCTION: &str = "SEMoveFaceAssocFunction";

/// Slot offsets relative to the end of `JMAddDraftAssocFuntionEx\0` (§7.8).
const DRAFT_ANGLE_SLOT: usize = 60;
const DRAFT_FACES_SLOT: usize = 92;
const DRAFT_MODE_SLOT: usize = 124;
const DRAFT_NEUTRAL_SLOT: usize = 152;

/// Slot offsets relative to the end of `SEMoveFaceAssocFunction\0` (§7.8).
const MOVE_FACES_SLOT: usize = 60;
const MOVE_REF_SLOTS: [(usize, &str); 3] = [
    (88, "move-face-ref-1"),
    (116, "move-face-ref-2"),
    (144, "move-face-ref-3"),
];
const MOVE_VALUE_SLOT: usize = 172;
const MOVE_MODE_SLOTS: [(usize, &str); 6] = [
    (200, "move-face-mode-1"),
    (228, "move-face-mode-2"),
    (256, "move-face-mode-3"),
    (340, "move-face-mode-4"),
    (368, "move-face-mode-5"),
    (396, "move-face-mode-6"),
];

fn read_draft(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<(Draft, bool), String> {
    let angle_id = typed_list1_slot(
        object.bytes,
        end.checked_add(DRAFT_ANGLE_SLOT).ok_or("overflow")?,
    )
    .ok_or("missing draft angle slot")?;
    let angle_rad = scalar_object(cluster, types, angle_id);
    let angle = angle_rad
        .and_then(SlopeAngle::new)
        .map(Dimension::Literal)
        .map(DraftAngle::One);

    let faces_id = typed_list1_slot(
        object.bytes,
        end.checked_add(DRAFT_FACES_SLOT).ok_or("overflow")?,
    )
    .ok_or("missing draft faces slot")?;
    let faces_obj = cluster
        .object_of_class(types, faces_id, PROXY_CLASS)
        .ok_or("draft face proxy is absent or has another class")?;
    let (faces, faces_complete): (SetSelection, bool) = face_selection(&faces_obj);

    let neutral_id = typed_one_slot(
        object.bytes,
        end.checked_add(DRAFT_NEUTRAL_SLOT).ok_or("overflow")?,
    )
    .ok_or("missing neutral plane slot")?;
    let neutral_obj = cluster
        .object_of_class(types, neutral_id, "ReferencePlaneObject")
        .ok_or("neutral plane object is absent or has another class")?;
    let neutral = reference_planes::plane(&neutral_obj)?;

    let mut native_options = NativeOptions::new();
    if let Some(mode) = end
        .checked_add(DRAFT_MODE_SLOT)
        .and_then(|at| typed_one_slot(object.bytes, at))
        .and_then(|id| scalar_object(cluster, types, id))
        .and_then(FiniteReal::new)
    {
        if let Some(key) = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), "draft-mode") {
            native_options.insert(key, NativeOption::Real(Dimension::Literal(mode)));
        }
    }
    Ok((
        Draft {
            sets: vec![DraftSet {
                faces: Some(faces),
                fixed: None,
                angle,
            }],
            pull: None,
            neutral: Some(neutral),
            parting: None,
            steps: None,
            native_options,
            source_settings: BTreeMap::new(),
        },
        !faces_complete,
    ))
}

fn read_move_faces(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<(MoveFaces, bool), String> {
    let faces_id = typed_one_slot(
        object.bytes,
        end.checked_add(MOVE_FACES_SLOT).ok_or("overflow")?,
    )
    .ok_or("missing moved faces slot")?;
    let faces_obj = cluster
        .object_of_class(types, faces_id, PROXY_CLASS)
        .ok_or("moved face proxy is absent or has another class")?;
    let (faces, faces_complete): (SetSelection, bool) = face_selection(&faces_obj);

    let mut native_options = NativeOptions::new();
    let key = |name| CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name);
    for (rel, name) in MOVE_REF_SLOTS {
        if let Some(ref_id) = end
            .checked_add(rel)
            .and_then(|at| typed_one_slot(object.bytes, at))
            .filter(|&id| id != 0)
        {
            if let Some(key) = key(name) {
                native_options.insert(
                    key,
                    NativeOption::Integer(Dimension::Literal(i64::from(ref_id))),
                );
            }
        }
    }
    for (rel, name) in MOVE_MODE_SLOTS {
        if let Some(mode) = end
            .checked_add(rel)
            .and_then(|at| typed_one_slot(object.bytes, at))
            .and_then(|id| scalar_object(cluster, types, id))
            .and_then(FiniteReal::new)
        {
            if let Some(key) = key(name) {
                native_options.insert(key, NativeOption::Real(Dimension::Literal(mode)));
            }
        }
    }

    let distance_m = end
        .checked_add(MOVE_VALUE_SLOT)
        .and_then(|at| typed_one_slot(object.bytes, at))
        .and_then(|id| scalar_object(cluster, types, id));
    if let (Some(value), Some(key)) = (
        distance_m.and_then(FiniteReal::new),
        key("move-face-distance"),
    ) {
        native_options.insert(key, NativeOption::Real(Dimension::Literal(value)));
    }

    let step = TransformStep::Native(
        NonBlankString::new("solidedge:move-face-transform").ok_or("native step name is blank")?,
    );
    Ok((
        MoveFaces {
            faces,
            transformation: Transformation {
                steps: vec![step],
                resolved: None,
            },
            native_options,
            source_settings: BTreeMap::new(),
        },
        !faces_complete,
    ))
}

pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let mut selection_unread = false;
    project_part_functions(
        cluster,
        types,
        listed,
        |name| name == DRAFT_FUNCTION || name == MOVE_FACE_FUNCTION,
        ir,
        losses,
        |_, function, object, end, _, losses| {
            let id = object.id;
            if function == DRAFT_FUNCTION {
                let (draft, incomplete) =
                    read_draft(cluster, types, object, end).map_err(|reason| {
                        (
                            SolidEdgeLossCode::FeatureDressupUnread,
                            format!("draft feature {id:#x}: {reason}"),
                        )
                    })?;
                selection_unread |= incomplete;
                losses.push(SolidEdgeLossCode::FeatureDraftAssumed.note(format!(
                    "draft feature {id:#x} leaves pull direction, angle sign, and mode \
                     code unconfirmed"
                )));
                let missing_angle = draft.sets[0].angle.is_none();
                return Ok((
                    FeatureOperation::Draft(Box::new(draft)),
                    missing_angle || incomplete,
                ));
            }
            let (move_faces, incomplete) =
                read_move_faces(cluster, types, object, end).map_err(|reason| {
                    (
                        SolidEdgeLossCode::FeatureDressupUnread,
                        format!("move-face feature {id:#x}: {reason}"),
                    )
                })?;
            selection_unread |= incomplete;
            losses.push(SolidEdgeLossCode::FeatureMoveFaceAssumed.note(format!(
                "move-face feature {id:#x} leaves translation sign and mode codes \
                 unconfirmed"
            )));
            Ok((FeatureOperation::MoveFaces(Box::new(move_faces)), true))
        },
    );
    if selection_unread {
        losses.push(SolidEdgeLossCode::FeatureSelectionUnread.note(
            "a draft or move-face feature names a face proxy that does not resolve completely",
        ));
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::feature_list::feature_id;
    use crate::layout::reference_plane;
    use crate::psm::SpaceMap;
    use crate::slots::{DOUBLE_CLASS, MARK_REF, TAG_LIST, TAG_ONE};
    use crate::test_support::{cluster_and_map, part_body, type_table, Object as TestObject};
    use cadmpeg_ir::topology::Unstated;

    fn one_slot(id: u32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend(TAG_ONE.to_le_bytes());
        out.extend(MARK_REF.to_le_bytes());
        out.extend(id.to_le_bytes());
        out.extend([0_u8; 16]);
        out
    }

    fn list1_slot(id: u32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend(TAG_LIST.to_le_bytes());
        out.extend(1_u32.to_le_bytes());
        out.extend(MARK_REF.to_le_bytes());
        out.extend(id.to_le_bytes());
        out.extend([0_u8; 16]);
        out
    }

    fn plane_face_proxy(normal: [f64; 3], u_axis: [f64; 3]) -> Vec<u8> {
        let mut bytes = vec![0_u8; 24];
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend([0_u8; 5]);
        bytes.extend([0x76, 0xe3, 0xfe, 0x7c, 0x16, 0x3a]);
        bytes.extend([0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b, 0x41, 0x02]);
        bytes.push(14);
        for v in [
            0.0_f64, 0.0, 0.0, normal[0], normal[1], normal[2], u_axis[0], u_axis[1], u_axis[2],
        ] {
            bytes.extend(v.to_le_bytes());
        }
        bytes
    }

    fn ref_plane_body() -> Vec<u8> {
        let mut body = [0_u8; reference_plane::LEN];
        body[reference_plane::NORMAL + 16..reference_plane::NORMAL + 24]
            .copy_from_slice(&1.0_f64.to_le_bytes());
        body[8..].to_vec()
    }

    fn feature_shell(id: u32, family: cadmpeg_ir::design::feature::OperationFamily) -> CadIr {
        crate::test_support::design_of([(id, FeatureOperation::unresolved(family))])
    }

    const DRAFT_ANGLE: f64 = 0.175;

    fn projected_draft(faces: Vec<u8>) -> (CadIr, Vec<LossNote>) {
        let mut draft_part = part_body(DRAFT_FUNCTION);
        draft_part.extend(vec![0_u8; 60]);
        draft_part.extend(list1_slot(20));
        draft_part.extend(list1_slot(21));
        draft_part.extend(one_slot(22));
        draft_part.extend(one_slot(23));

        let classes = [
            "CLSID_JMPart",
            DOUBLE_CLASS,
            PROXY_CLASS,
            "ReferencePlaneObject",
        ];
        let objects = [
            TestObject {
                id: 10,
                form: 0,
                flags: 0,
                body: draft_part,
            },
            TestObject {
                id: 20,
                form: 1,
                flags: 0,
                body: DRAFT_ANGLE.to_le_bytes().to_vec(),
            },
            TestObject {
                id: 21,
                form: 2,
                flags: 0,
                body: faces,
            },
            TestObject {
                id: 22,
                form: 1,
                flags: 0,
                body: 5.0_f64.to_le_bytes().to_vec(),
            },
            TestObject {
                id: 23,
                form: 3,
                flags: 0,
                body: ref_plane_body(),
            },
        ];
        let (cluster_bytes, map_bytes) = cluster_and_map(&objects);
        let map = SpaceMap::parse(&map_bytes).unwrap();
        let maps = [(0, map)];
        let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
        let types = TypeTable::parse(&type_table(&classes, &[])).unwrap();
        let listed = [Listed {
            object: 10,
            kind: crate::feature_list::Kind::Function(Some(DRAFT_FUNCTION.to_owned())),
            suppressed: Some(false),
        }];
        let mut ir = feature_shell(10, cadmpeg_ir::design::feature::OperationFamily::Draft);
        let mut losses = Vec::new();
        project(&cluster, &types, &listed, &mut ir, &mut losses);
        (ir, losses)
    }

    #[test]
    fn a_draft_with_a_lost_face_record_keeps_the_read_face_and_marks_its_members() {
        let whole = plane_face_proxy([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let mut short = whole.clone();
        short[24..28].copy_from_slice(&2_u32.to_le_bytes());
        for (faces, unstated) in [(whole, None), (short, Some(Unstated::Members))] {
            let (ir, losses) = projected_draft(faces);
            let feature = &ir.design.features[0];
            assert!(matches!(
                &feature.definition.operation,
                FeatureOperation::Draft(draft) if draft.sets[0].faces.is_some()
            ));
            assert_eq!(feature.unstated, unstated);
            assert_eq!(
                losses.iter().any(
                    |loss| loss.code == SolidEdgeLossCode::FeatureSelectionUnread.note("").code
                ),
                unstated.is_some()
            );
        }
    }

    #[test]
    fn draft_reads_angle_faces_neutral_plane_and_charges_assumed() {
        let (ir, losses) = projected_draft(plane_face_proxy([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]));
        let FeatureOperation::Draft(draft) = &ir.design.features[0].definition.operation else {
            panic!("expected Draft");
        };
        assert_eq!(
            draft.sets[0].angle,
            Some(DraftAngle::One(Dimension::Literal(
                SlopeAngle::new(DRAFT_ANGLE).unwrap()
            )))
        );
        assert!(draft.neutral.is_some());
        assert!(losses
            .iter()
            .any(|loss| loss.code.local_code() == "feature.draft-assumed"));
    }

    #[test]
    fn move_face_keeps_transform_native_and_retains_distance_and_references() {
        let make_part = |dist_id: u32, ref_id: u32| {
            let mut body = part_body(MOVE_FACE_FUNCTION);
            body.extend(vec![0_u8; 60]);
            body.extend(one_slot(21));
            body.extend(one_slot(0));
            body.extend(one_slot(ref_id));
            body.extend(one_slot(0));
            body.extend(one_slot(dist_id));
            body
        };
        let classes = ["CLSID_JMPart", DOUBLE_CLASS, PROXY_CLASS];
        let objects = [
            TestObject {
                id: 10,
                form: 0,
                flags: 0,
                body: make_part(20, 0),
            },
            TestObject {
                id: 11,
                form: 0,
                flags: 0,
                body: make_part(22, 99),
            },
            TestObject {
                id: 20,
                form: 1,
                flags: 0,
                body: 0.004_f64.to_le_bytes().to_vec(),
            },
            TestObject {
                id: 21,
                form: 2,
                flags: 0,
                body: plane_face_proxy([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            },
            TestObject {
                id: 22,
                form: 1,
                flags: 0,
                body: 0.0_f64.to_le_bytes().to_vec(),
            },
        ];
        let (cluster_bytes, map_bytes) = cluster_and_map(&objects);
        let map = SpaceMap::parse(&map_bytes).unwrap();
        let maps = [(0, map)];
        let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
        let types = TypeTable::parse(&type_table(&classes, &[])).unwrap();

        let listed10 = [Listed {
            object: 10,
            kind: crate::feature_list::Kind::Function(Some(MOVE_FACE_FUNCTION.to_owned())),
            suppressed: Some(false),
        }];
        let mut ir10 = feature_shell(10, cadmpeg_ir::design::feature::OperationFamily::MoveFaces);
        let mut losses10 = Vec::new();
        project(&cluster, &types, &listed10, &mut ir10, &mut losses10);
        let FeatureOperation::MoveFaces(mf10) = &ir10.design.features[0].definition.operation
        else {
            panic!("expected MoveFaces");
        };
        assert!(matches!(
            &mf10.transformation.steps[0],
            TransformStep::Native(_)
        ));
        assert_eq!(ir10.design.features[0].unstated, Some(Unstated::Members));
        let dist_key =
            CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), "move-face-distance").unwrap();
        assert_eq!(
            mf10.native_options.get(&dist_key),
            Some(&NativeOption::Real(Dimension::Literal(
                FiniteReal::new(0.004).unwrap()
            )))
        );
        assert!(losses10
            .iter()
            .any(|loss| loss.code.local_code() == "feature.move-face-assumed"));

        let listed11 = [Listed {
            object: 11,
            kind: crate::feature_list::Kind::Function(Some(MOVE_FACE_FUNCTION.to_owned())),
            suppressed: Some(false),
        }];
        let mut ir11 = feature_shell(11, cadmpeg_ir::design::feature::OperationFamily::MoveFaces);
        let mut losses11 = Vec::new();
        project(&cluster, &types, &listed11, &mut ir11, &mut losses11);
        let FeatureOperation::MoveFaces(mf11) = &ir11.design.features[0].definition.operation
        else {
            panic!("expected MoveFaces");
        };
        assert!(matches!(
            &mf11.transformation.steps[0],
            TransformStep::Native(_)
        ));
        assert_eq!(ir11.design.features[0].unstated, Some(Unstated::Members));
        let ref2_key =
            CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), "move-face-ref-2").unwrap();
        assert_eq!(
            mf11.native_options.get(&ref2_key),
            Some(&NativeOption::Integer(Dimension::Literal(99)))
        );
    }
}
