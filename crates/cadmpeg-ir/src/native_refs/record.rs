// SPDX-License-Identifier: Apache-2.0
//! Walk string values of a serialized record, either all values or only those
//! directly under one field name.

use serde::de::value::Error;
use serde::ser::{self, Serialize};

const NATIVE_REF: &str = "native_ref";

pub(crate) fn of_record<T: Serialize + ?Sized>(
    value: &T,
    found: &mut dyn FnMut(&str),
) -> Result<(), Error> {
    let mut walker = Walker {
        found,
        filter_key: Some(NATIVE_REF),
        keyed: false,
    };
    value.serialize(&mut walker)
}

pub(crate) fn walk_all(
    value: &dyn cadmpeg_core::serde_erase::ErasedSerialize,
    found: &mut dyn FnMut(&str),
) -> Result<(), Error> {
    let mut walker = Walker {
        found,
        filter_key: None,
        keyed: true,
    };
    cadmpeg_core::serde_erase::serialize_with(&mut walker, |serializer| {
        serializer.serialize_erased(value)
    })
}

struct Walker<'a, 'f> {
    found: &'a mut (dyn FnMut(&str) + 'f),
    filter_key: Option<&'static str>,
    keyed: bool,
}

impl Walker<'_, '_> {
    fn child<T: Serialize + ?Sized>(&mut self, keyed: bool, value: &T) -> Result<(), Error> {
        let previous = std::mem::replace(&mut self.keyed, keyed);
        let result = value.serialize(&mut *self);
        self.keyed = previous;
        result
    }

    fn member<T: Serialize + ?Sized>(&mut self, key: Option<&str>, value: &T) -> Result<(), Error> {
        let keyed = self.filter_key.is_none_or(|filter| key == Some(filter));
        self.child(keyed, value)
    }
}

macro_rules! ignore_scalars {
    ($($name:ident($ty:ty)),* $(,)?) => {
        $(fn $name(self, _: $ty) -> Result<(), Error> { Ok(()) })*
    };
}

macro_rules! member_methods {
    ($($name:ident($($arg:ty),*)),* $(,)?) => {
        $(fn $name(self, $(_: $arg),*) -> Result<Self, Error> { Ok(self) })*
    };
}

impl ser::Serializer for &mut Walker<'_, '_> {
    type Ok = ();
    type Error = Error;
    type SerializeSeq = Self;
    type SerializeTuple = Self;
    type SerializeTupleStruct = Self;
    type SerializeTupleVariant = Self;
    type SerializeMap = Self;
    type SerializeStruct = Self;
    type SerializeStructVariant = Self;

    ignore_scalars!(
        serialize_bool(bool),
        serialize_i8(i8),
        serialize_i16(i16),
        serialize_i32(i32),
        serialize_i64(i64),
        serialize_i128(i128),
        serialize_u8(u8),
        serialize_u16(u16),
        serialize_u32(u32),
        serialize_u64(u64),
        serialize_u128(u128),
        serialize_f32(f32),
        serialize_f64(f64),
    );

    fn serialize_char(self, value: char) -> Result<(), Error> {
        self.serialize_str(value.encode_utf8(&mut [0; 4]))
    }

    fn serialize_str(self, value: &str) -> Result<(), Error> {
        if self.keyed {
            (self.found)(value);
        }
        Ok(())
    }

    fn serialize_bytes(self, _: &[u8]) -> Result<(), Error> {
        Ok(())
    }

    fn serialize_none(self) -> Result<(), Error> {
        Ok(())
    }

    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<(), Error> {
        value.serialize(self)
    }

    fn serialize_unit(self) -> Result<(), Error> {
        Ok(())
    }

    fn serialize_unit_struct(self, _: &'static str) -> Result<(), Error> {
        Ok(())
    }

    fn serialize_unit_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
    ) -> Result<(), Error> {
        self.serialize_str(variant)
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        let keyed = self.filter_key.is_none();
        self.child(keyed, value)
    }

    member_methods!(
        serialize_seq(Option<usize>),
        serialize_tuple(usize),
        serialize_tuple_struct(&'static str, usize),
        serialize_tuple_variant(&'static str, u32, &'static str, usize),
        serialize_map(Option<usize>),
        serialize_struct(&'static str, usize),
        serialize_struct_variant(&'static str, u32, &'static str, usize),
    );
}

impl ser::SerializeSeq for &mut Walker<'_, '_> {
    type Ok = ();
    type Error = Error;

    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.member(None, value)
    }

    fn end(self) -> Result<(), Error> {
        Ok(())
    }
}

impl ser::SerializeTuple for &mut Walker<'_, '_> {
    type Ok = ();
    type Error = Error;

    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.member(None, value)
    }

    fn end(self) -> Result<(), Error> {
        Ok(())
    }
}

impl ser::SerializeTupleStruct for &mut Walker<'_, '_> {
    type Ok = ();
    type Error = Error;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.member(None, value)
    }

    fn end(self) -> Result<(), Error> {
        Ok(())
    }
}

impl ser::SerializeTupleVariant for &mut Walker<'_, '_> {
    type Ok = ();
    type Error = Error;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.member(None, value)
    }

    fn end(self) -> Result<(), Error> {
        Ok(())
    }
}

impl ser::SerializeMap for &mut Walker<'_, '_> {
    type Ok = ();
    type Error = Error;

    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), Error> {
        let Some(filter) = self.filter_key else {
            return Ok(());
        };
        let mut keyed = false;
        let mut probe = |text: &str| keyed = text == filter;
        let mut key_walker = Walker {
            found: &mut probe,
            filter_key: None,
            keyed: true,
        };
        key.serialize(&mut key_walker)?;
        self.keyed = keyed;
        Ok(())
    }

    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        let keyed = self.filter_key.is_none() || std::mem::take(&mut self.keyed);
        self.child(keyed, value)
    }

    fn end(self) -> Result<(), Error> {
        Ok(())
    }
}

impl ser::SerializeStruct for &mut Walker<'_, '_> {
    type Ok = ();
    type Error = Error;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        self.member(Some(key), value)
    }

    fn end(self) -> Result<(), Error> {
        Ok(())
    }
}

impl ser::SerializeStructVariant for &mut Walker<'_, '_> {
    type Ok = ();
    type Error = Error;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        self.member(Some(key), value)
    }

    fn end(self) -> Result<(), Error> {
        Ok(())
    }
}
