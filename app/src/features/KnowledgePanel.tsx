import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { IS_ANDROID } from "../lib/mesh";
import { useMesh } from "../lib/useMesh";
import {
  formatSize,
  kindLabel,
  knowledge,
  timeAgo,
  type KnowledgeSource,
  type Library,
} from "../lib/knowledge";
import { Badge, Button, Card, Input, Segmented, Spinner, Stack, Switch, Text, TextArea, Title } from "../design/components";
import { Icon } from "../design/icons";
import { haptic } from "../lib/haptics";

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

function SourceRow({ source, onRemoved }: { source: KnowledgeSource; onRemoved: () => void }) {
  const [preview, setPreview] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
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
        </div>
        <span className="t-small t-muted" style={{ overflowWrap: "anywhere" }}>
          {source.kind !== "note" && <>{source.origin} · </>}
          {source.chunks} passage{source.chunks === 1 ? "" : "s"} · {formatSize(source.characters)}
          {source.author && <> · from {source.author}</>} · {timeAgo(source.updated_at)}
        </span>
        {error && <span className="t-small" style={{ color: "var(--error)" }}>{error}</span>}
        {preview !== null && (
          <div className="excerpt">{preview.slice(0, 4000)}{preview.length > 4000 ? "\n…" : ""}</div>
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
            <button className="icon-btn" onClick={() => setConfirming(true)} aria-label={`Remove ${source.title}`}>
              <Icon name="trash" small />
            </button>
          </>
        )}
      </div>
    </div>
  );
}

export function KnowledgePanel() {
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
  const [kind, setKind] = useState<KindFilter>("all");
  const [syncing, setSyncing] = useState(false);
  const fileRef = useRef<HTMLInputElement>(null);
  const cameraRef = useRef<HTMLInputElement>(null);
  const [describePhotos, setDescribePhotos] = useState(true);
  const queueFailed = useRef(false);
  const folderRef = useRef<HTMLInputElement>(null);

  const load = useCallback(async () => {
    try {
      setLibrary(await knowledge.list());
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

  const ocrEngine = snapshot?.me.ocr ?? null;
  const ocrPeer = snapshot?.peers.find((peer) => peer.online && peer.ocr);
  const visionEngine = snapshot?.me.vision ?? null;
  const visionPeer = snapshot?.peers.find((peer) => peer.online && peer.vision);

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
      && (!needle || `${source.title} ${source.origin} ${source.author}`.toLowerCase().includes(needle)));
  }, [sources, filter, kind]);
  const pending = queue.filter((item) => item.state === "queued" || item.state === "reading").length;

  return (
    <Stack gap="var(--space-5)">
      <div className="page-head">
        <Stack gap="var(--space-1)">
          <h1>Library</h1>
          <Text muted>
            Documents you add here are copied to every paired device, so answers can use them online or not.
          </Text>
        </Stack>
        <Button variant="secondary" onClick={() => void syncNow()} disabled={syncing || !library?.replicas.some((r) => r.online)}>
          <Icon name="sync" small /> {syncing ? "Syncing…" : "Sync now"}
        </Button>
      </div>

      {error && <div className="callout callout-error" role="alert">{error}</div>}
      {notice && <div className="callout callout-success" role="status">{notice}</div>}

      <div className="row wrap" style={{ gap: 6 }}>
        <span className="t-small t-muted">Copies on</span>
        <Badge tone="success">{snapshot?.me.name ?? "this device"}</Badge>
        {library?.replicas.map((replica) => (
          <Badge key={replica.node_id} tone={!replica.online ? "neutral" : replica.in_sync ? "success" : "warning"}>
            {replica.name} · {!replica.online ? "offline" : replica.in_sync ? "in sync" : replica.in_sync === false ? "syncing" : "older app"}
          </Badge>
        ))}
      </div>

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
              <TextArea placeholder="Paste or write anything…" value={body} aria-label="Note text"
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
            {visible.map((source) => <SourceRow key={source.id} source={source} onRemoved={() => void load()} />)}
          </div>
        )}
        {sources.length > 0 && visible.length === 0 && <Text muted>No source matches this filter.</Text>}
      </Stack>
    </Stack>
  );
}
