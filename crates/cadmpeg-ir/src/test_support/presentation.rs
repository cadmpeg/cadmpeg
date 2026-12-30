// SPDX-License-Identifier: Apache-2.0
//! Builders that the tests of `presentation` in
//! cadmpeg-ir and cadmpeg-check share.

use crate::ids::LayerId;
use crate::presentation::PresentationLayer;

pub fn layer(key: &str, parent: Option<&str>, visible: Option<bool>) -> PresentationLayer {
    let id = |key: &str| LayerId::mint(format!("test:presentation:layer#{key}")).unwrap();
    PresentationLayer {
        parent: parent.map(id),
        visible,
        ..PresentationLayer::new(id(key), key.into())
    }
}
