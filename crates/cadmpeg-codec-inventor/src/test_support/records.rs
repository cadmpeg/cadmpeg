// SPDX-License-Identifier: Apache-2.0
//! History nodes and edge samples of synthetic features.

use cadmpeg_asm::sab::Token;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

use crate::feature::edge_selection::geometry::EdgeGeometry;
use crate::feature::node::{Node, NodeKind};

fn point(x: f64) -> FinitePoint3 {
    FinitePoint3::new(Point3::new(x, 0.0, 0.0)).expect("point")
}

pub(crate) fn sample() -> EdgeGeometry {
    EdgeGeometry {
        start: point(0.0),
        end: point(2.0),
        interior: point(1.0),
        tangent: UnitVector3::X_AXIS,
    }
}

pub(crate) fn node(id: &str, record: &str, kind: NodeKind) -> Node {
    Node {
        id: FeatureId::mint(id).expect("feature id"),
        record: record.to_owned(),
        ordinal: 0,
        name: None,
        suppressed: None,
        placed: false,
        below_end: false,
        flat_pattern: false,
        holder: crate::feature::history::WorkGeometryHolder::User,
        inputs: Vec::new(),
        shown: None,
        kind,
    }
}

pub(crate) fn entity_head(owner: i64) -> Vec<Token> {
    vec![
        Token::Ref(-1),
        Token::Long(-1),
        Token::Ref(-1),
        Token::Ref(-1),
        Token::Ref(owner),
    ]
}
