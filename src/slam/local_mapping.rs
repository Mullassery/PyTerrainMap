//! Local Mapping and Keyframe Selection for Real-time SLAM
//!
//! Implements intelligent keyframe selection and local bundle adjustment
//! for real-time performance.

use crate::types::Result;
use serde::{Deserialize, Serialize};
use std::collections::{VecDeque, HashMap};
use std::f32::consts::PI;

/// Keyframe information
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Keyframe {
    pub id: u32,
    pub timestamp: i64,
    pub position: (f32, f32, f32),
    pub rotation: (f32, f32, f32, f32),
    pub feature_count: u32,
    pub mean_depth: f32,
}

impl Keyframe {
    pub fn new(id: u32, timestamp: i64, position: (f32, f32, f32), rotation: (f32, f32, f32, f32)) -> Self {
        Keyframe {
            id,
            timestamp,
            position,
            rotation,
            feature_count: 0,
            mean_depth: 5.0, // Default 5m
        }
    }
}

/// Keyframe selector for intelligent keyframe insertion
pub struct KeyframeSelector {
    /// Minimum translation for new keyframe (meters)
    pub min_translation: f32,
    /// Minimum rotation for new keyframe (radians)
    pub min_rotation: f32,
    /// Keyframe queue (recent keyframes for local mapping)
    pub keyframe_queue: VecDeque<Keyframe>,
    /// Maximum queue size
    pub max_queue_size: usize,
    /// Last keyframe ID
    last_keyframe_id: u32,
}

impl KeyframeSelector {
    pub fn new() -> Self {
        KeyframeSelector {
            min_translation: 0.1,    // 10cm
            min_rotation: 0.1,        // ~5.7 degrees
            keyframe_queue: VecDeque::new(),
            max_queue_size: 20,
            last_keyframe_id: 0,
        }
    }

    /// Check if current frame should become a keyframe
    pub fn should_insert_keyframe(
        &self,
        current_pos: (f32, f32, f32),
        current_rot: (f32, f32, f32, f32),
        last_keyframe: &Keyframe,
    ) -> bool {
        // Translation distance
        let dx = current_pos.0 - last_keyframe.position.0;
        let dy = current_pos.1 - last_keyframe.position.1;
        let dz = current_pos.2 - last_keyframe.position.2;
        let translation = (dx * dx + dy * dy + dz * dz).sqrt();

        // Rotation distance (quaternion distance)
        let rotation_dist = quaternion_distance(current_rot, last_keyframe.rotation);

        translation > self.min_translation || rotation_dist > self.min_rotation
    }

    /// Insert keyframe into queue
    pub fn insert_keyframe(&mut self, keyframe: Keyframe) {
        self.keyframe_queue.push_back(keyframe.clone());
        while self.keyframe_queue.len() > self.max_queue_size {
            self.keyframe_queue.pop_front();
        }
        self.last_keyframe_id = keyframe.id;
    }

    /// Get recent keyframes for local mapping
    pub fn get_local_keyframes(&self, window_size: usize) -> Vec<Keyframe> {
        let start = if self.keyframe_queue.len() > window_size {
            self.keyframe_queue.len() - window_size
        } else {
            0
        };
        self.keyframe_queue.iter().skip(start).cloned().collect()
    }

    pub fn last_keyframe_id(&self) -> u32 {
        self.last_keyframe_id
    }

    pub fn queue_size(&self) -> usize {
        self.keyframe_queue.len()
    }
}

impl Default for KeyframeSelector {
    fn default() -> Self {
        Self::new()
    }
}

/// Local mapper for local bundle adjustment
pub struct LocalMapper {
    /// Selector for keyframes
    pub selector: KeyframeSelector,
    /// Active map points: ID -> (x, y, z)
    pub map_points: HashMap<u32, (f32, f32, f32)>,
    /// How often each map point was observed
    observations: HashMap<u32, u32>,
    /// Point ID counter
    next_point_id: u32,
    /// Local window size for optimization
    pub local_window: usize,
    /// Convergence threshold for optimization
    pub convergence_threshold: f32,
}

impl LocalMapper {
    pub fn new() -> Self {
        LocalMapper {
            selector: KeyframeSelector::new(),
            map_points: HashMap::new(),
            observations: HashMap::new(),
            next_point_id: 0,
            local_window: 20,
            convergence_threshold: 1e-4,
        }
    }

    /// Add keyframe to local map
    pub fn add_keyframe(&mut self, keyframe: Keyframe) {
        self.selector.insert_keyframe(keyframe);
    }

    /// Add map point (3D observation)
    pub fn add_map_point(&mut self, position: (f32, f32, f32)) -> u32 {
        let point_id = self.next_point_id;
        self.map_points.insert(point_id, position);
        self.observations.insert(point_id, 1);
        self.next_point_id += 1;
        point_id
    }

    /// Record that an existing map point was seen again. Returns false for an unknown id.
    pub fn observe_map_point(&mut self, point_id: u32) -> bool {
        self.observations.get_mut(&point_id).map(|n| *n += 1).is_some()
    }

    /// Measure how consistent the local map is with the keyframes' mean depths.
    ///
    /// It moves nothing, so `iterations` and `keyframes_optimized` are 0: bundle adjustment
    /// needs to know which keyframe saw which point where, and that is not recorded here.
    pub fn optimize_local(&mut self) -> Result<OptimizationStats> {
        let local_keyframes = self.selector.get_local_keyframes(self.local_window);
        if local_keyframes.is_empty() {
            return Ok(OptimizationStats::default());
        }

        let mut total_residual = 0.0;
        for keyframe in &local_keyframes {
            let (kx, ky, kz) = keyframe.position;
            for (x, y, z) in self.map_points.values() {
                let depth = ((x - kx).powi(2) + (y - ky).powi(2) + (z - kz).powi(2)).sqrt();
                total_residual += (depth - keyframe.mean_depth).powi(2);
            }
        }

        Ok(OptimizationStats {
            iterations: 0,
            residual_norm: (total_residual / (local_keyframes.len() as f32)).sqrt(),
            keyframes_optimized: 0,
        })
    }

    /// Get map point position
    pub fn get_map_point(&self, point_id: u32) -> Option<(f32, f32, f32)> {
        self.map_points.get(&point_id).copied()
    }

    /// Get number of map points
    pub fn map_point_count(&self) -> usize {
        self.map_points.len()
    }

    /// Remove map points observed fewer than `min_observations` times
    pub fn prune_map_points(&mut self, min_observations: u32) {
        self.observations.retain(|_, n| *n >= min_observations);
        self.map_points.retain(|id, _| self.observations.contains_key(id));
    }
}

impl Default for LocalMapper {
    fn default() -> Self {
        Self::new()
    }
}

/// Optimization statistics
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OptimizationStats {
    pub iterations: u32,
    pub residual_norm: f32,
    pub keyframes_optimized: u32,
}

impl Default for OptimizationStats {
    fn default() -> Self {
        OptimizationStats {
            iterations: 0,
            residual_norm: 0.0,
            keyframes_optimized: 0,
        }
    }
}

/// Quaternion distance (normalized)
fn quaternion_distance(q1: (f32, f32, f32, f32), q2: (f32, f32, f32, f32)) -> f32 {
    let dot = q1.0 * q2.0 + q1.1 * q2.1 + q1.2 * q2.2 + q1.3 * q2.3;
    let dot_clamped = dot.clamp(-1.0, 1.0);
    let angle = dot_clamped.acos();
    (2.0 * angle).min(PI) // Angular distance in radians
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_keyframe_creation() {
        let kf = Keyframe::new(0, 1000, (1.0, 2.0, 3.0), (0.0, 0.0, 0.0, 1.0));
        assert_eq!(kf.id, 0);
        assert_eq!(kf.position, (1.0, 2.0, 3.0));
    }

    #[test]
    fn test_keyframe_selector() {
        let mut selector = KeyframeSelector::new();
        let kf = Keyframe::new(0, 1000, (0.0, 0.0, 0.0), (0.0, 0.0, 0.0, 1.0));
        selector.insert_keyframe(kf.clone());

        // Should insert if translation > 0.1m
        let should_insert = selector.should_insert_keyframe(
            (0.15, 0.0, 0.0),
            (0.0, 0.0, 0.0, 1.0),
            &kf,
        );
        assert!(should_insert);
    }

    #[test]
    fn test_local_mapper() {
        let mut mapper = LocalMapper::new();
        let kf = Keyframe::new(0, 1000, (0.0, 0.0, 0.0), (0.0, 0.0, 0.0, 1.0));
        mapper.add_keyframe(kf);
        mapper.add_map_point((1.0, 2.0, 3.0));

        assert_eq!(mapper.selector.queue_size(), 1);
        assert_eq!(mapper.map_point_count(), 1);
    }

    #[test]
    fn test_quaternion_distance() {
        let q_identity = (0.0, 0.0, 0.0, 1.0);
        let dist = quaternion_distance(q_identity, q_identity);
        assert!(dist < 1e-5);
    }

    #[test]
    fn test_prune_keeps_what_was_seen_often_enough() {
        let mut mapper = LocalMapper::new();
        let once = mapper.add_map_point((0.0, 0.0, 1.0));
        let twice = mapper.add_map_point((0.0, 0.0, 2.0));
        assert!(mapper.observe_map_point(twice));
        mapper.prune_map_points(2);
        assert!(mapper.get_map_point(once).is_none() && mapper.get_map_point(twice).is_some());
        assert!(!mapper.observe_map_point(once));
    }
}
