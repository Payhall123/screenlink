'use strict';

/**
 * Built-in JPEG encoder test (agent/jpeg-encode.js).
 *
 * The encoder is the fallback used when the native sharp binary is missing from
 * a packaged agent, so it must always produce a valid baseline JPEG. Checks the
 * marker structure byte by byte and, when sharp is available, decodes the
 * output and measures quality.
 */

const path = require('node:path');

const ROOT = path.join(__dirname, '..');
const { encodeJpeg } = require(path.join(ROOT, 'agent', 'jpeg-encode.js'));

function sharpOrNull() {
  for (const id of [path.join(ROOT, 'agent', 'node_modules', 'sharp'), 'sharp']) {
    try { return require(id); } catch {}
  }
  return null;
}

const sharp = sharpOrNull();
let failures = 0;

function check(ok, label, detail) {
  if (ok) {
    console.log(`ok   ${label}${detail ? ` — ${detail}` : ''}`);
  } else {
    failures++;
    console.log(`FAIL ${label}${detail ? ` — ${detail}` : ''}`);
  }
}

function gradient(w, h) {
  const buf = Buffer.allocUnsafe(w * h * 4);
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      const i = (y * w + x) * 4;
      buf[i] = Math.round(120 + Math.sin(x / 31) * 60);
      buf[i + 1] = Math.round(130 + Math.cos(y / 19) * 50);
      buf[i + 2] = Math.round(100 + Math.sin((x + y) / 47) * 70);
      buf[i + 3] = 255;
    }
  }
  return buf;
}

// Minimal marker walk: SOI, then segments until SOS, then entropy data + EOI.
function parseJpeg(jpg) {
  const info = { segments: [], width: 0, height: 0, components: 0, sof: null, dqt: 0, dht: 0, sos: false };
  if (jpg[0] !== 0xff || jpg[1] !== 0xd8) throw new Error('missing SOI');
  let i = 2;
  while (i < jpg.length) {
    if (jpg[i] !== 0xff) throw new Error(`expected marker at ${i}, got 0x${jpg[i].toString(16)}`);
    while (jpg[i] === 0xff) i++; // fill bytes
    const marker = jpg[i++];
    if (marker === 0xd9) { info.eoi = true; break; }
    if (marker === 0xda) {
      const len = (jpg[i] << 8) | jpg[i + 1];
      info.segments.push('SOS');
      info.sos = true;
      // Entropy-coded data follows the scan header; nothing but EOI after it.
      info.eoi = jpg[jpg.length - 2] === 0xff && jpg[jpg.length - 1] === 0xd9;
      break;
    }
    const len = (jpg[i] << 8) | jpg[i + 1];
    const body = jpg.subarray(i + 2, i + len);
    info.segments.push(marker.toString(16));
    if (marker === 0xc0) {
      info.sof = true;
      info.height = (body[1] << 8) | body[2];
      info.width = (body[3] << 8) | body[4];
      info.components = body[5];
    } else if (marker === 0xdb) {
      // One DQT segment may carry several tables (each: 1 byte id + 64 bytes).
      for (let p = 0; p < body.length; p += 1 + (body[p] >> 4 ? 128 : 64)) info.dqt += 1;
    } else if (marker === 0xc4) {
      info.dht += 1;
    }
    i += len;
  }
  if (jpg[jpg.length - 2] !== 0xff || jpg[jpg.length - 1] !== 0xd9) throw new Error('missing EOI');
  return info;
}

function psnr(a, b) {
  let se = 0;
  for (let i = 0; i < a.length; i++) {
    const d = a[i] - b[i];
    se += d * d;
  }
  const mse = se / a.length;
  return mse === 0 ? Infinity : 10 * Math.log10((255 * 255) / mse);
}

(async () => {
  console.log(`sharp: ${sharp ? 'available (decode checks on)' : 'missing (structure checks only)'}`);

  const cases = [[640, 480], [1920, 1080], [101, 57], [33, 17], [1, 1], [16, 16]];
  for (const [w, h] of cases) {
    const rgba = gradient(w, h);
    let jpg;
    try {
      jpg = encodeJpeg(rgba, w, h, 80);
    } catch (e) {
      check(false, `encode ${w}x${h}`, e.message);
      continue;
    }
    let info;
    try {
      info = parseJpeg(jpg);
    } catch (e) {
      check(false, `structure ${w}x${h}`, e.message);
      continue;
    }
    const ok =
      info.sof && info.dqt === 2 && info.dht === 4 && info.sos && info.eoi &&
      info.width === w && info.height === h && info.components === 3;
    check(ok, `structure ${w}x${h}`, `${jpg.length} B, ${info.width}x${info.height}, ${info.dqt} DQT, ${info.dht} DHT`);
  }

  // Quality should change size monotonically and stay decodable.
  const rgba = gradient(800, 600);
  const sizes = [20, 50, 80, 95].map((q) => encodeJpeg(rgba, 800, 600, q).length);
  check(sizes.every((n, i) => i === 0 || n > sizes[i - 1]), 'size grows with quality', sizes.join(' < '));

  if (sharp) {
    for (const [w, h, q] of [[1280, 720, 80], [640, 480, 95]]) {
      const source = gradient(w, h);
      const jpg = encodeJpeg(source, w, h, q);
      const meta = await sharp(jpg).metadata().catch(() => null);
      const raw = meta ? await sharp(jpg).removeAlpha().raw().toBuffer().catch(() => null) : null;
      if (!meta || !raw) { check(false, `decode ${w}x${h} q${q}`, 'sharp could not decode'); continue; }
      const src = Buffer.alloc(w * h * 3);
      for (let i = 0, j = 0; i < source.length; i += 4, j += 3) {
        src[j] = source[i]; src[j + 1] = source[i + 1]; src[j + 2] = source[i + 2];
      }
      const quality = psnr(src, raw);
      check(
        meta.format === 'jpeg' && meta.width === w && meta.height === h && quality >= 35,
        `decode ${w}x${h} q${q}`,
        `${quality.toFixed(1)} dB`
      );
    }
  }

  if (failures) {
    console.error(`\nJPEG ENCODER TEST FAILED (${failures} check(s))`);
    process.exit(1);
  }
  console.log('\nJPEG ENCODER TEST PASSED');
})();
