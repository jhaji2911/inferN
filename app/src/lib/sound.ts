// inferN's signature sounds. Synthesised on the fly with Web Audio: no files,
// nothing to download, the same on every device. One motif, a rising fifth
// (E to B) on soft bell tones, carries every cue: it rises when something
// joins, falls when it leaves, and a quick glide marks a model switch.

export type Cue = "connect" | "disconnect" | "paired" | "switch" | "power-on" | "power-off" | "alarm";

const KEY = "infern-sounds";
const E5 = 659.25;
const B5 = 987.77;

let ctx: AudioContext | null = null;
let bus: GainNode | null = null;
let lastCue = "";
let lastAt = 0;

export function soundsEnabled(): boolean {
  try {
    return localStorage.getItem(KEY) !== "off";
  } catch {
    return true;
  }
}

export function setSoundsEnabled(on: boolean): void {
  try {
    localStorage.setItem(KEY, on ? "on" : "off");
  } catch {
    // The preference just does not persist.
  }
  if (on) play("connect");
}

function output(): { ctx: AudioContext; bus: GainNode } | null {
  if (typeof window === "undefined") return null;
  const Ctor = window.AudioContext ?? (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
  if (!Ctor) return null;
  if (!ctx) {
    ctx = new Ctor();
    // Master: gentle level, a compressor so chords never clip, and a short
    // filtered echo that gives the tones a little air.
    const master = ctx.createGain();
    master.gain.value = 0.22;
    const limiter = ctx.createDynamicsCompressor();
    limiter.threshold.value = -14;
    limiter.ratio.value = 6;
    master.connect(limiter).connect(ctx.destination);

    const delay = ctx.createDelay(1);
    delay.delayTime.value = 0.13;
    const feedback = ctx.createGain();
    feedback.gain.value = 0.28;
    const tone = ctx.createBiquadFilter();
    tone.type = "lowpass";
    tone.frequency.value = 2400;
    const wet = ctx.createGain();
    wet.gain.value = 0.22;
    delay.connect(tone).connect(feedback).connect(delay);
    tone.connect(wet).connect(master);

    bus = ctx.createGain();
    bus.connect(master);
    bus.connect(delay);
  }
  if (ctx.state === "suspended") void ctx.resume().catch(() => {});
  return bus ? { ctx, bus } : null;
}

/** A soft bell: a sine with a quiet inharmonic partial, fast attack, long tail. */
function bell(out: { ctx: AudioContext; bus: GainNode }, freq: number, at: number, length = 0.9, level = 1) {
  const { ctx, bus } = out;
  const env = ctx.createGain();
  env.gain.setValueAtTime(0.0001, at);
  env.gain.exponentialRampToValueAtTime(0.5 * level, at + 0.008);
  env.gain.exponentialRampToValueAtTime(0.0001, at + length);
  env.connect(bus);
  for (const [ratio, gain, type] of [[1, 1, "sine"], [2.01, 0.18, "sine"], [3.98, 0.05, "triangle"]] as const) {
    const osc = ctx.createOscillator();
    osc.type = type;
    osc.frequency.value = freq * ratio;
    const g = ctx.createGain();
    g.gain.value = gain;
    osc.connect(g).connect(env);
    osc.start(at);
    osc.stop(at + length + 0.05);
  }
}

/** A quick filtered glide, the "gear change" of a model switch. */
function glide(out: { ctx: AudioContext; bus: GainNode }, from: number, to: number, at: number, length = 0.16) {
  const { ctx, bus } = out;
  const osc = ctx.createOscillator();
  osc.type = "triangle";
  osc.frequency.setValueAtTime(from, at);
  osc.frequency.exponentialRampToValueAtTime(to, at + length * 0.6);
  const filter = ctx.createBiquadFilter();
  filter.type = "bandpass";
  filter.Q.value = 3;
  filter.frequency.setValueAtTime(from * 1.5, at);
  filter.frequency.exponentialRampToValueAtTime(to * 2, at + length);
  const env = ctx.createGain();
  env.gain.setValueAtTime(0.0001, at);
  env.gain.exponentialRampToValueAtTime(1.2, at + 0.012);
  env.gain.exponentialRampToValueAtTime(0.0001, at + length);
  osc.connect(filter).connect(env).connect(bus);
  osc.start(at);
  osc.stop(at + length + 0.05);
}

/** Play a cue. Fire and forget; repeats of the same cue within 400 ms merge. */
export function play(cue: Cue): void {
  if (!soundsEnabled()) return;
  const now = performance.now();
  if (cue === lastCue && now - lastAt < 400) return;
  lastCue = cue;
  lastAt = now;
  const out = output();
  if (!out) return;
  const t = out.ctx.currentTime + 0.02;
  switch (cue) {
    case "connect":
      bell(out, E5, t, 0.8, 0.8);
      bell(out, B5, t + 0.09, 1.1);
      break;
    case "disconnect":
      bell(out, B5, t, 0.5, 0.55);
      bell(out, E5, t + 0.1, 0.8, 0.6);
      break;
    case "paired":
      bell(out, E5, t, 0.8, 0.8);
      bell(out, B5, t + 0.09, 1.0);
      bell(out, E5 * 2, t + 0.18, 1.5, 0.75);
      break;
    case "switch":
      glide(out, 520, 880, t);
      bell(out, B5 * 2, t + 0.07, 0.4, 0.55);
      break;
    case "power-on":
      bell(out, E5 / 2, t, 0.9, 0.7);
      bell(out, B5 / 2, t + 0.08, 0.9, 0.7);
      bell(out, E5, t + 0.16, 0.9, 0.8);
      bell(out, B5, t + 0.24, 1.4);
      break;
    case "alarm":
      // The motif, insistent: the rising fifth three times, climbing an octave.
      for (let i = 0; i < 3; i++) {
        bell(out, B5, t + i * 0.32, 0.5, 1);
        bell(out, E5 * 2, t + i * 0.32 + 0.1, 0.6, 1);
      }
      break;
    case "power-off":
      bell(out, B5, t, 0.5, 0.5);
      bell(out, E5, t + 0.08, 0.6, 0.55);
      bell(out, E5 / 2, t + 0.16, 1.0, 0.6);
      break;
  }
}

/** Browsers start audio muted until the first touch or click; unlock then. */
export function primeSounds(): void {
  if (typeof window === "undefined") return;
  const unlock = () => {
    if (soundsEnabled()) output();
    window.removeEventListener("pointerdown", unlock);
    window.removeEventListener("keydown", unlock);
  };
  window.addEventListener("pointerdown", unlock);
  window.addEventListener("keydown", unlock);
}
