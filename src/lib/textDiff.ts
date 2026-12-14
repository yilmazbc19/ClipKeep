export type InlineSpanKind = "equal" | "add" | "del";

export interface InlineSpan {
  kind: InlineSpanKind;
  text: string;
}

export type DiffRowKind = "context" | "modify" | "add" | "del" | "truncated";

export interface DiffRow {
  kind: DiffRowKind;
  leftLineNo: number | null;
  rightLineNo: number | null;
  leftText: string;
  rightText: string;
  leftSpans?: InlineSpan[];
  rightSpans?: InlineSpan[];
  truncatedCount?: number;
}

export interface TextDiffResult {
  rows: DiffRow[];
  addedLines: number;
  removedLines: number;
  unchangedLines: number;
  truncated: boolean;
  truncatedLinesCount: number;
  identical: boolean;
}

const MAX_LINES_TOTAL = 4000;
const MAX_INLINE_TOKENS = 140;

function splitNormalizedLines(raw: string): string[] {
  if (raw.length === 0) return [];
  return raw.replace(/\r\n/g, "\n").split("\n");
}

function tokenizeLine(line: string): string[] {
  if (line.length === 0) return [];
  const matches = line.match(/(\s+|[^\s\w]+|\w+)/gu);
  return matches ?? [line];
}

function pushSpan(target: InlineSpan[], kind: InlineSpanKind, text: string) {
  if (!text) return;
  const last = target[target.length - 1];
  if (last && last.kind === kind) {
    last.text += text;
  } else {
    target.push({ kind, text });
  }
}

function computeInlineSpans(
  leftLine: string,
  rightLine: string,
): { leftSpans: InlineSpan[]; rightSpans: InlineSpan[] } {
  const aTokens = tokenizeLine(leftLine);
  const bTokens = tokenizeLine(rightLine);

  if (
    aTokens.length === 0 ||
    bTokens.length === 0 ||
    aTokens.length > MAX_INLINE_TOKENS ||
    bTokens.length > MAX_INLINE_TOKENS
  ) {
    return {
      leftSpans: leftLine ? [{ kind: "del", text: leftLine }] : [],
      rightSpans: rightLine ? [{ kind: "add", text: rightLine }] : [],
    };
  }

  let pre = 0;
  const minLen = Math.min(aTokens.length, bTokens.length);
  while (pre < minLen && aTokens[pre] === bTokens[pre]) {
    pre += 1;
  }
  let suf = 0;
  while (
    suf < minLen - pre &&
    aTokens[aTokens.length - 1 - suf] === bTokens[bTokens.length - 1 - suf]
  ) {
    suf += 1;
  }

  const aMid = aTokens.slice(pre, aTokens.length - suf);
  const bMid = bTokens.slice(pre, bTokens.length - suf);
  const m = aMid.length;
  const n = bMid.length;
  const dp = new Int32Array((m + 1) * (n + 1));
  const cols = n + 1;

  for (let i = m - 1; i >= 0; i -= 1) {
    for (let j = n - 1; j >= 0; j -= 1) {
      if (aMid[i] === bMid[j]) {
        dp[i * cols + j] = dp[(i + 1) * cols + (j + 1)] + 1;
      } else {
        const down = dp[(i + 1) * cols + j];
        const right = dp[i * cols + (j + 1)];
        dp[i * cols + j] = Math.max(down, right);
      }
    }
  }

  const leftSpans: InlineSpan[] = [];
  const rightSpans: InlineSpan[] = [];

  for (let i = 0; i < pre; i += 1) {
    pushSpan(leftSpans, "equal", aTokens[i]);
    pushSpan(rightSpans, "equal", bTokens[i]);
  }

  let i = 0;
  let j = 0;
  while (i < m && j < n) {
    if (aMid[i] === bMid[j]) {
      pushSpan(leftSpans, "equal", aMid[i]);
      pushSpan(rightSpans, "equal", bMid[j]);
      i += 1;
      j += 1;
    } else if (dp[(i + 1) * cols + j] >= dp[i * cols + (j + 1)]) {
      pushSpan(leftSpans, "del", aMid[i]);
      i += 1;
    } else {
      pushSpan(rightSpans, "add", bMid[j]);
      j += 1;
    }
  }
  while (i < m) {
    pushSpan(leftSpans, "del", aMid[i]);
    i += 1;
  }
  while (j < n) {
    pushSpan(rightSpans, "add", bMid[j]);
    j += 1;
  }

  for (let k = suf; k > 0; k -= 1) {
    pushSpan(leftSpans, "equal", aTokens[aTokens.length - k]);
    pushSpan(rightSpans, "equal", bTokens[bTokens.length - k]);
  }

  return { leftSpans, rightSpans };
}

type RawOp =
  | { op: "eq"; ai: number; bi: number; text: string }
  | { op: "del"; ai: number; text: string }
  | { op: "add"; bi: number; text: string };

interface MiddleSnake {
  u: number;
  v: number;
  x: number;
  y: number;
}

/**
 * Finds an optimal middle snake in O((N+M)*D) time and O(N+M) linear space
 * using bidirectional Myers difference search.
 */
function findMiddleSnake(
  a: string[],
  a0: number,
  a1: number,
  b: string[],
  b0: number,
  b1: number,
  vf: Int32Array,
  vb: Int32Array,
): MiddleSnake | null {
  const N = a1 - a0;
  const M = b1 - b0;
  const delta = N - M;
  const isDeltaOdd = (delta & 1) !== 0;
  const maxD = Math.ceil((N + M) / 2);
  const offset = maxD + 1;

  vf[offset + 1] = 0;
  vb[offset + 1] = 0;

  for (let d = 0; d <= maxD; d += 1) {
    // Forward search
    for (let k = -d; k <= d; k += 2) {
      let x: number;
      if (k === -d || (k !== d && vf[offset + k - 1] < vf[offset + k + 1])) {
        x = vf[offset + k + 1];
      } else {
        x = vf[offset + k - 1] + 1;
      }
      let y = x - k;
      const u = x;
      const v = y;
      while (x < N && y < M && a[a0 + x] === b[b0 + y]) {
        x += 1;
        y += 1;
      }
      vf[offset + k] = x;

      if (isDeltaOdd) {
        const c = delta - k;
        if (c >= -(d - 1) && c <= d - 1 && x >= N - vb[offset + c]) {
          return { u, v, x, y };
        }
      }
    }

    // Backward search (reverse indices rx = N - xReal, ry = M - yReal, diagonal c = rx - ry = delta - k)
    for (let c = -d; c <= d; c += 2) {
      let rx: number;
      if (c === -d || (c !== d && vb[offset + c - 1] < vb[offset + c + 1])) {
        rx = vb[offset + c + 1];
      } else {
        rx = vb[offset + c - 1] + 1;
      }
      let ry = rx - c;
      const ru = rx;
      const rv = ry;
      while (rx < N && ry < M && a[a0 + N - 1 - rx] === b[b0 + M - 1 - ry]) {
        rx += 1;
        ry += 1;
      }
      vb[offset + c] = rx;

      if (!isDeltaOdd) {
        const k = delta - c;
        if (k >= -d && k <= d && vf[offset + k] >= N - rx) {
          return {
            u: N - rx,
            v: M - ry,
            x: N - ru,
            y: M - rv,
          };
        }
      }
    }
  }
  return null;
}

function myersDiffRange(
  a: string[],
  a0: number,
  a1: number,
  b: string[],
  b0: number,
  b1: number,
  vf: Int32Array,
  vb: Int32Array,
  ops: RawOp[],
): void {
  let sA = a0;
  let eA = a1;
  let sB = b0;
  let eB = b1;

  while (sA < eA && sB < eB && a[sA] === b[sB]) {
    ops.push({ op: "eq", ai: sA + 1, bi: sB + 1, text: a[sA] });
    sA += 1;
    sB += 1;
  }

  const suffixOps: RawOp[] = [];
  while (eA > sA && eB > sB && a[eA - 1] === b[eB - 1]) {
    suffixOps.push({ op: "eq", ai: eA, bi: eB, text: a[eA - 1] });
    eA -= 1;
    eB -= 1;
  }

  if (sA === eA) {
    for (let j = sB; j < eB; j += 1) {
      ops.push({ op: "add", bi: j + 1, text: b[j] });
    }
  } else if (sB === eB) {
    for (let i = sA; i < eA; i += 1) {
      ops.push({ op: "del", ai: i + 1, text: a[i] });
    }
  } else {
    const snake = findMiddleSnake(a, sA, eA, b, sB, eB, vf, vb);
    if (!snake) {
      for (let i = sA; i < eA; i += 1) {
        ops.push({ op: "del", ai: i + 1, text: a[i] });
      }
      for (let j = sB; j < eB; j += 1) {
        ops.push({ op: "add", bi: j + 1, text: b[j] });
      }
    } else {
      myersDiffRange(a, sA, sA + snake.u, b, sB, sB + snake.v, vf, vb, ops);
      for (let k = snake.u; k < snake.x; k += 1) {
        ops.push({
          op: "eq",
          ai: sA + k + 1,
          bi: sB + snake.v + (k - snake.u) + 1,
          text: a[sA + k],
        });
      }
      myersDiffRange(a, sA + snake.x, eA, b, sB + snake.y, eB, vf, vb, ops);
    }
  }

  for (let idx = suffixOps.length - 1; idx >= 0; idx -= 1) {
    ops.push(suffixOps[idx]);
  }
}

/**
 * Computes a zero-dependency linear-space Myers line diff + bounded inline word diff.
 */
export function computeTextDiff(leftText: string, rightText: string): TextDiffResult {
  if (leftText === rightText) {
    const lines = splitNormalizedLines(leftText);
    const rows: DiffRow[] = lines.slice(0, MAX_LINES_TOTAL).map((line, idx) => ({
      kind: "context",
      leftLineNo: idx + 1,
      rightLineNo: idx + 1,
      leftText: line,
      rightText: line,
    }));
    const truncatedLinesCount = Math.max(0, lines.length - MAX_LINES_TOTAL);
    const truncated = truncatedLinesCount > 0;
    if (truncated) {
      rows.push({
        kind: "truncated",
        leftLineNo: null,
        rightLineNo: null,
        leftText: "",
        rightText: "",
        truncatedCount: truncatedLinesCount,
      });
    }
    return {
      rows,
      addedLines: 0,
      removedLines: 0,
      unchangedLines: lines.length,
      truncated,
      truncatedLinesCount,
      identical: true,
    };
  }

  const allLeft = splitNormalizedLines(leftText);
  const allRight = splitNormalizedLines(rightText);

  const truncatedLinesCount = Math.max(
    0,
    Math.max(allLeft.length, allRight.length) - MAX_LINES_TOTAL,
  );
  const truncated = truncatedLinesCount > 0;
  const aFull = allLeft.length > MAX_LINES_TOTAL ? allLeft.slice(0, MAX_LINES_TOTAL) : allLeft;
  const bFull = allRight.length > MAX_LINES_TOTAL ? allRight.slice(0, MAX_LINES_TOTAL) : allRight;

  const ops: RawOp[] = [];
  const maxD = Math.ceil((aFull.length + bFull.length) / 2);
  const vecLen = maxD * 2 + 4;
  const vf = new Int32Array(vecLen);
  const vb = new Int32Array(vecLen);
  myersDiffRange(aFull, 0, aFull.length, bFull, 0, bFull.length, vf, vb, ops);

  const rows: DiffRow[] = [];
  let addedLines = 0;
  let removedLines = 0;
  let unchangedLines = 0;

  let idx = 0;
  while (idx < ops.length) {
    const cur = ops[idx];
    if (cur.op === "eq") {
      unchangedLines += 1;
      rows.push({
        kind: "context",
        leftLineNo: cur.ai,
        rightLineNo: cur.bi,
        leftText: cur.text,
        rightText: cur.text,
      });
      idx += 1;
      continue;
    }

    const dels: Array<{ ai: number; text: string }> = [];
    const adds: Array<{ bi: number; text: string }> = [];
    while (idx < ops.length && ops[idx].op !== "eq") {
      const op = ops[idx];
      if (op.op === "del") dels.push({ ai: op.ai, text: op.text });
      else if (op.op === "add") adds.push({ bi: op.bi, text: op.text });
      idx += 1;
    }

    const paired = Math.min(dels.length, adds.length);
    for (let k = 0; k < paired; k += 1) {
      removedLines += 1;
      addedLines += 1;
      const { leftSpans, rightSpans } = computeInlineSpans(dels[k].text, adds[k].text);
      rows.push({
        kind: "modify",
        leftLineNo: dels[k].ai,
        rightLineNo: adds[k].bi,
        leftText: dels[k].text,
        rightText: adds[k].text,
        leftSpans,
        rightSpans,
      });
    }
    for (let k = paired; k < dels.length; k += 1) {
      removedLines += 1;
      rows.push({
        kind: "del",
        leftLineNo: dels[k].ai,
        rightLineNo: null,
        leftText: dels[k].text,
        rightText: "",
      });
    }
    for (let k = paired; k < adds.length; k += 1) {
      addedLines += 1;
      rows.push({
        kind: "add",
        leftLineNo: null,
        rightLineNo: adds[k].bi,
        leftText: "",
        rightText: adds[k].text,
      });
    }
  }

  if (truncated) {
    rows.push({
      kind: "truncated",
      leftLineNo: null,
      rightLineNo: null,
      leftText: "",
      rightText: "",
      truncatedCount: truncatedLinesCount,
    });
  }

  return {
    rows,
    addedLines,
    removedLines,
    unchangedLines,
    truncated,
    truncatedLinesCount,
    identical: addedLines === 0 && removedLines === 0 && !truncated,
  };
}
