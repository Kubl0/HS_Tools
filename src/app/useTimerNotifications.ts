import { useEffect } from "react";
import { toast } from "sonner";
import { events } from "@/services/bindings";

/**
 * Post-M4 §3: the OS notification for a fired timer or upcoming calendar
 * event already goes out from the Rust sweep (`ingest::timers::notify`).
 * This listens for the same `timer-notification` event so the audible
 * chime and in-app toast added here fire at exactly the same moment, with
 * no separate lead-time/dedup logic to keep in sync with the backend's.
 */
export function useTimerNotifications() {
  useEffect(() => {
    const unlisten = events.timerNotification.listen(({ payload }) => {
      toast(payload.title, { description: payload.body });
      playChime();
    });
    return () => {
      void unlisten.then((fn) => fn());
    };
  }, []);
}

// A short two-note chime synthesized via Web Audio rather than a bundled
// audio file -- avoids the same third-party-asset licensing question the
// icon pipeline already steers clear of, for one small sound.
function playChime() {
  try {
    const ctx = new AudioContext();
    const now = ctx.currentTime;
    [880, 1320].forEach((freq, i) => {
      const start = now + i * 0.12;
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      osc.type = "sine";
      osc.frequency.value = freq;
      gain.gain.setValueAtTime(0.0001, start);
      gain.gain.exponentialRampToValueAtTime(0.2, start + 0.01);
      gain.gain.exponentialRampToValueAtTime(0.0001, start + 0.25);
      osc.connect(gain).connect(ctx.destination);
      osc.start(start);
      osc.stop(start + 0.3);
    });
    setTimeout(() => void ctx.close(), 600);
  } catch {
    // The chime is a nice-to-have alongside the OS notification and toast
    // -- never let a failure here (e.g. no audio device) surface to the user.
  }
}
