import { useState } from "react";
import { useTheme } from "./design/theme";
import { Icon } from "./design/icons";
import { Dashboard } from "./features/Dashboard";
import { InferencePanel } from "./features/InferencePanel";
import { KnowledgePanel } from "./features/KnowledgePanel";
import { MeshPanel } from "./features/MeshPanel";
import { FlowsPanel } from "./features/FlowsPanel";
import { PairRequestBanner } from "./features/PairRequestBanner";
import { WatchPanel } from "./features/WatchPanel";
import { EquipmentPanel } from "./features/EquipmentPanel";
import { AlertBanner } from "./features/AlertBanner";
import { MeshProvider, useMesh } from "./lib/useMesh";
import { haptic } from "./lib/haptics";
import { ServerProvider } from "./lib/server";
import { ServerControl } from "./features/ServerControl";
import { Sheet } from "./design/Sheet";
import { IntegrationsPanel } from "./features/IntegrationsPanel";
import type { Watch } from "./lib/watches";

type View = "inference" | "watch" | "equipment" | "knowledge" | "flows" | "mesh" | "integrations" | "overview";

const NAV: { id: View; label: string; icon: string }[] = [
  { id: "inference", label: "Ask", icon: "chat" },
  { id: "watch", label: "Watch", icon: "eye" },
  { id: "equipment", label: "Equipment", icon: "bolt" },
  { id: "knowledge", label: "Library", icon: "library" },
  { id: "flows", label: "Flows", icon: "flow" },
  { id: "mesh", label: "Devices", icon: "mesh" },
  { id: "integrations", label: "Integrations", icon: "link" },
  { id: "overview", label: "Overview", icon: "overview" },
];

/** On a phone the bar holds four sections; the rest sit under More. */
const PRIMARY: View[] = ["inference", "watch", "knowledge", "mesh"];
const MORE: { id: View; detail: string }[] = [
  { id: "equipment", detail: "Things this device can sense and control, and who may use them" },
  { id: "flows", detail: "Workflows with fixed inputs and checked outputs" },
  { id: "integrations", detail: "Send alerts to other apps, and let AI assistants connect" },
  { id: "overview", detail: "Model checks, the hub and a record of what happened" },
];

/** The phone's bottom bar: icons, with the open section's name in a pill. */
function TabBar({ view, setView }: { view: View; setView: (next: View) => void }) {
  const { snapshot } = useMesh();
  const [more, setMore] = useState(false);
  const alerting = (snapshot?.alerts ?? []).some((alert) => !alert.acked_at);
  const inMore = MORE.find((item) => item.id === view);
  const current = NAV.find((item) => item.id === view);
  const tab = (item: { id: View; label: string; icon: string }) => {
    const active = view === item.id;
    return (
      <button key={item.id} className={active ? "active" : ""} aria-label={item.label} aria-current={active ? "page" : undefined} onClick={() => setView(item.id)}>
        <span className="tab-pill">
          <span className="tab-icon"><Icon name={item.icon} />{item.id === "watch" && alerting && <span className="tab-dot" aria-label="alert open" />}</span>
          {active && <span className="tab-label">{item.label}</span>}
        </span>
      </button>
    );
  };
  return (
    <>
      <nav className="tabbar" aria-label="Sections">
        {NAV.filter((item) => PRIMARY.includes(item.id)).map(tab)}
        <button className={inMore ? "active" : ""} aria-label={inMore ? `${current?.label}, more sections` : "More sections"} aria-haspopup="dialog" onClick={() => setMore(true)}>
          <span className="tab-pill">
            <span className="tab-icon"><Icon name={inMore ? current?.icon ?? "more" : "more"} /></span>
            {inMore && <span className="tab-label">{current?.label}</span>}
          </span>
        </button>
      </nav>
      {more && (
        <Sheet title="More" onClose={() => setMore(false)}>
          <div className="more-list">
            {MORE.map((item) => {
              const nav = NAV.find((n) => n.id === item.id)!;
              return (
                <button key={item.id} className={`more-item ${view === item.id ? "active" : ""}`} onClick={() => { setView(item.id); setMore(false); }}>
                  <span className="more-icon"><Icon name={nav.icon} /></span>
                  <span className="grow" style={{ minWidth: 0 }}>
                    <span className="more-name">{nav.label}</span>
                    <span className="t-small t-muted">{item.detail}</span>
                  </span>
                </button>
              );
            })}
          </div>
        </Sheet>
      )}
    </>
  );
}

function StatusStrip({ onOpen }: { onOpen: (view: View) => void }) {
  const { snapshot, live } = useMesh();
  const online = snapshot?.peers.filter((peer) => peer.online).length ?? 0;
  return (
    <div className="status-strip">
      <button className="status-pill" onClick={() => onOpen("mesh")}
        title={live ? "Live updates connected" : "Reconnecting…"}>
        <span className={`live-dot ${live ? "" : "idle"}`} />
        {snapshot ? <><strong>{online}</strong> of {snapshot.peers.length} devices</> : "offline"}
      </button>
      {snapshot?.knowledge && (
        <button className="status-pill optional" onClick={() => onOpen("knowledge")} title="Shared source library">
          <strong>{snapshot.knowledge.sources}</strong> sources
        </button>
      )}
    </div>
  );
}

function Shell() {
  // The section lives in the URL hash so a reload keeps the current screen.
  const [view, setViewState] = useState<View>(() => {
    const fromHash = window.location.hash.slice(1) as View;
    return NAV.some((item) => item.id === fromHash) ? fromHash : "inference";
  });
  const setView = (next: View) => {
    if (next !== view) haptic("selection");
    window.history.replaceState(null, "", `#${next}`);
    setViewState(next);
  };
  const { theme, toggle } = useTheme();
  // Set when a device's sheet says "Ask on this device"; the chat picks it up.
  const [askTarget, setAskTarget] = useState<string | null>(null);
  const [watchDraft, setWatchDraft] = useState<Partial<Watch> | null>(null);

  return (
    <div className="app">
      <header className="topbar">
        <span className="brand">inferN</span>
        <nav className="nav grow" aria-label="Sections">
          {NAV.map((item) => (
            <button key={item.id} className={`nav-item ${view === item.id ? "active" : ""}`}
              aria-current={view === item.id ? "page" : undefined} onClick={() => setView(item.id)}>
              <Icon name={item.icon} small /> {item.label}
            </button>
          ))}
        </nav>
        <ServerControl />
        <StatusStrip onOpen={setView} />
        <button className="icon-btn" onClick={toggle} aria-label={`Switch to ${theme === "light" ? "dark" : "light"} theme`}>
          <Icon name={theme === "light" ? "moon" : "sun"} />
        </button>
      </header>

      <main className={`main ${view === "inference" ? "fill" : ""}`}>
        <div className={`main-inner ${view === "inference" ? "" : "wide"}`}>
          {view === "overview" && <Dashboard />}
          {view === "inference" && <InferencePanel onOpenLibrary={() => setView("knowledge")} askTarget={askTarget} onAskTargetUsed={() => setAskTarget(null)} />}
          {view === "watch" && <WatchPanel draft={watchDraft} onDraftUsed={() => setWatchDraft(null)} />}
          {view === "equipment" && <EquipmentPanel />}
          {view === "knowledge" && <KnowledgePanel onWatch={(draft) => { setWatchDraft(draft); setView("watch"); }} />}
          {view === "flows" && <FlowsPanel />}
          {view === "integrations" && <IntegrationsPanel />}
          {view === "mesh" && <MeshPanel onAskOn={(nodeId) => { setAskTarget(nodeId); setView("inference"); }} />}
        </div>
      </main>

      <PairRequestBanner />
      <AlertBanner onOpen={() => setView("watch")} />

      <TabBar view={view} setView={setView} />
    </div>
  );
}

/** Starting or stopping the server refreshes every screen's view of the node. */
function WithServer() {
  const { refresh } = useMesh();
  return (
    <ServerProvider onChange={() => void refresh()}>
      <Shell />
    </ServerProvider>
  );
}

export default function App() {
  return (
    <MeshProvider>
      <WithServer />
    </MeshProvider>
  );
}
