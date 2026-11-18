// Haptic feedback on the phone. Routine effects follow the system's own touch
// feedback setting; "alert" is a stronger pattern for things that need you.
import { HAS_TAURI, IS_ANDROID, tauriCall } from "./mesh";

export type Haptic = "selection" | "tick" | "click" | "success" | "warning" | "error" | "alert";

const KEY = "aetherion-haptics";
let last = 0;

export function hapticsAvailable(): boolean {
  return IS_ANDROID && HAS_TAURI;
}

export function hapticsEnabled(): boolean {
  try {
    return localStorage.getItem(KEY) !== "off";
  } catch {
    return true;
  }
}

export function setHapticsEnabled(on: boolean): void {
  try {
    localStorage.setItem(KEY, on ? "on" : "off");
  } catch {
    // The preference just does not persist.
  }
  if (on) haptic("success");
}

/** Fire and forget. Rapid calls are merged so a burst feels like one tap. */
export function haptic(kind: Haptic): void {
  if (!hapticsAvailable() || !hapticsEnabled()) return;
  const now = performance.now();
  if (kind !== "alert" && now - last < 40) return;
  last = now;
  void tauriCall("haptic", { kind });
}
