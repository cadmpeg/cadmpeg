// SPDX-License-Identifier: Apache-2.0
//! Adaptive Gauss–Kronrod quadrature and extremum search along a parameter
//! interval.

mod extremum;
mod gauss_kronrod;

pub(crate) use extremum::{extrema, root};
pub(crate) use gauss_kronrod::{
    compensated, gk7_panel_value_error, integrate, integrate_ahead, integrate_gk7,
    integrate_gk7_panels, integrate_panels, nodes as gauss_kronrod_nodes, nodes_gk7, Ahead,
    Integral, Target, NODES, NODES_GK7,
};
