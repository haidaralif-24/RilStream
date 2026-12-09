// Native conformance test for the exact packet writer compiled into the Mega.
#include <cassert>
#include <fstream>
#include <sstream>
#include <string>
#include <vector>

#include "Publisher.h"

static std::vector<uint8_t> hex(const std::string& s) {
  std::vector<uint8_t> out;
  std::istringstream input(s);
  unsigned v;
  while (input >> std::hex >> v) out.push_back(v);
  return out;
}

// Recover a raw payload so the publisher can be checked independently of the host.
static std::vector<uint8_t> unpack(const uint8_t *packet, size_t n) {
  std::vector<uint8_t> raw;
  assert(n >= 2 && packet[n - 1] == 0);
  for (size_t i = 0; i < n - 1;) {
    size_t code = packet[i++];
    assert(code && i + code - 1 <= n - 1);
    raw.insert(raw.end(), packet + i, packet + i + code - 1);
    i += code - 1;
    if (i < n - 1)
      raw.push_back(0);
  }
  return raw;
}

static void checkPublisher() {
  const rst::Field fields[] = {{rst::Type::I32, "l", "tick"}, {rst::Type::I32, "r", "tick"}};
  const rst::Channel channels[] = {{"enc", 50, fields, 2}};
  rst::Publisher<1> pub(channels);
  uint8_t out[122];
  int32_t ticks[] = {100, -100};
  assert(!pub.sample(1, 1000, ticks, sizeof(ticks), out)); // Reject use before begin().
  assert(pub.begin());
  auto desc = unpack(out, pub.descriptor(1, 1000, out));
  assert(desc[9] == 1 && desc[10] == 50 && desc[13] == 'e'); // ID, rate and name agree with the schema.
  assert(desc[2] == uint8_t(rst::checksum(desc.data() + 9, desc.size() - 11)));
  assert(!pub.sample(1, 1000, ticks, 4, out)); // One missing field invalidates the sample.
  assert(!pub.descriptor(2, 1000, out));       // IDs outside the declaration are bounded.
  auto data = unpack(out, pub.sample(1, 1001, ticks, sizeof(ticks), out));
  assert(data[1] == 1 && data[2] == desc[2] && data[3] == 0);
  assert(!memcmp(data.data() + 9, ticks, sizeof(ticks))); // Signed values retain their exact bits.
  data = unpack(out, pub.sample(1, 1002, ticks, sizeof(ticks), out));
  assert(data[3] == 1); // Each admitted sample advances the sequence.
  const rst::Channel bad[] = {{"more-than-fifteen-characters", 20, fields, 2}};
  rst::Publisher<1> invalid(bad);
  assert(!invalid.begin()); // Malformed descriptors never reach the wire.
}

int main(int argc, char **argv) {
  checkPublisher();
  assert(argc == 2);
  std::ifstream input(argv[1]);
  assert(input.good());
  std::string line;
  int count = 0;
  while (std::getline(input, line)) {
    if (line.empty() || line[0] == '#') continue;
    auto a = line.find('|'), b = line.find('|', a + 1);
    auto raw = hex(line.substr(a + 1, b - a - 1)),
         expected = hex(line.substr(b + 1));
    uint8_t out[122];
    // Check framing separately first. For a complete packet, rebuild it below
    // so the expected bytes also verify header layout, checksum and delimiter.
    size_t n = rst::stuff(raw.data(), raw.size(), out);
    assert(std::vector<uint8_t>(out, out + n) == expected);
    if (line.find("cobs_") != 0) {
      const uint32_t time = uint32_t(raw[8]) << 24 | uint32_t(raw[7]) << 16 |
                            raw[6] << 8 | raw[5];
      n = rst::frame(raw[1], raw[2], raw[3] | raw[4] << 8, time, raw.data() + 9,
                     raw.size() - 11, out);
      assert(std::vector<uint8_t>(out, out + n) == expected);
      if (!raw[1])
        assert(uint8_t(rst::checksum(raw.data() + 9, raw.size() - 11)) ==
               raw[2]);
    }
    ++count;
  }
  assert(count >= 4);
}
