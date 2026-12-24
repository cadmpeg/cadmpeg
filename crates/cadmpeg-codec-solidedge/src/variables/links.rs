// SPDX-License-Identifier: Apache-2.0
//! Table-driven binding of decoded feature input slots to emitted document
//! parameters (`docs/formats/solidedge.md` §17.1).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::body::{ScaleFactors, TransformStep};
use cadmpeg_ir::design::ops::dressup::{
    ChamferSize, FilletSet, FilletSize, HoleHead, HoleShape, ThreadLength,
};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
use cadmpeg_ir::design::ops::swept::{HelixLaw, HelixShape};
use cadmpeg_ir::design::options::{SymmetricMeasure, Thickness};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

use super::BoundParam;
use crate::dressup::{round_radius_offset, round_set_count};
use crate::extents::extrude_profile_shift;
use crate::features::{construction_function, feature_id, function_span};
use crate::layout::{
    chamfer_slots, construction_extrude_slots, contour_slots, extent_slots, helix_options,
    hole_slots, insert_bend_slots, revolve_slots, scale_body, thin_wall_slots,
};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, Object, TypeTable};
use crate::sketches::{
    extrusion_profiles, tab_profiles, BASE_TAB_FUNCTION, HELIX_CUTOUT_FUNCTION, HELIX_FUNCTION,
    INSERT_BEND_FUNCTION, TAB_FUNCTION,
};

pub(super) const EPS_LINK: f64 = 1e-9;

#[derive(Clone, Copy, PartialEq, Eq)]
enum FeatureClassKind {
    Part,
    Construction,
}

#[derive(Clone, Copy)]
enum SlotOffset {
    Fixed(usize),
    ExtrudeProfileShifted(usize),
    TabThickness { is_tab: bool },
    RoundSetRadii,
}

#[derive(Clone, Copy)]
enum FeatureInput {
    ExtrudeDepth,
    RevolveAngle,
    HelixPitch,
    FilletRadius,
    HoleDiameter,
    HoleDepth,
    HoleHeadDiameter,
    HoleCounterboreDepth,
    HoleCountersinkAngle,
    HoleThreadDepth,
    ChamferFirst,
    ChamferSecond,
    ShellThickness,
    WallThickness,
    BendRadius,
    BendAngle,
    ContourFlangeExtent,
    ContourFlangeBendRadius,
    ContourFlangeThickness,
    ScaleFactor(usize),
}

struct ParamSlotSpec {
    class_kind: FeatureClassKind,
    function: &'static str,
    offset: SlotOffset,
    input: FeatureInput,
    input_name: &'static str,
}

const PARAM_LINKS: &[ParamSlotSpec] = &[
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: "JMProtrusionFunction",
        offset: SlotOffset::ExtrudeProfileShifted(extent_slots::DEPTH),
        input: FeatureInput::ExtrudeDepth,
        input_name: "depth",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: "JMCutoutFunction",
        offset: SlotOffset::ExtrudeProfileShifted(extent_slots::DEPTH),
        input: FeatureInput::ExtrudeDepth,
        input_name: "depth",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: crate::features::SHEET_CUTOUT_FUNCTION,
        offset: SlotOffset::ExtrudeProfileShifted(extent_slots::DEPTH),
        input: FeatureInput::ExtrudeDepth,
        input_name: "depth",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Construction,
        function: crate::construction_features::EXTRUDE_FUNCTION,
        offset: SlotOffset::Fixed(construction_extrude_slots::DEPTH),
        input: FeatureInput::ExtrudeDepth,
        input_name: "depth",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: "JMRevolvedProtrusionFunction",
        offset: SlotOffset::Fixed(revolve_slots::ANGLE),
        input: FeatureInput::RevolveAngle,
        input_name: "sweep angle",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: "JMRevolvedCutoutFunction",
        offset: SlotOffset::Fixed(revolve_slots::ANGLE),
        input: FeatureInput::RevolveAngle,
        input_name: "sweep angle",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: "JMRoundFunction",
        offset: SlotOffset::RoundSetRadii,
        input: FeatureInput::FilletRadius,
        input_name: "radius",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: "JMHoleFunction",
        offset: SlotOffset::Fixed(hole_slots::DIAMETER),
        input: FeatureInput::HoleDiameter,
        input_name: "diameter",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: "JMHoleFunction",
        offset: SlotOffset::Fixed(hole_slots::DEPTH),
        input: FeatureInput::HoleDepth,
        input_name: "depth",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: "JMHoleFunction",
        offset: SlotOffset::Fixed(hole_slots::HEAD_DIAMETER),
        input: FeatureInput::HoleHeadDiameter,
        input_name: "head diameter",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: "JMHoleFunction",
        offset: SlotOffset::Fixed(hole_slots::COUNTERBORE_DEPTH),
        input: FeatureInput::HoleCounterboreDepth,
        input_name: "counterbore depth",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: "JMHoleFunction",
        offset: SlotOffset::Fixed(hole_slots::SINK_ANGLE),
        input: FeatureInput::HoleCountersinkAngle,
        input_name: "countersink angle",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: "JMHoleFunction",
        offset: SlotOffset::Fixed(hole_slots::THREAD_DEPTH),
        input: FeatureInput::HoleThreadDepth,
        input_name: "thread depth",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: "JMChamferFunction",
        offset: SlotOffset::Fixed(chamfer_slots::FIRST),
        input: FeatureInput::ChamferFirst,
        input_name: "first setback",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: "JMChamferFunction",
        offset: SlotOffset::Fixed(chamfer_slots::SECOND),
        input: FeatureInput::ChamferSecond,
        input_name: "second setback or angle",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: "JMThinwallAssocFunctionNew",
        offset: SlotOffset::Fixed(thin_wall_slots::THICKNESS),
        input: FeatureInput::ShellThickness,
        input_name: "wall thickness",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: HELIX_FUNCTION,
        offset: SlotOffset::Fixed(helix_options::PITCH),
        input: FeatureInput::HelixPitch,
        input_name: "pitch",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: HELIX_CUTOUT_FUNCTION,
        offset: SlotOffset::Fixed(helix_options::PITCH),
        input: FeatureInput::HelixPitch,
        input_name: "pitch",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: BASE_TAB_FUNCTION,
        offset: SlotOffset::TabThickness { is_tab: false },
        input: FeatureInput::WallThickness,
        input_name: "thickness",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: TAB_FUNCTION,
        offset: SlotOffset::TabThickness { is_tab: true },
        input: FeatureInput::WallThickness,
        input_name: "thickness",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: INSERT_BEND_FUNCTION,
        offset: SlotOffset::Fixed(insert_bend_slots::RADIUS),
        input: FeatureInput::BendRadius,
        input_name: "inside bend radius",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: INSERT_BEND_FUNCTION,
        offset: SlotOffset::Fixed(insert_bend_slots::ANGLE),
        input: FeatureInput::BendAngle,
        input_name: "bend angle",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: "JMBaseContourFlangeFunction",
        offset: SlotOffset::Fixed(contour_slots::WIDTH),
        input: FeatureInput::ContourFlangeExtent,
        input_name: "extent distance",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: HELIX_FUNCTION,
        offset: SlotOffset::Fixed(helix_options::PITCH),
        input: FeatureInput::HelixPitch,
        input_name: "pitch",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: HELIX_CUTOUT_FUNCTION,
        offset: SlotOffset::Fixed(helix_options::PITCH),
        input: FeatureInput::HelixPitch,
        input_name: "pitch",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: BASE_TAB_FUNCTION,
        offset: SlotOffset::TabThickness { is_tab: false },
        input: FeatureInput::WallThickness,
        input_name: "thickness",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: TAB_FUNCTION,
        offset: SlotOffset::TabThickness { is_tab: true },
        input: FeatureInput::WallThickness,
        input_name: "thickness",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: INSERT_BEND_FUNCTION,
        offset: SlotOffset::Fixed(insert_bend_slots::RADIUS),
        input: FeatureInput::BendRadius,
        input_name: "inside bend radius",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: INSERT_BEND_FUNCTION,
        offset: SlotOffset::Fixed(insert_bend_slots::ANGLE),
        input: FeatureInput::BendAngle,
        input_name: "bend angle",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: "JMBaseContourFlangeFunction",
        offset: SlotOffset::Fixed(contour_slots::RADIUS),
        input: FeatureInput::ContourFlangeBendRadius,
        input_name: "inside bend radius",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: HELIX_FUNCTION,
        offset: SlotOffset::Fixed(helix_options::PITCH),
        input: FeatureInput::HelixPitch,
        input_name: "pitch",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: HELIX_CUTOUT_FUNCTION,
        offset: SlotOffset::Fixed(helix_options::PITCH),
        input: FeatureInput::HelixPitch,
        input_name: "pitch",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: BASE_TAB_FUNCTION,
        offset: SlotOffset::TabThickness { is_tab: false },
        input: FeatureInput::WallThickness,
        input_name: "thickness",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: TAB_FUNCTION,
        offset: SlotOffset::TabThickness { is_tab: true },
        input: FeatureInput::WallThickness,
        input_name: "thickness",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: INSERT_BEND_FUNCTION,
        offset: SlotOffset::Fixed(insert_bend_slots::RADIUS),
        input: FeatureInput::BendRadius,
        input_name: "inside bend radius",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: INSERT_BEND_FUNCTION,
        offset: SlotOffset::Fixed(insert_bend_slots::ANGLE),
        input: FeatureInput::BendAngle,
        input_name: "bend angle",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: "JMBaseContourFlangeFunction",
        offset: SlotOffset::Fixed(contour_slots::THICKNESS),
        input: FeatureInput::ContourFlangeThickness,
        input_name: "thickness",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: "JMScaleBodyFunction",
        offset: SlotOffset::Fixed(scale_body::SX),
        input: FeatureInput::ScaleFactor(0),
        input_name: "scale x",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: "JMScaleBodyFunction",
        offset: SlotOffset::Fixed(scale_body::SY),
        input: FeatureInput::ScaleFactor(1),
        input_name: "scale y",
    },
    ParamSlotSpec {
        class_kind: FeatureClassKind::Part,
        function: "JMScaleBodyFunction",
        offset: SlotOffset::Fixed(scale_body::SZ),
        input: FeatureInput::ScaleFactor(2),
        input_name: "scale z",
    },
];

struct LinkCtx<'a> {
    function: &'a str,
    feature_oid: u32,
    input_name: &'a str,
    set_index: usize,
}

/// Binds each feature input listed in `PARAM_LINKS` whose stored slot names
/// an emitted variable object and whose literal matches that variable's
/// canonical value.
pub(super) fn link_feature_inputs(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    scope_features: &BTreeSet<FeatureId>,
    by_oid: &BTreeMap<u32, BoundParam>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let feature_indices: BTreeMap<FeatureId, usize> = ir
        .design
        .features
        .iter()
        .enumerate()
        .filter(|(_, feature)| scope_features.contains(&feature.id))
        .map(|(idx, feature)| (feature.id.clone(), idx))
        .collect();
    let mut objects: Vec<Object<'_>> = cluster
        .objects()
        .filter(|object| feature_indices.contains_key(&feature_id(object.id)))
        .collect();
    objects.sort_by_key(|object| object.id);

    for object in objects {
        let Some((class_kind, function, end)) = (match types.class_name(object.form, object.flags) {
            Some(crate::extents::PART_CLASS) => {
                function_span(&object).map(|(name, end)| (FeatureClassKind::Part, name, end))
            }
            Some("CLSID_JMConstruction") => construction_function(object.bytes)
                .map(|(name, end)| (FeatureClassKind::Construction, name, end)),
            _ => None,
        }) else {
            continue;
        };
        let Some(&idx) = feature_indices.get(&feature_id(object.id)) else {
            continue;
        };
        let mut profile_shift: Option<Option<usize>> = None;
        for spec in PARAM_LINKS
            .iter()
            .filter(|spec| spec.class_kind == class_kind && spec.function == function)
        {
            match spec.offset {
                SlotOffset::Fixed(after) => {
                    if let Some(slot_oid) = end
                        .checked_add(after)
                        .and_then(|at| View::u32_le_at(object.bytes, at))
                    {
                        resolve_feature_slot(
                            slot_oid,
                            by_oid,
                            spec.input,
                            &LinkCtx {
                                function: &function,
                                feature_oid: object.id,
                                input_name: spec.input_name,
                                set_index: 0,
                            },
                            &mut ir.design.features[idx].definition.operation,
                            losses,
                        );
                    }
                }
                SlotOffset::ExtrudeProfileShifted(after) => {
                    let shift = *profile_shift.get_or_insert_with(|| {
                        let profiles = extrusion_profiles(cluster, types, &object, end).ok()?;
                        extrude_profile_shift(profiles.len())
                    });
                    if let Some(slot_oid) = shift
                        .and_then(|s| end.checked_add(s))
                        .and_then(|base| base.checked_add(after))
                        .and_then(|at| View::u32_le_at(object.bytes, at))
                    {
                        resolve_feature_slot(
                            slot_oid,
                            by_oid,
                            spec.input,
                            &LinkCtx {
                                function: &function,
                                feature_oid: object.id,
                                input_name: spec.input_name,
                                set_index: 0,
                            },
                            &mut ir.design.features[idx].definition.operation,
                            losses,
                        );
                    }
                }
                SlotOffset::TabThickness { is_tab } => {
                    let after = tab_profiles(&object, end, types.has_legacy_feature_storage())
                        .ok()
                        .and_then(|tab| {
                            if is_tab {
                                tab.first_slot.checked_add(28)
                            } else {
                                Some(tab.first_slot)
                            }
                        });
                    if let Some(slot_oid) = after
                        .and_then(|after| end.checked_add(after))
                        .and_then(|at| View::u32_le_at(object.bytes, at))
                    {
                        resolve_feature_slot(
                            slot_oid,
                            by_oid,
                            spec.input,
                            &LinkCtx {
                                function: &function,
                                feature_oid: object.id,
                                input_name: spec.input_name,
                                set_index: 0,
                            },
                            &mut ir.design.features[idx].definition.operation,
                            losses,
                        );
                    }
                }
                SlotOffset::RoundSetRadii => {
                    let count = round_set_count(cluster, types, &object, end);
                    for set_index in 0..count {
                        let Some(slot_oid) = round_radius_offset(count, set_index)
                            .and_then(|after| end.checked_add(after))
                            .and_then(|at| View::u32_le_at(object.bytes, at))
                        else {
                            break;
                        };
                        resolve_feature_slot(
                            slot_oid,
                            by_oid,
                            spec.input,
                            &LinkCtx {
                                function: &function,
                                feature_oid: object.id,
                                input_name: spec.input_name,
                                set_index,
                            },
                            &mut ir.design.features[idx].definition.operation,
                            losses,
                        );
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
enum LinkDomain {
    Any,
    Positive,
    NonNegative,
    InteriorAngle,
    NonZero,
}

impl LinkDomain {
    fn accepts(self, value: f64) -> bool {
        match self {
            Self::Any => true,
            Self::Positive => value > 0.0,
            Self::NonNegative => value >= 0.0,
            Self::InteriorAngle => value > 0.0 && value < std::f64::consts::PI,
            Self::NonZero => value != 0.0,
        }
    }
}

#[derive(Clone, Copy)]
struct LinkRule {
    expected: Quantity,
    domain: LinkDomain,
    allow_negate: bool,
}

const LEN_ANY: LinkRule = LinkRule {
    expected: Quantity::LENGTH,
    domain: LinkDomain::Any,
    allow_negate: false,
};
const LEN_POS: LinkRule = LinkRule {
    expected: Quantity::LENGTH,
    domain: LinkDomain::Positive,
    allow_negate: false,
};
const LEN_NONNEG: LinkRule = LinkRule {
    expected: Quantity::LENGTH,
    domain: LinkDomain::NonNegative,
    allow_negate: false,
};
const ANG_ANY: LinkRule = LinkRule {
    expected: Quantity::ANGLE,
    domain: LinkDomain::Any,
    allow_negate: false,
};
const ANG_SIGNED: LinkRule = LinkRule {
    expected: Quantity::ANGLE,
    domain: LinkDomain::Any,
    allow_negate: true,
};
const ANG_INTERIOR: LinkRule = LinkRule {
    expected: Quantity::ANGLE,
    domain: LinkDomain::InteriorAngle,
    allow_negate: false,
};
const REAL_NONZERO: LinkRule = LinkRule {
    expected: Quantity::REAL,
    domain: LinkDomain::NonZero,
    allow_negate: false,
};

fn resolve_feature_slot(
    slot_oid: u32,
    by_oid: &BTreeMap<u32, BoundParam>,
    input: FeatureInput,
    ctx: &LinkCtx<'_>,
    operation: &mut FeatureOperation,
    losses: &mut Vec<LossNote>,
) {
    let Some(param) = by_oid.get(&slot_oid) else {
        return;
    };
    let Some(param_value) = param.value else {
        return;
    };
    match (input, operation) {
        (FeatureInput::ExtrudeDepth, FeatureOperation::Extrude(extrude)) => {
            if let Some(dim) = span_amount_mut(extrude.span.as_mut(), false) {
                if let Dimension::Literal(len) = *dim {
                    ctx.bind(dim, len.get(), LEN_ANY, param, param_value, losses);
                }
            }
        }
        (FeatureInput::RevolveAngle, FeatureOperation::Revolve(revolve)) => {
            let rule = if matches!(revolve.span, Some(Span::Between { .. })) {
                ANG_SIGNED
            } else {
                ANG_ANY
            };
            if let Some(dim) = span_amount_mut(revolve.span.as_mut(), false) {
                if let Dimension::Literal(ang) = *dim {
                    ctx.bind(dim, ang.get(), rule, param, param_value, losses);
                }
            }
        }
        (FeatureInput::FilletRadius, FeatureOperation::Fillet(fillet)) => {
            if let Some(FilletSet::Edges { section, .. }) = fillet.sets.get_mut(ctx.set_index) {
                if let Some(FilletSize::Radius(dim @ Dimension::Literal(_))) = &mut section.size {
                    if let Dimension::Literal(len) = *dim {
                        ctx.bind(dim, len.get(), LEN_POS, param, param_value, losses);
                    }
                }
            }
        }
        (FeatureInput::HoleDiameter, FeatureOperation::Hole(hole)) => {
            if let HoleShape::Bore(bore) = &mut hole.shape {
                if let Some(dim @ Dimension::Literal(_)) = &mut bore.diameter {
                    if let Dimension::Literal(len) = *dim {
                        ctx.bind(dim, len.get(), LEN_POS, param, param_value, losses);
                    }
                }
            }
        }
        (FeatureInput::HoleDepth, FeatureOperation::Hole(hole)) => {
            if let Some(Limit::Amount(dim @ Dimension::Literal(_))) = &mut hole.extent {
                if let Dimension::Literal(len) = *dim {
                    ctx.bind(dim, len.get(), LEN_ANY, param, param_value, losses);
                }
            }
        }
        (FeatureInput::HoleHeadDiameter, FeatureOperation::Hole(hole)) => {
            if let HoleShape::Bore(bore) = &mut hole.shape {
                let target = match &mut bore.head {
                    Some(HoleHead::Counterbore {
                        diameter: Some(dim @ Dimension::Literal(_)),
                        ..
                    }) => Some(dim),
                    Some(HoleHead::Countersink(cone)) => match &mut cone.diameter {
                        Some(dim @ Dimension::Literal(_)) => Some(dim),
                        _ => None,
                    },
                    _ => None,
                };
                if let Some(dim) = target {
                    if let Dimension::Literal(len) = *dim {
                        ctx.bind(dim, len.get(), LEN_POS, param, param_value, losses);
                    }
                }
            }
        }
        (FeatureInput::HoleCounterboreDepth, FeatureOperation::Hole(hole)) => {
            if let HoleShape::Bore(bore) = &mut hole.shape {
                if let Some(HoleHead::Counterbore {
                    depth: Some(dim @ Dimension::Literal(_)),
                    ..
                }) = &mut bore.head
                {
                    if let Dimension::Literal(len) = *dim {
                        ctx.bind(dim, len.get(), LEN_POS, param, param_value, losses);
                    }
                }
            }
        }
        (FeatureInput::HoleCountersinkAngle, FeatureOperation::Hole(hole)) => {
            if let HoleShape::Bore(bore) = &mut hole.shape {
                if let Some(HoleHead::Countersink(cone)) = &mut bore.head {
                    if let Some(dim @ Dimension::Literal(_)) = &mut cone.angle {
                        if let Dimension::Literal(ang) = *dim {
                            ctx.bind(dim, ang.get(), ANG_INTERIOR, param, param_value, losses);
                        }
                    }
                }
            }
        }
        (FeatureInput::HoleThreadDepth, FeatureOperation::Hole(hole)) => {
            if let Some(thread) = &mut hole.thread {
                if let Some(ThreadLength::Blind(dim @ Dimension::Literal(_))) = &mut thread.length {
                    if let Dimension::Literal(len) = *dim {
                        ctx.bind(dim, len.get(), LEN_POS, param, param_value, losses);
                    }
                }
            }
        }
        (FeatureInput::ChamferFirst, FeatureOperation::Chamfer(chamfer)) => {
            if let Some(set) = chamfer.sets.first_mut() {
                let target = match &mut set.size {
                    Some(
                        ChamferSize::Distance(dim @ Dimension::Literal(_))
                        | ChamferSize::Distances {
                            first: Some(dim @ Dimension::Literal(_)),
                            ..
                        }
                        | ChamferSize::DistanceAngle {
                            distance: Some(dim @ Dimension::Literal(_)),
                            ..
                        },
                    ) => Some(dim),
                    _ => None,
                };
                if let Some(dim) = target {
                    if let Dimension::Literal(len) = *dim {
                        ctx.bind(dim, len.get(), LEN_POS, param, param_value, losses);
                    }
                }
            }
        }
        (FeatureInput::ChamferSecond, FeatureOperation::Chamfer(chamfer)) => {
            if let Some(set) = chamfer.sets.first_mut() {
                match &mut set.size {
                    Some(ChamferSize::Distances {
                        second: Some(dim @ Dimension::Literal(_)),
                        ..
                    }) => {
                        if let Dimension::Literal(len) = *dim {
                            ctx.bind(dim, len.get(), LEN_POS, param, param_value, losses);
                        }
                    }
                    Some(ChamferSize::DistanceAngle {
                        angle: Some(dim @ Dimension::Literal(_)),
                        ..
                    }) => {
                        if let Dimension::Literal(ang) = *dim {
                            ctx.bind(dim, ang.get(), ANG_INTERIOR, param, param_value, losses);
                        }
                    }
                    _ => {}
                }
            }
        }
        (FeatureInput::ShellThickness, FeatureOperation::Shell(shell)) => {
            if let Some(Thickness::OneSide {
                value: Some(dim @ Dimension::Literal(_)),
                ..
            }) = &mut shell.thickness
            {
                if let Dimension::Literal(len) = *dim {
                    ctx.bind(dim, len.get(), LEN_POS, param, param_value, losses);
                }
            }
        }
        (FeatureInput::HelixPitch, FeatureOperation::HelicalSweep(sweep)) => {
            if param_value == 0.0 {
                return;
            }
            if let HelixShape::Helix {
                law:
                    Some(HelixLaw::PitchHeight {
                        pitch: Some(dim @ Dimension::Literal(_)),
                        ..
                    }),
                ..
            } = &mut sweep.helix.shape
            {
                if let Dimension::Literal(len) = *dim {
                    ctx.bind(dim, len.get(), LEN_POS, param, param_value, losses);
                }
            }
        }
        (FeatureInput::WallThickness, FeatureOperation::SheetMetal(sheet)) => {
            if let SheetMetalKind::Wall {
                thickness: Some(dim @ Dimension::Literal(_)),
                ..
            } = &mut sheet.kind
            {
                if let Dimension::Literal(len) = *dim {
                    ctx.bind(dim, len.get(), LEN_POS, param, param_value, losses);
                }
            }
        }
        (FeatureInput::BendRadius, FeatureOperation::SheetMetal(sheet)) => {
            if let SheetMetalKind::Bend {
                radius: Some(dim @ Dimension::Literal(_)),
                ..
            } = &mut sheet.kind
            {
                if let Dimension::Literal(len) = *dim {
                    ctx.bind(dim, len.get(), LEN_NONNEG, param, param_value, losses);
                }
            }
        }
        (FeatureInput::BendAngle, FeatureOperation::SheetMetal(sheet)) => {
            if let SheetMetalKind::Bend {
                angle: Some(dim @ Dimension::Literal(_)),
                ..
            } = &mut sheet.kind
            {
                if let Dimension::Literal(ang) = *dim {
                    ctx.bind(dim, ang.get(), ANG_ANY, param, param_value, losses);
                }
            }
        }
        (FeatureInput::ContourFlangeExtent, FeatureOperation::SheetMetal(sheet)) => {
            if let SheetMetalKind::ContourFlange { extent, .. } = &mut sheet.kind {
                if let Some(dim) = span_amount_mut(extent.as_mut(), true) {
                    if let Dimension::Literal(len) = *dim {
                        ctx.bind(dim, len.get(), LEN_ANY, param, param_value, losses);
                    }
                }
            }
        }
        (FeatureInput::ContourFlangeBendRadius, FeatureOperation::SheetMetal(sheet)) => {
            if let SheetMetalKind::ContourFlange { bend, .. } = &mut sheet.kind {
                if let Some(dim @ Dimension::Literal(_)) = &mut bend.radius {
                    if let Dimension::Literal(len) = *dim {
                        ctx.bind(dim, len.get(), LEN_NONNEG, param, param_value, losses);
                    }
                }
            }
        }
        (FeatureInput::ContourFlangeThickness, FeatureOperation::SheetMetal(sheet)) => {
            if let SheetMetalKind::ContourFlange {
                thickness:
                    Some(Thickness::OneSide {
                        value: Some(dim @ Dimension::Literal(_)),
                        ..
                    }),
                ..
            } = &mut sheet.kind
            {
                if let Dimension::Literal(len) = *dim {
                    ctx.bind(dim, len.get(), LEN_POS, param, param_value, losses);
                }
            }
        }
        (FeatureInput::ScaleFactor(axis), FeatureOperation::TransformBodies(transform)) => {
            if let Some(TransformStep::Scale {
                factors: Some(ScaleFactors::PerAxis { factors, .. }),
                ..
            }) = transform.transformation.steps.first_mut()
            {
                if let Some(Some(dim @ Dimension::Literal(_))) = factors.get_mut(axis) {
                    if let Dimension::Literal(factor) = *dim {
                        ctx.bind(dim, factor.get(), REAL_NONZERO, param, param_value, losses);
                    }
                }
            }
        }
        _ => {}
    }
}

fn span_amount_mut<Q>(span: Option<&mut Span<Q>>, allow_start: bool) -> Option<&mut Dimension<Q>> {
    match span? {
        Span::Between { start, end } => {
            if matches!(**start, Limit::AtOrigin) {
                match end.as_mut() {
                    Limit::Amount(dim @ Dimension::Literal(_)) => Some(dim),
                    _ => None,
                }
            } else if allow_start && matches!(**end, Limit::AtOrigin) {
                match start.as_mut() {
                    Limit::Amount(dim @ Dimension::Literal(_)) => Some(dim),
                    _ => None,
                }
            } else {
                None
            }
        }
        Span::Symmetric {
            amount: Some(dim @ Dimension::Literal(_)),
            measure: Some(SymmetricMeasure::Total),
            limit: None,
        } => Some(dim),
        Span::Symmetric { .. } => None,
    }
}

impl LinkCtx<'_> {
    fn bind<T>(
        &self,
        dim: &mut Dimension<T>,
        literal: f64,
        rule: LinkRule,
        param: &BoundParam,
        param_value: f64,
        losses: &mut Vec<LossNote>,
    ) {
        if param.quantity != Some(rule.expected) {
            losses.push(SolidEdgeLossCode::ParameterLinkMismatch.note(format!(
                "{} object {:#x} {} slot references parameter {}, whose quantity does not match; \
                 the literal value is kept",
                self.function, self.feature_oid, self.input_name, param.id
            )));
            return;
        }
        let negate = rule.allow_negate && literal < 0.0 && param_value >= 0.0;
        let compared = if negate { -literal } else { literal };
        let tol = EPS_LINK * param_value.abs().max(1.0);
        if !rule.domain.accepts(param_value) || (compared - param_value).abs() > tol {
            losses.push(SolidEdgeLossCode::ParameterLinkMismatch.note(format!(
                "{} object {:#x} {} slot holds {compared} while parameter {} holds {param_value}; \
                 the literal value is kept",
                self.function, self.feature_oid, self.input_name, param.id
            )));
            return;
        }
        *dim = if negate {
            Dimension::Negated(param.id.clone())
        } else {
            Dimension::Parameter(param.id.clone())
        };
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::collections::BTreeMap;

    use cadmpeg_core::text::NonBlankString;
    use cadmpeg_ir::design::container::{Container, OrderedKind};
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::edit::Literal;
    use cadmpeg_ir::design::expr::{Expression, Neutral, Node};
    use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::design::ids::ContainerId;
    use cadmpeg_ir::design::ops::body::{
        ScaleFactors, TransformBodies, TransformStep, Transformation,
    };
    use cadmpeg_ir::design::ops::dressup::{
        BlendControls, Bore, Chamfer, ChamferSet, ChamferSize, Cone, Fillet, FilletSection,
        FilletSet, FilletSize, Hole, HoleHead, HolePositions, HoleShape, ShellFeature,
        ThreadLength, ThreadSpec,
    };
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::ops::sheet_metal::{BendSpec, SheetMetal, SheetMetalKind};
    use cadmpeg_ir::design::ops::swept::{
        Extrude, HelicalSection, HelicalSweep, Helix, HelixLaw, HelixShape, Revolve,
    };
    use cadmpeg_ir::design::options::{SolidOutput, SymmetricMeasure, Thickness};
    use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
    use cadmpeg_ir::design::refs::Member;
    use cadmpeg_ir::design::scope::DesignScope;
    use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};
    use cadmpeg_ir::design::units::{Quantity, Unit, UnitFactor, UnitSymbol, ValueKind};
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::ids::{Identity, ProductDefinitionId};
    use cadmpeg_ir::report::strictness::Strictness;
    use cadmpeg_ir::scalar::{
        Angle, FiniteReal, InteriorAngle, Length, NonNegativeLength, NonNegativeReal, NonZeroReal,
        PositiveLength,
    };

    use super::{resolve_feature_slot, FeatureInput, LinkCtx};
    use crate::variables::{parameter_id, BoundParam};

    const EPS: f64 = 1e-12;

    fn unit_of(symbol: UnitSymbol) -> Unit {
        Unit(vec![UnitFactor {
            symbol,
            power: std::num::NonZeroI8::new(1).unwrap(),
        }])
    }

    fn unread<O: cadmpeg_ir::design::selection::MemberOrder>() -> Selection<O> {
        Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native: None,
        }
    }

    fn solid_out() -> SolidOutput {
        SolidOutput {
            body: None,
            boolean: None,
        }
    }

    fn add_param(
        ir: &mut CadIr,
        by_oid: &mut BTreeMap<u32, BoundParam>,
        def: &ProductDefinitionId,
        spec: (u32, &str, Quantity, &Unit, f64),
    ) {
        let (oid, name, quantity, unit, canonical) = spec;
        let id = parameter_id(oid);
        let value = FiniteReal::new(canonical).unwrap();
        ir.design.parameters.push(DesignParameter {
            id: id.clone(),
            scope: def.clone(),
            owner: None,
            position: Some(oid),
            name: NonBlankString::new(name),
            kind: Some(ValueKind::Quantity(quantity)),
            unit: None,
            definition: ParameterDefinition::Expression(Expression::Neutral(Neutral(
                Node::Number {
                    value: NonNegativeReal::new(canonical).unwrap(),
                    unit: unit.clone(),
                },
            ))),
            value: Some(ParameterValue::Number(value)),
            display: None,
            tolerance: None,
            decimals: None,
            comment: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
            native_ref: None,
        });
        by_oid.insert(
            oid,
            BoundParam {
                id,
                quantity: Some(quantity),
                value: Some(canonical),
            },
        );
    }

    fn bind_slot(
        op: &mut FeatureOperation,
        by_oid: &BTreeMap<u32, BoundParam>,
        input: FeatureInput,
        oid: u32,
        set_index: usize,
    ) {
        let mut losses = Vec::new();
        resolve_feature_slot(
            oid,
            by_oid,
            input,
            &LinkCtx {
                function: "test",
                feature_oid: 1,
                input_name: "input",
                set_index,
            },
            op,
            &mut losses,
        );
        assert!(
            losses.is_empty(),
            "unexpected loss binding oid {oid}: {losses:?}"
        );
    }

    #[test]
    fn parameter_edits_propagate_through_ir_to_every_linked_input_with_unit_factor() {
        let def = ProductDefinitionId::compose(
            &cadmpeg_ir::identity_namespace!("solidedge", "model", "product-definition"),
            cadmpeg_ir::identity_key!("root"),
        );
        let mut ir = CadIr::empty();
        ir.model
            .product_definitions
            .push(cadmpeg_ir::products::ProductDefinition::root(
                def.clone(),
                cadmpeg_ir::products::ExternalDocument::default(),
            ));
        let mut by_oid = BTreeMap::new();
        let mm = unit_of(UnitSymbol::Mm);
        let rad = unit_of(UnitSymbol::Rad);
        let real = Unit::default();

        let specs: &[(u32, &str, Quantity, &Unit, f64, f64)] = &[
            (1, "ext_b", Quantity::LENGTH, &mm, 10.0, 22.5),
            (2, "ext_s", Quantity::LENGTH, &mm, 16.0, 30.0),
            (3, "rev_p", Quantity::ANGLE, &rad, 0.5, 0.9),
            (4, "rev_n", Quantity::ANGLE, &rad, 0.7, 1.1),
            (5, "fil_0", Quantity::LENGTH, &mm, 2.0, 3.5),
            (6, "fil_1", Quantity::LENGTH, &mm, 4.0, 5.5),
            (7, "h_d", Quantity::LENGTH, &mm, 6.0, 8.0),
            (8, "h_z", Quantity::LENGTH, &mm, 20.0, 25.0),
            (9, "h_cbd", Quantity::LENGTH, &mm, 12.0, 14.0),
            (10, "h_cbz", Quantity::LENGTH, &mm, 3.0, 4.5),
            (11, "h_csd", Quantity::LENGTH, &mm, 10.0, 11.5),
            (12, "h_csa", Quantity::ANGLE, &rad, 1.5, 1.2),
            (13, "h_td", Quantity::LENGTH, &mm, 14.0, 17.0),
            (14, "ch_1", Quantity::LENGTH, &mm, 1.0, 2.2),
            (15, "ch_2", Quantity::LENGTH, &mm, 2.0, 3.3),
            (16, "ch_a", Quantity::ANGLE, &rad, 0.8, 1.0),
            (17, "sh_t", Quantity::LENGTH, &mm, 2.5, 4.0),
            (18, "cf_e", Quantity::LENGTH, &mm, 40.0, 55.0),
            (19, "cf_r", Quantity::LENGTH, &mm, 1.5, 2.5),
            (20, "cf_t", Quantity::LENGTH, &mm, 2.0, 3.0),
            (21, "sc_x", Quantity::REAL, &real, 1.5, 2.0),
            (22, "sc_y", Quantity::REAL, &real, 2.0, 3.0),
            (23, "sc_z", Quantity::REAL, &real, 0.5, 1.25),
            (24, "h_pitch", Quantity::LENGTH, &mm, 4.5, 6.25),
            (25, "w_t", Quantity::LENGTH, &mm, 1.9, 3.2),
            (26, "b_r", Quantity::LENGTH, &mm, 1.0, 2.4),
            (27, "b_a", Quantity::ANGLE, &rad, 1.5, 1.1),
        ];
        for &(oid, name, qty, unit, initial, _) in specs {
            add_param(&mut ir, &mut by_oid, &def, (oid, name, qty, unit, initial));
        }

        let mut ops = vec![
            FeatureOperation::Extrude(Box::new(Extrude {
                profile: unread(),
                loops: None,
                direction: None,
                origin: None,
                span: Some(Span::Between {
                    start: Box::new(Limit::AtOrigin),
                    end: Box::new(Limit::Amount(Dimension::Literal(
                        Length::new(10.0).unwrap(),
                    ))),
                }),
                draft: None,
                fit: None,
                outside: None,
                sheet_cut: None,
                output: solid_out(),
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            })),
            FeatureOperation::Extrude(Box::new(Extrude {
                profile: unread(),
                loops: None,
                direction: None,
                origin: None,
                span: Some(Span::Symmetric {
                    amount: Some(Dimension::Literal(Length::new(16.0).unwrap())),
                    measure: Some(SymmetricMeasure::Total),
                    limit: None,
                }),
                draft: None,
                fit: None,
                outside: None,
                sheet_cut: None,
                output: solid_out(),
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            })),
            FeatureOperation::Revolve(Box::new(Revolve {
                profile: unread(),
                loops: None,
                axis: None,
                span: Some(Span::Between {
                    start: Box::new(Limit::AtOrigin),
                    end: Box::new(Limit::Amount(Dimension::Literal(Angle::new(0.5).unwrap()))),
                }),
                fit: None,
                output: solid_out(),
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            })),
            FeatureOperation::Revolve(Box::new(Revolve {
                profile: unread(),
                loops: None,
                axis: None,
                span: Some(Span::Between {
                    start: Box::new(Limit::AtOrigin),
                    end: Box::new(Limit::Amount(Dimension::Literal(Angle::new(-0.7).unwrap()))),
                }),
                fit: None,
                output: solid_out(),
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            })),
            FeatureOperation::Fillet(Box::new(Fillet {
                sets: [2.0, 4.0]
                    .into_iter()
                    .map(|r| FilletSet::Edges {
                        edges: unread(),
                        section: FilletSection {
                            size: Some(FilletSize::Radius(Dimension::Literal(
                                PositiveLength::new(r).unwrap(),
                            ))),
                            profile: None,
                            weight: None,
                        },
                        spine: None,
                        hold: [None, None],
                    })
                    .collect(),
                controls: BlendControls::default(),
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            })),
            FeatureOperation::Hole(Box::new(Hole {
                positions: HolePositions::Points {
                    points: unread(),
                    centers: None,
                },
                start: None,
                direction: None,
                shape: HoleShape::Bore(Bore {
                    diameter: Some(Dimension::Literal(PositiveLength::new(6.0).unwrap())),
                    head: Some(HoleHead::Counterbore {
                        diameter: Some(Dimension::Literal(PositiveLength::new(12.0).unwrap())),
                        depth: Some(Dimension::Literal(PositiveLength::new(3.0).unwrap())),
                    }),
                    taper: None,
                    bottom: None,
                    near_chamfer: None,
                    neck_chamfer: None,
                    far_chamfer: None,
                }),
                extent: Some(Limit::Amount(Dimension::Literal(
                    Length::new(20.0).unwrap(),
                ))),
                standard: None,
                thread: Some(ThreadSpec {
                    standard: None,
                    major_diameter: None,
                    minor_diameter: None,
                    pitch_diameter: None,
                    pitch: None,
                    hand: None,
                    length: Some(ThreadLength::Blind(Dimension::Literal(
                        PositiveLength::new(14.0).unwrap(),
                    ))),
                    modeled: None,
                }),
                targets: None,
                series: Vec::new(),
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            })),
            FeatureOperation::Hole(Box::new(Hole {
                positions: HolePositions::Points {
                    points: unread(),
                    centers: None,
                },
                start: None,
                direction: None,
                shape: HoleShape::Bore(Bore {
                    diameter: None,
                    head: Some(HoleHead::Countersink(Cone {
                        diameter: Some(Dimension::Literal(PositiveLength::new(10.0).unwrap())),
                        depth: None,
                        angle: Some(Dimension::Literal(InteriorAngle::new(1.5).unwrap())),
                    })),
                    taper: None,
                    bottom: None,
                    near_chamfer: None,
                    neck_chamfer: None,
                    far_chamfer: None,
                }),
                extent: Some(Limit::ThroughAll),
                standard: None,
                thread: None,
                targets: None,
                series: Vec::new(),
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            })),
            FeatureOperation::Chamfer(Box::new(Chamfer {
                sets: vec![ChamferSet {
                    edges: unread(),
                    size: Some(ChamferSize::Distances {
                        first: Some(Dimension::Literal(PositiveLength::new(1.0).unwrap())),
                        second: Some(Dimension::Literal(PositiveLength::new(2.0).unwrap())),
                    }),
                    reference: None,
                    flip: None,
                    measure: None,
                }],
                controls: BlendControls::default(),
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            })),
            FeatureOperation::Chamfer(Box::new(Chamfer {
                sets: vec![ChamferSet {
                    edges: unread(),
                    size: Some(ChamferSize::DistanceAngle {
                        distance: None,
                        angle: Some(Dimension::Literal(InteriorAngle::new(0.8).unwrap())),
                    }),
                    reference: None,
                    flip: None,
                    measure: None,
                }],
                controls: BlendControls::default(),
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            })),
            FeatureOperation::Shell(Box::new(ShellFeature {
                bodies: None,
                removed: unread(),
                thickness: Some(Thickness::OneSide {
                    value: Some(Dimension::Literal(PositiveLength::new(2.5).unwrap())),
                    side: None,
                }),
                faces: Vec::new(),
                join: None,
                face_meeting: None,
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            })),
            FeatureOperation::SheetMetal(Box::new(SheetMetal {
                kind: SheetMetalKind::ContourFlange {
                    profile: unread(),
                    edges: None,
                    width: None,
                    extent: Some(Span::Between {
                        start: Box::new(Limit::Amount(Dimension::Literal(
                            Length::new(40.0).unwrap(),
                        ))),
                        end: Box::new(Limit::AtOrigin),
                    }),
                    thickness: Some(Thickness::OneSide {
                        value: Some(Dimension::Literal(PositiveLength::new(2.0).unwrap())),
                        side: None,
                    }),
                    bend: BendSpec {
                        radius: Some(Dimension::Literal(NonNegativeLength::new(1.5).unwrap())),
                        radius_side: None,
                        relief: None,
                    },
                    vertex_bends: Vec::new(),
                    rule: None,
                },
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            })),
            FeatureOperation::TransformBodies(Box::new(TransformBodies {
                bodies: unread(),
                transformation: Transformation {
                    steps: vec![TransformStep::Scale {
                        center: None,
                        factors: Some(ScaleFactors::PerAxis {
                            factors: [
                                Some(Dimension::Literal(NonZeroReal::new(1.5).unwrap())),
                                Some(Dimension::Literal(NonZeroReal::new(2.0).unwrap())),
                                Some(Dimension::Literal(NonZeroReal::new(0.5).unwrap())),
                            ],
                            frame: None,
                        }),
                    }],
                    resolved: None,
                },
                mode: None,
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            })),
            FeatureOperation::HelicalSweep(Box::new(HelicalSweep {
                section: HelicalSection::Profile(unread()),
                helix: Helix {
                    placement: cadmpeg_ir::design::construction::Construction::default(),
                    start: None,
                    shape: HelixShape::Helix {
                        law: Some(HelixLaw::PitchHeight {
                            pitch: Some(Dimension::Literal(PositiveLength::new(4.5).unwrap())),
                            height: Some(Dimension::Literal(PositiveLength::new(18.0).unwrap())),
                        }),
                        taper: None,
                    },
                    hand: None,
                },
                output: solid_out(),
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            })),
            FeatureOperation::SheetMetal(Box::new(SheetMetal {
                kind: SheetMetalKind::Wall {
                    profile: unread(),
                    thickness: Some(Dimension::Literal(PositiveLength::new(1.9).unwrap())),
                    side: None,
                    rule: None,
                },
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            })),
            FeatureOperation::SheetMetal(Box::new(SheetMetal {
                kind: SheetMetalKind::Bend {
                    line: unread(),
                    angle: Some(Dimension::Literal(Angle::new(1.5).unwrap())),
                    radius: Some(Dimension::Literal(NonNegativeLength::new(1.0).unwrap())),
                    radius_side: None,
                    flat_length: None,
                    zone: None,
                    line_face: None,
                    fixed_side: None,
                },
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            })),
        ];

        bind_slot(&mut ops[0], &by_oid, FeatureInput::ExtrudeDepth, 1, 0);
        bind_slot(&mut ops[1], &by_oid, FeatureInput::ExtrudeDepth, 2, 0);
        bind_slot(&mut ops[2], &by_oid, FeatureInput::RevolveAngle, 3, 0);
        bind_slot(&mut ops[3], &by_oid, FeatureInput::RevolveAngle, 4, 0);
        bind_slot(&mut ops[4], &by_oid, FeatureInput::FilletRadius, 5, 0);
        bind_slot(&mut ops[4], &by_oid, FeatureInput::FilletRadius, 6, 1);
        bind_slot(&mut ops[5], &by_oid, FeatureInput::HoleDiameter, 7, 0);
        bind_slot(&mut ops[5], &by_oid, FeatureInput::HoleDepth, 8, 0);
        bind_slot(&mut ops[5], &by_oid, FeatureInput::HoleHeadDiameter, 9, 0);
        bind_slot(
            &mut ops[5],
            &by_oid,
            FeatureInput::HoleCounterboreDepth,
            10,
            0,
        );
        bind_slot(&mut ops[5], &by_oid, FeatureInput::HoleThreadDepth, 13, 0);
        bind_slot(&mut ops[6], &by_oid, FeatureInput::HoleHeadDiameter, 11, 0);
        bind_slot(
            &mut ops[6],
            &by_oid,
            FeatureInput::HoleCountersinkAngle,
            12,
            0,
        );
        bind_slot(&mut ops[7], &by_oid, FeatureInput::ChamferFirst, 14, 0);
        bind_slot(&mut ops[7], &by_oid, FeatureInput::ChamferSecond, 15, 0);
        bind_slot(&mut ops[8], &by_oid, FeatureInput::ChamferSecond, 16, 0);
        bind_slot(&mut ops[9], &by_oid, FeatureInput::ShellThickness, 17, 0);
        bind_slot(
            &mut ops[10],
            &by_oid,
            FeatureInput::ContourFlangeExtent,
            18,
            0,
        );
        bind_slot(
            &mut ops[10],
            &by_oid,
            FeatureInput::ContourFlangeBendRadius,
            19,
            0,
        );
        bind_slot(
            &mut ops[10],
            &by_oid,
            FeatureInput::ContourFlangeThickness,
            20,
            0,
        );
        bind_slot(&mut ops[11], &by_oid, FeatureInput::ScaleFactor(0), 21, 0);
        bind_slot(&mut ops[11], &by_oid, FeatureInput::ScaleFactor(1), 22, 0);
        bind_slot(&mut ops[11], &by_oid, FeatureInput::ScaleFactor(2), 23, 0);
        bind_slot(&mut ops[12], &by_oid, FeatureInput::HelixPitch, 24, 0);
        bind_slot(&mut ops[13], &by_oid, FeatureInput::WallThickness, 25, 0);
        bind_slot(&mut ops[14], &by_oid, FeatureInput::BendRadius, 26, 0);
        bind_slot(&mut ops[14], &by_oid, FeatureInput::BendAngle, 27, 0);

        let container_id = ContainerId::from(Identity::compose(
            &cadmpeg_ir::identity_namespace!("solidedge", "model", "container"),
            cadmpeg_ir::identity_key!("timeline"),
        ));
        let mut members = Vec::new();
        for (idx, operation) in ops.into_iter().enumerate() {
            let fid = crate::features::feature_id(u32::try_from(idx + 100).unwrap());
            members.push(Member::Feature(fid.clone()));
            ir.design.features.push(Feature {
                id: fid,
                name: None,
                suppressed: None,
                definition: FeatureDefinition {
                    operation,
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
        }
        ir.design.containers.push(Container::Ordered {
            id: container_id.clone(),
            name: None,
            kind: OrderedKind::Timeline,
            members,
            folders: Vec::new(),
            rollback: None,
            placement: None,
        });
        ir.design.scopes.push(DesignScope {
            definition: def,
            roots: vec![container_id],
            active_configuration: None,
            active_arrangements: std::collections::BTreeSet::new(),
            occurrences: BTreeMap::new(),
            current: Vec::new(),
            unproduced: std::collections::BTreeSet::new(),
            unstated: None,
        });

        let mut editor = ir.edit(&Strictness::default()).unwrap();
        for &(oid, _, _, unit, _, updated) in specs {
            editor
                .set_dimension(
                    &parameter_id(oid),
                    Literal::Number {
                        value: FiniteReal::new(updated).unwrap(),
                        unit: unit.clone(),
                    },
                )
                .unwrap();
        }
        drop(editor);

        let check = |actual: f64, expected: f64, label: &str| {
            assert!(
                (actual - expected).abs() <= EPS,
                "{label}: {actual} != {expected}"
            );
        };
        let f = &ir.design.features;
        let FeatureOperation::Extrude(e0) = &f[0].definition.operation else {
            panic!()
        };
        let Some(Span::Between { end, .. }) = &e0.span else {
            panic!()
        };
        let Limit::Amount(dim) = end.as_ref() else {
            panic!()
        };
        check(
            ir.dimension_value(dim).unwrap().unwrap().get(),
            22.5,
            "ext_b",
        );

        let FeatureOperation::Extrude(e1) = &f[1].definition.operation else {
            panic!()
        };
        let Some(Span::Symmetric {
            amount: Some(dim), ..
        }) = &e1.span
        else {
            panic!()
        };
        check(
            ir.dimension_value(dim).unwrap().unwrap().get(),
            30.0,
            "ext_s",
        );

        let FeatureOperation::Revolve(rp) = &f[2].definition.operation else {
            panic!()
        };
        let Some(Span::Between { end, .. }) = &rp.span else {
            panic!()
        };
        let Limit::Amount(dim) = end.as_ref() else {
            panic!()
        };
        check(
            ir.dimension_value(dim).unwrap().unwrap().get(),
            0.9,
            "rev_p",
        );

        let FeatureOperation::Revolve(rn) = &f[3].definition.operation else {
            panic!()
        };
        let Some(Span::Between { end, .. }) = &rn.span else {
            panic!()
        };
        let Limit::Amount(dim) = end.as_ref() else {
            panic!()
        };
        check(
            ir.dimension_value(dim).unwrap().unwrap().get(),
            -1.1,
            "rev_n",
        );

        let FeatureOperation::Fillet(fil) = &f[4].definition.operation else {
            panic!()
        };
        for (i, exp) in [(0, 3.5), (1, 5.5)] {
            let FilletSet::Edges { section, .. } = &fil.sets[i] else {
                panic!()
            };
            let Some(FilletSize::Radius(dim)) = &section.size else {
                panic!()
            };
            check(
                ir.dimension_value(dim).unwrap().unwrap().get(),
                exp,
                "fillet",
            );
        }

        let FeatureOperation::Hole(h0) = &f[5].definition.operation else {
            panic!()
        };
        let HoleShape::Bore(b0) = &h0.shape else {
            panic!()
        };
        check(
            ir.dimension_value(b0.diameter.as_ref().unwrap())
                .unwrap()
                .unwrap()
                .get(),
            8.0,
            "h_d",
        );
        let Some(Limit::Amount(dim)) = &h0.extent else {
            panic!()
        };
        check(ir.dimension_value(dim).unwrap().unwrap().get(), 25.0, "h_z");
        let Some(HoleHead::Counterbore {
            diameter: Some(cbd),
            depth: Some(cbz),
        }) = &b0.head
        else {
            panic!()
        };
        check(
            ir.dimension_value(cbd).unwrap().unwrap().get(),
            14.0,
            "h_cbd",
        );
        check(
            ir.dimension_value(cbz).unwrap().unwrap().get(),
            4.5,
            "h_cbz",
        );
        let Some(ThreadLength::Blind(td)) = &h0.thread.as_ref().unwrap().length else {
            panic!()
        };
        check(ir.dimension_value(td).unwrap().unwrap().get(), 17.0, "h_td");

        let FeatureOperation::Hole(h1) = &f[6].definition.operation else {
            panic!()
        };
        let HoleShape::Bore(b1) = &h1.shape else {
            panic!()
        };
        let Some(HoleHead::Countersink(cone)) = &b1.head else {
            panic!()
        };
        check(
            ir.dimension_value(cone.diameter.as_ref().unwrap())
                .unwrap()
                .unwrap()
                .get(),
            11.5,
            "h_csd",
        );
        check(
            ir.dimension_value(cone.angle.as_ref().unwrap())
                .unwrap()
                .unwrap()
                .get(),
            1.2,
            "h_csa",
        );

        let FeatureOperation::Chamfer(c0) = &f[7].definition.operation else {
            panic!()
        };
        let Some(ChamferSize::Distances {
            first: Some(c1),
            second: Some(c2),
        }) = &c0.sets[0].size
        else {
            panic!()
        };
        check(ir.dimension_value(c1).unwrap().unwrap().get(), 2.2, "ch_1");
        check(ir.dimension_value(c2).unwrap().unwrap().get(), 3.3, "ch_2");

        let FeatureOperation::Chamfer(c1) = &f[8].definition.operation else {
            panic!()
        };
        let Some(ChamferSize::DistanceAngle {
            angle: Some(ca), ..
        }) = &c1.sets[0].size
        else {
            panic!()
        };
        check(ir.dimension_value(ca).unwrap().unwrap().get(), 1.0, "ch_a");

        let FeatureOperation::Shell(sh) = &f[9].definition.operation else {
            panic!()
        };
        let Some(Thickness::OneSide {
            value: Some(st), ..
        }) = &sh.thickness
        else {
            panic!()
        };
        check(ir.dimension_value(st).unwrap().unwrap().get(), 4.0, "sh_t");

        let FeatureOperation::SheetMetal(sm) = &f[10].definition.operation else {
            panic!()
        };
        let SheetMetalKind::ContourFlange {
            extent,
            thickness,
            bend,
            ..
        } = &sm.kind
        else {
            panic!()
        };
        let Some(Span::Between { start, .. }) = extent else {
            panic!()
        };
        let Limit::Amount(dim) = start.as_ref() else {
            panic!()
        };
        check(
            ir.dimension_value(dim).unwrap().unwrap().get(),
            55.0,
            "cf_e",
        );
        check(
            ir.dimension_value(bend.radius.as_ref().unwrap())
                .unwrap()
                .unwrap()
                .get(),
            2.5,
            "cf_r",
        );
        let Some(Thickness::OneSide {
            value: Some(ct), ..
        }) = thickness
        else {
            panic!()
        };
        check(ir.dimension_value(ct).unwrap().unwrap().get(), 3.0, "cf_t");

        let FeatureOperation::TransformBodies(tr) = &f[11].definition.operation else {
            panic!()
        };
        let TransformStep::Scale {
            factors: Some(ScaleFactors::PerAxis { factors, .. }),
            ..
        } = &tr.transformation.steps[0]
        else {
            panic!()
        };
        for (i, exp) in [(0, 2.0), (1, 3.0), (2, 1.25)] {
            check(
                ir.dimension_value(factors[i].as_ref().unwrap())
                    .unwrap()
                    .unwrap()
                    .get(),
                exp,
                "scale",
            );
        }

        let FeatureOperation::HelicalSweep(hx) = &f[12].definition.operation else {
            panic!()
        };
        let HelixShape::Helix {
            law: Some(HelixLaw::PitchHeight {
                pitch: Some(hp), ..
            }),
            ..
        } = &hx.helix.shape
        else {
            panic!()
        };
        check(
            ir.dimension_value(hp).unwrap().unwrap().get(),
            6.25,
            "h_pitch",
        );

        let FeatureOperation::SheetMetal(wl) = &f[13].definition.operation else {
            panic!()
        };
        let SheetMetalKind::Wall {
            thickness: Some(wt),
            ..
        } = &wl.kind
        else {
            panic!()
        };
        check(ir.dimension_value(wt).unwrap().unwrap().get(), 3.2, "w_t");

        let FeatureOperation::SheetMetal(bd) = &f[14].definition.operation else {
            panic!()
        };
        let SheetMetalKind::Bend {
            radius: Some(br),
            angle: Some(ba),
            ..
        } = &bd.kind
        else {
            panic!()
        };
        check(ir.dimension_value(br).unwrap().unwrap().get(), 2.4, "b_r");
        check(ir.dimension_value(ba).unwrap().unwrap().get(), 1.1, "b_a");
    }

    #[test]
    fn zero_helix_pitch_parameter_is_skipped_without_mismatch() {
        let mut op = FeatureOperation::HelicalSweep(Box::new(HelicalSweep {
            section: HelicalSection::Profile(unread()),
            helix: Helix {
                placement: cadmpeg_ir::design::construction::Construction::default(),
                start: None,
                shape: HelixShape::Helix {
                    law: Some(HelixLaw::PitchHeight {
                        pitch: Some(Dimension::Literal(PositiveLength::new(40.0).unwrap())),
                        height: Some(Dimension::Literal(PositiveLength::new(200.0).unwrap())),
                    }),
                    taper: None,
                },
                hand: None,
            },
            output: solid_out(),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        }));
        let mut by_oid = BTreeMap::new();
        by_oid.insert(
            99,
            BoundParam {
                id: parameter_id(99),
                quantity: Some(Quantity::LENGTH),
                value: Some(0.0),
            },
        );
        let mut losses = Vec::new();
        resolve_feature_slot(
            99,
            &by_oid,
            FeatureInput::HelixPitch,
            &LinkCtx {
                function: "JMHelixProtrusionFunction",
                feature_oid: 1,
                input_name: "pitch",
                set_index: 0,
            },
            &mut op,
            &mut losses,
        );
        assert!(losses.is_empty(), "{losses:?}");
        let FeatureOperation::HelicalSweep(hx) = &op else {
            panic!()
        };
        assert!(matches!(
            &hx.helix.shape,
            HelixShape::Helix {
                law: Some(HelixLaw::PitchHeight {
                    pitch: Some(Dimension::Literal(p)),
                    ..
                }),
                ..
            } if (p.get() - 40.0).abs() <= EPS
        ));
    }
}
