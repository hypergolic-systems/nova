// The flight rack's section disposition, as VesselPanel stores it under
// `nova.rack.sections`: which sections are open. Read from what an older
// build may have left there (missing, corrupt, or naming a section that no
// longer exists), falling back to the defaults for anything it cannot use.

export type SectionId = 'system' | 'power' | 'thermal' | 'prp' | 'tank' | 'science' | 'crew' | 'legs';

export const RACK_STORAGE_KEY = 'nova.rack.sections';

// Default disposition: power open on first load; everything else
// collapsed so the rack reads as a compact spine beneath the
// always-visible vessel header until the player explicitly opens
// a subsystem.
export const RACK_DEFAULTS: Readonly<Record<SectionId, boolean>> = Object.freeze({
  system: false,
  power: true,
  thermal: false,
  prp: false,
  tank: false,
  science: false,
  crew: false,
  legs: false,
});

/** The open state of every section from the stored JSON, defaults where it says nothing usable. */
export function readRackSections(raw: string | null): Record<SectionId, boolean> {
  const open = { ...RACK_DEFAULTS };
  if (!raw) return open;
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return open; // corrupt storage: keep defaults silently
  }
  if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) return open;
  const stored = parsed as Partial<Record<string, unknown>>;
  for (const k of Object.keys(RACK_DEFAULTS) as SectionId[]) {
    const v = stored[k];
    if (typeof v === 'boolean') open[k] = v;
  }
  return open;
}
