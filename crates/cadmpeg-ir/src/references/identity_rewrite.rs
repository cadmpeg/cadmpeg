// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by these fields.

use super::InstanceTarget;

rewrite_record!(InstanceTarget<E>, [E]; {entity, path, state});
