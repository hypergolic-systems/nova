// Nova TRACKSTATION scene entry. Dynamic-imported by Dragonglass's hud
// shell when SceneMapTopic maps "TRACKSTATION" to "@nova/tracking" and
// KSP is in the tracking station. The default export is a Svelte
// component; the shell mounts and unmounts it.
//
// The tracking station is KSP's own UI and Nova draws nothing over it:
// the component is empty. The mod does not register this entry.

import './init';
import TrackingScene from './components/tracking/TrackingScene.svelte';

export default TrackingScene;
