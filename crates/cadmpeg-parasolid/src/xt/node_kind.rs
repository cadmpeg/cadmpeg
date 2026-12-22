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

/// The one-byte tag of a node type that the fixed-record graph reads, checked
/// when the crate builds.
macro_rules! tag {
    ($node_type:ident) => {
        const {
            let [high, low] = node_type::$node_type.to_be_bytes();
            assert!(high == 0, "a fixed-record node type fits one byte");
            low
        }
    };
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
            Self::Body => tag!(BODY),
            Self::Shell => tag!(SHELL),
            Self::Face => tag!(FACE),
            Self::Loop => tag!(LOOP),
            Self::Edge => tag!(EDGE),
            Self::Fin => tag!(FIN),
            Self::Vertex => tag!(VERTEX),
            Self::Region => tag!(REGION),
            Self::Point => tag!(POINT),
            Self::Line => tag!(LINE),
            Self::Circle => tag!(CIRCLE),
            Self::Ellipse => tag!(ELLIPSE),
            Self::Intersection => tag!(INTERSECTION),
            Self::Plane => tag!(PLANE),
            Self::Cylinder => tag!(CYLINDER),
            Self::Cone => tag!(CONE),
            Self::Sphere => tag!(SPHERE),
            Self::Torus => tag!(TORUS),
            Self::SweptSurface => tag!(SWEPT_SURF),
            Self::SpunSurface => tag!(SPUN_SURF),
            Self::BlendSurface => tag!(BLEND_SURF),
            Self::OffsetSurface => tag!(OFFSET_SURF),
            Self::BSurface => tag!(B_SURFACE),
            Self::TrimmedCurve => tag!(TRIMMED_CURVE),
            Self::BCurve => tag!(B_CURVE),
            Self::SpCurve => tag!(SP_CURVE),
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
