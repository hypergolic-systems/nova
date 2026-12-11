// CommandTracker: what a view knows about the commands it has sent.

import { describe, expect, it } from 'vitest';
import { CommandStatus } from '../src/gen/nova_topics_pb';
import { CommandError, CommandTracker, describeFailure, type CommandOp } from '../src/core';

const op: CommandOp = { case: 'removeStage', value: { stage: 7 } };

/** A sender the test settles by hand. */
function sender() {
  const sent: { op: CommandOp; ok(): void; fail(e: unknown): void }[] = [];
  const send = (o: CommandOp) =>
    new Promise<void>((resolve, reject) => {
      sent.push({ op: o, ok: resolve, fail: reject });
    });
  return { sent, send };
}

describe('CommandTracker', () => {
  it('holds a key pending from the send to the result, and tells its listeners both times', async () => {
    const { sent, send } = sender();
    const t = new CommandTracker(send);
    let changes = 0;
    t.onChange(() => changes++);

    const done = t.run('a', op);
    expect([t.isPending('a'), t.isPending('b'), t.busy, changes]).toEqual([true, false, true, 1]);
    sent[0].ok();
    expect(await done).toBe(true);
    expect([t.isPending('a'), t.busy, t.failure, changes]).toEqual([false, false, undefined, 2]);
  });

  it('sends nothing for a key that is still pending', async () => {
    const { sent, send } = sender();
    const t = new CommandTracker(send);
    const first = t.run('a', op);
    expect(await t.run('a', op)).toBe(false);
    expect(sent).toHaveLength(1);
    // A different control is not held up by it.
    const other = t.run('b', op);
    expect(sent).toHaveLength(2);
    sent[0].ok();
    sent[1].ok();
    expect(await Promise.all([first, other])).toEqual([true, true]);
  });

  it('keeps the reason a command was not carried out until it is dismissed or another is sent', async () => {
    const { sent, send } = sender();
    const t = new CommandTracker(send);
    const refused = t.run('a', op);
    sent[0].fail(new CommandError(CommandStatus.REFUSED, 'stage 7 holds 2 part(s); move them first'));
    expect(await refused).toBe(false);
    expect(t.failure).toEqual({ key: 'a', status: CommandStatus.REFUSED, message: 'stage 7 holds 2 part(s); move them first' });
    expect(t.busy).toBe(false);

    t.dismiss();
    expect(t.failure).toBeUndefined();

    const again = t.run('a', op);
    sent[1].fail(new CommandError('timeout', 'no result from nova-server'));
    await again;
    expect(t.failure?.status).toBe('timeout');
    // A new attempt answers the old complaint at once, not when it returns.
    const third = t.run('b', op);
    expect(t.failure).toBeUndefined();
    sent[2].ok();
    await third;
    expect(t.failure).toBeUndefined();
  });

  it('never rejects, whatever the sender throws', async () => {
    const t = new CommandTracker(() => Promise.reject(new Error('boom')));
    expect(await t.run('a', op)).toBe(false);
    expect(t.failure?.status).toBe(CommandStatus.INTERNAL);
  });
});

describe('describeFailure', () => {
  const say = (status: CommandError['status'], message = '') => describeFailure({ key: 'k', status, message });

  it('gives a refusal in the server\'s words, as a sentence', () => {
    expect(say(CommandStatus.REFUSED, 'stage 7 holds 2 part(s); move them first')).toBe('Stage 7 holds 2 part(s); move them first.');
    expect(say(CommandStatus.REFUSED, 'Already a sentence.')).toBe('Already a sentence.');
  });

  it('has words for every status, and never blames the player for a fault that is not theirs', () => {
    const all: CommandError['status'][] = [
      CommandStatus.REFUSED, CommandStatus.UNKNOWN_TARGET, CommandStatus.UNAVAILABLE,
      CommandStatus.INVALID_ARGUMENT, CommandStatus.INTERNAL, 'disconnected', 'timeout',
    ];
    for (const status of all) expect(say(status).length, String(status)).toBeGreaterThan(10);
    expect(say(CommandStatus.INVALID_ARGUMENT, 'no parts named')).toMatch(/fault in the UI/);
    expect(say('timeout')).toMatch(/may still have been made/);
  });
});
