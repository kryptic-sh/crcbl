// Generational handle table for live WebGPU objects.

/**
 * One resource kind's live objects, keyed the way a `crcbl_core::Handle` is.
 *
 * ONE OF THESE PER KIND, NEVER ONE FOR ALL OF THEM. `crcbl-webgpu`'s crate docs
 * and `docs/browser.md` both say why: a handle carries no kind, so
 * a buffer and a surface can hold the same eight bytes, and the opcode is the
 * only thing that says which table an id indexes. A single table keyed on handle
 * bits would let two kinds stand on each other.
 *
 * A SLOT REMEMBERS THE GENERATION IT WAS FILLED AT, which is the half a plain
 * `Map<index, object>` cannot do. A `Handle` is `{ index, generation }` precisely
 * so that a stale one is detectable: an index is reissued when the resource it
 * named is destroyed, and the generation is what distinguishes the new occupant
 * from the old. So a destroy naming a stale handle finds a slot whose generation
 * has moved on, and is the same no-op an empty slot already is — rather than
 * releasing whatever now lives at that index, which is the failure this class
 * exists to make impossible. A lookup answers `undefined` for the same reason.
 *
 * The rule the seam sets for the empty slot is in `crcbl-webgpu`'s crate docs:
 * `crcbl-render` destroys the handle it pre-allocated even when the creation it
 * belonged to failed, so a destroy naming an id nothing ever created is a legal
 * stream op and not corruption. A stale generation is the same case one step
 * later.
 *
 * @template {object} T
 */
export class HandleTable {
  /**
   * The occupied slots, by index.
   *
   * @type {Map<number, { generation: number, value: T }>}
   */
  #slots = new Map();

  /**
   * Files `value` under `handle`, replacing whatever that index held.
   *
   * Replacing rather than refusing, because a create naming an index that is
   * already occupied is what an id pool does after a destroy this replayer never
   * saw — a frame that was dropped, or a probe that asks twice — and the newer
   * handle is by construction the newer generation.
   *
   * @param {{ index: number, generation: number }} handle
   * @param {T} value
   */
  insert(handle, value) {
    this.#slots.set(handle.index, {
      generation: handle.generation,
      value,
    });
  }

  /**
   * What `handle` names, or `undefined` if its slot is empty or has been
   * reissued since.
   *
   * @param {{ index: number, generation: number }} handle
   * @returns {T | undefined}
   */
  get(handle) {
    const slot = this.#slots.get(handle.index);
    if (slot === undefined || slot.generation !== handle.generation) {
      return undefined;
    }
    return slot.value;
  }

  /**
   * Takes what `handle` names out of the table and hands it back, or answers
   * `undefined` and changes nothing.
   *
   * The `undefined` covers both no-ops at once — an empty slot and a stale
   * generation — so a caller releasing a resource writes one `if` rather than
   * two, and cannot release the live occupant of a reissued index by mistake.
   *
   * @param {{ index: number, generation: number }} handle
   * @returns {T | undefined}
   */
  remove(handle) {
    const slot = this.#slots.get(handle.index);
    if (slot === undefined || slot.generation !== handle.generation) {
      return undefined;
    }
    this.#slots.delete(handle.index);
    return slot.value;
  }

  /** How many slots are occupied. */
  get size() {
    return this.#slots.size;
  }

  /**
   * Every live object with the index it is filed under, in insertion order.
   *
   * The index alone and not the whole handle, because this is for a reader
   * looking at what is *there* — a console, the browser gate — rather than for
   * a lookup, and a lookup has {@link HandleTable#get}, which is the one that
   * must be given a generation to check.
   *
   * @returns {IterableIterator<[number, T]>}
   */
  *entries() {
    for (const [index, slot] of this.#slots) yield [index, slot.value];
  }
}
