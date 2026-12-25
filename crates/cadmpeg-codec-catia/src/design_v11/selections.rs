// SPDX-License-Identifier: Apache-2.0
//! The selections of the part's features (§5.8).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, ConstructionKind, InputReference,
};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId, SketchId};
use cadmpeg_ir::design::names::{CodecName, NameKind, NativeName, NativeNameValue, TopoName};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::selection::{
    Anchor, DatumPart, MemberOrder, Members, NativeOwner, OrderedSelection, PickTarget, Picked,
    Picks, PrincipalEntity, Propagation, RuleTerm, Selection, SelectionRule,
};

use crate::operation::{Pick, Record, Selected, SketchPick, Target};

#[derive(Clone, Copy)]
pub(super) enum Place<'a> {
    /// A member of a body, after the members `before` in stored order.
    Body {
        container: &'a ContainerId,
        before: &'a [Member],
        /// The feature is the first to build material in the body.
        first: bool,
    },
    /// A member of an unordered container: a set, or the part's group where
    /// it is `None`.
    Unordered { container: Option<&'a ContainerId> },
}

impl Place<'_> {
    pub(super) const fn anchor(self) -> Anchor {
        match self {
            Self::Body { .. } => Anchor::Input,
            Self::Unordered { .. } => Anchor::Current,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Home {
    Body(ContainerId),
    /// An unordered container: a set, or the part's group where it is
    /// `None`.
    Unordered(Option<ContainerId>),
}

pub(super) struct Homes {
    pub(super) features: BTreeMap<FeatureId, Home>,
    pub(super) stateless: BTreeSet<FeatureId>,
    pub(super) sketches: BTreeMap<SketchId, FeatureId>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Field {
    Any,
    /// Topology, a sketch or an element of it, or the result of a feature.
    Geometry,
    /// What a feature sweeps: geometry other than a vertex or a body.
    Profile,
    /// A curve.
    Path,
    /// A point or a plane that ends a path.
    Limit,
    Edge,
    Face,
    /// A curve of a sketch, or an edge.
    BendLine,
    /// A curve of a sketch.
    SketchCurve,
    Body,
    BodyOrFace,
    /// The result of the feature that the record is.
    Result,
}

impl Field {
    fn stated(self, target: &Target) -> Option<PickTarget> {
        if self == Self::Result {
            return Some(result(target));
        }
        let pick = element(target);
        self.admits(target, &pick).then_some(pick)
    }

    fn admits(self, target: &Target, pick: &PickTarget) -> bool {
        use PrincipalEntity::{XAxis, YAxis, ZAxis};
        match pick {
            PickTarget::Entity(name) => {
                self != Self::SketchCurve && kind(name).is_none_or(|kind| self.admits_kind(kind))
            }
            PickTarget::Sketch(_) => {
                matches!(
                    self,
                    Self::Any | Self::Geometry | Self::Profile | Self::Path
                )
            }
            PickTarget::SketchEntity(_) => !matches!(
                self,
                Self::Body | Self::BodyOrFace | Self::Edge | Self::Face
            ),
            PickTarget::Principal {
                entity: XAxis | YAxis | ZAxis,
                ..
            }
            | PickTarget::Datum {
                part: Some(DatumPart::Principal(XAxis | YAxis | ZAxis)),
                ..
            } => self == Self::Any,
            PickTarget::SketchFrame { .. }
            | PickTarget::Principal { .. }
            | PickTarget::Datum { .. } => matches!(self, Self::Any | Self::Limit),
            PickTarget::FeatureResult(_) => match self {
                Self::Limit | Self::Edge | Self::Face | Self::BendLine | Self::SketchCurve => false,
                Self::Body | Self::BodyOrFace => !target.stateless,
                _ => true,
            },
            _ => self == Self::Any,
        }
    }

    const fn admits_kind(self, kind: NameKind) -> bool {
        match self {
            Self::Any | Self::Geometry | Self::Result => true,
            Self::Profile => !matches!(kind, NameKind::Vertex | NameKind::Body),
            Self::Path => matches!(kind, NameKind::Edge | NameKind::Curve),
            Self::Limit => {
                matches!(kind, NameKind::Vertex | NameKind::Face | NameKind::Surface)
            }
            Self::Edge | Self::BendLine => matches!(kind, NameKind::Edge),
            Self::Face => matches!(kind, NameKind::Face),
            Self::SketchCurve => false,
            Self::Body => matches!(kind, NameKind::Body),
            Self::BodyOrFace => matches!(kind, NameKind::Body | NameKind::Face),
        }
    }
}

pub(super) fn kind(name: &TopoName) -> Option<NameKind> {
    match name {
        TopoName::Generated { kind, .. } => Some(*kind),
        TopoName::Modified { from: of, .. }
        | TopoName::Split { from: of, .. }
        | TopoName::Instance { of, .. } => kind(of),
        TopoName::Merged { from, .. } => {
            let mut kinds = from.iter().map(kind);
            kinds
                .next()
                .flatten()
                .filter(|first| kinds.all(|kind| kind == Some(*first)))
        }
        TopoName::Blend { .. } => Some(NameKind::Face),
        TopoName::Bounded { .. } => Some(NameKind::Edge),
        TopoName::Meeting { .. } => Some(NameKind::Vertex),
        TopoName::Root { .. } => Some(NameKind::Body),
    }
}

#[derive(Clone, Copy)]
pub(super) struct Reach<'a> {
    pub(super) place: Place<'a>,
    pub(super) homes: &'a Homes,
}

impl Reach<'_> {
    fn anchor(self, feature: &FeatureId, stateless: bool) -> Option<Anchor> {
        let home = self.homes.features.get(feature)?;
        let member = Member::Feature(feature.clone());
        let reached = match (self.place, home) {
            (Place::Body { before, .. }, _) if before.contains(&member) => {
                return Some(Anchor::Input);
            }
            (_, Home::Unordered(_)) if stateless => return Some(Anchor::Current),
            (Place::Body { container, .. }, Home::Body(body)) => body != container,
            (Place::Body { .. }, Home::Unordered(_)) => true,
            (Place::Unordered { container }, Home::Unordered(set)) if container == set.as_ref() => {
                true
            }
            (Place::Unordered { .. }, _) => return Some(Anchor::Current),
        };
        reached.then_some(Anchor::Pinned(Position::After(member)))
    }

    pub(super) fn sketch<O: MemberOrder>(
        self,
        sketch: &SketchId,
        target: PickTarget,
    ) -> Result<Option<Selection<O>>, CodecError> {
        self.homes
            .sketches
            .get(sketch)
            .and_then(|feature| self.anchor(feature, true))
            .map(|at| named(at, vec![Picked::new(target)]))
            .transpose()
    }

    pub(super) fn rule<O: MemberOrder>(
        self,
        seeds: &[Target],
        rule: SelectionRule,
        propagation: Option<Propagation>,
    ) -> Result<Selection<O>, CodecError> {
        let (at, seeds) = self.placed(seeds, Field::Geometry)?;
        Ok(Selection {
            at,
            picks: Picks::Rule {
                terms: vec![RuleTerm {
                    rule,
                    seeds: Members::new(seeds).map_err(CodecError::malformed)?,
                    propagation,
                }],
                excluded: Vec::new(),
                resolved: None,
            },
            native: None,
        })
    }

    fn entities(self, targets: &[Target]) -> Anchor {
        let mut makers = targets
            .iter()
            .filter_map(|target| match target.selected.as_deref() {
                Some(Selected::Entity { maker, .. }) => Some(maker.as_ref()),
                Some(Selected::Sketch(_) | Selected::Frame { .. }) | None => None,
            });
        makers
            .next()
            .flatten()
            .filter(|first| makers.all(|maker| maker == Some(*first)))
            .filter(|maker| matches!(self.homes.features.get(*maker), Some(Home::Unordered(_))))
            .and_then(|maker| self.anchor(maker, self.homes.stateless.contains(maker)))
            .unwrap_or_else(|| self.place.anchor())
    }

    pub(super) fn one<O: MemberOrder>(
        self,
        target: &Target,
        field: Field,
    ) -> Result<Selection<O>, CodecError> {
        self.records(std::slice::from_ref(target), field)
    }

    pub(super) fn records<O: MemberOrder>(
        self,
        targets: &[Target],
        field: Field,
    ) -> Result<Selection<O>, CodecError> {
        let (at, picks) = self.placed(targets, field)?;
        named(at, picks)
    }

    fn stated(
        self,
        target: &Target,
        field: Field,
        entities: &Anchor,
    ) -> Option<(Anchor, PickTarget)> {
        if target.external || target.withheld {
            return None;
        }
        let sketched = || match target.selected.as_deref() {
            Some(Selected::Sketch(SketchPick { sketch, .. })) => {
                let at = self.anchor(self.homes.sketches.get(sketch)?, true)?;
                Some((at, sketch))
            }
            Some(Selected::Entity { .. } | Selected::Frame { .. }) | None => None,
        };
        let Some(pick) = field.stated(target) else {
            let (at, sketch) = sketched()?;
            let within = Some(NativeOwner::Sketch(sketch.clone()));
            return Some((at, PickTarget::Native { within }));
        };
        let at = match &pick {
            PickTarget::Entity(_) => entities.clone(),
            PickTarget::Principal { .. } => self.place.anchor(),
            PickTarget::Datum { feature, .. } => self.anchor(feature, true)?,
            PickTarget::FeatureResult(feature) => self.anchor(feature, target.stateless)?,
            _ => sketched()?.0,
        };
        Some((at, pick))
    }

    fn placed(self, targets: &[Target], field: Field) -> Result<(Anchor, Vec<Picked>), CodecError> {
        let entities = self.entities(targets);
        let stated = targets
            .iter()
            .map(|target| self.stated(target, field, &entities))
            .collect::<Vec<_>>();
        let mut anchors = stated.iter().flatten().map(|(anchor, _)| anchor);
        let at = match anchors.next() {
            None => self.place.anchor(),
            Some(first) if anchors.clone().all(|anchor| anchor == first) => first.clone(),
            Some(first) if *first == Anchor::Input => Anchor::Input,
            Some(_) if anchors.any(|anchor| *anchor == Anchor::Input) => Anchor::Input,
            Some(_) => Anchor::Current,
        };
        let picks = targets
            .iter()
            .zip(stated)
            .map(|(target, stated)| {
                let pick = stated
                    .filter(|(anchor, _)| at == Anchor::Current || *anchor == at)
                    .map_or(PickTarget::Native { within: None }, |(_, pick)| pick);
                picked_record(pick, &target.native_ref)
            })
            .collect::<Result<Vec<_>, CodecError>>()?;
        Ok((at, picks))
    }

    pub(super) fn picks<O: MemberOrder>(self, picks: &[Pick]) -> Result<Selection<O>, CodecError> {
        let targets = picks
            .iter()
            .filter_map(|pick| match pick {
                Pick::Record(target) => Some(target.clone()),
                Pick::Principal(_) => None,
            })
            .collect::<Vec<_>>();
        if targets.len() == picks.len() {
            return self.records(&targets, Field::Any);
        }
        let (at, records) = if targets.is_empty() {
            (self.place.anchor(), Vec::new())
        } else {
            self.placed(&targets, Field::Any)?
        };
        let mut records = records.into_iter();
        let picks = picks
            .iter()
            .filter_map(|pick| match pick {
                Pick::Record(_) => records.next(),
                Pick::Principal(entity) => Some(Picked::new(principal(*entity))),
            })
            .collect();
        named(at, picks)
    }
}

const fn principal(entity: PrincipalEntity) -> PickTarget {
    PickTarget::Principal {
        entity,
        container: None,
    }
}

fn element(target: &Target) -> PickTarget {
    match target.selected.as_deref() {
        Some(Selected::Entity { name, .. }) => PickTarget::Entity(name.clone()),
        Some(Selected::Sketch(pick)) => pick.target.clone(),
        Some(Selected::Frame { feature, entity }) => PickTarget::Datum {
            feature: feature.clone(),
            part: Some(DatumPart::Principal(*entity)),
        },
        None => match (target.principal, target.datum) {
            (Some(entity), _) => principal(entity),
            (None, Some(_)) => PickTarget::Datum {
                feature: target.feature.clone(),
                part: None,
            },
            (None, None) => result(target),
        },
    }
}

fn result(target: &Target) -> PickTarget {
    PickTarget::FeatureResult(target.feature.clone())
}

pub(super) const fn unread<O: MemberOrder>(at: Anchor) -> Selection<O> {
    Selection {
        at,
        picks: Picks::Unread,
        native: None,
    }
}

pub(super) fn named<O: MemberOrder>(
    at: Anchor,
    picks: Vec<Picked>,
) -> Result<Selection<O>, CodecError> {
    Selection::named(at, picks).map_err(CodecError::malformed)
}

pub(super) fn picked_record(target: PickTarget, record: &str) -> Result<Picked, CodecError> {
    let value = NonBlankString::new(record)
        .ok_or_else(|| CodecError::malformed("CATIA record name is blank"))?;
    Ok(Picked {
        native: Some(NativeName {
            codec: cadmpeg_ir::codec_id!("catia"),
            value: NativeNameValue::Text(value),
        }),
        ..Picked::new(target)
    })
}

pub(super) fn own_body<O: MemberOrder>(place: Place<'_>) -> Result<Selection<O>, CodecError> {
    match place {
        Place::Body { container, .. } => named(
            Anchor::Input,
            vec![Picked::new(PickTarget::ContainerResult(container.clone()))],
        ),
        Place::Unordered { .. } => Ok(unread(Anchor::Current)),
    }
}

pub(super) fn construction<K: ConstructionKind>(input: ConstructionInput) -> Construction<K> {
    Construction::new(vec![input], None)
}

pub(super) fn construction_on<K: ConstructionKind>(picks: OrderedSelection) -> Construction<K> {
    construction(ConstructionInput {
        role: None,
        reference: Some(InputReference::Picks(picks)),
        value: None,
        reversed: None,
    })
}

pub(super) fn unread_construction<K: ConstructionKind>(at: Anchor) -> Construction<K> {
    construction_on(unread(at))
}

pub(super) fn parents<'a>(
    record: &Record,
    place: Place<'_>,
    lookup: impl Fn(&FeatureId) -> Option<&'a Record>,
) -> Result<NativeOptions, CodecError> {
    let pick = |feature: &FeatureId| {
        let ordered = match place {
            Place::Unordered { .. } => true,
            Place::Body { before, .. } => before
                .iter()
                .any(|member| matches!(member, Member::Feature(id) if id == feature)),
        };
        if ordered {
            return Ok(Some(Picked::new(PickTarget::Feature(feature.clone()))));
        }
        lookup(feature)
            .map(|record| picked_record(PickTarget::Native { within: None }, &record.native_ref))
            .transpose()
    };
    let mut options = NativeOptions::new();
    let picks = record
        .parents
        .iter()
        .filter_map(|feature| pick(feature).transpose())
        .collect::<Result<Vec<_>, CodecError>>()?;
    if !picks.is_empty() {
        let key = CodecName::new(&cadmpeg_ir::codec_id!("catia"), "parents")
            .ok_or_else(|| CodecError::malformed("CATIA option key is blank"))?;
        options.insert(
            key,
            NativeOption::OrderedSelection(named(place.anchor(), picks)?),
        );
    }
    Ok(options)
}
