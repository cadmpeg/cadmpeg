// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by these fields.

use crate::native::unknown::RawRetainedBytes;

walks!([] RawRetainedBytes, this, visit => {});

rewrite_scalar!(RawRetainedBytes);
