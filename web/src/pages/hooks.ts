// SPDX-License-Identifier: Apache-2.0
//
// What pages share: an answer as state, and a named query's rows.

import { useEffect, useState } from "react";
import { answered, ask, named, noteMissing } from "../db/api";

/**
 * An answer (see ask): undefined till it comes (at once where it is kept), null where it could not be had; none for
 * no key. `get` makes it, from what the server tells: what it makes is kept, so it is made once.
 */
export function useAnswer<T>(key: string | null, get: () => Promise<T>): T | null | undefined {
  const [held, setHeld] = useState<{ key: string; value: T | null } | undefined>(undefined);
  const now = key === null ? undefined : answered<T>(key);
  useEffect(() => {
    if (key === null || now) return;
    let live = true;
    ask(key, get).then(
      (value) => live && setHeld({ key, value }),
      (e) => {
        noteMissing(e);
        if (live) setHeld({ key, value: null });
      },
    );
    return () => {
      live = false;
    };
    // `get` is of the key.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, now === undefined]);
  if (key === null) return undefined;
  if (now) return now.value;
  return held?.key === key ? held.value : undefined;
}

/** A query's rows once they are there; null until then, and for no name (nothing asked); none where they could not be had. */
export function useNamed<R>(name: string, params: Record<string, string | number> = {}): R[] | null {
  const key = name ? `named ${name} ${JSON.stringify(params)}` : null;
  const rows = useAnswer(key, () => named<R>(name, params));
  return rows === undefined ? null : (rows ?? []);
}
