<script lang="ts">
  // Nova in the tracking station. The scene is KSP's own: its vessel
  // list, its map, its Fly / Recover / Terminate buttons and its warp
  // controls, showing Nova's vessels. Nova adds one thing over it: the
  // card for the vessel the player points at or has selected.
  //
  // Data: the world state the flight HUD draws (design/hud.svelte.ts).
  // With no fixture installed that is nova-server's topics, mirrored by
  // the adapter; which vessel is pointed at comes from the mod's
  // `NovaVesselPointer` topic (design/model.ts).

  import { hud } from '../../design/hud.svelte';
  import { followVesselPointer } from '../../design/pointer.svelte';
  import { useServerWorld } from '../../design/server-world.svelte';
  import VesselCardLayer from '../vessel/VesselCardLayer.svelte';

  if (hud.world === null || hud.source === 'server') useServerWorld();
  followVesselPointer();
</script>

<VesselCardLayer />
