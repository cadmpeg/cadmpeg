// SPDX-License-Identifier: Apache-2.0
//! Typed design operations projected from decoded `FreeCAD` features.

mod dressup;
mod extrude;
mod helical_sweep;
mod hole;
mod loft;
mod pattern;
mod pipe;
mod revolve;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{
    kinds, AxisValue, Construction, ConstructionInput, FrameValue, InputReference,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{NameKind, NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::body::Combine;
use cadmpeg_ir::design::ops::shared::ToolDisposition;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{Sketch, SketchPlane};
use cadmpeg_ir::design::ops::swept::{
    Extrude, ExtrudeDirection, ExtrudeDraft, ExtrudeOrigin, HoleDraft, Revolve,
};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, LimitOffset, LoopNesting, NativeOption, SolidOutput,
    SymmetricMeasure, Targets,
};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner, ParameterValue};
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, NativeOwner, OrderedSelection, PickTarget, Picked, Picks,
    RuleTerm, Selection, SelectionRule,
};
use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::features::{
    Feature, FeatureDefinition, FeatureId, FeatureOperation as OldOperation,
};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::units::UnitVector3;

use crate::design::operand::{ReadBoolean, ReadLink, ReadProfile, ReadSelection, ReadTarget};
use crate::design::operation::ReadOperation;
use crate::loss::FreecadLossCode;

const PROFILE_NORMAL_PARALLEL_TOLERANCE: f64 = 1e-9;

fn face_maker_loops(class: &str) -> Option<LoopNesting> {
    match class {
        "Part::FaceMakerSimple" => Some(LoopNesting::Independent),
        "Part::FaceMakerCheese" | "Part::FaceMakerExtrusion" => Some(LoopNesting::OneLevel),
        "Part::FaceMakerBullseye" => Some(LoopNesting::Alternate),
        "Part::FaceMakerRing" => Some(LoopNesting::EveryLevel),
        _ => None,
    }
}

/// The targets of a feature: the Body's own for its member, anchored `Input`,
/// and unread outside a Body.
fn targets(anchor: &Anchor) -> Option<Targets> {
    (*anchor != Anchor::Input).then(|| Targets::unread(anchor.clone()))
}

fn boolean(
    op: cadmpeg_ir::features::operation_settings::BooleanOp,
    anchor: &Anchor,
) -> Option<Boolean> {
    let apply = |op| Boolean::Apply {
        op,
        targets: targets(anchor),
    };
    match op {
        cadmpeg_ir::features::operation_settings::BooleanOp::NewBody => Some(Boolean::NewBody),
        cadmpeg_ir::features::operation_settings::BooleanOp::Join => Some(apply(BooleanOp::Join)),
        cadmpeg_ir::features::operation_settings::BooleanOp::Cut => Some(apply(BooleanOp::Cut)),
        cadmpeg_ir::features::operation_settings::BooleanOp::Intersect => {
            Some(apply(BooleanOp::Intersect))
        }
        cadmpeg_ir::features::operation_settings::BooleanOp::Unresolved => None,
    }
}

fn stated_boolean(op: ReadBoolean, anchor: &Anchor) -> Boolean {
    let apply = |op| Boolean::Apply {
        op,
        targets: targets(anchor),
    };
    match op {
        ReadBoolean::NewBody => Boolean::NewBody,
        ReadBoolean::Join => apply(BooleanOp::Join),
        ReadBoolean::Cut => apply(BooleanOp::Cut),
        ReadBoolean::Intersect => apply(BooleanOp::Intersect),
    }
}

fn unread<O: MemberOrder>(native: Option<&str>, anchor: &Anchor) -> Selection<O> {
    Selection {
        at: anchor.clone(),
        picks: Picks::Unread,
        native: native.and_then(|name| vec![name.to_owned()].try_into().ok()),
    }
}

fn pick(target: PickTarget, native: Option<NativeName>) -> Picked {
    Picked {
        target,
        context: None,
        native,
        domain: None,
        witness: None,
        resolved: None,
    }
}

/// The sub-element `name` of the shape of `feature`.
fn named_pick(feature: &FeatureId, name: &str) -> Option<Picked> {
    Some(pick(
        PickTarget::Native {
            within: Some(NativeOwner::Feature(feature.clone())),
        },
        Some(NativeName {
            codec: cadmpeg_ir::codec_id!("fcstd"),
            value: NativeNameValue::Text(NonBlankString::new(name.to_owned())?),
        }),
    ))
}

fn picked(
    target: PickTarget,
    anchor: &Anchor,
) -> Selection<cadmpeg_ir::design::selection::Ordered> {
    Selection {
        at: anchor.clone(),
        picks: Picks::Named(
            Members::new(vec![Picked {
                target,
                context: None,
                native: None,
                domain: None,
                witness: None,
                resolved: None,
            }])
            .unwrap_or_default(),
        ),
        native: None,
    }
}

fn dimension<T>(
    feature: &FeatureId,
    parameters: &[DesignParameter],
    name: &str,
    value: T,
    number: f64,
) -> Dimension<T> {
    let parameter = parameters.iter().find(|p| {
        matches!(&p.owner, Some(ParameterOwner::Feature(owner)) if owner == feature)
            && p.name.as_ref().is_some_and(|n| n.as_str() == name)
    });
    match parameter.and_then(|p| match p.value {
        Some(ParameterValue::Number(n)) => Some((p, n.get())),
        Some(ParameterValue::Integer(n)) => i32::try_from(n).ok().map(|n| (p, f64::from(n))),
        _ => None,
    }) {
        Some((p, n)) if n == number => Dimension::Parameter(p.id.clone()),
        Some((p, n)) if n == -number => Dimension::Negated(p.id.clone()),
        _ => Dimension::Literal(value),
    }
}

fn flag(
    feature: &FeatureId,
    parameters: &[DesignParameter],
    name: &str,
    value: bool,
) -> Dimension<bool> {
    parameters
        .iter()
        .find(|p| {
            matches!(&p.owner, Some(ParameterOwner::Feature(owner)) if owner == feature)
                && p.name.as_ref().is_some_and(|n| n.as_str() == name)
                && matches!(p.value, Some(ParameterValue::Boolean(v)) if v == value)
        })
        .map_or(Dimension::Literal(value), |p| {
            Dimension::Parameter(p.id.clone())
        })
}

pub(super) struct Context<'a> {
    pub(super) parameters: &'a [DesignParameter],
    pub(super) sketches: &'a [Sketch],
    pub(super) source: &'a super::Source<'a>,
    pub(super) model_features: &'a [Feature],
    pub(super) stated_features: &'a BTreeSet<cadmpeg_ir::features::FeatureId>,
    pub(super) operations: &'a BTreeMap<FeatureId, ReadOperation>,
}

pub(super) fn project(
    feature: &Feature,
    ordered: bool,
    context: &Context<'_>,
    losses: &mut Vec<LossNote>,
    unstated: &mut bool,
) -> Option<FeatureOperation> {
    if let Some(read) = context.operations.get(&feature.id) {
        let stating = Stating {
            feature: &feature.id,
            anchor: if ordered {
                Anchor::Input
            } else {
                Anchor::Current
            },
            context,
        };
        let (operation, mark) = match read {
            ReadOperation::Extrude(read) => extrude::state(read, &stating, losses),
            ReadOperation::Revolve(read) => revolve::state(read, &stating, losses),
            ReadOperation::Loft(read) => loft::state(read, &stating, losses),
            ReadOperation::Pipe(read) => pipe::state(read, &stating, losses),
            ReadOperation::HelicalSweep(read) => helical_sweep::state(read, &stating, losses),
            ReadOperation::Hole(read) => hole::state(read, &stating, losses),
            ReadOperation::Fillet(read) => dressup::fillet(read, &stating, losses),
            ReadOperation::Chamfer(read) => dressup::chamfer(read, &stating, losses),
            ReadOperation::Thickness(read) => dressup::thickness(read, &stating, losses),
            ReadOperation::Draft(read) => dressup::draft(read, &stating, losses),
        };
        *unstated = mark;
        return Some(operation);
    }
    let Context {
        parameters,
        source,
        model_features,
        stated_features,
        ..
    } = context;
    let value = match feature.evaluation.definition() {
        FeatureDefinition::Operation(value)
        | FeatureDefinition::PostProcess {
            operation: value, ..
        } => value,
    };
    if let OldOperation::Primitive { solid, op, .. } = value {
        return primitive(feature, solid, *op, parameters, source, ordered);
    }
    if let OldOperation::Compound { members } = value {
        return Some(compound(
            feature,
            members,
            source,
            model_features,
            stated_features,
            losses,
        ));
    }
    if matches!(value, OldOperation::Combine { .. }) {
        return combine(feature, value, ordered, context, losses);
    }
    if matches!(value, OldOperation::Pattern { .. }) {
        return pattern::project(feature, value, context, ordered, losses);
    }
    None
}

/// The feature a statement is for: what its dimensions bind to, and the
/// state its picks are anchored in.
struct Stating<'a> {
    feature: &'a FeatureId,
    anchor: Anchor,
    context: &'a Context<'a>,
}

impl Stating<'_> {
    fn dimension<T>(&self, name: &str, value: T, number: f64) -> Dimension<T> {
        dimension(self.feature, self.context.parameters, name, value, number)
    }

    fn flag(&self, name: &str, value: bool) -> Dimension<bool> {
        flag(self.feature, self.context.parameters, name, value)
    }

    /// The picks of a profile link, and whether the design holds no sketch
    /// the link names.
    fn profile(&self, profile: &ReadProfile) -> (OrderedSelection, bool) {
        match profile {
            ReadProfile::Sketch(id)
                if self.context.sketches.iter().any(|sketch| sketch.id == *id) =>
            {
                (picked(PickTarget::Sketch(id.clone()), &self.anchor), false)
            }
            ReadProfile::Feature(id) => (
                picked(PickTarget::FeatureResult(id.clone()), &self.anchor),
                false,
            ),
            ReadProfile::Native(name) => (unread(Some(name), &self.anchor), false),
            ReadProfile::Unresolved(_) => (unread(None, &self.anchor), false),
            ReadProfile::Sketch(_) => (unread(None, &self.anchor), true),
        }
    }

    /// A pick per sub-element of each link, and one of the whole object where
    /// a link states none. `None` where a link names no object the design
    /// holds, or where there is nothing to pick.
    fn picks<O: MemberOrder>(&self, selection: &ReadSelection) -> Option<Members<Picked, O>> {
        let mut picks = Vec::new();
        for link in &selection.links {
            let link = link.as_ref()?;
            let target = self.target(link)?;
            if link.subelements.is_empty() {
                picks.push(pick(target, None));
            }
            let owner = link.target.as_ref()?.feature();
            for name in &link.subelements {
                picks.push(named_pick(owner, name)?);
            }
        }
        if picks.is_empty() {
            return None;
        }
        Members::new(picks).ok()
    }

    /// The whole object a link names, where the design holds it.
    fn target(&self, link: &ReadLink) -> Option<PickTarget> {
        let target = link.target.as_ref()?;
        if !self.context.stated_features.contains(target.feature()) {
            return None;
        }
        Some(match target {
            ReadTarget::Sketch { sketch, .. } => {
                let held = |held: &Sketch| held.id == *sketch;
                if !self.context.sketches.iter().any(held) {
                    return None;
                }
                PickTarget::Sketch(sketch.clone())
            }
            ReadTarget::Datum(feature) => PickTarget::Datum {
                feature: feature.clone(),
                part: None,
            },
            ReadTarget::Feature(feature) => PickTarget::FeatureResult(feature.clone()),
        })
    }

    /// The selection of `picks`, and unread where there are none.
    fn selection<O: MemberOrder>(
        &self,
        picks: Option<Members<Picked, O>>,
        property: &str,
    ) -> Selection<O> {
        let mut selection = unread(Some(property), &self.anchor);
        if let Some(picks) = picks {
            selection.picks = Picks::Named(picks);
        }
        selection
    }

    /// One loss per operand the design does not state as it is stored.
    fn note(&self, dropped: &[&str], losses: &mut Vec<LossNote>) {
        for operand in dropped {
            losses.push(FreecadLossCode::FeatureOperandNotTransferred.note(format!(
                "{}: {operand} has no complete design projection",
                self.feature
            )));
        }
    }
}

/// A direction across `normal`, the same for each call with one normal.
fn across(normal: UnitVector3) -> Option<UnitVector3> {
    let n = normal.as_raw();
    let basis = if n.x.abs() <= n.y.abs() && n.x.abs() <= n.z.abs() {
        Vector3::new(1.0, 0.0, 0.0)
    } else if n.y.abs() <= n.z.abs() {
        Vector3::new(0.0, 1.0, 0.0)
    } else {
        Vector3::new(0.0, 0.0, 1.0)
    };
    UnitVector3::normalized(n.cross(basis))
}

/// A frame at `origin` whose z axis is `axis`, where the x axis has no meaning.
fn axis_frame(origin: FinitePoint3, axis: UnitVector3) -> Option<FrameValue> {
    let x_axis = across(axis)?;
    Some(FrameValue {
        origin,
        x_axis,
        y_axis: UnitVector3::normalized(axis.as_raw().cross(*x_axis.as_raw()))?,
        z_axis: axis,
    })
}

fn compound(
    feature: &Feature,
    members: &cadmpeg_ir::features::selections::BodySelection,
    source: &super::Source<'_>,
    model_features: &[Feature],
    stated_features: &BTreeSet<cadmpeg_ir::features::FeatureId>,
    losses: &mut Vec<LossNote>,
) -> FeatureOperation {
    let native = match members {
        cadmpeg_ir::features::selections::BodySelection::Native(name) => Some(name.as_str()),
        cadmpeg_ir::features::selections::BodySelection::Resolved { native, .. } => {
            Some(native.as_str())
        }
        _ => None,
    };
    let mut incomplete = false;
    let selection = feature
        .native_ref
        .as_deref()
        .and_then(|owner| source.property(owner, "Links"))
        .and_then(|property| {
            let mut picks = Vec::new();
            let mut seen = std::collections::BTreeSet::new();
            for link in property.links() {
                let Some(link) = link.as_ref() else {
                    incomplete = true;
                    continue;
                };
                if link.document().is_some() || !link.subelements().is_empty() {
                    incomplete = true;
                    continue;
                }
                let Some(object) = link.object() else {
                    incomplete = true;
                    continue;
                };
                if !seen.insert(object.to_owned()) {
                    continue;
                }
                let target = model_features.iter().find(|target| {
                    target.native_ref.as_deref() == Some(object)
                        && stated_features.contains(&target.id)
                });
                if let Some(target) = target {
                    picks.push(Picked {
                        target: PickTarget::FeatureResult(target.id.clone()),
                        context: None,
                        native: None,
                        domain: None,
                        witness: None,
                        resolved: None,
                    });
                } else if let Some(name) = NonBlankString::new(object.to_owned()) {
                    incomplete = true;
                    picks.push(Picked {
                        target: PickTarget::Native { within: None },
                        context: None,
                        native: Some(NativeName {
                            codec: cadmpeg_ir::codec_id!("fcstd"),
                            value: NativeNameValue::Text(name),
                        }),
                        domain: None,
                        witness: None,
                        resolved: None,
                    });
                } else {
                    incomplete = true;
                }
            }
            if picks.is_empty() {
                return None;
            }
            Some(Selection {
                at: Anchor::Current,
                picks: Picks::Named(Members::new(picks).ok()?),
                native: native.and_then(|name| vec![name.to_owned()].try_into().ok()),
            })
        });
    if incomplete || selection.is_none() {
        losses.push(FreecadLossCode::FeatureOperandNotTransferred.note(format!(
            "{}: compound members have no complete design projection",
            feature.id
        )));
    }
    let tools = selection.unwrap_or_else(|| unread(native, &Anchor::Current));
    FeatureOperation::Combine(Box::new(Combine {
        target: None,
        tools,
        op: Some(BooleanOp::Compound),
        tools_after: Some(ToolDisposition::Kept),
        new_component: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}
fn primitive(
    feature: &Feature,
    solid: &cadmpeg_ir::features::primitives::PrimitiveSolid,
    op: cadmpeg_ir::features::operation_settings::BooleanOp,
    parameters: &[DesignParameter],
    source: &super::Source<'_>,
    ordered: bool,
) -> Option<FeatureOperation> {
    use cadmpeg_ir::design::ops::shared::RadialDimension;
    use cadmpeg_ir::design::ops::swept::{Primitive, PrimitiveShape};
    use cadmpeg_ir::features::primitives::PrimitiveSolidKind as Shape;
    use cadmpeg_ir::scalar::{NonNegativeLength, PositiveLength};

    let positive = |name: &str, value: &Length| {
        let number = PositiveLength::try_from(*value).ok()?;
        Some(dimension(
            &feature.id,
            parameters,
            name,
            number,
            value.get(),
        ))
    };
    let nonnegative = |name: &str, value: &Length| {
        let number = NonNegativeLength::try_from(*value).ok()?;
        Some(dimension(
            &feature.id,
            parameters,
            name,
            number,
            value.get(),
        ))
    };
    let length =
        |name: &str, value: &Length| dimension(&feature.id, parameters, name, *value, value.get());
    let angle =
        |name: &str, value: &Angle| dimension(&feature.id, parameters, name, *value, value.get());
    let shape = match solid.kind() {
        Shape::Box {
            length,
            width,
            height,
        } => PrimitiveShape::Box {
            size: [
                Some(positive("Length", length)?),
                Some(positive("Width", width)?),
                Some(positive("Height", height)?),
            ],
        },
        Shape::Cylinder {
            radius,
            height,
            angle: a,
        } => PrimitiveShape::Cylinder {
            radius: Some(RadialDimension::Radius(positive("Radius", radius)?)),
            height: Some(positive("Height", height)?),
            angle: Some(angle("Angle", a)),
        },
        Shape::Cone {
            radius1,
            radius2,
            height,
            angle: a,
        } => PrimitiveShape::Cone {
            radii: [
                Some(RadialDimension::Radius(nonnegative("Radius1", radius1)?)),
                Some(RadialDimension::Radius(nonnegative("Radius2", radius2)?)),
            ],
            height: Some(positive("Height", height)?),
            angle: Some(angle("Angle", a)),
        },
        Shape::Sphere {
            radius,
            latitude1,
            latitude2,
            longitude,
        } => PrimitiveShape::Sphere {
            radius: Some(RadialDimension::Radius(positive("Radius", radius)?)),
            latitudes: Some([Some(angle("Angle1", latitude1)), Some(angle("Angle2", latitude2))]),
            longitude: Some(angle("Angle3", longitude)),
        },
        Shape::Ellipsoid {
            x_radius,
            y_radius,
            z_radius,
            latitude1,
            latitude2,
            longitude,
        } => PrimitiveShape::Ellipsoid {
            radii: [
                Some(positive("Radius2", x_radius)?),
                Some(if parameters.iter().any(|p| {
                    matches!(&p.owner, Some(ParameterOwner::Feature(owner)) if owner == &feature.id)
                        && p.name.as_ref().is_some_and(|name| name.as_str() == "Radius3")
                        && matches!(p.value, Some(ParameterValue::Number(value)) if value.get() == 0.0)
                }) {
                    positive("Radius2", y_radius)?
                } else {
                    positive("Radius3", y_radius)?
                }),
                Some(positive("Radius1", z_radius)?),
            ],
            latitudes: Some([Some(angle("Angle1", latitude1)), Some(angle("Angle2", latitude2))]),
            longitude: Some(angle("Angle3", longitude)),
        },
        Shape::Torus {
            major_radius,
            minor_radius,
            latitude1,
            latitude2,
            longitude,
        } => PrimitiveShape::Torus {
            radii: [
                Some(RadialDimension::Radius(positive("Radius1", major_radius)?)),
                Some(RadialDimension::Radius(positive("Radius2", minor_radius)?)),
            ],
            latitudes: Some([
                Some(angle("Angle2", &latitude2.negated())),
                Some(angle("Angle1", &latitude1.negated())),
            ]),
            longitude: Some(angle("Angle3", longitude)),
        },
        Shape::Prism {
            sides,
            circumradius,
            height,
        } => PrimitiveShape::Prism {
            sides: Some(dimension(&feature.id, parameters, "Polygon", *sides, f64::from(*sides))),
            circumradius: Some(positive("Circumradius", circumradius)?),
            height: Some(positive("Height", height)?),
        },
        Shape::Wedge {
            xmin,
            ymin,
            zmin,
            x2min,
            z2min,
            xmax,
            ymax,
            zmax,
            x2max,
            z2max,
        } => PrimitiveShape::Wedge {
            y: [Some(length("Ymin", ymin)), Some(length("Ymax", ymax))],
            base: [
                Some(length("Xmin", xmin)),
                Some(length("Xmax", xmax)),
                Some(length("Zmin", zmin)),
                Some(length("Zmax", zmax)),
            ],
            top: [
                Some(length("X2min", x2min)),
                Some(length("X2max", x2max)),
                Some(length("Z2min", z2min)),
                Some(length("Z2max", z2max)),
            ],
        },
    };
    let boolean = boolean(
        op,
        &if ordered {
            Anchor::Input
        } else {
            Anchor::Current
        },
    );
    let placement = feature
        .native_ref
        .as_deref()
        .and_then(|owner| source.placement(owner))
        .map(|frame| *frame);
    Some(FeatureOperation::Primitive(Box::new(Primitive {
        shape,
        placement,
        output: SolidOutput {
            body: Some(BodyForm::Solid),
            boolean,
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    })))
}
fn combine_selection<O: MemberOrder>(
    selection: &cadmpeg_ir::features::selections::BodySelection,
    anchor: Anchor,
    context: &Context<'_>,
    dropped: &mut bool,
) -> Selection<O> {
    use cadmpeg_ir::features::selections::BodySelection;
    let native = match selection {
        BodySelection::Native(value) | BodySelection::Resolved { native: value, .. } => {
            Some(value.as_str())
        }
        BodySelection::Historical { native, .. } | BodySelection::Generated { native, .. } => {
            Some(native.as_str())
        }
        _ => None,
    };
    if !matches!(selection, BodySelection::Native(_)) {
        *dropped = true;
    }
    let Some(native) = native else {
        *dropped = true;
        return unread(None, &anchor);
    };
    let Some(links) = context.source.properties.values().find_map(|property| {
        let rest = native.strip_prefix(property.id.as_str())?;
        let links = if rest.is_empty() {
            property.links()
        } else if let Some(index) = rest.strip_prefix(":link:") {
            let index = index.parse::<usize>().ok()?;
            property.links().get(index..index.checked_add(1)?)?
        } else {
            let range = rest.strip_prefix(":links:")?;
            let (start, end) = range.split_once("..")?;
            property
                .links()
                .get(start.parse::<usize>().ok()?..end.parse::<usize>().ok()?)?
        };
        Some(links)
    }) else {
        *dropped = true;
        return unread(Some(native), &anchor);
    };
    let mut picks = Vec::new();
    let mut seen = BTreeSet::new();
    for link in links {
        let Some(link) = link.as_ref() else {
            *dropped = true;
            continue;
        };
        if link.document().is_some() || !link.subelements().is_empty() {
            *dropped = true;
            continue;
        }
        let Some(object) = link.object() else {
            *dropped = true;
            continue;
        };
        if !seen.insert(object.to_owned()) {
            *dropped = true;
            continue;
        }
        let target = context.model_features.iter().find(|target| {
            target.native_ref.as_deref() == Some(object)
                && context.stated_features.contains(&target.id)
        });
        let (target, name) = if let Some(target) = target {
            (PickTarget::FeatureResult(target.id.clone()), None)
        } else if let Some(name) = NonBlankString::new(object.to_owned()) {
            *dropped = true;
            (
                PickTarget::Native { within: None },
                Some(NativeName {
                    codec: cadmpeg_ir::codec_id!("fcstd"),
                    value: NativeNameValue::Text(name),
                }),
            )
        } else {
            *dropped = true;
            continue;
        };
        picks.push(Picked {
            target,
            context: None,
            native: name,
            domain: None,
            witness: None,
            resolved: None,
        });
    }
    if picks.is_empty() {
        *dropped = true;
        return unread(Some(native), &anchor);
    }
    let Ok(picks) = Members::new(picks) else {
        *dropped = true;
        return unread(Some(native), &anchor);
    };
    Selection {
        at: anchor,
        picks: Picks::Named(picks),
        native: vec![native.to_owned()].try_into().ok(),
    }
}

fn combine(
    feature: &Feature,
    value: &OldOperation,
    ordered: bool,
    context: &Context<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<FeatureOperation> {
    use cadmpeg_ir::features::operation_settings::{BooleanKind, CombineDestination};
    let OldOperation::Combine {
        operands,
        op,
        keep_tools,
        destination,
    } = value
    else {
        return None;
    };
    if *destination != CombineDestination::TargetComponent {
        return None;
    }
    let mut dropped = false;
    let anchor = if ordered {
        Anchor::Input
    } else {
        Anchor::Current
    };
    let peers = matches!(
        feature.source_tag.as_deref(),
        Some("Part::MultiFuse" | "Part::MultiCommon")
    );
    let target = (!peers)
        .then(|| combine_selection(operands.target(), anchor.clone(), context, &mut dropped));
    let tools = if peers {
        let selection = feature
            .native_ref
            .as_deref()
            .and_then(|owner| context.source.property(owner, "Shapes"))
            .map(|property| {
                cadmpeg_ir::features::selections::BodySelection::Native(property.id.clone())
            });
        combine_selection(
            selection.as_ref().unwrap_or(operands.tools()),
            anchor,
            context,
            &mut dropped,
        )
    } else {
        combine_selection(operands.tools(), Anchor::Current, context, &mut dropped)
    };
    if dropped {
        losses.push(FreecadLossCode::FeatureOperandNotTransferred.note(format!(
            "{}: boolean operands have no complete design projection",
            feature.id
        )));
    }
    Some(FeatureOperation::Combine(Box::new(Combine {
        target,
        tools,
        op: Some(match op {
            BooleanKind::Join => BooleanOp::Join,
            BooleanKind::Cut => BooleanOp::Cut,
            BooleanKind::Intersect => BooleanOp::Intersect,
        }),
        tools_after: Some(
            if feature
                .source_tag
                .as_deref()
                .is_some_and(|tag| tag.starts_with("Part::"))
                || *keep_tools
            {
                ToolDisposition::Kept
            } else {
                ToolDisposition::Consumed
            },
        ),
        new_component: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    })))
}
