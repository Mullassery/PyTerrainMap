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
        "Only ground elevation was checked: obstacles, weather and airspace rules were not"
            .to_string(),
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

    // A fixed figure for "a real elevation lookup succeeded", not a measured accuracy.
    analysis.confidence = 0.85;
    Ok(analysis)
}

/// Assess robot mobility for terrain
///
/// Evaluates terrain suitability for a specific robot type,
/// providing difficulty scores, speed recommendations, and battery impact.
///
/// The flat-ground figures and slope limits per robot type are assumptions built into this
/// function, not measurements of your robot; only the slope comes from `terrain_analysis`.
/// An unknown robot type raises `ValueError`.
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
        other => {
            return Err(pyo3::exceptions::PyValueError::new_err(format!(
                "unknown robot type {other:?}: expected drone, wheeled, quadruped or humanoid"
            )));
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
/// Dict with `consensus_value` (sensor type -> value path such as `"celsius"` -> mean weighted
/// by confidence times temporal confidence; headings are averaged as angles),
/// `contributing_robots`, `count`, `unique_robots`, and average, lowest and highest confidence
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
    py_dict.set_item("consensus_value", consensus_values(&observations)?)?;
    let mut robots: Vec<String> = robot_set.into_iter().collect();
    robots.sort();
    py_dict.set_item("contributing_robots", robots)?;

    Ok(py_dict.into())
}

/// Weighted mean of every number in the observations' values, per sensor type and path.
fn consensus_values(
    observations: &[PyObservation],
) -> PyResult<HashMap<String, HashMap<String, f64>>> {
    fn visit(value: &serde_json::Value, path: String, out: &mut Vec<(String, f64)>) {
        let below = |key: &str| if path.is_empty() { key.to_string() } else { format!("{path}.{key}") };
        match value {
            serde_json::Value::Number(n) => out.extend(n.as_f64().map(|n| (path, n))),
            serde_json::Value::Array(items) => {
                for (i, item) in items.iter().enumerate() {
                    visit(item, below(&i.to_string()), out);
                }
            }
            serde_json::Value::Object(map) => {
                for (key, item) in map {
                    visit(item, below(key), out);
                }
            }
            _ => {}
        }
    }
    let is_heading = |path: &str| path == "heading" || path.ends_with(".heading");

    // sensor type -> path -> (weighted sum, weighted sum of sines, total weight).
    // The sums of a heading are of its cosine and sine.
    let mut sums: HashMap<String, HashMap<String, (f64, f64, f64)>> = HashMap::new();
    for obs in observations {
        let value: serde_json::Value = serde_json::from_str(&obs.value_json).map_err(|e| {
            pyo3::exceptions::PyValueError::new_err(format!(
                "observation from {} at {} has a value that is not JSON: {e}",
                obs.robot_id, obs.timestamp
            ))
        })?;
        let temporal = obs
            .metadata
            .get("temporal_temporal_confidence")
            .and_then(|c| c.parse::<f64>().ok())
            .unwrap_or(1.0);
        let weight = obs.confidence as f64 * temporal;
        if weight.is_nan() || weight <= 0.0 {
            continue;
        }
        let mut numbers = Vec::new();
        visit(&value, String::new(), &mut numbers);
        let paths = sums.entry(obs.sensor_type.clone()).or_default();
        for (path, number) in numbers {
            let (a, b) = if is_heading(&path) {
                let angle = number.to_radians();
                (angle.cos(), angle.sin())
            } else {
                (number, 0.0)
            };
            let sum = paths.entry(path).or_default();
            sum.0 += a * weight;
            sum.1 += b * weight;
            sum.2 += weight;
        }
    }
    Ok(sums
        .into_iter()
        .map(|(sensor, paths)| {
            let means = paths
                .into_iter()
                .map(|(path, (a, b, weight))| {
                    let mean = if is_heading(&path) {
                        b.atan2(a).to_degrees().rem_euclid(360.0)
                    } else {
                        a / weight
                    };
                    (path, mean)
                })
                .collect();
            (sensor, means)
        })
        .collect())
}

/// Query observations by sensor type in a region and time range
///
/// Filters observations by sensor type within a spatial-temporal window.
///
/// # Arguments
/// * `terrain` - The TerrainMap to search
/// * `sensor_type` - Sensor type filter, in any letter case (e.g., "thermal", "lidar", "camera")
/// * `north` - Northern boundary latitude
/// * `south` - Southern boundary latitude
/// * `east` - Eastern boundary longitude
/// * `west` - Western boundary longitude
/// * `time_start_seconds` - Start time (Unix timestamp)
/// * `time_end_seconds` - End time (Unix timestamp)
///
/// # Returns
/// QueryResult with matching observations
#[allow(clippy::too_many_arguments)]
#[pyfunction]
pub fn query_by_sensor(
    terrain: &PyTerrainMap,
    sensor_type: &str,
    north: f64,
    south: f64,
    east: f64,
    west: f64,
    time_start_seconds: i64,
    time_end_seconds: i64,
) -> PyResult<PyQueryResult> {
    if time_end_seconds < time_start_seconds {
        return Err(pyo3::exceptions::PyValueError::new_err(
            "time_end_seconds is before time_start_seconds",
        ));
    }
    let observations: Vec<PyObservation> = terrain
        .observations_read()
        .iter()
        .filter(|obs| {
            obs.sensor_type.eq_ignore_ascii_case(sensor_type)
                && (south..=north).contains(&obs.location_lat)
                && (west..=east).contains(&obs.location_lon)
                && (time_start_seconds..time_end_seconds).contains(&obs.timestamp)
        })
        .cloned()
        .collect();
    let total: f32 = observations.iter().map(|obs| obs.confidence).sum();

    Ok(PyQueryResult {
        total_count: observations.len() as u64,
        avg_confidence: total / observations.len().max(1) as f32,
        observations,
        time_range_seconds: (time_end_seconds - time_start_seconds) as u64,
    })
}

/// The H3 cell holding a position: (cell id, (latitude, longitude) of its centre)
///
/// Raises `ValueError` for a position outside WGS84 or a resolution outside 0-15.
#[pyfunction]
pub fn h3_cell(lat: f64, lon: f64, resolution: i32) -> PyResult<(String, (f64, f64))> {
    let cell = crate::gaussian_splatting::store::h3_cell(lat, lon, resolution).ok_or_else(|| {
        pyo3::exceptions::PyValueError::new_err(format!(
            "no H3 cell for ({lat}, {lon}) at resolution {resolution}"
        ))
    })?;
    let center = xs_h3::cell_to_lat_lng(cell).map_err(|e| {
        pyo3::exceptions::PyValueError::new_err(format!("H3 cell has no centre: {e:?}"))
    })?;
    Ok((
        format!("{:x}", cell.0),
        (xs_h3::rads_to_degs(center.lat), xs_h3::rads_to_degs(center.lng)),
    ))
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
