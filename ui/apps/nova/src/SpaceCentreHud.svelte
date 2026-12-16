<script lang="ts">
  // Space-centre HUD root: Nova draws nothing over the space centre but
  // the Launch dialog, opened by a click on the launch pad. The mod
  // patches the pad's click (Patches.cs, LaunchSiteFacility.OnClicked) so
  // that stock's VesselSpawnDialog never opens, and counts the clicks on
  // the Dragonglass topic `NovaSpaceCentre` (frame [padClicks],
  // plugins/Nova.Client.Dragonglass/SpaceCentreTopic.cs). That is all
  // Dragonglass carries: what is launched is set up and launched through
  // nova-server (LaunchDialog).
  //
  // The counter is the KSP session's: the first frame is where it stands,
  // and each rise after it is a click.

  import { onDestroy } from 'svelte';
  import { getKsp } from '@dragonglass/telemetry/svelte';
  import { topic } from '@dragonglass/telemetry/core';
  import LaunchDialog from './components/launch/LaunchDialog.svelte';

  type SpaceCentreWire = [padClicks: number];
  const SpaceCentreTopic = topic<SpaceCentreWire>('NovaSpaceCentre');

  let open = $state(false);
  let seen: number | null = null;
  const unsubscribe = getKsp().subscribe(SpaceCentreTopic, (frame) => {
    const clicks = Array.isArray(frame) && typeof frame[0] === 'number' ? frame[0] : null;
    if (clicks === null) return;
    if (seen !== null && clicks > seen) open = true;
    seen = clicks;
  });
  onDestroy(unsubscribe);
</script>

<LaunchDialog {open} launcher={null} onClose={() => (open = false)} />
