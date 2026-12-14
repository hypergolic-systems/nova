// Nova TRACKSTATION scene entry. Dynamic-imported by Dragonglass's hud
// shell when SceneMapTopic maps "TRACKSTATION" to "@nova/tracking" and
// KSP is in the tracking station. The default export is a Svelte
// component; the shell mounts and unmounts it.
//
// The overlay is one thing: vessel cards over KSP's own tracking station.
// It declares no capabilities, because it hides nothing of stock's.
//
// The mod does not register this entry yet. NovaUiOverrideAddon needs
//   topic.SetOverride("TRACKSTATION", "@nova/tracking");
// and the mod must publish the `NovaVesselPointer` topic
// (src/design/model.ts; specs/ui-design.md §14).

import './init';
import TrackingOverlay from './components/tracking/TrackingOverlay.svelte';

export default TrackingOverlay;
