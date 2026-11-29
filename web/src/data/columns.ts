// SPDX-License-Identifier: Apache-2.0
//
// Undoes how the view writes some columns to make the report smaller, as
// described in cli/src/columns.rs, which is where the format is defined. Every
// part of the view goes through `decodeColumns` as it is read (load.ts in the
// page, scripts/data.mjs in the scripts), so that nothing else ever sees a
// coded column: the types in types.ts are of the decoded data.
//
// Delta coding: `{"$delta": [5, 2, 0, 3]}` stands for `[5, 7, 7, 10]`, its
// first value and then the differences. Any object whose only member is
// "$delta" is such a column, wherever it is in a part.
//
// Plain TypeScript that Node runs as it is (types only), for the scripts.

/** Whether a value is a delta-coded column. */
function isDelta(value: object): value is { $delta: number[] } {
  if (!("$delta" in value)) return false;
  for (const key in value) if (key !== "$delta") return false;
  return Array.isArray((value as { $delta: unknown }).$delta);
}

/** The column a delta-coded one stands for. */
function undelta(steps: number[]): number[] {
  const out = new Array<number>(steps.length);
  let value = 0;
  for (let i = 0; i < steps.length; i++) out[i] = value += steps[i];
  return out;
}

/** A part of the view with its coded columns decoded, in place; returns it. */
export function decodeColumns<T>(part: T): T {
  return visit(part) as T;
}

function visit(value: unknown): unknown {
  if (value === null || typeof value !== "object") return value;
  if (Array.isArray(value)) {
    // Columns of numbers or strings are most of the data: none has an object to look into.
    if (value.length === 0 || typeof value[0] !== "object") return value;
    for (let i = 0; i < value.length; i++) value[i] = visit(value[i]);
    return value;
  }
  if (isDelta(value)) return undelta(value.$delta);
  const record = value as Record<string, unknown>;
  for (const key in record) record[key] = visit(record[key]);
  return record;
}
