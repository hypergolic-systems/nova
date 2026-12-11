// The simulation clock as reactive state.
//
//   const clock = useSimClock();
//   const litres = $derived(sampleRamp(slice.amount, clock.ut));
//
// `clock.ut` is live: anything that reads it inside an effect or a derived
// re-runs as UT advances, at display frame rate. `clock.utAt(hz)` is the same
// value refreshed at most `hz` times a second, for text that would only
// flicker at 60 Hz. Both stop costing anything when nothing reads them, and
// neither invalidates while UT is not moving (paused, or connection lost).

import { createSubscriber } from 'svelte/reactivity';
import type { ConnectionState } from '../core/client';
import type { SimClock } from '../core/clock';
import { getNovaClient } from './context';

export interface ReactiveClock {
  /** Universal time now, seconds. NaN until the server has sent a clock. */
  readonly ut: number;
  /** As `ut`, refreshed at most `hz` times a second. */
  utAt(hz: number): number;
  /** Warp rate (UT seconds per real second). */
  readonly rate: number;
  readonly paused: boolean;
  /** Timeline epoch; changes on load, quickload and revert. */
  readonly epoch: number | undefined;
  /** True while the connection is down and UT is held. */
  readonly frozen: boolean;
}

function ticker(clock: SimClock, schedule: (tick: () => void) => () => void): () => void {
  return createSubscriber((update) => {
    let last = clock.ut();
    const check = () => {
      const now = clock.ut();
      if (now !== last && !(Number.isNaN(now) && Number.isNaN(last))) {
        last = now;
        update();
      }
    };
    const stopSchedule = schedule(check);
    // Rate, pause and epoch changes move UT without a tick.
    const stopListen = clock.onChange(check);
    return () => {
      stopSchedule();
      stopListen();
    };
  });
}

function everyFrame(tick: () => void): () => void {
  let handle = requestAnimationFrame(function loop() {
    tick();
    handle = requestAnimationFrame(loop);
  });
  return () => cancelAnimationFrame(handle);
}

function everyMs(ms: number): (tick: () => void) => () => void {
  return (tick) => {
    const handle = setInterval(tick, ms);
    return () => clearInterval(handle);
  };
}

let shared: ReactiveClock | undefined;

export function useSimClock(): ReactiveClock {
  if (shared) return shared;
  const clock = getNovaClient().clock;

  const frame = ticker(clock, everyFrame);
  const coarse = new Map<number, () => void>();
  const meta = createSubscriber((update) => clock.onChange(update));

  shared = {
    get ut() {
      frame();
      return clock.ut();
    },
    utAt(hz: number) {
      let sub = coarse.get(hz);
      if (!sub) {
        sub = ticker(clock, everyMs(1000 / hz));
        coarse.set(hz, sub);
      }
      sub();
      return clock.ut();
    },
    get rate() {
      meta();
      return clock.rate;
    },
    get paused() {
      meta();
      return clock.paused;
    },
    get epoch() {
      meta();
      return clock.epoch;
    },
    get frozen() {
      meta();
      return clock.frozen;
    },
  };
  return shared;
}

/** Connection state of the topic channel, reactive. */
export function useNovaConnection(): { readonly current: ConnectionState } {
  const client = getNovaClient();
  const subscribe = createSubscriber((update) => client.onConnection(update));
  return {
    get current() {
      subscribe();
      return client.connection;
    },
  };
}
