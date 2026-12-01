// SPDX-License-Identifier: Apache-2.0
//
// Moving between files on the source page: where a file's source is shown,
// the lines of other files that include it (below the code), and from a line
// to the page that details what it requests.

import { useEffect, useMemo, useState } from "react";
import type { Model } from "../data/model";
import type { OnDemand, Sid } from "../data/types";
import { pathParts, plural } from "../format";
import { href } from "../route";
import { Table } from "../components/Table";
import { Name, Section } from "../components/ui";

/** An #include line of another file that names this one: where, and the units that read it there and that read nothing there. */
export interface Includer {
  file: Sid;
  line: number;
  read: number[];
  skipped: number[];
}

/** Where a file's source is shown: in the unit given when that reads it, else of all units. */
export function sourceOfFile(m: Model, file: Sid, unit: number | null, line?: number): string | undefined {
  const row = m.sourceRow(file);
  if (row === undefined) return undefined;
  return href.source(row, unit !== null && m.unitsReading(file).includes(unit) ? unit : null, line);
}

/** Whether the parts given are read, reading them when not. */
function useParts(m: Model, parts: (keyof OnDemand)[]): boolean {
  const key = parts.join(" ");
  const has = m.hasDetails([], undefined, undefined, parts);
  // Counted up when they have been read, to show them.
  const [, read] = useState(0);
  useEffect(() => {
    if (m.hasDetails([], undefined, undefined, parts)) return;
    let live = true;
    void m.readDetails([], undefined, undefined, parts).then(() => live && read((n) => n + 1));
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [m, key]);
  return has;
}

/** The page of what a line requests, over all units, once the list of such lines is read. */
export function useChainPage(m: Model, file: Sid, line: number | null, requests: boolean): string | undefined {
  const listed = useParts(m, requests ? ["request-lines"] : []);
  return useMemo(() => {
    if (!requests || !listed || line === null) return undefined;
    const L = m.requestLines();
    for (let i = 0; i < L.file.length; i++) if (L.file[i] === file && L.line[i] === line) return href.requestLine(i);
    return undefined;
  }, [m, file, line, requests, listed]);
}

/** Below the code: the lines of other files that include it, each leading to its source there. */
export function IncludedFrom({ m, unit, includers }: { m: Model; unit: number | null; includers: Includer[] }) {
  if (includers.length === 0) return null;
  return (
    <Section title="Included from" aside={<span className="head-value" title="The #include lines of other files that name it">{plural(includers.length, "line")}</span>}>
      <Table<Includer>
        rows={includers}
        rowKey={(x) => `${x.file}:${x.line}`}
        href={(x) => sourceOfFile(m, x.file, unit, x.line)}
        noun="lines"
        sort="read"
        limit={8}
        columns={[
          { id: "name", label: "Line", value: (x) => `${m.str(x.file)}:${x.line}`, render: (x) => <span className="mono" title={`${m.str(x.file)}:${x.line}`}><Name parts={pathParts(`${m.fileName(x.file)}:${x.line}`)} /></span> },
          unit === null
            ? { id: "read", label: "Read it here", num: true, width: "120px", title: "Units whose compilers read it at this line; in the others it names it, the file was read before", value: (x) => x.read.length, render: (x) => `${x.read.length} of ${x.read.length + x.skipped.length}` }
            : { id: "read", label: "Here", num: true, width: "140px", value: (x) => x.read.length, render: (x) => (x.read.length ? "read it" : "already read") },
        ]}
      />
    </Section>
  );
}
