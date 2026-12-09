// Native conformance test for the exact packet writer compiled into the Mega.
#include <cassert>
#include <fstream>
#include <sstream>
#include <string>
#include <vector>

#include "WireFormat.h"

static std::vector<uint8_t> hex(const std::string& s) {
  std::vector<uint8_t> out;
  std::istringstream input(s);
  unsigned v;
  while (input >> std::hex >> v) out.push_back(v);
  return out;
}

int main(int argc, char** argv) {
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
