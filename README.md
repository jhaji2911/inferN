# inferN

**Ask your own documents from your phone, with no internet and no cloud.** inferN pairs the
devices you already own so they can share local AI models and one library of documents. Your
phone asks, your laptop answers, and nothing leaves your devices.

![A question asked on a Pixel 9, answered by a laptop on the same Wi-Fi](docs/media/phone-asks-laptop.gif)

*Recorded on a laptop running Ollama and a Pixel 9, before the app was simplified, so the screens
now have fewer buttons.*

> **Status: early.** It works for 2–3 devices on one network with the app open. See
> [Limits](#limits).

## What it does

- **Pairs with a six-digit code.** Pairing uses SPAKE2 (RFC 9382), so the code can't be guessed
  offline from network traffic. After that, messages between your devices are encrypted.
- **Shares models.** A laptop shares what it runs in [Ollama](https://ollama.com). A phone can use
  its own small built-in model. A device with no model can still ask.
- **Shares documents.** Add a PDF, Office file, web page, photo or note on one device and it is
  copied to every paired one. Answers cite the passages they used.
- **Keeps to your limit.** Each question can stay on this device, or go to your paired devices.
- **Moves on when a device drops out.** The same question goes to the next device that can answer.
- **Works without a router.** A phone can start an offline hotspot that a Mac joins in one tap.

## Try it (macOS)

You need Rust, Node 20+ and [Ollama](https://ollama.com).

```bash
git clone https://github.com/jhaji2911/inferN.git
cd inferN
./scripts/start-desktop.sh
```

This builds the app, starts Ollama, downloads `qwen3:4b-instruct` if you don't have it (`--no-pull`
to skip) and opens inferN.

**Add your phone.** Build the Android app with `cd app && npm install && npm run tauri android build`
(needs the Android SDK and NDK), then tap your laptop on the **Devices** screen and type the code it
shows. You can pair a second Mac the same way.

**From the terminal, or an AI assistant:**

```bash
curl -s http://127.0.0.1:8080/mesh/infer -H 'Content-Type: application/json' \
  -d '{"prompt":"What do my documents say about the boiler?","privacy":"mesh"}'
```

There is also an MCP server at `http://127.0.0.1:8080/mesh/mcp`.

## How is it different?

- **[Mesh LLM](https://github.com/Mesh-LLM/mesh-llm)** also routes requests between machines. It can
  split models and work beyond one network, which inferN can't.
- **exo, llama.cpp RPC and Petals** split one large model across machines.
- **Ollama with Tailscale and a web UI** reaches your laptop from anywhere, but needs that laptop on.

inferN is for small personal setups: phones are full members, documents are copied to every device,
and it works with no internet at all.

## Limits

- One local network. No access from outside it yet.
- A model is never split across devices.
- Document search matches keywords (BM25), not meaning.
- Ollama is the only model backend on a computer.
- Tested on macOS and a Pixel 9. Windows, Linux and iOS are untested.
- The control API has no login. It answers only on the device itself unless you open it.
- No security audit. Don't rely on it for anything safety-critical.

## Development

```bash
cargo test --workspace
cd app && npm run tauri dev
```

The mesh is in `crates/mesh`, the local server in `crates/server`, and the app (React and Tauri 2)
in `app/`. [`MESH.md`](MESH.md) describes the protocol. *Aetherion* is the internal codename, so it
appears in crate names and the bundle id.

## License

Apache-2.0. See [LICENSE](LICENSE). Built by [EEntropy Systems](https://infern.pune411.workers.dev).
