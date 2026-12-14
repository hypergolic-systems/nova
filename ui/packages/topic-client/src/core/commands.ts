// Commands as a view needs them: which are on their way, and what the
// server said to the last one it did not carry out.
//
// TopicClient.command() is a promise per command. A view wants two facts
// that outlive any one promise: "is this control waiting for an answer"
// (so it can hold still, dashed, and ignore a second click) and "what was
// I last told no about, and why" (so it can say so beside the control).
// The tracker keeps both. It adds no optimism: the effect of a command is
// in the topic frame that precedes its result (specs/topic-protocol.md §8).
//
//   const commands = new CommandTracker((op) => client.command(op));
//   commands.run('stage/7', { case: 'removeStage', value: { stage: 7 } });
//   commands.isPending('stage/7')   // true until the result arrives
//   commands.failure                // set if the result was not OK
//
// A key names the control, not the command: a second `run` under a key that
// is still pending is dropped (returns false at once) and nothing is sent.

import { CommandStatus } from '../gen/nova_topics_pb';
import { CommandError, type CommandOp } from './client';

export type CommandSender = (op: CommandOp) => Promise<void>;

export interface CommandFailure {
  /** The key the command was run under. */
  readonly key: string;
  /** The server's status, or a local failure. Never OK. */
  readonly status: CommandError['status'];
  /** The server's words (REFUSED: why the rules of the game say no). */
  readonly message: string;
}

/**
 * A failure as one sentence for the player. Only REFUSED is something the
 * player did; the rest say what happened without blaming them.
 */
export function describeFailure(f: CommandFailure): string {
  switch (f.status) {
    case CommandStatus.REFUSED:
      return sentence(f.message) || 'The server refused.';
    case CommandStatus.UNKNOWN_TARGET:
      return 'It changed before the command arrived. Try again.';
    case CommandStatus.UNAVAILABLE:
      return sentence(f.message) || 'Not available right now.';
    case 'disconnected':
      return 'No connection to nova-server.';
    case 'timeout':
      return 'nova-server did not answer. The change may still have been made.';
    case CommandStatus.INVALID_ARGUMENT:
      return `The server did not accept the command (${f.message || 'invalid argument'}). This is a fault in the UI.`;
    default:
      return `Server fault${f.message ? `: ${f.message}` : ''}.`;
  }
}

function sentence(text: string): string {
  const t = text.trim();
  if (!t) return '';
  const cased = t[0].toUpperCase() + t.slice(1);
  return /[.!?]$/.test(cased) ? cased : cased + '.';
}

export class CommandTracker {
  private readonly keys = new Set<string>();
  private last: CommandFailure | undefined;
  private readonly listeners = new Set<() => void>();

  constructor(private readonly send: CommandSender) {}

  /**
   * Send `op` under `key`. Resolves true when the server applied it, false
   * when it did not (see `failure`) or when `key` was already pending (then
   * nothing was sent and `failure` is untouched). Never rejects.
   */
  async run(key: string, op: CommandOp): Promise<boolean> {
    if (this.keys.has(key)) return false;
    this.keys.add(key);
    // A new attempt answers the old complaint.
    this.last = undefined;
    this.changed();
    try {
      await this.send(op);
      return true;
    } catch (err) {
      this.last = err instanceof CommandError
        ? { key, status: err.status, message: err.message }
        : { key, status: CommandStatus.INTERNAL, message: String(err) };
      return false;
    } finally {
      this.keys.delete(key);
      this.changed();
    }
  }

  isPending(key: string): boolean {
    return this.keys.has(key);
  }
  /** Anything at all is awaiting its result. */
  get busy(): boolean {
    return this.keys.size > 0;
  }
  /** The last command that was not carried out, until dismissed or retried. */
  get failure(): CommandFailure | undefined {
    return this.last;
  }
  dismiss(): void {
    if (!this.last) return;
    this.last = undefined;
    this.changed();
  }

  /** Called after every change to `busy`, `isPending` or `failure`. */
  onChange(listener: () => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  private changed(): void {
    for (const l of [...this.listeners]) l();
  }
}
