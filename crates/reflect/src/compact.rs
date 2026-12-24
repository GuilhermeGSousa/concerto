//! A reflected value as compact bytes, without field or variant names, for data both ends
//! already agree on the shape of, such as a network message.
//!
//! A struct is its fields in declaration order, an enum the index of its variant and then that
//! variant's fields, a list its length and then its elements, and a leaf its length and then the
//! bytes it encodes itself as. Lengths and indices are unsigned LEB128. Nothing says what type
//! the bytes hold: [`decode`] needs a value of the type that was encoded, and [`layout`]
//! describes a type's shape so two programs can check they agree before they exchange any.

use crate::{EncodeError, Fields, LeafHook, Reflect, ReflectMut, ReflectRef, value::Path};

/// The most elements [`decode`] accepts for one list.
pub const LIST_LIMIT: usize = 1 << 20;

const LENGTH_BYTES: usize = 10;

/// Compact bytes that do not hold a value of the type decoded into, and where they stop doing so.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodeError {
    /// The path to the part, such as `transform.translation` or `points[2]`; empty for the root.
    pub path: String,
    /// Why the bytes were refused there.
    pub reason: String,
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.path.is_empty() {
            f.write_str(&self.reason)
        } else {
            write!(f, "{}: {}", self.path, self.reason)
        }
    }
}

impl std::error::Error for DecodeError {}

/// Appends `value` to `out` in the compact form, letting `hook` encode any leaf first.
///
/// # Errors
///
/// Returns an [`EncodeError`] naming the first leaf that `hook` or the leaf itself could not
/// encode. `out` then holds the bytes written before it.
pub fn encode(
    value: &dyn Reflect,
    hook: &mut dyn LeafHook,
    out: &mut Vec<u8>,
) -> Result<(), EncodeError> {
    Encoder {
        hook,
        out,
        path: Path::default(),
    }
    .value(value)
}

/// Reads one value of `value`'s type from the front of `bytes` into `value`, letting `hook`
/// decode any leaf first, and leaves `bytes` at what follows it.
///
/// Every reflected part of `value` is overwritten, so what it held before does not matter.
///
/// # Errors
///
/// Returns a [`DecodeError`] when the bytes end early, name a variant the type does not have,
/// claim a list longer than [`LIST_LIMIT`], or hold a leaf that does not decode. `value` is then
/// partly written and `bytes` is left where the error was found.
pub fn decode(
    value: &mut dyn Reflect,
    hook: &mut dyn LeafHook,
    bytes: &mut &[u8],
) -> Result<(), DecodeError> {
    Decoder {
        hook,
        bytes,
        path: Path::default(),
    }
    .value(value)
}

/// Describes the shape [`encode`] gives values of `value`'s type: its field names, variant names
/// and leaf types, in order.
///
/// Two types with the same layout encode to interchangeable bytes. `value` is a scratch
/// instance: the walk switches its enums through every variant and adds an element to its empty
/// lists, so it does not come back as it went in.
pub fn layout(value: &mut dyn Reflect) -> String {
    let mut layout = String::new();
    describe(value, &mut Vec::new(), &mut layout);
    layout
}

struct Encoder<'a> {
    hook: &'a mut dyn LeafHook,
    out: &'a mut Vec<u8>,
    path: Path,
}

impl Encoder<'_> {
    fn value(&mut self, value: &dyn Reflect) -> Result<(), EncodeError> {
        match value.reflect_ref() {
            ReflectRef::Struct(fields) => self.fields(fields),
            ReflectRef::Enum(variant) => {
                let active = variant.variant_name();
                let index = variant
                    .variant_names()
                    .iter()
                    .position(|name| *name == active)
                    .unwrap_or_default();
                write_length(self.out, index);
                self.fields(variant)
            }
            ReflectRef::List(list) => {
                write_length(self.out, list.len());
                for index in 0..list.len() {
                    let Some(element) = list.get(index) else {
                        continue;
                    };
                    self.path.index(index);
                    let written = self.value(element);
                    self.path.pop();
                    written?;
                }
                Ok(())
            }
            ReflectRef::Leaf(leaf) => {
                let bytes = self
                    .hook
                    .encode(value)
                    .unwrap_or_else(|| leaf.encode())
                    .map_err(|error| EncodeError {
                        path: self.path.render(),
                        error,
                    })?;
                write_length(self.out, bytes.len());
                self.out.extend_from_slice(&bytes);
                Ok(())
            }
        }
    }

    fn fields(&mut self, fields: &dyn Fields) -> Result<(), EncodeError> {
        for index in 0..fields.field_len() {
            let (Some(name), Some(field)) = (fields.name_at(index), fields.field_at(index)) else {
                continue;
            };
            self.path.field(name);
            let written = self.value(field);
            self.path.pop();
            written?;
        }
        Ok(())
    }
}

struct Decoder<'a, 'b> {
    hook: &'a mut dyn LeafHook,
    bytes: &'a mut &'b [u8],
    path: Path,
}

impl Decoder<'_, '_> {
    fn refuse(&self, reason: impl Into<String>) -> DecodeError {
        DecodeError {
            path: self.path.render(),
            reason: reason.into(),
        }
    }

    fn length(&mut self) -> Result<usize, DecodeError> {
        let mut length = 0u64;
        for position in 0..LENGTH_BYTES {
            let Some((byte, rest)) = self.bytes.split_first() else {
                return Err(self.refuse("the data ends inside a length"));
            };
            *self.bytes = rest;
            length |= u64::from(byte & 0x7f) << (7 * position);
            if byte & 0x80 == 0 {
                return usize::try_from(length)
                    .map_err(|_| self.refuse("a length does not fit this machine"));
            }
        }
        Err(self.refuse("a length does not end"))
    }

    fn value(&mut self, value: &mut dyn Reflect) -> Result<(), DecodeError> {
        if matches!(value.reflect_ref(), ReflectRef::Leaf(_)) {
            return self.leaf(value);
        }
        match value.reflect_mut() {
            ReflectMut::Struct(fields) => self.fields(fields),
            ReflectMut::Enum(variant) => {
                let index = self.length()?;
                let Some(name) = variant.variant_names().get(index).copied() else {
                    return Err(self.refuse(format!("there is no variant {index}")));
                };
                if variant.variant_name() != name && !variant.set_variant(name) {
                    return Err(self.refuse(format!("the variant '{name}' cannot be built")));
                }
                self.fields(variant)
            }
            ReflectMut::List(list) => {
                let length = self.length()?;
                if length > LIST_LIMIT {
                    return Err(self.refuse(format!("a list of {length} elements is too long")));
                }
                list.truncate(length);
                for index in 0..length {
                    if list.len() <= index {
                        list.push_default();
                    }
                    let Some(element) = list.get_mut(index) else {
                        return Err(self.refuse("the list cannot grow"));
                    };
                    self.path.index(index);
                    let read = self.value(element);
                    self.path.pop();
                    read?;
                }
                Ok(())
            }
            ReflectMut::Leaf(_) => unreachable!("leaves are decoded above"),
        }
    }

    fn leaf(&mut self, value: &mut dyn Reflect) -> Result<(), DecodeError> {
        let length = self.length()?;
        let Some((bytes, rest)) = self.bytes.split_at_checked(length) else {
            return Err(self.refuse("the data ends inside a value"));
        };
        *self.bytes = rest;
        let decoded = match self.hook.decode(value, bytes) {
            Some(decoded) => decoded,
            None => match value.reflect_mut() {
                ReflectMut::Leaf(leaf) => leaf.decode(bytes),
                _ => unreachable!("checked to be a leaf"),
            },
        };
        decoded.map_err(|error| self.refuse(error.to_string()))
    }

    fn fields(&mut self, fields: &mut dyn Fields) -> Result<(), DecodeError> {
        for index in 0..fields.field_len() {
            let name = fields.name_at(index).unwrap_or_default();
            let Some(field) = fields.field_at_mut(index) else {
                continue;
            };
            self.path.field(name);
            let read = self.value(field);
            self.path.pop();
            read?;
        }
        Ok(())
    }
}

fn write_length(out: &mut Vec<u8>, length: usize) {
    let mut rest = length as u64;
    loop {
        let byte = (rest & 0x7f) as u8;
        rest >>= 7;
        if rest == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn describe(value: &mut dyn Reflect, open: &mut Vec<&'static str>, layout: &mut String) {
    let type_name = value.type_name();
    if open.contains(&type_name) {
        layout.push('^');
        layout.push_str(type_name);
        return;
    }
    open.push(type_name);
    match value.reflect_mut() {
        ReflectMut::Struct(fields) => describe_fields(fields, open, layout),
        ReflectMut::Enum(variant) => {
            layout.push('<');
            for name in variant.variant_names() {
                layout.push_str(name);
                if variant.variant_name() == *name || variant.set_variant(name) {
                    describe_fields(variant, open, layout);
                }
                layout.push('|');
            }
            layout.push('>');
        }
        ReflectMut::List(list) => {
            layout.push('[');
            if list.is_empty() {
                list.push_default();
            }
            if let Some(element) = list.get_mut(0) {
                describe(element, open, layout);
            }
            layout.push(']');
        }
        ReflectMut::Leaf(_) => layout.push_str(type_name),
    }
    open.pop();
}

fn describe_fields(fields: &mut dyn Fields, open: &mut Vec<&'static str>, layout: &mut String) {
    layout.push('{');
    for index in 0..fields.field_len() {
        layout.push_str(fields.name_at(index).unwrap_or_default());
        layout.push(':');
        if let Some(field) = fields.field_at_mut(index) {
            describe(field, open, layout);
        }
        layout.push(',');
    }
    layout.push('}');
}
