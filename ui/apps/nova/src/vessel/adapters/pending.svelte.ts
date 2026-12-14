// A control that has been sent and has not yet shown in the data.
//
// The mod's topics answer no command: the only sign that one landed is
// the state changing. Every legacy control id names the state it asks
// for ("…/extend"), so when the state arrives the control under that id
// is gone and the mark with it. The deadline covers a command the mod
// ignored: the button comes back after a few seconds.

export interface Pending {
  has(id: string): boolean;
  mark(id: string): void;
  clear(id: string): void;
}

export function createPending(timeoutMs = 4000): Pending {
  let deadlines = $state<Record<string, number>>({});
  let now = $state(performance.now());

  // Runs only while something is pending.
  $effect(() => {
    if (Object.keys(deadlines).length === 0) return;
    const timer = setInterval(() => {
      now = performance.now();
      for (const [id, at] of Object.entries(deadlines)) if (now >= at) delete deadlines[id];
    }, 200);
    return () => clearInterval(timer);
  });

  return {
    has: (id) => deadlines[id] !== undefined && now < deadlines[id],
    mark: (id) => {
      now = performance.now();
      deadlines[id] = now + timeoutMs;
    },
    clear: (id) => {
      delete deadlines[id];
    },
  };
}
