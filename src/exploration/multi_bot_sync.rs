//! Multi-bot synchronization for warehouse fleet coordination
//!
//! Enables distributed fleet learning where one bot's observations
//! immediately benefit all bots through shared Gaussian world model.

use std::sync::Arc;
use parking_lot::RwLock;
use std::collections::HashMap;
use serde::{Deserialize, Serialize};

use crate::gaussian_splatting::core::{offset_m, TerrainType};
use crate::gaussian_splatting::{GaussianSplatStore, ObservationFuser, TerrainGaussian};

/// Message from bot to fleet about observations
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BotObservationMessage {
    pub bot_id: String,
    pub timestamp_us: i64,
    pub location: (f64, f64, f32),  // (lat, lon, elevation)
    pub observation_type: String,    // "terrain", "obstacle", "path"
    pub terrain_type: Option<String>,
    pub traversability: f32,
    pub confidence: f32,
}

/// Conflict resolution policy when different bots observe same location
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConflictResolution {
    /// Use highest confidence
    HighestConfidence,
    /// Use most recent observation
    MostRecent,
    /// Blend both observations (consensus)
    Consensus,
}

/// Fleet synchronization state
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FleetSyncState {
    /// Bot IDs currently in fleet
    pub active_bots: Vec<String>,
    /// Last sync timestamp for each bot
    pub last_sync_time: HashMap<String, i64>,
    /// Observations pending sync
    pub pending_observations: usize,
    /// Times two bots disagreed about the same place: another terrain type, or
    /// traversability more than 0.3 apart
    pub conflicts_resolved: u32,
    /// Total observations taken into the shared map
    pub total_fused: u64,
}

/// Bot status in fleet
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BotStatus {
    pub bot_id: String,
    pub is_active: bool,
    pub last_heard_from_us: i64,
    pub observations_contributed: u64,
    pub conflicts_triggered: u32,
    pub location: Option<(f64, f64, f32)>,
}

/// Multi-bot coordinator for warehouse fleet
pub struct FleetCoordinator {
    /// Shared world model
    store: Arc<RwLock<GaussianSplatStore>>,
    /// Fleet state
    state: Arc<RwLock<FleetSyncState>>,
    /// Bot statuses
    bot_statuses: Arc<RwLock<HashMap<String, BotStatus>>>,
    /// Conflict resolution policy
    conflict_policy: ConflictResolution,
    /// Message history (for debugging)
    message_log: Arc<RwLock<Vec<BotObservationMessage>>>,
    /// Max message history to keep
    max_log_size: usize,
}

impl FleetCoordinator {
    /// Create new fleet coordinator that blends observations of the same place
    pub fn new(store: Arc<RwLock<GaussianSplatStore>>) -> Self {
        Self::with_policy(store, ConflictResolution::Consensus)
    }

    /// Create new fleet coordinator with another way of combining observations
    pub fn with_policy(
        store: Arc<RwLock<GaussianSplatStore>>,
        conflict_policy: ConflictResolution,
    ) -> Self {
        FleetCoordinator {
            store,
            state: Arc::new(RwLock::new(FleetSyncState {
                active_bots: Vec::new(),
                last_sync_time: HashMap::new(),
                pending_observations: 0,
                conflicts_resolved: 0,
                total_fused: 0,
            })),
            bot_statuses: Arc::new(RwLock::new(HashMap::new())),
            conflict_policy,
            message_log: Arc::new(RwLock::new(Vec::new())),
            max_log_size: 10000,
        }
    }

    /// Register bot in fleet
    pub fn register_bot(&self, bot_id: &str) {
        let mut state = self.state.write();
        if !state.active_bots.contains(&bot_id.to_string()) {
            state.active_bots.push(bot_id.to_string());
        }

        let mut statuses = self.bot_statuses.write();
        statuses.insert(
            bot_id.to_string(),
            BotStatus {
                bot_id: bot_id.to_string(),
                is_active: true,
                last_heard_from_us: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_micros() as i64,
                observations_contributed: 0,
                conflicts_triggered: 0,
                location: None,
            },
        );
    }

    /// Ingest observation from bot
    ///
    /// The nearest splat within 5 m is combined with it; otherwise it becomes a new one.
    pub fn ingest_bot_observation(&self, message: BotObservationMessage) -> Result<(), String> {
        let (lat, lon, elevation) = message.location;
        if !crate::types::GeoPoint::new(lat, lon).is_valid() || !elevation.is_finite() {
            return Err(format!("invalid location ({lat}, {lon}, {elevation})"));
        }
        if !(0.0..=1.0).contains(&message.traversability) || !(0.0..=1.0).contains(&message.confidence) {
            return Err("traversability and confidence must be between 0 and 1".to_string());
        }

        // Register bot if not already registered
        if !self.state.read().active_bots.contains(&message.bot_id) {
            self.register_bot(&message.bot_id);
        }

        // Log message
        let mut log = self.message_log.write();
        log.push(message.clone());
        if log.len() > self.max_log_size {
            log.remove(0);
        }
        drop(log);

        // Create Gaussian splat from observation
        let mut splat = TerrainGaussian::from_point_observation(
            [lat, lon, elevation as f64],
            &message.bot_id,
            message.traversability,
        );
        splat.confidence = message.confidence;
        splat.created_at = message.timestamp_us;
        splat.last_updated = message.timestamp_us;
        if let Some(terrain_type) = &message.terrain_type {
            splat.terrain_type = TerrainType::from_str(terrain_type);
        }

        let conflict = {
            let mut store = self.store.write();
            let distance = |s: &TerrainGaussian| -> f64 {
                offset_m(splat.position, s.position).iter().map(|d| d * d).sum()
            };
            let existing = store
                .query_radius(splat.position, 5.0)
                .into_iter()
                .min_by(|a, b| distance(a).total_cmp(&distance(b)))
                .cloned();
            let mut conflict = false;
            let resolved = match existing {
                Some(existing) => {
                    let known = |t| !matches!(t, TerrainType::Unknown(_));
                    let other_bot = !existing.source_bots.contains(&message.bot_id);
                    conflict = other_bot
                        && ((existing.traversability - splat.traversability).abs() > 0.3
                            || (known(existing.terrain_type)
                                && known(splat.terrain_type)
                                && existing.terrain_type != splat.terrain_type));
                    store.remove(existing.id);
                    self.resolve_conflict(&existing, &splat)
                }
                None => splat,
            };
            store.insert(resolved);
            conflict
        };

        // Update bot status
        let mut statuses = self.bot_statuses.write();
        if let Some(status) = statuses.get_mut(&message.bot_id) {
            status.last_heard_from_us = message.timestamp_us;
            status.observations_contributed += 1;
            status.conflicts_triggered += conflict as u32;
            status.location = Some(message.location);
        }
        drop(statuses);

        // Update fleet state
        let mut state = self.state.write();
        state.last_sync_time
            .insert(message.bot_id.clone(), message.timestamp_us);
        state.total_fused += 1;
        state.conflicts_resolved += conflict as u32;

        Ok(())
    }

    /// Take an observation into the map every registered bot shares, and return how many
    /// bots that is. Nothing is sent over a network: other processes do not hear of it.
    pub fn broadcast_observation(&self, message: BotObservationMessage) -> Result<u32, String> {
        self.ingest_bot_observation(message)?;

        let state = self.state.read();
        let broadcast_count = state.active_bots.len();
        Ok(broadcast_count as u32)
    }

    /// Get fleet state
    pub fn fleet_state(&self) -> FleetSyncState {
        self.state.read().clone()
    }

    /// Get bot status
    pub fn get_bot_status(&self, bot_id: &str) -> Option<BotStatus> {
        self.bot_statuses.read().get(bot_id).cloned()
    }

    /// Get all bot statuses
    pub fn all_bot_statuses(&self) -> Vec<BotStatus> {
        self.bot_statuses.read().values().cloned().collect()
    }

    /// Check fleet health (all bots active and synced)
    pub fn fleet_health(&self) -> f32 {
        let statuses = self.bot_statuses.read();
        if statuses.is_empty() {
            return 0.0;
        }

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_micros() as i64;

        let active_count = statuses
            .values()
            .filter(|b| {
                let age_us = now - b.last_heard_from_us;
                age_us < (30 * 1_000_000)  // Consider active if heard from within 30s
            })
            .count();

        (active_count as f32) / (statuses.len() as f32)
    }

    /// Resolve conflict between observations
    fn resolve_conflict(
        &self,
        existing: &TerrainGaussian,
        incoming: &TerrainGaussian,
    ) -> TerrainGaussian {
        match self.conflict_policy {
            ConflictResolution::HighestConfidence => {
                if incoming.confidence > existing.confidence {
                    incoming.clone()
                } else {
                    existing.clone()
                }
            }
            ConflictResolution::MostRecent => {
                if incoming.last_updated > existing.last_updated {
                    incoming.clone()
                } else {
                    existing.clone()
                }
            }
            ConflictResolution::Consensus => {
                let mut merged = existing.clone();
                ObservationFuser::fuse(&mut merged, incoming);
                merged
            }
        }
    }

    /// Get message history (for debugging/forensics)
    pub fn message_history(&self, limit: Option<usize>) -> Vec<BotObservationMessage> {
        let log = self.message_log.read();
        let start = if let Some(lim) = limit {
            log.len().saturating_sub(lim)
        } else {
            0
        };
        log[start..].to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use parking_lot::RwLock;

    #[test]
    fn test_coordinator_creation() {
        let store = Arc::new(RwLock::new(GaussianSplatStore::new()));
        let coordinator = FleetCoordinator::new(store);
        assert_eq!(coordinator.fleet_state().active_bots.len(), 0);
    }

    #[test]
    fn test_register_bot() {
        let store = Arc::new(RwLock::new(GaussianSplatStore::new()));
        let coordinator = FleetCoordinator::new(store);

        coordinator.register_bot("bot_01");

        let state = coordinator.fleet_state();
        assert_eq!(state.active_bots.len(), 1);
        assert!(state.active_bots.contains(&"bot_01".to_string()));
    }

    #[test]
    fn test_ingest_observation() {
        let store = Arc::new(RwLock::new(GaussianSplatStore::new()));
        let coordinator = FleetCoordinator::new(store);

        let msg = BotObservationMessage {
            bot_id: "bot_01".to_string(),
            timestamp_us: 0,
            location: (40.0, -74.0, 10.0),
            observation_type: "terrain".to_string(),
            terrain_type: Some("Road".to_string()),
            traversability: 0.85,
            confidence: 0.9,
        };

        coordinator.ingest_bot_observation(msg).unwrap();

        let state = coordinator.fleet_state();
        assert_eq!(state.total_fused, 1);
    }

    #[test]
    fn test_broadcast_observation() {
        let store = Arc::new(RwLock::new(GaussianSplatStore::new()));
        let coordinator = FleetCoordinator::new(store);

        // Register multiple bots
        coordinator.register_bot("bot_01");
        coordinator.register_bot("bot_02");
        coordinator.register_bot("bot_03");

        let msg = BotObservationMessage {
            bot_id: "bot_01".to_string(),
            timestamp_us: 0,
            location: (40.0, -74.0, 10.0),
            observation_type: "terrain".to_string(),
            terrain_type: Some("Road".to_string()),
            traversability: 0.85,
            confidence: 0.9,
        };

        let broadcast_count = coordinator.broadcast_observation(msg).unwrap();
        assert_eq!(broadcast_count, 3);
    }

    #[test]
    fn test_fleet_health() {
        let store = Arc::new(RwLock::new(GaussianSplatStore::new()));
        let coordinator = FleetCoordinator::new(store);

        coordinator.register_bot("bot_01");
        coordinator.register_bot("bot_02");

        let health = coordinator.fleet_health();
        assert!(health > 0.0 && health <= 1.0);
    }

    #[test]
    fn test_bot_status() {
        let store = Arc::new(RwLock::new(GaussianSplatStore::new()));
        let coordinator = FleetCoordinator::new(store);

        coordinator.register_bot("bot_01");

        let status = coordinator.get_bot_status("bot_01");
        assert!(status.is_some());
        assert_eq!(status.unwrap().bot_id, "bot_01");
    }

    #[test]
    fn test_message_history() {
        let store = Arc::new(RwLock::new(GaussianSplatStore::new()));
        let coordinator = FleetCoordinator::new(store);

        let msg = BotObservationMessage {
            bot_id: "bot_01".to_string(),
            timestamp_us: 0,
            location: (40.0, -74.0, 10.0),
            observation_type: "terrain".to_string(),
            terrain_type: Some("Road".to_string()),
            traversability: 0.85,
            confidence: 0.9,
        };

        coordinator.ingest_bot_observation(msg).unwrap();

        let history = coordinator.message_history(Some(10));
        assert_eq!(history.len(), 1);
    }

    #[test]
    fn test_messages_reach_the_map_whole_and_conflicts_are_counted() {
        let store = Arc::new(RwLock::new(GaussianSplatStore::new()));
        let coordinator =
            FleetCoordinator::with_policy(store.clone(), ConflictResolution::HighestConfidence);
        let message = |bot: &str, terrain: Option<&str>, traversability, confidence| {
            BotObservationMessage {
                bot_id: bot.to_string(),
                timestamp_us: 42,
                location: (40.0, -74.0, 10.0),
                observation_type: "terrain".to_string(),
                terrain_type: terrain.map(str::to_string),
                traversability,
                confidence,
            }
        };
        coordinator.ingest_bot_observation(message("a", None, 0.8, 0.6)).unwrap();
        coordinator.ingest_bot_observation(message("b", Some("Road"), 0.8, 0.7)).unwrap();
        assert_eq!(coordinator.fleet_state().conflicts_resolved, 0);
        coordinator.ingest_bot_observation(message("c", Some("Mud"), 0.2, 0.9)).unwrap();
        assert_eq!(coordinator.fleet_state().conflicts_resolved, 1);
        assert_eq!(coordinator.get_bot_status("c").unwrap().conflicts_triggered, 1);

        let store = store.read();
        assert_eq!(store.stats().total_splats, 1);
        let splat = store.splats().next().unwrap();
        assert_eq!(splat.terrain_type, TerrainType::Mud);
        assert_eq!((splat.confidence, splat.last_updated), (0.9, 42));

        assert!(coordinator.ingest_bot_observation(message("d", None, 1.5, 0.9)).is_err());
    }
}
