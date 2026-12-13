// SPDX-License-Identifier: Apache-2.0
//! Supported fixed-record node kinds.

use crate::records::node_type;

/// Supported fixed-record node kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    /// Body record.
    Body,
    /// Shell record.
    Shell,
    /// Face record.
    Face,
    /// Loop record.
    Loop,
    /// Edge record.
    Edge,
    /// Fin record.
    Fin,
    /// Vertex record.
    Vertex,
    /// Region record.
    Region,
    /// Point record.
    Point,
    /// Line record.
    Line,
    /// Circle record.
    Circle,
    /// Ellipse record.
    Ellipse,
    /// Intersection record.
    Intersection,
    /// Plane record.
    Plane,
    /// Cylinder record.
    Cylinder,
    /// Cone record.
    Cone,
    /// Sphere record.
    Sphere,
    /// Torus record.
    Torus,
    /// `SweptSurface` record.
    SweptSurface,
    /// `SpunSurface` record.
    SpunSurface,
    /// `BlendSurface` record.
    BlendSurface,
    /// `OffsetSurface` record.
    OffsetSurface,
    /// `BSurface` record.
    BSurface,
    /// `TrimmedCurve` record.
    TrimmedCurve,
    /// `BCurve` record.
    BCurve,
    /// `SpCurve` record.
    SpCurve,
}

/// The one-byte tag of a node type that the fixed-record graph reads.
const fn tag(node_type: u16) -> u8 {
    let [high, low] = node_type.to_be_bytes();
    assert!(high == 0, "a fixed-record node type fits one byte");
    low
}

impl NodeKind {
    /// Every supported kind.
    const ALL: [Self; 26] = [
        Self::Body,
        Self::Shell,
        Self::Face,
        Self::Loop,
        Self::Edge,
        Self::Fin,
        Self::Vertex,
        Self::Region,
        Self::Point,
        Self::Line,
        Self::Circle,
        Self::Ellipse,
        Self::Intersection,
        Self::Plane,
        Self::Cylinder,
        Self::Cone,
        Self::Sphere,
        Self::Torus,
        Self::SweptSurface,
        Self::SpunSurface,
        Self::BlendSurface,
        Self::OffsetSurface,
        Self::BSurface,
        Self::TrimmedCurve,
        Self::BCurve,
        Self::SpCurve,
    ];

    /// Parasolid record tag byte.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Body => tag(node_type::BODY),
            Self::Shell => tag(node_type::SHELL),
            Self::Face => tag(node_type::FACE),
            Self::Loop => tag(node_type::LOOP),
            Self::Edge => tag(node_type::EDGE),
            Self::Fin => tag(node_type::FIN),
            Self::Vertex => tag(node_type::VERTEX),
            Self::Region => tag(node_type::REGION),
            Self::Point => tag(node_type::POINT),
            Self::Line => tag(node_type::LINE),
            Self::Circle => tag(node_type::CIRCLE),
            Self::Ellipse => tag(node_type::ELLIPSE),
            Self::Intersection => tag(node_type::INTERSECTION),
            Self::Plane => tag(node_type::PLANE),
            Self::Cylinder => tag(node_type::CYLINDER),
            Self::Cone => tag(node_type::CONE),
            Self::Sphere => tag(node_type::SPHERE),
            Self::Torus => tag(node_type::TORUS),
            Self::SweptSurface => tag(node_type::SWEPT_SURF),
            Self::SpunSurface => tag(node_type::SPUN_SURF),
            Self::BlendSurface => tag(node_type::BLEND_SURF),
            Self::OffsetSurface => tag(node_type::OFFSET_SURF),
            Self::BSurface => tag(node_type::B_SURFACE),
            Self::TrimmedCurve => tag(node_type::TRIMMED_CURVE),
            Self::BCurve => tag(node_type::B_CURVE),
            Self::SpCurve => tag(node_type::SP_CURVE),
        }
    }
}

impl PartialOrd for NodeKind {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for NodeKind {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.code().cmp(&other.code())
    }
}

impl TryFrom<u8> for NodeKind {
    type Error = ();

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.code() == value)
            .ok_or(())
    }
}

#[cfg(test)]
mod tests {
    use super::NodeKind;

    #[test]
    fn each_tag_reads_back_as_its_kind() {
        for kind in NodeKind::ALL {
            assert_eq!(NodeKind::try_from(kind.code()), Ok(kind));
        }
        for code in 0..=u8::MAX {
            if let Ok(kind) = NodeKind::try_from(code) {
                assert_eq!(kind.code(), code);
            }
        }
    }

    #[test]
    fn kinds_order_by_tag() {
        assert!(NodeKind::SpunSurface > NodeKind::BlendSurface);
        assert!(NodeKind::Body < NodeKind::SpCurve);
    }
}
