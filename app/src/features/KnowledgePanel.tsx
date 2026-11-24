import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { IS_ANDROID, capableHost, type ContextItem } from "../lib/mesh";
import { useMesh } from "../lib/useMesh";
import {
  formatSize,
  kindLabel,
  knowledge,
  timeAgo,
  type DomainMap,
  type KnowledgeSource,
  type Library,
  type Limit,
  type StarterPack,
} from "../lib/knowledge";
import { Badge, Button, Card, Input, Segmented, Spinner, Stack, Switch, Text, TextArea, Title } from "../design/components";
import { Icon } from "../design/icons";
import { haptic } from "../lib/haptics";
import type { Watch } from "../lib/watches";

/** "1.1 to 4.4 °C", "at most −17.8 °C", "at least 5 °C". */
function showLimit(limit: Limit): string {
  const unit = limit.kind === "humidity" ? "%" : " °C";
  const n = (v: number) => `${v < 0 ? "−" : ""}${Math.abs(v)}${unit}`;
  if (limit.min != null && limit.max != null) return `${n(limit.min)} to ${n(limit.max)}`;
  return limit.max != null ? `at most ${n(limit.max)}` : `at least ${n(limit.min!)}`;
}

/** A new watch with a limit's numbers, ready for a person to confirm. */
function draftFrom(limit: Limit): Partial<Watch> {
  return {
    name: limit.subject.charAt(0).toUpperCase() + limit.subject.slice(1),
    zone: limit.basis.source_title.replace(/\.[a-z0-9]+$/i, ""),
    kind: limit.kind,
    product: "other",
    min: limit.min,
    max: limit.max,
    sustain_minutes: 10,
    interval_s: 60,
    workflow: null,
    enabled: true,
    basis: limit.basis,
    source: { kind: "push" },
  };
}

type AddTab = "files" | "web" | "note";
type KindFilter = "all" | "file" | "photo" | "url" | "note";

interface QueueItem {
  id: string;
  name: string;
  state: "queued" | "reading" | "done" | "failed";
  detail?: string;
}

const KIND_ICON: Record<string, string> = { file: "file", photo: "scan", url: "globe", note: "note" };
const KIND_FILTERS: { value: KindFilter; label: string }[] = [
  { value: "all", label: "All" },
  { value: "file", label: "Files" },
  { value: "photo", label: "Photos" },
  { value: "url", label: "Web" },
  { value: "note", label: "Notes" },
];

/** Wrap the words of `query` that occur in `text` so the match is visible. */
function highlight(text: string, query: string): ReactNode[] {
  const words = [...new Set(query.toLowerCase().split(/[^\p{L}\p{N}]+/u).filter((word) => word.length > 2))];
  if (!words.length) return [text];
  const escaped = words.map((word) => word.replace(/[.*+?^${}()|[\]\\]/g, "\\$&").replace(/s$/, ""));
  const pattern = new RegExp(`(${escaped.join("|")})`, "giu");
  return text.split(pattern).map((part, index) => (index % 2 ? <mark key={index}>{part}</mark> : part));
}

function SourceRow({ source, onRemoved, onWatch }: { source: KnowledgeSource; onRemoved: () => void; onWatch?: (draft: Partial<Watch>) => void }) {
  const [preview, setPreview] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [limits, setLimits] = useState<Limit[] | null>(null);
  const [finding, setFinding] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function togglePreview() {
    if (preview !== null) return setPreview(null);
    setLoading(true);
    try {
      setPreview((await knowledge.body(source.id)).body);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setLoading(false);
    }
  }

  async function findLimits() {
    if (limits !== null) return setLimits(null);
    setFinding(true);
    setError(null);
    try {
      setLimits((await knowledge.limits(source.id)).limits);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setFinding(false);
    }
  }

  async function remove() {
    try {
      await knowledge.remove(source.id);
      onRemoved();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
      setConfirming(false);
    }
  }

  return (
    <div className="rowitem">
      <span className="avatar"><Icon name={KIND_ICON[source.kind] ?? "note"} /></span>
      <div className="body">
        <div className="row-title">
          <span>{source.title}</span>
          <Badge tone="neutral">{kindLabel(source.kind)}</Badge>
          {source.abstraction && <Badge tone="info">analysed</Badge>}
        </div>
        {source.abstraction && (
          <>
            <span className="t-small" style={{ overflowWrap: "anywhere" }}>{source.abstraction.summary}</span>
            <div className="row wrap" style={{ gap: 4 }}>
              {source.abstraction.topics.slice(0, 6).map((topic) => <Badge key={topic} tone="neutral">{topic}</Badge>)}
            </div>
          </>
        )}
        <span className="t-small t-muted" style={{ overflowWrap: "anywhere" }}>
          {source.kind !== "note" && <>{source.origin} · </>}
          {source.chunks} passage{source.chunks === 1 ? "" : "s"} · {formatSize(source.characters)}
          {source.author && <> · from {source.author}</>} · {timeAgo(source.updated_at)}
        </span>
        {error && <span className="t-small" style={{ color: "var(--error)" }}>{error}</span>}
        {preview !== null && (
          <div className="excerpt">{preview.slice(0, 4000)}{preview.length > 4000 ? "\n…" : ""}</div>
        )}
        {finding && <span className="t-small t-muted"><Spinner /> Reading the limits this document states…</span>}
        {limits !== null && (
          <div className="limits">
            {limits.length === 0 && <span className="t-small t-muted">No temperature or humidity limits found.</span>}
            {limits.map((limit, index) => (
              <div key={index} className="limit">
                <div className="row" style={{ gap: "var(--space-2)", alignItems: "baseline" }}>
                  <strong>{limit.subject}</strong>
                  <span className="limit-value">{showLimit(limit)}</span>
                  <span className="grow" />
                  {onWatch && <Button variant="ghost" onClick={() => onWatch(draftFrom(limit))}><Icon name="eye" small /> Watch this</Button>}
                </div>
                <span className="t-small t-muted limit-quote">“{limit.basis.quote}”</span>
              </div>
            ))}
            {limits.length > 0 && <span className="t-small t-faint">Each number was checked against the sentence it came from. Confirm before relying on it.</span>}
          </div>
        )}
      </div>
      <div className="actions">
        {confirming ? (
          <>
            <Button variant="danger" onClick={() => void remove()}>Remove everywhere</Button>
            <Button variant="ghost" onClick={() => setConfirming(false)}>Cancel</Button>
          </>
        ) : (
          <>
            <button className="icon-btn" onClick={() => void togglePreview()} aria-label={`Preview ${source.title}`} aria-expanded={preview !== null}>
              {loading ? <Spinner /> : <Icon name={preview !== null ? "x" : "eye"} small />}
            </button>
            <button className="icon-btn" onClick={() => void findLimits()} aria-label={`Find limits in ${source.title}`} aria-expanded={limits !== null} title="Find limits">
              {finding ? <Spinner /> : <Icon name="sliders" small />}
            </button>
            <button className="icon-btn" onClick={() => setConfirming(true)} aria-label={`Remove ${source.title}`}>
              <Icon name="trash" small />
            </button>
          </>
        )}
      </div>
    </div>
  );
}

export function KnowledgePanel({ onWatch }: { onWatch?: (draft: Partial<Watch>) => void } = {}) {
  const { snapshot } = useMesh();
  const [library, setLibrary] = useState<Library | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [tab, setTab] = useState<AddTab>("files");
  const [queue, setQueue] = useState<QueueItem[]>([]);
  const [dragging, setDragging] = useState(false);
  const [url, setUrl] = useState("");
  const [title, setTitle] = useState("");
  const [body, setBody] = useState("");
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [filter, setFilter] = useState("");
  // On a phone the topic list starts at two rows.
  const [allTopics, setAllTopics] = useState(false);
  const [kind, setKind] = useState<KindFilter>("all");
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<ContextItem[] | null>(null);
  const [syncing, setSyncing] = useState(false);
  const [domains, setDomains] = useState<DomainMap | null>(null);
  const [packs, setPacks] = useState<StarterPack[]>([]);
  const [showGlossary, setShowGlossary] = useState(false);
  const [glossaryFilter, setGlossaryFilter] = useState("");
  const fileRef = useRef<HTMLInputElement>(null);
  const cameraRef = useRef<HTMLInputElement>(null);
  const [describePhotos, setDescribePhotos] = useState(true);
  const queueFailed = useRef(false);
  const folderRef = useRef<HTMLInputElement>(null);

  const load = useCallback(async () => {
    try {
      const [list, map, available] = await Promise.all([knowledge.list(), knowledge.domains(), knowledge.packs().catch(() => ({ packs: [] }))]);
      setLibrary(list);
      setDomains(map.domains);
      setPacks(available.packs);
      setError(null);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    }
  }, []);

  // The digest changes whenever any device adds or removes a source, so a
  // change made on the phone appears here as soon as it replicates.
  const digest = snapshot?.knowledge?.digest;
  const peerState = snapshot?.peers.map((peer) => `${peer.online}${peer.knowledge_synced}`).join();
  useEffect(() => { void load(); }, [load, digest, peerState]);

  const analysis = library?.analysis;
  // Follow the local model's progress while it works through the library.
  useEffect(() => {
    if (!analysis?.running) return;
    const timer = setInterval(() => void load(), 2500);
    return () => clearInterval(timer);
  }, [analysis?.running, load]);

  const ocrEngine = snapshot?.me.ocr ?? null;
  const ocrPeer = snapshot?.peers.find((peer) => peer.online && peer.ocr);
  const visionEngine = snapshot?.me.vision ?? null;
  const visionPeer = snapshot?.peers.find((peer) => peer.online && peer.vision);
  const host = snapshot ? capableHost(snapshot) : null;

  async function ingestFiles(files: File[]) {
    // Folder picks include hidden files such as .DS_Store; skip them.
    const picked = files.filter((file) => !file.name.startsWith("."));
    if (!picked.length) return;
    const items: QueueItem[] = picked.map((file) => ({ id: crypto.randomUUID(), name: file.webkitRelativePath || file.name, state: "queued" }));
    setQueue((current) => [...items, ...current].slice(0, 200));
    const mark = (id: string, change: Partial<QueueItem>) =>
      setQueue((current) => current.map((item) => (item.id === id ? { ...item, ...change } : item)));
    queueFailed.current = false;
    for (const [index, file] of picked.entries()) {
      const id = items[index].id;
      mark(id, { state: "reading" });
      try {
        const result = await knowledge.addFile(file, describePhotos && Boolean(visionEngine || visionPeer));
        if (result.error) queueFailed.current = true;
        mark(id, result.error
          ? { state: "failed", detail: result.error }
          : { state: "done", detail: `${result.source?.chunks ?? 0} passage${result.source?.chunks === 1 ? "" : "s"}` });
      } catch (cause) {
        queueFailed.current = true;
        mark(id, { state: "failed", detail: cause instanceof Error ? cause.message : String(cause) });
      }
    }
    haptic(items.length && queueFailed.current ? "error" : "success");
    void load();
  }

  async function run(task: () => Promise<string>) {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      setNotice(await task());
      await load();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  }

  async function search() {
    if (!query.trim()) return setResults(null);
    try {
      setResults((await knowledge.search(query.trim(), 6)).results);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    }
  }

  async function syncNow() {
    setSyncing(true);
    try {
      const { pulled } = await knowledge.sync();
      setNotice(pulled ? `Pulled ${pulled} change${pulled === 1 ? "" : "s"} from paired devices` : "Already up to date");
      await load();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setSyncing(false);
    }
  }

  const sources = library?.sources ?? [];
  const visible = useMemo(() => {
    const needle = filter.trim().toLowerCase();
    return sources.filter((source) =>
      (kind === "all" || source.kind === kind)
      && (!needle || `${source.title} ${source.origin} ${source.author} ${source.abstraction?.topics.join(" ") ?? ""}`.toLowerCase().includes(needle)));
  }, [sources, filter, kind]);
  const glossary = useMemo(() => {
    const needle = glossaryFilter.trim().toLowerCase();
    return (domains?.glossary ?? []).filter((entry) => !needle || `${entry.term} ${entry.definition}`.toLowerCase().includes(needle));
  }, [domains, glossaryFilter]);
  const starter = packs.find((pack) => pack.installed < pack.documents);
  const pending = queue.filter((item) => item.state === "queued" || item.state === "reading").length;

  return (
    <Stack gap="var(--space-5)">
      <div className="page-head">
        <Stack gap="var(--space-1)">
          <h1>Library</h1>
          <Text muted>
            Every device keeps a full copy and paired devices sync automatically, so answers are grounded in the same
            sources everywhere, online or not.
          </Text>
        </Stack>
        <Button variant="secondary" onClick={() => void syncNow()} disabled={syncing || !library?.replicas.some((r) => r.online)}>
          <Icon name="sync" small /> {syncing ? "Syncing…" : "Sync now"}
        </Button>
      </div>

      {error && <div className="callout callout-error" role="alert">{error}</div>}
      {notice && <div className="callout callout-success" role="status">{notice}</div>}

      <div className="grid-stats">
        <div className="stat"><span className="t-small t-muted">Sources</span><span className="stat-value">{library?.stats.sources ?? "–"}</span></div>
        <div className="stat"><span className="t-small t-muted">Passages indexed</span><span className="stat-value">{library?.stats.chunks ?? "–"}</span></div>
        <div className="stat"><span className="t-small t-muted">Text</span><span className="stat-value">{library ? formatSize(library.stats.characters).replace(" chars", "") : "–"}</span></div>
        <div className="stat">
          <span className="t-small t-muted">Copies</span>
          <div className="row wrap" style={{ gap: 6, paddingTop: 4 }}>
            <Badge tone="success">{snapshot?.me.name ?? "this device"}</Badge>
            {library?.replicas.map((replica) => (
              <Badge key={replica.node_id} tone={!replica.online ? "neutral" : replica.in_sync ? "success" : "warning"}>
                {replica.name} · {!replica.online ? "offline" : replica.in_sync ? "in sync" : replica.in_sync === false ? "syncing" : "older app"}
              </Badge>
            ))}
          </div>
        </div>
      </div>

      {starter && (
        <Card>
          <div className="row wrap" style={{ gap: "var(--space-3)", justifyContent: "space-between" }}>
            <Stack gap="var(--space-1)" className="grow">
              <Title>{starter.name}</Title>
              <Text size="small" muted>{starter.description}</Text>
              <Text size="small" muted>
                {starter.documents} written reference documents. The local model then reads them and maps their topics and terms. Edit or remove any of them later.
              </Text>
            </Stack>
            <Button variant="primary" disabled={busy}
              onClick={() => void run(async () => `Installed ${(await knowledge.seed(starter.id)).installed} documents. The local model is analysing them now.`)}>
              {starter.installed ? "Install the rest" : "Install starter pack"}
            </Button>
          </div>
        </Card>
      )}

      {library && (analysis?.running || (domains?.pending ?? 0) > 0) && (
        <div className="callout" role="status">
          <div className="analysis-bar">
            {analysis?.running ? <Spinner /> : <Icon name="bolt" small />}
            <span className="grow">
              {analysis?.running
                ? `Reading sources with the local model: ${analysis.done} of ${analysis.total}${analysis.failed ? `, ${analysis.failed} failed` : ""}.`
                : `${domains?.pending} source${domains?.pending === 1 ? " has" : "s have"} not been analysed. Analysis adds a summary, topics and key terms, which also helps retrieval.`}
              <span className="t-small t-muted" style={{ display: "block" }}>
                {host
                  ? `Runs on ${host.node} · ${host.model}${host.remote ? " (a connected device, because it has the strongest model that passed the format check)" : ""}.`
                  : "No model has passed the format check yet, so documents can't be summarised. Connect a device with a stronger model."}
              </span>
              {!analysis?.running && analysis?.last_error && <span className="t-small t-muted"> Last attempt: {analysis.last_error}</span>}
            </span>
            {!analysis?.running && (
              <Button variant="secondary" disabled={!host} onClick={() => void run(async () => { const { queued } = await knowledge.analyse(); return queued ? `Analysing ${queued} sources in the background.` : "Nothing to analyse."; })}>
                Analyse now
              </Button>
            )}
          </div>
        </div>
      )}

      {domains && domains.analysed > 0 && (
        <Card>
          <Stack gap="var(--space-3)">
            <div className="row wrap" style={{ justifyContent: "space-between", gap: "var(--space-2)" }}>
              <Title>What your library covers</Title>
              <div className="row wrap" style={{ gap: 6 }}>
                <Badge tone="neutral">{domains.analysed} analysed</Badge>
                <button className="chip" disabled={analysis?.running}
                  onClick={() => void run(async () => { await knowledge.analyse(true); return "Re-analysing every source in the background."; })}>
                  <Icon name="retry" small /><span>Re-analyse all</span>
                </button>
              </div>
            </div>
            <div className={`row wrap chips ${allTopics ? "" : "chips-collapsed"}`} style={{ gap: 6 }}>
              {domains.topics.slice(0, 40).map((entry) => (
                <button key={entry.topic} className={`chip ${filter.toLowerCase() === entry.topic.toLowerCase() ? "active" : ""}`}
                  title={entry.sources.join(", ")} onClick={() => { setFilter(filter.toLowerCase() === entry.topic.toLowerCase() ? "" : entry.topic); setKind("all"); }}>
                  <span>{entry.topic}</span>
                  {entry.sources.length > 1 && <span className="t-faint">{entry.sources.length}</span>}
                </button>
              ))}
            </div>
            {domains.topics.length > 8 && (
              <button className="chip phone-only" style={{ alignSelf: "flex-start" }} onClick={() => setAllTopics((v) => !v)}>
                {allTopics ? "Show fewer" : `Show all ${Math.min(40, domains.topics.length)} topics`}
              </button>
            )}
            {domains.glossary.length > 0 && (
              <div className="stack" style={{ gap: "var(--space-2)" }}>
                <button className="chip" style={{ alignSelf: "flex-start" }} aria-expanded={showGlossary} onClick={() => setShowGlossary((open) => !open)}>
                  <Icon name="note" small /><span>Glossary · {domains.glossary.length} terms</span>
                </button>
                {showGlossary && (
                  <>
                    <Input placeholder="Search terms…" value={glossaryFilter} aria-label="Search glossary" onChange={(event) => setGlossaryFilter(event.target.value)} />
                    <div className="rows" style={{ maxHeight: 320, overflowY: "auto" }}>
                      {glossary.slice(0, 80).map((entry) => (
                        <div key={entry.term} className="rowitem" style={{ padding: "var(--space-2) var(--space-4)" }}>
                          <div className="body">
                            <span style={{ fontWeight: 500 }}>{entry.term}</span>
                            <span className="t-small t-muted">{entry.definition}</span>
                            <span className="t-small t-faint">{entry.source}</span>
                          </div>
                        </div>
                      ))}
                      {glossary.length === 0 && <div className="rowitem"><Text muted>No term matches.</Text></div>}
                    </div>
                  </>
                )}
              </div>
            )}
          </Stack>
        </Card>
      )}

      <Card>
        <Stack gap="var(--space-4)">
          <div className="tabs" role="tablist">
            {([["files", "Files", "upload"], ["web", "Web page", "globe"], ["note", "Note", "note"]] as const).map(([id, label, icon]) => (
              <button key={id} role="tab" aria-selected={tab === id} className={`tab ${tab === id ? "active" : ""}`} onClick={() => setTab(id)}>
                <Icon name={icon} small /> {label}
              </button>
            ))}
          </div>

          {tab === "files" && (
            <Stack gap="var(--space-3)">
              <input ref={fileRef} type="file" multiple hidden
                onChange={(event) => { void ingestFiles(Array.from(event.target.files ?? [])); event.target.value = ""; }} />
              <input ref={cameraRef} type="file" accept="image/*" capture="environment" hidden
                onChange={(event) => { void ingestFiles(Array.from(event.target.files ?? [])); event.target.value = ""; }} />
              <input ref={folderRef} type="file" multiple hidden {...({ webkitdirectory: "" } as object)}
                onChange={(event) => { void ingestFiles(Array.from(event.target.files ?? [])); event.target.value = ""; }} />
              <div className={`dropzone ${dragging ? "dragging" : ""}`} role="button" tabIndex={0}
                onClick={() => fileRef.current?.click()}
                onKeyDown={(event) => (event.key === "Enter" || event.key === " ") && fileRef.current?.click()}
                onDragOver={(event) => { event.preventDefault(); setDragging(true); }}
                onDragLeave={() => setDragging(false)}
                onDrop={(event) => {
                  event.preventDefault();
                  setDragging(false);
                  void ingestFiles(Array.from(event.dataTransfer.files));
                }}>
                <Icon name="upload" />
                <Text>{IS_ANDROID ? "Tap to choose files" : "Drop files here, or click to choose"}</Text>
                <Text size="small" muted>PDF, Word, PowerPoint, Excel, OpenDocument, EPUB, RTF, HTML, Markdown, CSV, JSON, code, any other text, and scans or photos of text</Text>
              </div>
              <Text size="small" muted>
                {ocrEngine
                  ? `Scans and photos are read on this device with ${ocrEngine}.`
                  : ocrPeer
                    ? `Scans and photos are read on ${ocrPeer.name} (${ocrPeer.ocr}), a connected device.`
                    : "No connected device can read scans or photos yet."}
                {visionEngine
                  ? ` Photos are described on this device by ${visionEngine}.`
                  : visionPeer
                    ? ` Photos are described on ${visionPeer.name} (${visionPeer.vision}).`
                    : ""}
              </Text>
              <div className="row wrap" style={{ gap: "var(--space-2)" }}>
                <Button variant="secondary" onClick={() => cameraRef.current?.click()}><Icon name="scan" small /> Take a photo</Button>
                {!IS_ANDROID && <Button variant="ghost" onClick={() => folderRef.current?.click()}><Icon name="folder" small /> Add a whole folder</Button>}
              </div>
              {(visionEngine || visionPeer) && (
                <Switch checked={describePhotos} onChange={setDescribePhotos} label="Describe photos"
                  description={`${visionEngine ?? visionPeer?.vision} says what each photo shows, in addition to reading any text in it.`} />
              )}
              {queue.length > 0 && (
                <Stack gap="0">
                  <div className="row" style={{ justifyContent: "space-between" }}>
                    <span className="section-label">{pending ? `Reading ${pending} file${pending === 1 ? "" : "s"}…` : "Recent uploads"}</span>
                    {!pending && <Button variant="ghost" onClick={() => setQueue([])}>Clear</Button>}
                  </div>
                  {queue.slice(0, 12).map((item) => (
                    <div key={item.id} className="queue-item">
                      {item.state === "reading" ? <Spinner />
                        : <span style={{ color: item.state === "done" ? "var(--success)" : item.state === "failed" ? "var(--error)" : "var(--fg-faint)" }}>
                            <Icon name={item.state === "done" ? "check" : item.state === "failed" ? "x" : "file"} small />
                          </span>}
                      <span className="name">{item.name}</span>
                      <span className="t-small" style={{ color: item.state === "failed" ? "var(--error)" : "var(--fg-muted)", textAlign: "right", maxWidth: "60%" }}>
                        {item.detail ?? (item.state === "queued" ? "waiting" : "")}
                      </span>
                    </div>
                  ))}
                  {queue.length > 12 && <Text size="small" muted>and {queue.length - 12} more</Text>}
                </Stack>
              )}
            </Stack>
          )}

          {tab === "web" && (
            <Stack gap="var(--space-2)">
              <div className="chat-input-row">
                <Input type="url" inputMode="url" placeholder="https://example.com/manual.pdf" value={url} aria-label="Web address"
                  onChange={(event) => setUrl(event.target.value)}
                  onKeyDown={(event) => event.key === "Enter" && url.trim() && !busy && void run(async () => {
                    const { source } = await knowledge.addUrl(url.trim());
                    setUrl("");
                    return `Added “${source.title}” (${source.chunks} passage${source.chunks === 1 ? "" : "s"})`;
                  })} />
                <Button variant="primary" disabled={!url.trim() || busy}
                  onClick={() => void run(async () => {
                    const { source } = await knowledge.addUrl(url.trim());
                    setUrl("");
                    return `Added “${source.title}” (${source.chunks} passage${source.chunks === 1 ? "" : "s"})`;
                  })}>
                  {busy ? "Fetching…" : "Fetch"}
                </Button>
              </div>
              <Text size="small" muted>This device downloads the page or document once and keeps the readable text. Fetching the same address again refreshes it.</Text>
            </Stack>
          )}

          {tab === "note" && (
            <Stack gap="var(--space-2)">
              <Input placeholder="Title" value={title} aria-label="Note title" onChange={(event) => setTitle(event.target.value)} />
              <TextArea placeholder="Paste a procedure, transcript, or reference text…" value={body} aria-label="Note text"
                style={{ minHeight: 120 }} onChange={(event) => setBody(event.target.value)} />
              <div>
                <Button variant="primary" disabled={!title.trim() || !body.trim() || busy}
                  onClick={() => void run(async () => {
                    await knowledge.addNote(title.trim(), body);
                    setTitle("");
                    setBody("");
                    return "Note added";
                  })}>
                  Add note
                </Button>
              </div>
              <Text size="small" muted>Saving a note with an existing title replaces it.</Text>
            </Stack>
          )}
        </Stack>
      </Card>

      <Card>
        <Stack gap="var(--space-3)">
          <Title>Test retrieval</Title>
          <div className="chat-input-row">
            <Input placeholder="What would the model be shown for this question?" value={query} aria-label="Retrieval query"
              onChange={(event) => setQuery(event.target.value)} onKeyDown={(event) => event.key === "Enter" && void search()} />
            <Button variant="secondary" onClick={() => void search()} disabled={!query.trim()}><Icon name="search" small /> Search</Button>
          </div>
          {results?.length === 0 && <Text size="small" muted>Nothing in your documents matches. The answer would not have sources.</Text>}
          {results?.map((result, index) => (
            <Stack key={index} gap="var(--space-1)">
              <div className="row" style={{ gap: "var(--space-2)" }}>
                <span className="scorebar" title={`Relevance ${Math.round(result.score * 100)}%`}><span style={{ width: `${Math.round(result.score * 100)}%` }} /></span>
                <Text size="small">{result.title}</Text>
                <Text size="small" muted>{Math.round(result.score * 100)}%</Text>
              </div>
              <div className="excerpt">{highlight(result.body.slice(0, 600), query)}{result.body.length > 600 ? "…" : ""}</div>
            </Stack>
          ))}
        </Stack>
      </Card>

      <Stack gap="var(--space-3)">
        <div className="row wrap" style={{ gap: "var(--space-3)", justifyContent: "space-between" }}>
          <Title>Sources ({visible.length}{visible.length !== sources.length ? ` of ${sources.length}` : ""})</Title>
          <div className="row wrap" style={{ gap: "var(--space-2)" }}>
            <Segmented value={kind} options={KIND_FILTERS} onChange={setKind} label="Source type" />
            <div style={{ width: 200 }}><Input placeholder="Filter…" value={filter} aria-label="Filter sources" onChange={(event) => setFilter(event.target.value)} /></div>
          </div>
        </div>
        {sources.length === 0 && library && (
          <Card><Text muted>Nothing here yet. Add a file, a web page or a note above and it will appear on every paired device.</Text></Card>
        )}
        {visible.length > 0 && (
          <div className="rows">
            {visible.map((source) => <SourceRow key={source.id} source={source} onRemoved={() => void load()} onWatch={onWatch} />)}
          </div>
        )}
        {sources.length > 0 && visible.length === 0 && <Text muted>No source matches this filter.</Text>}
      </Stack>
    </Stack>
  );
}
