// A pointer drag that survives the game's browser.
//
// In Chrome a captured pointer's moves go to the element that captured it.
// In KSP's CEF the old editor found that captured moves were dropped, and
// it listened on the document instead (TankRowEditor on `main`). This does
// both: it asks for capture (so a drag that leaves the window keeps its
// moves in a desktop browser) and listens on the document only (so moves
// arrive whether or not capture took). A captured event bubbles to the
// document too, so each move is handled exactly once either way; nothing
// listens on the element itself.
//
// The drag ends on pointerup, pointercancel, lost focus of the window, or
// when `stop()` is called (the component went away).

export interface DragHandlers {
  move(e: PointerEvent): void;
  /** `done`: released (true) or cancelled (false). */
  end(done: boolean, e?: PointerEvent): void;
}

export interface Drag {
  stop(): void;
}

export function startDrag(down: PointerEvent, handlers: DragHandlers): Drag {
  const id = down.pointerId;
  const target = down.currentTarget instanceof Element ? down.currentTarget : null;
  try {
    target?.setPointerCapture(id);
  } catch {
    /* not a live pointer (a scripted event): document listeners still hear it */
  }
  let live = true;
  const doc = target?.ownerDocument ?? document;
  const win = doc.defaultView;
  const onmove = (e: PointerEvent): void => {
    if (live && e.pointerId === id) handlers.move(e);
  };
  const onup = (e: PointerEvent): void => {
    if (live && e.pointerId === id) finish(e.type === 'pointerup', e);
  };
  const onblur = (): void => finish(false);
  function finish(done: boolean, e?: PointerEvent): void {
    if (!live) return;
    live = false;
    doc.removeEventListener('pointermove', onmove);
    doc.removeEventListener('pointerup', onup);
    doc.removeEventListener('pointercancel', onup);
    win?.removeEventListener('blur', onblur);
    try {
      if (target?.hasPointerCapture?.(id)) target.releasePointerCapture(id);
    } catch {
      /* already released */
    }
    handlers.end(done, e);
  }
  doc.addEventListener('pointermove', onmove);
  doc.addEventListener('pointerup', onup);
  doc.addEventListener('pointercancel', onup);
  win?.addEventListener('blur', onblur);
  return { stop: () => finish(false) };
}
