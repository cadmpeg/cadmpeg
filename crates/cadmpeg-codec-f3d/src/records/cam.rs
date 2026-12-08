// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::native::bytes::NativeBytes;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(bound(serialize = "T: AsRef<[u8]>", deserialize = "T: TryFrom<Vec<u8>>"))]
pub(crate) struct CamToolDocument<T = Vec<u8>> {
    pub(crate) id: String,
    pub(crate) stream: String,
    pub(crate) bytes: NativeBytes<T>,
}
