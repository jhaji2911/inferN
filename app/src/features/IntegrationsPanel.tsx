import { useCallback, useEffect, useState } from "react";
import { Badge, Button, Callout, Card, Input, Spinner, Stack, Switch, Text } from "../design/components";
import { Icon } from "../design/icons";
import { DEFAULT_EVENTS, hooks, type Delivery, type Hook, type HookEventKind } from "../lib/hooks";
import { MESH_URL } from "../lib/mesh";
import { ServerOffline } from "./ServerControl";

function ago(ts: number): string {
  const s = Math.max(0, Math.round((Date.now() - ts) / 1000));
  if (s < 60) return `${s}s ago`;
  if (s < 3600) return `${Math.round(s / 60)} min ago`;
  if (s < 86400) return `${Math.round(s / 3600)} h ago`;
  return new Date(ts).toLocaleDateString();
}

const STATUS_TONE: Record<string, "success" | "warning" | "error" | "neutral"> = { delivered: "success", retrying: "warning", failed: "error" };

function Copy({ text, label = "Copy" }: { text: string; label?: string }) {
  const [done, setDone] = useState(false);
  return (
    <Button variant="ghost" onClick={() => { void navigator.clipboard?.writeText(text); setDone(true); setTimeout(() => setDone(false), 1500); }}>
      <Icon name={done ? "check" : "copy"} small /> {done ? "Copied" : label}
    </Button>
  );
}

/** Where other apps reach this device. The page may be served from localhost. */
function address(path: string): string {
  return new URL(`${MESH_URL}${path}`, window.location.href).toString();
}

function AddHook({ events, onSaved }: { events: HookEventKind[]; onSaved: (hook: Hook) => void }) {
  const [name, setName] = useState("");
  const [url, setUrl] = useState("");
  const [chosen, setChosen] = useState<string[]>(DEFAULT_EVENTS);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function save() {
    setBusy(true);
    setError(null);
    try {
      onSaved(await hooks.save({ name, url, events: chosen, enabled: true }));
      setName("");
      setUrl("");
      setChosen(DEFAULT_EVENTS);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Card>
      <Stack gap="var(--space-3)">
        <strong>Add a webhook</strong>
        <div className="row wrap" style={{ gap: "var(--space-2)" }}>
          <div className="field" style={{ flex: "1 1 200px" }}>
            <label htmlFor="hook-name">Name</label>
            <Input id="hook-name" placeholder="n8n alerts" value={name} onChange={(e) => setName(e.target.value)} />
          </div>
          <div className="field" style={{ flex: "3 1 320px" }}>
            <label htmlFor="hook-url">Address it posts to</label>
            <Input id="hook-url" placeholder="http://n8n.local:5678/webhook/infern" value={url} onChange={(e) => setUrl(e.target.value)} />
          </div>
        </div>
        <div className="field">
          <span className="label">Send these</span>
          <div className="hook-events">
            {events.map((e) => (
              <label key={e.kind} className="hook-event">
                <input type="checkbox" checked={chosen.includes(e.kind)}
                  onChange={(ev) => setChosen(ev.target.checked ? [...chosen, e.kind] : chosen.filter((k) => k !== e.kind))} />
                <span><span className="t-mono">{e.kind}</span><span className="t-small t-muted"> · {e.about}</span></span>
              </label>
            ))}
          </div>
        </div>
        {error && <Callout tone="error">{error}</Callout>}
        <div className="row" style={{ gap: "var(--space-2)" }}>
          <Button variant="primary" disabled={busy || !name.trim() || !url.trim() || chosen.length === 0} onClick={() => void save()}>
            {busy ? <Spinner /> : <Icon name="plus" small />} Add webhook
          </Button>
        </div>
      </Stack>
    </Card>
  );
}

function HookRow({ hook, last, onChanged }: { hook: Hook; last?: Delivery; onChanged: () => void }) {
  const [testing, setTesting] = useState(false);
  const [result, setResult] = useState<Delivery | null>(null);
  const [confirming, setConfirming] = useState(false);

  async function test() {
    setTesting(true);
    try {
      setResult((await hooks.test(hook.id)).delivery);
      onChanged();
    } catch (cause) {
      setResult({ id: "", hook_id: hook.id, hook_name: hook.name, event: "hook.test", at: Date.now(), status: "failed", attempts: 1, error: cause instanceof Error ? cause.message : String(cause) });
    } finally {
      setTesting(false);
    }
  }

  return (
    <div className="rowitem">
      <span className="avatar"><Icon name="link" /></span>
      <div className="body">
        <div className="row-title">
          <span>{hook.name}</span>
          {!hook.enabled && <Badge tone="neutral">paused</Badge>}
          {last && <Badge tone={STATUS_TONE[last.status] ?? "neutral"}>{last.status} {ago(last.at)}</Badge>}
        </div>
        <span className="t-small t-mono t-muted" style={{ overflowWrap: "anywhere" }}>{hook.url}</span>
        <div className="row wrap" style={{ gap: 4 }}>
          {hook.events.map((e) => <Badge key={e} tone="neutral">{e}</Badge>)}
        </div>
        {result && (
          <span className="t-small" style={{ color: result.status === "delivered" ? "var(--success)" : "var(--error)" }}>
            Test {result.status === "delivered" ? `delivered (${result.code})` : `failed: ${result.error ?? result.code}`}
          </span>
        )}
      </div>
      <div className="actions">
        {confirming ? (
          <>
            <Button variant="danger" onClick={() => void hooks.remove(hook.id).then(onChanged)}>Remove</Button>
            <Button variant="ghost" onClick={() => setConfirming(false)}>Cancel</Button>
          </>
        ) : (
          <>
            <Button variant="ghost" disabled={testing} onClick={() => void test()}>{testing ? <Spinner /> : <Icon name="send" small />} Send a test</Button>
            <Button variant="ghost" onClick={() => void hooks.save({ ...hook, enabled: !hook.enabled }).then(onChanged)}>{hook.enabled ? "Pause" : "Resume"}</Button>
            <button className="icon-btn" aria-label={`Remove ${hook.name}`} onClick={() => setConfirming(true)}><Icon name="trash" small /></button>
          </>
        )}
      </div>
    </div>
  );
}

export function IntegrationsPanel() {
  const [list, setList] = useState<Hook[] | null>(null);
  const [events, setEvents] = useState<HookEventKind[]>([]);
  const [waiting, setWaiting] = useState(0);
  const [deliveries, setDeliveries] = useState<Delivery[]>([]);
  const [offline, setOffline] = useState(false);
  const [created, setCreated] = useState<Hook | null>(null);
  const [assistants, setAssistants] = useState(false);

  const load = useCallback(async () => {
    try {
      const [all, log] = await Promise.all([hooks.list(), hooks.deliveries()]);
      setList(all.hooks);
      setEvents(all.events);
      setWaiting(all.waiting);
      setDeliveries(log.deliveries);
      setOffline(false);
    } catch {
      setOffline(true);
    }
  }, []);

  useEffect(() => {
    void load();
    const timer = setInterval(() => void load(), 5000);
    return () => clearInterval(timer);
  }, [load]);

  if (offline && !list) {
    return <Stack gap="var(--space-4)"><div className="page-head"><h1>Integrations</h1></div><ServerOffline /></Stack>;
  }

  const lastFor = (id: string) => deliveries.find((d) => d.hook_id === id);
  const mcp = address("/mcp");

  return (
    <Stack gap="var(--space-4)">
      <div className="page-head">
        <Stack gap="var(--space-1)">
          <h1>Integrations</h1>
          <span className="t-body t-muted keep">Send alerts and updates to the apps you already use, and let AI assistants use what this device knows.</span>
        </Stack>
      </div>

      {created && (
        <Callout tone="success">
          <Stack gap="var(--space-2)">
            <span><strong>{created.name}</strong> is set up. Copy its secret now; it is not shown again.</span>
            <div className="row wrap" style={{ gap: "var(--space-2)", alignItems: "center" }}>
              <code className="t-mono" style={{ overflowWrap: "anywhere" }}>{created.secret}</code>
              <Copy text={created.secret} label="Copy secret" />
            </div>
            <span className="t-small">
              Every request carries an <span className="t-mono">X-InferN-Signature</span> header: <span className="t-mono">t=&lt;time&gt;,v1=&lt;HMAC-SHA256 of "time.body"&gt;</span>.
              Check it with the secret to be sure a request came from here.
            </span>
            <div><Button variant="ghost" onClick={() => setCreated(null)}>Done</Button></div>
          </Stack>
        </Callout>
      )}

      <Card>
        <Stack gap="var(--space-2)">
          <div className="row" style={{ gap: "var(--space-2)", alignItems: "baseline" }}>
            <strong className="grow">Webhooks</strong>
            {waiting > 0 && <Badge tone="warning">{waiting} waiting to retry</Badge>}
          </div>
          <Text size="small" muted>
            A webhook is an address another app gives you, such as an n8n or Node-RED flow, a Home Assistant automation or a Zapier zap.
            inferN posts each chosen event there, and keeps retrying for a few hours if the app is down.
          </Text>
          {list === null ? <Spinner /> : list.length === 0 ? (
            <Text size="small" muted>No webhooks yet.</Text>
          ) : (
            list.map((hook) => <HookRow key={hook.id} hook={hook} last={lastFor(hook.id)} onChanged={() => void load()} />)
          )}
        </Stack>
      </Card>

      <AddHook events={events} onSaved={(hook) => { setCreated(hook); void load(); }} />

      <Card>
        <Stack gap="var(--space-2)">
          <strong>Recent deliveries</strong>
          {deliveries.length === 0 ? <Text size="small" muted>Nothing sent yet.</Text> : (
            <div className="deliveries">
              {deliveries.slice(0, 30).map((d) => (
                <div key={d.id} className="delivery">
                  <Badge tone={STATUS_TONE[d.status] ?? "neutral"}>{d.status}</Badge>
                  <span className="t-mono t-small">{d.event}</span>
                  <span className="t-small t-muted grow">→ {d.hook_name}{d.attempts > 1 ? ` · ${d.attempts} tries` : ""}{d.error ? ` · ${d.error}` : ""}</span>
                  <span className="t-small t-faint">{ago(d.at)}</span>
                </div>
              ))}
            </div>
          )}
        </Stack>
      </Card>

      <Card>
        <Stack gap="var(--space-2)">
          <Switch checked={assistants} onChange={setAssistants} label="AI assistants (MCP)"
            description="Claude, Cursor, n8n's AI Agent or Home Assistant can ask questions, search the library and read alerts here." />
          {assistants && (
            <Stack gap="var(--space-2)">
              <div className="row wrap" style={{ gap: "var(--space-2)", alignItems: "center" }}>
                <code className="t-mono" style={{ overflowWrap: "anywhere" }}>{mcp}</code>
                <Copy text={mcp} />
              </div>
              <Text size="small" muted>
                Add it in the assistant as an MCP server using the "Streamable HTTP" type. From another computer, replace the host with this device's address on your network.
              </Text>
            </Stack>
          )}
        </Stack>
      </Card>

      <Callout tone="warning">
        Anyone on your network can reach this device's controls, including these settings. Keep it on a network you trust.
      </Callout>
    </Stack>
  );
}
