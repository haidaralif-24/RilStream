#pragma once
#include <Arduino.h>

namespace rst {
struct SonarPins {
  uint8_t trigger, echo;
};
class Link {
 public:
  void begin(HardwareSerial& port, unsigned long baud);
  bool addImu(uint16_t hz);
  bool addEncoders(uint8_t leftA, uint8_t leftB, uint8_t rightA, uint8_t rightB,
                   uint16_t hz);
  bool addUltrasonic(uint16_t hz, SonarPins first, SonarPins second,
                     SonarPins third);
  void update();

 private:
  HardwareSerial* port_ = nullptr;
  uint16_t rates_[4] = {}, seq_[4] = {};
  uint32_t last_[4] = {}, descriptorTime_ = 0;
  uint8_t schema_ = 0, descriptor_ = 1, nextSensor_ = 1;
  bool started_ = false, bootDescriptors_ = true;
  uint8_t tx_[122], txSize_ = 0, txPos_ = 0;
  SonarPins sonar_[3];
  uint16_t ranges_[3] = {0xffff, 0xffff, 0xffff};
  uint32_t triggerTime_ = 0, echoStart_ = 0, captureTime_ = 0;
  uint8_t sonarIndex_ = 2, phase_ = 0;
  bool freshRange_ = false;
  uint8_t describe(uint8_t id, uint8_t* out) const;
  void updateSonar(uint32_t now);
  bool sample(uint8_t id, uint32_t now);
};
}  // namespace rst
