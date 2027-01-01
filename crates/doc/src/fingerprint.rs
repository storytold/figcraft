//! A number for all that a file holds of a value.
//!
//! `==` isn't that: a paint leaves out where its opacity came from, and `-0.0 == 0.0`. Comparing the
//! JSON would do, but opening a file asks for tens of thousands of these, and the text of the numbers
//! and names is most of that work.

use serde::ser::{self, Serialize, Serializer};
use std::collections::hash_map::DefaultHasher;
use std::fmt;
use std::hash::Hasher;

/// The fingerprint of what `v` serialises: the same fields, names and number bits give the same one.
/// `None` if `v` can't be serialised.
pub(crate) fn fingerprint<T: Serialize + ?Sized>(v: &T) -> Option<u64> {
    fingerprint_within(v, usize::MAX)
}

/// [`fingerprint`], given up on (`None`) once it has hashed about `limit` bytes.
pub(crate) fn fingerprint_within<T: Serialize + ?Sized>(v: &T, limit: usize) -> Option<u64> {
    let mut f = Fingerprint { hash: DefaultHasher::new(), left: limit };
    let done = v.serialize(&mut f);
    #[cfg(test)]
    HASHED.with(|h| h.set(h.get() + (limit - f.left)));
    done.ok()?;
    Some(f.hash.finish())
}

#[cfg(test)]
thread_local! {
    /// Tests: about how many bytes fingerprints have hashed.
    pub(crate) static HASHED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Hashes what is serialised into it. Each list, map or variant is hashed with its length or name, so
/// what follows can't pass for a part of it.
struct Fingerprint {
    hash: DefaultHasher,
    /// Bytes it may still hash.
    left: usize,
}

impl Fingerprint {
    /// Counts a value of `more` bytes and its place among the others, which takes as long to hash as
    /// a number however short it is.
    fn spend(&mut self, more: usize) -> Result<(), fmt::Error> {
        self.left = self.left.checked_sub(more.saturating_add(size_of::<u64>())).ok_or(fmt::Error)?;
        Ok(())
    }

    fn bytes(&mut self, b: &[u8]) -> Result<(), fmt::Error> {
        self.spend(b.len())?;
        self.hash.write_usize(b.len());
        self.hash.write(b);
        Ok(())
    }

    fn text(&mut self, s: &str) -> Result<(), fmt::Error> {
        self.bytes(s.as_bytes())
    }

    fn mark(&mut self, m: u8) -> Result<(), fmt::Error> {
        self.spend(0)?;
        self.hash.write_u8(m);
        Ok(())
    }

    fn end(&mut self) -> Result<(), fmt::Error> {
        self.mark(0xFF)
    }
}

macro_rules! numbers {
    ($($name:ident: $ty:ty => $write:ident($bits:expr),)*) => {
        $(fn $name(self, v: $ty) -> Result<(), fmt::Error> {
            let bits: fn($ty) -> _ = $bits;
            self.spend(0)?;
            self.hash.$write(bits(v));
            Ok(())
        })*
    };
}

impl Serializer for &mut Fingerprint {
    type Ok = ();
    type Error = fmt::Error;
    type SerializeSeq = Self;
    type SerializeTuple = Self;
    type SerializeTupleStruct = Self;
    type SerializeTupleVariant = Self;
    type SerializeMap = Self;
    type SerializeStruct = Self;
    type SerializeStructVariant = Self;

    numbers! {
        serialize_bool: bool => write_u8(u8::from),
        serialize_i8: i8 => write_i64(i64::from),
        serialize_i16: i16 => write_i64(i64::from),
        serialize_i32: i32 => write_i64(i64::from),
        serialize_i64: i64 => write_i64(|v| v),
        serialize_u8: u8 => write_u64(u64::from),
        serialize_u16: u16 => write_u64(u64::from),
        serialize_u32: u32 => write_u64(u64::from),
        serialize_u64: u64 => write_u64(|v| v),
        serialize_f32: f32 => write_u32(f32::to_bits),
        serialize_f64: f64 => write_u64(f64::to_bits),
        serialize_char: char => write_u32(u32::from),
    }

    fn serialize_str(self, v: &str) -> Result<(), fmt::Error> {
        self.text(v)
    }

    fn serialize_bytes(self, v: &[u8]) -> Result<(), fmt::Error> {
        self.bytes(v)
    }

    fn serialize_none(self) -> Result<(), fmt::Error> {
        self.serialize_unit()
    }

    fn serialize_some<T: Serialize + ?Sized>(self, v: &T) -> Result<(), fmt::Error> {
        self.mark(1)?;
        v.serialize(self)
    }

    fn serialize_unit(self) -> Result<(), fmt::Error> {
        self.mark(0)
    }

    fn serialize_unit_struct(self, _: &'static str) -> Result<(), fmt::Error> {
        self.serialize_unit()
    }

    fn serialize_unit_variant(self, _: &'static str, _: u32, variant: &'static str) -> Result<(), fmt::Error> {
        self.serialize_str(variant)
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(self, _: &'static str, v: &T) -> Result<(), fmt::Error> {
        v.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(self, _: &'static str, _: u32, variant: &'static str, v: &T) -> Result<(), fmt::Error> {
        self.text(variant)?;
        v.serialize(self)
    }

    fn serialize_seq(self, _: Option<usize>) -> Result<Self, fmt::Error> {
        Ok(self)
    }

    fn serialize_tuple(self, _: usize) -> Result<Self, fmt::Error> {
        Ok(self)
    }

    fn serialize_tuple_struct(self, _: &'static str, _: usize) -> Result<Self, fmt::Error> {
        Ok(self)
    }

    fn serialize_tuple_variant(self, _: &'static str, _: u32, variant: &'static str, _: usize) -> Result<Self, fmt::Error> {
        self.text(variant)?;
        Ok(self)
    }

    fn serialize_map(self, _: Option<usize>) -> Result<Self, fmt::Error> {
        Ok(self)
    }

    fn serialize_struct(self, _: &'static str, _: usize) -> Result<Self, fmt::Error> {
        Ok(self)
    }

    fn serialize_struct_variant(self, _: &'static str, _: u32, variant: &'static str, _: usize) -> Result<Self, fmt::Error> {
        self.text(variant)?;
        Ok(self)
    }
}

/// Lists: each item after a mark, then the end's.
macro_rules! lists {
    ($($list:ident::$item:ident,)*) => {
        $(impl ser::$list for &mut Fingerprint {
            type Ok = ();
            type Error = fmt::Error;

            fn $item<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), fmt::Error> {
                self.mark(1)?;
                v.serialize(&mut **self)
            }

            fn end(self) -> Result<(), fmt::Error> {
                Fingerprint::end(self)
            }
        })*
    };
}

lists! {
    SerializeSeq::serialize_element,
    SerializeTuple::serialize_element,
    SerializeTupleStruct::serialize_field,
    SerializeTupleVariant::serialize_field,
}

macro_rules! structs {
    ($($of:ident,)*) => {
        $(impl ser::$of for &mut Fingerprint {
            type Ok = ();
            type Error = fmt::Error;

            fn serialize_field<T: Serialize + ?Sized>(&mut self, key: &'static str, v: &T) -> Result<(), fmt::Error> {
                self.text(key)?;
                v.serialize(&mut **self)
            }

            fn end(self) -> Result<(), fmt::Error> {
                Fingerprint::end(self)
            }
        })*
    };
}

structs! { SerializeStruct, SerializeStructVariant, }

impl ser::SerializeMap for &mut Fingerprint {
    type Ok = ();
    type Error = fmt::Error;

    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), fmt::Error> {
        key.serialize(&mut **self)
    }

    fn serialize_value<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), fmt::Error> {
        v.serialize(&mut **self)
    }

    fn end(self) -> Result<(), fmt::Error> {
        Fingerprint::end(self)
    }
}
