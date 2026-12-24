// SPDX-License-Identifier: Apache-2.0
//! Draft (`JMAddDraftAssocFuntionEx`) and move-face (`SEMoveFaceAssocFunction`)
//! features (`docs/formats/solidedge.md` §7.8).

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::Construction;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::body::{MoveFaces, TransformStep, Transformation};
use cadmpeg_ir::design::ops::dressup::{Draft, DraftAngle, DraftSet};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{Picks, SetSelection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::InlineSurface;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, Length, SlopeAngle};
use cadmpeg_ir::topology::Unstated;

use crate::extents::{DOUBLE_CLASS, MM_PER_M};
use crate::features::{feature_id, part_functions, Listed};
use crate::layout::double_value;
use crate::loss::SolidEdgeLossCode;
use crate::proxy::{face_selection, PROXY_CLASS};
use crate::psm::{Cluster, Object, TypeTable};
use crate::reference_planes;

/// Function name of a draft feature (spelled without `c` in the source).
pub(crate) const DRAFT_FUNCTION: &str = "JMAddDraftAssocFuntionEx";
/// Function name of a synchronous move-face feature.
pub(crate) const MOVE_FACE_FUNCTION: &str = "SEMoveFaceAssocFunction";

const TAG_ONE: u32 = 0x10;
const TAG_LIST: u32 = 0x8000_0010;
const MARK_REF: u32 = 0x8000_0000;
const MARK_ALT: u32 = 0x4000_0000;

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

fn read_one_slot(bytes: &[u8], at: usize) -> Option<u32> {
    if View::u32_le_at(bytes, at)? != TAG_ONE {
        return None;
    }
    let mark = View::u32_le_at(bytes, at.checked_add(4)?)?;
    if mark != MARK_REF && mark != MARK_ALT {
        return None;
    }
    View::u32_le_at(bytes, at.checked_add(8)?)
}

fn read_list1_slot(bytes: &[u8], at: usize) -> Option<u32> {
    if View::u32_le_at(bytes, at)? != TAG_LIST
        || View::u32_le_at(bytes, at.checked_add(4)?)? != 1
        || View::u32_le_at(bytes, at.checked_add(8)?)? != MARK_REF
    {
        return None;
    }
    View::u32_le_at(bytes, at.checked_add(12)?)
}

fn scalar_at(cluster: &Cluster<'_>, types: &TypeTable, id: u32) -> Option<f64> {
    if id == 0 {
        return None;
    }
    let target = cluster.object(id)?;
    match types.class_name(target.form, target.flags) {
        Some(DOUBLE_CLASS) => {
            View::f64_le_at(target.bytes, double_value::VALUE).filter(|value| value.is_finite())
        }
        Some("CLSID_JDim") => crate::dimension::value(target.bytes),
        _ => None,
    }
}

fn read_draft(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<(Draft, bool), String> {
    let angle_id = read_list1_slot(
        object.bytes,
        end.checked_add(DRAFT_ANGLE_SLOT).ok_or("overflow")?,
    )
    .ok_or("missing draft angle slot")?;
    let angle_rad = scalar_at(cluster, types, angle_id);
    let angle = angle_rad
        .and_then(SlopeAngle::new)
        .map(Dimension::Literal)
        .map(DraftAngle::One);

    let faces_id = read_list1_slot(
        object.bytes,
        end.checked_add(DRAFT_FACES_SLOT).ok_or("overflow")?,
    )
    .ok_or("missing draft faces slot")?;
    let faces_obj = cluster
        .object(faces_id)
        .filter(|item| types.class_name(item.form, item.flags) == Some(PROXY_CLASS))
        .ok_or("draft face proxy is absent or has another class")?;
    let (faces, faces_complete): (SetSelection, bool) = face_selection(&faces_obj);

    let neutral_id = read_one_slot(
        object.bytes,
        end.checked_add(DRAFT_NEUTRAL_SLOT).ok_or("overflow")?,
    )
    .ok_or("missing neutral plane slot")?;
    let neutral_obj = cluster
        .object(neutral_id)
        .filter(|item| types.class_name(item.form, item.flags) == Some("ReferencePlaneObject"))
        .ok_or("neutral plane object is absent or has another class")?;
    let neutral = reference_planes::plane(&neutral_obj)?;

    let mut native_options = NativeOptions::new();
    if let Some(mode) = end
        .checked_add(DRAFT_MODE_SLOT)
        .and_then(|at| read_one_slot(object.bytes, at))
        .and_then(|id| scalar_at(cluster, types, id))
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

fn single_plane_normal(faces: &SetSelection) -> Option<cadmpeg_ir::units::UnitVector3> {
    let Picks::Named(members) = &faces.picks else {
        return None;
    };
    let [only] = members.as_slice() else {
        return None;
    };
    let witness = only.witness.as_ref()?;
    match witness.surface.as_ref()? {
        InlineSurface::Plane(surface) => Some(*surface.frame().axis()),
        _ => None,
    }
}

fn read_move_faces(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<(MoveFaces, bool), String> {
    let faces_id = read_one_slot(
        object.bytes,
        end.checked_add(MOVE_FACES_SLOT).ok_or("overflow")?,
    )
    .ok_or("missing moved faces slot")?;
    let faces_obj = cluster
        .object(faces_id)
        .filter(|item| types.class_name(item.form, item.flags) == Some(PROXY_CLASS))
        .ok_or("moved face proxy is absent or has another class")?;
    let (faces, faces_complete): (SetSelection, bool) = face_selection(&faces_obj);

    let mut native_options = NativeOptions::new();
    let key = |name| CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name);
    for (rel, name) in MOVE_REF_SLOTS {
        if let Some(ref_id) = end
            .checked_add(rel)
            .and_then(|at| read_one_slot(object.bytes, at))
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
            .and_then(|at| read_one_slot(object.bytes, at))
            .and_then(|id| scalar_at(cluster, types, id))
            .and_then(FiniteReal::new)
        {
            if let Some(key) = key(name) {
                native_options.insert(key, NativeOption::Real(Dimension::Literal(mode)));
            }
        }
    }

    let distance_m = end
        .checked_add(MOVE_VALUE_SLOT)
        .and_then(|at| read_one_slot(object.bytes, at))
        .and_then(|id| scalar_at(cluster, types, id));
    if let (Some(value), Some(key)) = (
        distance_m.and_then(FiniteReal::new),
        key("move-face-distance"),
    ) {
        native_options.insert(key, NativeOption::Real(Dimension::Literal(value)));
    }

    let step = match (
        distance_m.filter(|&d| d != 0.0),
        single_plane_normal(&faces),
    ) {
        (Some(dist_m), Some(normal)) => TransformStep::Translate {
            direction: Construction {
                resolved: Some(normal),
                ..Construction::default()
            },
            distance: Length::new(dist_m * MM_PER_M).map(Dimension::Literal),
        },
        _ => TransformStep::Native(
            NonBlankString::new("solidedge:move-face-transform")
                .ok_or("native step name is blank")?,
        ),
    };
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

/// Project listed draft and move-face features.
pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let feature_indices = ir
        .design
        .features
        .iter()
        .enumerate()
        .map(|(index, feature)| (feature.id.clone(), index))
        .collect::<BTreeMap<_, _>>();
    let mut selection_unread = false;
    for (id, function, object, end) in part_functions(cluster, types, listed, |name| {
        name == DRAFT_FUNCTION || name == MOVE_FACE_FUNCTION
    }) {
        let Some(feature) = feature_indices
            .get(&feature_id(id))
            .and_then(|&index| ir.design.features.get_mut(index))
        else {
            continue;
        };
        if function == DRAFT_FUNCTION {
            match read_draft(cluster, types, &object, end) {
                Ok((draft, incomplete)) => {
                    let missing_angle = draft.sets[0].angle.is_none();
                    feature.definition.operation = FeatureOperation::Draft(Box::new(draft));
                    if missing_angle {
                        feature.unstated = Some(Unstated::Members);
                    }
                    selection_unread |= incomplete;
                    losses.push(SolidEdgeLossCode::FeatureDraftAssumed.note(format!(
                        "draft feature {id:#x} leaves pull direction, angle sign, and mode \
                         code unconfirmed"
                    )));
                }
                Err(reason) => {
                    feature.unstated = Some(Unstated::Members);
                    losses.push(
                        SolidEdgeLossCode::FeatureDressupUnread
                            .note(format!("draft feature {id:#x}: {reason}")),
                    );
                }
            }
        } else {
            match read_move_faces(cluster, types, &object, end) {
                Ok((move_faces, incomplete)) => {
                    let is_native_step = matches!(
                        move_faces.transformation.steps.first(),
                        Some(TransformStep::Native(_))
                    );
                    feature.definition.operation =
                        FeatureOperation::MoveFaces(Box::new(move_faces));
                    if is_native_step {
                        feature.unstated = Some(Unstated::Members);
                    }
                    selection_unread |= incomplete;
                    losses.push(SolidEdgeLossCode::FeatureMoveFaceAssumed.note(format!(
                        "move-face feature {id:#x} leaves translation sign and mode codes \
                         unconfirmed"
                    )));
                }
                Err(reason) => {
                    feature.unstated = Some(Unstated::Members);
                    losses.push(
                        SolidEdgeLossCode::FeatureDressupUnread
                            .note(format!("move-face feature {id:#x}: {reason}")),
                    );
                }
            }
        }
    }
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
    use crate::layout::reference_plane;
    use crate::psm::SpaceMap;
    use crate::test_support::{cluster_and_map, part_body, type_table, Object as TestObject};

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
        let mut ir = CadIr::empty();
        ir.design
            .features
            .push(cadmpeg_ir::design::feature::Feature {
                id: feature_id(id),
                name: None,
                suppressed: Some(Dimension::Literal(false)),
                definition: cadmpeg_ir::design::feature::FeatureDefinition {
                    operation: FeatureOperation::unresolved(family),
                    assembly: None,
                    refine: None,
                    fuzzy_tolerance: None,
                },
                placement: None,
                component: None,
                driven_by: None,
                unstated: None,
                native_ref: None,
            });
        ir
    }

    #[test]
    fn draft_reads_angle_faces_neutral_plane_and_charges_assumed() {
        let mut draft_part = part_body(DRAFT_FUNCTION);
        draft_part.extend(vec![0_u8; 60]);
        draft_part.extend(list1_slot(20)); // angle
        draft_part.extend(list1_slot(21)); // faces
        draft_part.extend(one_slot(22)); // mode
        draft_part.extend(one_slot(23)); // neutral

        let classes = [
            "CLSID_JMPart",
            DOUBLE_CLASS,
            PROXY_CLASS,
            "ReferencePlaneObject",
        ];
        let angle_rad = 10.0_f64.to_radians();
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
                body: angle_rad.to_le_bytes().to_vec(),
            },
            TestObject {
                id: 21,
                form: 2,
                flags: 0,
                body: plane_face_proxy([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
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
            kind: crate::features::Kind::Function(Some(DRAFT_FUNCTION.to_owned())),
            suppressed: Some(false),
        }];
        let mut ir = feature_shell(10, cadmpeg_ir::design::feature::OperationFamily::Draft);
        let mut losses = Vec::new();
        project(&cluster, &types, &listed, &mut ir, &mut losses);
        let FeatureOperation::Draft(draft) = &ir.design.features[0].definition.operation else {
            panic!("expected Draft");
        };
        assert_eq!(
            draft.sets[0].angle,
            Some(DraftAngle::One(Dimension::Literal(
                SlopeAngle::new(angle_rad).unwrap()
            )))
        );
        assert!(draft.neutral.is_some());
        assert!(losses
            .iter()
            .any(|loss| loss.code.local_code() == "feature.draft-assumed"));
    }

    #[test]
    fn move_face_translates_along_planar_normal_or_stays_native_when_zero() {
        let make_part = |dist_id: u32, ref_id: u32| {
            let mut body = part_body(MOVE_FACE_FUNCTION);
            body.extend(vec![0_u8; 60]);
            body.extend(one_slot(21)); // faces
            body.extend(one_slot(0));
            body.extend(one_slot(ref_id));
            body.extend(one_slot(0));
            body.extend(one_slot(dist_id)); // value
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
            kind: crate::features::Kind::Function(Some(MOVE_FACE_FUNCTION.to_owned())),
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
            TransformStep::Translate {
                distance: Some(Dimension::Literal(len)),
                ..
            } if (len.get() - 4.0).abs() < 1e-9
        ));
        assert!(losses10
            .iter()
            .any(|loss| loss.code.local_code() == "feature.move-face-assumed"));

        let listed11 = [Listed {
            object: 11,
            kind: crate::features::Kind::Function(Some(MOVE_FACE_FUNCTION.to_owned())),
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
    }
}
