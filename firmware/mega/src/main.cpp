#include <Arduino.h>
#include <RilStream.h>

rst::Link link;

void setup() {
  link.begin(Serial3, 115200);  // Serial3 = the ESP8266 on the combined board
  link.addImu(100);
  link.addEncoders(2, 3, 18, 19, 50);
  link.addUltrasonic(15, {22, 23}, {24, 25}, {26, 27});
}

void loop() {
  link.update();  // non-blocking: never use delay() in loop()
}
