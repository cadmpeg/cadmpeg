// SPDX-License-Identifier: Apache-2.0
//! Focused validation checks for carriers parameterization.

use crate::index::identities::BorrowedIdentities;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use crate::document::CadIr;
use crate::geometry::pcurve::PcurveGeometry;
use crate::geometry::procedural_curves::ProceduralCurveDefinition;
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::geometry::{CurveGeometry, SolvedCurveGeometry};
use crate::report::{
    check::{Check, Finding},
    Severity,
};

const EPS_CARRIERS_PARAMETERIZATION_PERIODIC_PCURVE_SPAN: f64 = 1.0e-12;
const EPS_CARRIERS_PARAMETERIZATION_CHECK_PARAMETER_DOMAINS_E9: f64 = 1.0e-9;
const EPS_CARRIERS_PARAMETERIZATION_PARAMETER_IN_DOMAIN_E12: f64 = 1.0e-12;

fn collect_law_curves<'a, R, V, P>(
    expression: &'a crate::geometry::laws::LawExpression<R, V, P>,
    curves: &mut BorrowedIdentities<'a>,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    let _depth = ctx.enter_nested("carrier law nesting")?;

    match expression {
        crate::geometry::laws::LawExpression::Edge { curve, .. } => {
            curves.insert_unique(curve.id.as_str(), ());
        }
        crate::geometry::laws::LawExpression::Algebraic { operands, .. } => {
            for operand in operands {
                collect_law_curves(operand, curves, ctx)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// The surfaces, curves, pcurves, and points of `ir`'s geometry that no
/// record reaches, as [`check_carrier_reachability`] reaches them. A
/// fragment states none, since its carriers may be reached from outside it.
pub(crate) fn unreached_carriers(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
) -> Result<std::collections::BTreeSet<String>, CodecError> {
    if ir.fragment {
        return Ok(std::collections::BTreeSet::new());
    }
    let mut findings = Vec::new();
    check_carrier_reachability(
        ctx,
        crate::native::view::NativeView::new(ir, None),
        &ir.geometry,
        &mut findings,
    )?;
    let orphan = crate::rule_name!("carriers_parameterization.orphan-carrier");
    Ok(findings
        .into_iter()
        .filter(|finding| finding.rule == orphan)
        .filter_map(|finding| finding.entity)
        .collect())
}

/// Every surface, curve, pcurve, and point carrier of `geometry` is reached:
/// by a record of `geometry`, or by an appearance binding, a presentation
/// layer item, or a native link of `view`'s document.
pub(super) fn check_carrier_reachability(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    view: crate::native::view::NativeView<'_>,
    geometry: &crate::document::Topology,
    findings: &mut Vec<Finding>,
) -> Result<(), cadmpeg_core::CodecError> {
    let ir = view.ir;
    // NativeLinks reports malformed link fields. Read each source link here so
    // one malformed record cannot erase reachability from the other records.
    // The links are collected first: a product record parses them from its
    // text, and the identity sets below borrow them.
    let mut unknown_links = Vec::new();
    view.for_each(|_, arena, records| {
        if arena == "unknowns" {
            for record in records.records() {
                unknown_links.extend(record.links());
            }
        }
    });
    let mut surfaces = BorrowedIdentities::new();
    let mut curves = BorrowedIdentities::new();
    let mut pcurves = BorrowedIdentities::new();
    let mut points = BorrowedIdentities::new();
    for face in &geometry.faces {
        surfaces.insert_unique(face.surface.as_str(), ());
        for wire in &face.non_boundary_wires {
            for edge in &wire.edges {
                for use_ in &edge.pcurves {
                    pcurves.insert_unique(use_.pcurve.as_str(), ());
                }
            }
        }
    }
    for edge in &geometry.edges {
        if let Some(curve) = edge.curve() {
            curves.insert_unique(curve.as_str(), ());
        }
    }
    for coedge in &geometry.coedges {
        if let Some(use_) = &coedge.use_curve {
            curves.insert_unique(use_.curve.as_str(), ());
        }
        for use_ in &coedge.pcurves {
            pcurves.insert_unique(use_.pcurve.as_str(), ());
        }
    }
    for surface in &geometry.surfaces {
        if surface.source_object.is_some() {
            surfaces.insert_unique(surface.id.as_str(), ());
        }
    }
    for curve in &geometry.curves {
        if curve.source_object.is_some() {
            curves.insert_unique(curve.id.as_str(), ());
        }
    }
    for loop_ in &geometry.loops {
        for use_ in loop_.vertex_pcurves() {
            pcurves.insert_unique(use_.pcurve.as_str(), ());
        }
    }
    for surface in &geometry.procedural_surfaces {
        if let ProceduralSurfaceDefinition::CurveBounded {
            boundary_pcurves, ..
        } = surface.definition()
        {
            pcurves.extend_unique(
                boundary_pcurves
                    .iter()
                    .map(super::super::ids::PcurveId::as_str),
            );
        }
    }
    for vertex in &geometry.vertices {
        points.insert_unique(vertex.point.as_str(), ());
    }
    for point in &geometry.points {
        if point.source_object.is_some() {
            points.insert_unique(point.id.as_str(), ());
        }
    }
    let surface_owners = BorrowedIdentities::build(|add| {
        for surface in &geometry.surfaces {
            if let Some(procedural) = surface.geometry.procedural_construction() {
                add(procedural.as_str(), &surface.id);
            }
        }
    });
    let curve_owners = BorrowedIdentities::build(|add| {
        for curve in &geometry.curves {
            if let Some(procedural) = curve.geometry.procedural_construction() {
                add(procedural.as_str(), &curve.id);
            }
        }
    });
    for binding in &ir.model.appearance_bindings {
        match &binding.target.entity {
            crate::appearance::AppearanceTarget::Surface(id) => {
                surfaces.insert_unique(id.as_str(), ());
            }
            crate::appearance::AppearanceTarget::Curve(id) => {
                curves.insert_unique(id.as_str(), ());
            }
            crate::appearance::AppearanceTarget::Point(id) => {
                points.insert_unique(id.as_str(), ());
            }
            _ => {}
        }
    }

    for item in ir
        .model
        .presentation_layers
        .iter()
        .flat_map(|layer| &layer.items)
    {
        match &item.entity {
            crate::presentation::PresentationItem::Surface { surface } => {
                surfaces.insert_unique(surface.as_str(), ());
            }
            crate::presentation::PresentationItem::Curve { curve } => {
                curves.insert_unique(curve.as_str(), ());
            }
            crate::presentation::PresentationItem::Point { point } => {
                points.insert_unique(point.as_str(), ());
            }
            _ => {}
        }
    }

    for procedural in &geometry.procedural_surfaces {
        if let Some(surface) = surface_owners.get_unique(procedural.id.as_str()).copied() {
            surfaces.insert_unique(surface.as_str(), ());
        }
        match procedural.definition() {
            ProceduralSurfaceDefinition::Exact(..) => {}
            ProceduralSurfaceDefinition::Compound(definition_payload) => {
                let components = definition_payload.components();

                surfaces.extend_unique(
                    components
                        .iter()
                        .map(|component| component.component.as_str()),
                );
            }
            ProceduralSurfaceDefinition::SubSurface(definition_payload) => {
                let support = definition_payload.support();
                {
                    surfaces.insert_unique(support.as_str(), ());
                }
            }
            ProceduralSurfaceDefinition::Taper(definition_payload) => {
                let support = definition_payload.support();
                let reference = definition_payload.reference();
                {
                    surfaces.insert_unique(support.as_str(), ());
                    curves.insert_unique(reference.as_str(), ());
                }
            }
            ProceduralSurfaceDefinition::Loft(definition_payload) => {
                let sections = definition_payload.sections();

                for entry in sections.iter().flat_map(|section| &section.entries) {
                    if let Some(curve) = &entry.path.path {
                        curves.insert_unique(curve.id.as_str(), ());
                    }
                    curves.extend_unique(
                        entry
                            .path
                            .auxiliaries
                            .iter()
                            .map(super::super::ids::CurveId::as_str),
                    );
                    for member in &entry.profile {
                        curves.insert_unique(member.profile.id.as_str(), ());
                        if let Some(surface) = member.form.surface() {
                            surfaces.insert_unique(surface.as_str(), ());
                        }
                    }
                }
            }
            ProceduralSurfaceDefinition::CompoundLoft(definition_payload) => {
                let construction = definition_payload.construction();

                let mut extra_scales = [None, None];
                match &construction.tail {
                    crate::geometry::lofts::CompoundLoftTail::Six { scale, curve, .. } => {
                        extra_scales[0] = Some(scale.as_ref());
                        curves.insert_unique(curve.as_str(), ());
                    }
                    crate::geometry::lofts::CompoundLoftTail::Seven {
                        first_scale,
                        second_scale,
                        ..
                    } => {
                        extra_scales[0] = first_scale.as_deref();
                        extra_scales[1] = Some(second_scale.as_ref());
                    }
                    crate::geometry::lofts::CompoundLoftTail::Zero { direction, .. } => {
                        if let crate::geometry::lofts::CompoundLoftDirection::Curve {
                            curve, ..
                        } = direction
                        {
                            curves.insert_unique(curve.as_str(), ());
                        }
                    }
                }
                for scale in construction
                    .scales
                    .as_slice()
                    .iter()
                    .chain(extra_scales.into_iter().flatten())
                {
                    curves.insert_unique(scale.path.as_str(), ());
                    curves.extend_unique(
                        scale
                            .auxiliaries
                            .iter()
                            .map(super::super::ids::CurveId::as_str),
                    );
                    for member in &scale.members {
                        curves.insert_unique(member.curve.as_str(), ());
                        surfaces.insert_unique(member.data.surface.as_str(), ());
                    }
                }
            }
            ProceduralSurfaceDefinition::ScaledCompoundLoft(definition_payload) => {
                let construction = definition_payload.construction();

                let mut extra_scales = [None, None];
                match &construction.branch {
                    crate::geometry::lofts::ScaledCompoundLoftBranch::ExtendedVector {
                        first_scale,
                        second_scale,
                        ..
                    } => {
                        extra_scales[0] = first_scale.as_deref();
                        extra_scales[1] = Some(second_scale.as_ref());
                    }
                    crate::geometry::lofts::ScaledCompoundLoftBranch::ExtendedCurve {
                        scale,
                        curve,
                        ..
                    } => {
                        extra_scales[0] = scale.as_deref();
                        curves.insert_unique(curve.as_str(), ());
                    }
                    crate::geometry::lofts::ScaledCompoundLoftBranch::Direct {
                        direction, ..
                    } => {
                        if let crate::geometry::lofts::CompoundLoftDirection::Curve {
                            curve, ..
                        } = direction
                        {
                            curves.insert_unique(curve.as_str(), ());
                        }
                    }
                }
                curves.insert_unique(construction.tail_curve.as_str(), ());
                for scale in construction
                    .scales
                    .as_slice()
                    .iter()
                    .chain(extra_scales.into_iter().flatten())
                {
                    curves.insert_unique(scale.path.as_str(), ());
                    curves.extend_unique(
                        scale
                            .auxiliaries
                            .iter()
                            .map(super::super::ids::CurveId::as_str),
                    );
                    for member in &scale.members {
                        curves.insert_unique(member.curve.as_str(), ());
                        surfaces.insert_unique(member.data.surface.as_str(), ());
                    }
                }
            }
            ProceduralSurfaceDefinition::Skin(definition_payload) => {
                let construction = definition_payload.construction();
                match &construction.layout {
                    crate::geometry::skin_surfaces::SkinSurfaceLayout::Profiles {
                        profiles,
                        path,
                        ..
                    } => {
                        curves.insert_unique(path.as_str(), ());
                        for profile in profiles {
                            curves.insert_unique(profile.curve.as_str(), ());
                            surfaces.insert_unique(profile.data.surface.as_str(), ());
                        }
                    }
                    crate::geometry::skin_surfaces::SkinSurfaceLayout::Compact {
                        curve,
                        secondary_curve,
                        ..
                    } => {
                        curves.insert_unique(curve.as_str(), ());
                        curves.insert_unique(secondary_curve.as_str(), ());
                    }
                }
                curves.insert_unique(construction.parameter_curve.as_str(), ());
                for variable in construction.formula.variables() {
                    collect_law_curves(variable, &mut curves, ctx)?;
                }
            }
            ProceduralSurfaceDefinition::Law(definition_payload) => {
                let construction = definition_payload.construction();
                for formula in
                    std::iter::once(&construction.primary).chain(&construction.additional)
                {
                    for variable in formula.variables() {
                        collect_law_curves(variable, &mut curves, ctx)?;
                    }
                }
            }
            ProceduralSurfaceDefinition::Net(definition_payload) => {
                let construction = definition_payload.construction();

                for entry in construction
                    .sections
                    .iter()
                    .flat_map(|section| &section.entries)
                {
                    if let Some(curve) = &entry.path.path {
                        curves.insert_unique(curve.id.as_str(), ());
                    }
                    curves.extend_unique(
                        entry
                            .path
                            .auxiliaries
                            .iter()
                            .map(super::super::ids::CurveId::as_str),
                    );
                    for member in &entry.profile {
                        curves.insert_unique(member.profile.id.as_str(), ());
                        if let Some(surface) = member.form.surface() {
                            surfaces.insert_unique(surface.as_str(), ());
                        }
                    }
                }
                for formula in construction.formulas.iter() {
                    for variable in formula.variables() {
                        collect_law_curves(variable, &mut curves, ctx)?;
                    }
                }
            }
            ProceduralSurfaceDefinition::G2Blend(definition_payload) => {
                let construction = definition_payload.construction();

                for side in [&construction.first, &construction.second] {
                    surfaces.insert_unique(side.surface.as_str(), ());
                    curves.insert_unique(side.curve.as_str(), ());
                }
                surfaces.insert_unique(construction.second_exact_surface.as_str(), ());
                curves.insert_unique(construction.center_curve.as_str(), ());
                if let crate::geometry::blends::G2BlendFirstShape::Full {
                    support: Some(support),
                } = &construction.first_shape
                {
                    surfaces.insert_unique(support.surface.as_str(), ());
                }
            }
            ProceduralSurfaceDefinition::VariableBlend(definition_payload) => {
                let construction = definition_payload.construction();

                for side in &construction.sides {
                    if let Some(surface) = &side.surface {
                        surfaces.insert_unique(surface.surface.as_str(), ());
                    }
                    if let Some(curve) = &side.curve {
                        curves.insert_unique(curve.curve.as_str(), ());
                    }
                }
                curves.insert_unique(construction.slice.as_str(), ());
                curves.extend_unique(
                    [
                        construction
                            .secondary_curve
                            .as_ref()
                            .map(|curve| &curve.curve),
                        construction.post_curve.as_ref(),
                    ]
                    .into_iter()
                    .flatten()
                    .map(super::super::ids::CurveId::as_str),
                );
            }
            ProceduralSurfaceDefinition::RevisionCompoundLoft { construction } => {
                for member in construction.base_profile().iter().chain(
                    construction
                        .entries()
                        .iter()
                        .flat_map(|entry| &entry.profile),
                ) {
                    curves.insert_unique(member.profile.id.as_str(), ());
                    if let Some(surface) = member.form.surface() {
                        surfaces.insert_unique(surface.as_str(), ());
                    }
                }
                for path in std::iter::once(construction.base_path())
                    .chain(construction.entries().iter().map(|entry| &entry.path))
                {
                    if let Some(curve) = &path.path {
                        curves.insert_unique(curve.id.as_str(), ());
                    }
                    curves.extend_unique(
                        path.auxiliaries
                            .iter()
                            .map(super::super::ids::CurveId::as_str),
                    );
                }
                curves.extend_unique(
                    [
                        match construction.direction() {
                            crate::geometry::lofts::CompoundLoftDirection::Vector { .. } => None,
                            crate::geometry::lofts::CompoundLoftDirection::Curve {
                                curve, ..
                            } => Some(curve),
                        },
                        construction.tail().curve(),
                    ]
                    .into_iter()
                    .flatten()
                    .map(super::super::ids::CurveId::as_str),
                );
            }
            ProceduralSurfaceDefinition::RevisionG2Blend { construction } => {
                for side in construction.sides() {
                    if let Some(surface) = &side.surface {
                        surfaces.insert_unique(surface.surface.as_str(), ());
                    }
                    if let Some(curve) = &side.curve {
                        curves.insert_unique(curve.curve.as_str(), ());
                    }
                }
                curves.insert_unique(construction.center().as_str(), ());
            }
            ProceduralSurfaceDefinition::VertexBlend(definition_payload) => {
                let construction = definition_payload.construction();

                for boundary in &construction.boundaries {
                    match &boundary.geometry {
                        crate::geometry::blends::VertexBlendBoundaryGeometry::Circle {
                            curve,
                            ..
                        }
                        | crate::geometry::blends::VertexBlendBoundaryGeometry::Plane {
                            curve,
                            ..
                        } => {
                            curves.insert_unique(curve.as_str(), ());
                        }
                        crate::geometry::blends::VertexBlendBoundaryGeometry::Pcurve {
                            surface,
                            ..
                        } => {
                            surfaces.insert_unique(surface.as_str(), ());
                        }
                        crate::geometry::blends::VertexBlendBoundaryGeometry::Degenerate {
                            ..
                        } => {}
                    }
                }
            }
            ProceduralSurfaceDefinition::Extrusion(definition_payload) => {
                let directrix = definition_payload.directrix();
                {
                    curves.insert_unique(directrix.as_str(), ());
                }
            }
            ProceduralSurfaceDefinition::LinearSweep(definition_payload) => {
                curves.insert_unique(definition_payload.directrix().as_str(), ());
            }
            ProceduralSurfaceDefinition::Revolution(definition_payload) => {
                let directrix = definition_payload.directrix();
                {
                    curves.insert_unique(directrix.as_str(), ());
                }
            }
            ProceduralSurfaceDefinition::AxisRevolution(definition_payload) => {
                curves.insert_unique(definition_payload.directrix().as_str(), ());
            }
            ProceduralSurfaceDefinition::Sweep(definition_payload) => {
                let profile = definition_payload.profile();
                let spine = definition_payload.spine();
                let native = definition_payload.native();
                curves.extend_unique([profile.as_str(), spine.as_str()]);
                if let Some(native) = native {
                    let formulas = match &native.layout {
                        crate::geometry::sweep_surfaces::SweepSurfaceLayout::ProfileFirst {
                            formulas,
                            ..
                        } => formulas.as_slice(),
                        crate::geometry::sweep_surfaces::SweepSurfaceLayout::ExplicitFormula {
                            formula,
                            ..
                        } => std::slice::from_ref(formula),
                        crate::geometry::sweep_surfaces::SweepSurfaceLayout::ExplicitGuide {
                            guide_curve,
                            ..
                        } => {
                            curves.insert_unique(guide_curve.as_str(), ());
                            &[]
                        }
                        crate::geometry::sweep_surfaces::SweepSurfaceLayout::ExplicitSurface {
                            support_surface,
                            auxiliary_curve,
                            ..
                        } => {
                            surfaces.insert_unique(support_surface.as_str(), ());
                            if let Some(curve) = auxiliary_curve {
                                curves.insert_unique(curve.as_str(), ());
                            }
                            &[]
                        }
                        crate::geometry::sweep_surfaces::SweepSurfaceLayout::LawDriven {
                            first_law,
                            second_law,
                            formula,
                            ..
                        } => {
                            collect_law_curves(first_law, &mut curves, ctx)?;
                            collect_law_curves(second_law, &mut curves, ctx)?;
                            std::slice::from_ref(formula)
                        }
                    };
                    for formula in formulas {
                        for variable in formula.variables() {
                            collect_law_curves(variable, &mut curves, ctx)?;
                        }
                    }
                }
            }
            ProceduralSurfaceDefinition::Offset(definition_payload) => {
                let support = definition_payload.support();
                {
                    surfaces.insert_unique(support.as_str(), ());
                }
            }
            ProceduralSurfaceDefinition::Replica {
                source: support, ..
            } => {
                surfaces.insert_unique(support.as_str(), ());
            }
            ProceduralSurfaceDefinition::Subset(definition_payload) => {
                let support = definition_payload.support();
                {
                    surfaces.insert_unique(support.as_str(), ());
                }
            }
            ProceduralSurfaceDefinition::ParallelOffset(definition_payload) => {
                let support = definition_payload.support();
                {
                    surfaces.insert_unique(support.as_str(), ());
                }
            }
            ProceduralSurfaceDefinition::Ruled { first, second, .. } => {
                curves.extend_unique([first.as_str(), second.as_str()]);
            }
            ProceduralSurfaceDefinition::Sum(definition_payload) => {
                curves.extend_unique([
                    definition_payload.first().as_str(),
                    definition_payload.second().as_str(),
                ]);
            }
            ProceduralSurfaceDefinition::Blend(definition_payload) => {
                let supports = definition_payload.supports();
                let spine = definition_payload.spine();
                let native = definition_payload.native();

                for support in supports.iter().flatten() {
                    surfaces.insert_unique(support.surface.as_str(), ());
                }
                if let Some(spine) = spine {
                    curves.insert_unique(spine.as_str(), ());
                }
                if let Some(native) = native {
                    curves.insert_unique(native.slice.as_str(), ());
                    for side in &native.sides {
                        if let Some(curve) = &side.curve {
                            curves.insert_unique(curve.curve.as_str(), ());
                        }
                        if let Some(surface) = &side.surface {
                            surfaces.insert_unique(surface.surface.as_str(), ());
                        }
                    }
                    if let Some(side) = &native.third {
                        curves.insert_unique(side.curve.as_str(), ());
                        surfaces.insert_unique(side.surface.as_str(), ());
                    }
                }
            }
            ProceduralSurfaceDefinition::RevisionSkin { construction } => {
                for entry in &construction.entries {
                    for member in &entry.members {
                        curves.insert_unique(member.curve.as_str(), ());
                    }
                    if let Some(path) = &entry.path {
                        curves.insert_unique(path.as_str(), ());
                    }
                    curves.extend_unique(entry.auxiliaries.iter().map(crate::ids::CurveId::as_str));
                }
            }
            ProceduralSurfaceDefinition::RollingBallJet(_)
            | ProceduralSurfaceDefinition::Helix { .. }
            | ProceduralSurfaceDefinition::TSpline { .. }
            | ProceduralSurfaceDefinition::DegenerateTorus { .. }
            | ProceduralSurfaceDefinition::Unknown { .. } => {}
            ProceduralSurfaceDefinition::CurveBounded {
                support,
                boundaries,
                ..
            } => {
                surfaces.insert_unique(support.as_str(), ());
                curves.extend_unique(boundaries.iter().map(super::super::ids::CurveId::as_str));
            }
            ProceduralSurfaceDefinition::Deformable(definition_payload) => {
                let construction = definition_payload.construction();

                surfaces.insert_unique(construction.support.as_str(), ());
                if let crate::geometry::deformable_surfaces::DeformableSurfaceData::SurfaceCurve {
                    surface,
                    curve,
                    ..
                }
                | crate::geometry::deformable_surfaces::DeformableSurfaceData::Full {
                    surface,
                    curve,
                    ..
                } = &construction.data
                {
                    surfaces.insert_unique(surface.as_str(), ());
                    curves.insert_unique(curve.as_str(), ());
                }
            }
        }
    }
    for procedural in &geometry.procedural_curves {
        if let Some(curve) = curve_owners.get_unique(procedural.id.as_str()).copied() {
            curves.insert_unique(curve.as_str(), ());
        }
        match procedural.definition() {
            ProceduralCurveDefinition::Exact { .. } | ProceduralCurveDefinition::Helix(_) => {}
            ProceduralCurveDefinition::Law {
                context,
                primary,
                additional,
                ..
            } => {
                for side in context.sides() {
                    if let Some(surface) = &side.surface {
                        surfaces.insert_unique(surface.as_str(), ());
                    }
                }
                for formula in std::iter::once(primary).chain(additional) {
                    for variable in formula.formula().variables() {
                        collect_law_curves(variable, &mut curves, ctx)?;
                    }
                }
            }
            ProceduralCurveDefinition::Compound(compound) => {
                let components = compound.components();

                curves.extend_unique(
                    components
                        .iter()
                        .map(|component| component.component.as_str()),
                );
            }
            ProceduralCurveDefinition::Intersection { context, .. } => {
                for side in context.sides() {
                    if let Some(surface) = &side.surface {
                        surfaces.insert_unique(surface.as_str(), ());
                    }
                }
            }
            ProceduralCurveDefinition::TolerantIntersection {
                construction: intersection,
                ..
            } => {
                let supports = intersection.supports();

                surfaces.extend_unique(supports.iter().map(super::super::ids::SurfaceId::as_str));
            }
            ProceduralCurveDefinition::ThreeSurfaceIntersection(definition_payload) => {
                let context = definition_payload.context();
                let third = definition_payload.third();

                for side in context.sides().iter().chain(std::iter::once(third)) {
                    if let Some(surface) = &side.surface {
                        surfaces.insert_unique(surface.as_str(), ());
                    }
                }
            }
            ProceduralCurveDefinition::SurfaceCurve { family, .. } => {
                for side in family.context().sides() {
                    if let Some(surface) = &side.surface {
                        surfaces.insert_unique(surface.as_str(), ());
                    }
                }
            }
            ProceduralCurveDefinition::Silhouette(definition_payload) => {
                surfaces.insert_unique(definition_payload.cast_surface().as_str(), ());
                for side in definition_payload.context().sides() {
                    if let Some(surface) = &side.surface {
                        surfaces.insert_unique(surface.as_str(), ());
                    }
                }
            }
            ProceduralCurveDefinition::SurfaceOffset(definition_payload) => {
                let context = definition_payload.context();
                let base = definition_payload.base();
                {
                    curves.insert_unique(base.as_str(), ());
                    for side in context.sides() {
                        if let Some(surface) = &side.surface {
                            surfaces.insert_unique(surface.as_str(), ());
                        }
                    }
                }
            }
            ProceduralCurveDefinition::Spring(definition_payload) => {
                let layout = definition_payload.layout();
                match layout {
                    crate::geometry::surface_curves::SpringLayout::ContextFirst {
                        supports,
                        ..
                    } => {
                        for support in supports {
                            if let crate::geometry::surface_curves::SpringSupport::Surface(
                                surface,
                            ) = support
                            {
                                surfaces.insert_unique(surface.as_str(), ());
                            }
                        }
                    }
                    crate::geometry::surface_curves::SpringLayout::CacheFirst {
                        context, ..
                    } => {
                        for side in context.sides() {
                            if let Some(surface) = &side.surface {
                                surfaces.insert_unique(surface.as_str(), ());
                            }
                        }
                    }
                }
            }
            ProceduralCurveDefinition::Deformable(definition_payload) => {
                let context = definition_payload.context();
                let source = definition_payload.source();
                {
                    if let crate::geometry::procedural_curves::DeformableCurveSource::Curve {
                        curve,
                    } = source
                    {
                        curves.insert_unique(curve.as_str(), ());
                    }
                    for side in context.sides() {
                        if let Some(surface) = &side.surface {
                            surfaces.insert_unique(surface.as_str(), ());
                        }
                    }
                }
            }
            ProceduralCurveDefinition::Projection(definition_payload) => {
                let context = definition_payload.context();
                let source = definition_payload.source();

                curves.insert_unique(source.as_str(), ());
                for side in context.sides() {
                    if let Some(surface) = &side.surface {
                        surfaces.insert_unique(surface.as_str(), ());
                    }
                }
            }
            ProceduralCurveDefinition::Offset(definition_payload) => {
                let source = definition_payload.source();
                let side = definition_payload.side();
                let range = definition_payload.range();
                {
                    curves.insert_unique(source.as_str(), ());
                    if let crate::geometry::curve_offsets::OffsetSide::Direction {
                        support: Some(support),
                        ..
                    } = side
                    {
                        surfaces.insert_unique(support.as_str(), ());
                    }
                    if let Some(crate::geometry::curve_offsets::CurveOffsetRange::Variable {
                        distance_law:
                            crate::geometry::curve_offsets::CurveOffsetDistanceLaw::Coordinate {
                                function,
                                ..
                            },
                        ..
                    }) = range
                    {
                        curves.insert_unique(function.as_str(), ());
                    }
                }
            }
            ProceduralCurveDefinition::SpatialOffset(definition_payload) => {
                let source = definition_payload.source();
                {
                    curves.insert_unique(source.as_str(), ());
                }
            }
            ProceduralCurveDefinition::TwoSidedOffset(definition_payload) => {
                let context = definition_payload.context();
                {
                    for side in context.sides() {
                        if let Some(surface) = &side.surface {
                            surfaces.insert_unique(surface.as_str(), ());
                        }
                    }
                }
            }
            ProceduralCurveDefinition::VectorOffset(definition_payload) => {
                let source = definition_payload.source();
                {
                    curves.insert_unique(source.as_str(), ());
                }
            }
            ProceduralCurveDefinition::Replica { source, .. } => {
                curves.insert_unique(source.as_str(), ());
            }
            ProceduralCurveDefinition::Subset(definition_payload) => {
                let source = definition_payload.source();
                {
                    curves.insert_unique(source.as_str(), ());
                }
            }
            ProceduralCurveDefinition::BlendSpine { blend_surface } => {
                if let Some(surface) = blend_surface {
                    surfaces.insert_unique(surface.as_str(), ());
                }
            }
            ProceduralCurveDefinition::Unknown { .. } => {}
        }
    }
    for link in &unknown_links {
        surfaces.insert_unique(link.as_ref(), ());
        curves.insert_unique(link.as_ref(), ());
    }
    let composite_segments = BorrowedIdentities::build(|add| {
        for curve in &geometry.curves {
            if let CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) =
                &curve.geometry
            {
                add(curve.id.as_str(), segments);
            }
        }
    });
    let mut reachable_curves = Vec::new();
    for curve in curves.identities() {
        reachable_curves.push(curve);
    }
    let mut next = 0;
    while let Some(curve) = reachable_curves.get(next).copied() {
        next += 1;
        if let Some(segments) = composite_segments.get(curve) {
            for segment in *segments {
                let identity = segment.curve.as_str();
                if curves.insert_unique(identity, ()) {
                    reachable_curves.push(identity);
                }
            }
        }
    }
    macro_rules! check_orphans {
        ($arena:ident, $reachable:ident, $kind:literal) => {
            for entity in &geometry.$arena {
                let id = entity.id.as_str();
                if !$reachable.contains(id) {
                    super::record_finding(
                        findings,
                        Check::CarrierReachability,
                        Severity::Error,
                        Some(id),
                        crate::rule!(
                            "carriers_parameterization.orphan-carrier",
                            "orphan {} carrier",
                            $kind
                        ),
                    );
                }
            }
        };
    }
    check_orphans!(surfaces, surfaces, "surface");
    check_orphans!(curves, curves, "curve");
    check_orphans!(pcurves, pcurves, "pcurve");
    check_orphans!(points, points, "point");

    Ok(())
}

pub(super) fn check_parameter_domains(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    findings: &mut Vec<Finding>,
) -> Result<(), cadmpeg_core::CodecError> {
    let curves = crate::index::identities::BorrowedIdentities::build(|add| {
        for curve in &ir.geometry.curves {
            add(curve.id.as_str(), &curve.geometry);
        }
    });
    let subset_spans = crate::index::identities::BorrowedIdentities::build(|add| {
        for procedural in &ir.geometry.procedural_curves {
            if let crate::geometry::procedural_curves::ProceduralCurveDefinition::Subset(subset) =
                procedural.definition()
            {
                add(procedural.id.as_str(), subset.parameter_range());
            }
        }
    });
    for edge in &ir.geometry.edges {
        let Some([start, end]) = edge.param_range().map(crate::units::FiniteVector::get) else {
            continue;
        };
        let subset_span = edge
            .curve()
            .and_then(|id| curves.get(id.as_str()))
            .and_then(|geometry| geometry.procedural_construction())
            .and_then(|construction| subset_spans.get(construction.as_str()))
            .map(|range| {
                let [first, last] = range.endpoints();
                last - first
            });
        if let Some(span) = subset_span {
            let tolerance =
                EPS_CARRIERS_PARAMETERIZATION_CHECK_PARAMETER_DOMAINS_E9 * span.abs().max(1.0);
            if start < -tolerance || end > span + tolerance {
                super::record_finding(
                    findings,
                    Check::ParameterDomain,
                    Severity::Error,
                    Some(edge.id.as_str()),
                    crate::rule!(
                        "carriers_parameterization.edge-parameter-range-outside-local-domain",
                        "edge parameter range [{start}, {end}] is outside the local domain \
                         [0, {span}] of its subset curve"
                    ),
                );
                // One finding per range: the subset's local domain is the one
                // its construction states, so its cache is not tested again.
                continue;
            }
        }
        let mut valid = true;
        let curve = match edge.curve() {
            Some(id) => curves.get(id.as_str()).copied(),
            None => None,
        };
        if let Some(curve) = curve {
            let tau = std::f64::consts::TAU;
            match curve {
                CurveGeometry::Solved(
                    SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_),
                ) => {
                    // Canonical periodic domain: the start angle wrapped into
                    // one turn, the sweep at most a full turn. An arc crossing
                    // the seam ends past `τ`. A full-period edge retains
                    // its serialized phase, which may use any equivalent
                    // angular branch.
                    let sweep = end - start;
                    let full_period = (sweep - tau).abs()
                        < EPS_CARRIERS_PARAMETERIZATION_CHECK_PARAMETER_DOMAINS_E9;
                    valid &= sweep
                        <= tau + EPS_CARRIERS_PARAMETERIZATION_CHECK_PARAMETER_DOMAINS_E9
                        && (full_period || (0.0..tau).contains(&start));
                }
                _ => {
                    valid &= curve_range_in_domain(
                        curve,
                        start,
                        end,
                        EPS_CARRIERS_PARAMETERIZATION_PARAMETER_IN_DOMAIN_E12,
                    );
                }
            }
        }
        if !valid {
            super::record_finding(
                findings,
                Check::ParameterDomain,
                Severity::Error,
                Some(edge.id.as_str()),
                crate::rule!(
                    "carriers_parameterization.edge-parameter-range-outside-canonical-carrier",
                    "edge parameter range is outside its canonical carrier domain"
                ),
            );
        }
    }
    let pcurves = crate::index::identities::BorrowedIdentities::build(|add| {
        for pcurve in &ir.geometry.pcurves {
            add(pcurve.id.as_str(), &pcurve.geometry);
        }
    });
    for coedge in &ir.geometry.coedges {
        if let Some(use_curve) = &coedge.use_curve {
            let [start, end] = use_curve.parameter_range.endpoints();
            match curves.get(use_curve.curve.as_str()).copied() {
                None => super::record_finding(
                    findings,
                    Check::ParameterDomain,
                    Severity::Error,
                    Some(coedge.id.as_str()),
                    crate::rule!(
                        "carriers_parameterization.coedge-use-curve-names-no-curve",
                        "coedge use-curve names no curve carrier"
                    ),
                ),
                Some(curve)
                    if !curve_range_in_domain(
                        curve,
                        start,
                        end,
                        EPS_CARRIERS_PARAMETERIZATION_CHECK_PARAMETER_DOMAINS_E9,
                    ) =>
                {
                    super::record_finding(
                        findings,
                        Check::ParameterDomain,
                        Severity::Error,
                        Some(coedge.id.as_str()),
                        crate::rule!(
                            "carriers_parameterization.coedge-use-curve-range-outside-carrier",
                            "coedge use-curve range [{start}, {end}] is outside its carrier domain"
                        ),
                    );
                }
                Some(_) => {}
            }
        }
    }
    let uses = ir
        .geometry
        .coedges
        .iter()
        .map(|coedge| (coedge.id.as_str(), "coedge", &coedge.pcurves))
        .chain(ir.geometry.faces.iter().flat_map(|face| {
            face.non_boundary_wires
                .iter()
                .flat_map(|wire| &wire.edges)
                .map(move |edge| (face.id.as_str(), "face edge-use", &edge.pcurves))
        }));
    for (owner, use_kind, pcurve_uses) in uses {
        for use_ in pcurve_uses {
            let Some([start, end]) = use_
                .parameter_range
                .map(crate::geometry::procedural_curves::DirectedParameterRange::endpoints)
            else {
                continue;
            };
            let geometry = pcurves.get(use_.pcurve.as_str()).copied();
            let mut valid = geometry.is_some();
            if let Some(geometry) = geometry {
                let domain = geometry
                    .parameter_domain(ctx)?
                    .map(crate::topology::IncreasingParameterInterval::endpoints);
                match domain {
                    Some(domain) if periodic_pcurve_domain(ctx, geometry)?.is_some() => {
                        valid &= periodic_pcurve_range_in_domain(start, end, domain);
                    }
                    Some([lower, upper]) => {
                        valid &= [start, end]
                            .into_iter()
                            .all(|value| parameter_in_domain(value, [lower, upper]));
                    }
                    None if pcurve_requires_bounded_domain(ctx, geometry)? => {
                        valid = false;
                    }
                    None => {}
                }
            }
            if !valid {
                super::record_finding(
                    findings,
                    Check::ParameterDomain,
                    Severity::Error,
                    Some(owner),
                    crate::rule!(
                        "carriers_parameterization.coedge-pcurve-range-outside-carrier-domain",
                        "{use_kind} pcurve range is outside its carrier domain"
                    ),
                );
            }
        }
    }
    Ok(())
}

fn periodic_pcurve_domain(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    geometry: &PcurveGeometry,
) -> Result<Option<crate::topology::IncreasingParameterInterval>, cadmpeg_core::decode::ResourceLimit>
{
    let _depth = ctx.enter_nested_limit("pcurve periodic domain nesting")?;
    Ok(match geometry {
        PcurveGeometry::Nurbs { nurbs } if nurbs.periodic() => geometry.parameter_domain(ctx)?,
        PcurveGeometry::PolarNurbs { nurbs } if nurbs.periodic() => {
            geometry.parameter_domain(ctx)?
        }
        PcurveGeometry::Transformed(placed) => periodic_pcurve_domain(ctx, placed.basis())?,
        PcurveGeometry::Offset(offset) => periodic_pcurve_domain(ctx, offset.basis())?,
        PcurveGeometry::Trimmed(trimmed)
            if trimmed.parameter_range().endpoints()[0]
                == trimmed.parameter_range().endpoints()[1] =>
        {
            periodic_pcurve_domain(ctx, trimmed.basis())?
        }
        _ => None,
    })
}

fn periodic_pcurve_range_in_domain(start: f64, end: f64, domain: [f64; 2]) -> bool {
    crate::topology::IncreasingParameterInterval::new(domain)
        .zip(crate::topology::IncreasingParameterInterval::new([
            start.min(end),
            start.max(end),
        ]))
        .is_some_and(|(domain, range)| {
            range
                .scaled_span()
                .quotient(domain.scaled_span())
                .is_ok_and(|ratio| {
                    ratio.get() <= 1.0 + EPS_CARRIERS_PARAMETERIZATION_PERIODIC_PCURVE_SPAN
                })
        })
}

/// Whether a parameter range lies in the domain of the geometry that
/// evaluates `curve`: a procedural carrier's cache, through every placement's
/// basis. A NURBS evaluates over its knot domain and a polyline between its
/// first and last sample parameters; the other kinds evaluate at every finite
/// parameter.
fn curve_range_in_domain(
    curve: &CurveGeometry,
    start: f64,
    end: f64,
    relative_tolerance: f64,
) -> bool {
    let mut evaluated = curve.solved();
    while let Some(SolvedCurveGeometry::Transformed(placed)) = evaluated {
        evaluated = Some(placed.basis());
    }
    match evaluated {
        Some(SolvedCurveGeometry::Nurbs(nurbs)) => {
            nurbs_range_in_domain(nurbs, start, end, relative_tolerance)
        }
        Some(SolvedCurveGeometry::Polyline(polyline)) => {
            let (Some(first), Some(last)) = (
                polyline.parameter_at(0),
                polyline
                    .point_count()
                    .checked_sub(1)
                    .and_then(|index| polyline.parameter_at(index)),
            ) else {
                return true;
            };
            let span = [first.get().min(last.get()), first.get().max(last.get())];
            [start, end]
                .into_iter()
                .all(|value| crate::math::parameter_in_domain(value, span, relative_tolerance))
        }
        _ => true,
    }
}

/// Whether a parameter range lies in a NURBS carrier's knot domain.
///
/// A periodic carrier admits any range no wider than one period, so a range
/// that crosses the seam is valid. A non-periodic carrier admits each end
/// within `relative_tolerance` of the domain width.
fn nurbs_range_in_domain(
    nurbs: &crate::geometry::nurbs::NurbsCurve,
    start: f64,
    end: f64,
    relative_tolerance: f64,
) -> bool {
    crate::eval::nurbs_curve_parameter_domain(nurbs).is_some_and(|domain| {
        let [lower, upper] = domain.endpoints();
        if !nurbs.periodic() {
            return crate::math::parameter_in_domain(start, [lower, upper], relative_tolerance)
                && crate::math::parameter_in_domain(end, [lower, upper], relative_tolerance);
        }
        let period = upper - lower;
        let tolerance = EPS_CARRIERS_PARAMETERIZATION_CHECK_PARAMETER_DOMAINS_E9
            .max(period.abs() * EPS_CARRIERS_PARAMETERIZATION_CHECK_PARAMETER_DOMAINS_E9);
        let span = end - start;
        let allowed = period + tolerance;
        if span.is_finite() && allowed.is_finite() {
            span <= allowed
        } else if start >= end {
            true
        } else {
            crate::topology::IncreasingParameterInterval::new([start, end]).is_some_and(|range| {
                range
                    .scaled_span()
                    .quotient(domain.scaled_span())
                    .is_ok_and(|ratio| {
                        ratio.get()
                            <= 1.0 + EPS_CARRIERS_PARAMETERIZATION_CHECK_PARAMETER_DOMAINS_E9
                    })
            })
        }
    })
}

fn parameter_in_domain(value: f64, domain: [f64; 2]) -> bool {
    crate::math::parameter_in_domain(
        value,
        domain,
        EPS_CARRIERS_PARAMETERIZATION_PARAMETER_IN_DOMAIN_E12,
    )
}

/// Whether a carrier that states no parameter domain is defective.
///
/// [`PcurveGeometry::parameter_domain`] answers `None`
/// for two different reasons, and only one of them is a defect. An analytic
/// carrier has no bounded domain because it has none to state. A NURBS carrier
/// always has one, so a `None` there means the knot vector cannot yield an
/// evaluable interval and any declared use range over it is unusable.
///
/// The three nesting carriers keep their basis's answer. A placement and an
/// offset keep the basis's parameterization outright. A trim reaches this
/// question only with equal endpoints, where it states no interval of its own
/// and the basis's parameterization governs — the same fallback
/// `PcurveGeometry::parameter_domain` takes. So an unusable NURBS is reported under any
/// mixture of wrappers exactly as it is reported bare.
///
/// The match is exhaustive, so a new pcurve variant states its answer here.
/// Each nested carrier visit counts against the caller session's recursion depth.
fn pcurve_requires_bounded_domain(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    geometry: &PcurveGeometry,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    let _depth = ctx.enter_nested_limit("pcurve bounded domain nesting")?;

    Ok(match geometry {
        PcurveGeometry::Nurbs { .. } | PcurveGeometry::PolarNurbs { .. } => true,
        PcurveGeometry::Transformed(placed) => pcurve_requires_bounded_domain(ctx, placed.basis())?,
        PcurveGeometry::Trimmed(trimmed_pcurve) => {
            pcurve_requires_bounded_domain(ctx, trimmed_pcurve.basis())?
        }
        PcurveGeometry::Offset(offset_pcurve) => {
            pcurve_requires_bounded_domain(ctx, offset_pcurve.basis())?
        }
        PcurveGeometry::Line(_) => false,
        PcurveGeometry::SphericalGreatCircle(_) => false,
        PcurveGeometry::Circle(_) => false,
        PcurveGeometry::Ellipse(_) => false,
        PcurveGeometry::Harmonic(_) => false,
        PcurveGeometry::Parabola(_) => false,
        PcurveGeometry::Hyperbola(_) => false,
        PcurveGeometry::Hyperbolic(_) => false,
        PcurveGeometry::PolarHarmonic(_) => false,
    })
}

#[cfg(test)]
mod tests;
