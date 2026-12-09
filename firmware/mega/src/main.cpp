#include <Arduino.h>
#include <RilStream.h>

rst::Link link;

// Arduino calls setup once. The three registrations below define the channels
// that the laptop will discover. Rates are requested samples per second.
void setup() {
  link.begin(Serial3, 115200);  // Serial3 = the ESP8266 on the combined board
  link.addImu(100);
  link.addEncoders(2, 3, 18, 19, 50);
  link.addUltrasonic(15, {22, 23}, {24, 25}, {26, 27});
}

// Arduino repeats this function. Each pass gives the link a chance to observe
// an echo edge, capture a due reading, or send more of a pending frame.
void loop() {
  link.update();  // non-blocking: never use delay() in loop()
}
