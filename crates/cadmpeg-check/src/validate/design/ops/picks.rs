// SPDX-License-Identifier: Apache-2.0
//! What a selection's picks target, as far as the picks state it.

use std::collections::BTreeSet;
use std::fmt;

use cadmpeg_ir::design::names::NameKind;
use cadmpeg_ir::design::selection::{
    Keyed, MemberOrder, PickTarget, Picked, Picks, PrincipalEntity, Selection, SelectionRule,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::validate) enum Class {
    Name(NameKind),
    Sketch,
    SketchEntity,
    SpatialSketchEntity,
    SketchRegion,
    SketchFrame,
    Datum,
    Principal(PrincipalEntity),
    Feature,
    FeatureResult,
    ContainerResult,
    Component,
    Unknown,
}

impl fmt::Display for Class {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Name(kind) => write!(f, "{}", name_kind(*kind)),
            Self::Sketch => f.write_str("a sketch"),
            Self::SketchEntity => f.write_str("a sketch entity"),
            Self::SpatialSketchEntity => f.write_str("a spatial-sketch entity"),
            Self::SketchRegion => f.write_str("a sketch region"),
            Self::SketchFrame => f.write_str("a sketch frame entity"),
            Self::Datum => f.write_str("a datum"),
            Self::Principal(_) => f.write_str("a principal entity"),
            Self::Feature => f.write_str("a feature"),
            Self::FeatureResult => f.write_str("a feature result"),
            Self::ContainerResult => f.write_str("a container result"),
            Self::Component => f.write_str("a component"),
            Self::Unknown => f.write_str("an entity of unstated kind"),
        }
    }
}

const fn name_kind(kind: NameKind) -> &'static str {
    match kind {
        NameKind::Body => "a body",
        NameKind::Surface => "a surface",
        NameKind::Face => "a face",
        NameKind::Curve => "a curve",
        NameKind::Edge => "an edge",
        NameKind::Vertex => "a vertex",
    }
}

pub(in crate::validate) fn target_class(target: &PickTarget) -> Class {
    match target {
        PickTarget::Entity(name) => name.kind().map_or(Class::Unknown, Class::Name),
        PickTarget::Sketch(_) => Class::Sketch,
        PickTarget::SketchEntity(_) => Class::SketchEntity,
        PickTarget::SpatialSketchEntity(_) => Class::SpatialSketchEntity,
        PickTarget::SketchRegion { .. } | PickTarget::SketchLoopRegion { .. } => {
            Class::SketchRegion
        }
        PickTarget::SketchFrame { .. } => Class::SketchFrame,
        PickTarget::Datum { .. } => Class::Datum,
        PickTarget::Principal { entity, .. } => Class::Principal(*entity),
        PickTarget::Feature(_) => Class::Feature,
        PickTarget::FeatureResult(_) => Class::FeatureResult,
        PickTarget::ContainerResult(_) => Class::ContainerResult,
        PickTarget::Component => Class::Component,
        PickTarget::Native { .. }
        | PickTarget::TemplateInput { .. }
        | PickTarget::Publication(_) => Class::Unknown,
    }
}

pub(in crate::validate) fn class(pick: &Picked) -> Class {
    target_class(&pick.target)
}

pub(in crate::validate) fn named<O: MemberOrder>(selection: &Selection<O>) -> Option<&[Picked]> {
    match &selection.picks {
        Picks::Named(members) => Some(members.as_slice()),
        Picks::Unread | Picks::Rule { .. } => None,
    }
}

pub(in crate::validate) fn count<O: MemberOrder>(selection: &Selection<O>) -> Option<usize> {
    named(selection).map(<[Picked]>::len)
}

pub(in crate::validate::design) fn is_empty<O: MemberOrder>(selection: &Selection<O>) -> bool {
    match &selection.picks {
        Picks::Unread => false,
        Picks::Named(members) => members.as_slice().is_empty(),
        Picks::Rule { terms, .. } => terms.is_empty(),
    }
}

pub(in crate::validate) fn classes<O: MemberOrder>(selection: &Selection<O>) -> Vec<Class> {
    match &selection.picks {
        Picks::Unread => Vec::new(),
        Picks::Named(members) => members.as_slice().iter().map(class).collect(),
        Picks::Rule { terms, .. } => terms
            .iter()
            .flat_map(|term| match &term.rule {
                SelectionRule::All { kind } | SelectionRule::Of { kind } => {
                    vec![Class::Name(*kind)]
                }
                SelectionRule::Explicit => term.seeds.as_slice().iter().map(class).collect(),
                _ => Vec::new(),
            })
            .collect(),
    }
}

/// A point or a plane, as a spine limit is (§6.6).
pub(in crate::validate) const fn is_point_or_plane(class: Class) -> bool {
    is_point(class) || is_plane(class)
}

pub(in crate::validate) fn refused<O: MemberOrder>(
    selection: &Selection<O>,
    allowed: impl Fn(Class) -> bool,
) -> Option<Class> {
    classes(selection)
        .into_iter()
        .find(|&class| class != Class::Unknown && !allowed(class))
}

pub(super) fn check_class<O: MemberOrder>(
    site: super::Site<'_, '_>,
    selection: &Selection<O>,
    allowed: impl Fn(Class) -> bool,
    rule: &cadmpeg_ir::report::check::RuleName,
    prefix: fmt::Arguments<'_>,
    suffix: &str,
    findings: &mut Vec<cadmpeg_ir::report::check::Finding>,
) {
    if let Some(class) = refused(selection, allowed) {
        super::error(
            findings,
            site.entity,
            cadmpeg_ir::report::check::Ruled {
                rule,
                message: format_args!("{prefix} {class}{suffix}"),
            },
        );
    }
}

pub(super) fn check_nonempty<O: MemberOrder>(
    site: super::Site<'_, '_>,
    selection: &Selection<O>,
    rule: &cadmpeg_ir::report::check::RuleName,
    message: &str,
    findings: &mut Vec<cadmpeg_ir::report::check::Finding>,
) {
    if is_empty(selection) {
        super::error(
            findings,
            site.entity,
            cadmpeg_ir::report::check::Ruled {
                rule,
                message: format_args!("{message}"),
            },
        );
    }
}

pub(in crate::validate::design) fn share_pick<A: MemberOrder, B: MemberOrder>(
    first: &Selection<A>,
    second: &Selection<B>,
) -> bool {
    let (Some(first), Some(second)) = (named(first), named(second)) else {
        return false;
    };
    if first
        .len()
        .checked_mul(second.len())
        .is_none_or(|pairs| pairs > 64)
    {
        let (small, large) = if first.len() <= second.len() {
            (first, second)
        } else {
            (second, first)
        };
        let keys: BTreeSet<_> = small.iter().map(Keyed::key).collect();
        return large.iter().any(|pick| keys.contains(&pick.key()));
    }
    first
        .iter()
        .any(|a| second.iter().any(|b| a.key() == b.key()))
}

pub(super) const fn is_body(class: Class) -> bool {
    matches!(
        class,
        Class::Name(NameKind::Body) | Class::FeatureResult | Class::ContainerResult
    )
}

/// A placed part, or a body of one.
pub(in crate::validate::design) const fn is_part(class: Class) -> bool {
    is_body(class) || matches!(class, Class::Component)
}

pub(super) const fn is_face(class: Class) -> bool {
    matches!(class, Class::Name(NameKind::Face))
}

pub(super) const fn is_edge(class: Class) -> bool {
    matches!(class, Class::Name(NameKind::Edge))
}

pub(super) const fn is_vertex(class: Class) -> bool {
    matches!(class, Class::Name(NameKind::Vertex))
}

pub(in crate::validate) const fn is_plane(class: Class) -> bool {
    matches!(
        class,
        Class::Name(NameKind::Face | NameKind::Surface)
            | Class::Datum
            | Class::SketchFrame
            | Class::Principal(
                PrincipalEntity::XyPlane | PrincipalEntity::XzPlane | PrincipalEntity::YzPlane
            )
    )
}

pub(super) const fn is_point(class: Class) -> bool {
    matches!(
        class,
        Class::Name(NameKind::Vertex)
            | Class::Datum
            | Class::SketchFrame
            | Class::SketchEntity
            | Class::SpatialSketchEntity
            | Class::Principal(PrincipalEntity::Origin)
    )
}
