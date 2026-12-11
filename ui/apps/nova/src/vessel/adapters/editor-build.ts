// The editor's propulsion section from nova-server's craft document: what
// is in the tanks is the document's (every slice loaded full), and the
// tank loadout editor is its instrument. Engines stay whatever the other
// source described; the document does not carry them yet. Pure.

import { sampleRamp, type Subsystem } from '../../design/model';
import { designTankRows } from '../../loadout/build';
import type { LoadoutModel } from '../../loadout/model';
import type { CraftDoc } from '../../staging/model';
import { fmtPercent } from '../../ui/format';
import { qty, tankStores, totalOf } from '../build';
import type { Instrument, SectionExtras } from '../view-model';

export interface DesignPropulsion {
  /** Undefined: the craft has neither tanks nor engines. */
  subsystem: Subsystem | undefined;
  extras: SectionExtras;
}

export function designPropulsion(
  doc: CraftDoc | undefined,
  loadout: LoadoutModel,
  focusPart: number | null,
  other: { subsystem?: Subsystem; extras?: SectionExtras } = {},
): DesignPropulsion {
  const editor: Instrument = { kind: 'tank-loadout', id: 'prp/loadout', model: loadout, focusPart };
  const instruments = [...(other.extras?.instruments ?? []).filter((i) => i.kind !== 'tank-loadout'), editor];
  // No document: the other source's rows stand, and the instrument says
  // why the loadout cannot be changed.
  if (!doc) {
    return { subsystem: other.subsystem, extras: { ...other.extras, instruments: other.subsystem ? instruments : undefined } };
  }
  const rows = designTankRows(doc);
  const tanks = tankStores(rows, 0);
  // A tank's slices are litres, whatever the resource (the app's table
  // of units knows only the resources it has met).
  for (const s of tanks.stores) {
    s.unit = 'L';
    for (const c of s.children ?? []) c.unit = 'L';
  }
  const flows = other.subsystem?.flows ?? [];
  if (tanks.stores.length === 0 && flows.length === 0) return { subsystem: undefined, extras: {} };
  const tankParts = new Set(rows.map((r) => r.partId)).size;
  return {
    subsystem: {
      id: 'prp',
      headline: (_t, self) => {
        const volume = self.stores.reduce((a, s) => a + s.amount.max, 0);
        const kn = self.flows[0]?.unit === 'N' ? totalOf(self.flows[0].units) : 0;
        return self.stores.length > 0 ? `${qty(volume, 'L')} in ${tankParts} ${tankParts === 1 ? 'tank' : 'tanks'}` : `${qty(kn, 'N')} rated`;
      },
      // How full the craft is loaded, over all its tanks. Every slice
      // launches full, so this is 100% wherever there is a tank.
      tile: (t, self) => {
        const held = self.stores.reduce((a, s) => a + sampleRamp(s.amount, t), 0);
        const room = self.stores.reduce((a, s) => a + s.amount.max, 0);
        return room > 0 ? fmtPercent(held / room) : '';
      },
      stores: tanks.stores,
      flows,
      facts: [],
    },
    extras: {
      ...other.extras,
      storeActions: {},
      parts: { ...other.extras?.parts, ...tanks.parts },
      instruments,
    },
  };
}
