// SPDX-License-Identifier: Apache-2.0
//! Host layout and byte fixtures for the shared intersection tests.

use crate::test_support::fixed_layout::CompactFixtureLayout;
use crate::xt::layout::NurbsLayout;

pub(super) const FIXTURE_LAYOUT: CompactFixtureLayout = CompactFixtureLayout {
    nurbs: NurbsLayout::default,
};
