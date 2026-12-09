//! rst-proto: the RilStream wire format. See SPEC.md.
//! A descriptor tells the receiver how to read one channel's payload. A frame adds
//! channel, sequence, time and checksum. COBS then makes it safe to delimit with zero.
//! Callers supply byte buffers so the same format can run with fixed memory.
#![no_std]

pub mod cobs;
pub mod crc;
pub mod descriptor;
pub mod frame;

/// Protocol version carried in every frame (SPEC.md section 5).
pub const PROTOCOL_VERSION: u8 = 1;
/// Header: version, channel, schema_id, seq (2), t_us (4).
pub const HEADER_LEN: usize = 9;
pub const CRC_LEN: usize = 2;
/// Maximum decoded frame size (SPEC.md section 4).
pub const MAX_FRAME_LEN: usize = 120;
/// Channel 0 carries descriptors.
pub const DESCRIPTOR_CHANNEL: u8 = 0;

pub const MAX_PAYLOAD: usize = MAX_FRAME_LEN - HEADER_LEN - CRC_LEN;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Length,
    Cobs,
    Crc,
    Version,
    Descriptor,
}
