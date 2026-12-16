// The parts browser's pictures, rendered by KSP and published by the Nova
// mod on Dragonglass's in-game telemetry (plugins/Nova.Client.Dragonglass:
// PartIconsTopic.cs, PartPreviewTopic.cs). Pictures are what KSP owns
// visually, so they come over Dragonglass and never through nova-server;
// which part is a Nova part, its title and its figures are the server's
// (CATALOG), and the plugin knows parts only by name.
//
// NovaPartIcons, a still picture of each part:
//
//   { "<part name>": "<base64 PNG>", ... }
//
//   Every part KSP offers that has a Nova definition, 128 px square on a
//   transparent ground. Captured on first entering the editor, a few parts
//   a frame, and sent again as the set grows; kept for the KSP process.
//   `{}` before the first capture, and wherever no picture can be made
//   (no graphics device). A part with no entry has no picture: draw the
//   placeholder.
//
// NovaPartPreview, the turning part:
//
//   "<part name>" | null    the part the stream PREVIEW_STREAM_ID shows
//
//   Op `show` with [name] starts the stream or turns it to another part;
//   [""] stops it. One stream; stopped by KSP itself when the scene changes,
//   the topic goes away or the picture cannot be made, and the frame is
//   then null. 256 px at 30 frames a second, turning about the
//   part's vertical axis. Mount `<PunchThrough id={PREVIEW_STREAM_ID}>` only
//   while the frame names the part the card shows: before that the stream
//   holds another part's picture, or none.

export const PART_ICONS_TOPIC = 'NovaPartIcons';
export const PART_PREVIEW_TOPIC = 'NovaPartPreview';
export const PREVIEW_STREAM_ID = 'nova-part-preview';

const PNG_PREFIX = 'data:image/png;base64,';

/** Each part's still picture as a data URL, by part name. Empty for a frame
 *  that is not an object of pictures; an entry that is not a picture is
 *  dropped. */
export function decodeIcons(frame: unknown): ReadonlyMap<string, string> {
  const icons = new Map<string, string>();
  if (frame === null || typeof frame !== 'object' || Array.isArray(frame)) return icons;
  for (const [name, png] of Object.entries(frame as Record<string, unknown>)) {
    if (typeof png === 'string' && png.length > 0) icons.set(name, PNG_PREFIX + png);
  }
  return icons;
}

/** The part the turning stream shows; null for none. */
export function decodePreview(frame: unknown): string | null {
  return typeof frame === 'string' && frame.length > 0 ? frame : null;
}

/** What the browser asks of the turning part: `want` gives the `show` op's
 *  arguments when the part wanted changes, and null when there is nothing
 *  to send, so that moving across tiles never asks twice for one part and
 *  closing stops the one stream once. */
export class PreviewRequest {
  #asked: string | null = null;

  /** `name` is the part the card shows, or null when no card is open. */
  want(name: string | null): [string] | null {
    const wanted = name === '' ? null : name;
    if (wanted === this.#asked) return null;
    this.#asked = wanted;
    return [wanted ?? ''];
  }

  /** Forget what was asked: KSP stopped the stream on its own (the topic
   *  went away, the scene changed, the picture failed), so the next `want`
   *  asks again. */
  forget(): void {
    this.#asked = null;
  }
}
