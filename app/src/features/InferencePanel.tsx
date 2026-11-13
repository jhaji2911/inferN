import { useEffect, useRef, useState } from "react";
import { mesh, type InferOutcome, type Privacy, type Snapshot, type Strategy } from "../lib/mesh";
import { getProcedureStore, type ScoredDocument } from "../lib/rag";
import { Badge, Button, Card, Stack, Text, TextArea, Title } from "../design/components";

interface Message {
  role: "user" | "assistant";
  text: string;
  sources?: ScoredDocument[];
  servedBy?: string;
}

const procedures = getProcedureStore();

const PRIVACY_OPTIONS: { value: Privacy; label: string; hint: string }[] = [
  { value: "mesh", label: "Mesh", hint: "this device + paired devices, on-device models only" },
  { value: "device", label: "This device", hint: "only this device's on-device models" },
  { value: "cloud", label: "Cloud allowed", hint: "anything, including cloud-backed models" },
];

export function InferencePanel() {
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null);
  const [privacy, setPrivacy] = useState<Privacy>("mesh");
  const [strategy, setStrategy] = useState<Strategy>("local_first");
  const [messages, setMessages] = useState<Message[]>([]);
  const [input, setInput] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const scrollRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    let active = true;
    mesh.state()
      .then((s) => active && setSnapshot(s))
      .catch(() => active && setSnapshot(null));
    const timer = setInterval(() => {
      mesh.state().then((s) => active && setSnapshot(s)).catch(() => {});
    }, 8000);
    return () => {
      active = false;
      clearInterval(timer);
    };
  }, []);

  async function send() {
    const question = input.trim();
    if (!question || busy) return;
    setInput("");
    setError(null);
    const userMessage: Message = { role: "user", text: question };
    const conversation = [...messages, userMessage];
    setMessages(conversation);
    setBusy(true);
    try {
      const hits = procedures.search(question, 4);
      const outcome: InferOutcome = await mesh.infer({
        prompt: question,
        context: hits.map(({ document, score }) => ({ title: document.title, body: document.body, score })),
        privacy,
        strategy,
      });
      setMessages((current) => [
        ...current,
        {
          role: "assistant",
          text: outcome.text,
          sources: hits,
          servedBy: `${outcome.served_by.node_name} · ${outcome.served_by.provider_label}`,
        },
      ]);
    } catch (e) {
      const message = e instanceof Error ? e.message : String(e);
      setError(message);
      setMessages((current) => current.filter((entry) => entry !== userMessage));
      setInput(question);
    } finally {
      setBusy(false);
      requestAnimationFrame(() => scrollRef.current?.scrollTo({ top: 1e9, behavior: "smooth" }));
    }
  }

  const readyProviders = snapshot?.me.providers.filter((p) => p.ready) ?? [];
  const onlinePeers = snapshot?.peers.filter((p) => p.online) ?? [];

  return (
    <Stack gap="var(--space-5)">
      <Stack gap="var(--space-2)">
        <h1 style={{ fontSize: 22 }}>Inference</h1>
        <Text muted>
          Routed across this device and paired devices. Questions are grounded with locally stored procedures.
        </Text>
      </Stack>

      <Card>
        <Stack gap="var(--space-3)">
          <div className="row wrap" style={{ gap: "var(--space-2)" }}>
            <Text size="small" muted>Privacy:</Text>
            {PRIVACY_OPTIONS.map((option) => (
              <button
                key={option.value}
                className={`nav-item ${privacy === option.value ? "active" : ""}`}
                title={option.hint}
                onClick={() => setPrivacy(option.value)}
              >
                {option.label}
              </button>
            ))}
          </div>
          <div className="row wrap" style={{ gap: "var(--space-2)" }}>
            <Text size="small" muted>Routing:</Text>
            <button
              className={`nav-item ${strategy === "local_first" ? "active" : ""}`}
              onClick={() => setStrategy("local_first")}
            >
              Local first
            </button>
            <button
              className={`nav-item ${strategy === "most_capable" ? "active" : ""}`}
              onClick={() => setStrategy("most_capable")}
            >
              Most capable
            </button>
          </div>
          <div className="row wrap" style={{ gap: "var(--space-2)" }}>
            <Text size="small" muted>Capacity:</Text>
            {readyProviders.length === 0 && onlinePeers.length === 0 ? (
              <Badge tone="error">no providers</Badge>
            ) : (
              <>
                {readyProviders.map((p) => (
                  <Badge key={p.id} tone={p.locality === "cloud" ? "warning" : "success"}>
                    {p.label} · {p.models[0] ?? "local"}
                  </Badge>
                ))}
                {onlinePeers.map((peer) => (
                  <Badge key={peer.node_id} tone="info">
                    {peer.name} ({peer.providers.length} provider{peer.providers.length === 1 ? "" : "s"})
                  </Badge>
                ))}
              </>
            )}
          </div>
        </Stack>
      </Card>

      <Card>
        <Stack gap="var(--space-4)">
          <div className="chat" ref={scrollRef}>
            {messages.length === 0 && (
              <Text muted>
                Ask about an observation or procedure. Example: “The temperature in cold-room-a is 4.5 °C; what does the procedure recommend?”
              </Text>
            )}
            {messages.map((message, index) => (
              <div key={index}>
                <div className={`msg ${message.role === "user" ? "msg-user" : "msg-assistant"}`}>
                  {message.text}
                </div>
                {message.servedBy && (
                  <div style={{ padding: "4px 10px" }}>
                    <Badge tone="neutral">served by {message.servedBy}</Badge>
                  </div>
                )}
                {message.sources && message.sources.length > 0 && (
                  <div style={{ padding: "4px 10px", display: "flex", gap: 6, flexWrap: "wrap" }}>
                    {message.sources.map(({ document, score }) => (
                      <Badge key={document.id} tone="info">
                        {document.title} · {Math.round(score * 100)}%
                      </Badge>
                    ))}
                  </div>
                )}
              </div>
            ))}
            {busy && <div className="msg msg-assistant"><span className="spinner" /></div>}
          </div>
          {error && <Text size="small" muted>{error}</Text>}
          <div className="chat-input-row">
            <TextArea
              placeholder="Ask about the operational picture…"
              value={input}
              onChange={(event) => setInput(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter" && !event.shiftKey) {
                  event.preventDefault();
                  void send();
                }
              }}
              style={{ minHeight: 48 }}
            />
            <Button variant="primary" onClick={() => void send()} disabled={busy || !input.trim()}>
              {busy ? "Thinking…" : "Send"}
            </Button>
          </div>
        </Stack>
      </Card>
    </Stack>
  );
}
