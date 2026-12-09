//! Stateful receiver shared by byte-stream and datagram transports.
use crate::proto::{
    cobs,
    descriptor::{Descriptor, FieldType},
    frame::Header,
    Error, MAX_FRAME_LEN,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, VecDeque},
    time::Instant,
};

#[derive(Clone, Debug, Serialize)]
pub struct Field {
    pub name: String,
    pub unit: String,
    pub scale: f32,
    #[serde(skip)]
    pub kind: FieldType,
}
#[derive(Clone, Debug, Serialize)]
pub struct Channel {
    pub name: String,
    pub rate: u16,
    pub fields: Vec<Field>,
}
#[derive(Clone, Debug, Serialize)]
pub struct Sample {
    /// Local arrival ID across all channels. Each consumer remembers its last ID
    /// so it can pick up new readings without removing samples for other consumers.
    pub id: u64,
    pub channel: u8,
    /// Counter assigned by the robot within this channel. Used to estimate loss.
    pub seq: u16,
    /// Robot capture time in microseconds, extended past the 32-bit timer wrap.
    pub t_us: u64,
    pub values: Vec<f64>,
}
#[derive(Clone, Default, Debug, Serialize)]
pub struct Stats {
    pub frames_ok: u64,
    pub length_errors: u64,
    pub cobs_errors: u64,
    pub crc_errors: u64,
    pub version_errors: u64,
    pub unknown_schema: u64,
    pub schema_errors: u64,
    pub lost: u64,
    pub reordered: u64,
    pub rate_hz: f64,
    pub jitter: f64,
    #[serde(skip)]
    sequence: Option<u16>,
    #[serde(skip)]
    arrival: Option<Instant>,
}
impl Stats {
    fn accept(&mut self, now: Instant) -> Option<f64> {
        self.frames_ok += 1;
        let last = self.arrival.replace(now)?;
        let dt = now.duration_since(last).as_secs_f64();
        if dt > 0. {
            self.rate_hz = 1. / dt;
        }
        Some(dt)
    }
    fn record_jitter(&mut self, deviation: f64) {
        // Exponentially smoothed absolute timing error in seconds.
        self.jitter += (deviation - self.jitter) / 16.;
    }
    fn sequence(&mut self, seq: u16) -> (u64, u64) {
        // If the last sequence was 65534 and this one is 0, only 65535 is
        // missing. Wrapping subtraction gives a gap of one even across rollover.
        let gap = self
            .sequence
            .map(|s| seq.wrapping_sub(s).wrapping_sub(1))
            .unwrap_or(0);
        // A gap in the backward half of the counter range is treated as late
        // or duplicate. Keep the previous sequence as the reference for the next packet.
        if gap >= 32768 {
            self.reordered += 1;
            (0, 1)
        } else {
            self.sequence = Some(seq);
            self.lost += u64::from(gap);
            (u64::from(gap), 0)
        }
    }
}

pub struct Decoder {
    pub schema: Option<u8>,
    pub channels: BTreeMap<u8, Channel>,
    pub stats: Stats,
    pub channel_stats: BTreeMap<u8, Stats>,
    pub samples: VecDeque<Sample>,
    pub evicted: u64,
    capacity: usize,
    next_id: u64,
    clock: Option<u64>,
    partial: Vec<u8>,
    overflow: bool,
}
impl Decoder {
    pub fn new(capacity: usize) -> Self {
        Self {
            schema: None,
            channels: BTreeMap::new(),
            stats: Stats::default(),
            channel_stats: BTreeMap::new(),
            samples: VecDeque::new(),
            evicted: 0,
            capacity: capacity.max(1),
            next_id: 1,
            clock: None,
            partial: Vec::new(),
            overflow: false,
        }
    }

    /// Feed any chunk of the UART stream. Save a partial frame between calls.
    /// After overflow, discard through the next zero to recover a known boundary.
    pub fn stream(&mut self, bytes: &[u8]) {
        for &b in bytes {
            if b == 0 {
                if !self.overflow && !self.partial.is_empty() {
                    let mut packet = std::mem::take(&mut self.partial);
                    self.datagram(&packet);
                    packet.clear();
                    self.partial = packet;
                }
                self.partial.clear();
                self.overflow = false;
            } else if !self.overflow {
                if self.partial.len() == MAX_FRAME_LEN + 1 {
                    self.stats.length_errors += 1;
                    self.overflow = true;
                } else {
                    self.partial.push(b);
                }
            }
        }
    }

    /// Decode one complete COBS packet, optionally ending in zero. A valid
    /// descriptor updates channel definitions. A valid data packet adds a sample.
    pub fn datagram(&mut self, bytes: &[u8]) {
        let packet = bytes.strip_suffix(&[0]).unwrap_or(bytes);
        if packet.is_empty() {
            return;
        }
        if packet.len() > MAX_FRAME_LEN + 1 {
            self.stats.length_errors += 1;
            return;
        }
        let mut raw = [0; MAX_FRAME_LEN];
        let Ok(len) = cobs::decode(packet, &mut raw) else {
            self.stats.cobs_errors += 1;
            return;
        };
        let (h, payload) = match Header::decode(&raw[..len]) {
            Ok(frame) => frame,
            Err(Error::Crc) => {
                self.stats.crc_errors += 1;
                return;
            }
            Err(Error::Version) => {
                self.stats.version_errors += 1;
                self.channel_stats.entry(raw[1]).or_default().version_errors += 1;
                return;
            }
            Err(_) => {
                self.stats.length_errors += 1;
                return;
            }
        };
        let now = Instant::now();
        let mut values = Vec::new();
        let mut nominal = 0;
        if h.channel == 0 {
            let Ok(d) = Descriptor::decode(payload) else {
                self.schema_error(0);
                return;
            };
            // A channel number can be reused for different fields after a robot
            // reconfiguration. Older samples and definitions belong to the previous layout.
            if self.schema != Some(h.schema_id) {
                self.schema = Some(h.schema_id);
                self.channels.clear();
                self.channel_stats.clear();
                self.clock = None;
                self.samples.clear();
            }
            self.channels.insert(
                d.channel,
                Channel {
                    name: d.name.into(),
                    rate: d.rate,
                    fields: d
                        .fields()
                        .iter()
                        .map(|f| Field {
                            name: f.name.into(),
                            unit: f.unit.into(),
                            scale: f.scale,
                            kind: f.kind,
                        })
                        .collect(),
                },
            );
        } else {
            let Some(ch) = self
                .channels
                .get(&h.channel)
                .filter(|_| self.schema == Some(h.schema_id))
            else {
                self.stats.unknown_schema += 1;
                self.channel_stats
                    .entry(h.channel)
                    .or_default()
                    .unknown_schema += 1;
                return;
            };
            if ch.fields.iter().map(|f| f.kind.size()).sum::<usize>() != payload.len() {
                self.schema_error(h.channel);
                return;
            }
            nominal = ch.rate;
            // The length check above established that every declared field fits.
            // Walk fields in descriptor order, advancing by the type's exact width.
            // Apply the scale once here so every consumer sees physical units.
            let mut rest = payload;
            for f in &ch.fields {
                let (v, tail) = rest.split_at(f.kind.size());
                rest = tail;
                use FieldType::*;
                let raw: f64 = match f.kind {
                    U8 => v[0].into(),
                    I8 => (v[0] as i8).into(),
                    U16 => u16::from_le_bytes(v.try_into().unwrap()).into(),
                    I16 => i16::from_le_bytes(v.try_into().unwrap()).into(),
                    U32 => u32::from_le_bytes(v.try_into().unwrap()).into(),
                    I32 => i32::from_le_bytes(v.try_into().unwrap()).into(),
                    F32 => f32::from_le_bytes(v.try_into().unwrap()).into(),
                };
                values.push(raw * f64::from(f.scale));
            }
        }
        // A large backward step with a restarted sequence indicates a same-schema reboot.
        let restart = self.clock.is_some_and(|last| {
            let back = (last as u32).wrapping_sub(h.t_us);
            back > 5_000_000
                && back < (1 << 31)
                && h.seq < 16
                && self
                    .channel_stats
                    .get(&h.channel)
                    .and_then(|s| s.sequence)
                    .is_some_and(|s| s > h.seq && s < 65520)
        });
        if restart {
            self.samples.clear();
            self.clock = None;
            for s in self.channel_stats.values_mut() {
                s.sequence = None;
                s.arrival = None;
            }
        }
        // Interpret the 32-bit difference as a signed time step. A small step
        // across zero advances time. A slightly late packet gets an earlier time.
        // Keep the newest time as the reference for subsequent packets.
        let t = self.clock.map_or(u64::from(h.t_us), |last| {
            last.saturating_add_signed(i64::from(h.t_us.wrapping_sub(last as u32) as i32))
        });
        self.clock = Some(self.clock.unwrap_or(0).max(t));
        let s = self.channel_stats.entry(h.channel).or_default();
        let (lost, reordered) = s.sequence(h.seq);
        let interval = s.accept(now);
        self.stats.lost += lost;
        self.stats.reordered += reordered;
        self.stats.accept(now);
        if let Some(interval) = interval.filter(|_| nominal > 0) {
            let deviation = (interval - 1. / f64::from(nominal)).abs();
            s.record_jitter(deviation);
            self.stats.record_jitter(deviation);
        }
        if h.channel != 0 {
            // Eviction measures local history capacity. A sequence gap measures
            // loss before decoding. A slow dashboard can encounter the former even
            // when every packet from the robot arrived.
            if self.samples.len() == self.capacity {
                self.samples.pop_front();
                self.evicted += 1;
            }
            self.samples.push_back(Sample {
                id: self.next_id,
                channel: h.channel,
                seq: h.seq,
                t_us: t,
                values,
            });
            self.next_id += 1;
        }
    }
    fn schema_error(&mut self, id: u8) {
        self.stats.schema_errors += 1;
        self.channel_stats.entry(id).or_default().schema_errors += 1;
    }
}
