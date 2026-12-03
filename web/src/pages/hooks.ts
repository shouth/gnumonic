// SPDX-License-Identifier: Apache-2.0
//
// What pages share: a named query's rows as state.

import { useEffect, useState } from "react";
import { named, noteMissing } from "../db/api";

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
