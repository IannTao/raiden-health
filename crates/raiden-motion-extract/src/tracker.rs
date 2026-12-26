//! Single-subject selection and cross-frame smoothing for multi-person video.
//!
//! Candidate boxes come from the bundled Apache-2.0 RTMPose-s 2D model run on
//! the full frame and overlapping horizontal windows. The tracker prefers a
//! large, centred person and adds an IoU/centre continuity bonus for the
//! previously tracked subject, then smooths the box across frames so the
//! top-down 3D model sees a stable crop instead of jittering between
//! background people.

use raiden_pose::{KeypointKind, Pose};

/// Axis-aligned pixel bounding box (`x1 <= x2`, `y1 <= y2`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BBox {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
}

impl BBox {
    pub fn new(x1: f32, y1: f32, x2: f32, y2: f32) -> Self {
        Self {
            x1: x1.min(x2),
            y1: y1.min(y2),
            x2: x1.max(x2),
            y2: y1.max(y2),
        }
    }

    pub fn width(&self) -> f32 {
        (self.x2 - self.x1).max(0.0)
    }

    pub fn height(&self) -> f32 {
        (self.y2 - self.y1).max(0.0)
    }

    pub fn area(&self) -> f32 {
        self.width() * self.height()
    }

    pub fn center(&self) -> (f32, f32) {
        ((self.x1 + self.x2) * 0.5, (self.y1 + self.y2) * 0.5)
    }

    pub fn iou(&self, other: &BBox) -> f32 {
        let x1 = self.x1.max(other.x1);
        let y1 = self.y1.max(other.y1);
        let x2 = self.x2.min(other.x2);
        let y2 = self.y2.min(other.y2);
        let intersection = (x2 - x1).max(0.0) * (y2 - y1).max(0.0);
        let union = self.area() + other.area() - intersection;
        if union <= 1e-6 {
            0.0
        } else {
            (intersection / union).clamp(0.0, 1.0)
        }
    }

    pub fn clamp_to(&self, width: f32, height: f32) -> BBox {
        BBox::new(
            self.x1.clamp(0.0, width),
            self.y1.clamp(0.0, height),
            self.x2.clamp(0.0, width),
            self.y2.clamp(0.0, height),
        )
    }

    fn lerp(&self, other: &BBox, alpha: f32) -> BBox {
        let t = alpha.clamp(0.0, 1.0);
        BBox::new(
            self.x1 + (other.x1 - self.x1) * t,
            self.y1 + (other.y1 - self.y1) * t,
            self.x2 + (other.x2 - self.x2) * t,
            self.y2 + (other.y2 - self.y2) * t,
        )
    }
}

/// One detected person candidate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Candidate {
    pub bbox: BBox,
    /// Detection/pose score in `0.0..=1.0`.
    pub score: f32,
}

/// Tunables for [`PersonTracker`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrackerConfig {
    /// Minimum candidate confidence.
    pub min_score: f32,
    /// Minimum box area as a fraction of the frame area.
    pub min_area_fraction: f32,
    /// Weight of the sqrt(area/frame area) term.
    pub area_weight: f32,
    /// Weight of the closeness-to-frame-centre term.
    pub center_weight: f32,
    /// Weight of the candidate confidence term.
    pub score_weight: f32,
    /// Weight of continuity with the previous smoothed box (IoU + proximity).
    pub continuity_weight: f32,
    /// Exponential smoothing factor for the selected box each frame.
    pub smoothing: f32,
    /// How many consecutive misses reuse the previous smoothed box.
    pub max_missed_frames: usize,
}

impl Default for TrackerConfig {
    fn default() -> Self {
        Self {
            min_score: 0.20,
            min_area_fraction: 0.002,
            area_weight: 1.0,
            center_weight: 0.45,
            score_weight: 0.25,
            continuity_weight: 1.0,
            smoothing: 0.45,
            max_missed_frames: 2,
        }
    }
}

/// Stateful single-person selector.
#[derive(Debug, Clone)]
pub struct PersonTracker {
    config: TrackerConfig,
    smoothed: Option<BBox>,
    missed_frames: usize,
}

impl Default for PersonTracker {
    fn default() -> Self {
        Self::new(TrackerConfig::default())
    }
}

impl PersonTracker {
    pub fn new(config: TrackerConfig) -> Self {
        Self {
            config,
            smoothed: None,
            missed_frames: 0,
        }
    }

    pub fn config(&self) -> &TrackerConfig {
        &self.config
    }

    pub fn reset(&mut self) {
        self.smoothed = None;
        self.missed_frames = 0;
    }

    /// Current smoothed target box, if any.
    pub fn current(&self) -> Option<BBox> {
        self.smoothed
    }

    /// Selects the primary person and returns the smoothed box for this frame.
    ///
    /// Returns `None` when no candidate passes the filter and the miss budget
    /// is exhausted.
    pub fn select(
        &mut self,
        candidates: &[Candidate],
        frame_width: f32,
        frame_height: f32,
    ) -> Option<BBox> {
        if frame_width <= 0.0 || frame_height <= 0.0 {
            return None;
        }
        let frame_area = frame_width * frame_height;
        let mut best: Option<(f32, BBox)> = None;
        for candidate in candidates {
            if !candidate.bbox.x1.is_finite()
                || !candidate.bbox.y1.is_finite()
                || !candidate.bbox.x2.is_finite()
                || !candidate.bbox.y2.is_finite()
                || !candidate.score.is_finite()
            {
                continue;
            }
            let area = candidate.bbox.area();
            let too_wide_merged_box =
                candidate.bbox.width() > candidate.bbox.height() * 1.1 && area > frame_area * 0.25;
            if candidate.score < self.config.min_score
                || area < self.config.min_area_fraction * frame_area
                || area <= 1.0
                || too_wide_merged_box
            {
                continue;
            }
            let score = self.rank_score(candidate, frame_width, frame_height, frame_area);
            if best
                .as_ref()
                .is_none_or(|(best_score, _)| score > *best_score)
            {
                best = Some((score, candidate.bbox));
            }
        }
        let Some((_, chosen)) = best else {
            self.missed_frames += 1;
            if self.missed_frames <= self.config.max_missed_frames {
                return self.smoothed;
            }
            return None;
        };
        self.missed_frames = 0;
        let clamped = chosen.clamp_to(frame_width, frame_height);
        let smoothed = match self.smoothed {
            Some(previous) => previous.lerp(&clamped, self.config.smoothing),
            None => clamped,
        }
        .clamp_to(frame_width, frame_height);
        self.smoothed = Some(smoothed);
        Some(smoothed)
    }

    fn rank_score(&self, candidate: &Candidate, width: f32, height: f32, frame_area: f32) -> f32 {
        let area_term = (candidate.bbox.area() / frame_area).sqrt().clamp(0.0, 1.0);
        let (cx, cy) = candidate.bbox.center();
        let dx = cx / width - 0.5;
        let dy = cy / height - 0.5;
        let normalized_center_distance =
            (dx * dx + dy * dy).sqrt() / std::f32::consts::FRAC_1_SQRT_2;
        let center_term = (1.0 - normalized_center_distance).clamp(0.0, 1.0);
        let score_term = candidate.score.clamp(0.0, 1.0);
        let continuity_term = self
            .smoothed
            .map(|previous| {
                let iou = previous.iou(&candidate.bbox).clamp(0.0, 1.0);
                let (px, py) = previous.center();
                let distance = ((cx - px).powi(2) + (cy - py).powi(2)).sqrt();
                let diagonal = (width * width + height * height).sqrt().max(1.0);
                let proximity = (1.0 - distance / diagonal).clamp(0.0, 1.0);
                0.75 * iou + 0.25 * proximity
            })
            .unwrap_or(0.0);
        self.config.area_weight * area_term
            + self.config.center_weight * center_term
            + self.config.score_weight * score_term
            + self.config.continuity_weight * continuity_term
    }
}

/// Builds a pixel bbox candidate from full-frame normalised 2D keypoints.
///
/// At least 8 visible keypoints and both hip joints are required so a random
/// face/hand detection cannot become the main target.
pub fn candidate_from_pose(
    pose: &Pose,
    frame_width: f32,
    frame_height: f32,
    min_confidence: f32,
) -> Option<Candidate> {
    let keypoints = pose.keypoints();
    let threshold = min_confidence;
    let required_hips = [
        KeypointKind::LeftHip.coco_index(),
        KeypointKind::RightHip.coco_index(),
    ];
    if required_hips
        .iter()
        .any(|index| keypoints[*index].confidence < threshold)
    {
        return None;
    }
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut visible = 0usize;
    let mut confidence_sum = 0.0_f32;
    for keypoint in keypoints {
        if keypoint.confidence < threshold || !keypoint.x.is_finite() || !keypoint.y.is_finite() {
            continue;
        }
        visible += 1;
        confidence_sum += keypoint.confidence;
        min_x = min_x.min(keypoint.x * frame_width);
        max_x = max_x.max(keypoint.x * frame_width);
        min_y = min_y.min(keypoint.y * frame_height);
        max_y = max_y.max(keypoint.y * frame_height);
    }
    if visible < 8 {
        return None;
    }
    let bbox = BBox::new(min_x, min_y, max_x, max_y).clamp_to(frame_width, frame_height);
    if bbox.area() <= 1.0 {
        return None;
    }
    Some(Candidate {
        bbox,
        score: (confidence_sum / visible as f32).clamp(0.0, 1.0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_pose::Keypoint;

    #[test]
    fn first_frame_prefers_larger_and_more_centred_person() {
        let mut tracker = PersonTracker::default();
        let candidates = [
            Candidate {
                bbox: BBox::new(900.0, 100.0, 1000.0, 300.0),
                score: 0.95,
            },
            Candidate {
                bbox: BBox::new(300.0, 80.0, 700.0, 650.0),
                score: 0.85,
            },
        ];
        let selected = tracker.select(&candidates, 1280.0, 720.0).unwrap();
        assert!((selected.width() - 400.0).abs() < 1e-3);
        assert!((selected.center().0 - 500.0).abs() < 1e-3);
    }

    #[test]
    fn continuity_keeps_the_same_person_and_smooths_jitter() {
        let mut tracker = PersonTracker::default();
        let main_a = Candidate {
            bbox: BBox::new(350.0, 80.0, 650.0, 650.0),
            score: 0.8,
        };
        let main_b = Candidate {
            bbox: BBox::new(360.0, 85.0, 660.0, 655.0),
            score: 0.8,
        };
        let background = Candidate {
            bbox: BBox::new(1050.0, 160.0, 1180.0, 420.0),
            score: 0.95,
        };
        let first = tracker.select(&[main_a], 1280.0, 720.0).unwrap();
        // A large background candidate appears near the edge; tracking bonus
        // keeps the original subject whose box only moved slightly.
        let second = tracker
            .select(&[background, main_b], 1280.0, 720.0)
            .unwrap();
        assert!((second.center().0 - 510.0).abs() < 40.0);
        assert!(second.x1 >= first.x1);
        assert!(second.x1 < main_b.bbox.x1, "smoothing blends old and new");
    }

    #[test]
    fn missing_candidates_hold_then_release_and_tiny_boxes_are_ignored() {
        let mut tracker = PersonTracker::default();
        let main = Candidate {
            bbox: BBox::new(300.0, 80.0, 600.0, 650.0),
            score: 0.8,
        };
        assert!(tracker.select(&[main], 1280.0, 720.0).is_some());
        assert!(tracker.select(&[], 1280.0, 720.0).is_some());
        assert!(tracker.select(&[], 1280.0, 720.0).is_some());
        assert!(tracker.select(&[], 1280.0, 720.0).is_none());

        tracker.reset();
        let tiny = Candidate {
            bbox: BBox::new(0.0, 0.0, 4.0, 4.0),
            score: 0.99,
        };
        assert!(tracker.select(&[tiny], 1280.0, 720.0).is_none());
    }

    #[test]
    fn pose_candidate_requires_visible_hips_and_enough_joints() {
        let mut keypoints = [Keypoint::missing(); 17];
        for kind in KeypointKind::ALL {
            let index = kind.coco_index();
            keypoints[index] =
                Keypoint::new(0.4 + index as f32 * 0.005, 0.2 + index as f32 * 0.03, 0.9);
        }
        let pose = Pose::new(keypoints);
        let candidate = candidate_from_pose(&pose, 640.0, 480.0, 0.3).unwrap();
        assert!(candidate.score > 0.8);
        assert!(candidate.bbox.height() > 100.0);

        keypoints[KeypointKind::LeftHip.coco_index()].confidence = 0.1;
        let pose = Pose::new(keypoints);
        assert!(candidate_from_pose(&pose, 640.0, 480.0, 0.3).is_none());
    }
}
