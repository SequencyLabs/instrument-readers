import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

import { convert } from 'jcampconverter';

const HERE = new URL('.', import.meta.url);
const EXPECTED = JSON.parse(readFileSync(new URL('expected.json', HERE), 'utf8'));

function shortestF32(v) {
  if (v === 0) return v;
  for (let p = 1; p <= 9; p++) {
    const n = Number(v.toPrecision(p));
    if (Math.fround(n) === v) return n;
  }
  throw new Error(`no shortest form for ${v}`);
}

function stored(type, hex) {
  const b = Buffer.from(hex, 'hex');
  return type === 'f64' ? b.readDoubleBE(0) : shortestF32(b.readFloatBE(0));
}

function ulp(v) {
  const b = Buffer.alloc(8);
  b.writeDoubleBE(Math.abs(v));
  b.writeBigUInt64BE(b.readBigUInt64BE(0) + 1n);
  return b.readDoubleBE(0) - Math.abs(v);
}

function near(a, b, relative) {
  return Math.abs(a - b) <= relative * Math.max(Math.abs(a), Math.abs(b));
}

function undoJcampconverterReversingYButNotX(y) {
  return [...y].reverse();
}

function read(name) {
  const text = readFileSync(new URL(name, HERE), 'utf8');
  const [entry, ...rest] = convert(text, { keepSpectra: true, noContour: true }).flatten;
  assert.equal(rest.length, 0);
  return entry;
}

for (const [name, want] of Object.entries(EXPECTED)) {
  test(`jcampconverter reads ${name} as 2D and finds every point`, () => {
    const entry = read(name);
    assert.equal(entry.twoD, true);
    const fid = want.data_type === 'nD NMR FID';
    const rows = want.rows.length;
    assert.equal(entry.spectra.length, want.blocks.length);
    assert.equal(entry.minMax.z.length, want.blocks.length);
    const symbols = entry.ntuples.map(v => v.symbol);
    assert.deepEqual(symbols, fid ? ['T1', 'T2', 'R', 'I'] : ['F1', 'F2', 'Y']);
    assert.deepEqual(
      entry.ntuples.slice(0, 2).map(v => v.vardim),
      [rows, want.columns],
    );
    assert.deepEqual(
      entry.ntuples.slice(0, 2).map(v => v.nucleus),
      ['13C', '1H'],
    );
    const blocks = want.blocks.map((block, i) => ({ block, page: entry.spectra[i] }));
    if (fid) {
      blocks.forEach(({ page }, i) => {
        assert.equal(page.pageSymbol, 'T1');
        assert.equal(page.pageValue, want.rows[i >> 1]);
      });
    } else {
      blocks.forEach(({ page }) => assert.equal(page.pageSymbol, 'F1'));
      const f1 = entry.spectra.map(page => page.pageValue);
      const mhz = want.rows[0] / f1[0];
      assert.ok(
        near(mhz, want.rows_reference_mhz, 1e-3),
        `F1 is read in ppm of ${mhz} MHz, the F1 reference ${want.rows_reference_mhz}`,
      );
      f1.forEach((v, i) =>
        assert.ok(near(v * mhz, want.rows[i], 1e-12), `F1 page ${i}: read ${v}, wrote ${want.rows[i]} Hz`),
      );
    }
    const [first, last] = want.x;
    const scale = want.x_reference_mhz ?? 1;
    for (const { page } of blocks) {
      assert.equal(page.data.x.length, want.columns);
      page.data.x.forEach((x, j) => {
        const wrote = first + (j * (last - first)) / (want.columns - 1);
        assert.ok(near(x * scale, wrote, 1e-12), `${name} x ${j}: read ${x}, wrote ${wrote / scale}`);
      });
    }
    let exact = 0;
    for (const { block, page } of blocks) {
      const y = fid ? page.data.y : undoJcampconverterReversingYButNotX(page.data.y);
      assert.equal(y.length, want.columns);
      block.forEach((hex, j) => {
        const value = stored(want.type, hex) * want.factor;
        if (Object.is(y[j], value)) {
          exact += 1;
        } else {
          const subnormal = Math.abs(value) < 2.2250738585072014e-308;
          assert.ok(
            subnormal ? y[j] === 0 : Math.abs(y[j] - value) <= 4 * ulp(value),
            `${name} point ${j}: read ${y[j]}, wrote ${value}`,
          );
        }
      });
    }
    if (name.startsWith('int-')) {
      assert.equal(exact, want.blocks.length * want.columns, 'every integer is exact');
    }
  });
}
