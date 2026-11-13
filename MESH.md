# Aetherion Mesh Protocol (AMP/1)

How devices discover each other and share inference on the local network.

## Goals

- **Discovery never grants trust.** Seeing a device on mDNS only makes it a
  candidate; only a completed pairing makes it trusted.
- **Pairing is out-of-band and resistant to offline guessing.** A one-time
  six-digit code runs SPAKE2 (RFC 9382) so a network attacker cannot recover the
  key, and the responder allows three guesses per code.
- **Shared inference respects privacy.** A request declares how far its data may
  travel (`device` → `mesh` → `cloud`) and the router enforces it, independent of
  whatever routing strategy the caller prefers.
- **The protocol is transport-light.** Pairing is plain HTTP (LAN); after
  pairing, all traffic is a ChaCha20-Poly1305 sealed envelope under a pairwise
  key derived from SPAKE2 — no TLS, no certificates.

## Layers

| Layer | Wire | Contents |
| --- | --- | --- |
| Discovery | mDNS-SD `_aetherion._tcp` | signed descriptor (identity), never capabilities |
| Pairing | HTTP `POST /amp/v1/pair/*` | SPAKE2 + HMAC key confirmation |
| Transport | HTTP `POST /amp/v1/sealed` | AEAD envelope + replay guard |
| Control | HTTP `/mesh/*` (cell) or `/` (node) | state, pairing, inference for the UI |

## Identity

A node's id is the hex of its Ed25519 public key, so identities are
self-certifying. The mDNS advertisement carries a signed `Descriptor`
(`AMP1-DESCRIPTOR | version | id | name | platform`) so a peer can prove the
advertiser holds the key it claims before any pairing.

## Pairing

1. Alice opens a pairing window (`POST /mesh/pairing/open`), which shows a code.
2. Bob enters the code and `POST /amp/v1/pair/start` + `/pair/finish`.
3. SPAKE2 derives a shared key; each side proves it with an HMAC over both
   identities; the responder closes the window after three wrong attempts.
4. The shared key is expanded (HKDF-SHA256) into a per-direction pairwise key,
   stored only on the two devices.

### Discovering the code without typing it

The code is carried out-of-band, so nobody types six digits:

- **Phones advertise** a connectable BLE GATT service while a pairing window is
  open. Its characteristics hold a JSON payload: `{v, node_id, name, addrs, code}`.
  The payload is split into 20-byte chunks (`a1e00100`, `a1e00101`, …) because a
  single ATT read at the default MTU returns only 20 bytes.
- **Desktops scan** with `btleplug`, reassemble the chunks, and start the same
  SPAKE2 flow with the code they read. The code never appears in the UI or the
  logs of the scanning device.
- Pairing still needs an IP path to the phone. When the access point isolates
  clients, forward the node over USB:
  `adb forward tcp:7788 tcp:7777`; the console then tries `127.0.0.1:7788` as a
  fallback address.
- macOS needs `NSBluetoothAlwaysUsageDescription`, which ships in the `.app`
  bundle, so the desktop must run from `Aetherion.app`, not the raw binary.

## Sealed transport

Requests are `Op` values (`ping`, `capabilities`, `generate`). The sender seals
the JSON under ChaCha20-Poly1305 with the derived key, a fresh nonce, a
timestamp, and both ids as associated data. The receiver authenticates before
consulting a replay cache, rejects skewed or replayed envelopes, and replies
sealed and bound to the request nonce.

## Inference routing

`POST /mesh/infer` takes a prompt, optional retrieved context, a model, a
privacy level, and a strategy. The router (pure, unit-tested):

1. keeps only ready providers;
2. rejects anything that violates the privacy level:
   - `device` — only this device's on-device models;
   - `mesh` — this device or paired peers, on-device models only;
   - `cloud` — anything, including cloud-backed providers;
3. rejects peers that are offline or have failed three times in a row;
4. rejects prompts that exceed a known context window;
5. orders survivors by strategy (`local_first` or `most_capable`) and tries them
   in order, failing over on error.

Providers report a `Locality` (`on_device` or `cloud`). The Mac ships Ollama
(on-device) and OpenCode (cloud). The Android app will ship AICore / Gemini Nano
(on-device) through a Tauri plugin.

Every served and requested turn is appended to `data/mesh/mesh-audit.jsonl` with
the prompt's SHA-256 only — the audit trail proves what ran where without
retaining prompt content.

## Ports and addresses

The cell (port 8080) nests the mesh control API under `/mesh`. The mesh peer
protocol listens on port 7777 and advertises that port over mDNS. Android
development reaches the laptop over `adb reverse tcp:8080 tcp:8080`; the mesh
peer port is LAN-routed directly.

## Cryptographic primitives

- Ed25519 (`ed25519-dalek`) for identity and descriptor signatures
- SPAKE2 over the Ed25519 group (`spake2`) for pairing
- HKDF-SHA256 for key derivation
- HMAC-SHA256 for key confirmation
- ChaCha20-Poly1305 (`chacha20poly1305`) for sealed transport
