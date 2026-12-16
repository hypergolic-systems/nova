// Move an element to <body>, so that its `position: fixed` is the
// viewport's: under an ancestor with a transform, a filter or a
// backdrop-filter (the rack slides on a transform) fixed positions resolve
// against that ancestor instead, and its overflow clips them.

export function portal(node: HTMLElement): { destroy(): void } {
  document.body.appendChild(node);
  return { destroy: () => node.remove() };
}
