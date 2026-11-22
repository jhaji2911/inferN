# inferN — Local Intelligence Cell

> **inferN** is the product name; *Aetherion* is the codename still used by the crates, the bundle id and the mesh protocol.

> A privacy-preserving edge–cloud system for coordinated, domain-specific intelligence across handhelds, sensors, drones, and other capable endpoints. Aetherion combines a trusted local intelligence cell with shared inference across a private mesh of nearby compute nodes.

## Recommendation

Proceed with a narrow, safety-bounded pilot. This is technically feasible today. The differentiator is not a new foundation model; it is trusted local coordination: evidence handling, routing, verification, privacy, and measurable operational outcomes.

## Product thesis

A local intelligence cell is a trusted site-level service that can run on one appliance or a private mesh of nearby compute nodes. It hosts or coordinates:

- A compact but capable language or multimodal model.
- Site-specific retrieval and trusted procedures.
- Event correlation and a shared local operational picture.
- Policy enforcement, identity, audit logging, and human escalation.
- Optional cloud consultation for rare, approved cases.

When a single appliance cannot meet model size, latency, or throughput needs, the cell can route inference to trusted peer nodes or distribute a model across nodes. This borrows the shared-compute pattern explored by [Mesh-LLM](https://github.com/Mesh-LLM/mesh-llm)—including peer routing, split execution, and optional multi-model response aggregation—while keeping Aetherion's site policy, evidence controls, and human oversight in charge.

Each endpoint also retains a **reflex brain** for immediate, safe response if the server or network fails.

This is appropriate where latency, privacy, intermittent connectivity, or resilience matter: facilities, farms, research stations, logistics yards, and emergency deployments.

## Core architecture

```text
Endpoint reflexes
  └─ signed observations, local safety rules, offline buffering
       ↓
Trusted Local Intelligence Cell (one node or private compute mesh)
  ├─ inference router + shared model workers
  ├─ optional distributed model stages for oversized models
  ├─ local inference + retrieval
  ├─ evidence correlation
  ├─ policy + verifier
  ├─ operator experience
  └─ audit log
       ↓ only for exceptions
Regional / cloud intelligence (optional, approved exceptions only)
  └─ complex reasoning, specialist review, fleet analytics
```

### Shared inference model

The cell is a **logical service**, not necessarily one server. A coordinator can select among local workers based on model availability, task class, estimated latency, and current capacity. A deployment can start on one box and add trusted nodes as demand grows.

- **Route first:** Prefer a complete model already loaded on the best eligible local worker. Keep routine requests and their data inside the site boundary.
- **Split when needed:** For a model that cannot fit on one node, partition execution across approved peers. Treat intermediate activations as sensitive data and protect them with authenticated, encrypted transport.
- **Aggregate selectively:** For high-uncertainty, non-urgent questions, ask multiple heterogeneous local models and compare their outputs. Deterministic checks and provenance-aware arbitration come first; use a reducer model only when disagreement warrants it. This is not majority-vote safety.
- **Escalate deliberately:** If local capacity or confidence is insufficient, defer, abstain, request an operator, or use cloud consultation only when policy and data classification allow it.

The default trust boundary is a **private, administratively controlled site mesh**. Aetherion does not assume public or unrelated peers are trusted compute providers. Raw sensor data, retrieval context, prompts, model activations, and outputs must follow the same privacy classification and retention rules. If a peer cannot satisfy a request's policy, identity, residency, or capacity requirements, it is ineligible. Connectivity loss must degrade to local reflexes and safe abstention—not silently route sensitive work elsewhere.

Mesh-LLM is an architectural reference for pooled compute and inference routing, not a dependency or an assertion that its implementation meets Aetherion's security requirements. Any adopted runtime or transport must be independently evaluated, configured, and threat-modeled for the pilot.

### Endpoint reflex layer

Responsibilities:

- Sensor fusion and anomaly detection.
- Device health and offline buffering.
- Deterministic action allowlist.
- Signed event creation.
- Independent validation of any received command.

Typical runtime:

- TinyML, compact classifier, or a 1–4B small model.
- Rules engine.
- ONNX Runtime, TensorRT, or the device-native SDK.

### Local intelligence cell

Responsibilities:

- Quantized language or multimodal inference.
- Inference routing across eligible local workers, with optional split execution for oversized models.
- Retrieval over local procedures and approved knowledge.
- Event correlation across multiple devices.
- Task planning, policy enforcement, verification, and human handoff.
- A site-level operator dashboard and immutable audit trail.

Typical runtime:

- Quantized 7–32B open-weight instruct/reasoning model.
- TensorRT-LLM or vLLM on one or more workers; a distributed runtime may be evaluated for model splitting.
- Vector retrieval, message broker, workflow engine, policy engine, inference scheduler, and authenticated peer transport.

### Cloud / regional layer

Responsibilities:

- Specialist review and rare complex reasoning.
- Cross-site analytics and model package distribution.
- Fleet-wide evaluation and governance.

The cloud must not be a real-time dependency for safe local operation.

## System architecture

The whole system is organized around four **planes** that cut across every layer, plus one **trust boundary**:

- **Data plane** — sensor events up, inference requests up, recommendations back down. Carries the payload, never policy decisions.
- **Control / policy plane** — eligibility checks, verification, escalation, approval. Carries decisions, not raw data.
- **Trust / discovery plane** — how devices and peers establish identity and eligibility. Orthogonal to the data and control planes.
- **Delegation plane** — the only path that leaves the site, via a shared-context contract.

```text
Cloud / Regional  ·  OpenCode / Claude Code        ← outside the site
      ▲  delegation (context contract + fingerprint, gated)
─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─ ─
      Trusted site boundary — private, administratively controlled
      Private compute mesh   shared inference (local + peer workers, optional split)
      Local Intelligence Cell router · retrieval · correlation · policy · audit · dashboard
      Endpoint layer         reflex brains (sensors · handheld · drone/robot)
```

The **trusted site boundary** is the single most important line in the system: everything inside it is private and administratively controlled; everything outside it is reached only through a dotted, gated edge. Proximity is not membership — a device that advertises itself on the local subnet is still unprovisioned until it presents a valid certificate, sits in the allowlist, and satisfies policy.

### Capability ladder

Every device runs what it can; complexity escalates rather than being sharded across weak peers.

- **Endpoint (reflex):** a rules engine, compact classifier, or 1–4B SLM runs the model locally — on CPU where there is no GPU. Complete tasks, no cross-device coupling.
- **Private site mesh:** routes *complete* tasks to the most capable eligible worker, or parallelizes across tasks. It does not split one model's layers across phones or CPU boxes.
- **Local cell / cloud:** big models for complex, approved cases.

Many weak devices give **many small brains, not one big brain.** The mesh distributes tasks, not tensor shards. Endpoints are **clients**, not shared-inference workers.

### Discovery and trust

How peers become aware of each other, and how much capability and trust they agree on, are two different mechanisms.

- **Local discovery:** mDNS/DNS-SD and UDP beaconing on the site LAN, plus explicit bootstrap of a known peer/relay and invite tokens for private meshes. Public Nostr/DHT gossip is off by default.
- **Identity and trust:** mutual TLS with device certificates, hardware-backed keys where available, short-lived tokens, and an operator allowlist. First-touch pairing is explicit and out-of-band — never trust-on-first-use.
- **Negotiation:** a peer advertises capability (VRAM/RAM/CPU, models, backend); the coordinator requires capability **and** policy eligibility (identity, residency, data classification) before use. The agreement — route, split, refuse, or escalate — is logged.
- **Re-verification:** continuous health/capacity reporting and attestation; a peer that drifts or goes silent is revoked rather than trusted by inertia.

Capability alone never makes a peer eligible.

### Delegation and shared context

When a complex request is delegated to an external agent (OpenCode, Claude Code) or the cloud, context is **projected across a trust boundary**, not shared:

1. Assemble a minimal, policy-scoped slice — task, authorized evidence, governing procedures, constraints, output schema, and a context fingerprint.
2. Deliver it over MCP pull-tools (the agent fetches only what it needs, each call gated and logged), a blackboard for large artifacts, or a structured handoff prompt.
3. Treat the agent as stateless — each call gets the full authorized slice.
4. It returns a structured, citeable result; Aetherion re-verifies, logs agent identity + model/version + fingerprint, and merges only the conclusion.

Delegation is usually remote inference, so it is an "approved exception": the slice sent is gated by data classification.

## Orchestration

### Event contract

Devices submit structured evidence, not unconstrained prose. The cell creates a policy-checked inference request that can be dispatched to an eligible worker:

- Device and model identity.
- Timestamp and location or logical zone.
- Observation type and confidence/calibration score.
- Provenance and model version.
- Privacy classification.
- Compact payload or encrypted pointer to source data.
- Permitted execution boundary, data residency, and retention constraints.
- Request class, deadline, and whether multi-model comparison is permitted.

### Decision ladder

1. The endpoint resolves known low-risk conditions locally and records the outcome.
2. The local cell correlates observations, retrieves relevant procedures, routes inference to eligible local capacity, and checks a proposed response with a verifier model or deterministic validator.
3. Low confidence, disagreement, or policy-sensitive situations request human approval or an allowed cloud consultation.
4. Any plan becomes an allowlisted command schema. The endpoint validates it independently before action.

### Reducing correlated error

Do not rely on blind consensus. Use:

- Heterogeneous sensors, models, prompts, and retrieval sources.
- Disagreement-triggered verification and escalation.
- Provenance and version tracking for every conclusion.
- Calibration and safe abstention.
- Human review for consequential action.

If multiple models are queried, disagreement is a signal to verify or escalate—not evidence that the majority is correct. Every response in an aggregate must retain model identity, version, worker, and relevant evidence provenance.

## Suggested stack

| Concern | Pilot choice |
| --- | --- |
| Local inference | NVIDIA edge/enterprise GPU appliance; TensorRT-LLM or vLLM |
| Shared inference | Begin with one worker; add trusted site nodes behind a policy-aware router. Evaluate split execution only when a measured model-fit or throughput need justifies it |
| Models | Quantized open-weight 7–32B instruct/reasoning model; separate vision/audio model as needed |
| Endpoint intelligence | ONNX Runtime, TensorRT, or device-native SDK; compact classifier/small model |
| Orchestration | Docker Compose first; Kubernetes only when multi-site or complex scale requires it |
| Messaging | NATS or MQTT over mutual TLS; protobuf or JSON event schemas |
| Peer transport | Authenticated, encrypted transport; peer allowlist, health/capacity reporting, and explicit egress policy |
| Local knowledge | PostgreSQL + pgvector or Qdrant; immutable procedure store |
| Policy and safety | Open Policy Agent, deterministic rules engine, signed command manifests |
| Identity | Device certificates, mutual TLS, short-lived tokens, hardware-backed keys when available |
| Observability | OpenTelemetry, Prometheus, Grafana, structured audit log |
| Updates | Signed OCI artifacts/model packages, staged rollout, rollback |

## Model and quantization strategy

Start with an existing model. Select it against a real task suite: accuracy, tool-use reliability, context needs, latency, memory, and calibrated abstention.

- Evaluate 4-bit and 8-bit quantization on the actual workflow; quantization is not a free quality win.
- Route by complexity: endpoint for reflexes, eligible local workers for routine reasoning, larger local/cloud models only for complex approved cases.
- Prefer retrieval, typed tools, and deterministic validation before fine-tuning.
- Every release needs a model card, evaluation report, signed package, staged rollout, and rollback path.

## First pilot: anomaly triage

Start with a low-to-moderate risk workflow such as facilities maintenance, cold-chain monitoring, research-station equipment, or irrigation.

Do not begin with autonomous medical decisions or unbounded drone actuation.

### Pilot scope

- Three to five real or simulated sensors plus a handheld operator app.
- One local inference appliance with model service, retrieval, event broker, policy engine, dashboard, and audit log.
- Start with one inference worker; optionally add a second trusted node to test policy-aware routing or split execution under controlled conditions.
- Endpoint anomaly detection and safe local logic.
- Local correlation plus reviewable recommendations.
- Human approval for anything beyond defined low-risk actions.

### Success criteria

- Better anomaly detection and lower time-to-triage than the current process.
- Operation through a network outage.
- No sensitive inference request or intermediate activation leaves the approved site boundary.
- No unauthorized action.
- Clear evidence and audit trail for every recommendation.
- Operator acceptance and meaningful override feedback.

## Delivery roadmap

| Phase | Outcome | Exit criteria |
| --- | --- | --- |
| Discovery — 2–3 weeks | Select the workflow, partner, data, risk class, and baseline | Written use case, risk register, metrics, data-permission plan |
| Offline prototype — 3–5 weeks | Replay historical/synthetic events through the local cell | Task quality and latency targets met; every output auditable |
| Shadow mode — 4–6 weeks | Run beside real operations, recommendations only | Measured value and acceptable error profile |
| Guarded live pilot — 4–8 weeks | Low-risk allowlisted actions with oversight | No policy breach; safe network-loss operation; operator acceptance |
| Replicable package | Prepare a second domain deployment | Signed packages, APIs, tests, repeatable installation |

## Evaluation and safety gates

Track:

- Task quality: domain-specific error metrics, including rare and connectivity-loss cases.
- Operational quality: p95 latency, local uptime, energy, bandwidth, utilization, recovery time.
- Human quality: triage time, overrides, trust calibration, explanation usefulness, workload impact.
- Safety: policy violations, unsafe command attempts, privacy incidents, safe-abstention rate.
- Shared inference: routing correctness, peer availability, p95 latency by path, split-execution overhead, and behavior when a worker or link disappears.
- Governance: retention, access control, auditability, and model/version traceability.

## Go / no-go

**Go** when a partner site supplies one bounded workflow, permissioned data, a human owner, and a measurable baseline.

**Pause** when the use case needs unvalidated autonomous action, cannot define safe failure behavior, or lacks a credible data and operator-feedback loop.

## First 30 days

| Week | Concrete work product |
| --- | --- |
| 1 | Select one site and workflow; map devices, current decisions, failure modes, data classes, and owner |
| 2 | Build a replayable event dataset and acceptance suite; deploy local inference, messaging, retrieval, and audit skeleton |
| 3 | Implement endpoint simulator/handheld view, event schema, policy checks, recommendation workflow, and worker-routing prototype |
| 4 | Review latency, safe abstention, peer-loss behavior, privacy egress, failure recovery, and readiness for shadow mode |

### First demonstrable milestone

Process a replayed anomaly within the site boundary, route it to eligible local inference capacity, cite the governing procedure, and show evidence, confidence, model/worker provenance, and any verification. Then issue an allowlisted recommendation or safely abstain/escalate to a human. Demonstrate that loss of a peer or network does not bypass policy or disable endpoint reflexes.

## Minimum viable proof

The smallest build that proves the thesis has four parts, and deliberately skips everything expensive:

1. **A simulated endpoint + a real reflex.** One script (or a phone app) that emits signed observations, detects one anomaly locally, and buffers offline. No custom hardware.
2. **A single-node cell.** Inference (a small quantized model), one retrieval source, a rules/OPA policy check, and an append-only audit log. No mesh, no splitting.
3. **A structured event contract.** protobuf/JSON events with provenance and confidence — the one thing everything else hangs on.
4. **A decision ladder.** Correlate → retrieve procedure → verify → either an allowlisted recommendation or a logged escalation. Human approval for anything beyond a defined low-risk action.

The demonstration: replay one anomaly, get an auditable recommendation that cites the governing procedure and shows evidence + confidence, and prove the system degrades safely when the model or the network is unavailable.

Explicitly **out of scope** for the proof: mesh routing, split execution, multi-model aggregation, MCP delegation, and cloud consultation. Those are only worth building after this single-node loop works end to end.

## Development

The proof is implemented as a Rust workspace:

| Crate | Purpose |
| --- | --- |
| `crates/event` | The event contract — structured, signed observations (`Observation`, `SignedEvent`, `ThresholdRule`) |
| `crates/infer` | The swappable inference boundary (`Inference` trait) + a deterministic stub and an unavailable stub |
| `crates/cell` | The cell — decision ladder, device authorization, policy gate, append-only audit log |
| `crates/reflex` | The endpoint reflex brain and a simulated sensor |
| `crates/server` | HTTP server: `/ingest`, `/enroll`, `/revoke`, `/devices`, `/audit`; persists registry + audit to `data/` |
| `crates/client` | Reference endpoint client (`pubkey` to print its key, or send an observation) |
| `crates/demo` | Replays an anomaly through the loop and prints the audit trail |

```bash
cargo test --workspace   # 105 tests: signing, policy gate, mesh pairing and sync, workflows, watches, equipment, confidence
cargo run -p aetherion-demo
```

The deterministic stub stands in for a real local model so the pipeline is testable before any model download; a real model implements the same `Inference` trait later.

### Desktop/mobile console

`app/` is one React + TypeScript interface wrapped by Tauri 2 for desktop and Android. Both clients share the same features, laid out for the device: the desktop is a control room (wide grids, devices beside their controls), the phone shows less at once (lists that open into detail, a full-screen camera, a five-slot tab bar with Flows and Overview under More). Features: live mesh status, BLE or code pairing, streaming answers with a live route trace and a confidence score, a source library that replicates between paired devices, workflows, watches, and equipment with per-control permissions. Short synthesised sounds mark connections, model switches, the server switch and alarms (Overview → Sounds).

Run everything from the desktop app: the **Server** switch in the header (inferN's desktop app) starts the cell (port 8080), its mesh node (port 7777, mDNS) and, if Ollama is installed but not running, Ollama, all inside the app. Switching off, or quitting the app, stops all of them, including only an Ollama the app started itself. The same sheet has "Start when inferN opens", the data folder (default `~/Library/Application Support/com.eentropy.aetherion/cell`) and the port. The Apple Vision OCR helper is built into the app bundle. Nothing is downloaded.

For a terminal or headless setup, the script does the same:

```bash
./scripts/start-desktop.sh
```

It builds what is missing (or use `--no-build`), starts Ollama if installed (or `--no-ollama`), ensures the model exists (`--model qwen3:4b-instruct` by default, `--no-pull` to skip downloads), starts the cell, and opens `inferN.app`. It also detects the OpenCode CLI and any paired phone; the cell advertises all available providers. `scripts/start-desktop.sh --help` lists the options.

Answers are direct by default. The default model is `qwen3:4b-instruct`; plain `qwen3:4b` is a thinking-only build that ignores `think: false`, so avoid it for interactive use. Requests carry `reasoning: false` unless the Ask screen's "Reasoning" switch is on. The cell also supports a streaming endpoint:

```bash
curl -sN -X POST http://127.0.0.1:8080/mesh/infer/stream \
  -H 'Content-Type: application/json' \
  -d '{"prompt":"Summarise the cold-chain rule.","privacy":"device","strategy":"local_first","reasoning":false}'
```

The stream reports the retrieved passages, candidate counts, route attempts, and Ollama tokens as they arrive, then a final outcome. `GET /mesh/events` streams topology and library changes.

The source library is replicated, not hosted: every node (the cell and each phone) keeps a full copy and paired devices sync over the sealed channel, so the phone needs no route to the cell's HTTP port. Add files (PDF, Office, OpenDocument, EPUB, RTF, HTML, any text), web pages, or notes from either app, or with curl:

```bash
curl -F file=@manual.pdf -F file=@notes.md http://127.0.0.1:8080/knowledge/upload
curl -X POST http://127.0.0.1:8080/knowledge/url -H 'Content-Type: application/json' -d '{"url":"https://example.com/manual.html"}'
```

The phone needs Android 17's Nearby devices permission for local-network sockets. See `MESH.md` for the replication protocol.

Scans and photos are read on-device, and no model is downloaded for it: on a Mac with the Apple Vision helper that `scripts/start-desktop.sh` builds, on a phone with the text recogniser bundled in the app, and a device with neither sends images to a paired one that has an engine. Photos are described by the phone's own Gemini Nano once it passes a self-test (it must read a drawn label correctly), or by a vision model you already have in Ollama. The Library screen installs a starter pack of operations reference documents and can have the local model analyse every source into a topic map and glossary.

**Workflows** turn fixed inputs into fixed outputs. Rules decide, the model only writes text inside a JSON schema, and a repeated question replays the recorded answer:

```bash
curl -s -X POST http://127.0.0.1:8080/mesh/workflows/cold-chain-triage/run \
  -H 'Content-Type: application/json' \
  -d '{"inputs":{"zone":"Cold room 2","product":"dairy","temp_c":6.5,"minutes_above_limit":35}}'
```

Every answer carries a **confidence** score: how well the best source matches the question, how much of the answer is actually found in the sources, and how many documents agree. It measures grounding, not truth. Citations that name no real source are removed.

**Watches** keep an eye on something, such as a fridge display seen through a phone camera, or values a sensor posts to `/mesh/watches/:id/reading`, and call a person only when it matters. Each reading climbs a ladder and stops at the first level that is sure: the display is read on the device; rules check limits, trends and unreadable frames (normal readings stop here, at no cost); the small model on the device judges; a stronger device runs the matching workflow against the procedures; and an alert with sound and haptics reaches every paired device until someone taps "I'm on it". Every device sees every watch, labelled with the device watching it. Details in `MESH.md`.

**Equipment** onboards what a node can sense and act on, from a built-in module (a simulated robot vacuum and room circuits) or a driver's JSON manifest. Attributes are the variables a device reports, fed by its driver, read from a local URL, or simulated; controls are what it accepts, and each is allowed, asks a person to approve, or is blocked. Any numeric attribute can feed a watch, every command is audited, and paired nodes see what each device can sense and do, but not its addresses or tokens. Details in `MESH.md`.

With no router at all, a phone can start an **offline hotspot** (Devices → Start offline hotspot); a Mac reads its name and password over Bluetooth and joins with one tap. Mesh traffic over it stays sealed with the pairing keys.

The Devices screen is a radar: tap a nearby device, it shows a code on its own screen, type the code and the two share models and the library. Phones can also be found over Bluetooth with no typing.

For manual development:

```bash
cargo run -p aetherion-server
cd app && npm run dev          # browser console
cd app && npm run tauri dev    # desktop console
```

The retriever is lexical BM25 over short passages, not a neural embedding model, so it behaves identically on the cell and on the phone.

## Reusable references

### Mesh-LLM

[Mesh-LLM](https://github.com/Mesh-LLM/mesh-llm) (Apache-2.0) demonstrates a general-purpose approach to pooling compute across machines, routing requests to peers, splitting models that exceed one machine's capacity, and optionally combining responses from multiple models. Aetherion can use these patterns as a **private inference substrate** beneath its site intelligence cell.

The systems have different goals: Mesh-LLM focuses on distributed LLM serving, while Aetherion focuses on trusted operational intelligence, structured evidence, local procedures, privacy boundaries, policy enforcement, auditability, and safe human escalation. Aetherion's pilot should therefore adopt only the shared-inference capabilities needed by a selected workflow and validate them against its own threat model and safety gates. Mesh-LLM is an architectural reference, not a dependency or an assertion that its implementation meets Aetherion's security requirements.

### Fieldwatch

[Fieldwatch](https://github.com/OffGridPete/Fieldwatch) (MIT) is a passive, receive-only Wi-Fi/Bluetooth LE observer for Android with no backend. It is a working implementation of the **endpoint reflex layer**: sense locally, run signature-based anomaly detection (floods, GPS interference, trusted-network drift, cell-learning), buffer offline, and egress only on explicit share. Its "sit/report" model (debrief, path, export) is a natural draft for the signed-observation event contract, and its AI-export seam is a ready delegation point for the cell.

Reuse the pattern, and the code only where a handheld operator endpoint makes sense: it is Android/Kotlin-only, and its radio-signature and sensor data assets carry separate licenses (IEEE/Bluetooth SIG terms, ODbL 1.0).

---

<sub>**EEntropy Systems** · Aetherion</sub>
