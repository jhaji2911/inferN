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

### Live updates and shared retrieval

- `POST /mesh/infer/stream` is a Server-Sent Events endpoint. It emits started,
  candidate count, route attempt, token, final outcome, and failure events.
  Ollama streams answer tokens; providers without token streaming (AICore,
  OpenCode) still report their attempt immediately and the final outcome.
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
`/mesh/mcp`), so any agent host — Claude, an IDE, Home Assistant's MCP client,
n8n — can use the mesh without a custom integration. It speaks Streamable
HTTP and answers each POST with plain JSON; it keeps no session, so `GET` is
refused. Tools:

- `ask` — infer through the mesh (most capable eligible model, privacy `mesh`
  unless given; `node_id` or `model` pin it), grounded in the library.
- `search_library`, `list_sources`, `add_note`, `find_limits` — the replicated library; a note
  replicates to every paired device like any other source.
- `mesh_status`, `list_devices`, `list_alerts` — read-only views of the cell.

Equipment actions are not exposed yet. Like the rest of the control API the
endpoint is unauthenticated, so only reachable hosts on the local network can
use it.

## Workflows

A workflow is JSON with typed inputs, ordered steps and an output map, run with
`POST /workflows/{id}/run {inputs, fresh?}`.

- **Steps** — `rules` (first matching rule sets the outputs; no model),
  `retrieve` (passages from the library), `llm` (a JSON Schema the reply must
  satisfy). Any step can carry a `when` condition. `{{path}}` reads an input or
  an earlier step, keeping its type when it is the whole value.
- **Deterministic parts** — inputs are validated and coerced before anything
  runs; rules are data lookups; model calls use temperature 0 and a fixed seed,
  with Ollama constrained decoding (`format`) and a validator that rejects and
  retries any reply that breaks the schema or switches writing system. A reply
  is never returned unless it conforms.
- **Replay** — a run is keyed by a digest of the workflow, the normalised
  inputs and, for workflows that retrieve, the library. A repeated question
  returns the recorded answer (`cached: true`); `fresh: true` generates again.
  Regenerating is usually, not always, byte-identical: the first generation
  after unrelated requests can differ slightly because of the model server's
  prompt cache, so decisions should come from `rules` fields.
- **Where** — built-in workflows ship in the binary; custom ones are stored per
  device (`PUT /workflows/{id}`). Model steps use the most capable model that the
  workflow's `privacy` allows (built-ins: `mesh`), so a phone hands them to a
  desktop model. The audit trail records hashes, not inputs.

Built-ins: `cold-chain-triage`, `equipment-fault-intake`, `document-abstract`.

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
runs it now. Document analysis and workflows therefore run on the most capable
verified model in the mesh, which for a phone is usually a paired desktop.

On Android the app also asks the device for its real token limit
(`getTokenLimit`) instead of assuming one, and sizes the prompt budget from it.

## Starter pack and analysis

`POST /knowledge/seed {pack}` installs written reference documents (cold chain,
refrigeration, irrigation, lockout/tagout, incident reporting, glossary). They
are authored text, not model output. `POST /knowledge/analyse` has the local
model summarise each source (`document-abstract`) into a summary, topics, key
terms and the questions it answers. The result is stored on the source,
replicates with it, adds a summary passage to retrieval, and feeds
`GET /knowledge/domains` (topic map and glossary).

## Watches

A watch is something a device keeps an eye on: a fridge display seen through
a phone camera, or values a sensor posts. Each reading climbs a ladder, and
stops at the first level that is sure:

| Level | What runs | Cost |
|---|---|---|
| 0 Sense | The frame is read on the device (Apple Vision, ML Kit; the vision model if text gives no number). A jump no fridge can make is held as a misread until the next frame agrees. | ~0.3 s |
| 1 Rules | Limits held for N minutes, a fast rise towards the limit, an unreadable display. Normal readings stop here. | 0 ms |
| 2 Local model | The small model on this device judges the recent readings (checked JSON: ok, watch or alert). The rules' facts are stated for it, since small models misread a series. | 3–4 s |
| 3 Escalate | On a breach, or if level 2 says alert, the watch's workflow (cold-chain triage) runs on the most capable device, against the site's procedures. | 7–20 s |
| 4 People | An alert goes to every paired device with sound and haptics, repeats every 5 minutes, and clears everywhere when anyone acknowledges it. | — |

The rules can always overrule the model: a breach escalates even if the
local model is calm. After an acknowledgement the same watch raises no new
alert for 30 minutes. A watch whose readings stop raises its own alert.

Readings come from the Watch screen's camera mode (a frame every N seconds,
read on that device) or `POST /mesh/watches/:id/reading {value, source}`,
which is also how a sensor or plugin feeds one. Routes: `GET/POST
/mesh/watches`, `DELETE /mesh/watches/:id`, `POST /mesh/watches/:id/frame`
(image body), `GET /mesh/watches/alerts`, `POST
/mesh/watches/alerts/:id/ack`. Alerts travel as sealed `Alert` and `AlertAck`
ops, so only paired devices see them.

## Equipment

Equipment is what a node can sense and act on: a robot vacuum, a room's
circuits, a pump on a line. Each device is a manifest:

- **Attributes** are the variables it reports (number, on/off, text, or one of
  a set of options). Each is fed by its driver (`push`), read from a URL on the
  local network every interval (`http`, with a dot path into the JSON and an
  optional bearer token), or by the built-in simulator.
- **Controls** are what it accepts (a toggle, a choice, a number, an action).
  Each goes to its driver's queue (`driver`), to a URL (`http`; `{value}` in
  the body becomes the value as JSON, an empty body sends `{"value": …}`), or
  to the simulator.

Every control carries a permission: **allowed** runs when asked, **ask** waits
in *Waiting for approval* until a person approves or denies it (a manifest's
controls start here), and **blocked** never runs, even when confirmed. Values
are checked against the manifest before anything happens, and every command
and permission change is written to the audit log.

A numeric attribute can feed a watch (Equipment → Watch), so its values climb
the same ladder as a fridge display. A paired node sees each device's
attributes, current values and controls with their permissions in the node's
capabilities, but never its feeds, targets or tokens.

Two simulated modules ship for showing the loop without hardware: a robot
vacuum (drains its battery cleaning room by room, skips the room it is told to
avoid, returns to charge) and room circuits (read-only power per room and the
total load; switch a circuit off by hand to stand in for a power cut).

A driver on any client registers its device and then talks to the node:

| Route | Purpose |
|---|---|
| `GET /mesh/devices` | Devices with their values, and recent commands |
| `GET /mesh/devices/modules` | Built-in modules |
| `POST /mesh/devices` | Register a manifest, `{from_module, name?, zone?}`, or replace one (with `id`) |
| `DELETE /mesh/devices/:id` | Remove a device and the watches it fed |
| `POST /mesh/devices/:id/values` | `{values: {key: value}, source}` from the driver |
| `GET /mesh/devices/:id/commands` | The driver collects its queued commands, once each |
| `POST /mesh/devices/:id/controls/:key` | `{value, confirmed?, by?}`: run a control |
| `POST /mesh/devices/:id/controls/:key/permission` | `{permission}` |
| `POST /mesh/devices/:id/attributes/:key/watch` | `{min?, max?}`: start a watch |
| `POST /mesh/devices/commands/:id/decide` | `{approve, by?}` for a command waiting for a person |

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
