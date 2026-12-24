// SPDX-License-Identifier: Apache-2.0
//! Sheet-metal rules and features in the v11 design layer (§6.6).

use std::collections::{btree_map::Entry, BTreeMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ids::SheetMetalRuleId;
use cadmpeg_ir::design::ops::sheet_metal::{
    BendAllowance, BendPosition, BendSet, BendSpec, BendZone, Convert, ConvertFrom, Flange,
    FlangeHeight, FlangeWidth, HeightDatum, Hem, HemForm, HemLengthBasis, HemSide, NormalSide,
    RadiusSide, SheetMetal, SheetMetalKind, SheetMetalRule,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterValue};
use cadmpeg_ir::design::selection::{
    Keyed, MemberOrder, NativeOwner, PickTarget, Picked, Picks, Selection, SetSelection,
};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{
    Angle, FiniteReal, Length, NonNegativeLength, NonNegativeReal, PositiveLength, PositiveReal,
};
use cadmpeg_ir::units::FiniteVector3;
use cadmpeg_ir::Exactness;

use super::body::{Source, MM_PER_CM};
use super::records::Records;
use super::{pattern, read, selections};
use crate::ids::native_stream;
use crate::loss::F3dLossCode;
use crate::records::feature::sheet_metal::contour::{
    DesignContourExtent, DesignContourFlangeOperation,
};
use crate::records::feature::sheet_metal::convert::DesignConvertOperation;
use crate::records::feature::sheet_metal::edge::{
    DesignEdgeFlangeScope, DesignReferenceEdgeFlange, DesignReferenceFlangeEdge,
};
use crate::records::feature::sheet_metal::fold::{
    DesignBendLine, DesignRefoldOperation, DesignUnfoldOperation,
};
use crate::records::feature::sheet_metal::{
    DesignBendPosition, DesignEdgeFlangeHeightExtent, DesignEdgeFlangeOperation,
    DesignEdgeFlangeShape, DesignEdgeFlangeWidthParameterSource, DesignFlangeSide, DesignHemForm,
    DesignHemFrame, DesignHemGapForm, DesignHemOperation, DesignSheetMetalHeightDatum,
    SheetMetalHemBendPosition,
};
use crate::records::identity::Located;
use crate::records::sheet_metal_settings::{DesignRuleReliefs, DesignSheetMetalSettings};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;

mod contour;
mod reliefs;
pub(super) mod seams;

/// A rule record as the native record that names it repeats its values, with
/// lengths in centimetres.
struct StoredRule<'a> {
    name: Option<&'a str>,
    named_by: &'a str,
    record: u64,
    thickness: Option<PositiveReal>,
    bend_radius: Option<NonNegativeReal>,
    k_factor: Option<FiniteReal>,
    reliefs: Option<DesignRuleReliefs>,
    values_assumed: bool,
}

/// The rules that the settings records and the conversions name.
pub(super) fn rules(
    ctx: &DecodeContext<'_>,
    records: &Records,
    definitions: &BTreeMap<String, ProductDefinitionId>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<SheetMetalRule>, CodecError> {
    let mut rules = BTreeMap::new();
    let named = records
        .design_sheet_metal_settings
        .iter()
        .map(|settings| StoredRule {
            name: settings.rule_name.as_deref(),
            named_by: settings.id(),
            record: settings.rule_record_index,
            thickness: settings.rule_thickness,
            bend_radius: settings.rule_bend_radius.map(|radius| radius.value),
            k_factor: settings.rule_k_factor.map(|factor| factor.value),
            reliefs: settings.rule_reliefs,
            values_assumed: settings.rule_values_assumed,
        });
    let converted = records.design_parameter_scopes.iter().filter_map(|scope| {
        let rule = scope.convert_operation()?.rule.as_ref()?;
        Some(StoredRule {
            name: rule.name.as_deref(),
            named_by: &scope.id,
            record: u64::from(rule.record_index),
            thickness: rule.thickness.map(|thickness| thickness.value),
            bend_radius: rule.bend_radius.map(|radius| radius.value),
            k_factor: rule.k_factor.map(|factor| factor.value),
            reliefs: rule.reliefs,
            values_assumed: rule.values_assumed,
        })
    });
    for stored in named.chain(converted) {
        let Some((id, definition)) = native_stream(stored.named_by).and_then(|stream| {
            let definition = definitions.get(crate::ids::document_prefix(stream))?;
            let id = crate::ids::neutral_sheet_metal_rule_id(definition, stream, stored.record);
            Some((id, definition))
        }) else {
            continue;
        };
        if let Entry::Vacant(entry) = rules.entry(id.clone()) {
            ctx.charge_entities(1, "project F3D sheet-metal rule")?;
            let thickness = stored.thickness.and_then(|value| positive(value.get()));
            let radius = stored
                .bend_radius
                .and_then(|value| NonNegativeLength::new(value.get() * MM_PER_CM));
            let mut retained = Vec::new();
            if thickness.is_none() {
                retained.push(if stored.thickness.is_some() {
                    "its thickness, which no length represents"
                } else {
                    "its thickness"
                });
            }
            if radius.is_none() {
                retained.push("its bend radius");
            }
            if stored.k_factor.is_none() {
                retained.push("its allowance");
            }
            let name = stored.name.and_then(NonBlankString::new);
            if name.is_none() {
                retained.push("its name");
            }
            let mut native_options = NativeOptions::new();
            let relief = stored.reliefs.map(|stored| {
                losses.push(reliefs::assumed(&id, stored));
                reliefs::project(stored, &mut native_options, &mut retained)
            });
            if relief.is_none() {
                retained.push("its gap, relief and corner entries");
            }
            if !retained.is_empty() {
                let retained = retained.join(", ");
                losses.push(F3dLossCode::SheetMetalRuleControlsNative.note(format!(
                    "Sheet-metal rule {id} retains {retained} in the source record (DR-93)."
                )));
            }
            if !native_options.is_empty() {
                losses.push(F3dLossCode::SheetMetalRuleControlsNative.note(format!(
                    "Sheet-metal rule {id} keeps its gap, its bend-relief remnant and its corner reliefs as native options."
                )));
            }
            if stored.values_assumed {
                let from_version_one =
                    radius.is_some() || stored.k_factor.is_some() || stored.reliefs.is_some();
                let reading = if from_version_one {
                    "Each of the bend radius, the relief, corner and gap values and the K factor of version-0 sheet-metal rule"
                } else {
                    "The thickness, in a record version above 1, of sheet-metal rule"
                };
                losses.push(F3dLossCode::SheetMetalRuleValuesAssumed.note(format!(
                    "{reading} {id} is read from the place that version 1 gives it (DR-93)."
                )));
            }
            entry.insert(SheetMetalRule {
                id,
                scope: definition.clone(),
                name,
                thickness: thickness.map(Dimension::Literal),
                bend: BendSpec {
                    radius: radius.map(Dimension::Literal),
                    radius_side: radius.map(|_| RadiusSide::Inside),
                    relief,
                },
                allowance: stored
                    .k_factor
                    .map(|factor| BendAllowance::KFactor(Dimension::Literal(factor))),
                native_options,
                source_settings: NativeOptions::new(),
                native_ref: native_record_id(stored.named_by.to_owned()),
            });
        }
    }
    Ok(rules.into_values().collect())
}

/// The rule thickness that `settings` states, as a length.
fn rule_thickness(settings: &DesignSheetMetalSettings) -> Option<PositiveLength> {
    settings
        .rule_thickness
        .and_then(|value| positive(value.get()))
}

/// The inside bend radius that the rule of `settings` states.
fn rule_bend_radius(settings: &DesignSheetMetalSettings) -> Option<NonNegativeLength> {
    NonNegativeLength::new(settings.rule_bend_radius?.value.get() * MM_PER_CM)
}

fn sheet_metal(kind: SheetMetalKind, native_options: NativeOptions) -> FeatureOperation {
    FeatureOperation::SheetMetal(Box::new(SheetMetal {
        kind,
        allowance: None,
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

/// The rule that the settings record at `record` names, else the one that the
/// settings record of the scope names.
fn rule(record: Option<u32>, source: &mut Source<'_>) -> Option<SheetMetalRuleId> {
    let rule = source
        .read
        .settings(source.scope, record)
        .and_then(|settings| source.read.rule(source.scope, settings));
    if rule.is_none() {
        source.unstated("the sheet-metal rule");
    }
    rule
}

fn positive(value: f64) -> Option<PositiveLength> {
    PositiveLength::new(value * MM_PER_CM)
}

/// The positive length whose owner record is `record`.
fn length(record: u32, source: &mut Source<'_>) -> Option<Dimension<PositiveLength>> {
    source.scalar(record, Quantity::LENGTH, positive)
}

/// The length that has the stored role `role`.
fn role_length(role: &str, source: &Source<'_>) -> Option<Dimension<PositiveLength>> {
    source
        .role(role, &ValueKind::Quantity(Quantity::LENGTH))
        .map(|parameter| Dimension::Parameter(parameter.id.clone()))
}

/// The thickness of a wall that no rule gives one.
fn wall_thickness(
    settings: Option<u32>,
    stored: Option<(f64, u32)>,
    source: &mut Source<'_>,
) -> Option<Dimension<PositiveLength>> {
    let ruled = source
        .read
        .settings(source.scope, settings)
        .is_some_and(|settings| {
            rule_thickness(settings).is_some() && source.read.rule(source.scope, settings).is_some()
        });
    if ruled {
        return None;
    }
    let thickness = stored.and_then(|(value, record)| {
        Some(source.owned(
            positive(value)?,
            value * MM_PER_CM,
            Quantity::LENGTH,
            record,
        ))
    });
    if thickness.is_some() {
        source.assume(
            F3dLossCode::SheetThicknessUnruled,
            "the thickness is the copy that the scope stores, because no resolved sheet-metal rule states a readable thickness",
        );
    } else {
        source.unstated("the thickness");
    }
    thickness
}

/// The side of the profile's normal that a stored flange side selects.
fn normal_side(stored: DesignFlangeSide) -> NormalSide {
    match stored {
        DesignFlangeSide::SideOne => NormalSide::Along,
        DesignFlangeSide::SideTwo => NormalSide::Against,
        DesignFlangeSide::Centered => NormalSide::Symmetric,
    }
}

fn selection_has_sketch_native_pick<O: MemberOrder>(selection: &Selection<O>) -> bool {
    matches!(
        &selection.picks,
        Picks::Named(picks)
            if picks.as_slice().iter().any(|pick| matches!(
                pick.target,
                PickTarget::Native {
                    within: Some(NativeOwner::Sketch(_))
                }
            ))
    )
}

fn selection_has_resolved_target<O: MemberOrder>(selection: &Selection<O>) -> bool {
    matches!(
        &selection.picks,
        Picks::Named(picks)
            if picks
                .as_slice()
                .iter()
                .any(|pick| !matches!(pick.target, PickTarget::Native { within: None }))
    )
}

/// A base flange: a flat sheet from a closed profile. The scope states its
/// side when its frame stores an admitted side pair; otherwise a base flange
/// whose operation frame is read lies on the profile's normal.
pub(super) fn base_flange(source: &mut Source<'_>) -> FeatureOperation {
    let stored = source.scope.base_flange_operation();
    let group = source.group(DesignOperandRole::PROFILE);
    let profile = group
        .and_then(|group| {
            source
                .read
                .profile(source.scope, group, source.scope.base_flange_profile())
        })
        .or_else(|| {
            source.scope.base_flange_profile().and_then(|profile| {
                source
                    .read
                    .sketch_profile::<cadmpeg_ir::design::selection::Ordered>(source.scope, profile)
            })
        })
        .unwrap_or_else(|| source.unread("the profile"));
    if selection_has_sketch_native_pick(&profile) {
        source.unread.push("the regions of the profile selection");
    }
    let settings = stored.map(|stored| stored.settings_record_index);
    let thickness = wall_thickness(
        settings,
        stored.map(|stored| (stored.thickness.get(), stored.thickness_record_index)),
        source,
    );
    let side = if let Some(side) = source.scope.flange_side {
        Some(normal_side(side.value))
    } else if stored.is_some() {
        source.assume(
            F3dLossCode::BaseFlangeSideAssumed,
            "the sheet is assumed to lie along the normal of its profile, because the scope stores no admitted side (DR-67)",
        );
        Some(NormalSide::Along)
    } else {
        source.unstated("the material side");
        None
    };
    sheet_metal(
        SheetMetalKind::Wall {
            profile,
            thickness,
            side,
            rule: rule(settings, source),
        },
        NativeOptions::new(),
    )
}

/// A Face feature: a flat sheet from the regions that its source pairs name.
/// The sketch-profile operand of a pair selects its regions; a pair without a
/// readable operand keeps its source identity.
pub(super) fn face(source: &mut Source<'_>) -> FeatureOperation {
    let mut picks: Vec<Picked> = Vec::new();
    for (record, profile) in source.read.face_sources(source.scope) {
        let selected = profile
            .and_then(|profile| {
                source
                    .read
                    .sketch_profile::<cadmpeg_ir::design::selection::Ordered>(source.scope, profile)
            })
            .and_then(|selection| match selection.picks {
                Picks::Named(selected) => Some(selected.into_vec()),
                _ => None,
            });
        match selected {
            Some(selected) => {
                for pick in selected {
                    if !picks.iter().any(|existing| existing.key() == pick.key()) {
                        picks.push(pick);
                    }
                }
            }
            None => picks.push(read::named(PickTarget::Native { within: None }, record)),
        }
    }
    let profile = source.selection(picks, "the profile");
    if selection_has_sketch_native_pick(&profile) {
        source.unread.push("the regions of the profile selection");
    }
    let thickness = wall_thickness(None, None, source);
    let side = source.scope.flange_side.map(|side| normal_side(side.value));
    if side.is_none() {
        source.unstated("the material side");
    }
    source.unstated("the result body or component");
    sheet_metal(
        SheetMetalKind::Wall {
            profile,
            thickness,
            side,
            rule: rule(None, source),
        },
        NativeOptions::new(),
    )
}

/// The stored role of the offset of a height up to an object. A flange that
/// owns this parameter does not use its `FlangeHeight`.
const TO_OBJECT_OFFSET: &str = "ToObjectOffset";

fn height_offset(owner: u32, source: &mut Source<'_>) -> Option<Dimension<Length>> {
    let offset = source.scalar(owner, Quantity::LENGTH, |value| {
        Length::new(value * MM_PER_CM)
    });
    if offset.is_none() {
        source.unstated("the offset of the height");
    }
    offset
}

/// What an Edge Flange scope stores, whichever of its two frames holds it.
struct EdgeFlange<'a> {
    edges: Vec<u32>,
    /// Whether the scope stores an edge whose group is unread.
    unread_edge: bool,
    height: Option<u32>,
    angle: Option<u32>,
    radius: Option<f64>,
    /// The scalar of the scope in millimetres.
    thickness_copy: Option<f64>,
    datum: Option<DesignSheetMetalHeightDatum>,
    position: Option<DesignBendPosition>,
    settings: Option<u32>,
    /// The target group and the offset owner of a height up to an object.
    height_target: Option<(u32, u32)>,
    flipped: bool,
    /// Whether the corners between the walls are mitered.
    mitered: Option<bool>,
    frame: Frame<'a>,
}

/// The stored roles of the parameters of a partial width.
const EDGE_WIDTHS: [&str; 3] = ["EdgeWidth", "EdgeWidth_1", "EdgeWidth_2"];

enum Frame<'a> {
    Unread,
    Classed(&'a DesignEdgeFlangeOperation),
    References(&'a [DesignReferenceFlangeEdge]),
}

impl<'a> EdgeFlange<'a> {
    fn read(stored: &'a DesignEdgeFlangeScope, class: &str) -> Self {
        match stored {
            DesignEdgeFlangeScope::Unresolved => Self {
                edges: Vec::new(),
                unread_edge: false,
                height: None,
                angle: None,
                radius: None,
                thickness_copy: None,
                datum: None,
                position: None,
                settings: None,
                height_target: None,
                flipped: false,
                mitered: None,
                frame: Frame::Unread,
            },
            DesignEdgeFlangeScope::Legacy(stored) => Self::classed(stored, class),
            DesignEdgeFlangeScope::ReferenceFramed(stored) => Self::references(stored),
        }
    }

    /// The scalar of a frame of two edges in these classes is no bend radius.
    fn classed(stored: &'a DesignEdgeFlangeOperation, class: &str) -> Self {
        let edges = stored
            .selection
            .shape()
            .edges()
            .map(|edge| edge.group_record_index.get())
            .collect::<Vec<_>>();
        let corner = matches!(class, "361" | "362") && edges.len() > 1;
        Self {
            edges,
            unread_edge: false,
            height: Some(stored.height_owner_record_index),
            angle: Some(stored.angle_owner_record_index),
            radius: match stored.resolved_bend_radius {
                Some(radius) => Some(radius.get()),
                None => (!corner).then(|| stored.thickness_copy.get() * MM_PER_CM),
            },
            thickness_copy: Some(stored.thickness_copy.get() * MM_PER_CM),
            datum: Some(stored.height_datum),
            position: Some(stored.bend_position),
            settings: Some(stored.settings_record_index),
            height_target: None,
            flipped: false,
            mitered: None,
            frame: Frame::Classed(stored),
        }
    }

    fn references(stored: &'a DesignReferenceEdgeFlange) -> Self {
        let value = |field: &Option<Located<u32>>| field.as_ref().map(|field| field.value);
        let scalar = stored
            .radius_control
            .as_ref()
            .map(|scalar| scalar.value.get() * MM_PER_CM);
        Self {
            edges: stored
                .edges
                .iter()
                .filter_map(|edge| value(&edge.group))
                .collect(),
            unread_edge: stored.edges.iter().any(|edge| edge.group.is_none()),
            height: value(&stored.height_owner),
            angle: value(&stored.angle_owner),
            radius: scalar,
            thickness_copy: scalar,
            datum: value(&stored.height_datum).map(DesignSheetMetalHeightDatum::from_code),
            position: value(&stored.bend_position).map(DesignBendPosition::from_code),
            settings: value(&stored.settings),
            height_target: value(&stored.height_target_group)
                .zip(value(&stored.height_offset_owner)),
            flipped: stored.flipped.as_ref().is_some_and(|field| field.value),
            mitered: stored.mitered.as_ref().map(|field| field.value),
            frame: Frame::References(&stored.edges),
        }
    }

    fn height(&self, source: &mut Source<'_>) -> Option<FlangeHeight> {
        if let Frame::Classed(stored) = &self.frame {
            if let DesignEdgeFlangeHeightExtent::ToObject {
                target_operand_record_index,
                offset_owner_record_index,
                ..
            } = stored.selection.shape().height()
            {
                let target =
                    source.records([target_operand_record_index], "the target of the height");
                let offset = height_offset(offset_owner_record_index, source);
                return Some(FlangeHeight::UpTo { target, offset });
            }
        }
        if let Some((target_group, offset_owner)) = self.height_target {
            let other_group = source
                .read
                .group_at(source.scope, target_group)
                .is_some_and(|group| group.role() != DesignOperandRole::ROLE_0X21);
            let other_owner = source
                .owner(offset_owner, &ValueKind::Quantity(Quantity::LENGTH))
                .is_some_and(|parameter| !pattern::has_role(parameter, TO_OBJECT_OFFSET));
            if other_group || other_owner {
                source.unstated("the height");
                return None;
            }
            let target = source.listed([target_group], "the target of the height");
            let offset = height_offset(offset_owner, source);
            return Some(FlangeHeight::UpTo { target, offset });
        }
        if matches!(self.frame, Frame::Unread)
            && source
                .role(TO_OBJECT_OFFSET, &ValueKind::Quantity(Quantity::LENGTH))
                .is_some()
        {
            source.unstated("the height");
            return None;
        }
        let height = match self.height {
            Some(record) => length(record, source),
            None => role_length("FlangeHeight", source),
        };
        if height.is_none() {
            source.unstated("the height");
        }
        height.map(FlangeHeight::Distance)
    }

    fn angle(&self, source: &mut Source<'_>) -> Option<Dimension<Angle>> {
        let angle = match self.angle {
            Some(record) => source.scalar(record, Quantity::ANGLE, Angle::new),
            None => source
                .role("FlangeAngle", &ValueKind::Quantity(Quantity::ANGLE))
                .map(|parameter| Dimension::Parameter(parameter.id.clone())),
        };
        if angle.is_none() {
            source.unstated("the angle");
        }
        angle
    }

    /// The width, and the offsets and boundaries of a flange that two
    /// boundaries bound at each edge.
    fn width(
        &self,
        native_options: &mut NativeOptions,
        source: &mut Source<'_>,
    ) -> Option<FlangeWidth> {
        let width = match &self.frame {
            Frame::Classed(stored) => classed_width(stored, native_options, source),
            Frame::References(edges)
                if !edges.is_empty()
                    && edges.iter().all(DesignReferenceFlangeEdge::spans_full_edge)
                    && EDGE_WIDTHS.iter().all(|role| source.held(role).is_empty()) =>
            {
                Some(FlangeWidth::Full)
            }
            Frame::References(edges) => {
                bounded_width(edges, native_options, source);
                None
            }
            Frame::Unread => None,
        };
        if width.is_none() {
            source.unstated("the width");
        }
        width
    }
}

fn classed_width(
    stored: &DesignEdgeFlangeOperation,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) -> Option<FlangeWidth> {
    let mut read = |record: u32| {
        let length = length(record, source);
        if length.is_none() {
            source.unstated("a value of the width");
        }
        length
    };
    Some(match stored.selection.shape() {
        DesignEdgeFlangeShape::FullEdge { .. } => FlangeWidth::Full,
        DesignEdgeFlangeShape::Symmetric { owner, .. } => FlangeWidth::Centered {
            width: read(*owner),
        },
        DesignEdgeFlangeShape::SymmetricPerEdge(edges) => {
            FlangeWidth::CenteredPerEdge(edges.iter().map(|edge| read(edge.owners)).collect())
        }
        DesignEdgeFlangeShape::TwoSides { owners, .. } => {
            let [first, second] = owners.map(|record| {
                let setback = source.scalar(record, Quantity::LENGTH, |value| {
                    NonNegativeLength::new(value * MM_PER_CM)
                });
                if setback.is_none() {
                    source.unstated("a value of the width");
                }
                setback
            });
            FlangeWidth::FromEnds { first, second }
        }
        DesignEdgeFlangeShape::TwoSidesPerEdge {
            edges,
            source: DesignEdgeFlangeWidthParameterSource::EdgeWidth,
        } => FlangeWidth::PerEdge(
            edges
                .iter()
                .map(|edge| edge.owners.map(&mut read))
                .collect(),
        ),
        DesignEdgeFlangeShape::TwoSidesPerEdge {
            edges,
            source: DesignEdgeFlangeWidthParameterSource::EdgeOffset,
        } => {
            let offsets = edges.iter().flat_map(|edge| edge.owners);
            offset_option(offsets.map(Some).collect(), native_options, source);
            return None;
        }
    })
}

/// The signed offsets of the boundaries of each edge, in edge order.
fn offset_option(
    owners: Vec<Option<u32>>,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) {
    let assumed = source.assumed.len();
    let offsets = owners
        .into_iter()
        .map(|owner| {
            source
                .scalar(owner?, Quantity::LENGTH, |value| {
                    Length::new(value * MM_PER_CM)
                })
                .map(NativeOption::Length)
        })
        .collect::<Option<Vec<_>>>();
    if let Some(offsets) = offsets.filter(|offsets| !offsets.is_empty()) {
        native_options.insert(
            cadmpeg_ir::codec_name!("f3d:flange_boundary_offsets"),
            NativeOption::List(offsets),
        );
        source.assume(
            F3dLossCode::EdgeSignedOffsetsAssumed,
            "the signed EdgeOffset values are read as pairs in the order of the edges",
        );
    } else {
        source.assumed.truncate(assumed);
    }
}

fn bounded_width(
    edges: &[DesignReferenceFlangeEdge],
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) {
    let value = |field: &Option<Located<u32>>| field.as_ref().map(|field| field.value);
    let owners = edges
        .iter()
        .flat_map(|edge| [value(&edge.first_owner), value(&edge.second_owner)])
        .collect();
    offset_option(owners, native_options, source);
    let boundaries = edges
        .iter()
        .flat_map(|edge| [value(&edge.first_boundary), value(&edge.second_boundary)])
        .map(|group| {
            group.map(|group| {
                NativeOption::Selection(source.listed([group], "a boundary of the width"))
            })
        })
        .collect::<Option<Vec<_>>>();
    if let Some(boundaries) = boundaries.filter(|boundaries| !boundaries.is_empty()) {
        native_options.insert(
            cadmpeg_ir::codec_name!("f3d:flange_boundaries"),
            NativeOption::List(boundaries),
        );
    }
}

/// Whether `copy`, the scalar of a flange or hem scope in millimetres, is the
/// thickness of the rule that `settings` names. Another thickness is charged.
fn is_rule_thickness(copy: f64, settings: Option<u32>, source: &mut Source<'_>) -> bool {
    let thickness = source
        .read
        .settings(source.scope, settings)
        .and_then(rule_thickness);
    let Some(thickness) = thickness.map(PositiveLength::get) else {
        return false;
    };
    let equal = (copy - thickness).abs() <= source.read.tolerances.linear.get();
    if !equal {
        source.assume(
            F3dLossCode::SheetMetalScopeScalarNotThickness,
            format_args!(
                "the scope stores {copy} mm where its sheet-metal rule states a thickness of {thickness} mm (DR-161)"
            ),
        );
    }
    equal
}

/// The inside bend radius: the parameter of the feature, else that of its
/// rule, which the feature leaves unstated, else `stored` in millimetres.
/// A parameter of 0 has no typed form.
fn bend_radius(
    stored: Option<f64>,
    ruled: bool,
    source: &mut Source<'_>,
) -> Result<Option<Dimension<NonNegativeLength>>, ParameterId> {
    let parameter = source.role("BendRadius", &ValueKind::Quantity(Quantity::LENGTH));
    if let Some(parameter) = parameter {
        return if states(parameter, |value| value == 0.0) {
            Err(parameter.id.clone())
        } else {
            Ok(Some(Dimension::Parameter(parameter.id.clone())))
        };
    }
    if ruled {
        return Ok(None);
    }
    let radius = stored
        .filter(|value| *value > 0.0)
        .and_then(NonNegativeLength::new)
        .map(Dimension::Literal);
    if radius.is_none() {
        source.unstated("the bend radius");
    }
    Ok(radius)
}

/// The typed part of `radius`. A native option keeps a radius of 0, and marks
/// an override of the rule's radius whose own value is unread.
fn typed_bend_radius(
    radius: Result<Option<Dimension<NonNegativeLength>>, ParameterId>,
    overridden: bool,
    native_options: &mut NativeOptions,
) -> Option<Dimension<NonNegativeLength>> {
    let (name, value) = match radius {
        Ok(None) if overridden => (
            cadmpeg_ir::codec_name!("f3d:bend_radius_overridden"),
            NativeOption::Bool(Dimension::Literal(true)),
        ),
        Ok(radius) => return radius,
        Err(radius) => (
            cadmpeg_ir::codec_name!("f3d:bend_radius"),
            NativeOption::Length(Dimension::Parameter(radius)),
        ),
    };
    native_options.insert(name, value);
    None
}

fn states(parameter: &DesignParameter, holds: impl Fn(f64) -> bool) -> bool {
    matches!(&parameter.value, Some(ParameterValue::Number(value)) if holds(value.get()))
}

pub(super) fn edge_flange(
    stored: &DesignEdgeFlangeScope,
    source: &mut Source<'_>,
) -> FeatureOperation {
    let stored = EdgeFlange::read(stored, source.scope.class_tag.as_str());
    let mut native_options = NativeOptions::new();
    let edges = source.listed(stored.edges.iter().copied(), "the edges");
    if stored.unread_edge && !stored.edges.is_empty() {
        source.unstated("an edge of the flange");
    }
    if stored.flipped {
        native_options.insert(
            cadmpeg_ir::codec_name!("f3d:flange_flipped"),
            NativeOption::Bool(Dimension::Literal(true)),
        );
        source.unstated("the flipped side of the wall");
    }
    if matches!(stored.frame, Frame::References(edges) if edges.len() > 1) {
        if let Some(mitered) = stored.mitered {
            native_options.insert(
                cadmpeg_ir::codec_name!("f3d:mitered_corners"),
                NativeOption::Bool(Dimension::Literal(mitered)),
            );
        }
        if stored.mitered != Some(false) {
            source.unstated("the miter between adjacent walls");
        }
    }
    let height = stored.height(source);
    let angle = stored.angle(source);
    let width = stored.width(&mut native_options, source);
    let height_datum = match stored.datum {
        // The datum measures a distance. It has no typed form beside another height.
        Some(datum) if !matches!(height, Some(FlangeHeight::Distance(_))) => {
            let code = match datum {
                DesignSheetMetalHeightDatum::InnerFaces => 1,
                DesignSheetMetalHeightDatum::OuterFaces => 2,
                DesignSheetMetalHeightDatum::Unknown(code) => {
                    if code != 3 {
                        source.unstated("the height datum");
                    }
                    code
                }
            };
            native_options.insert(
                cadmpeg_ir::codec_name!("f3d:height_datum"),
                NativeOption::Integer(Dimension::Literal(i64::from(code))),
            );
            None
        }
        Some(DesignSheetMetalHeightDatum::InnerFaces) => Some(HeightDatum::InnerSharp),
        Some(DesignSheetMetalHeightDatum::OuterFaces) => Some(HeightDatum::OuterSharp),
        Some(DesignSheetMetalHeightDatum::Unknown(3)) => {
            source.assume(
                F3dLossCode::EdgeTangentDatumAssumed,
                "height datum 3 is read as the tangent of the bend",
            );
            Some(HeightDatum::TangentToBend)
        }
        Some(DesignSheetMetalHeightDatum::Unknown(_)) | None => {
            source.unstated("the height datum");
            None
        }
    };
    let position = match stored.position {
        Some(DesignBendPosition::Outside) => Some(BendPosition::MaterialOutside),
        Some(DesignBendPosition::Inside) => Some(BendPosition::MaterialInside),
        Some(DesignBendPosition::Adjacent) => Some(BendPosition::AtEdge),
        Some(DesignBendPosition::TangentToSide) => Some(BendPosition::TangentToSide),
        Some(DesignBendPosition::Unknown(code)) => {
            native_options.insert(
                cadmpeg_ir::codec_name!("f3d:bend_position"),
                NativeOption::Integer(Dimension::Literal(i64::from(code))),
            );
            None
        }
        None => {
            source.unstated("the bend position");
            None
        }
    };
    let settings = source.read.settings(source.scope, stored.settings);
    let ruled = settings.is_some_and(|settings| {
        rule_bend_radius(settings).is_some() && source.read.rule(source.scope, settings).is_some()
    });
    let overridden = settings.is_some_and(DesignSheetMetalSettings::overrides_bend_radius);
    let other_scalar = stored
        .thickness_copy
        .filter(|copy| !is_rule_thickness(*copy, stored.settings, source));
    let resolved = matches!(stored.frame,
        Frame::Classed(stored) if stored.resolved_bend_radius.is_some());
    let rule = rule(stored.settings, source);
    let (stored_radius, ruled) = match (resolved, overridden) {
        (_, true) => (None, false),
        (true, false) => (stored.radius, false),
        (false, false) => (stored.radius, ruled),
    };
    let radius = bend_radius(stored_radius, ruled, source);
    let radius = typed_bend_radius(radius, overridden, &mut native_options);
    let scalar_is_radius = matches!(radius, Some(Dimension::Literal(_))) && !resolved;
    if let Some(scalar) = other_scalar
        .filter(|_| !scalar_is_radius)
        .and_then(Length::new)
    {
        native_options.insert(
            cadmpeg_ir::codec_name!("f3d:flange_scope_scalar"),
            NativeOption::Length(Dimension::Literal(scalar)),
        );
    }
    if matches!(radius, Some(Dimension::Literal(_))) {
        if resolved {
            source.mark("value.kind.value.bend.radius", Exactness::Derived);
        } else {
            source.assume(
                F3dLossCode::EdgeStoredRadiusInsideAssumed,
                "the bend radius is assumed to equal the sheet thickness that the scope stores, because no resolved sheet-metal rule states a readable bend radius",
            );
        }
    }
    sheet_metal(
        SheetMetalKind::Flange(Flange {
            edges,
            height,
            angle,
            width,
            bend: BendSpec {
                radius,
                radius_side: Some(RadiusSide::Inside),
                relief: None,
            },
            rule,
            height_datum,
            position,
            corner: None,
            outline: None,
        }),
        native_options,
    )
}

/// A hem. The edge group holds its picked edge.
pub(super) fn hem(stored: &DesignHemOperation, source: &mut Source<'_>) -> FeatureOperation {
    let edges = source.listed([stored.edge_group_record_index.get()], "the edges");
    let mut native_options = NativeOptions::new();
    let scalar = stored.thickness_copy.get();
    if !is_rule_thickness(
        scalar * MM_PER_CM,
        Some(stored.settings_record_index),
        source,
    ) {
        if let Some(scalar) = positive(scalar) {
            native_options.insert(
                cadmpeg_ir::codec_name!("f3d:hem_scope_scalar"),
                length_option(Dimension::Literal(scalar)),
            );
        }
    }
    let owners = &stored.parameter_owners;
    let mut value = |record: Option<u32>, operand: &'static str| {
        let length = length(record?, source);
        if length.is_none() {
            source.unstated(operand);
        }
        length
    };
    let gap = value(owners.gap, "the gap");
    let length = value(owners.length, "the length");
    let radius = value(owners.radius, "the radius");
    let setback = value(owners.setback, "the setback");
    let angle = owners.angle.and_then(|record| {
        let angle = source.scalar(record, Quantity::ANGLE, Angle::new);
        if angle.is_none() {
            source.unstated("the angle");
        }
        angle
    });
    let shown = stored.gap_form.filter(|_| stored.takes_gap_form());
    let form = if !stored.form_is_derived() {
        stored.form
    } else if owners.angle.is_some() {
        DesignHemForm::Rolled
    } else if owners.radius.is_some() {
        DesignHemForm::Teardrop
    } else {
        match shown {
            Some(DesignHemGapForm::Flat) => DesignHemForm::Flat,
            Some(DesignHemGapForm::Open) => DesignHemForm::Open,
            None => stored.form,
        }
    };
    let frame = match stored.frame {
        DesignHemFrame::VersionSeven => None,
        DesignHemFrame::Earlier => Some("the scope is no version-7 record, and the operation after its form word is read in the layout of an edge flange before version 7 (DR-09A)"),
        DesignHemFrame::Fixed => Some("the frame does not close in the grammar of its version, and its values are read at the places of an edge flange with one result before version 7 (DR-09A)"),
    };
    if let Some(assumed) = frame {
        source.assume(F3dLossCode::HemEarlierFrameAssumed, assumed);
    }
    if form != stored.form {
        if let DesignHemForm::Unknown(code) = stored.form {
            native_options.insert(
                cadmpeg_ir::codec_name!("f3d:hem_form"),
                NativeOption::Integer(Dimension::Literal(i64::from(code))),
            );
        }
        source.assume(
            F3dLossCode::HemFormAssumed,
            "the form word is 0, or it names no form of these parameters in a frame that is assumed, and the form is taken from the parameters and the bends of the hem (DR-09A)",
        );
    }
    if shown.is_some() {
        source.mark("value.kind.value.form", Exactness::Derived);
    }
    // A flat or open hem runs from the outer apex of its fold to its free end.
    let length_basis = Some(HemLengthBasis::OuterApex);
    let form = match form {
        DesignHemForm::Flat => HemForm::Flat {
            length,
            length_basis,
            gap: gap.map(|gap| match gap {
                Dimension::Literal(gap) => Dimension::Literal(gap.into()),
                Dimension::Parameter(gap) => Dimension::Parameter(gap),
                Dimension::Negated(gap) => Dimension::Negated(gap),
            }),
        },
        DesignHemForm::Open => HemForm::Open {
            length,
            length_basis,
            gap,
        },
        DesignHemForm::Rolled => HemForm::Rolled { radius, angle },
        DesignHemForm::Teardrop => HemForm::Teardrop {
            radius,
            length,
            gap,
        },
        form @ (DesignHemForm::Unstated | DesignHemForm::Double | DesignHemForm::Unknown(_)) => {
            for (name, value) in [
                (cadmpeg_ir::codec_name!("f3d:hem_gap"), gap),
                (cadmpeg_ir::codec_name!("f3d:hem_length"), length),
                (cadmpeg_ir::codec_name!("f3d:hem_radius"), radius),
                (cadmpeg_ir::codec_name!("f3d:hem_setback"), setback),
            ] {
                if let Some(value) = value {
                    native_options.insert(name, length_option(value));
                }
            }
            if let Some(angle) = angle {
                native_options.insert(
                    cadmpeg_ir::codec_name!("f3d:hem_angle"),
                    NativeOption::Angle(angle),
                );
            }
            match form {
                DesignHemForm::Double => {
                    source.unstated("the profile of a double hem");
                    HemForm::Native(cadmpeg_core::nonblank_literal!("f3d:double"))
                }
                DesignHemForm::Unknown(code) => {
                    native_options.insert(
                        cadmpeg_ir::codec_name!("f3d:hem_form"),
                        NativeOption::Integer(Dimension::Literal(i64::from(code))),
                    );
                    source.unstated("the form of the hem");
                    HemForm::Native(cadmpeg_core::nonblank_literal!("f3d:hem_form"))
                }
                _ => {
                    source.unstated("the choice of a flat or an open hem");
                    HemForm::Native(cadmpeg_core::nonblank_literal!("f3d:gap_length"))
                }
            }
        }
    };
    sheet_metal(
        SheetMetalKind::Hem(Hem {
            edges,
            form,
            side: Some(if stored.flipped {
                HemSide::OppositeFace
            } else {
                HemSide::SelectedEdgeFace
            }),
            position: Some(match stored.bend_position {
                SheetMetalHemBendPosition::Adjacent => BendPosition::AtEdge,
                SheetMetalHemBendPosition::Tangent => BendPosition::TangentToSide,
            }),
            rule: rule(Some(stored.settings_record_index), source),
        }),
        native_options,
    )
}

fn length_option(value: Dimension<PositiveLength>) -> NativeOption {
    NativeOption::Length(match value {
        Dimension::Literal(value) => Dimension::Literal(value.into()),
        Dimension::Parameter(parameter) => Dimension::Parameter(parameter),
        Dimension::Negated(parameter) => Dimension::Negated(parameter),
    })
}

/// A contour flange. Where its record does not give the extent and the side of
/// the sheet, or its profile does not read, its values are native options.
pub(super) fn contour_flange(
    stored: Option<&DesignContourFlangeOperation>,
    source: &mut Source<'_>,
) -> FeatureOperation {
    if let Some(typed) = stored.and_then(|stored| contour::typed(stored, source)) {
        return typed;
    }
    let mut native_options = NativeOptions::new();
    let role = |role: &str, source: &Source<'_>| {
        source
            .role(role, &ValueKind::Quantity(Quantity::LENGTH))
            .map(|parameter| NativeOption::Length(Dimension::Parameter(parameter.id.clone())))
    };
    let literal = |value: f64| {
        Length::new(value * MM_PER_CM).map(|value| NativeOption::Length(Dimension::Literal(value)))
    };
    let real = |value| NativeOption::Real(Dimension::Literal(value));
    let travel = stored.and_then(|stored| stored.travel.as_ref());
    let distance = match travel {
        Some(travel) => source
            .scalar(travel.owner.value, Quantity::LENGTH, |value| {
                Length::new(value * MM_PER_CM)
            })
            .map(NativeOption::Length),
        None => role("AlongDistance", source),
    };
    if travel.is_some_and(|travel| travel.owner_role_assumed) && distance.is_some() {
        source.assume(
            F3dLossCode::ContourVectorOwnerDistanceRoleAssumed,
            "the one registered owner reference after a unit vector is read as the AlongDistance owner",
        );
    }
    let current = stored.and_then(|stored| stored.current.as_ref());
    let against = match current.and_then(|current| current.against_owner.as_ref()) {
        Some(owner) => {
            let against = source.scalar(owner.value, Quantity::LENGTH, |value| {
                Length::new(value * MM_PER_CM)
            });
            if against.is_none() {
                source.unstated("the second distance");
            }
            against.map(NativeOption::Length)
        }
        None => role("AgainstDistance", source),
    };
    let direction = travel.and_then(|travel| travel.direction.as_ref());
    if direction.is_some() {
        source.assume(
            F3dLossCode::ContourOwnerVectorDirectionAssumed,
            "the unit vector before the AlongDistance owner is read as the direction of travel",
        );
    }
    let along_normal = direction.is_none() && current.is_some();
    let radius = role("BendRadius", source);
    let ruled = stored.and_then(|stored| stored.rule.as_ref());
    let settings = stored.and_then(|stored| stored.settings.as_ref());
    let own_radius = radius.is_some()
        || current.is_some_and(|current| current.bend_radius_override)
        || source
            .read
            .settings(source.scope, settings.map(|settings| settings.value))
            .is_some_and(DesignSheetMetalSettings::overrides_bend_radius);
    let rule_radius = ruled
        .filter(|_| !own_radius)
        .and_then(|rule| literal(rule.bend_radius.as_ref()?.value.get()));
    if rule_radius.is_some() {
        if ruled.is_some_and(|rule| rule.values_assumed) {
            source.assume(
                F3dLossCode::ContourRuleRadiusAssumed,
                "the second entry of the linked version-0 rule is read as the inside bend radius, and the flange is assumed to be built with it",
            );
        } else if current.is_none() {
            source.assume(
                F3dLossCode::ContourRuleRadiusAssumed,
                "the flange is assumed to be built with the inside bend radius of the linked rule",
            );
        }
    } else if radius.is_none() {
        source.unstated("the bend radius");
    }
    if let Some(rule) = ruled {
        if rule.reference_assumed {
            source.assume(
                F3dLossCode::ContourSettingsRuleReferenceAssumed,
                format_args!(
                    "the one registered rule {} before the settings tail is read as the linked rule",
                    rule.record_index
                ),
            );
        }
        if rule.values_assumed && rule.k_factor.is_some() {
            source.assume(
                F3dLossCode::ContourMaterialScalarFactorAssumed,
                "the material scalar of the linked version-0 rule is read as the neutral-axis factor",
            );
        }
    }
    let inline = stored.and_then(|stored| stored.inline_thickness.as_ref());
    if ruled.is_none() && inline.is_some() {
        source.assume(
            F3dLossCode::ContourInlineThicknessAssumed,
            "the positive scalar after the source-carrier reference is read as the thickness in database centimetres",
        );
    }
    let thickness = ruled
        .map(|rule| rule.thickness.value)
        .or(inline.map(|value| value.value))
        .and_then(|value| literal(value.get()));
    let carrier = stored.and_then(|stored| stored.carrier.as_ref());
    let group_profile = source
        .group(DesignOperandRole::PROFILE)
        .and_then(|group| source.read.profile(source.scope, group, None))
        .filter(selection_has_resolved_target);
    if group_profile
        .as_ref()
        .is_some_and(selection_has_sketch_native_pick)
    {
        source.unread.push("the regions of the profile selection");
    }
    let profile_selection =
        group_profile.or_else(|| carrier.map(|carrier| read::record(carrier.value)));
    let frame = current.is_some()
        || stored
            .is_some_and(|stored| stored.settings.is_some() && stored.profile_control.is_some());
    for (held, operand) in [
        (frame, "a control of the operation frame"),
        (profile_selection.is_some(), "the profile"),
        (distance.is_some(), "the distance"),
        (direction.is_some() || along_normal, "the direction"),
        (thickness.is_some(), "the thickness"),
        (ruled.is_some(), "the sheet-metal rule"),
        (
            ruled.is_none_or(|rule| rule.k_factor.is_some()),
            "the neutral-axis factor",
        ),
        (stored.is_some(), "the result operation"),
    ] {
        if !held {
            source.unstated(operand);
        }
    }
    for (name, value) in [
        (
            cadmpeg_ir::codec_name!("f3d:contour_flange_distance"),
            distance,
        ),
        (
            cadmpeg_ir::codec_name!("f3d:contour_flange_against_distance"),
            against,
        ),
        (
            cadmpeg_ir::codec_name!("f3d:contour_flange_direction"),
            direction
                .map(|direction| NativeOption::Vector(FiniteVector3::from(direction.value)))
                .or(
                    along_normal.then_some(NativeOption::Text(Dimension::Literal(
                        cadmpeg_core::nonblank_literal!("profile_normal"),
                    ))),
                ),
        ),
        (
            cadmpeg_ir::codec_name!("f3d:contour_flange_symmetric"),
            current
                .filter(|current| current.extent == DesignContourExtent::Symmetric)
                .map(|_| NativeOption::Bool(Dimension::Literal(true))),
        ),
        (
            cadmpeg_ir::codec_name!("f3d:contour_flange_side"),
            current.map(|current| {
                NativeOption::Text(Dimension::Literal(match current.side {
                    DesignFlangeSide::SideOne => cadmpeg_core::nonblank_literal!("side_one"),
                    DesignFlangeSide::SideTwo => cadmpeg_core::nonblank_literal!("side_two"),
                    DesignFlangeSide::Centered => cadmpeg_core::nonblank_literal!("centered"),
                }))
            }),
        ),
        (
            cadmpeg_ir::codec_name!("f3d:contour_flange_rule_radius"),
            rule_radius,
        ),
        (cadmpeg_ir::codec_name!("f3d:bend_radius"), radius),
        (
            cadmpeg_ir::codec_name!("f3d:contour_flange_thickness"),
            thickness,
        ),
        (
            cadmpeg_ir::codec_name!("f3d:contour_flange_rule_k_factor"),
            ruled.and_then(|rule| Some(real(rule.k_factor.as_ref()?.value))),
        ),
        (
            cadmpeg_ir::codec_name!("f3d:contour_flange_operation"),
            stored.map(|stored| {
                NativeOption::Integer(Dimension::Literal(i64::from(stored.operation.value)))
            }),
        ),
        (
            cadmpeg_ir::codec_name!("f3d:contour_flange_profile"),
            profile_selection.map(NativeOption::Selection),
        ),
    ] {
        if let Some(value) = value {
            native_options.insert(name, value);
        }
    }
    sheet_metal(
        SheetMetalKind::Native(cadmpeg_core::nonblank_literal!("f3d:ContourFlange")),
        native_options,
    )
}

/// A selection with no read picks whose native reference is the group at
/// `record`.
fn unread_group<O: MemberOrder>(
    record: Option<u32>,
    operand: &'static str,
    source: &mut Source<'_>,
) -> Selection<O> {
    let group = record.and_then(|record| {
        source
            .read
            .groups(source.scope)
            .iter()
            .find(|group| group.record_index == record)
    });
    let name = group.map_or(source.scope.id.as_str(), |group| group.id.as_str());
    source.unread.push(operand);
    Selection {
        native: vec![name.to_owned()].try_into().ok(),
        ..selections::unread()
    }
}

/// The selection of the members of the group at `record`, or one with no read
/// picks where the group does not read.
fn stored_group(
    record: Option<u32>,
    operand: &'static str,
    source: &mut Source<'_>,
) -> SetSelection {
    let group = record
        .and_then(|record| source.read.group_at(source.scope, record))
        .filter(|group| !group.members().is_empty());
    match group {
        Some(group) => source.members(Some(group), operand),
        None => unread_group(record, operand, source),
    }
}

/// An unfold. Its bend group names both faces of each picked bend.
pub(super) fn unfold(
    stored: Option<&DesignUnfoldOperation>,
    source: &mut Source<'_>,
) -> FeatureOperation {
    let mut native_options = NativeOptions::new();
    if let Some(factor) = stored.and_then(|stored| stored.rule_k_factor.as_ref()) {
        native_options.insert(
            cadmpeg_ir::codec_name!("f3d:unfold_k_factor"),
            NativeOption::Real(Dimension::Literal(factor.value)),
        );
    } else if stored.is_some() {
        source.unstated("the neutral-axis factor");
    } else {
        source.unstated("the operation frame");
    }
    if let Some(stored) = stored.filter(|stored| stored.rule_k_factor.is_some()) {
        if stored.rule_reference_assumed {
            source.assume(
                F3dLossCode::UnfoldSettingsRuleReferenceAssumed,
                "the one registered rule before the settings tail is read as the linked rule",
            );
        }
        if stored.rule_values_assumed {
            source.assume(
                F3dLossCode::UnfoldMaterialScalarFactorAssumed,
                "the material scalar of the linked version-0 rule is read as the neutral-axis factor",
            );
        }
    }
    let fixed = stored.map(|stored| stored.stationary_group.value);
    let fixed = stored_group(fixed, "the stationary face", source);
    let bends = match stored.map(|stored| stored.control.value) {
        Some(1) => {
            source.assume(
                F3dLossCode::UnfoldAllBendsFlagAssumed,
                "control 1 is read as the all-bends flag (SM-02)",
            );
            BendSet::All
        }
        control => {
            if let Some(control) = control.filter(|control| *control != 0) {
                native_options.insert(
                    cadmpeg_ir::codec_name!("f3d:unfold_all_bends"),
                    NativeOption::Integer(Dimension::Literal(i64::from(control))),
                );
                source.unstated("the all-bends control");
            }
            let bends = stored.map(|stored| stored.bend_group.value);
            BendSet::Selected(stored_group(bends, "the bends", source))
        }
    };
    sheet_metal(
        SheetMetalKind::Unfold {
            fixed: Some(fixed),
            bends: Some(bends),
        },
        native_options,
    )
}

/// A refold. Its group names the operations between it and the unfold that it
/// folds back.
pub(super) fn refold(
    stored: Option<&DesignRefoldOperation>,
    source: &mut Source<'_>,
) -> FeatureOperation {
    let mut native_options = NativeOptions::new();
    let picks = stored.map_or_else(Vec::new, |stored| {
        stored
            .members
            .iter()
            .map(|member| {
                source
                    .read
                    .scope(source.scope, member.value)
                    .and_then(|feature| source.read.feature(feature))
                    .unwrap_or_else(|| {
                        read::named(PickTarget::Native { within: None }, member.value)
                    })
            })
            .collect()
    });
    let group = source.selection(picks, "the refold group");
    native_options.insert(
        cadmpeg_ir::codec_name!("f3d:refold_group"),
        NativeOption::OrderedSelection(group),
    );
    source.unstated("the bends");
    sheet_metal(SheetMetalKind::Refold { bends: None }, native_options)
}

/// The bend-line record that names the line group `line`.
fn bend_line_of<'a>(
    line: &DesignConstructionOperandGroup,
    links: &'a [DesignBendLine],
) -> Option<&'a DesignBendLine> {
    links
        .iter()
        .find(|link| link.line_group.value == line.record_index)
}

/// Where the bend lies against its lines, where the bend-line record of every
/// line stores the same known position.
fn bend_zone(lines: &[&DesignConstructionOperandGroup], source: &Source<'_>) -> Option<BendZone> {
    let links = &source.scope.bend_operation()?.lines;
    let mut zones = lines.iter().map(|line| {
        bend_line_of(line, links).and_then(|link| match link.line_position.value {
            0 => Some(BendZone::MovingSide),
            1 => Some(BendZone::Centered),
            2 => Some(BendZone::FixedSide),
            _ => None,
        })
    });
    let first = zones.next()??;
    zones.all(|zone| zone == Some(first)).then_some(first)
}

/// The angle that the bend-line record of each line names, where every line has
/// one member and one record.
fn linked_angles<'a>(
    lines: &[&DesignConstructionOperandGroup],
    source: &Source<'a>,
) -> Option<Vec<&'a DesignParameter>> {
    let kind = ValueKind::Quantity(Quantity::ANGLE);
    let links = &source.scope.bend_operation()?.lines;
    if links.len() != lines.len() {
        return None;
    }
    lines
        .iter()
        .map(|line| {
            let [_] = line.members() else {
                return None;
            };
            let link = bend_line_of(line, links)?;
            source
                .owner(link.angle_owner.value, &kind)
                .filter(|parameter| pattern::has_role(parameter, "BendAngle"))
        })
        .collect()
}

/// The angle of each line of the bend, where every line group has one member and
/// is followed by one angle owner before the next line group.
fn tabled_angles<'a>(
    lines: &[&DesignConstructionOperandGroup],
    source: &Source<'a>,
) -> Option<Vec<&'a DesignParameter>> {
    let kind = ValueKind::Quantity(Quantity::ANGLE);
    let references = source.scope.reference_members();
    lines
        .iter()
        .map(|line| {
            let [_] = line.members() else {
                return None;
            };
            let mut owned = references
                .values()
                .skip_while(|record| **record != line.record_index)
                .skip(1)
                .take_while(|record| lines.iter().all(|other| other.record_index != **record))
                .filter_map(|record| source.owner(*record, &kind))
                .filter(|parameter| pattern::has_role(parameter, "BendAngle"));
            let angle = owned.next()?;
            owned.next().is_none().then_some(angle)
        })
        .collect()
}

/// The angle of each of several lines, one of `angles` for each. The bend-line
/// records name it. Where they do not, or where the reference table shows
/// another one, the table gives it.
fn line_angles<'a>(
    lines: &[&DesignConstructionOperandGroup],
    angles: &[&DesignParameter],
    source: &mut Source<'a>,
) -> Option<Vec<&'a DesignParameter>> {
    let complete = |found: &Vec<&DesignParameter>| found.len() == angles.len();
    let linked = linked_angles(lines, source).filter(complete);
    let Some(tabled) = tabled_angles(lines, source).filter(complete) else {
        return linked;
    };
    let agrees = linked.is_some_and(|linked| {
        let ids = linked.iter().map(|parameter| &parameter.id);
        ids.eq(tabled.iter().map(|parameter| &parameter.id))
    });
    if !agrees {
        source.assume(
            F3dLossCode::BendLineOwnerOrderAssumed,
            "no bend-line records that agree with the reference table name the angle of each line, and each angle is taken as that of the line group before it (SM-01)",
        );
    }
    Some(tabled)
}

/// A bend along the lines of its line groups. The angle of one line is typed
/// where it is positive. The angles of several lines are listed in the order of
/// `f3d:bend_lines`, because the typed selection has no order.
pub(super) fn bend(source: &mut Source<'_>) -> FeatureOperation {
    let mut native_options = NativeOptions::new();
    let is_line = |role| role == DesignOperandRole::ROLE_0X21;
    let lines = source
        .read
        .groups(source.scope)
        .iter()
        .copied()
        .filter(|group| is_line(group.role()))
        .collect::<Vec<_>>();
    let line = source.role_members(is_line, "the bend lines");
    let angles = source.roles("BendAngle", &ValueKind::Quantity(Quantity::ANGLE));
    let angle = match angles.as_slice() {
        [angle] if lines.len() == 1 && states(angle, |value| value > 0.0) => {
            Some(Dimension::Parameter(angle.id.clone()))
        }
        [] => {
            source.unstated("the angle");
            None
        }
        angles => {
            let paired = (lines.len() > 1)
                .then(|| line_angles(&lines, angles, source))
                .flatten();
            if paired.is_some() {
                let ordered = source.role_members(is_line, "the bend lines");
                native_options.insert(
                    cadmpeg_ir::codec_name!("f3d:bend_lines"),
                    NativeOption::OrderedSelection(ordered),
                );
            } else if lines.len() > 1 {
                source.unstated("the line of each angle");
            }
            native_options.insert(
                cadmpeg_ir::codec_name!("f3d:bend_angle"),
                NativeOption::List(
                    paired
                        .as_deref()
                        .unwrap_or(angles)
                        .iter()
                        .map(|angle| NativeOption::Angle(Dimension::Parameter(angle.id.clone())))
                        .collect(),
                ),
            );
            None
        }
    };
    let overridden = source
        .read
        .settings(source.scope, None)
        .is_some_and(DesignSheetMetalSettings::overrides_bend_radius);
    let radius = bend_radius(None, false, source);
    let radius = typed_bend_radius(radius, overridden, &mut native_options);
    let zone = bend_zone(&lines, source);
    if zone.is_none() {
        source.unstated("the position of the lines in the bend");
    }
    let stationary = source.group(DesignOperandRole::ROLE_0X10);
    native_options.insert(
        cadmpeg_ir::codec_name!("f3d:bend_stationary"),
        NativeOption::Selection(source.members(stationary, "the stationary face")),
    );
    if stationary.is_some() {
        source.assume(
            F3dLossCode::BendStationaryRoleAssumed,
            "the group of role 0x10 is read as the stationary face",
        );
    }
    sheet_metal(
        SheetMetalKind::Bend {
            line,
            angle,
            radius,
            radius_side: Some(RadiusSide::Inside),
            flat_length: None,
            zone,
            line_face: None,
            fixed_side: None,
        },
        native_options,
    )
}

/// A thin solid turned into sheet metal. Its first face group is the face that
/// stays in place. The scope stores neither its body nor its rule.
pub(super) fn convert(
    stored: Option<&DesignConvertOperation>,
    source: &mut Source<'_>,
) -> FeatureOperation {
    let faces = source
        .read
        .groups(source.scope)
        .iter()
        .filter(|group| group.role() == DesignOperandRole::ROLE_0X10)
        .map(|group| group.record_index)
        .collect::<Vec<_>>();
    let mut source_settings = NativeOptions::new();
    let fixed = if let [fixed, second] = faces.as_slice() {
        source_settings.insert(
            cadmpeg_ir::codec_name!("f3d:convert_second_face"),
            NativeOption::Selection(source.listed([*second], "the second face")),
        );
        if stored.is_none_or(|stored| !stored.point_pick_repeats_first_face) {
            source.assume(
                F3dLossCode::ConvertFaceOrderAssumed,
                "the first face group is read as the face that stays in place, because the point pick does not select the same face (DR-4156)",
            );
        }
        source.listed([*fixed], "the face that stays in place")
    } else {
        source.unread("the face that stays in place")
    };
    let body = source.unread("the converted body");
    let made = stored.and_then(|stored| {
        let made = stored.rule.as_ref()?;
        let rule = source
            .read
            .rule_record(source.scope, u64::from(made.record_index))?;
        Some((made, rule))
    });
    if made.is_some() {
        source.assume(
            F3dLossCode::ConvertRuleAssumed,
            "the one sheet-metal rule whose name ends in `(Convert)` is read as the rule of the conversion (DR-4156)",
        );
    } else {
        source.unstated("the sheet-metal rule");
    }
    let thickness = made
        .as_ref()
        .and_then(|(made, _)| positive(made.thickness?.value.get()));
    if thickness.is_none() {
        source.unstated("the thickness");
    }
    FeatureOperation::SheetMetal(Box::new(SheetMetal {
        kind: SheetMetalKind::Convert(Convert {
            body,
            fixed,
            thickness: thickness.map(Dimension::Literal),
            from: ConvertFrom::ThinSolid,
            rips: Vec::new(),
            bend: BendSpec {
                radius: None,
                radius_side: None,
                relief: None,
            },
            keep_solid: None,
            rule: made.map(|(_, rule)| rule),
        }),
        allowance: None,
        native_options: NativeOptions::new(),
        source_settings,
    }))
}

#[cfg(test)]
mod tests;
