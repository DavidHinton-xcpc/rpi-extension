/**
 * A Set that forgets its oldest entry instead of growing without bound.
 *
 * The page keeps in-memory dedupe sets for things that must be announced once
 * (settlements, connection errors). A long-lived tab would otherwise retain one
 * string per event forever. Evicting the oldest entry keeps the recent history
 * exact and only loses dedupe for events far enough back that re-announcing
 * them is harmless; clearing the whole set at the cap would forget everything
 * that was just announced.
 */
export class BoundedSet<T> {
  private readonly items = new Set<T>();

  constructor(private readonly limit: number) {
    if (!Number.isSafeInteger(limit) || limit <= 0)
      throw new RangeError("limit must be a positive integer");
  }

  get size(): number {
    return this.items.size;
  }

  has(value: T): boolean {
    return this.items.has(value);
  }

  add(value: T): this {
    if (this.items.has(value)) return this;
    // Set iteration is insertion-ordered, so the first key is the oldest.
    while (this.items.size >= this.limit) {
      const oldest = this.items.values().next();
      if (oldest.done) break;
      this.items.delete(oldest.value);
    }
    this.items.add(value);
    return this;
  }

  clear(): void {
    this.items.clear();
  }
}
