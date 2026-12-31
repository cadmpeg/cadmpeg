// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by these fields.

use super::{Transform, Transform2};

walks!([] Transform2, this, visit => {
    let Self { rows } = this;
    step!(visit, "rows", rows);
});

walks!([] Transform, this, visit => {
    let Self { rows } = this;
    step!(visit, "rows", rows);
});
