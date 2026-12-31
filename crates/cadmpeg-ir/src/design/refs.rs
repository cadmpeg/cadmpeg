// SPDX-License-Identifier: Apache-2.0
//! References to entities, records, positions, and states.

use cadmpeg_core::text::NonBlankString;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::ids::ContainerId;
use crate::design::ids::{ConfigurationId, FeatureId};
use crate::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, ProceduralCurveId,
    ProceduralSurfaceId, RegionId, ShellId, SubdId, SurfaceId, VertexId,
};

/// A nameable entity.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, cadmpeg_derive::DeserializeTagged,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::Identities)]
pub enum EntityRef {
    /// A body.
    Body(BodyId),
    /// A face.
    Face(FaceId),
    /// An edge.
    Edge(EdgeId),
    /// A vertex.
    Vertex(VertexId),
    /// A surface carrier.
    Surface(SurfaceId),
    /// A curve carrier.
    Curve(CurveId),
    /// A subdivision cage.
    Subd(SubdId),
}

impl EntityRef {
    /// The entity's record id.
    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Self::Body(id) => id.as_str(),
            Self::Face(id) => id.as_str(),
            Self::Edge(id) => id.as_str(),
            Self::Vertex(id) => id.as_str(),
            Self::Surface(id) => id.as_str(),
            Self::Curve(id) => id.as_str(),
            Self::Subd(id) => id.as_str(),
        }
    }
}

impl AsRef<str> for EntityRef {
    fn as_ref(&self) -> &str {
        self.id()
    }
}

/// A record of any `Topology` arena, one variant per arena, for a delta's
/// `removed` list.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::OneZero)]
pub enum RecordRef {
    /// A record of the `bodies` arena.
    Body(BodyId),
    /// A record of the `regions` arena.
    Region(RegionId),
    /// A record of the `shells` arena.
    Shell(ShellId),
    /// A record of the `faces` arena.
    Face(FaceId),
    /// A record of the `loops` arena.
    Loop(LoopId),
    /// A record of the `coedges` arena.
    Coedge(CoedgeId),
    /// A record of the `edges` arena.
    Edge(EdgeId),
    /// A record of the `vertices` arena.
    Vertex(VertexId),
    /// A record of the `points` arena.
    Point(PointId),
    /// A record of the `surfaces` arena.
    Surface(SurfaceId),
    /// A record of the `curves` arena.
    Curve(CurveId),
    /// A record of the `subds` arena.
    Subd(SubdId),
    /// A record of the `pcurves` arena.
    Pcurve(PcurveId),
    /// A record of the `procedural_surfaces` arena.
    ProceduralSurface(ProceduralSurfaceId),
    /// A record of the `procedural_curves` arena.
    ProceduralCurve(ProceduralCurveId),
}

impl RecordRef {
    /// The id the reference names.
    #[must_use]
    pub fn id(&self) -> &str {
        macro_rules! arms {
            ($($field:ident $arm:ident),*) => {
                match self { $(Self::$arm(id) => id.as_str(),)* }
            };
        }
        crate::topology_arenas!(arms)
    }
}

/// A configuration, of this document or by the source's name for it.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, cadmpeg_derive::DeserializeTagged,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::OneZero)]
pub enum ConfigurationRef {
    /// A configuration of this document.
    Local(ConfigurationId),
    /// A configuration by its name, which identifies it.
    Named(NonBlankString),
}

impl ConfigurationRef {
    /// Whether this reference names a local configuration of the document.
    #[must_use]
    pub(crate) const fn is_local(&self) -> bool {
        matches!(self, Self::Local(_))
    }
}

/// A member of a design container: a feature or a nested container.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, cadmpeg_derive::DeserializeTagged,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::Identities)]
pub enum Member {
    /// A feature.
    Feature(FeatureId),
    /// A nested container.
    Container(ContainerId),
}

impl Member {
    /// The last feature of `members`. A nested container has no state in the
    /// container that holds it, so a state is named by the feature before it.
    #[must_use]
    pub fn last_feature(members: &[Self]) -> Option<&Self> {
        members
            .iter()
            .rev()
            .find(|member| matches!(member, Self::Feature(_)))
    }
}

/// A position in a design container.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, cadmpeg_derive::DeserializeTagged,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::Identities)]
pub enum Position {
    /// The start of a container, before its first member.
    Start(ContainerId),
    /// The position after a member.
    After(Member),
}

impl From<&Position> for Position {
    fn from(position: &Position) -> Self {
        position.clone()
    }
}

impl Position {
    /// The position after the first members `before` of the ordered container
    /// `container`, in its one spelling (§5.3): after the last feature of
    /// them, else the start of the container.
    #[must_use]
    pub fn after_members(container: &ContainerId, before: &[Member]) -> Self {
        Member::last_feature(before).map_or_else(
            || Self::Start(container.clone()),
            |feature| Self::After(feature.clone()),
        )
    }

    /// The id of the feature or container that the position stands at.
    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Self::After(Member::Feature(id)) => id.as_str(),
            Self::After(Member::Container(id)) | Self::Start(id) => id.as_str(),
        }
    }

    /// The feature that the position follows.
    #[must_use]
    pub const fn feature(&self) -> Option<&FeatureId> {
        match self {
            Self::After(Member::Feature(feature)) => Some(feature),
            Self::After(Member::Container(_)) | Self::Start(_) => None,
        }
    }
}

/// What an evaluation evaluates: the state at a position, or a tool body of
/// a feature.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, cadmpeg_derive::DeserializeTagged,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::Identities)]
pub enum Evaluated {
    /// The state at a position.
    State(Position),
    /// The tool body of a feature.
    Tool(FeatureId),
}

impl Evaluated {
    /// The position of the state, `None` for a tool body.
    #[must_use]
    pub const fn state(&self) -> Option<&Position> {
        match self {
            Self::State(position) => Some(position),
            Self::Tool(_) => None,
        }
    }

    /// The feature whose tool body or whose state after it this is.
    #[must_use]
    pub const fn feature(&self) -> Option<&FeatureId> {
        match self {
            Self::State(position) => position.feature(),
            Self::Tool(feature) => Some(feature),
        }
    }
}

/// A state, by the evaluation that holds it, in a configuration.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, cadmpeg_derive::New,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct StateRef {
    /// The configuration of the state. `None` is the configuration in use.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_configuration"
    )]
    pub configuration: Option<ConfigurationId>,
    /// What the state's evaluation evaluates.
    pub of: Evaluated,
}

cadmpeg_core::named_optional_field!(deserialize_configuration, ConfigurationId, "configuration");

/// Where a state holds a record that left the current geometry.
#[derive(Debug, Clone, Copy, cadmpeg_derive::New)]
pub struct InState<'s> {
    /// The state.
    pub state: &'s StateRef,
    /// The id of the record there; `None` where it keeps its id.
    pub id: Option<&'s str>,
}
