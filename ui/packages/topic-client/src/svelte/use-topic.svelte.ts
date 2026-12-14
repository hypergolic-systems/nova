// Subscribe a component to a topic for as long as it is mounted.
//
//   const tanks = useTopic(VesselTanksTopic, () => vesselId);
//   tanks.data      // ReadonlyMap<number, PartTanks> | undefined
//   tanks.status    // 'pending' | 'live' | 'absent'
//
// The subscription follows the id: when the getter's value changes, the old
// topic is released and `data` is that of the new topic immediately (its
// shared state if another component already has it, otherwise undefined).
// It never shows the previous id's data.

import { untrack } from 'svelte';
import type { Subscription, TopicState } from '../core/client';
import type { TopicDef } from '../core/topics';
import { getNovaClient } from './context';

const PENDING: TopicState<never> = { status: 'pending', data: undefined, stale: false };

export interface TopicRefState<T> {
  readonly data: T | undefined;
  readonly status: TopicState<T>['status'];
  readonly stale: boolean;
  readonly absent: TopicState<T>['absent'];
}

export function useTopic<T>(
  def: TopicDef<T, any>,
  id?: number | (() => number | undefined),
): TopicRefState<T> {
  const client = getNovaClient();
  let state = $state.raw<TopicState<T>>(PENDING);

  $effect(() => {
    const key = typeof id === 'function' ? id() : id;
    if (def.scope !== 'world' && !key) {
      state = PENDING;
      return;
    }
    // untrack: nothing the client touches while subscribing may become a
    // dependency of this effect.
    const sub: Subscription<T> = untrack(() =>
      client.subscribe(def, key, (s) => {
        state = s;
      }),
    );
    state = sub.state;
    return () => sub.unsubscribe();
  });

  return {
    get data() {
      return state.data;
    },
    get status() {
      return state.status;
    },
    get stale() {
      return state.stale;
    },
    get absent() {
      return state.absent;
    },
  };
}
