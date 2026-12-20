// SPDX-License-Identifier: Apache-2.0
//! The shared option types (§6): native keys, profiles and paths, outputs
//! and Booleans, spans and limits, and wall thicknesses.

use super::picks::{self, Class};
use super::{error, Site};
use crate::design::container::{Container, OrderedKind};
use crate::design::names::NameKind;
use crate::design::ops::shared::{Limit, Span};
use crate::design::options::{
    BodyForm, Boolean, BooleanOp, LimitOffset, NativeOptions, PathRef, ProfileRef, SheetOutput,
    SolidOutput, Solidify, SymmetricMeasure, Targets, Thickness,
};
use crate::report::check::Finding;
use crate::scalar::{Angle, Length};

use super::super::records::{DesignRecords, MemberKey};

/// No key is in both `native_options` and `source_settings` of one record.
pub(super) fn check_native_keys(
    native_keys: &[(&str, &NativeOptions, &NativeOptions)],
    findings: &mut Vec<Finding>,
) {
    for &(owner, native, settings) in native_keys {
        for key in native.keys().filter(|key| settings.contains_key(*key)) {
            let key = key.as_str();
            error(
                findings,
                owner,
                crate::rule!(
                    "design.key-both-native-options-source-settings",
                    "key {key:?} is in both native_options and source_settings of one record"
                ),
            );
        }
    }
}

/// A profile holds at least one pick or is `Unread`, and its picks target
/// what a profile can be made of.
pub(super) fn check_profile(
    site: Site<'_, '_>,
    field: &str,
    profile: &ProfileRef,
    findings: &mut Vec<Finding>,
) {
    if picks::is_empty(profile) {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.holds-no-pick-profile-holds-least",
                "{field} holds no pick; a profile holds at least one or is Unread"
            ),
        );
    }
    let allowed = |class: Class| {
        matches!(
            class,
            Class::Sketch
                | Class::SketchRegion
                | Class::SketchEntity
                | Class::SpatialSketchEntity
                | Class::FeatureResult
                | Class::Name(
                    NameKind::Face | NameKind::Edge | NameKind::Curve | NameKind::Surface
                )
        )
    };
    if let Some(class) = picks::refused(profile, allowed) {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.picks-no-profile-made",
                "{field} picks {class}, which no profile is made of"
            ),
        );
    }
}

/// A path holds at least one pick or is `Unread`, and its picks target
/// curves.
pub(super) fn check_path(
    site: Site<'_, '_>,
    field: &str,
    path: &PathRef,
    findings: &mut Vec<Finding>,
) {
    if picks::is_empty(path) {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.holds-no-pick-path-holds-least",
                "{field} holds no pick; a path holds at least one or is Unread"
            ),
        );
    }
    let allowed = |class: Class| {
        matches!(
            class,
            Class::Sketch
                | Class::SketchEntity
                | Class::SpatialSketchEntity
                | Class::FeatureResult
                | Class::Name(NameKind::Edge | NameKind::Curve)
        )
    };
    if let Some(class) = picks::refused(path, allowed) {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.picks-no-path-made",
                "{field} picks {class}, which no path is made of"
            ),
        );
    }
}

/// Where a `Boolean` occurs.
#[derive(Clone, Copy)]
pub(super) enum BooleanAt<'a> {
    /// In a `SolidOutput`, with its body form.
    Solid(Option<&'a BodyForm>),
    /// In a `SheetOutput`, with its solidification.
    Sheet(Option<&'a Solidify>),
    /// A feature's own `boolean` or `targets`, outside an output.
    Own,
}

/// The operation whose `SolidOutput` holds a `ThinWall`.
#[derive(Clone, Copy)]
pub(super) enum WallOwner<'a> {
    /// An extrude, with its span.
    Extrude(Option<&'a Span<Length>>),
    /// Any other operation.
    Other,
}

pub(super) fn check_solid_output(
    index: &DesignRecords<'_>,
    site: Site<'_, '_>,
    output: &SolidOutput,
    owner: WallOwner<'_>,
    findings: &mut Vec<Finding>,
) {
    if let Some(boolean) = &output.boolean {
        check_boolean(
            index,
            site,
            boolean,
            BooleanAt::Solid(output.body.as_ref()),
            findings,
        );
    }
    if let Some(BodyForm::Thin(wall)) = &output.body {
        check_thickness(site, &wall.thickness, findings);
        if let Some(start) = &wall.start {
            check_thickness(site, start, findings);
            let two_sided = matches!(
                owner,
                WallOwner::Extrude(Some(Span::Between { start, .. }))
                    if !matches!(**start, Limit::AtOrigin)
            );
            if !two_sided {
                error(
                    findings,
                    site.entity,
                    crate::rule!(
                        "design.thinwall-start-occurs-only-two-sided-extrude",
                        "ThinWall.start occurs only in an extrude whose span is Between with a start that is not AtOrigin"
                    ),
                );
            }
        }
    }
}

pub(super) fn check_sheet_output(
    index: &DesignRecords<'_>,
    site: Site<'_, '_>,
    output: &SheetOutput,
    findings: &mut Vec<Finding>,
) {
    if let Some(boolean) = &output.boolean {
        check_boolean(
            index,
            site,
            boolean,
            BooleanAt::Sheet(output.solid.as_ref()),
            findings,
        );
    }
}

/// `Assemble` and `Compound` occur only in `Combine`; `Sew` only in a sheet
/// output; `Selected` targets pick bodies; a member of a
/// `Body` container names no targets.
pub(super) fn check_boolean(
    index: &DesignRecords<'_>,
    site: Site<'_, '_>,
    boolean: &Boolean,
    at: BooleanAt<'_>,
    findings: &mut Vec<Finding>,
) {
    let Boolean::Apply { op, targets } = boolean else {
        return;
    };
    match op {
        BooleanOp::Assemble | BooleanOp::Compound => error(
            findings,
            site.entity,
            crate::rule!(
                "design.boolean-op-occurs-only-combine-op",
                "Boolean op {} occurs only as a Combine's op",
                op_name(op)
            ),
        ),
        BooleanOp::Sew => {
            let sheet = match at {
                BooleanAt::Solid(body) => matches!(body, None | Some(BodyForm::Sheet)),
                BooleanAt::Sheet(solid) => matches!(solid, None | Some(Solidify::Sheet)),
                BooleanAt::Own => false,
            };
            if !sheet {
                error(
                    findings,
                    site.entity,
                    crate::rule!(
                        "design.sew-occurs-only-output-result-sheet",
                        "Sew occurs only in an output whose result is a sheet"
                    ),
                );
            }
        }
        _ => {}
    }
    check_targets(index, site, targets.as_ref(), findings);
}

pub(super) fn check_targets(
    index: &DesignRecords<'_>,
    site: Site<'_, '_>,
    targets: Option<&Targets>,
    findings: &mut Vec<Finding>,
) {
    let body_member = in_body_container(index, site.feature);
    let Some(targets) = targets else {
        let partly_read = index
            .features
            .get(site.feature)
            .is_some_and(|feature| feature.unstated.is_some());
        if body_member == Some(false) && !site.assembly && !partly_read {
            error(
                findings,
                site.entity,
                crate::rule!(
                    "design.targets-none-feature-no-body-member",
                    "targets is None on a feature that is no member of a Body container and no assembly feature"
                ),
            );
        }
        return;
    };
    if let Targets::Selected(selection) = targets {
        if let Some(class) = picks::refused(selection, picks::is_body) {
            error(
                findings,
                site.entity,
                crate::rule!(
                    "design.targets-selected-picks-picks-resolve-bodies",
                    "Targets::Selected picks {class}; its picks resolve to bodies"
                ),
            );
        }
    }
    if body_member == Some(true) {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.member-body-container-states-targets-target",
                "a member of a Body container states targets; its target is its body"
            ),
        );
    }
}

/// Whether the feature is a member of a `Body` container. `None` where no
/// container lists it, or its container does not state its kind.
fn in_body_container(index: &DesignRecords<'_>, feature: &str) -> Option<bool> {
    let parent = index.parents.get(&MemberKey::Feature(feature))?;
    match index.containers.get(parent)? {
        Container::Ordered { kind, .. } => Some(matches!(kind, OrderedKind::Body)),
        Container::Unordered { .. } => Some(false),
        Container::Unstated { .. } => None,
    }
}

const fn op_name(op: &BooleanOp) -> &'static str {
    match op {
        BooleanOp::Join => "Join",
        BooleanOp::Cut => "Cut",
        BooleanOp::Intersect => "Intersect",
        BooleanOp::Assemble => "Assemble",
        BooleanOp::Sew => "Sew",
        BooleanOp::Compound => "Compound",
        BooleanOp::Native(_) => "Native",
    }
}

/// A length span: its limits, and a nonzero symmetric amount.
pub(super) fn check_length_span(
    site: Site<'_, '_>,
    field: &str,
    span: &Span<Length>,
    findings: &mut Vec<Finding>,
) {
    match span {
        Span::Between { start, end } => {
            check_between(site, field, start, end, findings);
            check_limit(site, field, start, false, findings);
            check_limit(site, field, end, false, findings);
        }
        Span::Symmetric {
            amount,
            measure,
            limit,
        } => {
            if let Some(limit) = limit {
                check_symmetric_limit(
                    site,
                    field,
                    amount.is_some(),
                    measure.is_some(),
                    limit,
                    false,
                    findings,
                );
            } else {
                site.bound(findings, |values| {
                    (values.get(amount.as_ref()?)?.get() == 0.0)
                        .then(|| format!("{field} is a symmetric span of zero"))
                });
            }
        }
    }
}

/// An angular span: its limits, two angles at most 2π in total, and a
/// symmetric amount that is not zero and at most π per side or 2π in total,
/// each within the angular tolerance.
pub(super) fn check_angle_span(
    index: &DesignRecords<'_>,
    site: Site<'_, '_>,
    field: &str,
    span: &Span<Angle>,
    findings: &mut Vec<Finding>,
) {
    let past = |angle: f64, most: f64| angle.abs() - most > index.ir.tolerances.angular.get();
    match span {
        Span::Between { start, end } => {
            check_between(site, field, start, end, findings);
            check_limit(site, field, start, true, findings);
            check_limit(site, field, end, true, findings);
            site.bound(findings, |values| {
                let mut total = 0.0;
                for limit in [start, end] {
                    total += match &**limit {
                        Limit::AtOrigin => 0.0,
                        Limit::Amount(amount) => values.get(amount)?.get(),
                        _ => return None,
                    };
                }
                past(total, std::f64::consts::TAU).then(|| {
                    format!("{field} is an angular span of {total}; a span is at most 2π in total")
                })
            });
        }
        Span::Symmetric {
            amount,
            measure,
            limit,
        } => {
            if let Some(limit) = limit {
                check_symmetric_limit(
                    site,
                    field,
                    amount.is_some(),
                    measure.is_some(),
                    limit,
                    true,
                    findings,
                );
            } else {
                let most = match measure {
                    Some(SymmetricMeasure::PerSide) => std::f64::consts::PI,
                    Some(SymmetricMeasure::Total) | None => std::f64::consts::TAU,
                };
                site.bound(findings, |values| {
                    let value = values.get(amount.as_ref()?)?.get();
                    (value == 0.0 || past(value, most)).then(|| {
                        format!("{field} is a symmetric angular span of {value}; an amount is nonzero and at most π per side or 2π in total")
                    })
                });
            }
        }
    }
}

fn check_symmetric_limit<Q>(
    site: Site<'_, '_>,
    field: &str,
    has_amount: bool,
    has_measure: bool,
    limit: &Limit<Q>,
    angular: bool,
    findings: &mut Vec<Finding>,
) {
    if has_amount || has_measure {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.span-symmetric-states-both-limit-and-amount",
                "{field} is a Span::Symmetric stating both limit and amount or measure"
            ),
        );
    }
    if matches!(limit, Limit::AtOrigin | Limit::Amount(_)) {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.span-symmetric-limit-invalid",
                "{field} is a Span::Symmetric with an AtOrigin or Amount limit"
            ),
        );
    }
    check_limit(site, field, limit, angular, findings);
}

fn check_between<Q>(
    site: Site<'_, '_>,
    field: &str,
    start: &Limit<Q>,
    end: &Limit<Q>,
    findings: &mut Vec<Finding>,
) {
    if matches!((start, end), (Limit::AtOrigin, Limit::AtOrigin)) {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.span-between-atorigin-both-start-end",
                "{field} is a Span::Between with AtOrigin at both start and end"
            ),
        );
    }
}

/// `ToGeometry` targets faces, surfaces, or bodies, and `far` only bodies;
/// `LimitOffset::Angle` occurs only in an angular limit and `Translated`
/// only in a length limit.
pub(super) fn check_limit<Q>(
    site: Site<'_, '_>,
    field: &str,
    limit: &Limit<Q>,
    angular: bool,
    findings: &mut Vec<Finding>,
) {
    let Limit::ToGeometry {
        target,
        offset,
        far,
        ..
    } = limit
    else {
        return;
    };
    let allowed = |class: Class| {
        matches!(
            class,
            Class::Name(NameKind::Face | NameKind::Surface | NameKind::Body)
                | Class::FeatureResult
                | Class::ContainerResult
        )
    };
    if let Some(class) = picks::refused(target, allowed) {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.togeometry-target-picks-picks-faces-surfaces",
                "{field} ToGeometry.target picks {class}; it picks faces, surfaces, or bodies"
            ),
        );
    }
    if far.is_some() && picks::refused(target, picks::is_body).is_some() {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.togeometry-far-occurs-only-where-target",
                "{field} ToGeometry.far occurs only where target picks bodies"
            ),
        );
    }
    match offset {
        Some(LimitOffset::Angle(_)) if !angular => error(
            findings,
            site.entity,
            crate::rule!(
                "design.limitoffset-angle-occurs-only-angular-limit",
                "{field} LimitOffset::Angle occurs only in an angular limit"
            ),
        ),
        Some(LimitOffset::Translated(_)) if angular => error(
            findings,
            site.entity,
            crate::rule!(
                "design.limitoffset-translated-occurs-only-length-limit",
                "{field} LimitOffset::Translated occurs only in a length limit"
            ),
        ),
        _ => {}
    }
}

/// Two `Offsets` sum to a positive wall.
pub(super) fn check_thickness(
    site: Site<'_, '_>,
    thickness: &Thickness,
    findings: &mut Vec<Finding>,
) {
    if let Thickness::Offsets { outside, inside } = thickness {
        site.bound(findings, |values| {
            (values.get(outside.as_ref()?)?.get() + values.get(inside.as_ref()?)?.get() <= 0.0)
                .then(|| "Thickness::Offsets has outside + inside not above zero".to_owned())
        });
    }
}
