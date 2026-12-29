//! Gaussian Splatting integration with layered caching system
//!
//! Provides efficient access to Gaussian world model at different levels of detail:
//! - Layer 0 (Summary): Terrain type distribution, average traversability per region
//! - Layer 1 (Facts): Key observations, high-uncertainty areas, anomalies
//! - Layer 2 (Context): Full Gaussian splat query results, detailed uncertainty maps
//! - Layer 3+ (Historical): Raw observations, change history

use std::sync::Arc;
use parking_lot::RwLock;
use std::collections::HashMap;
use serde::{Deserialize, Serialize};

use crate::gaussian_splatting::core::TerrainType;
use crate::gaussian_splatting::{GaussianSplatStore, TerrainGaussian};
use crate::caching::{
    CacheLayer, CacheQuality, InvalidationReason, CacheUpdatePolicy,
};

/// Summary of Gaussian terrain distribution (Layer 0)
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GaussianTerrainSummary {
    /// Terrain type → count of splats
    pub terrain_distribution: HashMap<String, usize>,
    /// Average traversability in region (0.0-1.0); NaN when it holds no splats
    pub avg_traversability: f32,
    /// Region uncertainty (0.0-1.0): one minus the mean splat confidence, 1.0 with no splats
    pub avg_uncertainty: f32,
    /// Number of splats contributing to summary
    pub splat_count: usize,
    /// Time summary was created
    pub created_at_us: i64,
}

/// Key facts about Gaussian observations (Layer 1)
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GaussianObservationFacts {
    /// High-uncertainty areas (exploration targets)
    pub high_uncertainty_areas: Vec<(f64, f64, f32)>,  // (lat, lon, uncertainty)
    /// Anomalies detected (e.g., impassable terrain)
    pub anomalies: Vec<String>,
    /// Splats updated within the last hour
    pub recent_splats: usize,
    /// Source bots
    pub contributing_bots: Vec<String>,
    /// Confidence in facts
    pub confidence: f32,
    pub created_at_us: i64,
}

/// Detailed Gaussian context (Layer 2)
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GaussianRegionContext {
    /// Detailed uncertainty heatmap (sampled)
    pub uncertainty_samples: Vec<(f64, f64, f32)>,  // (lat, lon, uncertainty)
    /// Share of the sampled points with a splat within 50 m
    pub coverage_percentage: f32,
    /// Terrain type accuracy
    pub terrain_consensus: HashMap<String, f32>,  // type → confidence
    /// Query result count
    pub splat_count: usize,
    /// Falls linearly from 1 to 0 over the 24 hours after the newest splat was updated
    pub freshness_score: f32,  // 0.0 = stale, 1.0 = fresh
    pub created_at_us: i64,
}

/// Regional cache entry
struct GaussianCacheEntry {
    summary: Option<(GaussianTerrainSummary, CacheQuality)>,
    facts: Option<(GaussianObservationFacts, CacheQuality)>,
    context: Option<(GaussianRegionContext, CacheQuality)>,
}

/// Bounds of a region in degrees
#[derive(Clone, Copy, Debug)]
struct Bounds {
    north: f64,
    south: f64,
    east: f64,
    west: f64,
}

/// Cache manager for Gaussian Splatting
///
/// A region key stands for the bounds given to [`Self::define_region`]. A key that was never
/// defined stands for the whole store.
pub struct GaussianCacheManager {
    regions: RwLock<HashMap<String, Bounds>>,
    /// Cached data by region key
    cache: Arc<RwLock<HashMap<String, GaussianCacheEntry>>>,
    /// Update policy
    policy: CacheUpdatePolicy,
    /// Statistics
    stats: Arc<RwLock<GaussianCacheStats>>,
}

#[derive(Clone, Debug, Default)]
pub struct GaussianCacheStats {
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub invalidations: u64,
    /// Splats read to build the cached entries, counting a splat once per entry
    pub splats_cached: u64,
}

impl GaussianCacheManager {
    /// Create new Gaussian cache manager
    pub fn new() -> Self {
        GaussianCacheManager {
            regions: RwLock::new(HashMap::new()),
            cache: Arc::new(RwLock::new(HashMap::new())),
            policy: CacheUpdatePolicy::default(),
            stats: Arc::new(RwLock::new(GaussianCacheStats::default())),
        }
    }

    /// Say which area `region_key` stands for, dropping anything cached for it.
    /// `west > east` means the region crosses the antimeridian.
    pub fn define_region(
        &self,
        region_key: &str,
        north: f64,
        south: f64,
        east: f64,
        west: f64,
    ) -> Result<(), String> {
        let valid = (-90.0..=90.0).contains(&south)
            && (-90.0..=90.0).contains(&north)
            && south <= north
            && (-180.0..=180.0).contains(&east)
            && (-180.0..=180.0).contains(&west);
        if !valid {
            return Err(format!("not a region: north={north} south={south} east={east} west={west}"));
        }
        self.regions
            .write()
            .insert(region_key.to_string(), Bounds { north, south, east, west });
        self.invalidate_region(region_key, InvalidationReason::NewObservations);
        Ok(())
    }

    /// Get terrain summary for region (Layer 0)
    pub fn get_summary(
        &self,
        region_key: &str,
        store: &GaussianSplatStore,
    ) -> (GaussianTerrainSummary, f32) {
        let cache = self.cache.read();

        // Check cache
        if let Some(entry) = cache.get(region_key) {
            if let Some((summary, quality)) = &entry.summary {
                if quality.is_fresh(self.policy.layer0_refresh_interval_s) {
                    let mut stats = self.stats.write();
                    stats.cache_hits += 1;
                    return (summary.clone(), quality.confidence);
                }
            }
        }
        drop(cache);

        // Cache miss: generate summary from store
        let mut stats = self.stats.write();
        stats.cache_misses += 1;
        drop(stats);

        let summary = self.generate_summary(region_key, store);
        self.stats.write().splats_cached += summary.splat_count as u64;
        let confidence = 1.0 - summary.avg_uncertainty;  // High certainty = high confidence

        // Update cache
        let mut cache = self.cache.write();
        let entry = cache.entry(region_key.to_string()).or_insert_with(|| {
            GaussianCacheEntry {
                summary: None,
                facts: None,
                context: None,
            }
        });

        let quality = CacheQuality {
            age_s: 0,
            confidence,
            cached_layers: 1 << CacheLayer::SUMMARY.0,
            change_detected: false,
            last_refresh_us: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_micros() as i64,
            next_refresh_us: 0,
        };

        entry.summary = Some((summary.clone(), quality));
        (summary, confidence)
    }

    /// Get observation facts (Layer 1)
    pub fn get_facts(
        &self,
        region_key: &str,
        store: &GaussianSplatStore,
    ) -> (GaussianObservationFacts, f32) {
        let cache = self.cache.read();

        if let Some(entry) = cache.get(region_key) {
            if let Some((facts, quality)) = &entry.facts {
                if quality.is_fresh(self.policy.layer1_refresh_interval_s) {
                    let mut stats = self.stats.write();
                    stats.cache_hits += 1;
                    return (facts.clone(), quality.confidence);
                }
            }
        }
        drop(cache);

        let mut stats = self.stats.write();
        stats.cache_misses += 1;
        drop(stats);

        let facts = self.generate_facts(region_key, store);
        let confidence = facts.confidence;

        let mut cache = self.cache.write();
        let entry = cache.entry(region_key.to_string()).or_insert_with(|| {
            GaussianCacheEntry {
                summary: None,
                facts: None,
                context: None,
            }
        });

        let quality = CacheQuality {
            age_s: 0,
            confidence,
            cached_layers: 1 << CacheLayer::FACTS.0,
            change_detected: false,
            last_refresh_us: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_micros() as i64,
            next_refresh_us: 0,
        };

        entry.facts = Some((facts.clone(), quality));
        (facts, confidence)
    }

    /// Get detailed context (Layer 2)
    pub fn get_context(
        &self,
        region_key: &str,
        store: &GaussianSplatStore,
    ) -> (GaussianRegionContext, f32) {
        let cache = self.cache.read();

        if let Some(entry) = cache.get(region_key) {
            if let Some((context, quality)) = &entry.context {
                if quality.is_fresh(self.policy.layer2_expiry_s) {
                    let mut stats = self.stats.write();
                    stats.cache_hits += 1;
                    return (context.clone(), quality.confidence);
                }
            }
        }
        drop(cache);

        let mut stats = self.stats.write();
        stats.cache_misses += 1;
        drop(stats);

        let context = self.generate_context(region_key, store);
        self.stats.write().splats_cached += context.splat_count as u64;
        let confidence = context.coverage_percentage / 100.0;

        let mut cache = self.cache.write();
        let entry = cache.entry(region_key.to_string()).or_insert_with(|| {
            GaussianCacheEntry {
                summary: None,
                facts: None,
                context: None,
            }
        });

        let quality = CacheQuality {
            age_s: 0,
            confidence,
            cached_layers: 1 << CacheLayer::CONTEXT.0,
            change_detected: false,
            last_refresh_us: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_micros() as i64,
            next_refresh_us: 0,
        };

        entry.context = Some((context.clone(), quality));
        (context, confidence)
    }

    /// Invalidate cache for region (new observations arrived)
    pub fn invalidate_region(&self, region_key: &str, _reason: InvalidationReason) {
        let mut cache = self.cache.write();
        if cache.remove(region_key).is_some() {
            let mut stats = self.stats.write();
            stats.invalidations += 1;
        }
    }

    /// Get cache statistics
    pub fn stats(&self) -> GaussianCacheStats {
        self.stats.read().clone()
    }

    // Private helpers
    fn splats_in<'a>(&self, region_key: &str, store: &'a GaussianSplatStore) -> Vec<&'a TerrainGaussian> {
        let bounds = self.regions.read().get(region_key).copied();
        store
            .splats()
            .filter(|splat| {
                bounds.is_none_or(|b| {
                    let [lat, lon, _] = splat.position;
                    let within_lon = if b.west <= b.east {
                        (b.west..=b.east).contains(&lon)
                    } else {
                        lon >= b.west || lon <= b.east
                    };
                    (b.south..=b.north).contains(&lat) && within_lon
                })
            })
            .collect()
    }

    fn generate_summary(&self, region_key: &str, store: &GaussianSplatStore) -> GaussianTerrainSummary {
        let splats = self.splats_in(region_key, store);
        let mut terrain_distribution = HashMap::new();
        for splat in &splats {
            *terrain_distribution.entry(splat.terrain_type.as_str().to_string()).or_default() += 1;
        }
        GaussianTerrainSummary {
            terrain_distribution,
            avg_traversability: mean(splats.iter().map(|s| s.traversability)).unwrap_or(f32::NAN),
            avg_uncertainty: 1.0 - mean(splats.iter().map(|s| s.confidence)).unwrap_or(0.0),
            splat_count: splats.len(),
            created_at_us: chrono::Utc::now().timestamp_micros(),
        }
    }

    fn generate_facts(&self, region_key: &str, store: &GaussianSplatStore) -> GaussianObservationFacts {
        const HOUR_US: i64 = 3_600_000_000;
        let now = chrono::Utc::now().timestamp_micros();
        let splats = self.splats_in(region_key, store);

        let mut high_uncertainty_areas: Vec<(f64, f64, f32)> = splats
            .iter()
            .filter(|s| s.confidence < 0.5)
            .map(|s| (s.position[0], s.position[1], 1.0 - s.confidence))
            .collect();
        high_uncertainty_areas.sort_by(|a, b| b.2.total_cmp(&a.2));

        let mut anomalies: Vec<String> = splats
            .iter()
            .filter(|s| {
                s.traversability < 0.2
                    || matches!(s.terrain_type, TerrainType::Obstacle | TerrainType::RestrictedArea)
            })
            .map(|s| {
                format!(
                    "{} at ({:.6}, {:.6}), traversability {:.2}",
                    s.terrain_type.as_str(), s.position[0], s.position[1], s.traversability
                )
            })
            .collect();
        anomalies.sort();

        let mut contributing_bots: Vec<String> =
            splats.iter().flat_map(|s| s.source_bots.iter().cloned()).collect();
        contributing_bots.sort();
        contributing_bots.dedup();

        GaussianObservationFacts {
            high_uncertainty_areas,
            anomalies,
            recent_splats: splats.iter().filter(|s| now - s.last_updated <= HOUR_US).count(),
            contributing_bots,
            confidence: mean(splats.iter().map(|s| s.confidence)).unwrap_or(0.0),
            created_at_us: now,
        }
    }

    fn generate_context(&self, region_key: &str, store: &GaussianSplatStore) -> GaussianRegionContext {
        const DAY_US: f32 = 86_400_000_000.0;
        const SAMPLES_PER_SIDE: usize = 10;
        let now = chrono::Utc::now().timestamp_micros();
        let splats = self.splats_in(region_key, store);

        // Without defined bounds, sample the box around the splats
        let bounds = self.regions.read().get(region_key).copied().or_else(|| {
            let first = splats.first()?.position;
            let start = Bounds { north: first[0], south: first[0], east: first[1], west: first[1] };
            Some(splats.iter().fold(start, |b, s| Bounds {
                north: b.north.max(s.position[0]),
                south: b.south.min(s.position[0]),
                east: b.east.max(s.position[1]),
                west: b.west.min(s.position[1]),
            }))
        });
        let elevation = splats.iter().map(|s| s.position[2]).sum::<f64>() / splats.len().max(1) as f64;
        let mut uncertainty_samples = Vec::new();
        if let Some(b) = bounds {
            let width = (b.east - b.west).rem_euclid(360.0);
            let steps = |extent: f64| if extent > 0.0 { SAMPLES_PER_SIDE } else { 1 };
            let (rows, columns) = (steps(b.north - b.south), steps(width));
            for row in 0..rows {
                let lat = b.south + (b.north - b.south) * (row as f64 + 0.5) / rows as f64;
                for column in 0..columns {
                    let lon = b.west + width * (column as f64 + 0.5) / columns as f64;
                    let lon = if lon > 180.0 { lon - 360.0 } else { lon };
                    uncertainty_samples.push((lat, lon, store.uncertainty_at([lat, lon, elevation])));
                }
            }
        }
        let covered = uncertainty_samples.iter().filter(|s| s.2 < 1.0).count();

        let mut terrain_consensus: HashMap<String, f32> = HashMap::new();
        for splat in &splats {
            *terrain_consensus.entry(splat.terrain_type.as_str().to_string()).or_default() += splat.confidence;
        }
        let total: f32 = terrain_consensus.values().sum();
        if total > 0.0 {
            terrain_consensus.values_mut().for_each(|share| *share /= total);
        }

        GaussianRegionContext {
            coverage_percentage: 100.0 * covered as f32 / uncertainty_samples.len().max(1) as f32,
            uncertainty_samples,
            terrain_consensus,
            splat_count: splats.len(),
            freshness_score: splats
                .iter()
                .map(|s| s.last_updated)
                .max()
                .map_or(0.0, |newest| (1.0 - (now - newest) as f32 / DAY_US).clamp(0.0, 1.0)),
            created_at_us: now,
        }
    }
}

fn mean(values: impl Iterator<Item = f32>) -> Option<f32> {
    let (sum, n) = values.fold((0.0, 0u32), |(sum, n), v| (sum + v, n + 1));
    (n > 0).then_some(sum / n as f32)
}

impl Default for GaussianCacheManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cache_manager_creation() {
        let manager = GaussianCacheManager::new();
        let stats = manager.stats();
        assert_eq!(stats.cache_hits, 0);
        assert_eq!(stats.cache_misses, 0);
    }

    #[test]
    fn test_cache_miss_increments_counter() {
        let manager = GaussianCacheManager::new();
        let store = GaussianSplatStore::new();

        let (_, _) = manager.get_summary("test_region", &store);

        let stats = manager.stats();
        assert_eq!(stats.cache_misses, 1);
    }

    #[test]
    fn test_cache_hit_after_first_access() {
        let manager = GaussianCacheManager::new();
        let store = GaussianSplatStore::new();

        // First access: miss
        manager.get_summary("test_region", &store);

        // Second access: hit (within freshness window)
        manager.get_summary("test_region", &store);

        let stats = manager.stats();
        assert_eq!(stats.cache_hits, 1);
        assert_eq!(stats.cache_misses, 1);
    }

    #[test]
    fn test_invalidate_clears_cache() {
        let manager = GaussianCacheManager::new();
        let store = GaussianSplatStore::new();

        // First access
        manager.get_summary("test_region", &store);

        // Invalidate
        manager.invalidate_region("test_region", InvalidationReason::NewObservations);

        // Access again: should be miss
        manager.get_summary("test_region", &store);

        let stats = manager.stats();
        assert_eq!(stats.cache_misses, 2);
        assert_eq!(stats.invalidations, 1);
    }

    #[test]
    fn test_layers_describe_the_region_they_are_asked_about() {
        let manager = GaussianCacheManager::new();
        let mut store = GaussianSplatStore::new();
        let mut add = |lat, bot, traversability, terrain| {
            let mut splat =
                TerrainGaussian::from_point_observation([lat, -74.0, 0.0], bot, traversability);
            splat.terrain_type = terrain;
            store.insert(splat);
        };
        add(40.0, "a", 0.9, TerrainType::Road);
        add(40.001, "b", 0.1, TerrainType::Obstacle);
        add(50.0, "c", 0.5, TerrainType::Grass);

        manager.define_region("here", 40.01, 39.99, -73.99, -74.01).unwrap();
        let (summary, confidence) = manager.get_summary("here", &store);
        assert_eq!(summary.splat_count, 2);
        assert!((summary.avg_traversability - 0.5).abs() < 1e-6);
        assert!((confidence - 0.8).abs() < 1e-6);
        assert_eq!(summary.terrain_distribution.get("Road"), Some(&1));
        assert_eq!(summary.terrain_distribution.get("Grass"), None);
        assert_eq!(manager.get_summary("everywhere", &store).0.splat_count, 3);

        let (facts, _) = manager.get_facts("here", &store);
        assert_eq!(facts.contributing_bots, ["a", "b"]);
        assert_eq!((facts.recent_splats, facts.anomalies.len()), (2, 1));

        let (context, _) = manager.get_context("here", &store);
        assert_eq!(context.uncertainty_samples.len(), 100);
        assert!(context.coverage_percentage < 10.0, "two points do not cover 2 km");
        assert!((context.terrain_consensus["Road"] - 0.5).abs() < 1e-6);
        assert!(context.freshness_score > 0.99);

        assert!(manager.define_region("bad", 1.0, 2.0, 0.0, 0.0).is_err());
    }

    #[test]
    fn test_nothing_is_claimed_about_an_empty_region() {
        let manager = GaussianCacheManager::new();
        let store = GaussianSplatStore::new();
        let (summary, confidence) = manager.get_summary("x", &store);
        assert!(summary.avg_traversability.is_nan());
        assert_eq!((summary.avg_uncertainty, confidence), (1.0, 0.0));
        assert_eq!(manager.get_facts("x", &store).1, 0.0);
        let (context, confidence) = manager.get_context("x", &store);
        assert_eq!((context.coverage_percentage, context.freshness_score, confidence), (0.0, 0.0, 0.0));
    }
}
