// Regenerates the four synthetic biceps-curl boundary keypoint files from the
// real `standard.keypoints.json`. Run from the repo root:
//
//   node benchmarks/biceps_curl/make_variants.mjs benchmarks/biceps_curl
//
// The JPEG frames and the real keypoints are never modified.

const fs = require('fs');
const path = require('path');

const root = process.argv[2] || 'benchmarks/biceps_curl';
const standard = JSON.parse(fs.readFileSync(path.join(root, 'standard.keypoints.json'), 'utf8'));
const frames = JSON.parse(fs.readFileSync(path.join(root, 'standard.frames.json'), 'utf8'));

function angle(a, b, c) {
  const u1 = a.x - b.x;
  const v1 = a.y - b.y;
  const u2 = c.x - b.x;
  const v2 = c.y - b.y;
  const n1 = Math.hypot(u1, v1);
  const n2 = Math.hypot(u2, v2);
  if (n1 < 1e-6 || n2 < 1e-6) return 0;
  const cos = Math.max(-1, Math.min(1, (u1 * u2 + v1 * v2) / (n1 * n2)));
  return (Math.acos(cos) * 180) / Math.PI;
}

function clone(value) {
  return JSON.parse(JSON.stringify(value));
}

// shallow: rotate each wrist back towards full extension until the elbow angle
// stops at 100 degrees.
const shallow = {
  frames: standard.frames.map((frame) => {
    const out = clone(frame);
    if (out.keypoints.length !== 17) return out;
    for (const [s, e, w] of [[5, 7, 9], [6, 8, 10]]) {
      const shoulder = out.keypoints[s];
      const elbow = out.keypoints[e];
      const wrist = out.keypoints[w];
      if (angle(shoulder, elbow, wrist) >= 100) continue;
      const length = Math.hypot(wrist.x - elbow.x, wrist.y - elbow.y);
      let dx = elbow.x - shoulder.x;
      let dy = elbow.y - shoulder.y;
      const norm = Math.hypot(dx, dy);
      if (length < 1e-6 || norm < 1e-6) continue;
      dx = (dx / norm) * length;
      dy = (dy / norm) * length;
      const extended = { x: elbow.x + dx, y: elbow.y + dy };
      let low = 0;
      let high = 1;
      let best = wrist;
      for (let i = 0; i < 24; i += 1) {
        const t = (low + high) / 2;
        const candidate = {
          x: wrist.x + (extended.x - wrist.x) * t,
          y: wrist.y + (extended.y - wrist.y) * t,
        };
        if (angle(shoulder, elbow, candidate) < 100) low = t;
        else {
          high = t;
          best = candidate;
        }
      }
      out.keypoints[w] = { x: best.x, y: best.y, confidence: wrist.confidence };
    }
    return out;
  }),
};

// drift: during the curl, slide the leading upper arm (elbow and wrist) away
// from the torso by 0.30 shoulder widths.
const drift = {
  frames: standard.frames.map((frame) => {
    const out = clone(frame);
    if (out.keypoints.length !== 17) return out;
    const k = out.keypoints;
    const shoulderWidth = Math.hypot(k[5].x - k[6].x, k[5].y - k[6].y);
    const left = angle(k[5], k[7], k[9]);
    const right = angle(k[6], k[8], k[10]);
    const shift = 0.30 * shoulderWidth;
    const moveArm = (s, e, w) => {
      const direction = Math.sign(k[e].x - k[s].x) || 1;
      k[e] = { ...k[e], x: k[e].x + direction * shift };
      k[w] = { ...k[w], x: k[w].x + direction * shift };
    };
    if (Math.min(left, right) < 130) {
      if (left <= right) moveArm(5, 7, 9);
      else moveArm(6, 8, 10);
    }
    return out;
  }),
};

// fast: same physical keypoints, timestamps compressed to 17 ms per frame.
const fast = {
  frames: standard.frames.map((frame, index) => ({
    ...clone(frame),
    timestamp_ms: index * 17,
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
fs.writeFileSync(path.join(root, 'drift.keypoints.json'), JSON.stringify(drift));
fs.writeFileSync(path.join(root, 'fast.keypoints.json'), JSON.stringify(fast));
fs.writeFileSync(path.join(root, 'occlusion.keypoints.json'), JSON.stringify(occlusion));

// Variant manifests point at the same committed JPEGs; only the fast variant
// changes timestamps.
fs.writeFileSync(path.join(root, 'shallow.frames.json'), JSON.stringify(frames));
fs.writeFileSync(path.join(root, 'drift.frames.json'), JSON.stringify(frames));
fs.writeFileSync(path.join(root, 'occlusion.frames.json'), JSON.stringify(frames));
fs.writeFileSync(
  path.join(root, 'fast.frames.json'),
  JSON.stringify({
    frames: frames.frames.map((frame, index) => ({ ...frame, timestamp_ms: index * 17 })),
  }),
);
