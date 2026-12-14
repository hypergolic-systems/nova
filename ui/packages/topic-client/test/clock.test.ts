import { describe, expect, it } from 'vitest';
import { SimClock, sampleRamp } from '../src/core';

function make() {
  const t = { now: 0 };
  return { t, clock: new SimClock(() => t.now) };
}

describe('SimClock', () => {
  it('is unknown (NaN) until the first frame', () => {
    const { clock } = make();
    expect(clock.known).toBe(false);
    expect(clock.ut()).toBeNaN();
  });

  it('advances one UT second per real second at rate 1', () => {
    const { t, clock } = make();
    clock.apply({ ut: 1000, rate: 1, paused: false, serverTime: 0, epoch: 1 });
    t.now = 2.5;
    expect(clock.ut()).toBe(1002.5);
  });

  it('advances `rate` UT seconds per real second under warp', () => {
    const { t, clock } = make();
    clock.apply({ ut: 1000, rate: 1000, paused: false, serverTime: 0, epoch: 1 });
    t.now = 2;
    expect(clock.ut()).toBe(3000);
  });

  it('is continuous across a rate change stated at the instant of the change', () => {
    const { t, clock } = make();
    clock.apply({ ut: 0, rate: 1, paused: false, serverTime: 0, epoch: 1 });
    t.now = 10;
    const before = clock.ut();
    clock.apply({ ut: 10, rate: 100, paused: false, serverTime: 10, epoch: 1 });
    expect(clock.ut()).toBe(before);
    t.now = 11;
    expect(clock.ut()).toBe(110);
  });

  it('holds UT while paused, whatever the rate says, and resumes from there', () => {
    const { t, clock } = make();
    clock.apply({ ut: 500, rate: 50, paused: true, serverTime: 0, epoch: 1 });
    t.now = 60;
    expect(clock.ut()).toBe(500);
    expect(clock.running).toBe(false);
    clock.apply({ ut: 500, rate: 50, paused: false, serverTime: 60, epoch: 1 });
    t.now = 61;
    expect(clock.ut()).toBe(550);
  });

  it('converts through the server-clock offset', () => {
    const { t, clock } = make();
    clock.setOffset(100); // server_now = local_now + 100
    clock.apply({ ut: 0, rate: 1, paused: false, serverTime: 100, epoch: 1 });
    t.now = 3;
    expect(clock.ut()).toBe(3);
  });

  it('does not run UT backwards past a frame stamped in the local future', () => {
    const { clock } = make();
    clock.apply({ ut: 200, rate: 10, paused: false, serverTime: 5, epoch: 1 });
    expect(clock.ut()).toBe(200);
  });

  it('reports an epoch change, and UT may then jump backwards', () => {
    const { t, clock } = make();
    expect(clock.apply({ ut: 5000, rate: 1, paused: false, serverTime: 0, epoch: 1 })).toBe(false);
    t.now = 10;
    expect(clock.apply({ ut: 5010, rate: 1, paused: false, serverTime: 10, epoch: 1 })).toBe(false);
    expect(clock.apply({ ut: 1000, rate: 1, paused: false, serverTime: 10, epoch: 2 })).toBe(true);
    expect(clock.ut()).toBe(1000);
  });

  it('freezes at the current UT and thaws on the next frame', () => {
    const { t, clock } = make();
    clock.apply({ ut: 0, rate: 4, paused: false, serverTime: 0, epoch: 1 });
    t.now = 5;
    clock.freeze();
    t.now = 500;
    expect(clock.ut()).toBe(20);
    expect(clock.frozen).toBe(true);
    clock.apply({ ut: 2000, rate: 4, paused: false, serverTime: 500, epoch: 1 });
    expect(clock.frozen).toBe(false);
    expect(clock.ut()).toBe(2000);
  });

  it('notifies listeners on frame, offset and freeze', () => {
    const { clock } = make();
    let n = 0;
    const stop = clock.onChange(() => n++);
    clock.apply({ ut: 0, rate: 1, paused: false, serverTime: 0, epoch: 1 });
    clock.setOffset(1);
    clock.freeze();
    expect(n).toBe(3);
    stop();
    clock.setOffset(2);
    expect(n).toBe(3);
  });
});

describe('a ramp read against the clock', () => {
  // 100 L draining at 2 L per UT second from UT 0.
  const ramp = { ut: 0, value: 100, rate: -2, min: 0, max: 100 };

  it('drains `rate` times faster in real time under warp', () => {
    const { t, clock } = make();
    clock.apply({ ut: 0, rate: 1, paused: false, serverTime: 0, epoch: 1 });
    t.now = 5;
    expect(sampleRamp(ramp, clock.ut())).toBe(90);
    clock.apply({ ut: 5, rate: 10, paused: false, serverTime: 5, epoch: 1 });
    t.now = 6; // one real second at 10x = 10 UT seconds
    expect(sampleRamp(ramp, clock.ut())).toBe(70);
  });

  it('stands still while paused', () => {
    const { t, clock } = make();
    clock.apply({ ut: 10, rate: 1, paused: true, serverTime: 0, epoch: 1 });
    const at = sampleRamp(ramp, clock.ut());
    t.now = 30;
    expect(sampleRamp(ramp, clock.ut())).toBe(at);
  });

  it('after a rewind to before its UT, an old frame reads as its value, never beyond', () => {
    const { clock } = make();
    const late = { ut: 5000, value: 40, rate: -2, min: 0, max: 100 };
    clock.apply({ ut: 5010, rate: 1, paused: false, serverTime: 0, epoch: 1 });
    expect(sampleRamp(late, clock.ut())).toBe(20);
    clock.apply({ ut: 1000, rate: 1, paused: false, serverTime: 0, epoch: 2 });
    expect(sampleRamp(late, clock.ut())).toBe(40);
  });
});
