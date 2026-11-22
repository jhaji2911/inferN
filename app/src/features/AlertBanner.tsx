import { useEffect, useRef, useState } from "react";
import { Badge, Button } from "../design/components";
import { Icon } from "../design/icons";
import { haptic } from "../lib/haptics";
import { play } from "../lib/sound";
import { useMesh } from "../lib/useMesh";
import { watches } from "../lib/watches";

/** How often an open alert sounds again on this device until someone acknowledges it. */
const RESOUND_MS = 60_000;

/** On every screen: the newest open alert from any watch on the mesh. */
export function AlertBanner({ onOpen }: { onOpen: () => void }) {
  const { snapshot, refresh } = useMesh();
  const [busy, setBusy] = useState(false);
  const open = (snapshot?.alerts ?? []).filter((alert) => !alert.acked_at);
  const alert = open[0];
  const sounded = useRef<string | null>(null);

  // Sound and buzz when a new alert arrives (or an open one is updated), then
  // again every minute while it stays open.
  const stamp = alert ? `${alert.id}:${alert.updated_at}` : null;
  useEffect(() => {
    if (!stamp || sounded.current === stamp) return;
    sounded.current = stamp;
    play("alarm");
    haptic("alert");
  }, [stamp]);
  useEffect(() => {
    if (!alert) return;
    const timer = setInterval(() => {
      play("alarm");
      haptic("alert");
    }, RESOUND_MS);
    return () => clearInterval(timer);
  }, [alert?.id]);

  if (!alert) return null;

  async function acknowledge() {
    setBusy(true);
    try {
      await watches.ack(alert.id).catch(() => {});
      haptic("success");
      await refresh();
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className={`alarm alarm-${alert.severity === "critical" ? "critical" : "warning"}`} role="alertdialog" aria-live="assertive" aria-label={alert.title}>
      <span className="alarm-icon" aria-hidden="true"><Icon name="bolt" /></span>
      <div className="grow" style={{ minWidth: 0 }}>
        <div className="row wrap" style={{ gap: 8 }}>
          <strong>{alert.title}</strong>
          <Badge tone={alert.severity === "critical" ? "error" : "warning"}>{alert.severity}</Badge>
          {open.length > 1 && <span className="t-small">+{open.length - 1} more</span>}
        </div>
        <div className="t-small alarm-detail">{alert.zone ? `${alert.zone} · ` : ""}{alert.basis ? alert.detail.split(`${alert.basis.source_title} says:`)[0].trim() : alert.detail}</div>
        {alert.basis && (
          <div className="t-small alarm-basis"><strong>{alert.basis.source_title} says:</strong> “{alert.basis.quote}”</div>
        )}
        {alert.actions[0] && <div className="t-small"><strong>Do now:</strong> {alert.actions[0]}</div>}
        <div className="t-small t-faint">From {alert.origin_name}</div>
      </div>
      <div className="stack" style={{ gap: 6, alignItems: "stretch" }}>
        <Button variant="primary" disabled={busy} onClick={() => void acknowledge()}>I’m on it</Button>
        <Button variant="ghost" onClick={onOpen}>Details</Button>
      </div>
    </div>
  );
}
