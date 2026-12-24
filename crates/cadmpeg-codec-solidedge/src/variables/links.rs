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
use cadmpeg_ir::design::options::{SymmetricMeasure, Thickness};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

use super::BoundParam;
use crate::dressup::ROUND_STRIDE;
use crate::features::{construction_function, feature_id, function_span};
use crate::layout::{
    chamfer_slots, construction_extrude_slots, contour_slots, extent_slots, hole_slots,
    revolve_slots, round_slots, scale_body, thin_wall_slots,
};
use crate::loss::SolidEdgeLossCode;
use crate::proxy::PROXY_CLASS;
use crate::psm::{Cluster, Object, TypeTable};
use crate::sketches::{extrusion_profiles, LOFT_SECTION_STRIDE};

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
    RoundSetRadii,
}

#[derive(Clone, Copy)]
enum FeatureInput {
    ExtrudeDepth,
    RevolveAngle,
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
        function: "JMBaseContourFlangeFunction",
        offset: SlotOffset::Fixed(contour_slots::WIDTH),
        input: FeatureInput::ContourFlangeExtent,
        input_name: "extent distance",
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
        let Some((class_kind, function, end)) = feature_header(types, &object) else {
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
                        profiles
                            .len()
                            .checked_sub(1)?
                            .checked_mul(LOFT_SECTION_STRIDE)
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
                SlotOffset::RoundSetRadii => {
                    let count = round_set_count(cluster, types, &object, end);
                    for set_index in 0..count {
                        let Some(slot_oid) = count
                            .checked_mul(2)
                            .and_then(|twice| twice.checked_add(set_index))
                            .and_then(|slots| slots.checked_mul(ROUND_STRIDE))
                            .and_then(|rel| rel.checked_add(round_slots::RADIUS))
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

fn feature_header(
    types: &TypeTable,
    object: &Object<'_>,
) -> Option<(FeatureClassKind, String, usize)> {
    match types.class_name(object.form, object.flags)? {
        crate::extents::PART_CLASS => {
            let (function, end) = function_span(object)?;
            Some((FeatureClassKind::Part, function.clone(), end))
        }
        "CLSID_JMConstruction" => {
            let (function, end) = construction_function(object.bytes)?;
            Some((FeatureClassKind::Construction, function, end))
        }
        _ => None,
    }
}

fn round_set_count(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> usize {
    let mut count = 0_usize;
    while let Some(id) = count
        .checked_mul(ROUND_STRIDE)
        .and_then(|rel| rel.checked_add(round_slots::PROXY))
        .and_then(|after| end.checked_add(after))
        .and_then(|at| View::u32_le_at(object.bytes, at))
    {
        let is_proxy = cluster
            .object(id)
            .is_some_and(|found| types.class_name(found.form, found.flags) == Some(PROXY_CLASS));
        if !is_proxy {
            break;
        }
        count += 1;
    }
    count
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
