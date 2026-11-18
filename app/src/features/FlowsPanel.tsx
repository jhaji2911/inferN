import { useCallback, useEffect, useMemo, useState } from "react";
import { MESH_URL } from "../lib/mesh";
import { workflows, type Workflow, type WorkflowField, type WorkflowRun } from "../lib/workflows";
import { Badge, Button, Card, Input, Segmented, Spinner, Stack, Switch, Text, TextArea, Title } from "../design/components";
import { Icon } from "../design/icons";
import { haptic } from "../lib/haptics";

type Values = Record<string, string | boolean>;

const EXAMPLES: Record<string, Values> = {
  "cold-chain-triage": { zone: "Cold room 2", product: "dairy", temp_c: "6.5", minutes_above_limit: "35" },
  "equipment-fault-intake": { equipment: "compressor", symptom: "Short cycles every few minutes and the room is warming. Humming noise before it trips.", safety_hazard: false },
};

const NEW_TEMPLATE = `{
  "id": "my-workflow",
  "name": "My workflow",
  "description": "What it decides, and from what.",
  "inputs": [
    { "name": "reading", "label": "Reading", "type": "number" }
  ],
  "steps": [
    {
      "id": "rules",
      "kind": "rules",
      "rules": [
        { "when": [{ "path": "reading", "op": ">", "value": 10 }], "set": { "status": "high" } }
      ],
      "default": { "status": "normal" }
    }
  ],
  "output": { "status": "{{rules.status}}", "reading": "{{reading}}" }
}`;

const STEP_LABEL: Record<string, { label: string; hint: string; icon: string }> = {
  rules: { label: "Rules", hint: "Fixed conditions. No model involved.", icon: "shield" },
  retrieve: { label: "Retrieve", hint: "Passages from the shared library.", icon: "library" },
  llm: { label: "Model", hint: "Greedy decoding, constrained to a JSON schema.", icon: "bolt" },
};

const TONE_WORDS: Record<string, "error" | "warning" | "success" | "info"> = {
  critical: "error", immediate: "error", quarantine_and_inspect: "error", escalate: "error", high: "error",
  warning: "warning", today: "warning", inspect: "warning", medium: "warning",
  ok: "success", none: "success", scheduled: "success", normal: "success", low: "success",
};

function initial(workflow: Workflow): Values {
  const values: Values = {};
  for (const field of workflow.inputs) {
    if (field.default !== undefined && field.default !== null) values[field.name] = field.type === "boolean" ? Boolean(field.default) : String(field.default);
    else values[field.name] = field.type === "boolean" ? false : field.type === "enum" ? field.options[0] ?? "" : "";
  }
  return values;
}

function Field({ field, value, onChange }: { field: WorkflowField; value: string | boolean; onChange: (next: string | boolean) => void }) {
  const label = field.label || field.name;
  if (field.type === "boolean") {
    return <Switch checked={Boolean(value)} onChange={onChange} label={label} description={field.help || undefined} />;
  }
  return (
    <div className="field">
      <label htmlFor={`f-${field.name}`}>{label}{!field.required && <span className="t-faint"> · optional</span>}</label>
      {field.type === "enum" ? (
        field.options.length <= 4
          ? <Segmented value={String(value)} options={field.options.map((o) => ({ value: o, label: o }))} onChange={onChange} label={label} />
          : <select id={`f-${field.name}`} className="select" value={String(value)} onChange={(event) => onChange(event.target.value)}>
              {field.options.map((option) => <option key={option}>{option}</option>)}
            </select>
      ) : field.multiline ? (
        <TextArea id={`f-${field.name}`} value={String(value)} maxLength={field.max_length ?? undefined} style={{ minHeight: 90 }} onChange={(event) => onChange(event.target.value)} />
      ) : (
        <Input id={`f-${field.name}`} value={String(value)} inputMode={field.type === "string" ? undefined : "decimal"}
          placeholder={field.min != null && field.max != null ? `${field.min} to ${field.max}` : undefined}
          onChange={(event) => onChange(event.target.value)} />
      )}
      {field.help && <span className="t-small t-faint">{field.help}</span>}
    </div>
  );
}

/** Decisions first, supporting detail after, citations last. */
const FIELD_ORDER = ["severity", "urgency", "category", "action_code", "needs_isolation", "escalate"];
function orderedFields(output: Record<string, unknown>): [string, unknown][] {
  const rank = (name: string) => (FIELD_ORDER.includes(name) ? FIELD_ORDER.indexOf(name) : name === "sources" ? 99 : 50);
  return Object.entries(output).sort(([a], [b]) => rank(a) - rank(b) || a.localeCompare(b));
}

function ValueView({ name, value }: { name: string; value: unknown }) {
  if (value === null || value === undefined) return <span className="t-faint">not produced</span>;
  if (typeof value === "boolean") return <Badge tone={value && /escalate|isolation|hazard/.test(name) ? "error" : "neutral"}>{value ? "yes" : "no"}</Badge>;
  if (typeof value === "string" && TONE_WORDS[value]) return <Badge tone={TONE_WORDS[value]}>{value.replace(/_/g, " ")}</Badge>;
  if (Array.isArray(value)) {
    if (value.length === 0) return <span className="t-faint">none</span>;
    return (
      <ol style={{ margin: 0, paddingLeft: 18 }}>
        {value.map((item, index) => <li key={index}>{typeof item === "string" ? item : <code>{JSON.stringify(item)}</code>}</li>)}
      </ol>
    );
  }
  if (typeof value === "object") return <code style={{ overflowWrap: "anywhere" }}>{JSON.stringify(value)}</code>;
  return <span style={{ overflowWrap: "anywhere" }}>{String(value)}</span>;
}

function TraceView({ run }: { run: WorkflowRun }) {
  const [open, setOpen] = useState<string | null>(null);
  return (
    <div className="rows">
      {run.trace.map((step) => {
        const meta = STEP_LABEL[step.kind] ?? { label: step.kind, hint: "", icon: "note" };
        return (
          <div key={step.id} className="rowitem" style={{ flexDirection: "column", gap: 6 }}>
            <button className="row" style={{ gap: "var(--space-3)", background: "none", border: 0, padding: 0, font: "inherit", color: "inherit", cursor: "pointer", textAlign: "left" }}
              aria-expanded={open === step.id} onClick={() => setOpen(open === step.id ? null : step.id)}>
              <span className="avatar" style={{ width: 28, height: 28 }}><Icon name={meta.icon} small /></span>
              <span className="grow">
                <span className="row-title"><span>{step.id}</span><Badge tone={step.skipped ? "neutral" : step.kind === "llm" ? "info" : "success"}>{step.skipped ? "skipped" : meta.label}</Badge></span>
                <span className="t-small t-muted">{step.skipped ? "Its condition was not met." : step.note ?? meta.hint}</span>
              </span>
              <span className="t-small t-faint">{step.ms} ms</span>
            </button>
            {open === step.id && <pre className="excerpt" style={{ margin: 0, whiteSpace: "pre-wrap" }}>{JSON.stringify(step.output, null, 2)}</pre>}
          </div>
        );
      })}
    </div>
  );
}

export function FlowsPanel() {
  const [list, setList] = useState<Workflow[] | null>(null);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [forms, setForms] = useState<Record<string, Values>>({});
  const [run, setRun] = useState<WorkflowRun | null>(null);
  const [verdict, setVerdict] = useState<null | { same: boolean; changed: string[]; kept: number }>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [editing, setEditing] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);

  const load = useCallback(async () => {
    try {
      const all = await workflows.list();
      setList(all);
      setSelectedId((current) => current ?? all[0]?.id ?? null);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    }
  }, []);
  useEffect(() => { void load(); }, [load]);

  // The document-abstract workflow exists for the library's own use.
  const shown = useMemo(() => list?.filter((w) => w.id !== "document-abstract") ?? [], [list]);
  const selected = list?.find((w) => w.id === selectedId) ?? null;
  const values: Values = selected ? forms[selected.id] ?? initial(selected) : {};

  function setValue(name: string, next: string | boolean) {
    if (!selected) return;
    setForms((current) => ({ ...current, [selected.id]: { ...(current[selected.id] ?? initial(selected)), [name]: next } }));
  }

  function payload(): Record<string, unknown> {
    // Blank optional fields are left out so their defaults apply.
    return Object.fromEntries(Object.entries(values).filter(([, value]) => value !== ""));
  }

  async function execute(fresh: boolean) {
    if (!selected) return;
    setBusy(true);
    setError(null);
    const previous = fresh ? run : null;
    try {
      const result = await workflows.run(selected.id, payload(), fresh);
      // The decision field says how to feel: critical needs attention, ok is calm.
      const decision = String(result.output.severity ?? result.output.urgency ?? "");
      haptic(["critical", "immediate"].includes(decision) ? "error" : ["warning", "today"].includes(decision) ? "warning" : "success");
      setRun(result);
      if (previous && previous.digest === result.digest) {
        const names = Object.keys(result.output);
        const changed = names.filter((name) => JSON.stringify(previous.output[name]) !== JSON.stringify(result.output[name]));
        setVerdict({ same: changed.length === 0, changed, kept: names.length - changed.length });
      } else {
        setVerdict(null);
      }
    } catch (cause) {
      haptic("error");
      setError(cause instanceof Error ? cause.message : String(cause));
      setRun(null);
    } finally {
      setBusy(false);
    }
  }

  async function save() {
    try {
      const parsed = JSON.parse(editing ?? "");
      const saved = await workflows.save(parsed);
      setEditing(null);
      setSelectedId(saved.id);
      setError(null);
      await load();
    } catch (cause) {
      setError(cause instanceof SyntaxError ? `That is not valid JSON: ${cause.message}` : cause instanceof Error ? cause.message : String(cause));
    }
  }

  function curl(): string {
    const origin = MESH_URL.startsWith("http") ? MESH_URL : `${window.location.origin}${MESH_URL}`;
    return `curl -s -X POST ${origin}/workflows/${selected?.id}/run \\\n  -H 'Content-Type: application/json' \\\n  -d '${JSON.stringify({ inputs: payload() })}'`;
  }

  return (
    <Stack gap="var(--space-5)">
      <div className="page-head">
        <Stack gap="var(--space-1)">
          <h1>Workflows</h1>
          <Text muted>
            Fixed inputs and outputs. Decisions come from rules you can read, the model only writes text inside a schema,
            and asking the same question again gives the same answer.
          </Text>
        </Stack>
        <Button variant="secondary" onClick={() => { setEditing(NEW_TEMPLATE); setError(null); }}><Icon name="plus" small /> New workflow</Button>
      </div>

      {error && <div className="callout callout-error" role="alert">{error}</div>}

      {editing !== null && (
        <Card>
          <Stack gap="var(--space-3)">
            <Title>Workflow definition</Title>
            <Text size="small" muted>
              JSON with typed <code>inputs</code>, ordered <code>steps</code> (<code>rules</code>, <code>retrieve</code>, <code>llm</code>) and an
              <code> output</code> map. <code>{"{{name}}"}</code> reads an input or an earlier step. It is checked when you save and stored on this device.
            </Text>
            <TextArea value={editing} spellCheck={false} onChange={(event) => setEditing(event.target.value)}
              style={{ minHeight: 280, fontFamily: "var(--font-mono)", fontSize: 12.5 }} aria-label="Workflow JSON" />
            <div className="row" style={{ gap: "var(--space-2)" }}>
              <Button variant="primary" onClick={() => void save()}>Save workflow</Button>
              <Button variant="ghost" onClick={() => setEditing(null)}>Cancel</Button>
            </div>
          </Stack>
        </Card>
      )}

      {list && shown.length > 0 && (
        <div className="row wrap" style={{ gap: "var(--space-2)", alignItems: "stretch" }} role="tablist" aria-label="Workflows">
          {shown.map((workflow) => (
            <button key={workflow.id} role="tab" aria-selected={workflow.id === selectedId}
              className={`chip ${workflow.id === selectedId ? "active" : ""}`} style={{ padding: "7px 14px" }}
              onClick={() => { setSelectedId(workflow.id); setRun(null); setVerdict(null); setError(null); }}>
              <span>{workflow.name}</span>
              {!workflow.builtin && <Badge tone="neutral">custom</Badge>}
            </button>
          ))}
        </div>
      )}

      {selected && selected.id !== "document-abstract" && (
        <div className="grid-2" style={{ alignItems: "start" }}>
          <Card>
            <Stack gap="var(--space-4)">
              <Stack gap="var(--space-1)">
                <Title>{selected.name}</Title>
                <Text size="small" muted>{selected.description}</Text>
              </Stack>
              <div className="trace" aria-label="Steps">
                {selected.steps.map((step, index) => (
                  <span key={step.id} className="row" style={{ gap: 4 }}>
                    {index > 0 && <span className="trace-arrow">›</span>}
                    <span className={`trace-step ${step.kind === "llm" ? "active" : "done"}`} title={STEP_LABEL[step.kind]?.hint}>{STEP_LABEL[step.kind]?.label ?? step.kind}</span>
                  </span>
                ))}
              </div>
              {selected.inputs.map((field) => (
                <Field key={field.name} field={field} value={values[field.name] ?? ""} onChange={(next) => setValue(field.name, next)} />
              ))}
              <div className="row wrap" style={{ gap: "var(--space-2)" }}>
                <Button variant="primary" disabled={busy} onClick={() => void execute(false)}>
                  {busy ? <><Spinner /> Running…</> : <>Run <Icon name="send" small /></>}
                </Button>
                {EXAMPLES[selected.id] && <Button variant="ghost" onClick={() => setForms((c) => ({ ...c, [selected.id]: EXAMPLES[selected.id] }))}>Fill an example</Button>}
                {!selected.builtin && <Button variant="ghost" onClick={() => void workflows.remove(selected.id).then(() => { setSelectedId(null); return load(); })}>Delete</Button>}
              </div>
              <Text size="small" muted>
                Model steps stay {selected.privacy === "device" ? "on this device" : selected.privacy === "mesh" ? "inside your mesh" : "free to use the cloud"}.
              </Text>
            </Stack>
          </Card>

          <Stack gap="var(--space-3)">
            {!run && !busy && <Card><Text muted>The result appears here, with every step that produced it.</Text></Card>}
            {busy && !run && <Card><div className="row" style={{ gap: "var(--space-2)" }}><Spinner /><Text muted>Running the steps…</Text></div></Card>}
            {run && (
              <>
                <Card>
                  <Stack gap="var(--space-3)">
                    <div className="row wrap" style={{ justifyContent: "space-between", gap: "var(--space-2)" }}>
                      <Title>Result</Title>
                      <div className="row wrap" style={{ gap: 6 }}>
                        <Badge tone={run.cached ? "info" : "neutral"}>{run.cached ? "replayed from record" : `${run.took_ms} ms`}</Badge>
                        <span title="Hash of this exact output. Equal inputs give an equal hash."><Badge tone="neutral"><Icon name="shield" small /> {run.output_hash}</Badge></span>
                      </div>
                    </div>
                    <div className="stack" style={{ gap: 0 }}>
                      {orderedFields(run.output).map(([name, value]) => (
                        <div key={name} className="feed-item" style={{ gridTemplateColumns: "minmax(90px, 30%) 1fr", alignItems: "start" }}>
                          <span className="t-small t-muted">{name.replace(/_/g, " ")}</span>
                          <ValueView name={name} value={value} />
                        </div>
                      ))}
                    </div>
                    <div className="row wrap" style={{ gap: "var(--space-2)" }}>
                      <Button variant="secondary" disabled={busy} onClick={() => void execute(true)}><Icon name="retry" small /> Run again to verify</Button>
                      <Button variant="ghost" onClick={() => void navigator.clipboard?.writeText(curl()).then(() => { setCopied(true); setTimeout(() => setCopied(false), 1400); }).catch(() => {})}>
                        <Icon name={copied ? "check" : "copy"} small /> Copy as curl
                      </Button>
                    </div>
                    {verdict && (
                      <div className={`callout ${verdict.same ? "callout-success" : "callout-warning"}`} role="status">
                        {verdict.same
                          ? "Generated again from scratch: identical output, same hash."
                          : `Generated again from scratch: ${verdict.kept} of ${verdict.kept + verdict.changed.length} fields identical. Reworded: ${verdict.changed.map((n) => n.replace(/_/g, " ")).join(", ")}. Model wording can shift slightly between runs; asking the same question normally replays the recorded answer.`}
                      </div>
                    )}
                  </Stack>
                </Card>
                <Stack gap="var(--space-2)">
                  <span className="section-label">How it got there</span>
                  <TraceView run={run} />
                </Stack>
              </>
            )}
          </Stack>
        </div>
      )}

      {list && shown.length === 0 && <Card><Text muted>No workflows yet. Create one with “New workflow”.</Text></Card>}
    </Stack>
  );
}
