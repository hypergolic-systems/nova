// A vessel as the old mod's per-part NovaPart topics describe it, with one
// of every kind of row the old power view draws: two solar panels (one
// folded, one out and retractable), an RTG, a fuel cell, a command pod with
// a test load, a probe with its stored-commands ledger, a reaction wheel, a
// light, a pumped radiator, a tripped ion engine, two landing legs (one
// moving), a cryogenic tank with a cooler, and two batteries.

import type { NovaPart } from '../../../telemetry/nova-topics';
import { InsulationTier, IonTripReason } from '../../../telemetry/nova-topics';
import type { NovaPartHandle } from '../../../telemetry/use-nova-parts.svelte';

function part(id: string, title: string, state: Partial<NovaPart>): NovaPartHandle {
  return {
    struct: { id, name: title.toLowerCase(), title, parentId: null },
    state: {
      id, resources: [], solar: [], battery: [], wheel: [], light: [], tank: [], command: [], probe: [],
      fuelCell: [], rtg: [], radiator: [], antenna: [], decoupler: [], engine: [], nuclear: [], ion: [], goo: [],
      landingLeg: [],
      ...state,
    },
  };
}

export const LEGACY_PARTS: NovaPartHandle[] = [
  part('101', 'SP-W 3x2', { solar: [{ rate: 0, maxRate: 0, deployed: false, sunlit: true, retractable: true, ratedRate: 150 }] }),
  part('102', 'OX-4L 1x6', { solar: [{ rate: 180, maxRate: 230, deployed: true, sunlit: true, retractable: true, ratedRate: 230 }] }),
  part('103', 'PB-NUK', {
    rtg: [{ currentRate: 98.7, currentPower: 120, referencePower: 125, declineWattsPerKerbinYear: 1.2, wasteHeatW: 0, exportW: 0, rejectionW: 0, currentTempC: 0, maxOperatingTempC: 0, dTdtCps: 0 }],
  }),
  part('104', 'Fuel Cell', {
    fuelCell: [{ currentOutput: 1200, maxOutput: 2500, isActive: true, validUntilSec: 60, manifoldFraction: 0.55, refillActive: true }],
  }),
  part('105', 'Mk1 Command Pod', {
    command: [{ idleRate: 5, testLoadRate: 1000, testLoadMaxRate: 1000, testLoadActive: true, idleRated: 5 }],
  }),
  part('106', 'OKTO2', {
    probe: [{
      idleRate: 3, testLoadRate: 0, testLoadMaxRate: 500, testLoadActive: false, idleRated: 3, sasLevel: 0,
      commandBytes: 400, commandCapacityBytes: 1000, commandRefillBps: 1.5, commandDecayBps: 0.01, commandConsumeBps: 0,
    }],
  }),
  part('107', 'Reaction Wheel', {
    wheel: [{ motorRate: 30, busRate: 50, bufferFraction: 0.4, refillActive: true, motorRated: 150, busRated: 50 }],
  }),
  part('108', 'Illuminator', { light: [{ rate: 50, ratedRate: 50 }] }),
  part('109', 'Thermal Radiator', {
    radiator: [{ currentCoolingW: 0, maxCoolingW: 0, isDeployed: true, isDeployable: true, isRetractable: true, currentEcW: 12, maxEcW: 20 }],
  } as unknown as Partial<NovaPart>),
  part('110', 'Dawn', {
    ion: [{ tripped: true, tripReason: IonTripReason.XeStarvation, throttle: 0, ecSatisfaction: 0, xeSatisfaction: 0, coreTempK: 300, maxOperatingTempK: 600, currentEcW: 0, wasteHeatW: 0, rejectionW: 0, ratedPowerW: 8000 }],
  } as unknown as Partial<NovaPart>),
  part('111', 'LT-1 Leg', { landingLeg: [{ position: 0.5, targetPosition: 1, activated: true, isMoving: true, requiresStaging: false, startsDeployed: false, currentEcW: 4, motorPowerW: 8 }] }),
  part('112', 'LT-1 Leg', { landingLeg: [{ position: 1, targetPosition: 1, activated: true, isMoving: false, requiresStaging: false, startsDeployed: false, currentEcW: 0, motorPowerW: 8 }] }),
  part('113', 'CT-2 Cryo Tank', {
    tank: [{
      volume: 3000,
      slices: [
        { resource: 'Liquid Hydrogen', capacity: 2000, contents: 1500, tier: InsulationTier.ZBO, stage: 1, maxStage: 2, boiloffFractionPerDay: 0.0004, coolerEcW: 75, coolerHeatW: 300 },
        { resource: 'Liquid Oxygen', capacity: 1000, contents: 800, tier: InsulationTier.MLI, stage: 0, maxStage: 0, boiloffFractionPerDay: 0.01, coolerEcW: 0, coolerHeatW: 0 },
      ],
    }],
  } as unknown as Partial<NovaPart>),
  part('114', 'Z-100', { battery: [{ soc: 0.5, capacity: 360_000, rate: -40 }] }),
  part('115', 'Z-1k', { battery: [{ soc: 0.8, capacity: 3_600_000, rate: 25 }] }),
];
