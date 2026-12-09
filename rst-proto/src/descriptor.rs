//! Field types and channel descriptors. See SPEC.md sections 6 and 7.

/// Field type codes (SPEC.md section 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum FieldType {
    U8 = 0x01,
    I8 = 0x02,
    U16 = 0x03,
    I16 = 0x04,
    U32 = 0x05,
    I32 = 0x06,
    F32 = 0x07,
}

impl FieldType {
    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0x01 => Some(Self::U8),
            0x02 => Some(Self::I8),
            0x03 => Some(Self::U16),
            0x04 => Some(Self::I16),
            0x05 => Some(Self::U32),
            0x06 => Some(Self::I32),
            0x07 => Some(Self::F32),
            _ => None,
        }
    }

    /// Size in bytes on the wire.
    pub const fn size(self) -> usize {
        match self {
            Self::U8 | Self::I8 => 1,
            Self::U16 | Self::I16 => 2,
            Self::U32 | Self::I32 | Self::F32 => 4,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip() {
        for code in 0x01..=0x07u8 {
            assert_eq!(FieldType::from_code(code).unwrap() as u8, code);
        }
        assert_eq!(FieldType::from_code(0x00), None);
        assert_eq!(FieldType::from_code(0x08), None);
    }

    #[test]
    fn sizes() {
        assert_eq!(FieldType::I16.size(), 2);
        assert_eq!(FieldType::I32.size(), 4);
        assert_eq!(FieldType::U8.size(), 1);
    }
}

use crate::{Error, MAX_PAYLOAD};

#[derive(Clone, Copy, Debug)]
pub struct Field<'a> {
    pub kind: FieldType,
    pub scale: f32,
    pub name: &'a str,
    pub unit: &'a str,
}

#[derive(Debug)]
/// A layout for one data channel. Field order determines the byte order within
/// its payload. Names and units borrow the input bytes for the lifetime `'a`.
pub struct Descriptor<'a> {
    pub channel: u8,
    pub rate: u16,
    pub name: &'a str,
    fields: [Field<'a>; 16],
    count: usize,
}

// Treat src as a cursor. Each successful read advances it by exactly n bytes.
// On a short packet the caller gets an error before interpreting those bytes.
fn take<'a>(src: &mut &'a [u8], n: usize) -> Result<&'a [u8], Error> {
    let (value, rest) = src.split_at_checked(n).ok_or(Error::Descriptor)?;
    *src = rest;
    Ok(value)
}

fn string<'a>(src: &mut &'a [u8]) -> Result<&'a str, Error> {
    let n = take(src, 1)?[0] as usize;
    let bytes = take(src, n)?;
    if n > 15 || !bytes.is_ascii() {
        return Err(Error::Descriptor);
    }
    core::str::from_utf8(bytes).map_err(|_| Error::Descriptor)
}

impl<'a> Descriptor<'a> {
    pub fn fields(&self) -> &[Field<'a>] {
        &self.fields[..self.count]
    }

    pub fn decode(mut src: &'a [u8]) -> Result<Self, Error> {
        if src.len() > MAX_PAYLOAD {
            return Err(Error::Descriptor);
        }
        let channel = take(&mut src, 1)?[0];
        let rate = u16::from_le_bytes(take(&mut src, 2)?.try_into().unwrap());
        let name = string(&mut src)?;
        let count = take(&mut src, 1)?[0] as usize;
        if channel == 0 || !(1..=16).contains(&count) {
            return Err(Error::Descriptor);
        }
        let mut fields = [Field {
            kind: FieldType::U8,
            scale: 1.,
            name: "",
            unit: "",
        }; 16];
        for field in &mut fields[..count] {
            field.kind = FieldType::from_code(take(&mut src, 1)?[0]).ok_or(Error::Descriptor)?;
            field.scale = f32::from_le_bytes(take(&mut src, 4)?.try_into().unwrap());
            field.name = string(&mut src)?;
            field.unit = string(&mut src)?;
        }
        if !src.is_empty() {
            return Err(Error::Descriptor);
        }
        Ok(Self {
            channel,
            rate,
            name,
            fields,
            count,
        })
    }
}

/// Pack a channel definition into the caller's buffer. Text starts with its byte
/// length. The returned prefix is the exact payload used to compute the schema ID.
pub fn encode(
    channel: u8,
    rate: u16,
    name: &str,
    fields: &[Field],
    out: &mut [u8],
) -> Result<usize, Error> {
    if channel == 0 || !(1..=16).contains(&fields.len()) {
        return Err(Error::Descriptor);
    }
    let mut pos = 0;
    let mut put = |bytes: &[u8], is_string: bool| -> Result<(), Error> {
        if is_string && (bytes.len() > 15 || !bytes.is_ascii()) {
            return Err(Error::Descriptor);
        }
        let end = pos + bytes.len() + usize::from(is_string);
        if end > MAX_PAYLOAD || end > out.len() {
            return Err(Error::Length);
        }
        if is_string {
            out[pos] = bytes.len() as u8;
            pos += 1;
        }
        out[pos..end].copy_from_slice(bytes);
        pos = end;
        Ok(())
    };
    put(&[channel], false)?;
    put(&rate.to_le_bytes(), false)?;
    put(name.as_bytes(), true)?;
    put(&[fields.len() as u8], false)?;
    for f in fields {
        put(&[f.kind as u8], false)?;
        put(&f.scale.to_le_bytes(), false)?;
        put(f.name.as_bytes(), true)?;
        put(f.unit.as_bytes(), true)?;
    }
    Ok(pos)
}
