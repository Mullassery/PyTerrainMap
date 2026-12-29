//! H3 spatial indexing optimization for Gaussian Splatting queries
//!
//! Uses hierarchical H3 spatial indexing to accelerate radius queries,
//! range scans, and multi-resolution queries across the world model.

use crate::gaussian_splatting::store::h3_cell;
use std::collections::HashMap;
use serde::{Deserialize, Serialize};

/// H3 resolution levels for multi-scale indexing
/// Resolution 0 (global) to 15 (~1m hexagons)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct H3Resolution(pub u8);

impl H3Resolution {
    /// Coarse resolution: ~180km cell edges (for global queries)
    pub const COARSE: H3Resolution = H3Resolution(2);
    /// Medium resolution: ~1.4km cell edges (for regional queries)
    pub const MEDIUM: H3Resolution = H3Resolution(7);
    /// Fine resolution: ~76m cell edges (for local queries)
    pub const FINE: H3Resolution = H3Resolution(10);

    /// Estimate cell area in square kilometers
    pub fn estimated_area_km2(&self) -> f64 {
        match self.0 {
            0 => 4_250_546.0,
            1 => 607_220.0,
            2 => 86_745.0,
            3 => 12_392.0,
            4 => 1_770.0,
            5 => 253.0,
            6 => 36.2,
            7 => 5.16,
            8 => 0.737,
            9 => 0.105,
            10 => 0.015,
            11 => 0.002,
            12 => 0.0003,
            13 => 0.00004,
            14 => 0.000006,
            15 => 0.000001,
            _ => 0.0,
        }
    }
}

/// Multi-resolution spatial index using H3
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct H3SpatialIndex {
    /// Mapping from H3 cell ID to list of splat IDs at each resolution
    index_coarse: HashMap<u64, Vec<String>>,   // H3 resolution 2
    index_medium: HashMap<u64, Vec<String>>,   // H3 resolution 7
    index_fine: HashMap<u64, Vec<String>>,     // H3 resolution 10

    /// Statistics
    pub total_indexed: usize,
    pub coarse_cells: usize,
    pub medium_cells: usize,
    pub fine_cells: usize,
}

impl H3SpatialIndex {
    /// Create new H3 spatial index
    pub fn new() -> Self {
        H3SpatialIndex {
            index_coarse: HashMap::new(),
            index_medium: HashMap::new(),
            index_fine: HashMap::new(),
            total_indexed: 0,
            coarse_cells: 0,
            medium_cells: 0,
            fine_cells: 0,
        }
    }

    /// Convert lat/lon to H3 cell ID at specified resolution
    fn lat_lon_to_h3(&self, lat: f64, lon: f64, resolution: u8) -> Option<u64> {
        h3_cell(lat, lon, resolution as i32).map(|cell| cell.0)
    }

    /// Index a splat at all resolution levels. Positions outside WGS84 are ignored.
    pub fn index_splat(&mut self, splat_id: &str, lat: f64, lon: f64) {
        let (Some(coarse_cell), Some(medium_cell), Some(fine_cell)) = (
            self.lat_lon_to_h3(lat, lon, H3Resolution::COARSE.0),
            self.lat_lon_to_h3(lat, lon, H3Resolution::MEDIUM.0),
            self.lat_lon_to_h3(lat, lon, H3Resolution::FINE.0),
        ) else {
            return;
        };

        self.index_coarse
            .entry(coarse_cell)
            .or_default()
            .push(splat_id.to_string());

        self.index_medium
            .entry(medium_cell)
            .or_default()
            .push(splat_id.to_string());

        self.index_fine
            .entry(fine_cell)
            .or_default()
            .push(splat_id.to_string());

        self.total_indexed += 1;
        self.coarse_cells = self.index_coarse.len();
        self.medium_cells = self.index_medium.len();
        self.fine_cells = self.index_fine.len();
    }

    /// Splats that may lie within `radius_m`, from the H3 cells around the point.
    ///
    /// Never misses one inside the radius; may return some outside it, so filter by distance.
    pub fn query_radius_candidates(&self, lat: f64, lon: f64, radius_m: f64) -> Vec<String> {
        // (index, average cell edge in metres)
        let (resolution, index, edge_m) = if radius_m > 10_000.0 {
            (H3Resolution::COARSE, &self.index_coarse, 182_513.0)
        } else if radius_m > 1_000.0 {
            (H3Resolution::MEDIUM, &self.index_medium, 1_406.5)
        } else {
            (H3Resolution::FINE, &self.index_fine, 75.9)
        };
        let Some(center) = self.lat_lon_to_h3(lat, lon, resolution.0) else {
            return Vec::new();
        };

        // Each ring reaches at least 1.5 edges further. The smallest cells of a resolution
        // have edges of about 0.6 times the average.
        let rings = (radius_m / (1.5 * 0.6 * edge_m)).ceil() as i32 + 1;
        let mut cells = vec![xs_h3::H3Index(0); xs_h3::max_grid_disk_size(rings).unwrap_or(0) as usize];
        if cells.len() >= index.len().max(1) * 1000
            || xs_h3::grid_disk(xs_h3::H3Index(center), rings, &mut cells).is_err()
        {
            return index.values().flatten().cloned().collect();
        }
        cells.retain(|cell| cell.0 != 0);
        cells.iter().filter_map(|cell| index.get(&cell.0)).flatten().cloned().collect()
    }

    /// Get statistics on index fragmentation
    pub fn stats(&self) -> H3IndexStats {
        let avg_splats_per_coarse = if self.coarse_cells > 0 {
            self.total_indexed as f32 / self.coarse_cells as f32
        } else {
            0.0
        };

        let avg_splats_per_fine = if self.fine_cells > 0 {
            self.total_indexed as f32 / self.fine_cells as f32
        } else {
            0.0
        };

        H3IndexStats {
            total_splats: self.total_indexed,
            coarse_cells: self.coarse_cells,
            medium_cells: self.medium_cells,
            fine_cells: self.fine_cells,
            avg_splats_per_coarse,
            avg_splats_per_fine,
            index_memory_est_kb: self.estimate_memory_kb(),
        }
    }

    /// Estimate memory used by index
    fn estimate_memory_kb(&self) -> f32 {
        let coarse_size = self.index_coarse.len() * (8 + 24);  // cell ID + vec overhead
        let medium_size = self.index_medium.len() * (8 + 24);
        let fine_size = self.index_fine.len() * (8 + 24);
        let string_size = self.total_indexed * 24;  // average string + heap allocation

        ((coarse_size + medium_size + fine_size + string_size) as f32) / 1024.0
    }

    /// Clear index
    pub fn clear(&mut self) {
        self.index_coarse.clear();
        self.index_medium.clear();
        self.index_fine.clear();
        self.total_indexed = 0;
        self.coarse_cells = 0;
        self.medium_cells = 0;
        self.fine_cells = 0;
    }
}

impl Default for H3SpatialIndex {
    fn default() -> Self {
        Self::new()
    }
}

/// Statistics about H3 index state
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct H3IndexStats {
    pub total_splats: usize,
    pub coarse_cells: usize,
    pub medium_cells: usize,
    pub fine_cells: usize,
    pub avg_splats_per_coarse: f32,
    pub avg_splats_per_fine: f32,
    pub index_memory_est_kb: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_h3_resolution_areas() {
        assert!(H3Resolution::COARSE.estimated_area_km2() > H3Resolution::MEDIUM.estimated_area_km2());
        assert!(H3Resolution::MEDIUM.estimated_area_km2() > H3Resolution::FINE.estimated_area_km2());
    }

    #[test]
    fn test_index_creation() {
        let index = H3SpatialIndex::new();
        assert_eq!(index.total_indexed, 0);
    }

    #[test]
    fn test_splat_indexing() {
        let mut index = H3SpatialIndex::new();

        // Index 100 splats
        for i in 0..100 {
            index.index_splat(&format!("splat_{}", i), 40.0 + i as f64 * 0.001, -74.0);
        }

        assert_eq!(index.total_indexed, 100);
        assert!(index.coarse_cells > 0);
        assert!(index.medium_cells > 0);
        assert!(index.fine_cells > 0);
    }

    #[test]
    fn test_query_candidates() {
        let mut index = H3SpatialIndex::new();

        // Index 50 splats in a region
        for i in 0..50 {
            index.index_splat(&format!("splat_{}", i), 40.0, -74.0 + i as f64 * 0.001);
        }

        // Query with different radii
        let candidates_small = index.query_radius_candidates(40.0, -74.0, 500.0);
        let candidates_large = index.query_radius_candidates(40.0, -74.0, 20000.0);

        assert!(!candidates_small.is_empty());
        assert!(!candidates_large.is_empty());
    }

    #[test]
    fn test_index_stats() {
        let mut index = H3SpatialIndex::new();

        for i in 0..1000 {
            index.index_splat(&format!("splat_{}", i), 40.0 + (i % 100) as f64 * 0.001, -74.0);
        }

        let stats = index.stats();
        assert_eq!(stats.total_splats, 1000);
        assert!(stats.index_memory_est_kb > 0.0);
    }

    #[test]
    fn test_index_clear() {
        let mut index = H3SpatialIndex::new();

        for i in 0..100 {
            index.index_splat(&format!("splat_{}", i), 40.0, -74.0);
        }

        assert_eq!(index.total_indexed, 100);

        index.clear();
        assert_eq!(index.total_indexed, 0);
        assert_eq!(index.coarse_cells, 0);
    }

    #[test]
    fn test_radius_candidates_include_neighbouring_cells() {
        let mut index = H3SpatialIndex::new();
        let (lat, lon) = (40.7, -74.0);
        let m_per_deg = 111_195.0;
        for radius in [30.0, 400.0, 3_000.0, 50_000.0] {
            for step in 0..12 {
                let angle = step as f64 * std::f64::consts::TAU / 12.0;
                let reach = 0.99 * radius;
                index.index_splat(
                    &format!("{radius}-{step}"),
                    lat + reach * angle.cos() / m_per_deg,
                    lon + reach * angle.sin() / (m_per_deg * f64::to_radians(lat).cos()),
                );
            }
            let found = index.query_radius_candidates(lat, lon, radius);
            for step in 0..12 {
                assert!(found.contains(&format!("{radius}-{step}")), "{radius} {step}");
            }
        }
        index.index_splat("far", -33.9, 151.2);
        assert!(!index.query_radius_candidates(lat, lon, 400.0).contains(&"far".to_string()));
    }
}
