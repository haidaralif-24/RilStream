use rst_host::{
    proto::{
        cobs,
        crc::crc16,
        descriptor::{self, Descriptor, Field, FieldType},
        frame::Header,
    },
    Decoder,
};

fn hex(text: &str) -> Vec<u8> {
    text.split_whitespace()
        .map(|s| u8::from_str_radix(s, 16).unwrap())
        .collect()
}
fn wire(channel: u8, schema_id: u8, seq: u16, t_us: u32, payload: &[u8]) -> Vec<u8> {
    let mut raw = [0; 120];
    let mut encoded = [0; 122];
    let n = Header {
        channel,
        schema_id,
        seq,
        t_us,
    }
    .encode(payload, &mut raw)
    .unwrap();
    let n = cobs::encode(&raw[..n], &mut encoded).unwrap();
    encoded[..=n].to_vec()
}
fn descriptor() -> Vec<u8> {
    let f = Field {
        kind: FieldType::I32,
        scale: 1.,
        name: "l",
        unit: "tick",
    };
    let mut out = [0; 109];
    let n = descriptor::encode(2, 50, "enc", &[f, Field { name: "r", ..f }], &mut out).unwrap();
    out[..n].to_vec()
}

#[test]
fn shared_vectors() {
    let mut host = Decoder::new(4);
    // Both languages consume this file. Known bytes catch mistakes that can
    // slip through a round-trip test when encoder and decoder share the same bug.
    for line in include_str!("../../test-vectors/vectors.txt")
        .lines()
        .filter(|s| !s.starts_with('#') && !s.is_empty())
    {
        let parts: Vec<_> = line.split('|').map(str::trim).collect();
        let raw = hex(parts[1]);
        let encoded = hex(parts[2]);
        let mut decoded = [0; 120];
        let n = cobs::decode(&encoded[..encoded.len() - 1], &mut decoded).unwrap();
        assert_eq!(decoded[..n], raw);
        let mut out = [0; 122];
        let n = cobs::encode(&raw, &mut out).unwrap();
        assert_eq!(out[..=n], encoded);
        if parts[0].starts_with("cobs") {
            continue;
        }
        let (h, p) = Header::decode(&raw).unwrap();
        if h.channel == 0 {
            assert_eq!(p, descriptor());
            assert_eq!(crc16(p) as u8, h.schema_id);
        }
        assert_eq!(wire(h.channel, h.schema_id, h.seq, h.t_us, p), encoded);
        host.datagram(&encoded);
    }
    let s = host.samples.back().unwrap();
    assert_eq!(s.t_us, 1000000);
    assert_eq!(s.values, [100., -100.]);
}

#[test]
fn arbitrary_input_and_resync() {
    let mut d = Decoder::new(3);
    // A fixed seed makes a failing noise sequence reproducible. After each
    // burst, a delimiter and a valid packet exercise recovery across short reads.
    let mut seed = 123u32;
    let good = wire(0, 1, 0, 0, &descriptor());
    for n in 0..512 {
        let bytes: Vec<_> = (0..n)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            })
            .collect();
        d.stream(&bytes);
        d.stream(&[0]);
        d.datagram(&bytes);
        let _ = Descriptor::decode(&bytes);
        let before = d.stats.frames_ok;
        for chunk in good.chunks(3) {
            d.stream(chunk);
        }
        assert_eq!(d.stats.frames_ok, before + 1);
    }
    for n in 1..good.len() - 1 {
        d.datagram(&good[..n]);
    }
    let before = d.stats.frames_ok;
    for index in 0..good.len() - 1 {
        let mut damaged = good.clone();
        damaged[index] ^= 2;
        d.datagram(&damaged);
    }
    assert_eq!(d.stats.frames_ok, before);
    assert!(d.stats.crc_errors > 0 && d.stats.cobs_errors > 0 && d.stats.length_errors > 0);
}

#[test]
fn loss_reorder_wrap_eviction_and_schema_reset() {
    let mut d = Decoder::new(3);
    d.datagram(&wire(0, 1, 0, u32::MAX - 4, &descriptor()));
    // Skip 65535, receive it late, repeat 0, then resume at 1. The late frame
    // keeps its earlier capture time without moving the receiver's clock backward.
    for (seq, t) in [
        (65534, u32::MAX - 3),
        (0, 3),
        (65535, u32::MAX),
        (0, 3),
        (1, 4),
    ] {
        d.datagram(&wire(2, 1, seq, t, &[0; 8]));
    }
    assert_eq!(d.stats.lost, 1);
    assert_eq!(d.stats.reordered, 2);
    assert_eq!(d.evicted, 2);
    assert_eq!(d.samples.back().unwrap().t_us, (1u64 << 32) + 4);
    d.datagram(&wire(0, 2, 0, 10, &descriptor()));
    assert!(d.samples.is_empty());
    d.datagram(&wire(2, 1, 9, 0, &[0; 8]));
    assert_eq!(d.stats.unknown_schema, 1);
    d.datagram(&wire(2, 2, 0, 11, &[0; 7]));
    assert_eq!(d.stats.schema_errors, 1);
    d.datagram(&wire(2, 2, 0, 12, &[0; 8]));
    assert_eq!(d.samples.back().unwrap().t_us, 12);
    assert_eq!(d.channel_stats[&2].lost, 0);
}

#[test]
fn all_types_and_payload_limits() {
    use FieldType::*;
    let fields = [U8, I8, U16, I16, U32, I32, F32].map(|kind| Field {
        kind,
        scale: 0.5,
        name: "v",
        unit: "",
    });
    let mut desc = [0; 109];
    let n = descriptor::encode(255, 0, "raw", &fields, &mut desc).unwrap();
    let mut host = Decoder::new(1);
    host.datagram(&wire(0, 0, 0, 0, &desc[..n]));
    let mut p = vec![255, 0x80];
    p.extend(65535u16.to_le_bytes());
    p.extend((-1234i16).to_le_bytes());
    p.extend(u32::MAX.to_le_bytes());
    p.extend(i32::MIN.to_le_bytes());
    p.extend(1.5f32.to_le_bytes());
    host.datagram(&wire(255, 0, 0, 10, &p));
    assert_eq!(
        host.samples[0].values,
        [
            127.5,
            -64.,
            32767.5,
            -617.,
            u32::MAX as f64 / 2.,
            i32::MIN as f64 / 2.,
            0.75
        ]
    );
    for size in [0, 109] {
        let p = vec![0; size];
        let w = wire(2, 0, 0, 0, &p);
        let mut raw = [0; 120];
        let n = cobs::decode(&w[..w.len() - 1], &mut raw).unwrap();
        assert_eq!(Header::decode(&raw[..n]).unwrap().1, p);
    }
}
