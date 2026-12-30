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
| Discovery | mDNS-SD `_aetherion._tcp`, and a UDP broadcast hello on port 7777 | signed descriptor (identity), never capabilities |
| Pairing | HTTP `POST /amp/v1/pair/*` | SPAKE2 + HMAC key confirmation |
| Transport | HTTP `POST /amp/v1/sealed` | AEAD envelope + replay guard |
| Control | HTTP `/mesh/*` (cell) or `/` (node) | state, pairing, inference for the UI |

## Identity

A node's id is the hex of its Ed25519 public key, so identities are
self-certifying. The mDNS advertisement carries a signed `Descriptor`
(`AMP1-DESCRIPTOR | version | id | name | platform`) so a peer can prove the
advertiser holds the key it claims before any pairing.

## Being found

Some networks and phones drop packets to the mDNS group while ordinary broadcast
gets through. So every node also broadcasts a small JSON hello (`amp`, `id`,
`name`, `port`) to UDP port 7777: three times in the first seconds, then every
ten. A node that hears one answers the sender directly, so one working direction
is enough for both to see each other (`beacon.rs`).

A hello is only a hint. The address is the packet's source, which must be on a
local network, and the device is listed only after it returns a descriptor
signed by the id it claimed. Like mDNS, a hello shows the device's name and id to
everyone on the network.

mDNS reports a device once, not each time it is seen. A device that has been
silent for 45 seconds is asked for its descriptor, and leaves the list only if it
no longer answers.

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

Providers report a `Locality` (`on_device` or `cloud`). inferN ships only
on-device ones: Ollama on a computer and AICore / Gemini Nano on Android. The
`cloud` level exists in the protocol but no cloud provider is included.

Every served and requested turn is appended to `data/mesh/mesh-audit.jsonl` with
the prompt's SHA-256 only — the audit trail proves what ran where without
retaining prompt content.

### Live updates and shared retrieval

- `POST /mesh/infer/stream` is a Server-Sent Events endpoint. It emits started,
  candidate count, route attempt, token, final outcome, and failure events.
  Ollama streams answer tokens; providers without token streaming (AICore) still report their attempt immediately and the final outcome.
- `GET /mesh/events` streams mesh topology changes (pairing, peers online or
  offline, discovery). Clients keep a polling fallback.
- Requests carry `reasoning: false` by default. The cell's default Ollama model
  is `qwen3:4b-instruct`. Plain `qwen3:4b` is the thinking-only build: it ignores
  `think: false` and reasons for hundreds of tokens before every answer (about
  10 s versus 1 s for the same question on an M-series Mac). The provider
  prefers instruct builds for direct answers and only picks a thinking build
  when a request sets `reasoning: true`. Models are loaded at start-up and kept
  in memory for 30 minutes.
- `POST /mesh/infer` and `/mesh/infer/stream` retrieve passages from the node's
  source library by default (`retrieve: false` turns it off; `query` sets what
  to search for when the prompt carries a whole conversation). The stream emits
  the retrieved passages as a `context` update before routing.

## Accessories

A watch is not a node: it has no keys and runs no models. Its app sends requests to the control API of
the phone it is linked to (`POST /infer`, with `strategy: {"specific": id}` to pick a device), so they
follow the same privacy and routing rules as the phone's own.

It also introduces itself with `POST /accessories {id, name, kind}`. The node keeps the last eight in
memory and includes them in its `capabilities` reply, so paired devices can show the watch and which
device it goes through. This is display only and grants nothing.

A `capabilities` reply also carries the device's current name and platform. Peers store both, so a
renamed device shows its new name without pairing again.

## Source library

The library is a replicated store, not a hosted database: every node keeps a
full copy under `<data>/mesh/knowledge/` (one JSON file per source), so
retrieval works offline, on the phone, and with any provider.

- **Ingestion** — `POST /knowledge/upload` (multipart, any number of files),
  `/knowledge/url`, `/knowledge/note`. Text is extracted from PDF, DOCX, PPTX,
  XLSX, ODT/ODS/ODP, EPUB, RTF, HTML/XML and any UTF-8/UTF-16 text file. Media
  files are refused with a reason. The phone's node serves the same routes at
  `http://127.0.0.1:7777/knowledge`; the cell serves them at `/knowledge` and
  `/mesh/knowledge`.
- **Identity** — a source id is the hash of its kind and origin (file path,
  URL, or note title), so ingesting the same file on two devices updates one
  source instead of creating two.
- **Replication** — each `capabilities` reply carries a digest of the library.
  When digests differ, a node sends `knowledge_manifest` (id, version,
  tombstone per source) and pulls what is newer with `knowledge_fetch`, in
  batches of about 2 MB. A local change also sends `knowledge_notify` so peers
  pull immediately. Conflicts resolve last-writer-wins on `updated_at`;
  deletions replicate as tombstones. All of it travels in sealed envelopes, so
  only paired devices can read or change the library.
- **Retrieval** — BM25 over ~1,200-character passages with a cached index. The
  score is the share of the question's term weight a passage covers.
- `GET /knowledge` lists sources, statistics, and whether each paired device is
  in sync; `POST /knowledge/sync` pulls now; `DELETE /knowledge/{id}` removes a
  source everywhere.

### Tap to connect

A device that sees another on the network can ask it to show a pairing code
instead of the user opening a window there first:

1. `POST /amp/v1/pair/request` (body: the asker's signed descriptor). The
   receiver verifies the signature, opens its pairing window if it is closed,
   records who asked, and shows the code on its own screen. The code never
   travels back to the asker. One request is accepted every 4 seconds, so a
   neighbour cannot hold the window open.
2. The user types the code on the asking device, which runs the normal SPAKE2
   flow. Wrong codes use up the same three attempts.

The control API exposes this as `POST /pairing/request {addrs}`, and a snapshot
lists the waiting `pair_requests` so every screen can show "X wants to connect".

## MCP for agent hosts

Every node serves a Model Context Protocol server at `/mcp` (the cell at
`/mesh/mcp`), so any agent host — Claude, an IDE — can use the mesh without a custom integration. It speaks Streamable
HTTP and answers each POST with plain JSON; it keeps no session, so `GET` is
refused. Tools:

- `ask` — infer through the mesh (most capable eligible model, privacy `mesh`
  unless given; `node_id` or `model` pin it), grounded in the library.
- `search_library`, `list_sources`, `add_note` — the replicated library; a note
  replicates to every paired device like any other source.
- `mesh_status` — this node, its paired devices and their models.

Like the rest of the control API the endpoint has no login, so it answers only
on the device itself.

## Text recognition and photo vision

Nothing is downloaded for these. `aetherion-ocr` (`tools/ocr/ocr.swift`) wraps
the macOS Vision framework and reads images and scanned PDFs offline;
`scripts/start-desktop.sh` builds it. On Android the app bundles ML Kit's text
recogniser (images only) and, when the phone's Gemini Nano has passed a
self-test, uses it to describe photos and as a fallback reader. An Ollama model
that is already installed is used if present (`AETHERION_OCR_MODEL`,
`AETHERION_VISION_MODEL`). `capabilities.ocr` and `capabilities.vision`
advertise what a node can do, and a node with neither sends the file to a paired
one over the sealed channel (`ocr` and `describe` ops, 5 MB limit).

`POST /knowledge/upload?describe=true` stores a photo as a `photo` source: the
description, then any text read from it. The image itself is not kept.

## Model capability checks

A model is not trusted with a JSON schema because it claims to be capable.
`ProviderInfo.features` lists what it has shown: Ollama declares `structured`
(constrained decoding); any other model, such as the phone's Gemini Nano, must
pass a probe. The probe asks it to read a short fault report and answer in JSON
that matches a schema and counts the torn seals correctly (3 tries). The result
is in `me.checks`, the model gains `structured` (or a `failed the JSON check`
constraint, visible to peers), and the router refuses any request with a
`format` to a provider without `structured`. Models that could not be asked
(busy, backgrounded) are retried after two minutes. `POST /providers/verify`
runs it now.

On Android the app also asks the device for its real token limit
(`getTokenLimit`) instead of assuming one, and sizes the prompt budget from it.

## Offline hotspot

With no router at all, the phone makes the network. **Devices → Start offline
hotspot** starts an Android local-only hotspot: a Wi-Fi network with no
internet behind it, with a name and password Android generates fresh each time.
The phone keeps its normal Wi-Fi too, if it had any.

The hotspot's name and password travel in the Bluetooth packet the phone
already advertises (`v: 2`, field `hotspot`), with the hotspot address listed
first. On the Mac:

- a device that is not paired yet shows **Offline hotspot · tap to connect**.
  Connect joins the hotspot, then pairs with the code from the same packet;
- a paired device that is offline shows **Offline hotspot nearby · tap to
  join**. Joining moves the Mac onto the hotspot and gives the node the new
  address (`POST /mesh/peers/addrs`). No new pairing is needed.

The Mac joins with `networksetup` and has no internet over Wi-Fi while it is on
the hotspot. **Leave hotspot** (and quitting the app) forgets the network and
turns Wi-Fi off and on, so macOS rejoins its usual network.

Security: the Bluetooth packet is readable by anyone nearby, so knowing the
hotspot password gives network access only. Mesh traffic over the hotspot is
sealed with the pairing keys, as on any network, and a device that is not
paired is refused. An address from Bluetooth is only a hint: a wrong one fails,
it cannot impersonate a peer. The pairing code in the same packet is the
weaker part: someone within Bluetooth range during the two-minute window could
read it and pair first.

Android can refuse a hotspot to an app in the background, so start it with
inferN open (a locked screen with inferN on top worked on a Pixel 9). On other
desktops, join the hotspot from the system Wi-Fi menu; the node finds the phone
at its address as usual.

## Ports and addresses

The cell (port 8080) nests the mesh control API under `/mesh`. The mesh peer
protocol listens on port 7777 and advertises that port over mDNS. Control routes
on either port answer only to the device itself (`local_only.rs`); other
devices reach only `/amp/v1/*`. Android
development reaches the laptop over `adb reverse tcp:8080 tcp:8080`; the mesh
peer port is LAN-routed directly.

## Cryptographic primitives

- Ed25519 (`ed25519-dalek`) for identity and descriptor signatures
- SPAKE2 over the Ed25519 group (`spake2`) for pairing
- HKDF-SHA256 for key derivation
- HMAC-SHA256 for key confirmation
- ChaCha20-Poly1305 (`chacha20poly1305`) for sealed transport
