use crate::{crc::crc16, Error, HEADER_LEN, MAX_FRAME_LEN, PROTOCOL_VERSION};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub channel: u8,
    pub schema_id: u8,
    pub seq: u16,
    pub t_us: u32,
}

impl Header {
    /// Write the header, payload and checksum. The returned length identifies the
    /// initialized prefix of `out` to pass to the COBS encoder.
    pub fn encode(self, payload: &[u8], out: &mut [u8]) -> Result<usize, Error> {
        let len = HEADER_LEN + payload.len() + 2;
        if len > MAX_FRAME_LEN || len > out.len() {
            return Err(Error::Length);
        }
        out[..3].copy_from_slice(&[PROTOCOL_VERSION, self.channel, self.schema_id]);
        out[3..5].copy_from_slice(&self.seq.to_le_bytes());
        out[5..9].copy_from_slice(&self.t_us.to_le_bytes());
        out[9..len - 2].copy_from_slice(payload);
        let crc = crc16(&out[..len - 2]);
        out[len - 2..len].copy_from_slice(&crc.to_le_bytes());
        Ok(len)
    }

    /// Read one frame after COBS decoding. Checking length first makes the fixed
    /// offsets safe. Checking the checksum next prevents a damaged version byte
    /// from being reported as an unsupported protocol. The payload borrows `raw`.
    pub fn decode(raw: &[u8]) -> Result<(Self, &[u8]), Error> {
        if !(11..=MAX_FRAME_LEN).contains(&raw.len()) {
            return Err(Error::Length);
        }
        let end = raw.len() - 2;
        if crc16(&raw[..end]).to_le_bytes() != raw[end..] {
            return Err(Error::Crc);
        }
        if raw[0] != PROTOCOL_VERSION {
            return Err(Error::Version);
        }
        Ok((
            Self {
                channel: raw[1],
                schema_id: raw[2],
                seq: u16::from_le_bytes([raw[3], raw[4]]),
                t_us: u32::from_le_bytes(raw[5..9].try_into().unwrap()),
            },
            &raw[9..end],
        ))
    }
}
