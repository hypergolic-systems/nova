// The parts browser's pictures, as KSP publishes them on Nova's Dragonglass
// topics (plugins/Nova.Client.Dragonglass: PartIconsTopic, PartPreviewTopic):
// what a frame decodes to, and what the browser asks of the turning part.

import { describe, expect, it } from 'vitest';
import {
  PART_ICONS_TOPIC,
  PART_PREVIEW_TOPIC,
  PREVIEW_STREAM_ID,
  PreviewRequest,
  decodeIcons,
  decodePreview,
} from './pictures';

describe('pictures', () => {
  it('names the topics and the stream as the plugin does', () => {
    expect(PART_ICONS_TOPIC).toBe('NovaPartIcons');
    expect(PART_PREVIEW_TOPIC).toBe('NovaPartPreview');
    expect(PREVIEW_STREAM_ID).toBe('nova-part-preview');
  });

  describe('decodeIcons', () => {
    it('gives each part its picture as a PNG data URL', () => {
      const icons = decodeIcons({ fuelTank: 'AAAA', 'liquidEngine.v2': 'BBBB' });
      expect(icons.size).toBe(2);
      expect(icons.get('fuelTank')).toBe('data:image/png;base64,AAAA');
      expect(icons.get('liquidEngine.v2')).toBe('data:image/png;base64,BBBB');
    });

    it('is empty for a frame that is not an object of pictures', () => {
      for (const frame of [null, undefined, 3, 'fuelTank', [], ['AAAA'], [['fuelTank', 'AAAA']]]) {
        expect(decodeIcons(frame).size).toBe(0);
      }
    });

    it('is empty for the empty frame (no pictures yet, or none can be made)', () => {
      expect(decodeIcons({}).size).toBe(0);
    });

    it('drops an entry that is not a picture and keeps the rest', () => {
      const icons = decodeIcons({ a: 'AAAA', b: 3, c: null, d: '', e: { x: 1 }, f: ['AAAA'] });
      expect([...icons.keys()]).toEqual(['a']);
    });
  });

  describe('decodePreview', () => {
    it('is the part the stream shows', () => {
      expect(decodePreview('fuelTank')).toBe('fuelTank');
    });

    it('is null when the stream shows nothing, or for a frame of another shape', () => {
      for (const frame of [null, undefined, '', 3, {}, ['fuelTank']]) {
        expect(decodePreview(frame)).toBeNull();
      }
    });
  });

  // At most one stream: the browser asks for a part only when the part it
  // wants changes, and asks for nothing when it closes.
  describe('PreviewRequest', () => {
    it('asks once for each change of part, and nothing for the same part again', () => {
      const r = new PreviewRequest();
      expect(r.want('fuelTank')).toEqual(['fuelTank']);
      expect(r.want('fuelTank')).toBeNull();
      expect(r.want('mk1pod.v2')).toEqual(['mk1pod.v2']);
    });

    it('stops with an empty name, once, and not when nothing was shown', () => {
      const r = new PreviewRequest();
      expect(r.want(null)).toBeNull();
      r.want('fuelTank');
      expect(r.want(null)).toEqual(['']);
      expect(r.want(null)).toBeNull();
      expect(r.want('')).toBeNull();
    });

    it('asks again after a stop', () => {
      const r = new PreviewRequest();
      r.want('fuelTank');
      r.want(null);
      expect(r.want('fuelTank')).toEqual(['fuelTank']);
    });

    it('asks again after forget (the topic came back, or the scene changed under it)', () => {
      const r = new PreviewRequest();
      r.want('fuelTank');
      r.forget();
      expect(r.want('fuelTank')).toEqual(['fuelTank']);
    });
  });
});
