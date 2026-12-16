// Nova SPACECENTER scene entry (routed by Nova.Client.Dragonglass's
// SceneRoutes). See `flight.ts` for the contract: DG's hud shell
// dynamic-imports this on entering the space centre, mounts the default
// export, unmounts on leaving.

import './init';
import SpaceCentreHud from './SpaceCentreHud.svelte';

export default SpaceCentreHud;
