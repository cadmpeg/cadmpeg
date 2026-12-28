// SPDX-License-Identifier: Apache-2.0
//! Product-manufacturing information reference validation.

mod context;

pub use context::PmiContexts;
mod nominals;
mod tolerances;

#[cfg(test)]
mod tests;

use super::record_finding;
use cadmpeg_core::graph::keyed_cycles;
use cadmpeg_ir::design::parameter::Tolerance;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::index::identities::BorrowedIdentities;
use cadmpeg_ir::pmi::modifiers::ToleranceModifier;
use cadmpeg_ir::pmi::{
    DimensionModifier, MeasuredAlong, MeasuredIn, Movable, Placement, PmiDefinition,
    PmiDimensionKind, PmiTarget, PresentationForm, ViewElementRef,
};
use cadmpeg_ir::report::check::Ruled;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::transform::Transform;
use nominals::BoundParameters;
use std::collections::BTreeSet;

fn error(findings: &mut Vec<Finding>, annotation: &str, message: Ruled<'_>) {
    record_finding(
        findings,
        Check::Pmi,
        Severity::Error,
        Some(annotation),
        message,
    );
}

pub(super) fn check_pmi(ir: &CadIr, findings: &mut Vec<Finding>) {
    if ir.model.pmi.is_empty() {
        return;
    }
    let bound_parameters = BoundParameters::new(ir);
    let definitions = BorrowedIdentities::build(|add| {
        for annotation in &ir.model.pmi {
            add(annotation.id.as_str(), &annotation.definition);
        }
    });
    macro_rules! typed_identities {
        ($home:ident, $arena:ident) => {
            BorrowedIdentities::build(|add| {
                for item in &ir.$home.$arena {
                    add(item.id.as_str(), ());
                }
            })
        };
    }
    let mut known_framed = std::collections::HashSet::new();
    let bodies = typed_identities!(geometry, bodies);
    let faces = typed_identities!(geometry, faces);
    let edges = typed_identities!(geometry, edges);
    let vertices = typed_identities!(geometry, vertices);
    let points = typed_identities!(geometry, points);
    let curves = typed_identities!(geometry, curves);
    let products = typed_identities!(model, product_definitions);
    let occurrences = typed_identities!(model, occurrences);
    let surfaces = typed_identities!(geometry, surfaces);
    let subds = typed_identities!(geometry, subds);
    let tessellations = typed_identities!(model, tessellations);
    let features = BorrowedIdentities::build(|add| {
        for feature in &ir.design.features {
            add(feature.id.as_str(), ());
        }
    });
    let assets = BorrowedIdentities::build(|add| {
        for asset in &ir.model.assets {
            add(asset.id.as_str(), ());
        }
    });
    let drawings = BorrowedIdentities::build(|add| {
        for drawing in &ir.model.drawings {
            add(drawing.id.as_str(), drawing);
        }
    });
    let composites = ir.model.pmi.iter().filter_map(|annotation| {
        if let PmiDefinition::GeometricTolerance { composite_of, .. } = &annotation.definition {
            Some((
                annotation.id.as_str(),
                composite_of.iter().map(cadmpeg_ir::ids::PmiId::as_str),
            ))
        } else {
            None
        }
    });
    let composite_cycles: BTreeSet<&str> = keyed_cycles(composites).members().collect();
    let context = ir
        .model
        .pmi
        .iter()
        .any(|annotation| match &annotation.definition {
            PmiDefinition::Dimension(dimension) => matches!(
                dimension.tolerance,
                Some(cadmpeg_ir::design::parameter::Tolerance::General)
            ),
            PmiDefinition::DatumTarget {
                placement, movable, ..
            } => states_coordinates(placement.as_ref(), movable.as_ref()),
            _ => false,
        })
        .then(|| context::Context::new(ir));
    for annotation in &ir.model.pmi {
        for key in annotation
            .native_options
            .keys()
            .filter(|key| annotation.source_settings.contains_key(*key))
        {
            let key = key.as_str();
            error(
                findings,
                annotation.id.as_str(),
                cadmpeg_ir::rule!(
                    "pmi.key-both-native-options-source-settings",
                    "key {key:?} is in both native_options and source_settings of one record"
                ),
            );
        }
        let stated = annotation.unstated.is_none();
        let zone_targets = match &annotation.definition {
            PmiDefinition::GeometricTolerance { zones, .. } => zones
                .iter()
                .flat_map(|zone| &zone.projections)
                .flat_map(cadmpeg_ir::pmi::zones::ToleranceProjection::targets)
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        };
        let path_targets = match &annotation.definition {
            PmiDefinition::Dimension(dimension) => match &dimension.dimension {
                PmiDimensionKind::CurveLength { path } => path.as_slice(),
                _ => &[],
            },
            _ => &[],
        };
        let region = match &annotation.definition {
            PmiDefinition::DatumTarget { basis, .. } => basis.as_slice(),
            _ => &[],
        };
        let further = || {
            zone_targets
                .iter()
                .copied()
                .chain(path_targets)
                .chain(region)
        };
        let untoleranced: &[_] = match &annotation.definition {
            PmiDefinition::GeometricTolerance { .. } => &[],
            _ => &annotation.targets,
        };
        if untoleranced
            .iter()
            .chain(further())
            .any(|target| matches!(target.entity, PmiTarget::Annotation { .. }))
        {
            error(
                findings,
                annotation.id.as_str(),
                cadmpeg_ir::rule!(
                    "pmi.annotation-target-misplaced",
                    "annotation target is not a target of a geometric tolerance"
                ),
            );
        }
        for target in annotation.targets.iter().chain(further()) {
            let resolved = match &target.entity {
                PmiTarget::Body { body } => bodies.contains(body.as_str()),
                PmiTarget::Face { face } => faces.contains(face.as_str()),
                PmiTarget::Edge { edge } => edges.contains(edge.as_str()),
                PmiTarget::Vertex { vertex } => vertices.contains(vertex.as_str()),
                PmiTarget::Point { point } => points.contains(point.as_str()),
                PmiTarget::Curve { curve } => curves.contains(curve.as_str()),
                PmiTarget::Product { product } => products.contains(product.as_str()),
                PmiTarget::Occurrence { occurrence } => occurrences.contains(occurrence.as_str()),
                PmiTarget::Surface { surface } => surfaces.contains(surface.as_str()),
                PmiTarget::Subd { subd } => subds.contains(subd.as_str()),
                PmiTarget::Tessellation { tessellation } => {
                    tessellations.contains(tessellation.as_str())
                }
                PmiTarget::Annotation { annotation } => matches!(
                    definitions.get(annotation.as_str()).copied(),
                    Some(PmiDefinition::Dimension(_))
                ),
                PmiTarget::Feature { feature } => features.contains(feature.as_str()),
                PmiTarget::ViewElement { .. }
                | PmiTarget::External { .. }
                | PmiTarget::Unresolved { .. } => true,
            };
            if !resolved {
                record_finding(
                    findings,
                    Check::Pmi,
                    cadmpeg_ir::report::Severity::Error,
                    Some(annotation.id.as_str()),
                    cadmpeg_ir::rule!("pmi.unresolved-pmi-target", "{}", "unresolved PMI target"),
                );
            }
            if matches!(target.entity, PmiTarget::Annotation { .. }) && target.current().is_none() {
                error(
                    findings,
                    annotation.id.as_str(),
                    cadmpeg_ir::rule!(
                        "pmi.annotation-target-states-instance",
                        "annotation target states a path or a state"
                    ),
                );
            }
            if let PmiTarget::ViewElement { view, element } = &target.entity {
                if target.current().is_none() {
                    error(
                        findings,
                        annotation.id.as_str(),
                        cadmpeg_ir::rule!(
                            "pmi.view-element-states-instance",
                            "view element target states a path or a state"
                        ),
                    );
                }
                match drawings.get(view.as_str()).copied() {
                    Some(drawing) if drawing.accepts_view() => {
                        if let Some(ViewElementRef::Curve(index)) = element {
                            if !drawing.accepts_curve(*index) {
                                error(
                                    findings,
                                    annotation.id.as_str(),
                                    cadmpeg_ir::rule!(
                                        "pmi.view-element-curve-out-of-range",
                                        "view element curve is outside the view's curves"
                                    ),
                                );
                            }
                        }
                    }
                    _ => error(
                        findings,
                        annotation.id.as_str(),
                        cadmpeg_ir::rule!(
                            "pmi.view-element-names-no-view",
                            "view element names no view"
                        ),
                    ),
                }
            }
        }
        match &annotation.definition {
            PmiDefinition::DatumSystem { references } => {
                for reference in references {
                    if !matches!(
                        definitions.get(reference.datum.as_str()).copied(),
                        Some(PmiDefinition::Datum { .. })
                    ) {
                        record_finding(
                            findings,
                            Check::Pmi,
                            cadmpeg_ir::report::Severity::Error,
                            Some(annotation.id.as_str()),
                            cadmpeg_ir::rule!(
                                "pmi.unresolved-datum-reference",
                                "{}",
                                "unresolved datum reference"
                            ),
                        );
                    }
                }
            }
            PmiDefinition::GeometricTolerance {
                datum_system,
                tolerance,
                composite_of,
                magnitude,
                modifiers,
                displacement,
                maximum_upper,
                zones,
                ..
            } => {
                if let Some(id) = composite_of {
                    if !matches!(definitions.get(id.as_str()).copied(),
                        Some(PmiDefinition::GeometricTolerance { tolerance: parent, .. }) if parent == tolerance)
                    {
                        error(findings, annotation.id.as_str(), cadmpeg_ir::rule!(
                            "pmi.composite-tolerance-invalid-parent",
                            "composite tolerance names no geometric tolerance of the same characteristic"
                        ));
                    }
                    if composite_cycles.contains(annotation.id.as_str()) {
                        error(
                            findings,
                            annotation.id.as_str(),
                            cadmpeg_ir::rule!(
                                "pmi.composite-tolerance-cycle",
                                "composite tolerance links form a cycle"
                            ),
                        );
                    }
                }
                let invalid_maximum = maximum_upper.is_some_and(|maximum| {
                    magnitude.is_some_and(|magnitude| maximum.get() <= magnitude.get().value.get())
                        || !modifiers.iter().any(|modifier| {
                            matches!(
                                modifier,
                                ToleranceModifier::MaximumMaterialRequirement
                                    | ToleranceModifier::LeastMaterialRequirement
                            )
                        })
                });
                let zone_stated =
                    displacement.is_some() || maximum_upper.is_some() || !zones.is_empty();
                if (zone_stated
                    && magnitude.is_some_and(|magnitude| {
                        magnitude.get().quantity != cadmpeg_ir::pmi::PmiQuantity::Length
                    }))
                    || invalid_maximum
                {
                    record_finding(
                        findings,
                        Check::Pmi,
                        cadmpeg_ir::report::Severity::Error,
                        Some(annotation.id.as_str()),
                        cadmpeg_ir::rule!(
                            "pmi.inconsistent-geometric-tolerance-zone-constraints",
                            "inconsistent geometric tolerance-zone constraints"
                        ),
                    );
                }
                if modifiers
                    .iter()
                    .any(|modifier| matches!(modifier, ToleranceModifier::ProjectedZone { .. }))
                    && zones.iter().any(|zone| !zone.projections.is_empty())
                {
                    error(
                        findings,
                        annotation.id.as_str(),
                        cadmpeg_ir::rule!(
                            "pmi.projected-zone-stated-twice",
                            "tolerance states a projected zone as a modifier and as a projection"
                        ),
                    );
                }
                let mut projections = zones.iter().flat_map(|zone| &zone.projections);
                if stated && projections.any(|projection| projection.end.is_empty()) {
                    error(
                        findings,
                        annotation.id.as_str(),
                        cadmpeg_ir::rule!(
                            "pmi.projection-without-end",
                            "projected zone states no end"
                        ),
                    );
                }
                if let Some(id) = datum_system {
                    if !matches!(
                        definitions.get(id.as_str()).copied(),
                        Some(PmiDefinition::DatumSystem { .. })
                    ) {
                        record_finding(
                            findings,
                            Check::Pmi,
                            cadmpeg_ir::report::Severity::Error,
                            Some(annotation.id.as_str()),
                            cadmpeg_ir::rule!(
                                "pmi.unresolved-datum-system",
                                "unresolved datum system"
                            ),
                        );
                    }
                }
            }
            PmiDefinition::Dimension(dimension) => {
                if dimension.nominal_disagrees_with_kind() {
                    record_finding(
                        findings,
                        Check::Pmi,
                        cadmpeg_ir::report::Severity::Error,
                        Some(annotation.id.as_str()),
                        cadmpeg_ir::rule!(
                            "pmi.dimension-nominal-quantity-disagrees-kind",
                            "dimension nominal quantity disagrees with its kind"
                        ),
                    );
                }
                if dimension
                    .modifiers
                    .contains(&DimensionModifier::TheoreticallyExact)
                    && matches!(dimension.tolerance, None | Some(Tolerance::Basic))
                {
                    error(
                        findings,
                        annotation.id.as_str(),
                        cadmpeg_ir::rule!(
                            "pmi.theoretically-exact-without-other-tolerance",
                            "theoretically exact modifier occurs beside no tolerance but `Basic`"
                        ),
                    );
                }
                let id = annotation.id.as_str();
                nominals::check_bound_nominal(&bound_parameters, id, dimension, findings);
                tolerances::check_dimension_tolerance(id, dimension, findings);
                tolerances::check_dimension_statements(
                    stated.then_some(context.as_ref()).flatten(),
                    &bound_parameters,
                    annotation,
                    dimension,
                    findings,
                );
                if dimension.angle_selection.is_some() && !dimension.dimension.is_angular() {
                    error(
                        findings,
                        id,
                        cadmpeg_ir::rule!(
                            "pmi.angle-selection-not-angular",
                            "angle selection is stated on a dimension that is not an angle"
                        ),
                    );
                }
                if let Some(MeasuredIn::View(view)) = &dimension.measured {
                    if !drawings
                        .get(view.as_str())
                        .copied()
                        .is_some_and(cadmpeg_ir::drawings::Drawing::accepts_view)
                    {
                        error(
                            findings,
                            id,
                            cadmpeg_ir::rule!(
                                "pmi.measured-in-names-no-view",
                                "measured view names no view"
                            ),
                        );
                    }
                }
                if let Some(MeasuredIn::Sheet(sheet)) = &dimension.measured {
                    if !drawings
                        .get(sheet.as_str())
                        .copied()
                        .is_some_and(cadmpeg_ir::drawings::Drawing::accepts_sheet)
                    {
                        error(
                            findings,
                            id,
                            cadmpeg_ir::rule!(
                                "pmi.measured-in-names-no-sheet",
                                "measured sheet names no sheet"
                            ),
                        );
                    }
                    if matches!(dimension.along, Some(MeasuredAlong::Direction(_))) {
                        error(
                            findings,
                            id,
                            cadmpeg_ir::rule!(
                                "pmi.model-direction-on-sheet",
                                "model direction is stated and the dimension measures a sheet"
                            ),
                        );
                    }
                }
                if let Some(side) = dimension.first_side {
                    if !dimension.dimension.admits_first_side() {
                        error(
                            findings,
                            id,
                            cadmpeg_ir::rule!(
                                "pmi.first-side-on-other-kind",
                                "first side is stated on a dimension kind that has none"
                            ),
                        );
                    }
                    if stated
                        && usize::try_from(side.get())
                            .map_or(true, |side| side >= annotation.targets.len())
                    {
                        error(
                            findings,
                            id,
                            cadmpeg_ir::rule!(
                                "pmi.first-side-out-of-range",
                                "first side is not less than the target count"
                            ),
                        );
                    }
                }
                if stated
                    && matches!(
                        dimension.along,
                        Some(MeasuredAlong::SheetX | MeasuredAlong::SheetY)
                    )
                    && !matches!(
                        dimension.measured,
                        Some(MeasuredIn::View(_) | MeasuredIn::Sheet(_))
                    )
                {
                    error(
                        findings,
                        id,
                        cadmpeg_ir::rule!(
                            "pmi.sheet-axis-without-view-or-sheet",
                            "sheet axis is stated and the dimension measures no view or sheet"
                        ),
                    );
                }
            }
            PmiDefinition::Presentation(presentation) => {
                for id in &presentation.semantics {
                    if !definitions.contains(id.as_str()) {
                        record_finding(
                            findings,
                            Check::Pmi,
                            cadmpeg_ir::report::Severity::Error,
                            Some(annotation.id.as_str()),
                            cadmpeg_ir::rule!(
                                "pmi.unresolved-semantic-annotation",
                                "unresolved semantic annotation"
                            ),
                        );
                        break;
                    }
                }
                for curve in &presentation.curves {
                    if !curves.contains(curve.as_str()) {
                        error(
                            findings,
                            annotation.id.as_str(),
                            cadmpeg_ir::rule!(
                                "pmi.unresolved-curve",
                                "presentation curve names no curve"
                            ),
                        );
                        break;
                    }
                }
                for asset in &presentation.assets {
                    if !assets.contains(asset.as_str()) {
                        error(
                            findings,
                            annotation.id.as_str(),
                            cadmpeg_ir::rule!(
                                "pmi.unresolved-asset",
                                "presentation asset names no asset"
                            ),
                        );
                        break;
                    }
                }
                check_placement(
                    annotation.id.as_str(),
                    presentation,
                    stated,
                    &definitions,
                    &drawings,
                    &mut known_framed,
                    findings,
                );
                if let Some(PresentationForm::Dimension(display)) = &presentation.form {
                    if display.anchors.len() > 2 {
                        error(
                            findings,
                            annotation.id.as_str(),
                            cadmpeg_ir::rule!(
                                "pmi.dimension-anchors-exceed-two",
                                "dimension display states more than two anchors"
                            ),
                        );
                    }
                    if (display.negated.is_some() || display.line_directions.is_some())
                        && presentation.semantics.iter().any(|semantic| {
                            matches!(
                                definitions.get(semantic.as_str()).copied(),
                                Some(PmiDefinition::Dimension(dimension))
                                    if dimension.dimension.is_angular()
                            )
                        })
                    {
                        error(
                            findings,
                            annotation.id.as_str(),
                            cadmpeg_ir::rule!(
                                "pmi.negated-or-line-directions-on-angular",
                                "negated or line directions are stated on an angular dimension"
                            ),
                        );
                    }
                }
            }
            PmiDefinition::Datum { .. } => {}
            PmiDefinition::Note { text } => {
                if text.is_empty() {
                    error(
                        findings,
                        annotation.id.as_str(),
                        cadmpeg_ir::rule!("pmi.note-without-text", "note states no text"),
                    );
                }
            }
            PmiDefinition::DatumTarget {
                datum,
                placement,
                movable,
                ..
            } => {
                let definition = context
                    .as_ref()
                    .and_then(|context| context.of_datum_target(annotation));
                if stated
                    && states_coordinates(placement.as_ref(), movable.as_ref())
                    && definition.is_none()
                {
                    error(
                        findings,
                        annotation.id.as_str(),
                        cadmpeg_ir::rule!(
                            "pmi.datum-target-coordinates-without-context",
                            "datum target states coordinates and no one definition gives their frame"
                        ),
                    );
                }
                let is_datum = |id: &cadmpeg_ir::ids::PmiId| {
                    matches!(
                        definitions.get(id.as_str()).copied(),
                        Some(PmiDefinition::Datum { .. })
                    )
                };
                if datum.as_ref().is_some_and(|id| !is_datum(id)) {
                    error(
                        findings,
                        annotation.id.as_str(),
                        cadmpeg_ir::rule!(
                            "pmi.datum-target-names-no-datum",
                            "datum target names no datum"
                        ),
                    );
                }
                if placement
                    .as_ref()
                    .is_some_and(|placement| !placement.is_proper_rigid())
                {
                    error(
                        findings,
                        annotation.id.as_str(),
                        cadmpeg_ir::rule!(
                            "pmi.datum-target-placement-not-rigid",
                            "datum target placement is not a proper rigid transform"
                        ),
                    );
                }
            }
        }
    }
}

fn states_coordinates(placement: Option<&Transform>, movable: Option<&Movable>) -> bool {
    placement.is_some() || movable.is_some_and(|movable| movable.direction.is_some())
}

fn states_two_dimensional(presentation: &cadmpeg_ir::pmi::Presentation) -> bool {
    let placed = match &presentation.placement {
        Some(
            Placement::Plane { at, rotation, .. }
            | Placement::Drawing { at, rotation, .. }
            | Placement::Annotation { at, rotation, .. },
        ) => at.is_some() || rotation.is_some(),
        Some(Placement::Point(_)) | None => false,
    };
    if placed {
        return true;
    }
    match &presentation.form {
        Some(PresentationForm::Dimension(display)) => {
            display.line_directions.is_some()
                || display.line_at.is_some()
                || !display.anchors.is_empty()
        }
        Some(PresentationForm::Balloon { tip }) => tip.is_some(),
        Some(PresentationForm::Leader { path }) => !path.is_empty(),
        Some(
            PresentationForm::Note
            | PresentationForm::Symbol
            | PresentationForm::Image
            | PresentationForm::CenterMark { .. },
        )
        | None => false,
    }
}

struct FrameLookup<'a, 'b> {
    definitions: &'b BorrowedIdentities<'b, &'a PmiDefinition>,
    drawings: &'b BorrowedIdentities<'b, &'a cadmpeg_ir::drawings::Drawing>,
    known_framed: &'b mut std::collections::HashSet<&'a str>,
}

fn check_placement<'a>(
    owner: &'a str,
    presentation: &'a cadmpeg_ir::pmi::Presentation,
    stated: bool,
    definitions: &BorrowedIdentities<'_, &'a PmiDefinition>,
    drawings: &BorrowedIdentities<'_, &'a cadmpeg_ir::drawings::Drawing>,
    known_framed: &mut std::collections::HashSet<&'a str>,
    findings: &mut Vec<Finding>,
) {
    let framed = match &presentation.placement {
        Some(Placement::Plane { plane, .. }) => {
            if !plane.is_proper_rigid() {
                error(
                    findings,
                    owner,
                    cadmpeg_ir::rule!(
                        "pmi.placement-plane-not-rigid",
                        "placement plane is not a proper rigid transform"
                    ),
                );
            }
            plane.is_proper_rigid()
        }
        Some(Placement::Drawing { on, .. }) => {
            let framed = drawings
                .get(on.as_str())
                .copied()
                .is_some_and(cadmpeg_ir::drawings::Drawing::accepts_placement);
            if !framed {
                error(
                    findings,
                    owner,
                    cadmpeg_ir::rule!(
                        "pmi.placement-drawing-names-no-drawing",
                        "placement names no sheet, view, group, or clip"
                    ),
                );
            }
            framed
        }
        Some(Placement::Annotation { on, .. }) => {
            let mut seen = BTreeSet::from([owner]);
            let mut lookup = FrameLookup {
                definitions,
                drawings,
                known_framed,
            };
            referent_gives_frame(owner, on.as_str(), stated, &mut lookup, &mut seen, findings)
        }
        Some(Placement::Point(_)) | None => false,
    };
    if stated
        && !framed
        && !matches!(presentation.placement, Some(Placement::Annotation { .. }))
        && states_two_dimensional(presentation)
    {
        error(
            findings,
            owner,
            cadmpeg_ir::rule!(
                "pmi.two-dimensional-member-without-frame",
                "two-dimensional member is stated and the placement gives no frame"
            ),
        );
    }
}

fn referent_gives_frame<'a>(
    owner: &'a str,
    mut on: &'a str,
    stated: bool,
    lookup: &mut FrameLookup<'a, '_>,
    seen: &mut BTreeSet<&'a str>,
    findings: &mut Vec<Finding>,
) -> bool {
    loop {
        if lookup.known_framed.contains(on) {
            lookup.known_framed.extend(seen.iter().copied());
            return true;
        }
        if !seen.insert(on) {
            error(
                findings,
                owner,
                cadmpeg_ir::rule!(
                    "pmi.placement-annotation-cycle",
                    "placement annotation links form a cycle"
                ),
            );
            return false;
        }
        let Some(PmiDefinition::Presentation(presentation)) = lookup.definitions.get(on).copied()
        else {
            error(
                findings,
                owner,
                cadmpeg_ir::rule!(
                    "pmi.placement-annotation-names-no-presentation",
                    "placement names no presentation"
                ),
            );
            return false;
        };
        let framed = match &presentation.placement {
            Some(Placement::Plane { plane, .. }) => plane.is_proper_rigid(),
            Some(Placement::Drawing { on, .. }) => lookup
                .drawings
                .get(on.as_str())
                .copied()
                .is_some_and(cadmpeg_ir::drawings::Drawing::accepts_placement),
            Some(Placement::Annotation { on: next, .. }) => {
                on = next.as_str();
                continue;
            }
            Some(Placement::Point(_)) | None => false,
        };
        if framed {
            lookup.known_framed.extend(seen.iter().copied());
        } else if stated {
            error(
                findings,
                owner,
                cadmpeg_ir::rule!(
                    "pmi.placement-annotation-without-frame",
                    "placement annotation names a presentation that states no frame"
                ),
            );
        }
        return framed;
    }
}
