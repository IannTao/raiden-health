// Regenerates the four synthetic standing-press boundary keypoint files from
// the real `standard.keypoints.json`. Run from the repo root:
//
//   node benchmarks/shoulder_press/make_variants.cjs benchmarks/shoulder_press
//
// The JPEG frames and the real keypoints are never modified.

const fs = require('fs');
const path = require('path');

const root = process.argv[2] || 'benchmarks/shoulder_press';
const standard = JSON.parse(fs.readFileSync(path.join(root, 'standard.keypoints.json'), 'utf8'));
const frames = JSON.parse(fs.readFileSync(path.join(root, 'standard.frames.json'), 'utf8'));

function clone(value) {
  return JSON.parse(JSON.stringify(value));
}

// Indices in COCO-17.
const LEFT_SHOULDER = 5;
const RIGHT_SHOULDER = 6;
const LEFT_WRIST = 9;
const RIGHT_WRIST = 10;

function shoulderWidth(k) {
  return Math.hypot(k[LEFT_SHOULDER].x - k[RIGHT_SHOULDER].x, k[LEFT_SHOULDER].y - k[RIGHT_SHOULDER].y);
}

function reachOf(k, wrist) {
  const shoulderY = (k[LEFT_SHOULDER].y + k[RIGHT_SHOULDER].y) / 2;
  return (shoulderY - wrist.y) / Math.max(shoulderWidth(k), 0.02);
}

// shallow: compress both wrists' vertical travel to 35% so the press never
// reaches the effective top, every press becomes an uncounted attempt.
const shallow = {
  frames: standard.frames.map((frame) => {
    const out = clone(frame);
    if (out.keypoints.length !== 17) return out;
    const k = out.keypoints;
    const shoulderY = (k[LEFT_SHOULDER].y + k[RIGHT_SHOULDER].y) / 2;
    for (const wrist of [LEFT_WRIST, RIGHT_WRIST]) {
      const reach = reachOf(k, k[wrist]);
      if (reach <= 0) continue;
      k[wrist] = { ...k[wrist], y: shoulderY - reach * 0.35 * shoulderWidth(k) };
    }
    return out;
  }),
};

// asym: during the top half of each press, lower the left wrist by 0.30
// shoulder widths so the two sides finish at clearly different heights.
const asym = {
  frames: standard.frames.map((frame) => {
    const out = clone(frame);
    if (out.keypoints.length !== 17) return out;
    const k = out.keypoints;
    const reach = Math.max(reachOf(k, k[LEFT_WRIST]), reachOf(k, k[RIGHT_WRIST]));
    if (reach < 0.8) return out;
    k[LEFT_WRIST] = {
      ...k[LEFT_WRIST],
      y: k[LEFT_WRIST].y + 0.30 * shoulderWidth(k),
    };
    return out;
  }),
};

// fast: same physical keypoints, timestamps compressed to 40 ms per frame
// (about 2.4x). Each press still lasts longer than the 0.4 s minimum but
// shorter than the 1.6 s comfortable tempo.
const fastMs = 40;
const fast = {
  frames: standard.frames.map((frame, index) => ({
    ...clone(frame),
    timestamp_ms: index * fastMs,
  })),
};

// occlusion: 38 frames (~2.53 s) without keypoints near the start.
const occlusion = {
  frames: standard.frames.map((frame, index) => {
    const out = clone(frame);
    if (index >= 10 && index < 48) out.keypoints = [];
    return out;
  }),
};

fs.writeFileSync(path.join(root, 'shallow.keypoints.json'), JSON.stringify(shallow));
fs.writeFileSync(path.join(root, 'asym.keypoints.json'), JSON.stringify(asym));
fs.writeFileSync(path.join(root, 'fast.keypoints.json'), JSON.stringify(fast));
fs.writeFileSync(path.join(root, 'occlusion.keypoints.json'), JSON.stringify(occlusion));

// Variant manifests point at the same committed JPEGs; only the fast variant
// changes timestamps.
fs.writeFileSync(path.join(root, 'shallow.frames.json'), JSON.stringify(frames));
fs.writeFileSync(path.join(root, 'asym.frames.json'), JSON.stringify(frames));
fs.writeFileSync(path.join(root, 'occlusion.frames.json'), JSON.stringify(frames));
fs.writeFileSync(
  path.join(root, 'fast.frames.json'),
  JSON.stringify({
    frames: frames.frames.map((frame, index) => ({ ...frame, timestamp_ms: index * fastMs })),
  }),
);
