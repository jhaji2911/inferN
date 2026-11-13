import { useState } from "react";
import { useTheme } from "./design/theme";
import { Button, Text } from "./design/components";
import { Dashboard } from "./features/Dashboard";
import { InferencePanel } from "./features/InferencePanel";
import { KnowledgePanel } from "./features/KnowledgePanel";
import { MeshPanel } from "./features/MeshPanel";

type View = "overview" | "inference" | "knowledge" | "mesh";

const NAV: { id: View; label: string }[] = [
  { id: "overview", label: "Overview" },
  { id: "inference", label: "Inference" },
  { id: "knowledge", label: "Knowledge" },
  { id: "mesh", label: "Mesh" },
];

export default function App() {
  const [view, setView] = useState<View>("overview");
  const { theme, toggle } = useTheme();

  return (
    <div className="app">
      <header className="topbar">
        <span className="brand">Aetherion</span>
        <nav className="nav grow">
          {NAV.map((n) => (
            <button
              key={n.id}
              className={`nav-item ${view === n.id ? "active" : ""}`}
              onClick={() => setView(n.id)}
            >
              {n.label}
            </button>
          ))}
        </nav>
        <Button variant="ghost" onClick={toggle} aria-label="Toggle theme">
          {theme === "light" ? "Dark" : "Light"}
        </Button>
      </header>

      <main className="main">
        <div className="main-inner">
          {view === "overview" && <Dashboard />}
          {view === "inference" && <InferencePanel />}
          {view === "knowledge" && <KnowledgePanel />}
          {view === "mesh" && <MeshPanel />}
        </div>
      </main>

      <footer style={{ padding: "var(--space-2) var(--space-5)", borderTop: "1px solid var(--border)" }}>
        <Text size="small" muted>
          Aetherion · EEntropy Systems
        </Text>
      </footer>
    </div>
  );
}
