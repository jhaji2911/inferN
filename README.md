# inferN

**One mesh of AI across every device you own.** inferN joins laptops, phones, tablets and
workstations into a mesh of equal LLM nodes. Each device brings the model it has (or none), the
best node answers each question, and when a device drops out the mesh routes around it. No
cluster to build, no server to trust, no cloud required.

![A freezer watch on a laptop escalating to an alert on a paired Pixel 9](docs/media/watch-alert.gif)

*Live: a laptop running Ollama and a Pixel 9 on the same Wi-Fi. Nothing simulated.*

> **Status: early.** It works well for 2–3 devices on one network with the app open. Discovery
> beyond the LAN, large libraries and long-running node churn are not done yet. See
> [Limits](#limits).

## How it works

1. **Join with a six-digit code.** Open the app on two devices and pair them. Pairing runs
   SPAKE2 (RFC 9382), so the code can't be brute-forced off the network. Phones can also pair
   over Bluetooth with nothing typed. After pairing, every message is sealed with
   ChaCha20-Poly1305 under a key only those two devices hold.
2. **Bring whatever model you have.** A laptop with Ollama serves its models (found
   automatically). A Pixel serves its own on-device model. A device with no model can still ask
   the mesh.
3. **The best node answers.** Each request names how far its data may travel: `device`, `mesh`
   or `cloud`. The router enforces that first, then picks the most suitable provider that is
   online, ready and big enough for the prompt.
4. **It heals itself.** If a node fails, the same request moves to the next candidate. After 3
   failures in a row a peer is skipped until it recovers.
5. **Context travels with the question.** A source library (PDFs, Office files, web pages,
   notes) is replicated to every paired device, so answers cite sources on whichever node
   serves them.

**How is this different from exo, llama.cpp RPC or Petals?** Those pool hardware to run one
model that is too big for a single machine. inferN routes whole requests to whichever device
should answer, under per-request privacy rules, and shares what the devices know and sense,
not only their compute. [Mesh LLM](https://github.com/Mesh-LLM/mesh-llm) also routes whole
requests between machines, can split models, and works beyond one network, which inferN can't
yet; inferN's focus is phones as nodes, a privacy limit on each request, and a library every
device shares. *Exo pools compute; inferN pools senses, knowledge and judgement.*

## What you can do with it

- **Ask the mesh** from any device and see the route each answer took, with a confidence score
  for how well it is grounded in your sources.
- **Watches** keep an eye on a number (a fridge display read through a phone camera, or a
  sensor posting readings). Each reading climbs a ladder: rules first, then the small model on
  the device, then a stronger device with the matching procedure, and finally an alert with
  sound and haptics on every paired device until someone taps "I'm on it".
- **Workflows** turn fixed inputs into fixed outputs: rules decide, the model only fills text
  inside a JSON schema.
- **Equipment** describes what a node can sense and control. Every control is allowed, needs a
  person's approval, or is blocked, and every command is audited.
- **Plug into other tools.** An MCP server lets Claude, an IDE or Home Assistant ask the mesh
  and search the library. Signed webhooks (HMAC-SHA256, retried until delivered) send events
  to n8n, Node-RED or Zapier. See [`docs/integrations`](docs/integrations).
- **No router needed.** A phone can start an offline hotspot, and a Mac joins it over
  Bluetooth in one tap.

## Quick start (macOS)

You need Rust, Node 20+ and, for a local model, [Ollama](https://ollama.com).

```bash
git clone https://github.com/jhaji2911/inferN.git
cd inferN
./scripts/start-desktop.sh
```

The script builds the app, starts Ollama if it is installed, pulls `qwen3:4b-instruct` if you
don't have it (`--no-pull` to skip), starts the cell and opens the desktop app. `--help` lists
the options. Once it is open, the **Server** switch in the header starts and stops everything.

Ask from the terminal:

```bash
curl -sN -X POST http://127.0.0.1:8080/mesh/infer/stream \
  -H 'Content-Type: application/json' \
  -d '{"prompt":"What is a mesh network?","privacy":"mesh","strategy":"local_first"}'
```

**Add a second device.** Run the same on another Mac, or build the Android app
(`cd app && npm run tauri android build`; needs the Android SDK), then pair from the Devices
screen. There are no prebuilt downloads yet.

### Development

```bash
cargo test --workspace         # 120 tests: pairing, sealing, routing and privacy rules, sync, watches, workflows
cargo run -p aetherion-server
cd app && npm run dev          # browser console
cd app && npm run tauri dev    # desktop console
```

`app/` is one React + TypeScript interface wrapped by Tauri 2 for desktop and Android. The
Rust workspace lives under `crates/`; the mesh itself is `crates/mesh`.

*Aetherion* is the internal codename, so you'll see it in crate names, the bundle id and the
mDNS service type (`_aetherion._tcp`).

## Limits

- Discovery is mDNS on one local network. No NAT traversal or relay yet.
- Requests are routed whole; a model is never split across devices.
- Retrieval is keyword-based (BM25), not embeddings.
- Ollama is the only desktop model backend. Phones use their built-in on-device model.
- Tested on macOS and a Pixel 9. Windows, Linux and iOS are untested.
- The control API has no login. It answers only on the device itself unless you open it.
- Not audited. Don't rely on it for anything safety-critical.

## Docs

- [`MESH.md`](MESH.md): the mesh protocol (discovery, pairing, transport, replication, watches)
- [`PROTOCOL.md`](PROTOCOL.md): the signed event contract
- [`docs/DESIGN.md`](docs/DESIGN.md): the original design notes and architecture

## License

Apache-2.0. See [LICENSE](LICENSE).

---

Built by [EEntropy Systems](https://infern.pune411.workers.dev).
