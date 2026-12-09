//! Emit the reference encoder schema to a host (localhost by default).
use rst_proto::{
    cobs,
    crc::crc16,
    descriptor::{self, Field, FieldType},
    frame::Header,
};
use std::{
    io,
    net::UdpSocket,
    thread,
    time::{Duration, Instant},
};
fn main() -> io::Result<()> {
    let host = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:9000".into());
    let sock = UdpSocket::bind("0.0.0.0:0")?;
    // Use one channel with two signed encoder totals. This is the same layout
    // as the shared test vector, so you can trace either source through the host.
    let mut desc = [0; 109];
    let field = Field {
        kind: FieldType::I32,
        name: "l",
        unit: "tick",
        scale: 1.,
    };
    let n = descriptor::encode(
        2,
        50,
        "enc",
        &[field, Field { name: "r", ..field }],
        &mut desc,
    )
    .unwrap();
    let desc = &desc[..n];
    let schema_id = crc16(desc) as u8;
    let start = Instant::now();
    let send = |channel, seq, payload: &[u8]| -> io::Result<()> {
        let mut raw = [0; 120];
        let mut wire = [0; 121];
        let h = Header {
            channel,
            schema_id,
            seq,
            t_us: start.elapsed().as_micros() as u32,
        };
        let n = h.encode(payload, &mut raw).unwrap();
        let n = cobs::encode(&raw[..n], &mut wire).unwrap();
        sock.send_to(&wire[..n], &host)?;
        Ok(())
    };
    let mut tick = 0i32;
    let mut seq = 0u16;
    let mut descriptor_seq = 0u16;
    let mut next_desc = Instant::now();
    loop {
        if Instant::now() >= next_desc {
            send(0, descriptor_seq, desc)?;
            descriptor_seq = descriptor_seq.wrapping_add(1);
            next_desc += Duration::from_secs(2);
        }
        // Channel 2 carries two four-byte integers in the order declared above.
        // Opposite signs make it easy to spot a field-order or signedness mistake.
        let mut payload = [0; 8];
        payload[..4].copy_from_slice(&tick.to_le_bytes());
        payload[4..].copy_from_slice(&tick.wrapping_neg().to_le_bytes());
        send(2, seq, &payload)?;
        seq = seq.wrapping_add(1);
        tick = tick.wrapping_add(1);
        thread::sleep(Duration::from_millis(20));
    }
}
