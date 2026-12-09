//! COBS packets without the trailing stream delimiter.
use crate::{Error, MAX_FRAME_LEN};

/// For example, raw `11 00 22` becomes `02 11 02 22` (hex). Each `02`
/// covers itself and one data byte. The stream sender appends the final zero.
pub fn encode(input: &[u8], out: &mut [u8]) -> Result<usize, Error> {
    if input.len() > MAX_FRAME_LEN || out.len() < input.len() + 1 {
        return Err(Error::Length);
    }
    // Reserve a count byte at each block's start. Its value becomes known
    // when we reach a zero or the end. A 120-byte frame always fits short blocks.
    let mut start = 0;
    for (i, &b) in input.iter().enumerate() {
        if b == 0 {
            out[start] = (i + 1 - start) as u8;
            start = i + 1;
        } else {
            out[i + 1] = b;
        }
    }
    out[start] = (input.len() + 1 - start) as u8;
    Ok(input.len() + 1)
}

pub fn decode(input: &[u8], out: &mut [u8]) -> Result<usize, Error> {
    if input.is_empty() || input.len() > MAX_FRAME_LEN + 1 || input.contains(&0) {
        return Err(Error::Cobs);
    }
    let mut written = 0;
    let mut pos = 0;
    while pos < input.len() {
        let end = pos + input[pos] as usize;
        let block = input.get(pos + 1..end).ok_or(Error::Cobs)?;
        let next = written + block.len();
        out.get_mut(written..next)
            .ok_or(Error::Length)?
            .copy_from_slice(block);
        written = next;
        pos = end;
        // The boundary between blocks stands for an original zero. The end of
        // the final block just means end of input.
        if pos < input.len() {
            *out.get_mut(written).ok_or(Error::Length)? = 0;
            written += 1;
        }
    }
    Ok(written)
}
