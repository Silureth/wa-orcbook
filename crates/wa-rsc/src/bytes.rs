//! Bounds-checked little-endian reads over a byte slice.

use crate::{Error, Result};

pub(crate) fn slice(data: &[u8], at: usize, len: usize) -> Result<&[u8]> {
    at.checked_add(len)
        .and_then(|end| data.get(at..end))
        .ok_or(Error::Truncated { at, need: len, len: data.len() })
}

pub(crate) fn u8_at(data: &[u8], at: usize) -> Result<u8> {
    Ok(slice(data, at, 1)?[0])
}

pub(crate) fn u16_at(data: &[u8], at: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(slice(data, at, 2)?.try_into().unwrap()))
}

pub(crate) fn u32_at(data: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(slice(data, at, 4)?.try_into().unwrap()))
}

pub(crate) fn arr4(data: &[u8], at: usize) -> Result<[u8; 4]> {
    Ok(slice(data, at, 4)?.try_into().unwrap())
}
