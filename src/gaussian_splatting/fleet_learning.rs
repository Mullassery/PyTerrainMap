use crate::gaussian_splatting::core::{offset_m, GaussianCovariance};
use crate::gaussian_splatting::store::h3_cell;
use crate::gaussian_splatting::objects::{DynamicObjectSplat, ObjectClass};
use crate::gaussian_splatting::change_events::{ChangeEvent, ChangeEventLog, ChangeEventType};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

/// An observation of an object from a bot
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ObjectObservation {
    pub object_class: ObjectClass,
    pub position: [f64; 3],
    pub covariance: GaussianCovariance,
    pub timestamp: i64,
    pub confidence: f32,
    pub dimensions: Option<[f32; 3]>,
}

/// Current state of an object from the shared map perspective
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ObjectState {
    pub object: DynamicObjectSplat,
    pub position_confidence: f32,      // Time-decayed confidence
    pub is_out_of_sight: bool,          // True if no bot currently watching
    pub predicted_position: Option<[f64; 3]>,  // For Dynamic objects
}

/// Prediction of where an object might be (even unseen)
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ObjectPrediction {
    pub object_id: Uuid,
    pub object_class: ObjectClass,
    pub predicted_position: [f64; 3],
    pub confidence: f32,
    pub is_direct_observation: bool,  // False = inferred via dynamics
}

/// Dynamics profile of an area (how many changes per hour, what classes appear)
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AreaDynamicsProfile {
    pub change_rate_per_hour: f32,
    pub typical_object_classes: Vec<(String, f32)>,  // Class name, frequency
    pub last_updated: i64,
}

/// The shared fleet learning engine: one bot learns, all bots know
///
/// All observations from all bots feed into this engine, which maintains:
/// - A global object store with decayed confidence
/// - A change event log for environmental dynamics
/// - Area profiles for predicting what objects to expect
pub struct FleetLearningEngine {
    /// All known objects, keyed by UUID
    pub object_store: HashMap<Uuid, DynamicObjectSplat>,
    /// Log of all observed environmental changes
    pub change_log: ChangeEventLog,
    /// Dynamics profiles for different regions
    pub area_profiles: HashMap<String, AreaDynamicsProfile>,
    /// What each region's profile is computed from
    area_history: HashMap<String, AreaHistory>,
}

/// Changes and objects seen in one region since it was first observed
#[derive(Default)]
struct AreaHistory {
    first_seen_us: i64,
    changes: u32,
    sightings: HashMap<&'static str, u32>,
}

/// An object seen again further away than this is treated as another object.
const MAX_REIDENTIFY_M: f64 = 50.0;

/// How fast an object of this class can plausibly be moving, for deciding whether a sighting
/// is the same object. An assumption, not a measurement.
fn max_speed_m_s(class: ObjectClass) -> f64 {
    match class {
        ObjectClass::Person | ObjectClass::Cart | ObjectClass::Pallet => 2.0,
        ObjectClass::Forklift => 5.0,
        ObjectClass::Shelf => 0.0,
        _ => 1.0,
    }
}

impl FleetLearningEngine {
    /// Create a new fleet learning engine
    pub fn new() -> Self {
        FleetLearningEngine {
            object_store: HashMap::new(),
            change_log: ChangeEventLog::new(10_000),
            area_profiles: HashMap::new(),
            area_history: HashMap::new(),
        }
    }

    /// **THE KEY METHOD**: Ingest observations from a bot
    ///
    /// This is called whenever any bot observes objects. It:
    /// 1. Finds or creates splats for each observation
    /// 2. Detects movement by comparing positions
    /// 3. Emits ChangeEvents
    /// 4. Updates area dynamics profiles
    ///
    /// Returns the list of change events that occurred
    pub fn ingest_observation(
        &mut self,
        bot_id: &str,
        observations: Vec<ObjectObservation>,
    ) -> Vec<ChangeEvent> {
        let mut events = Vec::new();

        for obs in observations {
            let events_before = events.len();
            let class = obs.object_class;
            let movement_threshold = match class {
                ObjectClass::Person => 0.0,      // People: even tiny movement counts
                ObjectClass::Pallet => 0.5,      // Pallets: 50cm movement
                ObjectClass::Cart => 0.5,
                _ => 1.0,                         // Others: 1m
            };

            // The nearest known object of this class that this could be: within 3σ, or
            // as far as it can have travelled since it was last seen
            let elapsed_s = |last_seen: i64| ((obs.timestamp - last_seen) as f64 / 1e6).max(0.0);
            let found_splat = self
                .object_store
                .values()
                .filter(|splat| splat.object_class == class)
                .filter_map(|splat| {
                    let delta = offset_m(splat.position, obs.position);
                    let distance = delta.iter().map(|d| d * d).sum::<f64>().sqrt();
                    let reach = max_speed_m_s(class) * elapsed_s(splat.last_seen);
                    let same = obs.covariance.mahalanobis_sq(delta.map(|d| d as f32)) <= 9.0
                        || distance <= reach.min(MAX_REIDENTIFY_M);
                    same.then_some((distance, splat.id))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, id)| id);

            match found_splat {
                Some(splat_id) => {
                    // Update existing splat
                    if let Some(splat) = self.object_store.get_mut(&splat_id) {
                        let old_pos = splat.position;

                        // Check for movement
                        let delta = offset_m(old_pos, obs.position);
                        let move_len = delta.iter().map(|d| d * d).sum::<f64>().sqrt() as f32;

                        if move_len > movement_threshold {
                            // Object moved: emit event
                            let mut evt = ChangeEvent::new(
                                ChangeEventType::ObjectMoved {
                                    object_id: splat_id,
                                    from: old_pos,
                                    to: obs.position,
                                    distance_m: move_len,
                                },
                                bot_id,
                                obs.confidence,
                            );
                            evt.increase_confidence(0.05);  // High confidence for movement
                            events.push(evt);
                        }

                        // Update splat position
                        splat.add_position_snapshot(obs.position, bot_id, obs.confidence);
                        if let Some(dims) = obs.dimensions {
                            splat.dimensions = dims;
                        }
                    }
                }
                None => {
                    // New object: create splat and emit event
                    let mut new_splat = DynamicObjectSplat::new(class, obs.position, bot_id);
                    new_splat.covariance = obs.covariance;
                    if let Some(dims) = obs.dimensions {
                        new_splat.dimensions = dims;
                    }
                    new_splat.confidence = obs.confidence;

                    let splat_id = new_splat.id;
                    self.object_store.insert(splat_id, new_splat);

                    let evt = ChangeEvent::new(
                        ChangeEventType::ObjectAppeared {
                            object_id: splat_id,
                            class,
                        },
                        bot_id,
                        obs.confidence,
                    );
                    events.push(evt);
                }
            }

            let changes = (events.len() - events_before) as u32;
            self.update_area_profile(obs.position, class, obs.timestamp, changes);
        }

        // Record all events
        for evt in &events {
            self.change_log.record(evt.clone());
        }

        events
    }

    /// Query: what objects are near this position right now?
    ///
    /// Includes out-of-sight objects with decayed confidence. Useful for path planning.
    pub fn objects_near(
        &self,
        pos: [f64; 3],
        radius_m: f64,
        current_time_us: i64,
    ) -> Vec<ObjectState> {
        self.object_store
            .values()
            .filter_map(|obj| {
                let dist = Self::distance_between(pos, obj.position);
                if dist <= radius_m {
                    let position_confidence = obj.decayed_confidence(current_time_us);
                    let time_since_seen_us = current_time_us - obj.last_seen;
                    let is_out_of_sight = time_since_seen_us > 60_000_000;  // > 1 minute

                    Some(ObjectState {
                        object: obj.clone(),
                        position_confidence,
                        is_out_of_sight,
                        predicted_position: None,
                    })
                } else {
                    None
                }
            })
            .collect()
    }

    /// Path planning integration: is a path currently blocked?
    pub fn path_blocked(
        &self,
        from: [f64; 3],
        to: [f64; 3],
        width_m: f32,
        current_time_us: i64,
    ) -> Option<Uuid> {
        let path_dist = Self::distance_between(from, to);
        let path_center = [
            (from[0] + to[0]) / 2.0,
            (from[1] + to[1]) / 2.0,
            (from[2] + to[2]) / 2.0,
        ];

        // Check objects near path center
        let objects = self.objects_near(path_center, (path_dist / 2.0) + (width_m as f64), current_time_us);
        for obj_state in objects {
            // Object is blocking if it's an obstacle and has decent confidence
            if obj_state.position_confidence > 0.5 && matches!(obj_state.object.object_class, ObjectClass::Cart | ObjectClass::Forklift | ObjectClass::Shelf) {
                return Some(obj_state.object.id);
            }
        }
        None
    }

    /// Collective intelligence: predict all object positions at a future time
    pub fn predict_object_positions(&self, time_us: i64) -> Vec<ObjectPrediction> {
        self.object_store
            .values()
            .map(|obj| {
                let (pos, conf) = obj.predict_position_at(time_us);
                ObjectPrediction {
                    object_id: obj.id,
                    object_class: obj.object_class,
                    predicted_position: pos,
                    confidence: conf,
                    is_direct_observation: (time_us - obj.last_seen).abs() < 1_000_000,  // < 1 sec
                }
            })
            .collect()
    }

    /// Update the dynamics profile of the H3 cell (resolution 9, about 350 m across) an
    /// object was seen in. The key of `area_profiles` is the cell id in hexadecimal.
    ///
    /// The change rate is averaged over the time since the first sighting there, counting at
    /// least one hour so that the first few changes are not reported as a huge rate.
    fn update_area_profile(
        &mut self,
        pos: [f64; 3],
        class: ObjectClass,
        timestamp_us: i64,
        changes: u32,
    ) {
        let Some(cell) = h3_cell(pos[0], pos[1], 9) else {
            return;
        };
        let key = format!("{:x}", cell.0);
        let history = self.area_history.entry(key.clone()).or_insert_with(|| AreaHistory {
            first_seen_us: timestamp_us,
            ..Default::default()
        });
        history.changes += changes;
        *history.sightings.entry(class.as_str()).or_default() += 1;

        let hours = ((timestamp_us - history.first_seen_us) as f32 / 3.6e9).max(1.0);
        let total: u32 = history.sightings.values().sum();
        let mut classes: Vec<(String, f32)> = history
            .sightings
            .iter()
            .map(|(name, n)| (name.to_string(), *n as f32 / total as f32))
            .collect();
        classes.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        self.area_profiles.insert(
            key,
            AreaDynamicsProfile {
                change_rate_per_hour: history.changes as f32 / hours,
                typical_object_classes: classes,
                last_updated: timestamp_us,
            },
        );
    }

    /// Helper: Haversine distance between two 3D points
    fn distance_between(pos1: [f64; 3], pos2: [f64; 3]) -> f64 {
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

impl Default for FleetLearningEngine {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fleet_learning_new_observation() {
        let mut fleet = FleetLearningEngine::new();
        let obs = ObjectObservation {
            object_class: ObjectClass::Pallet,
            position: [10.0, 20.0, 0.0],
            covariance: GaussianCovariance::isotropic(0.5),
            timestamp: chrono::Utc::now().timestamp_micros(),
            confidence: 0.9,
            dimensions: None,
        };

        let events = fleet.ingest_observation("bot_01", vec![obs]);
        assert_eq!(events.len(), 1);
        assert_eq!(fleet.object_store.len(), 1);
    }

    #[test]
    fn test_fleet_learning_object_update() {
        let mut fleet = FleetLearningEngine::new();
        let obs1 = ObjectObservation {
            object_class: ObjectClass::Pallet,
            position: [10.0, 20.0, 0.0],
            covariance: GaussianCovariance::isotropic(0.5),
            timestamp: chrono::Utc::now().timestamp_micros(),
            confidence: 0.9,
            dimensions: None,
        };

        let _events1 = fleet.ingest_observation("bot_01", vec![obs1]);
        assert_eq!(fleet.object_store.len(), 1);

        // Same pallet, slightly moved
        let obs2 = ObjectObservation {
            object_class: ObjectClass::Pallet,
            position: [10.0 + 1.0 / 111_195.0, 20.0, 0.0], // one metre north
            covariance: GaussianCovariance::isotropic(0.5),
            timestamp: chrono::Utc::now().timestamp_micros(),
            confidence: 0.9,
            dimensions: None,
        };

        let events2 = fleet.ingest_observation("bot_02", vec![obs2]);
        assert_eq!(fleet.object_store.len(), 1);  // Still 1 object
        assert!(events2.iter().any(|e| matches!(e.event_type, ChangeEventType::ObjectMoved { .. })));
    }

    #[test]
    fn test_fleet_learning_objects_near() {
        let mut fleet = FleetLearningEngine::new();
        let obs = ObjectObservation {
            object_class: ObjectClass::Pallet,
            position: [10.0, 20.0, 0.0],
            covariance: GaussianCovariance::isotropic(0.5),
            timestamp: chrono::Utc::now().timestamp_micros(),
            confidence: 0.9,
            dimensions: None,
        };

        fleet.ingest_observation("bot_01", vec![obs]);
        let now = chrono::Utc::now().timestamp_micros();
        // Regression note: this test previously queried 0.001 degrees away
        // (lat/lon, per `distance_between`'s real haversine calculation),
        // assuming that's "very close." At this latitude, 0.001 degrees is
        // actually ~156m real-world distance -- outside the 100m search
        // radius the test itself specifies, so objects_near correctly found
        // 0 results. Not a bug in the (correct) haversine math; the test's
        // position delta just didn't mean what it looked like it meant.
        // Fixed to use 0.0001 degrees (~15.6m here), genuinely within the
        // stated 100m radius.
        let nearby = fleet.objects_near([10.0001, 20.0001, 0.0], 100.0, now);
        assert_eq!(nearby.len(), 1);
    }

    #[test]
    fn test_fleet_learning_change_event_log() {
        let mut fleet = FleetLearningEngine::new();
        let obs = ObjectObservation {
            object_class: ObjectClass::Pallet,
            position: [10.0, 20.0, 0.0],
            covariance: GaussianCovariance::isotropic(0.5),
            timestamp: chrono::Utc::now().timestamp_micros(),
            confidence: 0.9,
            dimensions: None,
        };

        fleet.ingest_observation("bot_01", vec![obs]);
        assert!(fleet.change_log.len() > 0);
    }

    #[test]
    fn test_fleet_learning_predict_positions() {
        let mut fleet = FleetLearningEngine::new();
        let obs = ObjectObservation {
            object_class: ObjectClass::Pallet,
            position: [10.0, 20.0, 0.0],
            covariance: GaussianCovariance::isotropic(0.5),
            timestamp: chrono::Utc::now().timestamp_micros(),
            confidence: 0.9,
            dimensions: None,
        };

        fleet.ingest_observation("bot_01", vec![obs]);
        let now = chrono::Utc::now().timestamp_micros();
        let predictions = fleet.predict_object_positions(now);
        assert_eq!(predictions.len(), 1);
        assert!(predictions[0].is_direct_observation);
    }

    #[test]
    fn test_objects_a_street_apart_stay_separate_and_shape_the_profile() {
        let mut fleet = FleetLearningEngine::new();
        let seen = |lat: f64, second: i64| ObjectObservation {
            object_class: ObjectClass::Person,
            position: [lat, 20.0, 0.0],
            covariance: GaussianCovariance::isotropic(0.5),
            timestamp: 1_700_000_000_000_000 + second * 1_000_000,
            confidence: 0.9,
            dimensions: None,
        };
        fleet.ingest_observation("bot_01", vec![seen(10.0, 0), seen(10.0005, 0)]);
        assert_eq!(fleet.object_store.len(), 2, "55 m apart in the same instant");
        let profile = fleet.area_profiles.values().next().unwrap();
        assert_eq!(profile.typical_object_classes, vec![("Person".to_string(), 1.0)]);
        assert!(profile.change_rate_per_hour >= 1.0);
    }
}
