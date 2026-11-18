import { useEffect, useState } from "react";
import { haptic } from "../lib/haptics";
import { mesh } from "../lib/mesh";
import { useMesh, useTick } from "../lib/useMesh";
import { Button } from "../design/components";
import { Icon } from "../design/icons";

/** Shown on every screen when another device taps this one to connect. */
export function PairRequestBanner() {
  const { snapshot, refresh } = useMesh();
  const [dismissed, setDismissed] = useState<number>(0);
  const request = snapshot?.pair_requests?.slice(-1)[0];
  const pairing = snapshot?.me.pairing;
  const visible = Boolean(request && pairing && request.ts > dismissed);
  const now = useTick(visible);
  // Something is waiting for the person holding the phone.
  useEffect(() => {
    if (visible) haptic("alert");
  }, [visible, request?.ts]);
  if (!request || !pairing || !visible) return null;
  const left = Math.max(0, pairing.expires_in_s - Math.floor((now - request.ts) / 1000));

  return (
    <div className="incoming" role="alertdialog" aria-label={`${request.name} wants to connect`}>
      <span className="avatar online"><Icon name="link" /></span>
      <div className="grow">
        <div style={{ fontWeight: 600 }}>{request.name} wants to connect</div>
        <div className="t-small t-muted">Type this code on {request.name} to allow it.</div>
      </div>
      <div className="code-display" style={{ fontSize: 26 }} aria-label={`Code ${pairing.code.split("").join(" ")}`}>{pairing.code}</div>
      <div className="stack" style={{ gap: 2, alignItems: "flex-end" }}>
        <span className="t-small t-faint">{left}s</span>
        <Button variant="ghost" onClick={() => { setDismissed(request.ts); void mesh.pairingClose().then(refresh); }}>Decline</Button>
      </div>
    </div>
  );
}
