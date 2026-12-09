#include "RilStream.h"

#include <Wire.h>
#include <util/atomic.h>

#include "WireFormat.h"

namespace rst {
namespace {
// Fixed layouts in flash, with the configured channel rate inserted at runtime.
// Each field carries its raw type, scale, name and physical unit.
struct FieldDef {
  uint8_t type;
  float scale;
  char name[4], unit[6];
};
// At the ranges selected in addImu(), a raw acceleration of 16384 means 1 g.
// The Mega sends that integer. The laptop applies the scale declared here.
const FieldDef imu[] PROGMEM = {
    {4, 1.f / 16384, "ax", "g"},   {4, 1.f / 16384, "ay", "g"},
    {4, 1.f / 16384, "az", "g"},   {4, 1.f / 131, "gx", "deg/s"},
    {4, 1.f / 131, "gy", "deg/s"}, {4, 1.f / 131, "gz", "deg/s"}};
const FieldDef enc[] PROGMEM = {{6, 1, "l", "tick"}, {6, 1, "r", "tick"}};
const FieldDef range[] PROGMEM = {
    {3, 1, "a", "mm"}, {3, 1, "b", "mm"}, {3, 1, "c", "mm"}};
uint8_t* putString(uint8_t* p, const char* text) {
  uint8_t n = strlen(text);
  *p++ = n;
  memcpy(p, text, n);
  return p + n;
}
// One Link owns both interrupt-driven encoders on the reference board.
volatile uint32_t ticks[2] = {};
uint8_t pinsA[2], pinsB[2];
void edge(uint8_t i) {
  // On either edge of A, the level of B tells us the wheel's direction.
  // Unsigned arithmetic wraps in both directions. The schema declares the
  // transmitted bit pattern as a signed count, so one reverse tick reads as -1.
  ticks[i] += digitalRead(pinsA[i]) == digitalRead(pinsB[i]) ? 1 : -1;
}
void leftEdge() { edge(0); }
void rightEdge() { edge(1); }
}  // namespace

void Link::begin(HardwareSerial& port, unsigned long baud) {
  port_ = &port;
  port.begin(baud);
}
bool Link::addImu(uint16_t hz) {
  if (!hz || started_) return false;
  Wire.begin();
  Wire.setWireTimeout(2500, true);
  // Reset range configuration to +/-2 g and +/-250 degrees/s.
  const uint8_t registers[] = {0x6b, 0x1b, 0x1c};
  for (auto reg : registers) {
    Wire.beginTransmission(0x68);
    Wire.write(reg);
    Wire.write(0);
    if (Wire.endTransmission() != 0) return false;
  }
  rates_[1] = hz;
  return true;
}
bool Link::addEncoders(uint8_t la, uint8_t lb, uint8_t ra, uint8_t rb,
                       uint16_t hz) {
  if (!hz || started_ || digitalPinToInterrupt(la) == NOT_AN_INTERRUPT ||
      digitalPinToInterrupt(ra) == NOT_AN_INTERRUPT)
    return false;
  pinsA[0] = la;
  pinsA[1] = ra;
  pinsB[0] = lb;
  pinsB[1] = rb;
  for (uint8_t i = 0; i < 2; ++i) {
    pinMode(pinsA[i], INPUT_PULLUP);
    pinMode(pinsB[i], INPUT_PULLUP);
  }
  attachInterrupt(digitalPinToInterrupt(la), leftEdge, CHANGE);
  attachInterrupt(digitalPinToInterrupt(ra), rightEdge, CHANGE);
  rates_[2] = hz;
  return true;
}
bool Link::addUltrasonic(uint16_t hz, SonarPins a, SonarPins b, SonarPins c) {
  if (!hz || hz > 16 || started_) return false;
  sonar_[0] = a;
  sonar_[1] = b;
  sonar_[2] = c;
  for (auto p : sonar_) {
    pinMode(p.trigger, OUTPUT);
    digitalWrite(p.trigger, LOW);
    pinMode(p.echo, INPUT);
  }
  rates_[3] = hz;
  return true;
}
uint8_t Link::describe(uint8_t id, uint8_t* out) const {
  const FieldDef* fields = id == 1 ? imu : id == 2 ? enc : range;
  uint8_t count = id == 1 ? 6 : id == 2 ? 2 : 3;
  out[0] = id;
  put16(out + 1, rates_[id]);
  uint8_t* p = putString(out + 3, id == 1 ? "imu" : id == 2 ? "enc" : "range");
  *p++ = count;
  for (uint8_t i = 0; i < count; ++i) {
    FieldDef field;
    memcpy_P(&field, fields + i, sizeof(field));
    *p++ = field.type;
    memcpy(p, &field.scale, 4);
    p += 4;
    p = putString(p, field.name);
    p = putString(p, field.unit);
  }
  return p - out;
}
void Link::updateSonar(uint32_t now) {
  // Spread one sweep over its requested period. No waiting for an echo.
  // hz counts complete three-sensor sweeps. Each sensor gets one time slot.
  // Phases 0 to 3 are idle, trigger high, waiting for rise, and waiting for fall.
  uint32_t interval = 1000000UL / (3UL * rates_[3]);
  if (phase_ == 0) {
    if (now - triggerTime_ < interval) return;
    sonarIndex_ = (sonarIndex_ + 1) % 3;
    triggerTime_ = now;
    digitalWrite(sonar_[sonarIndex_].trigger, HIGH);
    phase_ = 1;
  } else if (phase_ == 1 && now - triggerTime_ >= 10) {
    digitalWrite(sonar_[sonarIndex_].trigger, LOW);
    phase_ = 2;
  } else if (phase_ >= 2) {
    bool high = digitalRead(sonar_[sonarIndex_].echo);
    if (now - triggerTime_ >= interval) {
      // No complete echo in this slot. 65535 marks a missing measurement.
      ranges_[sonarIndex_] = 0xffff;
    } else if (phase_ == 2 && high) {
      echoStart_ = now;
      phase_ = 3;
      return;
    } else if (phase_ == 3 && !high) {
      // Echo width is round-trip time in microseconds. Sound travels about
      // 0.343 mm per microsecond, so halve that distance for one-way range.
      ranges_[sonarIndex_] = (now - echoStart_) * 343UL / 2000;
    } else
      return;
    phase_ = 0;
    if (sonarIndex_ == 2) {
      captureTime_ = now;
      freshRange_ = true;
    }
  }
}
bool Link::sample(uint8_t id, uint32_t now) {
  uint8_t payload[12], n;
  if (id == 1) {
    // Keep I2C transactions out of the sonar pulse and echo sampling window.
    if (phase_) return false;
    Wire.beginTransmission(0x68);
    Wire.write(0x3b);
    if (Wire.endTransmission(false) || Wire.requestFrom(0x68, 14) != 14)
      return false;
    uint8_t p = 0;
    // The MPU6050 returns acceleration XYZ, temperature, then gyro XYZ.
    // Skip temperature at index 3 and send each 16-bit value low byte first.
    for (uint8_t i = 0; i < 7; ++i) {
      uint8_t high = Wire.read(), low = Wire.read();
      if (i != 3) {
        payload[p++] = low;
        payload[p++] = high;
      }
    }
    n = 12;
  } else if (id == 2) {
    uint32_t left, right;
    // The 8-bit Mega reads a 32-bit count in pieces. Pause encoder interrupts
    // for the snapshot so a wheel edge cannot change a count halfway through.
    ATOMIC_BLOCK(ATOMIC_RESTORESTATE) {
      left = ticks[0];
      right = ticks[1];
    }
    put32(payload, left);
    put32(payload + 4, right);
    n = 8;
  } else {
    if (!freshRange_) return false;
    for (uint8_t i = 0; i < 3; ++i) put16(payload + 2 * i, ranges_[i]);
    n = 6;
    // All three distances share the time the last sensor finished its slot.
    now = captureTime_;
    freshRange_ = false;
  }
  txSize_ = frame(id, schema_, seq_[id]++, now, payload, n, tx_);
  return true;
}
void Link::update() {
  if (!port_) return;
  uint32_t now = micros();
  if (rates_[3]) updateSonar(now);
  if (txPos_ < txSize_) {
    uint8_t room = port_->availableForWrite(), remaining = txSize_ - txPos_;
    txPos_ += port_->write(tx_ + txPos_, min(room, remaining));
    if (txPos_ < txSize_) return;
  }
  txPos_ = txSize_ = 0;
  uint8_t body[109];
  if (!started_) {
    // Fold the enabled descriptors into one CRC in channel order. Its low byte
    // identifies this layout in every frame, including later data frames.
    uint16_t crc = 0xffff;
    for (uint8_t id = 1; id <= 3; ++id)
      if (rates_[id]) crc = checksum(body, describe(id, body), crc);
    schema_ = crc;
    started_ = true;
  }
  // Announce every enabled channel at boot. Then repeat one description every
  // two seconds so a laptop joining mid-run can learn the layout.
  if (bootDescriptors_ || now - descriptorTime_ >= 2000000UL) {
    while (descriptor_ <= 3 && !rates_[descriptor_]) ++descriptor_;
    if (descriptor_ <= 3) {
      uint8_t n = describe(descriptor_++, body);
      txSize_ = frame(0, schema_, seq_[0]++, now, body, n, tx_);
      while (descriptor_ <= 3 && !rates_[descriptor_]) ++descriptor_;
      if (descriptor_ > 3) {
        descriptor_ = 1;
        bootDescriptors_ = false;
      }
      descriptorTime_ = now;
      return;
    }
    bootDescriptors_ = false;
    descriptorTime_ = now;
  }
  // Rotate the starting channel after each attempt. A busy sensor can yield
  // its turn while another sensor has a reading ready.
  for (uint8_t i = 0; i < 3; ++i) {
    uint8_t id = nextSensor_;
    nextSensor_ = id % 3 + 1;
    if (!rates_[id] || (id != 3 && now - last_[id] < 1000000UL / rates_[id]))
      continue;
    if (sample(id, now)) {
      last_[id] = now;
      return;
    }
  }
}
}  // namespace rst
