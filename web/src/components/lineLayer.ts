// SPDX-License-Identifier: Apache-2.0
//
// Lines of a map drawn with WebGL on a canvas as large as the view, anew for
// every view: moving and zooming are only drawing again, which the GPU does
// for many thousands of lines at once. A curve is one instance: the vertex
// shader puts a strip along it, from its points and the tangent there, as
// wide on the screen at any zoom; the fragment shader fades it along its
// length (strong at the ends), dashes it (by its length as drawn) and smooths
// its edges.

/** A cubic Bézier curve on the map: its ends and the points between that bend it. */
export type Curve = [number, number, number, number, number, number, number, number];

/** Where the view is: a point of the map at (x, y) is on the screen at (x, y) * k + (dx, dy). */
export interface LineView {
  dx: number;
  dy: number;
  k: number;
}

/** How lines look: color (any CSS color), opacity, its fading along them (opacity at the ends and in the middle), width on the screen. */
export interface LineLook {
  color: string;
  alpha: number;
  fade?: [number, number];
  width: number;
}

export interface Line {
  curve: Curve;
  dashed: boolean;
}

/** Pieces a curve's strip has: straight, each from one point of the curve to the next. */
const PIECES = 32;

// Dashes are measured along the pieces as drawn, from the curve's start: the
// curve's parameter goes at an uneven pace along it (slowly at the ends of
// an include's S, fast in its middle), so dashes by it would be crushed and
// stretched.
const VERTEX = `#version 300 es
in vec2 along;
in vec4 ends;
in vec4 bends;
in vec2 meta;
uniform vec2 size;
uniform vec3 view;
uniform float reach;
const int PIECES = ${PIECES};
out float vAlong;
out float vDist;
out float vSide;
out float vDashed;
vec2 point(float t) {
  float s = 1.0 - t;
  return s * s * s * ends.xy + 3.0 * s * s * t * bends.xy + 3.0 * s * t * t * bends.zw + t * t * t * ends.zw;
}
void main() {
  float t = along.x;
  float s = 1.0 - t;
  vec2 p0 = ends.xy;
  vec2 p1 = bends.xy;
  vec2 p2 = bends.zw;
  vec2 p3 = ends.zw;
  vec2 at = point(t);
  // The length of the pieces before this point.
  int here = int(round(t * float(PIECES)));
  float dist = 0.0;
  vec2 was = p0;
  for (int i = 1; i <= PIECES; i++) {
    if (i > here) break;
    vec2 next = point(float(i) / float(PIECES));
    dist += length(next - was);
    was = next;
  }
  vec2 d = 3.0 * s * s * (p1 - p0) + 6.0 * s * t * (p2 - p1) + 3.0 * t * t * (p3 - p2);
  float len = length(d);
  vec2 dir = len > 0.0 ? d / len : normalize(p3 - p0 + vec2(1e-6, 0.0));
  vec2 p = at * view.z + view.xy + vec2(-dir.y, dir.x) * along.y * reach;
  vec2 clip = p / size * 2.0 - 1.0;
  gl_Position = vec4(clip.x, -clip.y, 0.0, 1.0);
  vAlong = t;
  vDist = dist * view.z;
  vSide = along.y * reach;
  vDashed = meta.x;
}`;

const FRAGMENT = `#version 300 es
precision mediump float;
uniform vec4 color;
uniform vec3 fade;
uniform float width;
in float vAlong;
in float vDist;
in float vSide;
in float vDashed;
out vec4 outColor;
void main() {
  float a = color.a;
  if (fade.z > 0.5) {
    float s = vAlong < 0.35 ? mix(fade.x, fade.y, vAlong / 0.35) : vAlong > 0.65 ? mix(fade.y, fade.x, (vAlong - 0.65) / 0.35) : fade.y;
    a *= s;
  }
  a *= clamp(width * 0.5 + 0.5 - abs(vSide), 0.0, 1.0);
  if (vDashed > 0.5 && mod(vDist, 9.0) >= 6.0) discard;
  outColor = vec4(color.rgb * a, a);
}`;

/** Floats per curve: its ends, the points that bend it, whether it is dashed, and a float left over. */
const CURVE = 10;
function curves(lines: Line[]): Float32Array {
  const out = new Float32Array(lines.length * CURVE);
  lines.forEach(({ curve: [x0, y0, x1, y1, x2, y2, x3, y3], dashed }, i) => {
    out.set([x0, y0, x3, y3, x1, y1, x2, y2, dashed ? 1 : 0, 0], i * CURVE);
  });
  return out;
}

/** A CSS color as red, green, blue from 0 to 1, as the canvas's style computes it. */
function rgb(canvas: HTMLCanvasElement, color: string): [number, number, number] {
  const before = canvas.style.color;
  canvas.style.color = color;
  const m = getComputedStyle(canvas).color.match(/[\d.]+/g) ?? ["0", "0", "0"];
  canvas.style.color = before;
  return [Number(m[0]) / 255, Number(m[1]) / 255, Number(m[2]) / 255];
}

interface Batch {
  vao: WebGLVertexArrayObject;
  buffer: WebGLBuffer;
  count: number;
}

export class LineLayer {
  private gl: WebGL2RenderingContext;
  private program!: WebGLProgram;
  private quad!: WebGLBuffer;
  private at: Record<string, WebGLUniformLocation | null> = {};
  private batches = new Map<string, Batch>();
  /** The lines of each name, to put again when the context comes back. */
  private sources = new Map<string, Line[]>();
  private colors = new Map<string, [number, number, number]>();
  private lost = false;
  private listen: [string, (e: Event) => void][] = [];

  /**
   * Null when the browser has no WebGL 2. If the context is lost (the GPU
   * was reset, say), nothing is drawn until it comes back; then all is put
   * again and `restored` is called, to draw.
   */
  static on(canvas: HTMLCanvasElement, restored: () => void): LineLayer | null {
    const gl = canvas.getContext("webgl2", { premultipliedAlpha: true, antialias: false, alpha: true });
    return gl ? new LineLayer(canvas, gl, restored) : null;
  }

  private constructor(
    private canvas: HTMLCanvasElement,
    gl: WebGL2RenderingContext,
    restored: () => void,
  ) {
    this.gl = gl;
    this.start();
    this.listen = [
      [
        "webglcontextlost",
        (e) => {
          // So that it can come back.
          e.preventDefault();
          this.lost = true;
          this.batches.clear();
        },
      ],
      [
        "webglcontextrestored",
        () => {
          this.lost = false;
          this.start();
          for (const [name, lines] of this.sources) this.upload(name, lines);
          restored();
        },
      ],
    ];
    for (const [type, f] of this.listen) canvas.addEventListener(type, f);
  }

  /** What draws: the program and a curve's strip. */
  private start() {
    const gl = this.gl;
    const shader = (type: number, source: string) => {
      const s = gl.createShader(type)!;
      gl.shaderSource(s, source);
      gl.compileShader(s);
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s) ?? "shader");
      return s;
    };
    const p = gl.createProgram()!;
    gl.attachShader(p, shader(gl.VERTEX_SHADER, VERTEX));
    gl.attachShader(p, shader(gl.FRAGMENT_SHADER, FRAGMENT));
    gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p) ?? "program");
    this.program = p;
    for (const name of ["size", "view", "reach", "color", "fade", "width"]) this.at[name] = gl.getUniformLocation(p, name);
    // A curve's strip: (where along it, which side) at its corners.
    this.quad = gl.createBuffer()!;
    gl.bindBuffer(gl.ARRAY_BUFFER, this.quad);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(Array.from({ length: PIECES + 1 }, (_, i) => [i / PIECES, -1, i / PIECES, 1]).flat()), gl.STATIC_DRAW);
  }

  /** Puts lines to draw by a name, in place of those it had. */
  set(name: string, lines: Line[]) {
    if (lines.length) this.sources.set(name, lines);
    else this.sources.delete(name);
    if (!this.lost) this.upload(name, lines);
  }

  private upload(name: string, lines: Line[]) {
    const gl = this.gl;
    const old = this.batches.get(name);
    if (old) {
      gl.deleteBuffer(old.buffer);
      gl.deleteVertexArray(old.vao);
      this.batches.delete(name);
    }
    if (lines.length === 0) return;
    const data = curves(lines);
    const vao = gl.createVertexArray()!;
    gl.bindVertexArray(vao);
    const attribute = (name: string) => gl.getAttribLocation(this.program, name);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.quad);
    gl.enableVertexAttribArray(attribute("along"));
    gl.vertexAttribPointer(attribute("along"), 2, gl.FLOAT, false, 0, 0);
    const buffer = gl.createBuffer()!;
    gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
    gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
    const per = (name: string, size: number, offset: number) => {
      const a = attribute(name);
      gl.enableVertexAttribArray(a);
      gl.vertexAttribPointer(a, size, gl.FLOAT, false, CURVE * 4, offset * 4);
      gl.vertexAttribDivisor(a, 1);
    };
    per("ends", 4, 0);
    per("bends", 4, 4);
    per("meta", 2, 8);
    gl.bindVertexArray(null);
    this.batches.set(name, { vao, buffer, count: lines.length });
  }

  /** Draws the lines of some names, in order, each as it looks, in a view of a size (CSS pixels). */
  draw(width: number, height: number, view: LineView, layers: [string, LineLook][]) {
    const { gl, canvas } = this;
    if (this.lost) return;
    const scale = window.devicePixelRatio || 1;
    const [w, h] = [Math.round(width * scale), Math.round(height * scale)];
    if (canvas.width !== w || canvas.height !== h) [canvas.width, canvas.height] = [w, h];
    gl.viewport(0, 0, w, h);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    gl.useProgram(this.program);
    gl.uniform2f(this.at.size, width, height);
    gl.uniform3f(this.at.view, view.dx, view.dy, view.k);
    for (const [name, look] of layers) {
      const batch = this.batches.get(name);
      if (!batch) continue;
      let color = this.colors.get(look.color);
      if (!color) this.colors.set(look.color, (color = rgb(canvas, look.color)));
      const [r, g, b] = color;
      gl.uniform4f(this.at.color, r, g, b, look.alpha);
      gl.uniform3f(this.at.fade, look.fade?.[0] ?? 1, look.fade?.[1] ?? 1, look.fade ? 1 : 0);
      gl.uniform1f(this.at.width, look.width);
      gl.uniform1f(this.at.reach, look.width / 2 + 1);
      gl.bindVertexArray(batch.vao);
      gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 2 * (PIECES + 1), batch.count);
    }
    gl.bindVertexArray(null);
  }

  /** Gives the context back: a page can have only so many. */
  dispose() {
    for (const [type, f] of this.listen) this.canvas.removeEventListener(type, f);
    if (!this.lost) {
      for (const name of [...this.batches.keys()]) this.upload(name, []);
      this.gl.deleteBuffer(this.quad);
      this.gl.deleteProgram(this.program);
    }
    this.sources.clear();
    // Once the canvas is gone: one put back at once (React does that, in
    // development) gets the same context.
    setTimeout(() => {
      if (!this.canvas.isConnected) this.gl.getExtension("WEBGL_lose_context")?.loseContext();
    });
  }
}
