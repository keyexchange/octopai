# Radio Links

**Authors:** [Ash Mozano](https://github.com/amozano) and [Lars Mæhlum](https://github.com/maehluml) · **Version:** `1.1.1` (`[Unreleased]` on `main`) · **License:** [Apache-2.0](../LICENSE)

> **TL;DR**
> - `octopai-link` lets enrolled devices exchange encrypted messages directly, over several links at once. Losing one link moves traffic to another.
> - Tested on loopback UDP, in-memory streams and pseudo-terminals. **No radio hardware has been tested yet**: not LoRa or other serial modems, not Bluetooth LE, and not Wi-Fi between two machines.
> - In `octopai-node` it is off by default. When on, it carries events for the key expressions you choose.
> - Session keys are not post-quantum. There is no protection against jamming or traffic analysis.

---

## 1. What Has Been Tested

| Driver | Tested on | Not yet tested |
|---|---|---|
| UDP to single addresses | Two devices over loopback sockets, on every CI run | Two machines on Wi-Fi or Ethernet |
| UDP multicast | One socket that joins a group and hears itself, where the machine allows it | Real networks. Some access points do not pass multicast on |
| UDP broadcast | Nothing beyond turning it on | Everything else |
| Byte stream (`StreamLink`) | In-memory streams, with noise and reconnection | |
| Serial port | A pseudo-terminal on Linux (via [`serial2-tokio`](https://crates.io/crates/serial2-tokio)) | Any real port or modem, including LoRa and 900 MHz |
| Bluetooth LE (`ble` feature) | It compiles on Linux (using [`btleplug`](https://crates.io/crates/btleplug) and [`bluer`](https://crates.io/crates/bluer)), and starts without an adapter | **Everything that needs an adapter.** Not known to work |

Section 7 has steps for testing the radios by hand. Please report results in an issue.

## 2. Enrolment

A *fleet key* signs a certificate for each device. A certificate holds the device's name, role, public key and expiry, signed with Ed25519 and ML-DSA-65 together. Devices talk only to holders of a valid certificate that they have in their own list.

```bash
# Once, on a machine that stays offline
octopai-cli links fleet-key --out fleet.key --public fleet.json

# On each device. The private key never leaves it
octopai-cli links device-key --out device.key

# Offline again, with the public key that the device printed
octopai-cli links issue --fleet-key fleet.key --name node-1 --role node \
  --device <public key> --days 90 --out node-1.json
```

`links issue` replaces an existing certificate, so you can renew in place. It refuses any other existing file, such as a private key.

### Keeping the lists in step

Each device decides from its own list who is enrolled. There is no automatic distribution. If two devices have different lists, they disagree: a device that was removed on one can still talk to the other, and a relay that lacks a certificate does not forward for that device.

- **Adding or renewing:** copy the new certificate to every device, relays included. A renewed certificate replaces the old one without ending sessions. A device refuses a certificate that expires earlier than the one it has. To shorten a term, remove the device first, then enrol it with the new certificate.
- **Removing:** remove the device on every other device. Removal takes effect at once where it is done. Until the last device has been updated, the removed one can still reach those that have not.
- **Expiry is the backstop.** A device that cannot be reached for an update stops trusting a lost device when the certificate expires. Short expiry times limit the damage; long ones mean less work.
- **Clocks:** expiry uses the wall clock, so a device with a wrong clock may refuse valid certificates or accept expired ones. All other timing uses a monotonic clock and is not affected by corrections.

## 3. Using the Library

```rust
let mut node = Node::new(device_key);
node.enroll(cert, &fleet_public, system_time())?;
let (mesh, mut inbox) = Mesh::start(node, vec![wifi.boxed(), radio.boxed()]);

mesh.send("raider-1", bytes, Priority::Normal).await?;
let arrived = mesh.send_reliable("raider-1", bytes, Priority::Urgent).await?;
let Message { from, payload } = inbox.recv().await?;
```

| Call | Links used | Result |
|---|---|---|
| `send` | The best working link; every link if only a relay can reach the device | `Ok` means it was queued. It may be lost |
| `send_reliable` | Every link, repeated until acknowledged, for 5 seconds by default | `true`: it is in the other application's queue, once. `false`: no acknowledgement came, so it may or may not have arrived |

- The largest message is 4,040 bytes, or 3,514 on a link with 20-byte packets.
- Urgent messages go before normal ones, even in the middle of a large message.
- "Once" holds while both devices run. If the receiver restarts, a repeat may be delivered to the new process.

### Order

Reliable messages are repeated, so an older one can arrive after a newer one. `Inbox::recv_detailed` gives each message's place in the order of sending. For values where only the newest counts, such as a position or a set speed, pass messages through `Latest`, one per kind of value:

```rust
let message = inbox.recv_detailed().await?;
if positions.accept(&message) {
    // newer than every position before it
}
```

### Your own driver

Implement `Link`: a profile, a packet size, `send` and `recv`. Packets may be lost, repeated, reordered or damaged; the layers above deal with that.

## 4. Using It in a Node

```toml
[links]
enabled = true
device_key_file = "/etc/octopai/device.key"
fleet_public_file = "/etc/octopai/fleet.json"
certificates_dir = "/etc/octopai/certificates"  # one *.json per device
key_exprs = ["fleet/**"]                        # events to carry, both ways

[[links.udp]]
name = "wifi"
bind = "0.0.0.0:7400"
targets = ["192.0.2.7:7400"]   # or: multicast = "239.1.2.3"

[[links.serial]]
name = "lora"
path = "/dev/ttyUSB0"
baud = 57600
packet_bytes = 200
bytes_per_second = 100
```

- Events published with `POST /api/v1/mesh/publish` in the default workspace are sent to every enrolled device with the role `node`, if their key expression matches.
- They arrive there as events of type `link` in the default workspace, with the payload `{ "from", "run", "number", "payload" }`. `number` rises with every message the sender sends during one `run`, so a late repeat can be told from a newer value. They are not sent on, so nothing goes in circles.
- The type `mesh` also covers events that the node publishes for WebAssembly runs. The pattern `**` therefore carries those too.
- An event has to fit into one message. Larger ones stay local and are counted as `too_large`.
- Events for a node that cannot be reached are not kept for later.
- A node accepts 600 events per minute from each device. It refuses the rest without telling the sender, and counts them as `refused`.
- The folder of certificates is read every 5 seconds. Deleting a file removes the device. Deleting the node's own certificate stops all its links, and they stay off after a restart. A node needs its own certificate in the folder for its links to work. If that certificate expires or is damaged while the node runs, the links stay up until peers refuse it or the node restarts; `GET /api/v1/links` shows no device name when the node is not enrolled.
- `GET /api/v1/links` shows each device and link: up or down, round-trip time and loss.
- Bluetooth is available in the library only, not in the node.

## 5. How It Works

**Sessions.** Two devices set up a session with the Noise pattern `KK` (X25519, ChaCha20-Poly1305, BLAKE2s). Keys are new for each session and are replaced after an hour or about a million messages. Each message is accepted once, in any order within the last 1,024.

**Checking links.** Each device checks each peer on each link. The link is down after three checks without an answer:

| Profile | Check every | Down after | Reliable repeat every |
|---|---|---|---|
| Fast (UDP) | 1 s | 3 s | 250 ms |
| Slow (serial radios) | 30 s | 90 s | 2 s |

**Relaying.** An enrolled device forwards frames between two other enrolled devices without being able to read them. Each frame is forwarded once, at most 4 times in a row, and at most 50 frames and 32 KiB per second for each sender and receiver. This is flooding, not routing: every relay in reach repeats the frame.

Wire formats are in [PROTOCOLS.md](PROTOCOLS.md#7-radio-link-frames).

## 6. Limits

- **No post-quantum key exchange.** Certificate signatures are hybrid; session keys rest on X25519 alone.
- **No protection against jamming or traffic analysis.** Listeners and relays see device IDs, sizes and timing.
- **No routing** beyond bounded flooding.
- **No change to consensus, the ledger or tasks.** Links carry events only.
- **Forged handshakes cost work.** Answers are limited to 10 per second for each claimed sender and 100 in total. Someone who keeps forging can delay new sessions. Sessions that exist go on, because their renewal travels inside them.
- **Relayed traffic can be stopped by forged frames.** A relay cannot check a message it cannot read. Someone in reach can use up the relay's allowance for two devices with junk in their names. In a test, 60 small frames per second were enough. On a slow link, junk in the names of many devices also fills the relay's queue and delays or displaces what it passes on for others. Frames that have waited too long are dropped: after 30 seconds, or on a slow link after the time it needs for four frames of the largest size (about three minutes at 100 bytes per second). So the queue recovers after the junk stops, but not while it goes on. The same limit can drop real relayed messages if a slow link is asked to carry more than it can. Messages that need no relay do not wait behind it, but they share the radio, and answers to new handshakes do wait in the same queue, so new sessions can be delayed even between direct neighbours.
- **A large message can be spoiled by one forged packet.** Messages that do not fit into one packet are sent in pieces, and a piece is checked only once all have arrived. Someone in reach who copies the sender's packet header can slip in a false piece, and the message is lost. `send_reliable` tries again, but can be spoiled again. Messages that fit into one packet are not affected.
- **A message can be held back.** Someone who controls a link can keep a message and let it through later, once, for as long as its session lasts: up to about 70 minutes. This also means that `false` from `send_reliable` does not rule out a later delivery. For commands that must not act late, put a time or a sequence into the message, or use `Latest`.
- **The hop count is not protected.** Someone in reach can shorten how far a frame travels.
- **An enrolled device that turns hostile** can send what it likes until it is removed on every device.

### Time on air

Slow radios have little room, and many regions limit the share of time a device may send. The library keeps to `bytes_per_second` on average, but it does not know your region's rules. Work the value out from the modem's data rate and the allowed share:

```text
bytes_per_second = data rate in bit/s / 8 x allowed share
```

This leaves out the preamble and headers that the modem adds, so set it lower. Without any messages, two devices each send one check and one answer per interval, 67 bytes each. At 30 seconds that is about 4.5 bytes per second and device, for every peer. Raise `probe_secs` if that is too much, and expect a failed link to be noticed later.

A link needs some room before it works at all. These are results of a **simulation** without packet loss, with checks every 30 seconds, not measurements on radios:

| Devices on one channel | Bytes per second for each | All connected after 200 s |
|---|---|---|
| 2 | 7 | yes |
| 4 | 20 | yes |
| 8 | 100 | yes |

The simulation gives each device its own rate and does not model two devices sending at once, which a real shared channel suffers from. Plan for well over 10 bytes per second for every other device. At 20 bytes per second with 4 devices, urgent messages took 9 to 36 seconds in the simulation; at 40 they took at most 2.

Reliable messages are repeated every 2 seconds on slow links and given up after `reliable_secs`. Raise that for slow links, or messages will be given up before an answer can arrive.

## 7. Testing by Hand

Each test needs two machines, `A` and `B`, with a certificate for both in each one's folder and `key_exprs = ["test/**"]`. For every test:

1. Start both nodes. After a minute, `GET /api/v1/links` on `A` should show `B` as `connected` and the link as `up`, with a round-trip time.
2. Publish on `A`: `{ "key_expr": "test/hello", "payload": 1 }`. It should appear once in `GET /api/v1/mesh/events?key_expr=test/**` on `B`, with type `link`.
3. Do the same from `B` to `A`.
4. Take the link away (radio off or out of range). It should show as down after three checks.
5. Bring it back. It should come up without restarting anything.
6. Note the hardware, settings, distance, round-trip time and loss.

### Wi-Fi

Use `targets` with the other machine's address. Then repeat with `targets = ["<broadcast address>:7400"]`, and with `multicast`.

### LoRa or 900 MHz modem on a serial port

1. Put both modems into transparent mode, with the same channel, address and air data rate. Check with a terminal program that text typed on one side appears on the other.
2. Set `baud` to the serial rate. Set `packet_bytes` at least 10 below the modem's packet size. Set `bytes_per_second` as described above.
3. Set `reliable_secs = 30`, and run the steps above. Allow for checks every 30 seconds.
4. Unplug a modem and plug it back in. The port should be opened again by itself.
5. Add a UDP link, run both, and take each away in turn. Events should keep arriving.

### Bluetooth LE

This needs a small program, since the node does not use Bluetooth. One side must be Linux with BlueZ for the peripheral role.

1. Install `libdbus-1-dev` and `pkg-config`, and build with `--features ble`.
2. On the Linux machine, start a `Mesh` with `ble::Peripheral::start(LinkProfile::fast("ble"))`.
3. On the other machine, use `ble::Central::start(LinkProfile::fast("ble"))`. On macOS, allow Bluetooth for the terminal program.
4. Print `mesh.status()` every second, and call `send_reliable` in both directions with 10 and with 3,000 bytes.
5. Walk out of range until the link shows as down, and come back. It should reconnect.
6. Restart Bluetooth on one side (`sudo systemctl restart bluetooth`). It should reconnect.
