<script lang="ts">
  // Test host: the editor's vessel view at full depth (design mode), from
  // the server's craft document on the page's topic client, as the editor
  // mounts it; its power and staging sections open.
  import VesselView from '../../components/vessel/VesselView.svelte';
  import { useEditorCraft } from '../../staging/editor.svelte';
  import { editorModel } from '../adapters/editor-model';

  const craft = useEditorCraft();
  const model = $derived(editorModel(craft, null, () => {}));
  const storageKey = `nova.test.editor.${Math.random()}`;
</script>

<VesselView {model} depth="full" {storageKey} defaultOpen={['pwr', 'staging']} />
