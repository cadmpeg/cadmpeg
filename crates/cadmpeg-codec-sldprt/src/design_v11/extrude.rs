// SPDX-License-Identifier: Apache-2.0
//! Extrudes (§6.3), from the decoder's typed extrusions.
//!
//! An extrude's profile can name a stated sketch or retain a native selection.
//! Blind limits bind their dimensions, and a merge into a part that holds no
//! body yet is a new body. Draft angles whose sense is unread remain native
//! options with a loss. A sketch outside the input state or an unrepresented
//! start or limit leaves the operation unresolved.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, InputReference, InputRole, Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeDirection, ExtrudeOrigin};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, NativeOption, NativeOptions, SolidOutput, SymmetricMeasure,
    Targets,
};
use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picks, Selection};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::features as v10;
use cadmpeg_ir::features::extents::{ExtrudeExtent, LinearTermination};
use cadmpeg_ir::features::operation_settings::BooleanOp as DecodedOp;
use cadmpeg_ir::features::profiles::{PlanarProfileRef, ProfileRef};
use cadmpeg_ir::features::selections::{FaceSelection, VertexSelection};
use cadmpeg_ir::features::{FeatureDefinition, FeatureId, ParameterId};
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::units::UnitVector3;

use super::profile_check::{Difference, Unchecked};
use super::swept::{self, Before, Context};

/// The extrudes typed, and the quantity of each parameter a limit binds.
#[derive(Default)]
pub(super) struct Extrudes {
    pub(super) bound: HashMap<ParameterId, Quantity>,
    /// The extrude features left `Unresolved`, with the reason.
    pub(super) unprojected: Vec<(FeatureId, &'static str)>,
    /// The typed extrudes whose blind depth is the record's only dimension,
    /// named neither `Depth` nor `D1`, with that dimension.
    pub(super) assumed: Vec<(FeatureId, ParameterId)>,
    /// The typed extrudes whose sketch's closed regions differ from the
    /// profile loops the decoder resolved, with their name and how they
    /// differ.
    pub(super) differs: Vec<(FeatureId, Option<String>, Vec<Difference>)>,
    /// The typed extrudes whose sketch's closed regions the check did not
    /// compare with the stored profile, with their name and why.
    pub(super) unchecked: Vec<(FeatureId, Option<String>, Unchecked)>,
    pub(super) draft_sense_unread: Vec<FeatureId>,
    pub(super) offset_sense_unread: Vec<FeatureId>,
    pub(super) through_next_unmapped: Vec<FeatureId>,
    pub(super) direction_reference_unread: Vec<FeatureId>,
}

/// What a typed extrude adds to the notes.
#[derive(Default)]
struct Notes {
    /// The dimension its blind depth binds as its record's only one.
    assumed: Option<ParameterId>,
    /// How its sketch's closed regions differ from the stored profile, or
    /// why the check did not compare them.
    profile: Option<Result<Vec<Difference>, Unchecked>>,
    unread_sense: UnreadSense,
    through_next_unmapped: bool,
    direction_reference_unread: bool,
}

#[derive(Default)]
struct UnreadSense {
    draft: bool,
    offset: bool,
}

/// Type each `Unresolved` extrude of `features`, in member order.
pub(super) fn project(features: &mut [Feature], context: &Context<'_>) -> Extrudes {
    let mut out = Extrudes::default();
    swept::walk(features, OperationFamily::Extrude, |feature, before| {
        let mut bound = Vec::new();
        let mut notes = Notes::default();
        let typed = extrude(feature, context, before, &mut bound, &mut notes);
        out.bound.extend(bound);
        match typed {
            Ok(extrude) => {
                feature.definition.operation = FeatureOperation::Extrude(Box::new(extrude));
                if notes.unread_sense.draft {
                    out.draft_sense_unread.push(feature.id.clone());
                }
                if notes.unread_sense.offset {
                    out.offset_sense_unread.push(feature.id.clone());
                }
                if notes.through_next_unmapped {
                    out.through_next_unmapped.push(feature.id.clone());
                }
                if notes.direction_reference_unread {
                    out.direction_reference_unread.push(feature.id.clone());
                }
                out.assumed.extend(
                    notes
                        .assumed
                        .map(|parameter| (feature.id.clone(), parameter)),
                );
                let named = (feature.id.clone(), feature.name.clone());
                match notes.profile {
                    Some(Ok(differs)) if !differs.is_empty() => {
                        out.differs.push((named.0, named.1, differs));
                    }
                    Some(Err(why)) => out.unchecked.push((named.0, named.1, why)),
                    _ => {}
                }
            }
            Err(reason) => out.unprojected.push((feature.id.clone(), reason)),
        }
    });
    out
}

type Bound = Vec<(ParameterId, Quantity)>;

fn extrude(
    feature: &Feature,
    context: &Context<'_>,
    before: &Before<'_>,
    bound: &mut Bound,
    notes: &mut Notes,
) -> Result<Extrude, &'static str> {
    let source = context
        .model
        .features
        .iter()
        .find(|candidate| candidate.id == feature.id)
        .ok_or("the extrude has no decoded record")?;
    let FeatureDefinition::Operation(v10::FeatureOperation::Extrude {
        profile,
        direction,
        start,
        extent,
        op,
        solid,
        face_maker,
        inner_wire_taper,
        length_along_profile_normal,
        allow_multi_profile_faces,
    }) = source.evaluation.definition()
    else {
        return Err("the extrude's decoded record is no extrusion");
    };
    if face_maker.is_some()
        || inner_wire_taper.is_some()
        || length_along_profile_normal.is_some()
        || allow_multi_profile_faces.is_some()
    {
        return Err("the extrude states an option of another format");
    }
    let sketch = match profile {
        ProfileRef::Planar(PlanarProfileRef::Sketch(sketch)) => Some(Some(sketch)),
        ProfileRef::Planar(PlanarProfileRef::Feature(owner)) => before
            .sketch_of
            .get(owner)
            .ok_or("the extrude's profile feature states no sketch")?
            .as_ref()
            .map(Some),
        ProfileRef::Planar(PlanarProfileRef::Native(_)) => Some(None),
        _ => return Err("the extrude's profile is no whole sketch"),
    };
    let direction = match direction {
        cadmpeg_ir::features::extents::ExtrudeDirection::ProfileNormal {} => {
            ExtrudeDirection::ProfileNormal { reversed: None }
        }
        cadmpeg_ir::features::extents::ExtrudeDirection::ReversedProfileNormal {} => {
            ExtrudeDirection::ProfileNormal {
                reversed: Some(Dimension::Literal(true)),
            }
        }
        cadmpeg_ir::features::extents::ExtrudeDirection::Explicit {
            vector,
            source: None,
        } => {
            notes.direction_reference_unread = true;
            ExtrudeDirection::Along {
                direction: Box::new(Construction {
                    inputs: vec![ConstructionInput {
                        role: None,
                        reference: Some(InputReference::Picks(Selection {
                            at: Anchor::Input,
                            picks: Picks::Unread,
                            native: None,
                        })),
                        value: None,
                        reversed: None,
                    }],
                    after: Vec::new(),
                    solution: None,
                    mode: None,
                    resolved: Some(
                        UnitVector3::normalized_nonzero((*vector).into())
                            .ok_or("the extrude's direction is degenerate")?,
                    ),
                    resolved_in: BTreeMap::new(),
                }),
                lengths_along_normal: None,
            }
        }
        _ => return Err("the extrude's direction is not the profile normal"),
    };
    if !matches!(
        start,
        cadmpeg_ir::features::extents::ExtrudeStart::ProfilePlane {}
    ) {
        return Err("the extrude starts off the profile plane");
    }
    let depths = Depths::new(feature, context);
    if let ExtrudeExtent::TwoSided { first, second } = extent {
        if matches!(first.termination, LinearTermination::OffsetFromFace { .. })
            || matches!(second.termination, LinearTermination::OffsetFromFace { .. })
        {
            return Err("the extrude's two-sided offset limit is not stated");
        }
        if matches!(second.termination, LinearTermination::ThroughNext {}) {
            return Err("the extrude's second through-next limit is not stated");
        }
    }
    let span = span(extent, &depths, bound)?;
    notes.through_next_unmapped = match extent {
        ExtrudeExtent::OneSided { side } | ExtrudeExtent::Symmetric { side } => {
            matches!(side.termination, LinearTermination::ThroughNext {})
        }
        ExtrudeExtent::TwoSided { first, .. } => {
            matches!(first.termination, LinearTermination::ThroughNext {})
        }
    };
    let mut native_options = NativeOptions::new();
    if let ExtrudeExtent::OneSided {
        side:
            cadmpeg_ir::features::extents::ExtrudeSide {
                termination: LinearTermination::OffsetFromFace { offset, .. },
                ..
            },
    } = extent
    {
        let record = feature
            .native_ref
            .as_deref()
            .and_then(|native| {
                context
                    .histories
                    .iter()
                    .flat_map(|history| &history.features)
                    .find(|record| record.id == native)
            })
            .ok_or("the extrude's offset source is not stated")?;
        let source = ["Depth", "D1"]
            .iter()
            .find_map(|name| {
                record
                    .parameters
                    .get(*name)
                    .and_then(|text| {
                        if *name == "Depth" {
                            crate::history::literals::parse_positive_length_mm(text)
                        } else {
                            crate::history::literals::parse_positive_dimension_length_mm(text)
                        }
                    })
                    .map(|value| (*name, value))
            })
            .or_else(|| {
                crate::history::literals::sole_length_parameter(&record.parameters)
                    .map(|(name, value)| (name.as_str(), value))
            })
            .filter(|(_, value)| value == offset)
            .ok_or("the extrude's offset source is not stated")?;
        let value = if let Some(parameter) = context.entries.owned(&feature.id, source.0) {
            bound.push((parameter.clone(), Quantity::LENGTH));
            Dimension::Parameter(parameter.clone())
        } else {
            Dimension::Literal(Length::from(*offset))
        };
        native_options.insert(
            cadmpeg_ir::codec_name!("sldprt:face_offset"),
            NativeOption::Length(value),
        );
        notes.unread_sense.offset = true;
    }
    let draft = match extent {
        ExtrudeExtent::OneSided { side } | ExtrudeExtent::Symmetric { side } => side.draft,
        ExtrudeExtent::TwoSided { first, second } if second.draft.is_none() => first.draft,
        ExtrudeExtent::TwoSided { .. } => return Err("the extrude's second draft is not stated"),
    };
    if let Some(draft) = draft {
        let record = feature
            .native_ref
            .as_deref()
            .and_then(|native| {
                context
                    .histories
                    .iter()
                    .flat_map(|history| &history.features)
                    .find(|record| record.id == native)
            })
            .ok_or("the extrude's draft source is not stated")?;
        let source = record
            .parameters
            .get("Draft")
            .and_then(|value| crate::history::literals::parse_angle_rad(value))
            .filter(|angle| angle.get() == draft.get())
            .ok_or("the extrude's draft source is not stated")?;
        let value = if let Some(parameter) = context.entries.owned(&feature.id, "Draft") {
            bound.push((parameter.clone(), Quantity::ANGLE));
            Dimension::Parameter(parameter.clone())
        } else {
            Dimension::Literal(Angle::new(source.get()).ok_or("the extrude's draft is not finite")?)
        };
        native_options.insert(
            cadmpeg_ir::codec_name!("sldprt:draft_angle"),
            NativeOption::Angle(value),
        );
        notes.unread_sense.draft = true;
    }
    if let ExtrudeExtent::OneSided { side } | ExtrudeExtent::Symmetric { side } = extent {
        if matches!(side.termination, LinearTermination::Blind { .. }) && depths.first.is_none() {
            notes.assumed.clone_from(&depths.sole);
        }
    }
    let boolean = boolean(*op, before.body);
    let profile = if let Some(sketch) = sketch.ok_or("the extrude's sketch is not stated")? {
        if !context.sketches.contains(sketch) {
            return Err("the extrude's sketch is not stated");
        }
        if !before.preceding.contains(sketch) {
            return Err("the extrude's sketch follows it in the timeline");
        }
        let profile = swept::profile(sketch, context, *solid == Some(true))?;
        notes.profile = Some(profile.differences);
        profile.picks
    } else if let ProfileRef::Planar(PlanarProfileRef::Native(native)) = profile {
        Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native: Some(
                vec![native.clone()]
                    .try_into()
                    .map_err(|_| "the extrude's profile is blank")?,
            ),
        }
    } else {
        return Err("the extrude's profile is no whole sketch");
    };
    Ok(Extrude {
        profile,
        loops: None,
        direction: Some(direction),
        origin: Some(ExtrudeOrigin::ProfilePlane),
        span: Some(span),
        draft: None,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: SolidOutput {
            body: solid.map(|solid| {
                if solid {
                    BodyForm::Solid
                } else {
                    BodyForm::Sheet
                }
            }),
            boolean,
        },
        native_options,
        source_settings: NativeOptions::new(),
    })
}

/// The span of `extent`, its blind distances bound to the dimensions that
/// hold them. A mid-plane depth is the total (§6).
fn span(
    extent: &ExtrudeExtent,
    depths: &Depths,
    bound: &mut Bound,
) -> Result<Span<Length>, &'static str> {
    Ok(match extent {
        ExtrudeExtent::OneSided { side } => Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(limit(&side.termination, depths.first_or_sole(), bound)?),
        },
        ExtrudeExtent::TwoSided { first, second } => Span::Between {
            start: Box::new(limit(&second.termination, depths.second.as_ref(), bound)?),
            end: Box::new(limit(&first.termination, depths.first.as_ref(), bound)?),
        },
        ExtrudeExtent::Symmetric { side } => {
            match limit(&side.termination, depths.first_or_sole(), bound)? {
                Limit::Amount(amount) => Span::Symmetric {
                    amount,
                    measure: Some(SymmetricMeasure::Total),
                },
                Limit::ThroughAll => Span::Between {
                    start: Box::new(Limit::ThroughAll),
                    end: Box::new(Limit::ThroughAll),
                },
                _ => return Err("the symmetric extent has no symmetric limit"),
            }
        }
    })
}

/// The limit of `termination`, a blind distance bound to `depth` where the
/// feature lists that dimension.
fn limit(
    termination: &LinearTermination,
    depth: Option<&ParameterId>,
    bound: &mut Bound,
) -> Result<Limit<Length>, &'static str> {
    Ok(match termination {
        LinearTermination::Blind { length } => match depth {
            Some(parameter) => {
                bound.push((parameter.clone(), Quantity::LENGTH));
                Limit::Amount(Dimension::Parameter(parameter.clone()))
            }
            None => Limit::Amount(Dimension::Literal(
                Length::new(length.get()).ok_or("the extrude's depth is not finite")?,
            )),
        },
        LinearTermination::ThroughAll {} => Limit::ThroughAll,
        LinearTermination::ThroughNext {} => {
            Limit::Native(cadmpeg_core::nonblank_literal!("sldprt:ThroughNext"))
        }
        LinearTermination::ToFace { face, offset: None }
        | LinearTermination::OffsetFromFace { face, .. } => {
            let native = match face {
                FaceSelection::Unresolved => None,
                FaceSelection::Native(value) => Some(
                    vec![value.clone()]
                        .try_into()
                        .map_err(|_| "the extrude's target is blank")?,
                ),
                _ => return Err("the extrude's target selection is not stated"),
            };
            Limit::ToGeometry {
                target: Selection {
                    at: Anchor::Input,
                    picks: Picks::Unread,
                    native,
                },
                offset: None,
                extend: None,
                far: None,
            }
        }
        LinearTermination::ToVertex {
            vertex: VertexSelection::Native(native),
        } => {
            let mut pick = super::sketch::pick(PickTarget::Native { within: None });
            pick.native = Some(NativeName {
                codec: cadmpeg_ir::codec_id!("sldprt"),
                value: NativeNameValue::Text(
                    cadmpeg_core::text::NonBlankString::new(native.as_str())
                        .ok_or("the extrude's vertex is blank")?,
                ),
            });
            Limit::ToPoint(Construction {
                inputs: vec![ConstructionInput {
                    role: Some(InputRole {
                        subject: Subject::Whole,
                        relation: Relation::Coincident,
                    }),
                    reference: Some(InputReference::Picks(Selection {
                        at: Anchor::Input,
                        picks: Picks::Named(
                            Members::new(vec![pick])
                                .map_err(|_| "the extrude's vertex is invalid")?,
                        ),
                        native: None,
                    })),
                    value: None,
                    reversed: None,
                }],
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: None,
                resolved_in: BTreeMap::new(),
            })
        }
        _ => return Err("the extrude's limit is not stated"),
    })
}

/// The dimensions that hold an extrude's two depths: `Depth` and `Depth2`,
/// else `D1` and `D2`, the names the decoder reads the distances from. A
/// one-sided or mid-plane extrude without `Depth` or `D1` takes the
/// feature's one dimension for its depth; a two-sided extrude's first depth
/// without them is the literal the decoder read.
struct Depths {
    first: Option<ParameterId>,
    second: Option<ParameterId>,
    sole: Option<ParameterId>,
}

impl Depths {
    fn new(feature: &Feature, context: &Context<'_>) -> Self {
        let record = feature.native_ref.as_deref().and_then(|native| {
            context
                .histories
                .iter()
                .flat_map(|history| &history.features)
                .find(|record| record.id == native)
        });
        let owned = |names: [&str; 2]| {
            names.iter().find_map(|name| {
                record
                    .is_some_and(|record| record.parameters.contains_key(*name))
                    .then(|| context.entries.owned(&feature.id, name))
                    .flatten()
                    .cloned()
            })
        };
        let sole = || {
            let record = record?;
            let mut names = record.parameters.keys();
            let name = names.next().filter(|_| names.next().is_none())?;
            context.entries.owned(&feature.id, name.as_str()).cloned()
        };
        Self {
            first: owned(["Depth", "D1"]),
            second: owned(["Depth2", "D2"]),
            sole: sole(),
        }
    }

    /// The dimension of a single depth: the first, else the sole one.
    fn first_or_sole(&self) -> Option<&ParameterId> {
        self.first.as_ref().or(self.sole.as_ref())
    }
}

/// The boolean of a decoded operation: a join into a part that holds no
/// body yet is a new body (§6).
fn boolean(op: DecodedOp, body_before: bool) -> Option<Boolean> {
    let apply = |op| Boolean::Apply {
        op,
        targets: Some(Targets::Selected(Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native: None,
        })),
    };
    match op {
        DecodedOp::Join if !body_before => Some(Boolean::NewBody),
        DecodedOp::Join => Some(apply(BooleanOp::Join)),
        DecodedOp::Cut => Some(apply(BooleanOp::Cut)),
        DecodedOp::Intersect => Some(apply(BooleanOp::Intersect)),
        DecodedOp::NewBody => Some(Boolean::NewBody),
        DecodedOp::Unresolved => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn face_limit_keeps_its_native_selection() {
        let mut bound = Vec::new();
        assert!(limit(&LinearTermination::ToFirst {}, None, &mut bound).is_err());
        assert!(limit(&LinearTermination::ToLast {}, None, &mut bound).is_err());
        let selected = LinearTermination::ToFace {
            face: FaceSelection::Native("face".into()),
            offset: None,
        };
        let Limit::ToGeometry { target, offset, .. } = limit(&selected, None, &mut bound).unwrap()
        else {
            panic!("expected face limit")
        };
        assert!(matches!(target.picks, Picks::Unread));
        assert!(target.native.is_some());
        assert_eq!(offset, None);
        assert!(limit(
            &LinearTermination::ToFace {
                face: FaceSelection::Native("face".into()),
                offset: Some(Length::new(2.0).unwrap())
            },
            None,
            &mut bound
        )
        .is_err());
    }

    #[test]
    fn vertex_limit_keeps_its_native_name() {
        let vertex = VertexSelection::native("vertex".to_owned()).unwrap();
        let Limit::ToPoint(point) = limit(
            &LinearTermination::ToVertex { vertex },
            None,
            &mut Vec::new(),
        )
        .unwrap() else {
            panic!("expected point limit")
        };
        let [input] = point.inputs.as_slice() else {
            panic!("expected one input")
        };
        let Some(InputReference::Picks(selection)) = &input.reference else {
            panic!("expected selection")
        };
        let Picks::Named(picks) = &selection.picks else {
            panic!("expected named vertex")
        };
        assert!(
            matches!(&picks.as_slice()[0].native, Some(NativeName { value: NativeNameValue::Text(name), .. }) if name.as_str() == "vertex")
        );
    }
}
