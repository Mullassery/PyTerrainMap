use crate::gaussian_splatting::core::{GaussianCovariance, SplatKind, TerrainGaussian};
use crate::gaussian_splatting::fusion::{FusionResult, ObservationFuser};
use crate::gaussian_splatting::fleet_learning::{FleetLearningEngine, ObjectObservation, ObjectState};
use crate::gaussian_splatting::change_events::ChangeEvent;
use crate::temporal::DecayFunction;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

/// H3 resolution of the splat index: cells about 10 m across.
const SPLAT_H3_RESOLUTION: i32 = 12;

/// The H3 cell holding a position in degrees, or `None` outside WGS84.
pub(crate) fn h3_cell(lat: f64, lon: f64, resolution: i32) -> Option<xs_h3::H3Index> {
    if !crate::types::GeoPoint::new(lat, lon).is_valid() {
        return None;
    }
    let point = xs_h3::LatLng {
        lat: xs_h3::degs_to_rads(lat),
        lng: xs_h3::degs_to_rads(lon),
    };
    xs_h3::lat_lng_to_cell(&point, resolution).ok()
}

/// Spatial index key: H3 cell + elevation tier
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub struct H3SplatKey {
    pub h3_index: u64,
    pub elevation_tier: i32,  // floor(elevation_m / 2.0) for 2m vertical resolution
}

impl H3SplatKey {
    pub fn from_position(lat: f64, lon: f64, elevation_m: f64) -> Option<Self> {
        let h3_index = h3_cell(lat, lon, SPLAT_H3_RESOLUTION)?.0;
        let elevation_tier = (elevation_m / 2.0).floor() as i32;

        Some(H3SplatKey {
            h3_index,
            elevation_tier,
        })
    }
}

/// Statistics about the global splat store
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StoreStats {
    pub total_splats: usize,
    pub terrain_splats: usize,
    pub passage_splats: usize,
    pub prediction_splats: usize,
    pub object_splats: usize,
    pub total_fusions: u64,
    pub coverage_area_m2: f32,
    pub change_events_recorded: u64,
}

/// Global Gaussian Splat Store: the shared probabilistic world model
///
/// All bots read from and write to this store. Wrapped in Arc<RwLock<>> for thread-safe sharing.
pub struct GaussianSplatStore {
    /// All static terrain splats
    splats: HashMap<Uuid, TerrainGaussian>,
    /// Spatial index: H3 cell + elevation -> splat IDs
    spatial_index: HashMap<H3SplatKey, Vec<Uuid>>,
    /// Fleet learning engine (dynamic objects + change detection)
    pub fleet: FleetLearningEngine,
    /// Statistics
    stats: StoreStats,
    /// Confidence each splat had at its last update, so that decay is measured from there
    /// however often it is applied: splat id -> (last_updated, confidence)
    undecayed: HashMap<Uuid, (i64, f32)>,
}

impl GaussianSplatStore {
    /// Create a new store
    pub fn new() -> Self {
        GaussianSplatStore {
            splats: HashMap::new(),
            spatial_index: HashMap::new(),
            fleet: FleetLearningEngine::new(),
            stats: StoreStats {
                total_splats: 0,
                terrain_splats: 0,
                passage_splats: 0,
                prediction_splats: 0,
                object_splats: 0,
                total_fusions: 0,
                coverage_area_m2: 0.0,
                change_events_recorded: 0,
            },
            undecayed: HashMap::new(),
        }
    }

    /// Insert a terrain splat, replacing the one with the same id if there is one
    pub fn insert(&mut self, splat: TerrainGaussian) -> Uuid {
        let id = splat.id;
        self.remove(id);
        self.count(splat.splat_kind, 1);

        if let Some(key) = H3SplatKey::from_position(splat.position[0], splat.position[1], splat.position[2]) {
            self.spatial_index.entry(key).or_default().push(id);
        }

        self.splats.insert(id, splat);
        id
    }

    /// Insert or fuse a splat with nearby overlapping splats
    pub fn insert_or_fuse(&mut self, incoming: TerrainGaussian) -> FusionResult {
        let incoming_id = incoming.id;

        // Find nearby splats within 3σ (Mahalanobis distance)
        let nearby = self.find_nearby_splats(&incoming.position, &incoming.covariance);

        if nearby.is_empty() {
            // No overlap: insert as new
            self.insert(incoming);
            FusionResult {
                action: crate::gaussian_splatting::fusion::FusionAction::Created,
                splat_id: incoming_id,
                confidence_delta: 0.0,
                observations_merged: 1,
            }
        } else {
            // Fuse with the nearest one
            let mut target = self.splats[&nearby[0]].clone();

            let result = ObservationFuser::fuse(&mut target, &incoming);
            self.stats.total_fusions += 1;

            self.insert(target);
            result
        }
    }

    /// Query splats in a radius
    pub fn query_radius(&self, center: [f64; 3], radius_m: f64) -> Vec<&TerrainGaussian> {
        self.splats
            .values()
            .filter(|splat| {
                let dist = Self::haversine_m(center, splat.position);
                dist <= radius_m
            })
            .collect()
    }

    /// Compute uncertainty at a position (0 = fully known, 1 = completely unknown)
    pub fn uncertainty_at(&self, pos: [f64; 3]) -> f32 {
        let nearby = self.query_radius(pos, 50.0);  // Check within 50m
        if nearby.is_empty() {
            return 1.0;
        }

        // Average the inverse of confidence from nearby splats
        let avg_confidence = nearby.iter().map(|s| s.confidence).sum::<f32>() / (nearby.len() as f32);
        (1.0 - avg_confidence).clamp(0.0, 1.0)
    }

    /// Apply temporal decay to all splats
    pub fn apply_temporal_decay(&mut self, current_time_us: i64, decay: &DecayFunction) {
        for (id, splat) in self.splats.iter_mut() {
            let fresh = (splat.last_updated, splat.confidence);
            let base = self.undecayed.entry(*id).or_insert(fresh);
            if base.0 != splat.last_updated {
                *base = fresh;
            }
            let age_ms = (current_time_us - splat.last_updated) / 1000;
            splat.set_confidence(decay.apply(base.1, age_ms));
        }
    }

    /// Every terrain splat, in no particular order
    pub fn splats(&self) -> impl Iterator<Item = &TerrainGaussian> {
        self.splats.values()
    }

    /// Remove one splat
    pub fn remove(&mut self, id: Uuid) -> Option<TerrainGaussian> {
        let splat = self.splats.remove(&id)?;
        self.undecayed.remove(&id);
        let [lat, lon, elevation] = splat.position;
        if let Some(key) = H3SplatKey::from_position(lat, lon, elevation) {
            if let Some(ids) = self.spatial_index.get_mut(&key) {
                ids.retain(|other| *other != id);
                if ids.is_empty() {
                    self.spatial_index.remove(&key);
                }
            }
        }
        self.count(splat.splat_kind, -1);
        Some(splat)
    }

    /// Remove every splat `expired` says yes to
    pub fn remove_where(&mut self, expired: impl Fn(&TerrainGaussian) -> bool) -> u32 {
        let ids: Vec<Uuid> = self.splats.values().filter(|s| expired(s)).map(|s| s.id).collect();
        for id in &ids {
            self.remove(*id);
        }
        ids.len() as u32
    }

    /// Remove stale splats below confidence threshold
    pub fn remove_stale(&mut self, min_confidence: f32) -> u32 {
        self.remove_where(|splat| splat.confidence < min_confidence)
    }

    /// Delegate to fleet learning engine
    pub fn ingest_bot_observation(
        &mut self,
        bot_id: &str,
        observations: Vec<ObjectObservation>,
    ) -> Vec<ChangeEvent> {
        let events = self.fleet.ingest_observation(bot_id, observations);
        self.stats.change_events_recorded += events.len() as u64;
        events
    }

    /// Query dynamic objects near a position
    pub fn objects_near(
        &self,
        pos: [f64; 3],
        radius_m: f64,
        now_us: i64,
    ) -> Vec<ObjectState> {
        self.fleet.objects_near(pos, radius_m, now_us)
    }

    /// Get current statistics
    ///
    /// `coverage_area_m2` is the ground area of the H3 cells (about 10 m across) that hold
    /// a splat.
    pub fn stats(&self) -> StoreStats {
        let cells: std::collections::HashSet<u64> =
            self.spatial_index.keys().map(|key| key.h3_index).collect();
        let area: f64 = cells
            .iter()
            .filter_map(|cell| xs_h3::cell_area_m2(xs_h3::H3Index(*cell)).ok())
            .sum();
        StoreStats {
            object_splats: self.fleet.object_store.len(),
            coverage_area_m2: area as f32,
            ..self.stats.clone()
        }
    }

    // === Private helpers ===

    fn find_nearby_splats(
        &self,
        position: &[f64; 3],
        covariance: &GaussianCovariance,
    ) -> Vec<Uuid> {
        let mut nearby: Vec<(f32, Uuid)> = self
            .splats
            .iter()
            .filter_map(|(id, splat)| {
                let overlap = splat.overlap_mahalanobis(&TerrainGaussian {
                    id: Uuid::nil(),
                    position: *position,
                    covariance: covariance.clone(),
                    traversability: 0.0,
                    terrain_type: crate::gaussian_splatting::core::TerrainType::Unknown(0),
                    confidence: 0.0,
                    observation_count: 0,
                    created_at: 0,
                    last_updated: 0,
                    source_bots: vec![],
                    splat_kind: SplatKind::Terrain,
                    metadata: std::collections::HashMap::new(),
                });

                (overlap <= 9.0).then_some((overlap, *id)) // Within 3σ
            })
            .collect();
        nearby.sort_by(|a, b| a.0.total_cmp(&b.0));
        nearby.into_iter().map(|(_, id)| id).collect()
    }

    fn count(&mut self, kind: SplatKind, change: isize) {
        let stats = &mut self.stats;
        let adjust = |n: &mut usize| *n = n.saturating_add_signed(change);
        adjust(&mut stats.total_splats);
        match kind {
            SplatKind::Terrain => adjust(&mut stats.terrain_splats),
            SplatKind::Passage => adjust(&mut stats.passage_splats),
            SplatKind::Prediction => adjust(&mut stats.prediction_splats),
            _ => {}
        }
    }

    /// Haversine distance between two 3D points
    fn haversine_m(pos1: [f64; 3], pos2: [f64; 3]) -> f64 {
        let lat1_rad = pos1[0].to_radians();
        let lat2_rad = pos2[0].to_radians();
        let delta_lat = (pos2[0] - pos1[0]).to_radians();
        let delta_lon = (pos2[1] - pos1[1]).to_radians();

        let a = (delta_lat / 2.0).sin().powi(2)
            + lat1_rad.cos() * lat2_rad.cos() * (delta_lon / 2.0).sin().powi(2);
        let c = 2.0 * a.sqrt().atan2((1.0 - a).sqrt());
        let earth_radius = 6_371_000.0;  // meters

        let horiz_dist = earth_radius * c;
        let vert_dist = (pos2[2] - pos1[2]).abs();

        (horiz_dist.powi(2) + vert_dist.powi(2)).sqrt()
    }
}

impl Default for GaussianSplatStore {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gaussian_splatting::FusionAction;

    #[test]
    fn test_store_creation() {
        let store = GaussianSplatStore::new();
        assert_eq!(store.stats.total_splats, 0);
    }

    #[test]
    fn test_store_insert() {
        let mut store = GaussianSplatStore::new();
        let splat = TerrainGaussian::from_point_observation([40.7128, -74.0060, 10.0], "bot_01", 0.85);
        store.insert(splat);
        assert_eq!(store.stats.total_splats, 1);
    }

    #[test]
    fn test_store_insert_or_fuse_creates_new() {
        let mut store = GaussianSplatStore::new();
        let splat = TerrainGaussian::from_point_observation([40.7128, -74.0060, 10.0], "bot_01", 0.85);
        let result = store.insert_or_fuse(splat);
        assert!(matches!(result.action, FusionAction::Created));
        assert_eq!(store.stats.total_splats, 1);
    }

    #[test]
    fn test_store_query_radius() {
        let mut store = GaussianSplatStore::new();
        let splat = TerrainGaussian::from_point_observation([40.7128, -74.0060, 10.0], "bot_01", 0.85);
        store.insert(splat);

        let results = store.query_radius([40.7128, -74.0060, 10.0], 1000.0);
        assert_eq!(results.len(), 1);
    }

    #[test]
    fn test_fuses_only_what_is_really_close() {
        let mut store = GaussianSplatStore::new();
        let at = |lat| TerrainGaussian::from_point_observation([lat, -74.0, 10.0], "bot", 0.8);
        store.insert_or_fuse(at(40.0));
        let near = store.insert_or_fuse(at(40.0 + 1.0 / 111_195.0)); // one metre
        assert!(matches!(near.action, FusionAction::Fused { .. }));
        let far = store.insert_or_fuse(at(40.001)); // 111 metres
        assert!(matches!(far.action, FusionAction::Created));
        assert_eq!(store.stats().total_splats, 2);
        let fused = store.query_radius([40.0, -74.0, 10.0], 10.0)[0].position[0];
        assert!((fused - (40.0 + 0.5 / 111_195.0)).abs() < 1e-8, "{fused}");
    }

    #[test]
    fn test_coverage_counts_ground_once_and_shrinks_on_removal() {
        let mut store = GaussianSplatStore::new();
        let at = |lat, up| TerrainGaussian::from_point_observation([lat, -74.0, up], "bot", 0.8);
        store.insert(at(40.0, 0.0));
        let one = store.stats().coverage_area_m2;
        assert!((150.0..500.0).contains(&one), "{one}");
        store.insert(at(40.0, 50.0));
        assert_eq!(store.stats().coverage_area_m2, one);
        store.insert(at(41.0, 0.0));
        assert!(store.stats().coverage_area_m2 > 1.8 * one);
        assert_eq!(store.remove_where(|s| s.position[0] > 40.5), 1);
        assert_eq!(store.stats().coverage_area_m2, one);
        assert_eq!(store.stats().total_splats, 2);
    }

    #[test]
    fn test_decay_does_not_depend_on_how_often_it_is_applied() {
        let decay = DecayFunction::Exponential { half_life_ms: 1000 };
        let mut store = GaussianSplatStore::new();
        let splat = TerrainGaussian::from_point_observation([40.0, -74.0, 0.0], "bot", 0.8);
        let (start, confidence) = (splat.last_updated, splat.confidence);
        store.insert(splat);
        for ms in [250, 500, 750, 1000] {
            store.apply_temporal_decay(start + ms * 1000, &decay);
        }
        let left = store.splats().next().unwrap().confidence;
        assert!((left - confidence / 2.0).abs() < 1e-3, "{left}");
    }

    #[test]
    fn test_store_uncertainty_at_empty() {
        let store = GaussianSplatStore::new();
        let uncertainty = store.uncertainty_at([40.7128, -74.0060, 10.0]);
        assert_eq!(uncertainty, 1.0);
    }

    #[test]
    fn test_store_uncertainty_at_with_splat() {
        let mut store = GaussianSplatStore::new();
        let splat = TerrainGaussian::from_point_observation([40.7128, -74.0060, 10.0], "bot_01", 0.9);
        store.insert(splat);

        let uncertainty = store.uncertainty_at([40.7128, -74.0060, 10.0]);
        assert!(uncertainty < 0.5);  // Should be low uncertainty near observed point
    }
}
