// Parsing V8 stack traces into frames and classifying them (own code, dependency package, runtime internals).
// Used by the hook (inside the audited processes, so no dependencies) and by verify.

export interface Frame {
  /** Absolute file path, or `node:...` for runtime internals */
  file: string;
  line: number;
  col: number;
  fn?: string;
  /** The frame is an `await` continuation (V8 async stack trace) */
  async?: boolean;
}

const FRAME = /^\s*at (?:(async) )?(?:(.*?) \()?(.+?):(\d+):(\d+)\)?$/;

export function parseStack(stack: string): Frame[] {
  const out: Frame[] = [];
  for (const line of stack.split('\n')) {
    const m = FRAME.exec(line);
    if (!m) continue;
    let file = m[3];
    if (file.startsWith('file://')) {
      try {
        file = decodeURIComponent(new URL(file).pathname);
      } catch {
        continue;
      }
    }
    const f: Frame = { file, line: Number(m[4]), col: Number(m[5]) };
    if (m[2]) f.fn = m[2];
    if (m[1]) f.async = true;
    out.push(f);
  }
  return out;
}

export function isInternal(file: string): boolean {
  return file.startsWith('node:') || !file.startsWith('/');
}

/** The package a file belongs to (`undici`, `@resvg/resvg-js`), or undefined for code outside node_modules */
export function packageOf(file: string): string | undefined {
  const i = file.lastIndexOf('/node_modules/');
  if (i < 0) return undefined;
  const rest = file.slice(i + '/node_modules/'.length).split('/');
  return rest[0].startsWith('@') ? `${rest[0]}/${rest[1]}` : rest[0];
}
