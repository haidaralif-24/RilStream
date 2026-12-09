// Version 1 frame writer. All sizes include neither heap allocation nor
// padding.
#pragma once
#include <stdint.h>
#include <string.h>

namespace rst {
inline void put16(uint8_t* p, uint16_t x) {
  p[0] = x;
  p[1] = x >> 8;
}
inline void put32(uint8_t* p, uint32_t x) {
  put16(p, x);
  put16(p + 2, x >> 16);
}
inline uint16_t checksum(const uint8_t* p, uint8_t n, uint16_t crc = 0xffff) {
  while (n--) {
    crc ^= uint16_t(*p++) << 8;
    for (uint8_t bit = 0; bit < 8; ++bit)
      crc = crc & 0x8000 ? (crc << 1) ^ 0x1021 : crc << 1;
  }
  return crc;
}
// COBS replaces each run of nonzero bytes with a count followed by that run.
// This leaves zero available as an unambiguous end marker on the serial line.
inline uint8_t stuff(const uint8_t* raw, uint8_t n, uint8_t* out) {
  uint8_t block = 0;
  for (uint8_t i = 0; i < n; ++i) {
    if (raw[i])
      out[i + 1] = raw[i];
    else {
      out[block] = i + 1 - block;
      block = i + 1;
    }
  }
  out[block] = n + 1 - block;
  out[n + 1] = 0;
  return n + 2;
}
// Caller provides a 122-byte output buffer.
inline uint8_t frame(uint8_t channel, uint8_t schema, uint16_t seq,
                     uint32_t time, const uint8_t* payload, uint8_t n,
                     uint8_t* out) {
  if (n > 109) return 0;
  // Bytes 0..8 form the header. The sensor payload follows, then two CRC
  // bytes covering the header and payload. Apply COBS only after this step.
  uint8_t raw[120] = {1, channel, schema};
  put16(raw + 3, seq);
  put32(raw + 5, time);
  memcpy(raw + 9, payload, n);
  put16(raw + 9 + n, checksum(raw, 9 + n));
  return stuff(raw, 11 + n, out);
}
}  // namespace rst
