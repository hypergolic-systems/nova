// The parts browser's tree, search and click rules (browser-model.ts).

import { describe, expect, it } from 'vitest';
import type { Catalog, PartGroup, PartInfo } from '@nova/topic-client/proto';
import { EditorActionKind } from '@nova/topic-client/proto';
import { buildTree, clickCommand, pickCategory } from './browser-model';

const group = (key: string, title: string, children: PartGroup[] = []) => ({ key, title, children }) as PartGroup;
const part = (name: string, title: string, g: string) => ({ name, title, group: g }) as PartInfo;

const catalog = {
  groups: [
    group('pods', 'Command Pods'),
    group('tanks', 'Tanks', [group('tanks.1-25m', '1.25 m')]),
    group('propulsion', 'Propulsion', [
      group('propulsion.vacuum', 'Vacuum', [group('propulsion.vacuum.methalox', 'Methalox')]),
    ]),
  ],
  parts: [
    part('mk1pod', 'Mk1 Command Pod', 'pods'),
    part('fuelTank', 'Oscar-B Fuel Tank', 'tanks.1-25m'),
    part('fuelTankSmall', 'FL-T100', 'tanks.1-25m'),
    part('rv1', 'RV-1 Cub', 'propulsion.vacuum.methalox'),
    part('rv2', 'Aardvark', 'propulsion.vacuum.methalox'),
  ],
} as Catalog;

describe('buildTree', () => {
  it("keeps the catalogue's order and counts", () => {
    const tree = buildTree(catalog, '');
    expect(tree.map((n) => [n.key, n.count])).toEqual([
      ['pods', 1],
      ['tanks', 2],
      ['propulsion', 2],
    ]);
    expect(tree[0].parts.map((p) => p.name)).toEqual(['mk1pod']);
    expect(tree[1].parts).toEqual([]);
    const leaf = tree[1].children[0];
    expect(leaf.key).toBe('tanks.1-25m');
    expect(leaf.parts.map((p) => p.title)).toEqual(['FL-T100', 'Oscar-B Fuel Tank']);
    const methalox = tree[2].children[0].children[0];
    expect(methalox.parts.map((p) => p.title)).toEqual(['Aardvark', 'RV-1 Cub']);
    expect(tree[2].children[0].count).toBe(2);
  });

  it('drops empty nodes and keeps the selection valid', () => {
    expect(buildTree(catalog, 'zzzz')).toEqual([]);
    expect(pickCategory([], 'tanks')).toBeNull();
    const tree = buildTree(catalog, 'cub');
    expect(tree.map((n) => n.key)).toEqual(['propulsion']);
    expect(pickCategory(tree, 'tanks')).toBe('propulsion');
    expect(pickCategory(tree, 'propulsion')).toBe('propulsion');
    expect(pickCategory(tree, null)).toBe('propulsion');
  });

  it("matches a group's title and the KSP name, ignoring case; blank search is no filter", () => {
    const m = buildTree(catalog, 'METHALOX');
    expect(m).toHaveLength(1);
    expect(m[0].count).toBe(2);
    expect(buildTree(catalog, 'fueltanksmall')[0].count).toBe(1);
    expect(buildTree(catalog, '   ').map((n) => n.count)).toEqual([1, 2, 2]);
  });
});

describe('clickCommand', () => {
  it('picks when nothing is held', () => {
    expect(clickCommand(null, 'fuelTank')).toEqual({
      case: 'editorAction',
      value: { kind: EditorActionKind.PICK_PART, arg: 0, part: 'fuelTank' },
    });
  });
  it('throws the held part away and picks nothing', () => {
    const discard = { case: 'editorAction', value: { kind: EditorActionKind.DISCARD_HELD, arg: 0, part: '' } };
    expect(clickCommand('fuelTank', 'mk1pod')).toEqual(discard);
    expect(clickCommand('fuelTank', null)).toEqual(discard);
  });
  it('does nothing with nothing held and no tile', () => {
    expect(clickCommand(null, null)).toBeNull();
  });
});
