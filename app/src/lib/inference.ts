// Swappable inference boundary for the app.
//
// `OpenCodeInference` delegates to a local OpenCode service via `@opencode/client`
// (the "opencode inference" path). `MockInference` is a deterministic fallback so
// the UI works without a reachable OpenCode server.

export interface InferenceClient {
  readonly name: string;
  ask(prompt: string, signal?: AbortSignal): Promise<string>;
}

export class MockInference implements InferenceClient {
  readonly name = "mock";

  async ask(prompt: string): Promise<string> {
    // Deterministic, RAG-flavoured response — no network, no model.
    const lowered = prompt.toLowerCase();
    if (/temperature|temp|hot|cold/.test(lowered)) {
      return (
        "Local determination: the temperature reading exceeds the governing threshold. " +
        "Per procedure cold-chain-high-temp, recommend notifying the operator and scheduling inspection. " +
        "(Deterministic fallback — OpenCode not reachable.)"
      );
    }
    return (
      "Local determination: no matching procedure triggers on this evidence. " +
      "No action recommended; the observation is recorded for the audit trail. " +
      "(Deterministic fallback — OpenCode not reachable.)"
    );
  }
}

export class OpenCodeInference implements InferenceClient {
  readonly name = "opencode";
  // `@opencode/client` is imported lazily so the app still builds if it is absent.
  private client: Promise<{ session: any }> | null = null;

  constructor(private baseUrl: string) {}

  private getClient() {
    if (!this.client) {
      this.client = import("@opencode/client").then(({ OpenCode }) =>
        OpenCode.make({ baseUrl: this.baseUrl }),
      );
    }
    return this.client;
  }

  async ask(prompt: string): Promise<string> {
    const client = await this.getClient();
    const session = await client.session.create({
      location: { directory: "/" },
    });
    await client.session.prompt({ sessionID: session.id, text: prompt });
    // The prompt result carries the assistant turn; read it defensively.
    const messages = await client.session.messages({ sessionID: session.id });
    const parts = Array.isArray(messages) ? messages : messages?.data ?? [];
    const last = parts[parts.length - 1];
    const text =
      last?.text ??
      last?.parts?.map((p: any) => p?.text ?? "").join("") ??
      JSON.stringify(last);
    return String(text || "(no response)");
  }
}

export function makeInference(baseUrl?: string): InferenceClient {
  if (baseUrl) return new OpenCodeInference(baseUrl);
  return new MockInference();
}
