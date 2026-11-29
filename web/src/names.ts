// SPDX-License-Identifier: Apache-2.0
//
// Making C++ names as GCC prints them easier to read, without knowing any
// library: the nesting of their template arguments laid out on lines, the
// arguments that come again and again written once, and the names the
// standard reserves for the implementation ("__detail", "_Rb_tree") told
// apart. Nothing is left out: what is shown means the same as GCC's name.

/** A part of a name: text, or a bracketed list of comma-separated parts. */
type Item = string | Group;
interface Group {
  open: string;
  close: string;
  args: Item[][];
}

const CLOSE: Record<string, string> = { "<": ">", "(": ")", "[": "]", "{": "}" };

/** An operator's name, whose characters are not brackets: "operator<<", "operator()". */
const OPERATOR = /^operator\s*(\(\)|\[\]|<=>|<<=|>>=|->\*|->|<<|>>|<=|>=|==|!=|&&|\|\||\+\+|--|[-+*/%^&|~!=<>,]=?|""\s*\w+|(new|delete)(\[\])?)/;

/** The items of a name; brackets that do not close are text. */
function parse(name: string): Item[] {
  let i = 0;
  const seq = (close: string | null): Item[] | null => {
    const out: Item[] = [];
    let text = "";
    const flush = () => {
      if (text) out.push(text);
      text = "";
    };
    while (i < name.length) {
      const c = name[i];
      if (name.startsWith("operator", i) && !/\w/.test(name[i - 1] ?? "")) {
        const op = OPERATOR.exec(name.slice(i));
        if (op) {
          text += op[0];
          i += op[0].length;
          continue;
        }
      }
      if (close !== null && (c === close || c === ",")) break;
      if (close !== null && ">)]}".includes(c)) return null;
      if (c in CLOSE) {
        const at = i;
        const group = groupAt(c);
        if (group) {
          flush();
          out.push(group);
          continue;
        }
        i = at + 1;
        text += c;
        continue;
      }
      text += c;
      i++;
    }
    flush();
    return out;
  };
  const groupAt = (open: string): Group | null => {
    const start = i;
    i++;
    const args: Item[][] = [];
    for (;;) {
      const arg = seq(CLOSE[open]);
      if (arg === null || i >= name.length) {
        i = start;
        return null;
      }
      args.push(arg);
      if (name[i] === ",") {
        i++;
        continue;
      }
      i++;
      return { open, close: CLOSE[open], args };
    }
  };
  return seq(null) ?? [name];
}

/** The items as one line, with GCC's spaces before ">" and around commas made as one writes them. */
function flat(items: Item[]): string {
  return items
    .map((it) => (typeof it === "string" ? it : it.open + it.args.map((a) => flat(a).trim()).join(", ") + it.close))
    .join("");
}

/** The arguments of all lists, at any depth, as one line each. */
function argsOf(items: Item[], out: string[] = []): string[] {
  for (const it of items) {
    if (typeof it === "string") continue;
    for (const a of it.args) {
      out.push(flat(a).trim());
      argsOf(a, out);
    }
  }
  return out;
}

/** Replaces whole arguments equal to `what` by `by`. */
function replaceArgs(items: Item[], what: string, by: string): Item[] {
  return items.map((it) =>
    typeof it === "string" ? it : { ...it, args: it.args.map((a) => (flat(a).trim() === what ? [by] : replaceArgs(a, what, by))) },
  );
}

/** How many times an argument is in the name and the definitions so far. */
function count(all: Item[][], what: string): number {
  return all.reduce((n, items) => n + argsOf(items).filter((a) => a === what).length, 0);
}

/** A name laid out: its lines, and what each short name it uses stands for. */
export interface Pretty {
  lines: string[];
  defs: { name: string; lines: string[] }[];
}

/** Names for arguments written once: not C++, so not taken for a name in it. */
export const PLACEHOLDER = /‹[A-Z]›/g;

/** Lays out a name in lines of about `width`, with arguments that come again written once. */
export function prettyName(name: string, width = 72): Pretty {
  let main = parse(name);
  const defs: { name: string; items: Item[] }[] = [];
  // The longest first: what they stand for can have the shorter ones in it.
  const seen = [...new Set(argsOf(main))].filter((a) => a.length >= 24 && a.includes("<")).sort((a, b) => b.length - a.length);
  for (const what of seen) {
    if (defs.length >= 6) break;
    if (count([main, ...defs.map((d) => d.items)], what) < 2) continue;
    const by = `‹${String.fromCharCode(65 + defs.length)}›`;
    main = replaceArgs(main, what, by);
    for (const d of defs) d.items = replaceArgs(d.items, what, by);
    defs.push({ name: by, items: parse(what) });
  }
  return { lines: layout(main, width), defs: defs.map((d) => ({ name: d.name, lines: layout(d.items, width - 4) })) };
}

/** Lines of items: a list that does not fit has its arguments on lines of their own. */
function layout(items: Item[], width: number, indent = ""): string[] {
  const one = flat(items);
  if (indent.length + one.length <= width) return [indent + one.trim()];
  const lines: string[] = [indent];
  const add = (s: string) => (lines[lines.length - 1] += s);
  for (const it of items) {
    if (typeof it === "string") {
      add(lines[lines.length - 1].trim() === "" ? it.trimStart() : it);
      continue;
    }
    const whole = flat([it]);
    // A list of one short argument, like "<lambda()>", is not worth lines of its own.
    const short = it.args.length === 1 && whole.length <= width / 2;
    if (lines[lines.length - 1].length + whole.length <= width || it.args.length === 0 || short) {
      add(whole);
      continue;
    }
    add(it.open);
    it.args.forEach((a, n) => {
      const inner = layout(a, width, indent + "  ");
      if (n < it.args.length - 1) inner[inner.length - 1] += ",";
      lines.push(...inner);
    });
    lines.push(indent + it.close);
  }
  return lines.map((l) => l.trimEnd()).filter((l, n) => n > 0 || l.trim() !== "");
}

/** Parts of a line: text, and names the standard reserves for the implementation ("__cxx11::", "_Rb_tree"). */
export function reservedParts(text: string): { text: string; reserved: boolean }[] {
  const out: { text: string; reserved: boolean }[] = [];
  const re = /\b(__\w*|_[A-Z]\w*)(::)?/g;
  let at = 0;
  for (const m of text.matchAll(re)) {
    if (m.index > at) out.push({ text: text.slice(at, m.index), reserved: false });
    out.push({ text: m[0], reserved: true });
    at = m.index + m[0].length;
  }
  if (at < text.length) out.push({ text: text.slice(at), reserved: false });
  return out;
}
