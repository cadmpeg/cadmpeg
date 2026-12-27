// SPDX-License-Identifier: Apache-2.0
//! Hash maps and sets with the fast deterministic hasher of [`cadmpeg_ir`].

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::identity_hash::FastBuildHasher;

pub type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;
pub type FastSet<T> = HashSet<T, FastBuildHasher>;
