# Aetherion — network protocol

How endpoints talk to the cell over the LAN. This is the contract the Rust
`aetherion-client` and the Android app both implement.

## Transport

Plain HTTP for the proof. Production moves to mutual TLS (the README stack is
MQTT/NATS over mTLS); the endpoints and message shapes stay the same.

## Endpoints

| Method | Path | Body | Returns |
| --- | --- | --- | --- |
| GET | `/health` | — | `200 {"status":"ok"}` |
| GET | `/inference/health` | — | `200` OpenCode CLI availability; loopback only |
| POST | `/inference` | `{"prompt":"...","context":[{"title":"...","body":"...","score":0.8}]}` | `200 {"provider":"opencode","text":"..."}`; loopback only |
| POST | `/ingest` | `SignedEvent` (JSON) | `200` `Decision` (JSON), or `400` on malformed body |
| GET | `/audit` | — | `200` newline-delimited JSON audit entries |
| POST | `/enroll` | `Device` (JSON) | `200 {"status":"enrolled"}` or `400` |
| POST | `/revoke` | `{"device_id":"..."}` | `200 {"status":"revoked"}` or `400` |
| GET | `/devices` | — | `200` array of `Device` |

## Device enrollment & authorization

A signature only proves the sender holds a key — it does not prove the device is
**authorized**. The cell keeps a device allowlist (`data/devices.json`) that binds
a public key to an identity and permissions:

```json
{
  "device_id": "pixel-9",
  "public_key": "<hex>",
  "zones": ["cold-room-a"],
  "kinds": [],
  "status": "Active"
}
```

An event is accepted only when **all** hold:

1. signature verifies against the embedded public key;
2. the key is enrolled in the registry;
3. the device is `Active` (not `Revoked`);
4. the event's `device_id` matches the identity bound to that key;
5. the observation's `zone` and `kind` are permitted (empty list = any).

Failures return `200` with `kind: "Reject"` and a reason in `summary`
(`unknown device`, `device revoked`, `identity mismatch`, `zone not permitted`,
`kind not permitted`). Enrollment and revocation are **operator actions** — a
device never enrolls itself.

The registry and the audit log persist to disk (`data/`), so authorization and
the audit trail survive a restart.

## App inference

The desktop and Android Console use `/inference`; the cell invokes `opencode run`
with the project-local `aetherion-inference` agent, whose permissions deny tools.
The app retrieves procedure excerpts locally and sends only the question plus
those excerpts. The route intentionally accepts loopback traffic only in this
beta. For Android over USB, use `adb reverse tcp:8080 tcp:8080`; do not expose
this unauthenticated route to a LAN. The server discovers `opencode` on `PATH`
or accepts an explicit binary path via `AETHERION_OPENCODE_BIN`. Optional model
override: `AETHERION_OPENCODE_MODEL=provider/model`.

**Operator enrollment flow:**

```bash
# the phone/endpoint shows its public key; the operator enrolls it once
curl -X POST http://<host>:8080/enroll -H 'Content-Type: application/json' \
  -d '{"device_id":"pixel-9","public_key":"<hex>","zones":["cold-room-a"],"kinds":[],"status":"Active"}'
```

## Message shapes

`SignedEvent` (the ingest body):

```json
{
  "observation": {
    "device_id": "sensor-01",
    "timestamp_unix_ms": 1,
    "zone": "cold-room-a",
    "kind": "temperature",
    "value": 4.5,
    "confidence": 0.9,
    "privacy": "Sensitive",
    "model_version": "thermo-v1"
  },
  "public_key": "ea4a6c63…",   // hex, 32 bytes
  "signature": "3c5a122a…"     // hex, 64 bytes, over the canonical message
}
```

`Decision` (the ingest response): `kind` is `Recommend("action")`, `Escalate`,
`Abstain`, or `Reject`, plus `summary`, `confidence`, `citations`, `model`.

A well-formed event with an invalid signature returns `200` with
`kind: "Reject"` — the cell never raises an error for a bad signature.

## Signing contract (canonical message)

The signature covers a **canonical message**, not the JSON. Any language must
produce these exact bytes to sign/verify:

```text
device_id
timestamp_unix_ms
zone
kind
value
confidence
privacy
model_version
```

Eight fields joined by `\n`, no trailing newline. `value` and `confidence` are
formatted shortest-round-trip: Rust `ryu` and Java/Kotlin `Double.toString` agree
on the ordinary sensor values used here (e.g. `4.5`, `0.9`, `4.0`).

## Test vector

For the observation `device_id="sensor-01"`, `timestamp_unix_ms=1`,
`zone="cold-room-a"`, `kind="temperature"`, `value=4.5`, `confidence=0.9`,
`privacy="Sensitive"`, `model_version="thermo-v1"`, signed with seed
`[7u8; 32]`:

```
canonical:  sensor-01\n1\ncold-room-a\ntemperature\n4.5\n0.9\nSensitive\nthermo-v1
public_key: ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c
signature:  3c5a122af96067b30c20ed3bffe5e5b9f5e85929e864027984dd43d1bc1441ad21b97f97d79213bec97d2ca6783b1fb551ecf99965026f5eb7bb7597d623d402
```

Regenerate with `cargo run -p aetherion-event --example vector`.

## Run and test

```bash
# laptop: run the cell server. It listens on 127.0.0.1:8080; set
# AETHERION_ADDR=0.0.0.0:8080 to accept events from the LAN (no login).
cargo run -p aetherion-server

# laptop: reference client
cargo run -p aetherion-client -- http://127.0.0.1:8080 4.5

# anywhere on the LAN (e.g. a phone's terminal), same signed event:
curl -X POST http://<laptop-ip>:8080/ingest -H 'Content-Type: application/json' -d '<signed event>'
```

## Android client

`android/` is a complete Android Studio project (Kotlin, min SDK 33 for
Ed25519). Open it, set the server URL to the laptop's LAN IP, and run on the
phone. The phone signs the canonical message and POSTs to `/ingest`; the cell
verifies and returns the `Decision`.
