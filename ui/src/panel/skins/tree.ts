// For the skins' tests: a skin component's element tree without a DOM, function components (Tags,
// Lamp, Dial) expanded, with each element's classes, inline style, text and effect track.
import { Fragment, type VNode } from 'preact';

export interface Node {
  /** The element's tag ('' for a text node). */
  tag: string;
  cls: string;
  style: Record<string, string>;
  text: string;
  /** The effect track it is on (data-fx), and how many steps behind (data-fx-k). */
  fx: string | null;
  k: number;
  children: Node[];
}

export function tree(v: unknown): Node[] {
  if (v === null || v === undefined || typeof v === 'boolean') return [];
  if (typeof v === 'string' || typeof v === 'number') return [{ tag: '', cls: '', style: {}, text: String(v), fx: null, k: 0, children: [] }];
  if (Array.isArray(v)) return v.flatMap(tree);
  const n = v as VNode<Record<string, unknown>>;
  if (typeof n.type === 'function' && n.type !== Fragment) return tree((n.type as (p: unknown) => unknown)(n.props));
  const children = tree(n.props.children);
  if (n.type === Fragment) return children;
  const text = children.map((c) => c.text).join('');
  return [{
    tag: String(n.type), cls: String(n.props.class ?? ''), style: (n.props.style ?? {}) as Record<string, string>, text,
    fx: (n.props['data-fx'] as string | undefined) ?? null, k: Number(n.props['data-fx-k'] ?? 0), children,
  }];
}

/** Every node, depth first. */
export const all = (ns: Node[]): Node[] => ns.flatMap((n) => [n, ...all(n.children)]);

/** The nodes on an effect track. */
export const onTracks = (v: unknown): Node[] => all(tree(v)).filter((n) => n.fx !== null);

export const hasClass = (n: Node, c: string) => n.cls.split(' ').includes(c);
