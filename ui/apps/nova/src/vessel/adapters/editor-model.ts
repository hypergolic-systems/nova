// The editor's vessel view as a pure function of the craft document and
// its models (see editor.svelte.ts for the adapter that holds them). Apart
// from the hook so that it can be used with no Dragonglass in reach.

import type { EditorCraft } from '../../staging/editor.svelte';
import { stagingHeadline } from '../../staging/model';
import type { VesselViewModel } from '../view-model';
import { EDITOR_UNSERVED, designPower, designPropulsion } from './editor-build';

/** A pure function of the document and its models: the editor's view. */
export function editorModel(craft: EditorCraft, focusPart: number | null, highlight: (ids: string[]) => void): VesselViewModel {
  const doc = craft.doc;
  const prp = designPropulsion(doc, craft.loadout, focusPart);
  const pwr = designPower(doc);
  const parts = doc?.parts.length ?? 0;
  return {
    vessel: {
      id: 'editor',
      name: doc?.name || 'Unnamed craft',
      kind: 'Vessel',
      situation: doc ? `${parts} ${parts === 1 ? 'part' : 'parts'}` : '',
      body: '',
      crew: 0,
      parts,
      launchedUt: Number.NaN,
      orbit: { body: '', ap: null, pe: null, period: null, inclination: null },
      subsystems: { ...(prp.subsystem ? { prp: prp.subsystem } : {}), ...(pwr.subsystem ? { pwr: pwr.subsystem } : {}) },
    },
    loaded: true,
    notices: [],
    ut: 0,
    mode: 'design',
    craft: craft.status,
    forecasts: false,
    extras: { prp: prp.extras, pwr: pwr.extras },
    extraSections: [
      {
        id: 'staging',
        title: 'Staging',
        headline: stagingHeadline(craft.staging),
        instruments: [{ kind: 'staging', id: 'staging', model: craft.staging, ops: craft.stagingOps }],
      },
    ],
    // Only with a document: before one, nothing is known either way.
    unserved: doc && parts > 0 ? EDITOR_UNSERVED : [],
    unservedBy: 'nova-server',
    // Design mode has no switches: the craft is configured by the loadout
    // editor, the staging stack and the craft bar.
    control: () => {},
    highlight,
  };
}

