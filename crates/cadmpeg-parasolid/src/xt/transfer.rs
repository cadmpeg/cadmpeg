// SPDX-License-Identifier: Apache-2.0
//! Neutral transfer of the transmit-stream material beyond the face graph.
//!
//! [`assembly`] states the ASSEMBLY, INSTANCE, and TRANSFORM records as
//! product definitions and placed occurrences.
//! [`extras`] reads the wire bodies, shell edge and vertex chains, FIN curve
//! references, null-carrier surface curves, and GROUP records of one framed
//! stream. `wire`, `coedge_curve`, and [`group`] resolve that material
//! against the parsed graph and state it in the neutral model. [`attribute`]
//! resolves attribute owners to neutral targets and applies the system colour
//! and name rows. `compound` splits a
//! multi-region body into one body per region. `index_space` states the
//! reference body, face, and edge order that positional arrays index. Each pass returns its drop counts or issues; the host maps
//! them to its loss vocabulary.

pub mod assembly;
pub mod attribute;
pub(crate) mod coedge_curve;
pub mod extras;
pub mod group;
pub(crate) mod wire;
