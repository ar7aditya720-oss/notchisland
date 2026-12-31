// Minimal offline ISO/IEC 18004 QR Code generator (Versions 1-5, Byte Mode, ECC Level L)
// Zero external dependencies — works even on offline phone hotspots.
(function (global) {
  const EXP = new Array(512);
  const LOG = new Array(256).fill(0);
  let x = 1;
  for (let i = 0; i < 255; i++) {
    EXP[i] = x;
    LOG[x] = i;
    x <<= 1;
    if (x & 0x100) x ^= 0x11d;
  }
  for (let i = 255; i < 512; i++) EXP[i] = EXP[i - 255];

  const gfMul = (a, b) => (a === 0 || b === 0 ? 0 : EXP[LOG[a] + LOG[b]]);

  const rsPoly = (deg) => {
    let p = [1];
    for (let i = 0; i < deg; i++) {
      const np = new Array(p.length + 1).fill(0);
      for (let j = 0; j < p.length; j++) {
        np[j] ^= p[j];
        np[j + 1] ^= gfMul(p[j], EXP[i]);
      }
      p = np;
    }
    return p;
  };

  const rsEncode = (data, eccLen) => {
    const gen = rsPoly(eccLen);
    const res = data.concat(new Array(eccLen).fill(0));
    for (let i = 0; i < data.length; i++) {
      const coef = res[i];
      if (coef !== 0) {
        for (let j = 0; j < gen.length; j++) {
          res[i + j] ^= gfMul(gen[j], coef);
        }
      }
    }
    return res.slice(data.length);
  };

  // [size, dataCodewords, eccCodewords, alignmentCenters]
  const VERSIONS = {
    1: [21, 19, 7, []],
    2: [25, 34, 10, [6, 18]],
    3: [29, 55, 15, [6, 22]],
    4: [33, 80, 20, [6, 26]],
    5: [37, 108, 26, [6, 30]],
  };

  // BCH(15,5) format strings for ECC Level L (01) and masks 0..7
  const FORMAT_INFO = [0x77c4, 0x72f3, 0x7daa, 0x789d, 0x662f, 0x6318, 0x6c41, 0x6976];

  function encodeMatrix(text) {
    const dataBytes = Array.from(new TextEncoder().encode(String(text)));
    const n = dataBytes.length;
    let ver = 0;
    for (let v = 1; v <= 5; v++) {
      if (n <= VERSIONS[v][1] - 2) {
        ver = v;
        break;
      }
    }
    if (!ver) throw new Error('QR payload too long');

    const [size, dataCw, eccCw, aligns] = VERSIONS[ver];
    const bits = [];
    const push = (val, len) => {
      for (let i = len - 1; i >= 0; i--) bits.push((val >> i) & 1);
    };

    push(0b0100, 4); // Byte mode
    push(n, 8);
    for (const b of dataBytes) push(b, 8);
    push(0, Math.min(4, dataCw * 8 - bits.length));
    while (bits.length % 8 !== 0) bits.push(0);

    const codewords = [];
    for (let i = 0; i < bits.length; i += 8) {
      let val = 0;
      for (let j = 0; j < 8; j++) val = (val << 1) | bits[i + j];
      codewords.push(val);
    }
    const pads = [0xec, 0x11];
    let pi = 0;
    while (codewords.length < dataCw) {
      codewords.push(pads[pi % 2]);
      pi++;
    }

    const allCw = codewords.concat(rsEncode(codewords, eccCw));
    const mat = Array.from({ length: size }, () => new Array(size).fill(null));

    const placeFinder = (r0, c0) => {
      for (let dr = -1; dr <= 7; dr++) {
        for (let dc = -1; dc <= 7; dc++) {
          const r = r0 + dr;
          const c = c0 + dc;
          if (r < 0 || r >= size || c < 0 || c >= size) continue;
          const inOuter = dr >= 0 && dr <= 6 && dc >= 0 && dc <= 6;
          if (!inOuter) mat[r][c] = 0;
          else if (dr === 0 || dr === 6 || dc === 0 || dc === 6 || (dr >= 2 && dr <= 4 && dc >= 2 && dc <= 4)) {
            mat[r][c] = 1;
          } else {
            mat[r][c] = 0;
          }
        }
      }
    };

    placeFinder(0, 0);
    placeFinder(0, size - 7);
    placeFinder(size - 7, 0);

    for (const ar of aligns) {
      for (const ac of aligns) {
        if ((ar === 6 && ac === 6) || (ar === 6 && ac === size - 7) || (ar === size - 7 && ac === 6)) continue;
        for (let dr = -2; dr <= 2; dr++) {
          for (let dc = -2; dc <= 2; dc++) {
            mat[ar + dr][ac + dc] = Math.max(Math.abs(dr), Math.abs(dc)) !== 1 ? 1 : 0;
          }
        }
      }
    }

    for (let i = 8; i < size - 8; i++) {
      if (mat[6][i] === null) mat[6][i] = i % 2 === 0 ? 1 : 0;
      if (mat[i][6] === null) mat[i][6] = i % 2 === 0 ? 1 : 0;
    }

    mat[size - 8][8] = 1; // Dark module

    const isFunc = mat.map((row) => row.map((v) => v !== null));
    for (let i = 0; i < 9; i++) {
      if (i !== 6) {
        isFunc[8][i] = true;
        isFunc[i][8] = true;
      }
    }
    for (let i = 0; i < 8; i++) {
      isFunc[8][size - 1 - i] = true;
      isFunc[size - 1 - i][8] = true;
    }

    const bitStream = [];
    for (const cw of allCw) {
      for (let i = 7; i >= 0; i--) bitStream.push((cw >> i) & 1);
    }

    let bi = 0;
    let up = true;
    for (let col = size - 1; col > 0; col -= 2) {
      if (col === 6) col--;
      for (let step = 0; step < size; step++) {
        const r = up ? size - 1 - step : step;
        for (const c of [col, col - 1]) {
          if (!isFunc[r][c]) {
            mat[r][c] = bi < bitStream.length ? bitStream[bi++] : 0;
          }
        }
      }
      up = !up;
    }

    const maskBit = (mid, r, c) => {
      switch (mid) {
        case 0: return (r + c) % 2 === 0;
        case 1: return r % 2 === 0;
        case 2: return c % 3 === 0;
        case 3: return (r + c) % 3 === 0;
        case 4: return ((r >> 1) + Math.floor(c / 3)) % 2 === 0;
        case 5: return ((r * c) % 2) + ((r * c) % 3) === 0;
        case 6: return (((r * c) % 2) + ((r * c) % 3)) % 2 === 0;
        case 7: return (((r + c) % 2) + ((r * c) % 3)) % 2 === 0;
        default: return false;
      }
    };

    const coordsA = [
      [8, 0], [8, 1], [8, 2], [8, 3], [8, 4], [8, 5], [8, 7], [8, 8],
      [7, 8], [5, 8], [4, 8], [3, 8], [2, 8], [1, 8], [0, 8],
    ];
    const coordsB = [
      [size - 1, 8], [size - 2, 8], [size - 3, 8], [size - 4, 8],
      [size - 5, 8], [size - 6, 8], [size - 7, 8],
      [8, size - 8], [8, size - 7], [8, size - 6], [8, size - 5],
      [8, size - 4], [8, size - 3], [8, size - 2], [8, size - 1],
    ];

    const penalty = (m) => {
      let score = 0;
      let dark = 0;
      // N1: runs in rows & cols
      for (let r = 0; r < size; r++) {
        let run = 1;
        dark += m[r][0];
        for (let c = 1; c < size; c++) {
          dark += m[r][c];
          if (m[r][c] === m[r][c - 1]) run++;
          else { if (run >= 5) score += run - 2; run = 1; }
        }
        if (run >= 5) score += run - 2;
      }
      for (let c = 0; c < size; c++) {
        let run = 1;
        for (let r = 1; r < size; r++) {
          if (m[r][c] === m[r - 1][c]) run++;
          else { if (run >= 5) score += run - 2; run = 1; }
        }
        if (run >= 5) score += run - 2;
      }
      // N2: 2x2 blocks
      for (let r = 0; r < size - 1; r++) {
        for (let c = 0; c < size - 1; c++) {
          const s = m[r][c] + m[r][c + 1] + m[r + 1][c] + m[r + 1][c + 1];
          if (s === 0 || s === 4) score += 3;
        }
      }
      // N3: finder-like patterns
      const pat1 = '10111010000';
      const pat2 = '00001011101';
      for (let r = 0; r < size; r++) {
        const rs = m[r].join('');
        for (let c = 0; c <= size - 11; c++) {
          const seg = rs.slice(c, c + 11);
          if (seg === pat1 || seg === pat2) score += 40;
        }
      }
      for (let c = 0; c < size; c++) {
        let cs = '';
        for (let r = 0; r < size; r++) cs += m[r][c];
        for (let r = 0; r <= size - 11; r++) {
          const seg = cs.slice(r, r + 11);
          if (seg === pat1 || seg === pat2) score += 40;
        }
      }
      // N4: dark ratio balance
      const pct = (dark * 100) / (size * size);
      score += Math.floor(Math.abs(pct - 50) / 5) * 10;
      return score;
    };

    let best = null;
    let bestScore = Infinity;
    for (let mid = 0; mid < 8; mid++) {
      const m = mat.map((row, r) =>
        row.map((val, c) => (!isFunc[r][c] && maskBit(mid, r, c) ? val ^ 1 : val))
      );
      const fmt = FORMAT_INFO[mid];
      for (let i = 0; i < 15; i++) {
        const bit = (fmt >> (14 - i)) & 1;
        m[coordsA[i][0]][coordsA[i][1]] = bit;
        m[coordsB[i][0]][coordsB[i][1]] = bit;
      }
      const sc = penalty(m);
      if (sc < bestScore) {
        bestScore = sc;
        best = m;
      }
    }
    return best;
  }

  function renderToCanvas(canvas, text, quietModules = 3) {
    const matrix = encodeMatrix(text);
    const n = matrix.length;
    const total = n + quietModules * 2;
    const targetPx = Math.max(120, canvas.width || 132);
    const scale = Math.max(2, Math.floor(targetPx / total));
    const px = total * scale;
    canvas.width = px;
    canvas.height = px;
    const ctx = canvas.getContext('2d');
    ctx.fillStyle = '#ffffff';
    ctx.fillRect(0, 0, px, px);
    ctx.fillStyle = '#0c0d10';
    for (let r = 0; r < n; r++) {
      for (let c = 0; c < n; c++) {
        if (matrix[r][c]) {
          ctx.fillRect((c + quietModules) * scale, (r + quietModules) * scale, scale, scale);
        }
      }
    }
    return { size: n, px };
  }

  global.NotchQR = { encodeMatrix, renderToCanvas };
})(window);
