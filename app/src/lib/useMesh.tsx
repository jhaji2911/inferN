// One live connection to this device's mesh node, shared by every screen.
import { createContext, useCallback, useContext, useEffect, useRef, useState, type ReactNode } from "react";
import { play } from "./sound";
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
  // Which peers were known, and which online, at the last snapshot.
  const seen = useRef<Map<string, boolean> | null>(null);

  useEffect(() => {
    if (!snapshot) return;
    const now = new Map(snapshot.peers.map((peer) => [peer.node_id, peer.online]));
    const before = seen.current;
    seen.current = now;
    if (!before) return; // First look: nothing changed, it was just loaded.
    let cue: "paired" | "connect" | "disconnect" | null = null;
    for (const [id, online] of now) {
      if (!before.has(id)) cue = "paired";
      else if (online && !before.get(id) && cue !== "paired") cue = "connect";
      else if (!online && before.get(id) && !cue) cue = "disconnect";
    }
    if (cue) play(cue);
  }, [snapshot]);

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
