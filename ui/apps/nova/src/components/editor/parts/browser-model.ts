// The parts browser's model: the catalogue's category tree filtered by the
// search, and what a click on a tile asks for. Pure functions; the tree's
// shape and order are the server's (Catalog.groups), never worked out here.

import type { Catalog, PartInfo } from '@nova/topic-client/proto';
import { EditorActionKind } from '@nova/topic-client/proto';
import type { CommandOp } from '@nova/topic-client/core';
import { editorActionCommand } from '../editor-actions.svelte';

export interface PartNode {
  key: string;
  title: string;
  /** Parts in this node and every descendant, after the search. */
  count: number;
  /** Only a leaf holds parts. */
  parts: PartInfo[];
  children: PartNode[];
}

/** The catalogue's categories, in its order, with the parts that match `search`. Empty nodes are dropped. */
export function buildTree(catalog: Catalog, search: string): PartNode[] {
  const needle = search.trim().toLowerCase();
  const byGroup = new Map<string, PartInfo[]>();
  for (const p of catalog.parts) {
    const list = byGroup.get(p.group);
    if (list) list.push(p);
    else byGroup.set(p.group, [p]);
  }
  const build = (g: Catalog['groups'][number], trail: string[]): PartNode | null => {
    const path = [...trail, g.title.toLowerCase()];
    const children = g.children.map((c) => build(c, path)).filter((n): n is PartNode => n !== null);
    const parts = g.children.length
      ? []
      : (byGroup.get(g.key) ?? [])
          .filter((p) => !needle || p.title.toLowerCase().includes(needle) || p.name.toLowerCase().includes(needle) || path.some((t) => t.includes(needle)))
          .sort((a, b) => a.title.localeCompare(b.title));
    const count = parts.length + children.reduce((n, c) => n + c.count, 0);
    return count ? { key: g.key, title: g.title, count, parts, children } : null;
  };
  return catalog.groups.map((g) => build(g, [])).filter((n): n is PartNode => n !== null);
}

/** The selected category if it is still in the tree, else the first, else none. */
export function pickCategory(tree: PartNode[], selected: string | null): string | null {
  if (selected !== null && tree.some((n) => n.key === selected)) return selected;
  return tree[0]?.key ?? null;
}

/**
 * A click on a tile (or on nothing): with something held it throws that
 * away and picks nothing (stock's OnPartListIconTap); otherwise it picks the tile's part.
 */
export function clickCommand(held: string | null, tile: string | null): CommandOp | null {
  if (held !== null) return editorActionCommand(EditorActionKind.DISCARD_HELD);
  if (tile === null) return null;
  return editorActionCommand(EditorActionKind.PICK_PART, 0, tile);
}
