// SPDX-License-Identifier: Apache-2.0
//! The strict round trip that the design and process tests share.

use std::fmt::Debug;

use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::CodecError;
use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::design::read;

pub(crate) fn to_value<T: Serialize>(value: &T) -> serde_json::Value {
    json::to_value(value).unwrap()
}

pub(crate) fn read_desktop<T: DeserializeOwned>(text: &str) -> Result<T, CodecError> {
    read::from_str(text, &ResourceLimits::desktop())
}

#[track_caller]
pub(crate) fn refuses<T: DeserializeOwned + Debug>(text: &str) -> String {
    match read_desktop::<T>(text) {
        Ok(value) => panic!("{text} was read as {value:?}"),
        Err(error) => error.to_string(),
    }
}

fn rewritten<T: Serialize + DeserializeOwned>(value: &T) -> Result<(String, T), String> {
    let first = json::to_string(value).map_err(|error| error.to_string())?;
    let back: T = read_desktop(&first).map_err(|error| format!("{first}: {error}"))?;
    let second = json::to_string(&back).map_err(|error| error.to_string())?;
    if first != second {
        return Err(format!("{first} wrote back as {second}"));
    }
    Ok((first, back))
}

pub(crate) fn round_trip<T: Serialize + DeserializeOwned + PartialEq + Debug>(
    value: &T,
) -> Result<(), String> {
    let (first, back) = rewritten(value)?;
    if &back != value {
        return Err(format!("{first} read back as another value"));
    }
    Ok(())
}

pub(crate) fn round_trip_bytes<T: Serialize + DeserializeOwned>(value: &T) -> Result<(), String> {
    rewritten(value).map(drop)
}
