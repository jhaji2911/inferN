import { useEffect, useMemo, useRef, useState } from "react";
import {
  mesh,
  type ContextItem,
  type InferRequest,
  type InferUpdate,
  type Privacy,
  type Confidence,
  type ServedBy,
  type Strategy,
} from "../lib/mesh";
import { useMesh, useTick } from "../lib/useMesh";
import { Badge, Button, Segmented, Switch } from "../design/components";
import { Icon } from "../design/icons";
import { play } from "../lib/sound";
import { haptic } from "../lib/haptics";
import { ServerOffline } from "./ServerControl";
import { Markdown } from "../design/Markdown";

type Status = "working" | "done" | "failed" | "stopped";

interface TraceStep {
  label: string;
  state: "active" | "done" | "failed";
  detail?: string;
}

interface Turn {
  id: string;
  question: string;
  answer: string;
  status: Status;
  sources: ContextItem[];
  trace: TraceStep[];
  servedBy?: ServedBy;
  confidence?: Confidence;
  startedAt: number;
  firstTokenAt?: number;
  finishedAt?: number;
  /** Stream deltas received; one delta is roughly one token. */
  tokens: number;
  error?: string;
  rejected?: { who: string; reason: string }[];
}

const STORAGE_KEY = "aetherion-chat-v2";
const HISTORY_TURNS = 3;

const PRIVACY: { value: Privacy; label: string; title: string }[] = [
  { value: "device", label: "This device", title: "The prompt never leaves this device" },
  { value: "mesh", label: "My devices", title: "This device or your paired devices, never the cloud" },
  { value: "cloud", label: "Cloud allowed", title: "Also allow cloud-backed providers" },
];

const LENGTH: { value: string; label: string }[] = [
  { value: "256", label: "Brief" },
  { value: "768", label: "Standard" },
  { value: "2048", label: "Detailed" },
];

const EXAMPLES = [
  "Summarise what my sources say about cold-chain temperature limits.",
  "What should an operator check when irrigation pressure drops?",
  "List the steps of the most recent procedure I added.",
];

const CONFIDENCE_LABEL = { high: "High confidence", medium: "Medium confidence", low: "Low confidence", none: "Not from your sources" } as const;
const CONFIDENCE_TONE = { high: "success", medium: "warning", low: "error", none: "neutral" } as const;

/** How well the answer is grounded in the library, with the measures behind it. */
function ConfidenceMeter({ confidence }: { confidence: Confidence }) {
  const percent = (value: number) => `${Math.round(value * 100)}%`;
  return (
    <div className={`confidence confidence-${confidence.level}`}>
      <div className="row" style={{ gap: 8 }}>
        <Badge tone={CONFIDENCE_TONE[confidence.level]}>{CONFIDENCE_LABEL[confidence.level]}</Badge>
        {confidence.level !== "none" && (
          <span className="confidence-bar" role="meter" aria-valuemin={0} aria-valuemax={100}
            aria-valuenow={Math.round(confidence.score * 100)} aria-label="Confidence">
            <span style={{ width: percent(confidence.score) }} />
          </span>
        )}
        {confidence.level !== "none" && <span className="t-small t-muted t-mono">{percent(confidence.score)}</span>}
      </div>
      <span className="t-small t-muted">{confidence.reason}</span>
      {confidence.level !== "none" && (
        <span className="t-small t-faint">
          match {percent(confidence.evidence)} · in sources {percent(confidence.support)} · {confidence.sources} {confidence.sources === 1 ? "document" : "documents"}
        </span>
      )}
    </div>
  );
}

function loadTurns(): Turn[] {
  try {
    const saved = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "[]") as Turn[];
    // A turn that was mid-flight when the app closed can never finish.
    return saved.map((turn) => (turn.status === "working" ? { ...turn, status: "stopped" as Status } : turn));
  } catch {
    return [];
  }
}

function seconds(ms: number): string {
  return ms < 1000 ? `${Math.round(ms)} ms` : `${(ms / 1000).toFixed(1)} s`;
}

/** Close the step in flight, then optionally open the next one. */
function advance(trace: TraceStep[], closeAs: "done" | "failed", next?: TraceStep, detail?: string): TraceStep[] {
  const closed = trace.map((step) => (step.state === "active" ? { ...step, state: closeAs, detail: detail ?? step.detail } : step));
  return next ? [...closed, next] : closed;
}

function SourceChips({ sources }: { sources: ContextItem[] }) {
  const [open, setOpen] = useState<number | null>(null);
  if (!sources.length) return null;
  return (
    <div className="stack" style={{ gap: "var(--space-2)" }}>
      <div className="row wrap" style={{ gap: 6 }}>
        <span className="section-label">Sources</span>
        {sources.map((source, index) => (
          <button key={index} className={`chip ${open === index ? "active" : ""}`} aria-expanded={open === index}
            onClick={() => setOpen(open === index ? null : index)} title="Show where this came from">
            <span>[{index + 1}] {source.title}</span>
            <span className="t-faint">{Math.round(source.score * 100)}%</span>
          </button>
        ))}
      </div>
      {open !== null && sources[open] && <div className="excerpt">{sources[open].body}</div>}
    </div>
  );
}

function TurnView({ turn, now, onRetry }: { turn: Turn; now: number; onRetry: () => void }) {
  const [copied, setCopied] = useState(false);
  const working = turn.status === "working";
  const end = turn.finishedAt ?? now;
  const generationMs = turn.firstTokenAt ? end - turn.firstTokenAt : 0;
  const rate = turn.tokens > 3 && generationMs > 200 ? turn.tokens / (generationMs / 1000) : null;

  async function copy() {
    try {
      await navigator.clipboard.writeText(turn.answer);
      setCopied(true);
      setTimeout(() => setCopied(false), 1400);
    } catch {
      // Clipboard access can be refused; the text stays selectable.
    }
  }

  return (
    <div className="turn">
      <div className="bubble-user">{turn.question}</div>
      <div className={`answer ${turn.status === "failed" ? "failed" : ""}`} aria-live="polite" aria-busy={working}>
        <div className="trace" aria-label="How it was answered">
          {turn.trace.map((step, index) => (
            <span key={index} className="row" style={{ gap: 4 }}>
              {index > 0 && <span className="trace-arrow">›</span>}
              <span className={`trace-step ${step.state}`} title={step.detail}>{step.label}</span>
            </span>
          ))}
        </div>

        {turn.answer
          ? <div><Markdown text={turn.answer} />{working && <span className="token-caret" />}</div>
          : working && <span className="thinking-dots" aria-label="Waiting for the model"><i /><i /><i /></span>}

        {turn.error && (
          <div className="stack" style={{ gap: 6 }}>
            <span style={{ color: "var(--error)" }}>{turn.error}</span>
            {turn.rejected?.slice(0, 4).map((entry, index) => (
              <span key={index} className="t-small t-muted">{entry.who}: {entry.reason}</span>
            ))}
          </div>
        )}
        {turn.status === "stopped" && <span className="t-small t-muted">Stopped.</span>}

        <SourceChips sources={turn.sources} />
        {turn.confidence && !working && <ConfidenceMeter confidence={turn.confidence} />}

        <div className="meta-row">
          {turn.servedBy && (
            <Badge tone={turn.servedBy.locality === "cloud" ? "warning" : "success"}>
              <Icon name={turn.servedBy.remote ? "mesh" : "bolt"} small />
              {turn.servedBy.node_name} · {turn.servedBy.model}
            </Badge>
          )}
          {turn.servedBy?.locality === "cloud" && <span>answered in the cloud</span>}
          {turn.firstTokenAt && <span title="Time to first token">first token {seconds(turn.firstTokenAt - turn.startedAt)}</span>}
          {rate && <span>{rate.toFixed(0)} tok/s</span>}
          <span>{working ? `${seconds(now - turn.startedAt)}…` : `total ${seconds(end - turn.startedAt)}`}</span>
          <span className="grow" />
          {!working && turn.answer && (
            <button className="icon-btn" onClick={() => void copy()} aria-label="Copy answer">
              <Icon name={copied ? "check" : "copy"} small />
            </button>
          )}
          {!working && (
            <button className="icon-btn" onClick={onRetry} aria-label="Ask again">
              <Icon name="retry" small />
            </button>
          )}
        </div>
      </div>
    </div>
  );
}

export function InferencePanel({ onOpenLibrary, askTarget, onAskTargetUsed }: { onOpenLibrary: () => void; askTarget?: string | null; onAskTargetUsed?: () => void }) {
  const { snapshot } = useMesh();
  const [turns, setTurns] = useState<Turn[]>(loadTurns);
  const [input, setInput] = useState("");
  const [busy, setBusy] = useState(false);
  const [showSettings, setShowSettings] = useState(false);
  const [privacy, setPrivacy] = useState<Privacy>("mesh");
  // On by default: a phone's small built-in model must not shadow a stronger
  // one on a paired laptop. The router still falls back when that is offline.
  const [capable, setCapable] = useState(true);
  const [target, setTarget] = useState("auto");
  const [model, setModel] = useState("auto");
  const [length, setLength] = useState("768");
  const [reasoning, setReasoning] = useState(false);
  const [grounded, setGrounded] = useState(true);
  const abortRef = useRef<AbortController | null>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const stickRef = useRef(true);
  const now = useTick(busy, 250);

  // "Ask on this device" from the Devices screen.
  useEffect(() => {
    if (!askTarget) return;
    setTarget(askTarget);
    setShowSettings(true);
    onAskTargetUsed?.();
  }, [askTarget, onAskTargetUsed]);

  useEffect(() => {
    // Follow the stream only while the reader is already at the bottom.
    if (stickRef.current) scrollRef.current?.scrollTo({ top: scrollRef.current.scrollHeight });
    // Saving on every streamed token would serialise the whole chat each time.
    if (busy) return;
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(turns.slice(-40)));
    } catch {
      // Storage may be full or unavailable; the conversation still works.
    }
  }, [turns, busy]);

  const local = snapshot?.me.providers.filter((provider) => provider.ready) ?? [];
  const peers = snapshot?.peers.filter((peer) => peer.online) ?? [];
  const sourceCount = snapshot?.knowledge?.sources ?? 0;

  const models = useMemo(() => {
    const names = new Set<string>();
    for (const provider of local) provider.models.forEach((name) => names.add(name));
    for (const peer of peers) for (const provider of peer.providers) provider.models.forEach((name) => names.add(name));
    return [...names];
  }, [snapshot]);

  const available = local.length + peers.reduce((sum, peer) => sum + peer.providers.filter((p) => p.ready).length, 0);
  // The model "Automatic" resolves to depends on where the request will run.
  const targetPeer = peers.find((peer) => peer.node_id === target);
  // What "most capable" will pick: the router never sends to the cloud unless privacy allows it.
  const strongest = [...local, ...peers.flatMap((peer) => peer.providers.filter((p) => p.ready))]
    .filter((p) => privacy === "cloud" || p.locality !== "cloud")
    .sort((a, b) => b.tier - a.tier)[0];
  const defaultModel = targetPeer
    ? targetPeer.providers.find((provider) => provider.ready)?.models[0]
    : capable && target === "auto"
      ? strongest?.models[0]
      : local[0]?.models[0] ?? peers[0]?.providers[0]?.models[0];

  function patch(id: string, change: (turn: Turn) => Turn) {
    setTurns((current) => current.map((turn) => (turn.id === id ? change(turn) : turn)));
  }

  async function ask(text?: string) {
    const question = (text ?? input).trim();
    if (!question || busy) return;
    if (text === undefined) setInput("");

    const history = turns.filter((turn) => turn.status === "done" && turn.answer).slice(-HISTORY_TURNS);
    const prompt = history.length
      ? `${history.map((turn) => `User: ${turn.question}\nAssistant: ${turn.answer}`).join("\n\n")}\n\nUser: ${question}`
      : question;
    const id = crypto.randomUUID();
    const turn: Turn = {
      id, question, answer: "", status: "working", sources: [], tokens: 0, startedAt: Date.now(),
      trace: [{ label: grounded ? "Searching library" : "Finding a model", state: "active" }],
    };
    haptic("click");
    stickRef.current = true;
    setTurns((current) => [...current, turn]);
    setBusy(true);
    const controller = new AbortController();
    abortRef.current = controller;

    const strategy: Strategy = target !== "auto" ? { specific: target } : capable ? "most_capable" : "local_first";
    const request: InferRequest = {
      prompt,
      query: question,
      retrieve: grounded,
      privacy,
      strategy,
      reasoning,
      model: model === "auto" ? undefined : model,
      max_output_tokens: Number(length),
    };

    const apply = (update: InferUpdate) => {
      switch (update.type) {
        case "context":
          if (!grounded) break;
          patch(id, (t) => ({
            ...t,
            sources: update.items,
            trace: advance(t.trace, "done", { label: "Finding a model", state: "active" }).map((step, index) =>
              index === 0 ? { ...step, label: update.items.length ? `${update.items.length} source${update.items.length === 1 ? "" : "s"} found` : "No matching source" } : step),
          }));
          break;
        case "candidates":
          patch(id, (t) => ({
            ...t,
            trace: t.trace.map((step) => step.label === "Finding a model"
              ? { ...step, label: `${update.count} model${update.count === 1 ? "" : "s"} available`, state: "done" as const } : step),
          }));
          break;
        case "attempt":
          // A second attempt means the previous provider failed and the router moved on.
          patch(id, (t) => ({
            ...t,
            trace: advance(t.trace, "failed", { label: `${update.node_name} · ${update.provider.replace(/\s*\(.*\)$/, "")}`, state: "active" }, "failed, trying another"),
          }));
          break;
        case "token":
          patch(id, (t) => ({ ...t, answer: t.answer + update.delta, tokens: t.tokens + 1, firstTokenAt: t.firstTokenAt ?? Date.now() }));
          break;
        case "done":
          haptic("success");
          patch(id, (t) => ({
            ...t,
            answer: update.outcome.text,
            servedBy: update.outcome.served_by,
            confidence: update.outcome.confidence,
            status: "done",
            finishedAt: Date.now(),
            trace: advance(t.trace, "done"),
          }));
          break;
        case "failed":
          haptic("error");
          patch(id, (t) => ({
            ...t,
            status: "failed",
            finishedAt: Date.now(),
            error: update.failure.message,
            rejected: [
              ...update.failure.route.map((step) => ({ who: `${step.node_name} · ${step.provider}`, reason: step.outcome })),
              ...update.failure.rejected,
            ],
            trace: advance(t.trace, "failed"),
          }));
          break;
      }
    };

    try {
      await mesh.inferStream(request, apply, controller.signal);
      // A stream that closes without a verdict was cut off in transit.
      patch(id, (t) => t.status === "working"
        ? { ...t, status: "failed", finishedAt: Date.now(), error: "The connection closed before the answer finished.", trace: advance(t.trace, "failed") }
        : t);
    } catch (cause) {
      const stopped = controller.signal.aborted;
      patch(id, (t) => ({
        ...t,
        status: stopped ? "stopped" : "failed",
        finishedAt: Date.now(),
        error: stopped ? undefined : cause instanceof Error ? cause.message : String(cause),
        trace: advance(t.trace, stopped ? "done" : "failed"),
      }));
    } finally {
      if (abortRef.current === controller) abortRef.current = null;
      setBusy(false);
    }
  }

  const summary = [
    PRIVACY.find((option) => option.value === privacy)?.label,
    target === "auto" ? (capable ? "most capable" : "local first") : `on ${peers.find((p) => p.node_id === target)?.name ?? "this device"}`,
    model === "auto" ? defaultModel ?? "no model" : model,
    reasoning ? "reasoning" : null,
    grounded ? null : "no sources",
  ].filter(Boolean).join(" · ");

  return (
    <div className="chat-layout">
      <div className="chat-scroll" ref={scrollRef}
        onScroll={(event) => {
          const el = event.currentTarget;
          stickRef.current = el.scrollHeight - el.scrollTop - el.clientHeight < 80;
        }}>
        {turns.length === 0 && (
          <div className="chat-empty">
            <h1 style={{ fontSize: 22 }}>Ask your devices</h1>
            <span className="t-muted">
              Answers stream from the fastest eligible model on this device or a paired one, grounded in{" "}
              {sourceCount ? `${sourceCount} shared source${sourceCount === 1 ? "" : "s"}` : "your shared library"}.
            </span>
            {sourceCount === 0 && <Button variant="secondary" onClick={onOpenLibrary}><Icon name="plus" small /> Add sources</Button>}
            <div className="stack" style={{ gap: 6, width: "100%" }}>
              {EXAMPLES.map((example) => (
                <button key={example} className="chip wrap" style={{ justifyContent: "center", padding: "8px 12px" }}
                  disabled={!available} onClick={() => void ask(example)}>
                  <span>{example}</span>
                </button>
              ))}
            </div>
          </div>
        )}
        {turns.map((turn) => (
          <TurnView key={turn.id} turn={turn} now={now} onRetry={() => void ask(turn.question)} />
        ))}
      </div>

      {snapshot && !available && (
        <div className="callout callout-warning">
          No model is ready. Install Ollama with a model on this Mac, or pair a device that shares one.
        </div>
      )}
      {!snapshot && <ServerOffline />}

      {showSettings && (
        <div className="settings-grid">
          <div className="field">
            <span className="label">How far may the prompt travel</span>
            <Segmented value={privacy} options={PRIVACY} onChange={setPrivacy} label="Privacy" />
          </div>
          <div className="field">
            <label htmlFor="target">Run on</label>
            <select id="target" className="select" value={target} onChange={(event) => { play("switch"); setTarget(event.target.value); }}>
              <option value="auto">Automatic</option>
              {snapshot && local.length > 0 && <option value={snapshot.me.node_id}>{snapshot.me.name} (this device)</option>}
              {peers.map((peer) => <option key={peer.node_id} value={peer.node_id}>{peer.name}{peer.rtt_ms != null ? ` · ${peer.rtt_ms} ms` : ""}</option>)}
            </select>
          </div>
          <div className="field">
            <label htmlFor="model">Model</label>
            <select id="model" className="select" value={model} onChange={(event) => { play("switch"); setModel(event.target.value); }}>
              <option value="auto">Automatic{defaultModel ? ` (${defaultModel})` : ""}</option>
              {models.map((name) => <option key={name} value={name}>{name}</option>)}
            </select>
          </div>
          <div className="field">
            <span className="label">Answer length</span>
            <Segmented value={length} options={LENGTH} onChange={setLength} label="Answer length" />
          </div>
          <Switch checked={grounded} onChange={setGrounded} label="Use shared sources"
            description="Look up your documents first, and answer from them." />
          <Switch checked={capable} onChange={setCapable} disabled={target !== "auto"} label="Prefer most capable"
            description="Pick the strongest model, even on another device." />
          <Switch checked={reasoning} onChange={setReasoning} label="Reasoning"
            description="Slower. Uses a thinking model when one is installed." />
        </div>
      )}

      <div className="composer">
        <textarea
          value={input}
          rows={1}
          aria-label="Your question"
          placeholder={sourceCount ? "Ask about your sources…" : "Ask anything…"}
          onChange={(event) => {
            setInput(event.target.value);
            event.target.style.height = "auto";
            event.target.style.height = `${Math.min(event.target.scrollHeight, 160)}px`;
          }}
          onKeyDown={(event) => {
            if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
              event.preventDefault();
              void ask();
            }
          }}
        />
        <div className="composer-bar">
          <button className={`chip ${showSettings ? "active" : ""}`} aria-expanded={showSettings}
            onClick={() => setShowSettings((open) => !open)}>
            <Icon name="sliders" small /><span>{summary}</span>
          </button>
          <span className="grow" />
          {turns.length > 0 && !busy && (
            <Button variant="ghost" onClick={() => setTurns([])}>New chat</Button>
          )}
          {busy
            ? <Button variant="secondary" onClick={() => { haptic("tick"); abortRef.current?.abort(); }}><Icon name="stop" small /> Stop</Button>
            : <Button variant="primary" onClick={() => void ask()} disabled={!input.trim() || !available}>Send <Icon name="send" small /></Button>}
        </div>
      </div>
    </div>
  );
}
