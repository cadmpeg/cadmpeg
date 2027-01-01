// SPDX-License-Identifier: Apache-2.0
//! GROUP member families with their required node identities.

use super::ParasolidGroupMember;
use cadmpeg_parasolid::records::group::{GroupSelector, MembershipKind};
use cadmpeg_parasolid::records::node_type;
use cadmpeg_parasolid::xt::node_kind::NodeKind;
use cadmpeg_parasolid::xt::topology::Graph;
use serde::{Deserialize, Serialize};

macro_rules! group_node_families {
    ($(($variant:ident, $kind:path, $selector:ident, $graph_kind:expr)),* $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(in crate::native) enum GroupNodeFamily {
            $($variant,)*
        }

        impl GroupNodeFamily {
            const ALL: &[Self] = &[$(Self::$variant,)*];

            fn code(self) -> u16 {
                match self {
                    $(Self::$variant => $kind,)*
                }
            }
            fn graph_kind(self) -> Option<NodeKind> {
                match self {
                    $(Self::$variant => $graph_kind,)*
                }
            }
            /// The node name of the code. Kind 56 keeps the name that the
            /// current schemas give it.
            fn name(self) -> &'static str {
                match self {
                    Self::BlendSurface => "BLEND_SURF",
                    _ => node_type::name(self.code()).unwrap_or_default(),
                }
            }
            fn selector(self) -> GroupSelector {
                match self {
                    $(Self::$variant => GroupSelector::$selector,)*
                }
            }
            fn from_name(name: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|family| family.name() == name)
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
    (Instance, node_type::INSTANCE, Instance, None),
    (Face, node_type::FACE, Face, Some(NodeKind::Face)),
    (Loop, node_type::LOOP, Loop, Some(NodeKind::Loop)),
    (Edge, node_type::EDGE, Edge, Some(NodeKind::Edge)),
    (Vertex, node_type::VERTEX, Vertex, Some(NodeKind::Vertex)),
    (Region, node_type::REGION, Region, Some(NodeKind::Region)),
    (Point, node_type::POINT, Point, Some(NodeKind::Point)),
    (Line, node_type::LINE, Curve, Some(NodeKind::Line)),
    (Circle, node_type::CIRCLE, Curve, Some(NodeKind::Circle)),
    (Ellipse, node_type::ELLIPSE, Curve, Some(NodeKind::Ellipse)),
    (Intersection, node_type::INTERSECTION, Curve, Some(NodeKind::Intersection)),
    (Plane, node_type::PLANE, Surface, Some(NodeKind::Plane)),
    (Cylinder, node_type::CYLINDER, Surface, Some(NodeKind::Cylinder)),
    (Cone, node_type::CONE, Surface, Some(NodeKind::Cone)),
    (Sphere, node_type::SPHERE, Surface, Some(NodeKind::Sphere)),
    (Torus, node_type::TORUS, Surface, Some(NodeKind::Torus)),
    (BlendSurface, node_type::BLEND_SURF, Surface, Some(NodeKind::BlendSurface)),
    (BlendBound, node_type::BLEND_BOUND, Surface, None),
    (OffsetSurface, node_type::OFFSET_SURF, Surface, Some(NodeKind::OffsetSurface)),
    (SweptSurface, node_type::SWEPT_SURF, Surface, None),
    (SpunSurface, node_type::SPUN_SURF, Surface, None),
    (PeSurface, node_type::PE_SURF, Surface, None),
    (BSurface, node_type::B_SURFACE, Surface, Some(NodeKind::BSurface)),
    (PeCurve, node_type::PE_CURVE, Curve, None),
    (TrimmedCurve, node_type::TRIMMED_CURVE, Curve, Some(NodeKind::TrimmedCurve)),
    (BCurve, node_type::B_CURVE, Curve, Some(NodeKind::BCurve)),
    (SpCurve, node_type::SP_CURVE, Curve, Some(NodeKind::SpCurve)),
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

#[derive(Serialize, Deserialize)]
pub(super) struct MemberWire<S> {
    id: S,
    primary_stream_ordinal: u32,
    group_xmt: u32,
    group_node_id: u32,
    ordinal: u32,
    list_record_xmt: u32,
    member_xmt: u32,
    member_family: S,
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

impl Serialize for ParasolidGroupMember {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        MemberWire {
            id: self.id.as_str(),
            primary_stream_ordinal: self.primary_stream_ordinal,
            group_xmt: self.group_xmt,
            group_node_id: self.group_node_id,
            ordinal: self.ordinal,
            list_record_xmt: self.list_record_xmt,
            member_xmt: self.member_xmt,
            member_family: self.target.family.name(),
            member_node_id: Some(self.target.node_id),
            current_member_xmt: self.target.current_xmt,
        }
        .serialize(serializer)
    }
}

impl TryFrom<MemberWire<String>> for ParasolidGroupMember {
    type Error = &'static str;
    fn try_from(wire: MemberWire<String>) -> Result<Self, Self::Error> {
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
