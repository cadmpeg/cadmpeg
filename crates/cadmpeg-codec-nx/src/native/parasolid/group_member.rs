// SPDX-License-Identifier: Apache-2.0
//! GROUP member families with their required node identities.

use super::ParasolidGroupMember;
use cadmpeg_parasolid::records::group::{GroupSelector, MembershipKind};
use cadmpeg_parasolid::xt::node_kind::NodeKind;
use cadmpeg_parasolid::xt::topology::Graph;
use serde::{Deserialize, Serialize};

macro_rules! group_node_families {
    ($(($variant:ident, $kind:literal, $name:literal, $selector:ident, $graph_kind:expr)),* $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(in crate::native) enum GroupNodeFamily {
            $($variant,)*
        }

        impl GroupNodeFamily {
            fn graph_kind(self) -> Option<NodeKind> {
                match self {
                    $(Self::$variant => $graph_kind,)*
                }
            }
            fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)*
                }
            }
            fn selector(self) -> GroupSelector {
                match self {
                    $(Self::$variant => GroupSelector::$selector,)*
                }
            }
            fn from_name(name: &str) -> Option<Self> {
                Some(match name {
                    $($name => Self::$variant,)*
                    _ => return None,
                })
            }
        }

        impl TryFrom<u16> for GroupNodeFamily {
            type Error = ();
            fn try_from(kind: u16) -> Result<Self, Self::Error> {
                Ok(match kind {
                    $($kind => Self::$variant,)*
                    _ => return Err(()),
                })
            }
        }
    };
}

group_node_families! {
    (Instance, 11, "INSTANCE", Instance, None),
    (Face, 14, "FACE", Face, Some(NodeKind::Face)),
    (Loop, 15, "LOOP", Loop, Some(NodeKind::Loop)),
    (Edge, 16, "EDGE", Edge, Some(NodeKind::Edge)),
    (Vertex, 18, "VERTEX", Vertex, Some(NodeKind::Vertex)),
    (Region, 19, "REGION", Region, Some(NodeKind::Region)),
    (Point, 29, "POINT", Point, Some(NodeKind::Point)),
    (Line, 30, "LINE", Curve, Some(NodeKind::Line)),
    (Circle, 31, "CIRCLE", Curve, Some(NodeKind::Circle)),
    (Ellipse, 32, "ELLIPSE", Curve, Some(NodeKind::Ellipse)),
    (Intersection, 38, "INTERSECTION", Curve, Some(NodeKind::Intersection)),
    (Plane, 50, "PLANE", Surface, Some(NodeKind::Plane)),
    (Cylinder, 51, "CYLINDER", Surface, Some(NodeKind::Cylinder)),
    (Cone, 52, "CONE", Surface, Some(NodeKind::Cone)),
    (Sphere, 53, "SPHERE", Surface, Some(NodeKind::Sphere)),
    (Torus, 54, "TORUS", Surface, Some(NodeKind::Torus)),
    (BlendSurface, 56, "BLEND_SURF", Surface, Some(NodeKind::BlendSurface)),
    (BlendBound, 59, "BLEND_BOUND", Surface, None),
    (OffsetSurface, 60, "OFFSET_SURF", Surface, Some(NodeKind::OffsetSurface)),
    (SweptSurface, 67, "SWEPT_SURF", Surface, None),
    (SpunSurface, 68, "SPUN_SURF", Surface, None),
    (PeSurface, 120, "PE_SURF", Surface, None),
    (BSurface, 124, "B_SURFACE", Surface, Some(NodeKind::BSurface)),
    (PeCurve, 130, "PE_CURVE", Curve, None),
    (TrimmedCurve, 133, "TRIMMED_CURVE", Curve, Some(NodeKind::TrimmedCurve)),
    (BCurve, 134, "B_CURVE", Curve, Some(NodeKind::BCurve)),
    (SpCurve, 137, "SP_CURVE", Curve, Some(NodeKind::SpCurve)),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::native) struct GroupMemberTarget {
    pub(in crate::native) family: GroupNodeFamily,
    pub(in crate::native) node_id: u32,
    pub(in crate::native) current_xmt: Option<u32>,
}
impl GroupMemberTarget {
    pub(super) fn from_membership(record: MembershipKind) -> Option<Self> {
        let MembershipKind::Node { kind, node_id } = record else {
            return None;
        };
        Some(Self {
            family: GroupNodeFamily::try_from(kind).ok()?,
            node_id,
            current_xmt: None,
        })
    }

    pub(super) fn matches_selector(self, selector: GroupSelector) -> bool {
        selector == GroupSelector::Mixed || selector == self.family.selector()
    }

    pub(super) fn resolve(self, graph: &Graph, member_xmt: u32) -> Self {
        let current_xmt = self.family.graph_kind().and_then(|kind| {
            graph
                .get(kind, member_xmt)
                .filter(|node| node.node_id() == Some(self.node_id))
                .map(cadmpeg_parasolid::xt::topology::Node::xmt)
                .or_else(|| graph.unique_xmt_by_node_id(kind, self.node_id))
        });
        Self {
            current_xmt,
            ..self
        }
    }
}

#[derive(Deserialize)]
pub(super) struct MemberWire {
    id: String,
    primary_stream_ordinal: u32,
    group_xmt: u32,
    group_node_id: u32,
    ordinal: u32,
    list_record_xmt: u32,
    member_xmt: u32,
    member_family: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_member_node_id"
    )]
    member_node_id: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_current_member_xmt"
    )]
    current_member_xmt: Option<u32>,
}

cadmpeg_core::named_optional_field!(deserialize_member_node_id, u32, "member_node_id");

#[derive(Serialize)]
struct MemberRef<'a> {
    id: &'a str,
    primary_stream_ordinal: u32,
    group_xmt: u32,
    group_node_id: u32,
    ordinal: u32,
    list_record_xmt: u32,
    member_xmt: u32,
    member_family: &'static str,
    member_node_id: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    current_member_xmt: Option<u32>,
}

impl Serialize for ParasolidGroupMember {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        MemberRef {
            id: &self.id,
            primary_stream_ordinal: self.primary_stream_ordinal,
            group_xmt: self.group_xmt,
            group_node_id: self.group_node_id,
            ordinal: self.ordinal,
            list_record_xmt: self.list_record_xmt,
            member_xmt: self.member_xmt,
            member_family: self.target.family.name(),
            member_node_id: self.target.node_id,
            current_member_xmt: self.target.current_xmt,
        }
        .serialize(serializer)
    }
}

impl TryFrom<MemberWire> for ParasolidGroupMember {
    type Error = &'static str;
    fn try_from(wire: MemberWire) -> Result<Self, Self::Error> {
        let family = GroupNodeFamily::from_name(wire.member_family.as_str())
            .ok_or("member_family: unsupported GROUP member family")?;
        let target = GroupMemberTarget {
            family,
            node_id: wire
                .member_node_id
                .ok_or("member_node_id: required by member_family")?,
            current_xmt: wire.current_member_xmt,
        };
        Ok(Self {
            id: wire.id,
            primary_stream_ordinal: wire.primary_stream_ordinal,
            group_xmt: wire.group_xmt,
            group_node_id: wire.group_node_id,
            ordinal: wire.ordinal,
            list_record_xmt: wire.list_record_xmt,
            member_xmt: wire.member_xmt,
            target,
        })
    }
}

cadmpeg_core::named_optional_field!(deserialize_current_member_xmt, u32, "current_member_xmt");
