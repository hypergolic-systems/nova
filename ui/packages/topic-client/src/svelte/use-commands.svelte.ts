// A CommandTracker as reactive state, for the lifetime of the calling
// component.
//
//   const commands = useCommands();
//   commands.run('stage/7', { case: 'removeStage', value: { stage: 7 } });
//   commands.isPending('stage/7')    // reactive
//   commands.failure                 // reactive; why the last one was not done

import { createSubscriber } from 'svelte/reactivity';
import type { CommandOp } from '../core/client';
import { CommandTracker, type CommandFailure } from '../core/commands';
import { getNovaClient } from './context';

export interface ReactiveCommands {
  run(key: string, op: CommandOp): Promise<boolean>;
  isPending(key: string): boolean;
  readonly busy: boolean;
  readonly failure: CommandFailure | undefined;
  dismiss(): void;
}

export function useCommands(): ReactiveCommands {
  const client = getNovaClient();
  const tracker = new CommandTracker((op) => client.command(op));
  const track = createSubscriber((update) => tracker.onChange(update));
  return {
    run: (key, op) => tracker.run(key, op),
    isPending(key) {
      track();
      return tracker.isPending(key);
    },
    get busy() {
      track();
      return tracker.busy;
    },
    get failure() {
      track();
      return tracker.failure;
    },
    dismiss: () => tracker.dismiss(),
  };
}
