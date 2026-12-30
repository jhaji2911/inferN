# inferN

**Ask your own documents from your phone, with no internet and no cloud.** inferN pairs the
devices you already own so they can share local AI models and one library of documents. Your
phone asks, your laptop answers, and your documents and questions stay on your devices.

[![inferN on a Mac, a Pixel 9 and an Amazfit watch: devices, the shared library, and questions answered by the Mac's or the phone's model](docs/media/tour-with-watch.gif)](https://infern.pune411.workers.dev/#demo)

*A real Mac and Pixel 9 on one Wi-Fi network. Navigation is sped up where marked; answers are in real time.
The watch scene is made from screenshots of a real Amazfit Active 2.*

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
- **Asks from an Amazfit watch.** Pick a device on the watch, ask, and read a short answer. Not in a
  release yet: [build it from source](#amazfit-watch).

## Install

**Mac (Apple silicon), with [Homebrew](https://github.com/jhaji2911/homebrew-tap):**

```bash
brew install jhaji2911/tap/infern
open "$(brew --prefix infern)/inferN.app"
```

Or download from the [latest release](https://github.com/jhaji2911/inferN/releases):

- **Mac (Apple silicon):** open the `.dmg` and drag inferN to Applications. It isn't notarized by
  Apple, so the first time macOS will block it: open **System Settings → Privacy & Security** and
  choose **Open Anyway**.
- **Android (8.0 or later, 64-bit ARM):** open the `.apk` on the phone and allow installing from
  your browser when asked.

**On the Mac,** install [Ollama](https://ollama.com) and a model, for example
`ollama pull qwen3:4b-instruct`, then turn on **Server** in inferN.

**Connect them.** Put both on the same Wi-Fi and open **Devices** on each. Tap the other device and
type the six-digit code it shows.

## Build from source

You need Rust, Node 20+ and Ollama.

```bash
git clone https://github.com/jhaji2911/inferN.git
cd inferN
./scripts/start-desktop.sh
```

This builds the app, starts Ollama, downloads `qwen3:4b-instruct` if you don't have it (`--no-pull`
to skip) and opens inferN.

For Android you also need the Android SDK and NDK, and Rust from [rustup](https://rustup.rs) with
`rustup target add aarch64-linux-android`:

```bash
cd app && npm ci && npx tauri android build --apk --target aarch64
```

### Amazfit watch

The watch app in `watch/` talks to inferN on your Android phone through the Zepp app. It needs a round
watch with Zepp OS API level 4.0 or later, and has been tested only on an Active 2. inferN on the phone
must be built from this source too, or the watch won't be listed under **Devices**.

1. In the Zepp app, open **Profile → Settings → About** and tap the Zepp icon seven times to turn on
   Developer Mode.
2. Run this, choose your watch, and scan the code from **Developer Mode → Mini Program → Scan**:

   ```bash
   cd watch && npm ci && npm run login && npm run preview
   ```

3. Open inferN on the phone, then on the watch. Tap the top to pick a device and **Ask** to speak or
   type. Where Zepp has no voice input, the keyboard opens instead.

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
- Tested on macOS and a Pixel 9. Bluetooth pairing and the offline hotspot have not been re-tested in
  this version. Windows, Linux and iOS are untested.
- Every device needs version 0.1.1 or later to find the others reliably. Networks that block devices from
  talking to each other, as many guest and office networks do, won't work.
- On Android, inferN uses Google's ML Kit to read photos and run the phone's built-in model. That runs on
  the phone, but ML Kit
  [sends Google usage and diagnostic data](https://developers.google.com/ml-kit/android-data-disclosure),
  such as the device model, app version and performance.
- The control API has no login. It answers only on the device itself unless you open it. Any app on that
  device can use it, which is how the watch app connects.
- Everyone on the same network can see the name of a device running inferN.
- If you speak to the watch, Zepp turns the speech into text, possibly on its servers.
- No security audit. Don't rely on it for anything safety-critical.

## Development

```bash
cargo test --workspace
cd app && npm run tauri dev
```

The mesh is in `crates/mesh`, the local server in `crates/server`, the app (React and Tauri 2) in
`app/`, and the Amazfit app in `watch/`. [`MESH.md`](MESH.md) describes the protocol. *Aetherion* is the internal codename, so it
appears in crate names and the bundle id.

## License

Apache-2.0. See [LICENSE](LICENSE). A personal open-source project.
