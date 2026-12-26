import type { Row } from "./transcript";

export interface HistoryBlock {
  /** First row id of the block; doubles as the release key. */
  cursor: string;
  rows: Row[];
}

/** Segment flat rows at block-top row ids (blocks oldest first). */
export function segmentBlocks(rows: Row[], startIds: string[]): HistoryBlock[] {
  if (!rows.length) return [];
  const indexById = new Map(rows.map((row, index) => [row.id, index] as const));
  const boundaries: number[] = [];
  for (const id of startIds) {
    const index = indexById.get(id);
    if (index !== undefined) boundaries.push(index);
  }
  if (!boundaries.length) boundaries.push(0);
  boundaries.push(rows.length);
  const blocks: HistoryBlock[] = [];
  for (let i = 0; i + 1 < boundaries.length; i++) {
    const slice = rows.slice(boundaries[i] as number, boundaries[i + 1]);
    if (!slice.length) continue;
    blocks.push({ cursor: slice[0].id, rows: slice });
  }
  return blocks;
}

/** Payload-free image rows: the entry stays clickable, the data is gone. */
export function stripReleasedImages(rows: Row[]): Row[] {
  return rows.map((row) =>
    row.kind === "image" && !row.released
      ? {
          ...row,
          released: true,
          image: { ...row.image, data: undefined, url: undefined },
        }
      : row,
  );
}
