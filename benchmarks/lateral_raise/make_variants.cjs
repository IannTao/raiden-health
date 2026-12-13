// Regenerates the four synthetic lateral-raise boundary keypoint files from the
// real `standard.keypoints.json`. Run from the repo root:
//
//   node benchmarks/lateral_raise/make_variants.cjs benchmarks/lateral_raise
//
// The JPEG frames and the real keypoints are never modified. Each variant
// isolates exactly one boundary (a shorter range of motion, a shoulder shrug at
// the top, compressed tempo, and a >2 s keypoint gap); the angle and shrug
// ramps below use the same plain definitions the analyzer documents.

const fs = require('fs');
const path = require('path');

const root = process.argv[2] || 'benchmarks/lateral_raise';
const standard = JSON.parse(fs.readFileSync(path.join(root, 'standard.keypoints.json'), 'utf8'));
const frames = JSON.parse(fs.readFileSync(path.join(root, 'standard.frames.json'), 'utf8'));

function clone(value) {
  return JSON.parse(JSON.stringify(value));
}

// COCO-17 indices.
const LEFT_EAR = 3;
const RIGHT_EAR = 4;
const LEFT_SHOULDER = 5;
const RIGHT_SHOULDER = 6;
const LEFT_ELBOW = 7;
const RIGHT_ELBOW = 8;
const LEFT_WRIST = 9;
const RIGHT_WRIST = 10;

function usable(frame) {
  return frame.keypoints.length === 17;
}

function shoulderWidth(k) {
  return Math.max(
    Math.hypot(k[LEFT_SHOULDER].x - k[RIGHT_SHOULDER].x, k[LEFT_SHOULDER].y - k[RIGHT_SHOULDER].y),
    0.02,
  );
}

// Upper-arm elevation in degrees away from hanging straight down, the same
// magnitude the analyzer uses.
function elevation(k, shoulder, elbow) {
  const dx = k[elbow].x - k[shoulder].x;
  const dy = k[elbow].y - k[shoulder].y;
  const length = Math.hypot(dx, dy);
  if (length < 1e-6) return 0;
  return (Math.acos(Math.max(-1, Math.min(1, dy / length))) * 180) / Math.PI;
}

function armElevation(k) {
  return Math.max(
    elevation(k, LEFT_SHOULDER, LEFT_ELBOW),
    elevation(k, RIGHT_SHOULDER, RIGHT_ELBOW),
  );
}

// shallow: halve both arms' angular excursion around the shoulder, so every
// cycle still starts (above the attempt angle) but peaks well below shoulder
// height. The timing and the rest of the body are untouched.
function shallowFrame(frame) {
  const out = clone(frame);
  if (!usable(out)) return out;
  const k = out.keypoints;
  for (const [shoulder, elbow, wrist] of [
    [LEFT_SHOULDER, LEFT_ELBOW, LEFT_WRIST],
    [RIGHT_SHOULDER, RIGHT_ELBOW, RIGHT_WRIST],
  ]) {
    for (const joint of [elbow, wrist]) {
      const dx = k[joint].x - k[shoulder].x;
      const dy = k[joint].y - k[shoulder].y;
      const length = Math.hypot(dx, dy);
      if (length < 1e-6) continue;
      const angle = Math.acos(Math.max(-1, Math.min(1, dy / length)));
      const half = angle * 0.5;
      const side = Math.sign(dx) || 1;
      k[joint] = {
        ...k[joint],
        x: k[shoulder].x + side * length * Math.sin(half),
        y: k[shoulder].y + length * Math.cos(half),
      };
    }
  }
  return out;
}

// shrug: over the top part of each raise, lift the whole shoulder girdle (both
// shoulders and both arms) by up to 0.18 shoulder widths. The head stays put,
// so the shoulder-to-ear distance shrinks exactly like a real shrug.
function shrugFrame(frame) {
  const out = clone(frame);
  if (!usable(out)) return out;
  const k = out.keypoints;
  const arm = armElevation(k);
  if (arm <= 40) return out;
  const ramp = Math.min(Math.max((arm - 56) / (120 - 56), 0), 1);
  if (ramp <= 0) return out;
  const lift = 0.18 * shoulderWidth(k) * ramp;
  for (const joint of [
    LEFT_SHOULDER,
    RIGHT_SHOULDER,
    LEFT_ELBOW,
    RIGHT_ELBOW,
    LEFT_WRIST,
    RIGHT_WRIST,
  ]) {
    k[joint] = { ...k[joint], y: k[joint].y - lift };
  }
  return out;
}

const shallow = { frames: standard.frames.map(shallowFrame) };
const shrug = { frames: standard.frames.map(shrugFrame) };

// fast: same physical keypoints, timestamps compressed to 30 ms per frame
// (about 2.2x). Each rep still lasts longer than the 0.4 s minimum but its whole
// cycle is shorter than the comfortable 1.3 s tempo.
const fastMs = 30;
const fast = {
  frames: standard.frames.map((frame, index) => ({
    ...clone(frame),
    timestamp_ms: index * fastMs,
  })),
};

// occlusion: 41 frames (2.7 s at 15 FPS) without keypoints, starting near the
// end of the third rep and spanning the pause before the fourth. The interrupted
// half-cycle is discarded, and the arms must return to the sides before the next
// rep counts.
const occlusion = {
  frames: standard.frames.map((frame, index) => {
    const out = clone(frame);
    if (index >= 88 && index <= 128) out.keypoints = [];
    return out;
  }),
};

fs.writeFileSync(path.join(root, 'shallow.keypoints.json'), JSON.stringify(shallow));
fs.writeFileSync(path.join(root, 'shrug.keypoints.json'), JSON.stringify(shrug));
fs.writeFileSync(path.join(root, 'fast.keypoints.json'), JSON.stringify(fast));
fs.writeFileSync(path.join(root, 'occlusion.keypoints.json'), JSON.stringify(occlusion));

// Variant manifests point at the same committed JPEGs; only the fast variant
// changes timestamps.
fs.writeFileSync(path.join(root, 'shallow.frames.json'), JSON.stringify(frames));
fs.writeFileSync(path.join(root, 'shrug.frames.json'), JSON.stringify(frames));
fs.writeFileSync(path.join(root, 'occlusion.frames.json'), JSON.stringify(frames));
fs.writeFileSync(
  path.join(root, 'fast.frames.json'),
  JSON.stringify({
    frames: frames.frames.map((frame, index) => ({ ...frame, timestamp_ms: index * fastMs })),
  }),
);

console.log('wrote synthetic lateral-raise variants');
