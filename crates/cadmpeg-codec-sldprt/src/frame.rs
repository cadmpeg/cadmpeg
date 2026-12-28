// SPDX-License-Identifier: Apache-2.0
//! A placed frame: an origin, a normal and an in-plane axis.

use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};

pub(crate) type Frame = (FinitePoint3, FiniteVector3, FiniteVector3);
