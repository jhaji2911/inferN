import { useMemo, useRef, useState } from "react";
import { makeInference, type InferenceClient } from "../lib/inference";
import { Badge, Button, Card, Stack, Text, TextArea, Title } from "../design/components";

interface Message {
  role: "user" | "assistant";
  text: string;
}

export function InferencePanel() {
  const inference: InferenceClient = useMemo(
    () => makeInference((import.meta.env.VITE_OPENCODE_URL as string) ?? ""),
    [],
  );
  const [messages, setMessages] = useState<Message[]>([]);
  const [input, setInput] = useState("");
  const [busy, setBusy] = useState(false);
  const scrollRef = useRef<HTMLDivElement>(null);

  async function send() {
    const text = input.trim();
    if (!text || busy) return;
    setInput("");
    setMessages((m) => [...m, { role: "user", text }]);
    setBusy(true);
    try {
      const answer = await inference.ask(text);
      setMessages((m) => [...m, { role: "assistant", text: answer }]);
    } catch (e) {
      setMessages((m) => [
        ...m,
        { role: "assistant", text: `inference error: ${e instanceof Error ? e.message : e}` },
      ]);
    } finally {
      setBusy(false);
      requestAnimationFrame(() => scrollRef.current?.scrollTo({ top: 1e9 }));
    }
  }

  return (
    <Stack gap="var(--space-5)">
      <Stack gap="var(--space-2)">
        <h1 style={{ fontSize: 22 }}>Inference</h1>
        <Text muted>
          Ask the cell to reason over evidence. Backend:{" "}
          <Badge tone={inference.name === "opencode" ? "info" : "neutral"}>
            {inference.name}
          </Badge>
        </Text>
      </Stack>

      <Card>
        <Stack gap="var(--space-4)">
          <div className="chat" ref={scrollRef}>
            {messages.length === 0 && (
              <Text muted>
                Try: “Temperature in cold-room-a is 4.5 °C — what should we do?”
              </Text>
            )}
            {messages.map((m, i) => (
              <div key={i} className={`msg ${m.role === "user" ? "msg-user" : "msg-assistant"}`}>
                {m.text}
              </div>
            ))}
            {busy && (
              <div className="msg msg-assistant">
                <span className="spinner" />
              </div>
            )}
          </div>

          <div className="chat-input-row">
            <TextArea
              placeholder="Ask a question about the operational picture…"
              value={input}
              onChange={(e) => setInput(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.shiftKey) {
                  e.preventDefault();
                  send();
                }
              }}
              style={{ minHeight: 48 }}
            />
            <Button variant="primary" onClick={send} disabled={busy || !input.trim()}>
              Send
            </Button>
          </div>
        </Stack>
      </Card>

      <Title>OpenCode wiring</Title>
      <Text muted>
        To delegate inference to a local OpenCode service, set{" "}
        <code>VITE_OPENCODE_URL</code> to the service URL (e.g.{" "}
        <code>http://localhost:4096</code>). Without it, a deterministic local
        fallback answers.
      </Text>
    </Stack>
  );
}
