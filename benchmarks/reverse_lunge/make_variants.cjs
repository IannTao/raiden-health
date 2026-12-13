// Regenerates the four synthetic reverse-lunge boundary keypoint files from the
// real `standard.keypoints.json`. Run from the repo root:
//
//   node benchmarks/reverse_lunge/make_variants.cjs benchmarks/reverse_lunge
//
// The JPEG frames and the real keypoints are never modified. Each variant
// isolates exactly one boundary (lower range of motion, an inward knee at the
// bottom, compressed tempo, and a >2 s keypoint gap); the depth ramps below use
// the same plain hip-height definition the analyzer documents.

const fs = require('fs');
const path = require('path');

const root = process.argv[2] || 'benchmarks/reverse_lunge';
const standard = JSON.parse(fs.readFileSync(path.join(root, 'standard.keypoints.json'), 'utf8'));
const frames = JSON.parse(fs.readFileSync(path.join(root, 'standard.frames.json'), 'utf8'));

function clone(value) {
  return JSON.parse(JSON.stringify(value));
}

// COCO-17 indices.
const LEFT_SHOULDER = 5;
const RIGHT_SHOULDER = 6;
const LEFT_HIP = 11;
const RIGHT_HIP = 12;
const LEFT_KNEE = 13;
const RIGHT_KNEE = 14;

function usable(frame) {
  return frame.keypoints.length === 17;
}

function hipY(k) {
  return (k[LEFT_HIP].y + k[RIGHT_HIP].y) / 2;
}

function kneeY(k) {
  return (k[LEFT_KNEE].y + k[RIGHT_KNEE].y) / 2;
}

function shoulderWidth(k) {
  return Math.max(
    Math.hypot(k[LEFT_SHOULDER].x - k[RIGHT_SHOULDER].x, k[LEFT_SHOULDER].y - k[RIGHT_SHOULDER].y),
    0.02,
  );
}

// Raw hip-descent ratio, the same unit the analyzer uses (standing hip-to-knee
// span frozen at the first usable frame).
const first = standard.frames.find(usable);
const standingHipY = hipY(first.keypoints);
const hipKneeSpan = Math.max(kneeY(first.keypoints) - standingHipY, 0.02);

function rawDepth(frame) {
  if (!usable(frame)) return 0;
  return (hipY(frame.keypoints) - standingHipY) / hipKneeSpan;
}

// Depth of one rep is only final once the rep ends; the peak per rep is taken
// from the same three rep windows the annotation uses.
const repWindows = [
  [30, 70],
  [80, 120],
  [130, 168],
];
const repPeaks = repWindows.map(([start, end]) => {
  let peak = 0;
  for (let index = start; index <= end; index += 1) {
    peak = Math.max(peak, rawDepth(standard.frames[index]));
  }
  return peak;
});

function peakFor(index) {
  for (let rep = 0; rep < repWindows.length; rep += 1) {
    const [start, end] = repWindows[rep];
    if (index >= start && index <= end) return repPeaks[rep];
  }
  return 0;
}

// shallow: compress only the hip vertical travel to 45% of the real clip, so
// every rep still counts but stays below the "fully bent" depth. The knee and
// ankle keypoints are untouched, which keeps the trailing-leg signature intact.
const shallow = {
  frames: standard.frames.map((frame) => {
    const out = clone(frame);
    if (!usable(out)) return out;
    for (const hip of [LEFT_HIP, RIGHT_HIP]) {
      out.keypoints[hip].y = standingHipY + (out.keypoints[hip].y - standingHipY) * 0.45;
    }
    return out;
  }),
};

// valgus: over the last third of each rep's descent, move both knees towards the
// body midline by up to 0.45 shoulder widths. A real front-camera valgus
// collapse is exactly this medial drift at the bottom of the rep.
const valgus = {
  frames: standard.frames.map((frame, index) => {
    const out = clone(frame);
    if (!usable(out)) return out;
    const peak = peakFor(index);
    if (peak <= 0) return out;
    const depth = rawDepth(out);
    const ramp = Math.min(Math.max((depth / peak - 0.65) / 0.2, 0), 1);
    if (ramp <= 0) return out;
    const k = out.keypoints;
    const midline = (k[LEFT_HIP].x + k[RIGHT_HIP].x) / 2;
    const shift = 0.45 * shoulderWidth(k) * ramp;
    for (const knee of [LEFT_KNEE, RIGHT_KNEE]) {
      const direction = Math.sign(midline - k[knee].x) || 1;
      k[knee] = { ...k[knee], x: k[knee].x + direction * shift };
    }
    return out;
  }),
};

// fast: same physical keypoints, timestamps compressed to 26 ms per frame
// (about 2.6x). Each rep still lasts longer than the 0.3 s minimum but its
// descent is shorter than the comfortable 0.8 s tempo.
const fastMs = 26;
const fast = {
  frames: standard.frames.map((frame, index) => ({
    ...clone(frame),
    timestamp_ms: index * fastMs,
  })),
};

// occlusion: 39 frames (2.6 s at 15 FPS) without keypoints, spanning the end of
// the first rep and the standing pause after it. The interrupted half-cycle is
// discarded, so only the two complete reps after the resume count.
const occlusion = {
  frames: standard.frames.map((frame, index) => {
    const out = clone(frame);
    if (index >= 45 && index < 84) out.keypoints = [];
    return out;
  }),
};

fs.writeFileSync(path.join(root, 'shallow.keypoints.json'), JSON.stringify(shallow));
fs.writeFileSync(path.join(root, 'valgus.keypoints.json'), JSON.stringify(valgus));
fs.writeFileSync(path.join(root, 'fast.keypoints.json'), JSON.stringify(fast));
fs.writeFileSync(path.join(root, 'occlusion.keypoints.json'), JSON.stringify(occlusion));

// Variant manifests point at the same committed JPEGs; only the fast variant
// changes timestamps.
fs.writeFileSync(path.join(root, 'shallow.frames.json'), JSON.stringify(frames));
fs.writeFileSync(path.join(root, 'valgus.frames.json'), JSON.stringify(frames));
fs.writeFileSync(path.join(root, 'occlusion.frames.json'), JSON.stringify(frames));
fs.writeFileSync(
  path.join(root, 'fast.frames.json'),
  JSON.stringify({
    frames: frames.frames.map((frame, index) => ({ ...frame, timestamp_ms: index * fastMs })),
  }),
);

console.log('rep peaks', repPeaks.map((peak) => peak.toFixed(2)).join(', '));

