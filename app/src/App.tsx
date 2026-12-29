import { useState } from "react";
import { useTheme } from "./design/theme";
import { Icon } from "./design/icons";
import { InferencePanel } from "./features/InferencePanel";
import { KnowledgePanel } from "./features/KnowledgePanel";
import { MeshPanel } from "./features/MeshPanel";
import { PairRequestBanner } from "./features/PairRequestBanner";
import { MeshProvider, useMesh } from "./lib/useMesh";
import { haptic } from "./lib/haptics";
import { ServerProvider } from "./lib/server";
import { ServerControl } from "./features/ServerControl";

type View = "inference" | "knowledge" | "mesh";

const NAV: { id: View; label: string; icon: string }[] = [
  { id: "inference", label: "Ask", icon: "chat" },
  { id: "knowledge", label: "Library", icon: "library" },
  { id: "mesh", label: "Devices", icon: "mesh" },
];

/** The phone's bottom bar: icons, with the open section's name in a pill. */
function TabBar({ view, setView }: { view: View; setView: (next: View) => void }) {
  return (
    <nav className="tabbar" aria-label="Sections">
      {NAV.map((item) => {
        const active = view === item.id;
        return (
          <button key={item.id} className={active ? "active" : ""} aria-label={item.label} aria-current={active ? "page" : undefined} onClick={() => setView(item.id)}>
            <span className="tab-pill">
              <span className="tab-icon"><Icon name={item.icon} /></span>
              {active && <span className="tab-label">{item.label}</span>}
            </span>
          </button>
        );
      })}
    </nav>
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
          {view === "inference" && <InferencePanel onOpenLibrary={() => setView("knowledge")} askTarget={askTarget} onAskTargetUsed={() => setAskTarget(null)} />}
          {view === "knowledge" && <KnowledgePanel />}
          {view === "mesh" && <MeshPanel onAskOn={(nodeId) => { setAskTarget(nodeId); setView("inference"); }} />}
        </div>
      </main>

      <PairRequestBanner />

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
