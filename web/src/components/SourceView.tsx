// SPDX-License-Identifier: Apache-2.0
//
// A file's text as the build read it, with what the report tells of its lines:
// a mark beside the number of each line it tells of, and at the end of a
// line what it is told of.

import { useEffect, useRef } from "react";
import { cppLanguage } from "@codemirror/lang-cpp";
import { HighlightStyle, LanguageSupport, syntaxHighlighting } from "@codemirror/language";
import { highlightSelectionMatches, search, searchKeymap } from "@codemirror/search";
import { Compartment, EditorState, RangeSetBuilder, type Extension } from "@codemirror/state";
import { Decoration, EditorView, GutterMarker, WidgetType, drawSelection, gutter, keymap, lineNumbers } from "@codemirror/view";
import { styleTags, tags as t } from "@lezer/highlight";

/** What a line is told of. */
export interface LineNote {
  /** Its time, as text (an estimate, say). */
  time?: string;
  /** Words at its end. */
  note?: string;
  title?: string;
}

/** A function's body: its lines. */
export interface BodyRange {
  start: number;
  end: number;
}

export interface SourceViewProps {
  text: string;
  notes: Map<number, LineNote>;
  /** The lines the report tells of, marked by what it tells: what they request, the files they include, the bodies they start. */
  marked: Map<number, MarkKind[]>;
  /** The line a link led to: marked apart from the one selected. */
  target: number | null;
  /** The line selected, and the body around it (shown as one). */
  line: number | null;
  body: BodyRange | null;
  /** Changed when the line is chosen from elsewhere: the view goes to it. */
  reveal: number;
  onSelect: (line: number) => void;
  /** A click on a line's number: that line is to be marked, as a link to it would. */
  onTarget: (line: number) => void;
  /** Of #include lines: where the file they name is shown, which a click on its name goes to. */
  links?: Map<number, { href: string; title: string }>;
}

/** Where the name of the file an #include line names is in it, from its start. */
function includedName(text: string): [number, number] | null {
  const m = /^\s*#\s*include\s*([<"])([^>"]*)[>"]/.exec(text);
  if (!m) return null;
  const from = m.index + m[0].length - m[2].length - 2;
  return [from, from + m[2].length + 2];
}

/** What the report tells of a line, as the list of lines has its kinds. */
export type MarkKind = "requests" | "include" | "body";

/** That the report tells of a line: a bar for each kind, in the colors of the list of lines. */
class Mark extends GutterMarker {
  constructor(readonly kinds: MarkKind[]) {
    super();
  }
  eq(other: Mark) {
    return other.kinds.join() === this.kinds.join();
  }
  toDOM() {
    const out = document.createElement("span");
    out.className = "sv-mark-group";
    for (const kind of this.kinds) {
      const bar = document.createElement("span");
      bar.className = "sv-mark " + kind;
      out.append(bar);
    }
    return out;
  }
}

class Note extends WidgetType {
  constructor(readonly text: string, readonly title: string, readonly line: number, readonly select: (line: number) => void) {
    super();
  }
  eq(other: Note) {
    return other.text === this.text && other.title === this.title && other.line === this.line;
  }
  toDOM() {
    const out = document.createElement("span");
    out.className = "sv-note";
    out.textContent = this.text;
    out.title = this.title;
    out.role = "button";
    out.tabIndex = 0;
    out.setAttribute("aria-label", `Select line ${this.line}: ${this.text}`);
    out.addEventListener("click", () => this.select(this.line));
    out.addEventListener("keydown", (event) => {
      if (event.key !== "Enter" && event.key !== " ") return;
      event.preventDefault();
      event.stopPropagation();
      this.select(this.line);
    });
    return out;
  }
}

// C++, with the names of functions defined as A::f and of templates' called as f<T>
// told as functions too, which @lezer/cpp leaves as plain names.
const cpp = new LanguageSupport(
  cppLanguage.configure({
    props: [
      styleTags({
        "FunctionDeclarator/ScopedIdentifier/Identifier": t.function(t.definition(t.variableName)),
        "CallExpression/TemplateFunction/Identifier CallExpression/TemplateFunction/ScopedIdentifier/Identifier": t.function(t.variableName),
      }),
    ],
  }),
);

// Each kind of token in a color of its own, by CSS variables (styles.css) for
// the light and the dark theme; @lezer/cpp tells the kinds apart.
const style = HighlightStyle.define([
  { tag: [t.keyword, t.controlKeyword, t.operatorKeyword, t.modifier, t.definitionKeyword, t.moduleKeyword], color: "var(--code-keyword)" },
  { tag: t.typeName, color: "var(--code-type)" },
  { tag: t.standard(t.typeName), color: "var(--code-primitive)" },
  { tag: [t.function(t.variableName), t.function(t.propertyName), t.function(t.definition(t.variableName))], color: "var(--code-function)" },
  { tag: t.namespace, color: "var(--code-namespace)" },
  { tag: [t.propertyName, t.self], color: "var(--code-property)" },
  { tag: [t.variableName, t.definition(t.variableName), t.labelName], color: "var(--code-variable)" },
  { tag: [t.operator, t.arithmeticOperator, t.logicOperator, t.bitwiseOperator, t.compareOperator, t.definitionOperator, t.updateOperator], color: "var(--code-operator)" },
  { tag: [t.string, t.character, t.special(t.string)], color: "var(--code-string)" },
  { tag: t.escape, color: "var(--code-escape)" },
  { tag: [t.number, t.bool, t.null, t.literal], color: "var(--code-number)" },
  { tag: [t.comment, t.lineComment, t.blockComment], color: "var(--code-comment)", fontStyle: "italic" },
  { tag: [t.processingInstruction, t.special(t.name)], color: "var(--code-preprocessor)" },
]);

const theme = EditorView.theme({
  "&": { color: "var(--fg)", backgroundColor: "var(--bg)", fontSize: "12.5px" },
  ".cm-scroller": { fontFamily: "var(--mono)", lineHeight: "1.55" },
  ".cm-content": { caretColor: "var(--fg)" },
  ".cm-cursor, .cm-dropCursor": { borderLeftColor: "var(--fg)" },
  ".cm-gutters": { backgroundColor: "var(--bg)", color: "var(--muted)", borderRight: "1px solid var(--line)" },
  ".cm-activeLine": { backgroundColor: "transparent" },
  "&.cm-focused .cm-selectionBackground, .cm-selectionBackground": { backgroundColor: "var(--accent-soft)" },
  ".cm-searchMatch": { backgroundColor: "var(--accent-soft)", outline: "1px solid var(--accent)" },
  ".cm-panels": { backgroundColor: "var(--bg-2)", color: "var(--fg)", borderColor: "var(--line)" },
});

/** A mark beside the number of each line the report tells of. */
function marks(p: SourceViewProps): Extension {
  const lineAt = (view: EditorView, pos: number) => view.state.doc.lineAt(pos).number;
  return gutter({
    class: "sv-marks",
    lineMarker: (view, line) => {
      const number = lineAt(view, line.from);
      const kinds = p.marked.get(number);
      return kinds ? new Mark(kinds) : null;
    },
    lineMarkerChange: () => false,
    domEventHandlers: {
      mousedown: (view, line) => {
        p.onSelect(lineAt(view, line.from));
        return true;
      },
    },
  });
}

/** The selected line, the body around it, and what lines are told of at their ends. */
function decorations(p: SourceViewProps, doc: EditorState["doc"], select: (line: number) => void): Extension {
  const builder = new RangeSetBuilder<Decoration>();
  const lines = new Set<number>([...p.notes.keys(), ...(p.links?.keys() ?? [])]);
  if (p.line !== null) lines.add(p.line);
  if (p.target !== null) lines.add(p.target);
  if (p.body) for (let l = p.body.start; l <= Math.min(p.body.end, doc.lines); l++) lines.add(l);
  for (const number of [...lines].sort((a, b) => a - b)) {
    if (number < 1 || number > doc.lines) continue;
    const line = doc.line(number);
    const classes = [number === p.target ? "sv-line-target" : "", number === p.line ? "sv-line-chosen" : "", p.body && number >= p.body.start && number <= p.body.end ? "sv-line-body" : ""].filter(Boolean).join(" ");
    if (classes) builder.add(line.from, line.from, Decoration.line({ class: classes }));
    const link = p.links?.get(number);
    const name = link && includedName(line.text);
    if (link && name) builder.add(line.from + name[0], line.from + name[1], Decoration.mark({ class: "sv-link", attributes: { "data-href": link.href, title: link.title } }));
    const note = p.notes.get(number);
    const text = [note?.time, note?.note].filter(Boolean).join(" · ");
    if (text) builder.add(line.to, line.to, Decoration.widget({ widget: new Note(text, note?.title ?? "", number, select), side: 1 }));
  }
  return EditorView.decorations.of(builder.finish());
}

export function SourceView(p: SourceViewProps) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);
  const annotations = useRef(new Compartment());
  const props = useRef(p);
  props.current = p;
  // The view and the reveal it went to its line for.
  const scrolled = useRef<[EditorView, number] | null>(null);
  // Made again for another text only.
  useEffect(() => {
    const select = EditorView.domEventHandlers({
      // The name of a file an #include line names: to where it is shown.
      click: (event) => {
        const to = (event.target as HTMLElement).closest?.(".sv-link")?.getAttribute("data-href");
        if (!to) return false;
        location.hash = to;
        return true;
      },
      mouseup: (event, v) => {
        if ((event.target as HTMLElement).closest?.(".sv-link")) return false;
        if (!v.state.selection.main.empty) return false;
        props.current.onSelect(v.state.doc.lineAt(v.state.selection.main.head).number);
        return false;
      },
    });
    const state = EditorState.create({
      doc: p.text,
      extensions: [
        lineNumbers({
          domEventHandlers: {
            mousedown: (v, line) => {
              props.current.onTarget(v.state.doc.lineAt(line.from).number);
              return true;
            },
          },
        }),
        annotations.current.of([]),
        drawSelection(),
        EditorState.readOnly.of(true),
        cpp,
        syntaxHighlighting(style),
        search({ top: true }),
        highlightSelectionMatches(),
        keymap.of(searchKeymap),
        theme,
        select,
      ],
    });
    const v = new EditorView({ state, parent: host.current! });
    view.current = v;
    // Where the code was scrolled to, kept in the history's entry: going back to it, it is there again.
    const saved = (history.state as { codeTop?: number } | null)?.codeTop;
    if (saved !== undefined) {
      scrolled.current = [v, props.current.reveal];
      v.requestMeasure({ read: () => null, write: () => (v.scrollDOM.scrollTop = saved) });
    }
    let frame = 0;
    const keep = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => history.replaceState({ ...(history.state ?? {}), codeTop: v.scrollDOM.scrollTop }, ""));
    };
    v.scrollDOM.addEventListener("scroll", keep);
    return () => {
      cancelAnimationFrame(frame);
      v.scrollDOM.removeEventListener("scroll", keep);
      v.destroy();
      view.current = null;
    };
  }, [p.text]);
  useEffect(() => {
    const v = view.current;
    if (!v) return;
    const doc = v.state.doc;
    v.dispatch({ effects: annotations.current.reconfigure([marks(p), decorations(p, doc, (line) => props.current.onSelect(line))]) });
  }, [p.text, p.notes, p.marked, p.target, p.line, p.body, p.links]);
  // To the line chosen from elsewhere: when the view is made, and when told.
  useEffect(() => {
    const v = view.current;
    if (!v || p.line === null || (scrolled.current?.[0] === v && scrolled.current[1] === p.reveal)) return;
    scrolled.current = [v, p.reveal];
    const line = v.state.doc.line(Math.min(Math.max(1, p.line), v.state.doc.lines));
    // Within the editor only: the page stays where it is.
    v.requestMeasure({
      read: () => v.lineBlockAt(line.from).top,
      write: (top) => {
        v.scrollDOM.scrollTop = top - v.scrollDOM.clientHeight / 2;
      },
    });
  }, [p.text, p.line, p.reveal]);
  return <div className="source-view" ref={host} />;
}
