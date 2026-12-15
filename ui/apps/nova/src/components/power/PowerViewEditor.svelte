<script lang="ts">
  // NEW DATA PATH, in the editor. The power section of the craft being
  // built, from nova-server's preview on EDITOR_CRAFT (preview.rs: each
  // part's rated figures and the budget the server summed; POW-28,
  // POW-60), drawn by the old PowerView in its editor mode. Nothing is
  // sent from here: the editor's power section has no controls.

  import type { EditorCraft } from '../../staging/editor.svelte';
  import { hasPower, powerFromPreview } from './power-model';
  import PowerView from './PowerView.svelte';

  interface Props {
    craft: Pick<EditorCraft, 'doc'>;
    hasContent?: boolean;
  }
  let { craft, hasContent = $bindable(true) }: Props = $props();

  const model = $derived(powerFromPreview(craft));
  $effect(() => {
    hasContent = hasPower(model);
  });
</script>

<PowerView {model} />
