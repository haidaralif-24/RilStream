# RilStream

*In code, RilStream is abbreviated as `rst`: crates `rst-proto` and `rst-host`, C++ namespace `rst`.*

Realtime raw sensor streaming from a moving robot to a laptop, over Wi-Fi, with a Rust host library and a live web dashboard.

The robot describes itself: it announces its sensors, fields, units and rates, and the host (including the dashboard) shows exactly what it is told. Nothing is configured on the laptop.

**Status:** The v0.1 telemetry pipeline is implemented. The fake robot exercises the Rust receiver, dashboard, and CSV logger on one laptop. Both firmware targets compile. Physical sensor readings and wireless performance still need validation on the robot.

## Use the dashboard with your robot

Install the executable once from this checkout, then launch it from any directory:

```sh
cargo install --locked --path rst-host
rilstream-dashboard
```

Open [the dashboard](http://127.0.0.1:8080). Connect the laptop and one robot to the same network. The dashboard listens on UDP 9000 for telemetry and UDP 9001 for discovery. Each robot announces its own channels, field names, scales and units using RilStream v1 descriptors. Those descriptors determine the plots. To use a USB-connected robot, pass its serial device path as the first argument.

## Try it on a laptop

From the RilStream directory, run these commands in separate terminals:

```bash
cargo run --bin rilstream-dashboard
cargo run -p rst-host --example fake_robot
```

Open [the local dashboard](http://127.0.0.1:8080). The simulated encoder channel appears after its next descriptor, within two seconds. Its left and right tick counts change in opposite directions. Stop either process with Ctrl-C.

To log a run, stop the dashboard and start the CSV receiver in its place:

```bash
cargo run -p rst-host --example print > run.csv
```

The logger writes one row per field with robot time in microseconds, channel ID and name, sequence, field name, scaled value, and unit. Both receivers use UDP port 9000 for samples and 9001 for discovery. Each also accepts a serial device path as its first argument after `--` and opens it at 115200 baud.

---

## Why

Mobile robots need to be watched while they move, so a cable is not an option. Existing tools either assume a heavy stack (ROS) or leave framing, loss handling and timestamping to you. RilStream is deliberately small:

- **One line on the robot.** Declare sensors once, call `update()` in `loop()`.
- **Honest timestamps.** Every sample is stamped on the robot at capture, so Wi-Fi jitter does not corrupt your data.
- **Loss is visible, not hidden.** Sequence numbers and CRCs turn dropped or corrupted packets into numbers you can see.
- **Fresh data wins.** Slow consumers drop the oldest samples. Memory never grows without bound.
- **Nothing to configure on the host.** The robot sends a descriptor of its channels, and the dashboard builds itself from it.

## How it works

```
Sensors ─> Mega (RilStream firmware) ─UART─> ESP8266 ═Wi-Fi/UDP═> Host (Rust) ─> web dashboard
           sample, timestamp,            bridge only            decode, stats,    logger, ...
           frame, COBS, CRC                                      buffer
```

1. The firmware samples each sensor at its configured rate and stamps `micros()` at capture.
2. Each sample becomes a small binary frame (header, raw fields, CRC-16), COBS-encoded with `0x00` as the delimiter.
3. The ESP8266 forwards each frame as one UDP datagram. It finds the laptop itself with a broadcast handshake, so no IP address is hardcoded.
4. The Rust host verifies the CRC, tracks sequence gaps, decodes fields using the robot's descriptors, and pushes samples into a bounded buffer.
5. Consumers (the dashboard, a CSV logger, your own code) read from that buffer.

The full wire format, discovery procedure, host behaviour and test vectors are in [`SPEC.md`](SPEC.md).

## Features

- Self-describing channels (descriptors sent at boot and repeated periodically)
- Per-channel loss, CRC error, reorder and jitter statistics
- Live web dashboard: plots built from descriptors, plus a link-health panel
- Transports: UDP over Wi-Fi, USB serial for development, in-memory mock for tests
- `no_std` protocol crate, shared by anything that wants to speak the format
- Golden test vectors checked by both the C++ and Rust implementations
- Deterministic noise, truncation, corruption, and resynchronization tests

## Hardware (reference setup)

| Part | Role |
|---|---|
| Arduino Mega 2560 + ESP8266 (combined board) | Sampling and Wi-Fi |
| MPU6050 | IMU over I2C |
| 3 × HC-SR04 | Ultrasonic distance |
| 2 × JGA12-N20 motors with encoders | Motion and odometry |
| L298N | Motor driver |
| 2S 18650 pack | Power |

A camera with ArUco tags is used separately as ground truth. Aligning robot and camera time is described in `SPEC.md`, section 9.4.

The library is not tied to this hardware. Any source that emits the frames in `SPEC.md` works.

## Repository layout

```
RilStream/
├── SPEC.md
├── README.md
├── rst-proto/         # no_std Rust: frames, COBS, CRC, descriptors
├── rst-host/          # std Rust: transports, discovery, schemas, stats, dashboard
│   ├── src/bin/rilstream-dashboard/  # dashboard executable and embedded UI
│   └── examples/      # fake_robot, print
├── firmware/
│   ├── mega/          # PlatformIO: RilStream firmware library + example sketch
│   └── esp/           # PlatformIO: UART to UDP bridge
└── test-vectors/      # shared golden frames (from SPEC.md section 12)
```

## On the robot

The Mega reference sketch uses Serial3 for the ESP8266. It reads an MPU6050 at I²C address 0x68, counts both edges of encoder pins 2 and 18 using direction pins 3 and 19, and sweeps three ultrasonic sensors on trigger/echo pairs 22/23, 24/25, and 26/27. Check your wiring against `firmware/mega/src/main.cpp`. For a USB-only run, select `Serial` in the sketch or attach a USB-to-serial adapter to the telemetry UART.

The IMU reports acceleration in g and angular velocity in degrees per second. Encoder values are cumulative ticks. Each range sample contains one three-sensor sweep in millimeters, timestamped when the final reading completes. A value of 65535 means that echo timed out. The host learns channel names, units, and scales from the firmware.

## Publish readings from an existing controller

Use `Publisher.h` when the controller already owns the sensor drivers. Declare each channel's fields in payload order and retain the declarations for the publisher's lifetime. The following example describes two signed wheel counts from a little-endian controller.

```cpp
#include <Publisher.h>                         // Header-only v1 encoder.
const rst::Field wheels[] = {
    {rst::Type::I32, "left", "tick"},          // Left signed quadrature count.
    {rst::Type::I32, "right", "tick"}          // Right signed quadrature count.
};
const rst::Channel channels[] = {{"enc", 20, wheels, 2}}; // Nominal rate in Hz.
rst::Publisher<1> publisher(channels);         // Channel 1 is the first declaration.
uint8_t packet[122];                           // Holds the largest delimited v1 frame.
```

Call `publisher.begin()` once the definitions are ready and check its Boolean result. At run start and periodically thereafter, call `publisher.descriptor(1, micros(), packet)`. For each pair of counts, call `publisher.sample(1, capture_us, counts, sizeof(counts), packet)` with an `int32_t counts[2]`. Each call returns the encoded byte count, or zero on failure. Copy the returned bytes before reusing the packet buffer. The publisher timestamps from the supplied capture time and assigns per-channel sequences. Sampling, descriptor replay cadence and transport buffering belong to the calling application.

For an onboard recorder, append each complete encoded frame including its zero delimiter. For a live UDP consumer, send the same bytes up to the delimiter, one datagram per frame. The ISPO mission ESP implements both outputs. Export a downloaded recording with the same CSV schema as the live logger:

```sh
cargo run -p rst-host --example print -- --file run-1.rst > run-1.csv
```

The reader accepts interrupted `.part` files, decodes complete frames and reports sequence loss, rejected frames and an unterminated tail on stderr.

## Development

The workflow is CLI-first.

```bash
# firmware (PlatformIO)
pio run -d firmware/mega -t upload
pio run -d firmware/esp  -t upload
pio device monitor -d firmware/mega -b 115200
pio run -d firmware/mega -t compiledb     # compile_commands.json for clangd

# host (Rust)
cargo test
cargo run --bin rilstream-dashboard
```

**Network notes**

- The ESP8266 is 2.4 GHz only and supports WPA2-PSK, not WPA-Enterprise.
- Use a phone hotspot (with 2.4 GHz or "Maximize Compatibility" enabled) or a dedicated router. School or campus Wi-Fi often isolates clients and will silently break discovery.
- On macOS, allow incoming connections for the host binary when prompted, or UDP packets are blocked.
- Wi-Fi credentials live in `firmware/esp/include/config.h`, which is gitignored. Copy `config.example.h` and fill it in.

## Testing

Run `cargo test --workspace` for the Rust protocol and receiver checks. They cover the shared golden packets, all seven numeric types, malformed frames, loss and reordering, timestamp wrap, buffer eviction, and schema changes. Run `just test-native` to check the Mega packet writer against the same vectors using the local C++ compiler.

## License

To be decided.
