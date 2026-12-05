// SPDX-License-Identifier: Apache-2.0
//
// One header: what it alone takes in each unit, the includes around it, and
// what its code is the cause of.

import { Fact, NotFound, PageHead, Section } from "../components/ui";
import { dur, partlyEstimated, pct, size } from "../format";
import { FileTree } from "./CompileTree";
import { useNamed } from "./hooks";
import { IncludesAround, UnitShares, type UnitShare } from "./shared";
import { FileViews, sourceHref } from "./Source";

interface HeaderRow {
  file: string;
  path: string;
  spelled: string | null;
  preprocess_ns: number;
  parse_ns: number;
  est_ns: number;
  samples: number;
  passes_ns: number;
  units: number;
  files: number;
  bytes: number | null;
  all_units: number;
}

export function HeaderPage({ file, compile }: { file: string; compile: number }) {
  const rows = useNamed<HeaderRow>("header", { file });
  const units = useNamed<UnitShare>("header_units", { file });
  if (rows === null) return <div className="splash loading muted">Loading…</div>;
  const h = rows[0];
  if (!h) return <NotFound />;
  const own = h.preprocess_ns + h.parse_ns + h.passes_ns;
  return (
    <div className="page">
      <PageHead kind="header" title={h.path} mono views={<FileViews times={`#/headers/${file}`} source={sourceHref(file)} shown="times" />} />
      <Section
        title="Preprocessing, parsing and optimization"
        aside={
          <span className="head-value" title="Preprocessing and parsing the file, without the files it includes (reading it, its functions' bodies and what it declares), and optimizing the functions defined in it; summed over units; not the instances of templates its lines request, which are where they are requested first">
            {partlyEstimated(own, h.est_ns, h.samples)}
          </span>
        }
      >
        {units ? (
          <UnitShares
            rows={units}
            label="all units"
            facts={
              <>
                <Fact value={`${h.units} of ${h.all_units}`} label="units" title="Units whose includes lead to it" />
                <Fact value={dur(h.preprocess_ns)} label="preprocessing" title="Of it, preprocessing (and lexing) the file" />
                {h.passes_ns > 0 && <Fact value={dur(h.passes_ns)} label="optimization" title="Of it, optimizing the functions defined in it, but templates' instances; a function inlined into another is optimized as part of that one" />}
                <Fact value={h.files} label="files" title="Files its includes lead to, in any unit" />
                <Fact value={h.bytes !== null ? size(h.bytes) : "unknown"} label="size" title="Size of the file" />
              </>
            }
          />
        ) : (
          <div className="splash loading muted">Loading…</div>
        )}
      </Section>
      <IncludesAround file={file} />
      <Section title="Its code">
        <FileTree
          file={file}
          label={h.spelled ?? h.path}
          facts={(root) => <Fact value={pct(root.value, compile)} label="of compile" title="Of the wall time of all units" />}
        />
      </Section>
    </div>
  );
}
