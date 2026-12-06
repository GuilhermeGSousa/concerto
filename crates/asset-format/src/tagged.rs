//! Tagged fields: a struct stored as its fields by name, an enum as its variant by name.
//!
//! [`Tagged`](crate::Tagged) implements serde's traits over this form, so a
//! declaration that gains, loses, renames or reorders fields still reads what
//! an earlier one wrote. A struct is written as bincode writes a list of
//! name and bytes pairs, the bytes being the bincode encoding of the field's
//! value; an enum as its variant's name followed by that list.
use std::fmt;

use bincode::Options;
use serde::de::{DeserializeOwned, Error as _, SeqAccess, Visitor};
use serde::ser::{Error as _, SerializeStruct};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[doc(hidden)]
pub use serde;

/// Why a tagged value was not written or read.
#[derive(Debug)]
pub struct TaggedError(String);

impl fmt::Display for TaggedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TaggedError {}

const HUMAN_READABLE: &str =
    "is tagged, which is a binary payload form; a human-readable format cannot hold it";

struct WrittenField {
    name: &'static str,
    bytes: Vec<u8>,
}

struct Bytes<'a>(&'a [u8]);

impl Serialize for Bytes<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(self.0)
    }
}

impl Serialize for WrittenField {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut field = serializer.serialize_struct("TaggedField", 2)?;
        field.serialize_field("name", self.name)?;
        field.serialize_field("bytes", &Bytes(&self.bytes))?;
        field.end()
    }
}

struct WrittenVariant<'a> {
    name: &'static str,
    fields: &'a [WrittenField],
}

impl Serialize for WrittenVariant<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut variant = serializer.serialize_struct("TaggedVariant", 2)?;
        variant.serialize_field("name", self.name)?;
        variant.serialize_field("fields", self.fields)?;
        variant.end()
    }
}

/// Collects the fields of one tagged value and writes them.
pub struct FieldWriter {
    owner: &'static str,
    fields: Vec<WrittenField>,
    error: Option<TaggedError>,
}

impl FieldWriter {
    /// A writer for a value of the type named `owner`, with no fields yet.
    pub fn new(owner: &'static str) -> Self {
        Self {
            owner,
            fields: Vec::new(),
            error: None,
        }
    }

    /// Adds the field `name` holding `value`.
    pub fn field<T: Serialize + ?Sized>(mut self, name: &'static str, value: &T) -> Self {
        let mut bytes = Vec::new();
        match bincode::serialize_into(&mut bytes, value) {
            Ok(()) => self.fields.push(WrittenField { name, bytes }),
            Err(error) if self.error.is_none() => {
                self.error = Some(TaggedError(format!(
                    "{}.{name} did not serialize: {error}",
                    self.owner
                )));
            }
            Err(_) => {}
        }
        self
    }

    fn checked<S: Serializer>(self, serializer: &S) -> Result<Vec<WrittenField>, S::Error> {
        if serializer.is_human_readable() {
            return Err(S::Error::custom(format!("{} {HUMAN_READABLE}", self.owner)));
        }
        match self.error {
            Some(error) => Err(S::Error::custom(error)),
            None => Ok(self.fields),
        }
    }

    /// Writes the fields as a struct's.
    ///
    /// # Errors
    ///
    /// Returns an error when a field did not serialize, the format is
    /// human-readable, or the serializer fails.
    pub fn finish<S: Serializer>(self, serializer: S) -> Result<S::Ok, S::Error> {
        let fields = self.checked(&serializer)?;
        serializer.collect_seq(&fields)
    }

    /// Writes the fields as those of the enum variant `name`.
    ///
    /// # Errors
    ///
    /// Returns an error when a field did not serialize, the format is
    /// human-readable, or the serializer fails.
    pub fn finish_variant<S: Serializer>(
        self,
        name: &'static str,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let fields = self.checked(&serializer)?;
        WrittenVariant {
            name,
            fields: &fields,
        }
        .serialize(serializer)
    }
}

struct ByteBuf(Vec<u8>);

impl<'de> Deserialize<'de> for ByteBuf {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct BytesVisitor;

        impl<'de> Visitor<'de> for BytesVisitor {
            type Value = ByteBuf;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("the bytes of a tagged field")
            }

            fn visit_bytes<E: serde::de::Error>(self, bytes: &[u8]) -> Result<ByteBuf, E> {
                Ok(ByteBuf(bytes.to_vec()))
            }

            fn visit_byte_buf<E: serde::de::Error>(self, bytes: Vec<u8>) -> Result<ByteBuf, E> {
                Ok(ByteBuf(bytes))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<ByteBuf, A::Error> {
                let mut bytes = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(1 << 16));
                while let Some(byte) = seq.next_element()? {
                    bytes.push(byte);
                }
                Ok(ByteBuf(bytes))
            }
        }

        deserializer.deserialize_byte_buf(BytesVisitor)
    }
}

#[derive(Deserialize)]
struct StoredField {
    name: String,
    bytes: ByteBuf,
}

#[derive(Deserialize)]
struct StoredVariant {
    name: String,
    fields: Vec<StoredField>,
}

/// The stored fields of one tagged value, read by name.
pub struct FieldReader {
    owner: &'static str,
    fields: Vec<StoredField>,
}

/// A stored enum variant: its name and its fields.
pub struct VariantReader {
    /// The variant's name as stored.
    pub name: String,
    /// The variant's fields.
    pub fields: FieldReader,
}

impl FieldReader {
    fn refuse_human_readable<'de, D: Deserializer<'de>>(
        owner: &'static str,
        deserializer: &D,
    ) -> Result<(), D::Error> {
        if deserializer.is_human_readable() {
            return Err(D::Error::custom(format!("{owner} {HUMAN_READABLE}")));
        }
        Ok(())
    }

    /// Reads the stored fields of a struct named `owner`.
    ///
    /// # Errors
    ///
    /// Returns an error when the format is human-readable or the fields do
    /// not deserialize.
    pub fn read<'de, D: Deserializer<'de>>(
        owner: &'static str,
        deserializer: D,
    ) -> Result<Self, D::Error> {
        Self::refuse_human_readable(owner, &deserializer)?;
        Ok(Self {
            owner,
            fields: Vec::deserialize(deserializer)?,
        })
    }

    /// Reads the stored variant of an enum named `owner`.
    ///
    /// # Errors
    ///
    /// Returns an error when the format is human-readable or the variant does
    /// not deserialize.
    pub fn read_variant<'de, D: Deserializer<'de>>(
        owner: &'static str,
        deserializer: D,
    ) -> Result<VariantReader, D::Error> {
        Self::refuse_human_readable(owner, &deserializer)?;
        let stored = StoredVariant::deserialize(deserializer)?;
        Ok(VariantReader {
            name: stored.name,
            fields: Self {
                owner,
                fields: stored.fields,
            },
        })
    }

    /// The field stored under the first of `names` that is present; `None` when none is.
    ///
    /// # Errors
    ///
    /// Returns an error naming the type and the field when the stored bytes
    /// do not decode as `T` or are not consumed exactly.
    pub fn stored<T: DeserializeOwned>(&self, names: &[&str]) -> Result<Option<T>, TaggedError> {
        let Some(field) = self
            .fields
            .iter()
            .find(|field| names.contains(&field.name.as_str()))
        else {
            return Ok(None);
        };
        bincode::DefaultOptions::new()
            .with_fixint_encoding()
            .deserialize(&field.bytes.0)
            .map(Some)
            .map_err(|error| {
                TaggedError(format!(
                    "{}.{}: the stored bytes of '{}' do not decode as the field's type: {error}",
                    self.owner, names[0], field.name
                ))
            })
    }

    /// The field stored under one of `names`.
    ///
    /// # Errors
    ///
    /// Returns an error naming the type and the field when none is stored,
    /// and fails as [`stored`](Self::stored) does.
    pub fn required<T: DeserializeOwned>(&self, names: &[&str]) -> Result<T, TaggedError> {
        self.stored(names)?.ok_or_else(|| {
            TaggedError(format!(
                "{}.{} is not stored and has no default",
                self.owner, names[0]
            ))
        })
    }

    /// The field stored under one of `names`, or `default()` when none is.
    ///
    /// # Errors
    ///
    /// Fails as [`stored`](Self::stored) does.
    pub fn or_else<T: DeserializeOwned>(
        &self,
        names: &[&str],
        default: impl FnOnce() -> T,
    ) -> Result<T, TaggedError> {
        Ok(self.stored(names)?.unwrap_or_else(default))
    }

    /// The error for a stored variant `name` the enum does not declare.
    pub fn unknown_variant(&self, name: &str) -> TaggedError {
        TaggedError(format!(
            "{} has no variant '{name}', which the stored value names",
            self.owner
        ))
    }
}
