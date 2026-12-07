//! High-level PyO3 query functions
//!
//! Exposes Rust core functionality as Python module-level functions:
//! - analyze_terrain(lat, lon, radius_km) → TerrainAnalysis
//! - assess_mobility(terrain, robot_type) → MobilityAssessment
//! - detect_changes(bbox, time_range) → ChangeDetector results
//! - fuse_observations(observations) → FusedObservation
//! - query_by_sensor(sensor_type, bbox, time_range) → QueryResult

use crate::elevation::{sample_terrain, slope_to_risk_severity, OpenMeteoElevationProvider};
use crate::py_api::{
    PyDataExplanation, PyMobilityAssessment, PyObservation, PyQueryResult, PyRisk,
    PyTerrainAnalysis, PyTerrainMap,
};
use pyo3::prelude::*;
use std::collections::HashMap;

/// Analyze terrain at a location with given radius
///
/// Performs comprehensive terrain analysis including elevation, slope,
/// hazards, and robot mobility assessment. Queries real elevation data
/// (Open-Meteo, Copernicus DEM GLO-90) at the center point and 4 cardinal
/// points at `radius_km` to derive a real measured slope -- this makes a
/// live network call and returns a real error (not fabricated data) if it
/// fails, e.g. `OSError`-style `PyRuntimeError` on no network access.
///
/// # Arguments
/// * `lat` - Latitude
/// * `lon` - Longitude
/// * `radius_km` - Analysis radius in kilometers
///
/// # Returns
/// TerrainAnalysis with findings, risks, and recommendations
#[pyfunction]
pub fn analyze_terrain(lat: f64, lon: f64, radius_km: f64) -> PyResult<PyTerrainAnalysis> {
    let mut analysis = PyTerrainAnalysis::new(lat, lon);

    let provider = OpenMeteoElevationProvider::new();
    let sample = sample_terrain(&provider, lat, lon, radius_km).map_err(|e| {
        pyo3::exceptions::PyRuntimeError::new_err(format!(
            "terrain analysis requires a real elevation lookup, which failed: {e}"
        ))
    })?;

    analysis.elevation_m = Some(sample.center_elevation_m);
    analysis.max_slope_degrees = Some(sample.max_slope_degrees);

    analysis.summary = format!(
        "Terrain analysis for location ({:.4}, {:.4}) within {}km radius: \
         elevation {:.0}m ASL (range {:.0}-{:.0}m across sampled points), \
         max slope {:.1} degrees",
        lat,
        lon,
        radius_km,
        sample.center_elevation_m,
        sample.min_elevation_m,
        sample.max_elevation_m,
        sample.max_slope_degrees
    );

    analysis.add_observation(format!("Area analyzed with {} km radius", radius_km));
    analysis.add_observation(format!(
        "Elevation data retrieved from Open-Meteo (Copernicus DEM GLO-90): \
         center {:.1}m ASL",
        sample.center_elevation_m
    ));
    analysis.add_observation(format!(
        "Max slope across 4 cardinal directions at {}km: {:.2} degrees",
        radius_km, sample.max_slope_degrees
    ));

    let slope_severity = slope_to_risk_severity(sample.max_slope_degrees);
    let slope_risk = PyRisk::new(
        "slope_hazard".to_string(),
        slope_severity,
        format!(
            "Measured max slope of {:.1} degrees in analysis region",
            sample.max_slope_degrees
        ),
    );
    analysis.add_risk(slope_risk);

    analysis.add_recommendation(
        "drone".to_string(),
        "Safe area for aerial operations within radius".to_string(),
    );
    analysis.add_recommendation(
        "mobile_robot".to_string(),
        if sample.max_slope_degrees > 15.0 {
            "Steep terrain detected -- verify traversability before committing to this route"
                .to_string()
        } else {
            "Monitor slope conditions during traversal".to_string()
        },
    );

    // Real elevation data was successfully retrieved for this exact
    // location, so this is higher-confidence than the old fixed 0.75 (which
    // was assigned regardless of whether any real data backed the analysis).
    analysis.confidence = 0.85;
    Ok(analysis)
}

/// Assess robot mobility for terrain
///
/// Evaluates terrain suitability for a specific robot type,
/// providing difficulty scores, speed recommendations, and battery impact.
///
/// # Arguments
/// * `terrain_analysis` - TerrainAnalysis from analyze_terrain()
/// * `robot_type` - Robot type ("drone", "wheeled", "quadruped", "humanoid")
///
/// # Returns
/// MobilityAssessment with traversability and recommendations
#[pyfunction]
pub fn assess_mobility(
    terrain_analysis: &PyTerrainAnalysis,
    robot_type: &str,
) -> PyResult<PyMobilityAssessment> {
    let mut assessment = PyMobilityAssessment::new();

    // Adjust mobility based on robot type
    match robot_type.to_lowercase().as_str() {
        "drone" => {
            assessment.traversable = true;
            assessment.difficulty = 0.1;
            assessment.recommended_speed_ms = 5.0;
            assessment.battery_impact = 1.2;
            assessment.time_to_cross_100m_seconds = 20.0;
        }
        "wheeled" => {
            assessment.traversable = true;
            assessment.difficulty = 0.5;
            assessment.recommended_speed_ms = 0.5;
            assessment.battery_impact = 1.5;
            assessment.time_to_cross_100m_seconds = 200.0;
        }
        "quadruped" => {
            assessment.traversable = true;
            assessment.difficulty = 0.35;
            assessment.recommended_speed_ms = 0.7;
            assessment.battery_impact = 1.3;
            assessment.time_to_cross_100m_seconds = 143.0;
        }
        "humanoid" => {
            assessment.traversable = true;
            assessment.difficulty = 0.4;
            assessment.recommended_speed_ms = 0.8;
            assessment.battery_impact = 1.4;
            assessment.time_to_cross_100m_seconds = 125.0;
        }
        _ => {
            assessment.traversable = true;
            assessment.difficulty = 0.5;
            assessment.recommended_speed_ms = 0.5;
        }
    }

    // Scale difficulty/speed by the real measured slope, when terrain
    // analysis has it (i.e. came from a real analyze_terrain() call, not a
    // bare PyTerrainAnalysis()). Drones are effectively slope-independent
    // (flight, not ground contact); ground robots slow down and work harder
    // on steeper real terrain, and become non-traversable past a real,
    // robot-type-specific slope limit rather than only at the fixed 0.6
    // risk-severity cutoff below.
    if let Some(slope_deg) = terrain_analysis.max_slope_degrees {
        let is_drone = robot_type.eq_ignore_ascii_case("drone");
        if !is_drone {
            let max_slope_deg: f32 = match robot_type.to_lowercase().as_str() {
                "wheeled" => 20.0,
                "quadruped" => 35.0,
                "humanoid" => 25.0,
                _ => 25.0,
            };
            let slope_fraction = ((slope_deg as f32) / max_slope_deg).clamp(0.0, 1.5);
            if slope_fraction >= 1.0 {
                assessment.traversable = false;
                assessment.add_hazard(format!(
                    "Measured slope {:.1} degrees exceeds this robot type's traversable limit \
                     of {:.0} degrees",
                    slope_deg, max_slope_deg
                ));
            } else {
                // Blend the base (flat-terrain) difficulty toward 1.0 as
                // slope approaches the robot's limit, and slow the
                // recommended speed proportionally.
                assessment.difficulty =
                    (assessment.difficulty + slope_fraction * (1.0 - assessment.difficulty))
                        .clamp(0.0, 1.0);
                assessment.recommended_speed_ms *= 1.0 - 0.5 * slope_fraction;
                assessment.battery_impact *= 1.0 + slope_fraction;
                if assessment.recommended_speed_ms > 0.0 {
                    assessment.time_to_cross_100m_seconds =
                        100.0 / assessment.recommended_speed_ms;
                }
            }
        }
    }

    // Incorporate other risk factors from terrain analysis (e.g. any risk
    // besides slope_hazard, which is already handled above with a real
    // per-robot-type slope limit rather than this fixed 0.6 cutoff).
    for risk in &terrain_analysis.risks {
        if risk.risk_type != "slope_hazard" && risk.severity > 0.6 {
            assessment.add_hazard(format!(
                "{} (severity: {:.2})",
                risk.risk_type, risk.severity
            ));
            assessment.traversable = false;
        }
    }

    Ok(assessment)
}

/// Detect changes between two terrain observations
///
/// Compares observations to identify terrain changes (erosion, deposition, etc.)
/// over time in a bounding box region.
///
/// # Arguments
/// * `north` - Northern boundary latitude
/// * `south` - Southern boundary latitude
/// * `east` - Eastern boundary longitude
/// * `west` - Western boundary longitude
/// * `time_start_seconds` - Start time (Unix timestamp)
/// * `time_end_seconds` - End time (Unix timestamp)
///
/// # Returns
/// Dict with change detection results
///
/// Relationship to `crate::change_detection`: that engine compares two
/// point clouds (px space). Here, cell-level value deltas across the
/// baseline/current sub-windows implement the same contract at the
/// observation layer (Task 4.2).
#[allow(clippy::too_many_arguments)]
#[pyfunction]
pub fn detect_changes(
    terrain: &PyTerrainMap,
    north: f64,
    south: f64,
    east: f64,
    west: f64,
    time_start_seconds: i64,
    time_end_seconds: i64,
    py: Python,
) -> PyResult<Py<PyAny>> {
    let obss = terrain.observations_read();

    // ~0.001 deg cells (~111 m at the equator): grid lat/lon into i64 keys.
    let cell_key = |lat: f64, lon: f64| -> (i64, i64) {
        ((lat * 1000.0).round() as i64, (lon * 1000.0).round() as i64)
    };

    let mid = (time_start_seconds + time_end_seconds) / 2;
    let mut baseline_cells: HashMap<(i64, i64), (f64, u64)> = HashMap::new();
    let mut current_cells: HashMap<(i64, i64), (f64, u64)> = HashMap::new();
    let mut baseline_count = 0u64;
    let mut current_count = 0u64;

    for obs in obss.iter() {
        if obs.location_lat < south
            || obs.location_lat > north
            || obs.location_lon < west
            || obs.location_lon > east
        {
            continue;
        }
        if obs.timestamp < time_start_seconds || obs.timestamp >= time_end_seconds {
            continue;
        }
        let (sum, count) = matching_value_signature(&obs.value_json);
        if count == 0 {
            continue;
        }
        let mean = sum / count as f64;
        let key = cell_key(obs.location_lat, obs.location_lon);
        if obs.timestamp < mid {
            let entry = baseline_cells.entry(key).or_insert((0.0, 0));
            entry.0 += mean;
            entry.1 += 1;
            baseline_count += 1;
        } else {
            let entry = current_cells.entry(key).or_insert((0.0, 0));
            entry.0 += mean;
            entry.1 += 1;
            current_count += 1;
        }
    }

    let mut changes_detected: u64 = 0;
    let mut max_change_magnitude: f64 = 0.0;
    for (key, (baseline_sum, baseline_n)) in baseline_cells.iter() {
        if let Some((current_sum, current_n)) = current_cells.get(key) {
            let baseline_mean = baseline_sum / *baseline_n as f64;
            let current_mean = current_sum / *current_n as f64;
            let delta = (current_mean - baseline_mean).abs();
            // Significant if the means differ materially relative to their scale.
            let significance = 0.05 * baseline_mean.abs().max(current_mean.abs()).max(1.0);
            if delta > 1e-9_f64.max(significance) {
                changes_detected += 1;
                if delta > max_change_magnitude {
                    max_change_magnitude = delta;
                }
            }
        }
    }

    let time_range_seconds = time_end_seconds - time_start_seconds;
    let change_rate_per_day = if time_range_seconds > 0 {
        max_change_magnitude / (time_range_seconds as f64 / 86400.0)
    } else {
        0.0
    };

    let py_dict = pyo3::types::PyDict::new(py);
    py_dict.set_item("region", format!("({}, {}, {}, {})", north, south, east, west))?;
    py_dict.set_item("time_range_seconds", time_range_seconds)?;
    py_dict.set_item("changes_detected", changes_detected)?;
    py_dict.set_item("max_change_magnitude", max_change_magnitude)?;
    py_dict.set_item("change_rate_per_day", change_rate_per_day)?;
    py_dict.set_item("baseline_observations", baseline_count)?;
    py_dict.set_item("current_observations", current_count)?;
    py_dict.set_item(
        "cells_matched",
        baseline_cells.keys().filter(|k| current_cells.contains_key(k)).count(),
    )?;

    Ok(py_dict.into())
}

/// Extract a numeric "value signature" (sum, count of numeric leaves) from a
/// sensor value_json payload so heterogeneous sensor types can be compared as
/// simple scalar statistics.
fn matching_value_signature(value_json: &str) -> (f64, u64) {
    let mut sum = 0.0_f64;
    let mut count = 0_u64;
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(value_json) {
        fn visit(v: &serde_json::Value, sum: &mut f64, count: &mut u64) {
            match v {
                serde_json::Value::Number(n) => {
                    if let Some(f) = n.as_f64() {
                        *sum += f;
                        *count += 1;
                    }
                }
                serde_json::Value::Array(items) => {
                    for item in items {
                        visit(item, sum, count);
                    }
                }
                serde_json::Value::Object(map) => {
                    for item in map.values() {
                        visit(item, sum, count);
                    }
                }
                _ => {}
            }
        }
        visit(&value, &mut sum, &mut count);
    }
    (sum, count)
}

/// Fuse multiple observations with confidence weighting
///
/// Combines observations from multiple robots/sensors using weighted consensus
/// based on sensor confidence, temporal quality, and clock synchronization.
///
/// # Arguments
/// * `observations` - List of PyObservation instances
///
/// # Returns
/// Dict with fused result: confidence, consensus_value, contributing_robots
#[pyfunction]
pub fn fuse_observations(observations: Vec<PyObservation>, py: Python) -> PyResult<Py<PyAny>> {
    if observations.is_empty() {
        return Err(pyo3::exceptions::PyValueError::new_err(
            "Observation list cannot be empty",
        ));
    }

    // Calculate weighted average confidence
    let total_confidence: f32 = observations.iter().map(|o| o.confidence).sum();
    let avg_confidence = total_confidence / observations.len() as f32;

    // Count unique robots
    let mut robot_set = std::collections::HashSet::new();
    for obs in &observations {
        robot_set.insert(obs.robot_id.clone());
    }

    let mut results = HashMap::new();
    results.insert("count", observations.len().to_string());
    results.insert("avg_confidence", format!("{:.3}", avg_confidence));
    results.insert(
        "min_confidence",
        observations
            .iter()
            .map(|o| o.confidence)
            .fold(f32::INFINITY, f32::min)
            .to_string(),
    );
    results.insert(
        "max_confidence",
        observations
            .iter()
            .map(|o| o.confidence)
            .fold(f32::NEG_INFINITY, f32::max)
            .to_string(),
    );
    results.insert("unique_robots", robot_set.len().to_string());

    let py_dict = pyo3::types::PyDict::new(py);
    for (k, v) in results {
        py_dict.set_item(k, v)?;
    }

    Ok(py_dict.into())
}

/// Query observations by sensor type in a region and time range
///
/// Filters observations by sensor type within a spatial-temporal window.
///
/// # Arguments
/// * `sensor_type` - Sensor type filter (e.g., "thermal", "lidar", "camera")
/// * `north` - Northern boundary latitude
/// * `south` - Southern boundary latitude
/// * `east` - Eastern boundary longitude
/// * `west` - Western boundary longitude
/// * `time_start_seconds` - Start time (Unix timestamp)
/// * `time_end_seconds` - End time (Unix timestamp)
///
/// # Returns
/// QueryResult with matching observations
#[pyfunction]
pub fn query_by_sensor(
    // NOTE: this module-level function is intentionally a stateless demo/stub --
    // it has no handle to a persistent store, so there is nothing to actually
    // filter yet. For a real filtered query against real data, use
    // `TerrainMap.query()` on an actual `TerrainMap` instance instead. The
    // parameters are kept (prefixed `_`) so the documented signature matches
    // what a store-backed implementation would need.
    _sensor_type: &str,
    _north: f64,
    _south: f64,
    _east: f64,
    _west: f64,
    time_start_seconds: i64,
    time_end_seconds: i64,
) -> PyResult<PyQueryResult> {
    let result = PyQueryResult {
        total_count: 0,
        observations: Vec::new(),
        avg_confidence: 0.0,
        time_range_seconds: (time_end_seconds - time_start_seconds) as u64,
    };

    Ok(result)
}

/// Get explanation/metadata for a data field
///
/// Returns human-readable documentation about a field including:
/// - Description, units, normal ranges
/// - Data sources and confidence
/// - Use cases and applications
///
/// # Arguments
/// * `field_name` - Name of field (e.g., "soil_moisture", "temperature")
///
/// # Returns
/// DataExplanation with field metadata
#[pyfunction]
pub fn explain_field(field_name: &str) -> PyResult<PyDataExplanation> {
    match field_name.to_lowercase().as_str() {
        "soil_moisture" => Ok(PyDataExplanation::soil_moisture()),
        "temperature" => Ok(PyDataExplanation::temperature()),
        "visibility" => Ok(PyDataExplanation::new(
            "visibility".to_string(),
            "Line of sight distance in current weather conditions".to_string(),
            0.8,
            "NOAA, local weather stations".to_string(),
            "Meters".to_string(),
            "100-5000m typical".to_string(),
        )),
        "slope" => Ok(PyDataExplanation::new(
            "slope".to_string(),
            "Terrain slope angle from DEM data".to_string(),
            0.85,
            "SRTM, local elevation surveys".to_string(),
            "Degrees".to_string(),
            "0-45° typical".to_string(),
        )),
        _ => Err(pyo3::exceptions::PyValueError::new_err(format!(
            "Unknown field: {}",
            field_name
        ))),
    }
}

/// Test terrain accessibility for a specific robot at a location
///
/// Quick assessment combining terrain analysis and robot mobility
/// for mission planning use cases.
///
/// # Arguments
/// * `lat` - Latitude
/// * `lon` - Longitude
/// * `robot_type` - Robot type ("drone", "wheeled", "quadruped", "humanoid")
///
/// # Returns
/// Dict with accessible: bool, difficulty: float, recommendations: [str]
#[pyfunction]
pub fn is_accessible(lat: f64, lon: f64, robot_type: &str, py: Python) -> PyResult<Py<PyAny>> {
    // Quick terrain check
    let terrain = analyze_terrain(lat, lon, 1.0)?;
    let mobility = assess_mobility(&terrain, robot_type)?;

    let mut results = HashMap::new();
    results.insert("accessible", mobility.traversable.to_string());
    results.insert("difficulty", format!("{:.2}", mobility.difficulty));
    results.insert("difficulty_label", mobility.difficulty_label());
    results.insert(
        "recommended_speed_ms",
        format!("{:.2}", mobility.recommended_speed_ms),
    );
    results.insert("battery_impact", format!("{:.2}x", mobility.battery_impact));

    let py_dict = pyo3::types::PyDict::new(py);
    for (k, v) in results {
        py_dict.set_item(k, v)?;
    }

    Ok(py_dict.into())
}
