// Publish measurements already acquired by the application on a little-endian MCU.
#pragma once
#include "WireFormat.h"

namespace rst {
enum class Type : uint8_t { U8 = 1, I8, U16, I16, U32, I32, F32 }; // v1 wire codes
struct Field {
  Type type;               // Numeric representation in the sample payload.
  const char *name, *unit; // ASCII labels advertised to every receiver.
};
struct Channel {
  const char *name;    // Channel IDs follow declaration order, starting at one.
  uint16_t hz;         // Nominal rate; zero denotes an event-driven source.
  const Field *fields; // Values use this field order and unit scale.
  uint8_t count;       // The v1 descriptor accepts at most sixteen fields.
};

template <size_t N> class Publisher {
  static_assert(N > 0 && N < 255, "Channel IDs must fit on the wire");
  const Channel (&channels)[N];
  uint16_t sequence[N + 1] = {}; // Index zero sequences descriptor packets.
  uint8_t sizes[N] = {};         // Checked byte length of each sample.
  uint8_t schema = 0;            // Low byte of the descriptor-set CRC.
  bool ready = false;            // Invalid descriptors disable publication.

  static bool label(uint8_t *out, size_t &pos, const char *s) {
    if (!s)
      return false;       // Reject missing labels.
    size_t n = strlen(s); // Protocol strings carry one length byte.
    if (n > 15 || pos + 1 + n > 109)
      return false; // Enforce receiver and frame limits.
    for (size_t i = 0; i < n; ++i)
      if (uint8_t(s[i]) > 127)
        return false;        // Wire labels must be ASCII.
    out[pos++] = uint8_t(n); // Store the wire length.
    memcpy(out + pos, s, n); // Omit the C string terminator.
    pos += n;                // Advance to the next field.
    return true;
  }
  uint8_t describe(uint8_t id, uint8_t *out) const {
    const Channel &c = channels[id - 1]; // Caller has checked the ID.
    out[0] = id;                         // Bind the description to its sample channel.
    put16(out + 1, c.hz);                // Descriptor rates are little-endian.
    size_t pos = 3;                      // Skip the ID and rate header.
    if (!label(out, pos, c.name) || pos >= 109 || !c.fields || !c.count || c.count > 16)
      return 0;           // Invalid layout.
    out[pos++] = c.count; // Tell the host how many fields to parse.
    for (uint8_t i = 0; i < c.count; ++i) {
      const Field &f = c.fields[i];
      if (pos + 5 > 109)
        return 0; // Reserve type and float scale.
      out[pos++] = uint8_t(f.type);
      put32(out + pos, 0x3f800000UL); // Inputs already use their advertised units.
      pos += 4;
      if (!label(out, pos, f.name) || !label(out, pos, f.unit))
        return 0;
    }
    return uint8_t(pos);
  }

public:
  explicit Publisher(const Channel (&defs)[N]) : channels(defs) {}
  bool begin() {
    ready = false;
    uint16_t crc = 0xffff; // Fold descriptors in channel order.
    uint8_t body[109];
    for (size_t i = 0; i < N; ++i) {
      uint8_t n = describe(i + 1, body);
      if (!n)
        return false;
      crc = checksum(body, n, crc);
      uint8_t bytes = 0;
      for (uint8_t j = 0; j < channels[i].count; ++j) {
        uint8_t type = uint8_t(channels[i].fields[j].type);
        if (!type || type > 7)
          return false;
        bytes += type <= 2 ? 1 : type <= 4 ? 2 : 4; // v1 integer and float widths.
      }
      sizes[i] = bytes; // Use this length to reject mismatched samples.
    }
    schema = uint8_t(crc); // Match the reference sketch's schema-ID convention.
    ready = true;
    return true;
  }
  // Both writers return the encoded length including delimiter. out needs 122 bytes.
  uint8_t descriptor(uint8_t id, uint32_t us, uint8_t *out) {
    if (!ready || !id || id > N)
      return 0;
    uint8_t body[109];
    uint8_t n = describe(id, body);
    return frame(0, schema, sequence[0]++, us, body, n, out);
  }
  uint8_t sample(uint8_t id, uint32_t us, const void *data, size_t n, uint8_t *out) {
    if (!ready || !id || id > N || !data || n != sizes[id - 1])
      return 0;
    // Increment before transport admission so a dropped packet leaves a sequence gap.
    return frame(id, schema, sequence[id]++, us, static_cast<const uint8_t *>(data), n, out);
  }
};
} // namespace rst
