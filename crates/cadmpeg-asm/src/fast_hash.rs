// SPDX-License-Identifier: Apache-2.0
//! Hash maps and sets with the fast build hasher of the model index.

use std::collections::{HashMap, HashSet};

pub(crate) type FastMap<K, V> = HashMap<K, V, cadmpeg_ir::identity_hash::FastBuildHasher>;
pub(crate) type FastSet<T> = HashSet<T, cadmpeg_ir::identity_hash::FastBuildHasher>;
