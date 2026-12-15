// The rack header's vessel name. From nova-server (whenever a server
// address is known): the session's active vessel's name in VESSELS, and
// nothing while either is missing, never the id. From the old mod's
// vessel-state topic otherwise.

export function headerName(
  fromServer: boolean,
  activeId: number | undefined,
  vessels: ReadonlyMap<number, { name: string }> | undefined,
  legacyName: string | undefined,
): string | undefined {
  if (!fromServer) return legacyName;
  return activeId ? vessels?.get(activeId)?.name : undefined;
}
