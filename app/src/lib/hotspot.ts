// Offline hotspot: the phone makes a Wi-Fi network with no internet behind it,
// and nearby devices join it to reach the phone's node directly. Its name and
// password travel over Bluetooth with the pairing details; mesh traffic over
// it stays sealed with pairing keys like on any other network.
import { tauriCall } from "./mesh";

export interface Hotspot {
  status: "on" | "off";
  ssid?: string;
  passphrase?: string;
  security?: string;
}

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  const { value, error } = await tauriCall<T>(command, args);
  if (error) throw new Error(error);
  return value as T;
}

/** Phone: start, stop or read the offline hotspot. */
export const hotspot = {
  start: () => call<Hotspot>("hotspot", { action: "start" }),
  stop: () => call<Hotspot>("hotspot", { action: "stop" }),
  status: () => call<Hotspot>("hotspot", { action: "status" }),
};

/** Desktop: join a phone's hotspot, leave it, or see which one this app joined. */
export const wifi = {
  join: (ssid: string, passphrase: string, expect: string[]) => call<void>("wifi_join", { ssid, passphrase, expect }),
  leave: () => call<void>("wifi_leave"),
  joined: () => call<string | null>("wifi_status"),
};
