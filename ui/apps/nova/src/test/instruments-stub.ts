// Tests only: what the app takes from @dragonglass/instruments, without
// its 3-D instruments (three and threlte do not load under vitest).
// vitest.config.ts points the package here.
export { default as ContextMenu } from './ContextMenuStub.svelte';
export { default as PunchThrough } from './PunchThroughStub.svelte';
export interface MenuItem {
  label: string;
  onSelect: () => void;
  disabled?: boolean;
}
