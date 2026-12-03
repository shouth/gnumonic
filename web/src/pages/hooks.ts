// SPDX-License-Identifier: Apache-2.0
//
// What served pages share: a named query's rows as state, and the files that
// lists are filtered by.

import { useEffect, useMemo, useState } from "react";
import { named, noteMissing } from "../db/api";
import type { FileGroupSource } from "../components/Filter";

/** A query's rows once they are there; null until then, and for no name (nothing asked). */
export function useNamed<R>(name: string, params: Record<string, string | number> = {}): R[] | null {
  const key = JSON.stringify(params);
  const [rows, setRows] = useState<{ key: string; rows: R[] } | null>(null);
  useEffect(() => {
    if (!name) return;
    let live = true;
    named<R>(name, JSON.parse(key)).then(
      (r) => live && setRows({ key: name + key, rows: r }),
      (e) => {
        noteMissing(e);
        if (live) setRows({ key: name + key, rows: [] });
      },
    );
    return () => {
      live = false;
    };
  }, [name, key]);
  return rows && rows.key === name + key ? rows.rows : null;
}

/** The query "file_groups". */
interface FileGroupRow {
  file: string;
  path: string;
  found_in: string | null;
  found_system: boolean;
}

/** Files as lists filter them, numbered here: their ids are text. */
export interface Files extends FileGroupSource {
  /** A file's number; -1 for one not known. */
  number(id: string | null): number;
}

const BESIDE = "beside the sources";
const SYSTEM = "system";

function filesOf(rows: FileGroupRow[]): Files {
  const numbers = new Map(rows.map((r, i) => [r.file, i]));
  const dirs = [...new Set(rows.flatMap((r) => (r.found_in !== null && !r.found_system ? [r.found_in] : [])))].sort();
  const groups = dirs.map((name) => ({ name, system: false }));
  const dirIndex = new Map(dirs.map((d, i) => [d, i]));
  const beside = rows.some((r) => r.found_in === null) ? groups.push({ name: BESIDE, system: false }) - 1 : -1;
  const system = rows.some((r) => r.found_system) ? groups.push({ name: SYSTEM, system: true }) - 1 : -1;
  return {
    number: (id) => (id === null ? -1 : numbers.get(id) ?? -1),
    str: (f) => rows[f]?.path ?? "?",
    fileGroups: groups,
    groupOfFile: (f) => {
      const r = rows[f];
      if (!r) return undefined;
      if (r.found_in === null) return beside;
      return r.found_system ? system : dirIndex.get(r.found_in);
    },
    underOfFile: (f) => (rows[f] ? rows[f].found_in ?? "" : undefined),
  };
}

/** The files lists are filtered by; null until they are there. */
export function useFiles(): Files | null {
  const rows = useNamed<FileGroupRow>("file_groups");
  return useMemo(() => (rows ? filesOf(rows) : null), [rows]);
}
