// One live connection to this device's mesh node, shared by every screen.
import { createContext, useCallback, useContext, useEffect, useState, type ReactNode } from "react";
import { mesh, type Snapshot } from "./mesh";

interface MeshState {
  snapshot: Snapshot | null;
  /** True while the server-sent event stream is connected. */
  live: boolean;
  refresh: () => Promise<void>;
}

const MeshContext = createContext<MeshState>({ snapshot: null, live: false, refresh: async () => {} });

export function MeshProvider({ children }: { children: ReactNode }) {
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null);
  const [live, setLive] = useState(false);
  const refresh = useCallback(async () => {
    try {
      setSnapshot(await mesh.state());
    } catch {
      setSnapshot(null);
    }
  }, []);

  useEffect(() => {
    void refresh();
    const unsubscribe = mesh.events({
      // The stream opens with a snapshot, and again after every reconnect.
      onSnapshot: (state) => {
        setSnapshot(state);
        setLive(true);
      },
      onChange: () => void refresh(),
      onError: () => setLive(false),
    });
    // Peer latency and pairing countdowns change without emitting events.
    const timer = setInterval(() => void refresh(), 8000);
    return () => {
      unsubscribe();
      clearInterval(timer);
    };
  }, [refresh]);

  return <MeshContext.Provider value={{ snapshot, live, refresh }}>{children}</MeshContext.Provider>;
}

export function useMesh(): MeshState {
  return useContext(MeshContext);
}

/** Re-render on an interval while `active`, for countdowns and elapsed timers. */
export function useTick(active: boolean, everyMs = 1000): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!active) return;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), everyMs);
    return () => clearInterval(timer);
  }, [active, everyMs]);
  return now;
}
