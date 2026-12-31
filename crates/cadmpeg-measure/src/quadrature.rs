// SPDX-License-Identifier: Apache-2.0
//! Adaptive Gauss–Kronrod quadrature and extremum search along a parameter
//! interval.

mod extremum;
mod gauss_kronrod;

pub(crate) use extremum::{extrema, root};
pub(crate) use gauss_kronrod::{
    compensated, integrate_panels, integrate_point, nodes as gauss_kronrod_nodes, nodes_gk7,
    sample_in_order, Ahead, Integral, RuleSpec, Target, GK15, GK7, NODES, NODES_GK7, NODE_ORDER,
};
