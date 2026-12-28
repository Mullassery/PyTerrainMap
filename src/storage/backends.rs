//! Storage backend abstraction and implementations
//!
//! Defines the StorageBackend trait and provides:
//! - Backend capabilities model
//! - Data tiering and routing
//! - Query optimization
//! - In-memory reference implementation

use serde::{Deserialize, Serialize};
use std::sync::Arc;
use async_trait::async_trait;

// ============================================================================
// Error Types
// ============================================================================

pub type BackendResult<T> = std::result::Result<T, BackendError>;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BackendError {
    pub backend: String,
    pub operation: String,
    pub message: String,
}

impl std::fmt::Display for BackendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({}:{})", self.message, self.backend, self.operation)
    }
}

impl std::error::Error for BackendError {}

// ============================================================================
// Observation ID
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ObservationId(pub String);

// ============================================================================
// Storage Observation (independent of PyO3)
// ============================================================================

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StorageObservation {
    pub id: String,
    pub robot_id: String,
    pub timestamp: i64,
    pub location_lat: f64,
    pub location_lon: f64,
    pub sensor_type: String,
    pub value_json: String,
    pub confidence: f32,
    /// Provenance metadata as a flat JSON map (Task 4.1): origin,
    /// schema_version, temporal_* keys. "{}" when absent, so Deserialize
    /// on legacy wire formats without the field still works.
    #[serde(default)]
    pub metadata_json: String,
    /// Effective trust (device confidence x temporal confidence). None =
    /// not computed (legacy rows).
    pub trust_score: Option<f32>,
}

impl Default for StorageObservation {
    fn default() -> Self {
        Self {
            id: String::new(),
            robot_id: String::new(),
            timestamp: 0,
            location_lat: 0.0,
            location_lon: 0.0,
            sensor_type: String::new(),
            value_json: "{}".to_string(),
            confidence: 1.0,
            metadata_json: "{}".to_string(),
            trust_score: None,
        }
    }
}

// ============================================================================
// Storage Formats
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StorageFormat {
    Relational,
    Document,
    Graph,
    KeyValue,
    TimeSeries,
    Columnar,
    ObjectStorage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DataTier {
    Hot,
    Warm,
    Cold,
    Archive,
}

// ============================================================================
// Query Types
// ============================================================================

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Region {
    pub north: f64,
    pub south: f64,
    pub east: f64,
    pub west: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TimeRange {
    pub start_us: i64,
    pub end_us: i64,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum AggregationOp {
    Count,
    Sum(u32),
    Avg(u32),
    Min(u32),
    Max(u32),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AggregationQuery {
    pub operation: AggregationOp,
    pub time_range: TimeRange,
    pub region: Option<Region>,
    pub group_by: Vec<String>,
}

impl AggregationQuery {
    /// An error unless this asks for a plain count, which is all the backends compute.
    pub(crate) fn only_count(&self, backend: &str) -> BackendResult<()> {
        if matches!(self.operation, AggregationOp::Count) && self.group_by.is_empty() {
            return Ok(());
        }
        Err(BackendError {
            backend: backend.to_string(),
            operation: "aggregate".to_string(),
            message: format!("only an ungrouped Count is supported, not {:?}", self.operation),
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AggregationResult {
    pub value: f64,
    pub count: u64,
    pub groups: std::collections::HashMap<String, f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HealthStatus {
    pub backend_id: String,
    pub is_healthy: bool,
    pub latency_ms: u32,
    pub error_rate: f32,
}

// ============================================================================
// Backend Capabilities
// ============================================================================

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BackendCapabilities {
    pub supports_transactions: bool,
    pub supports_graph_traversal: bool,
    pub supports_aggregations: bool,
    pub supports_fulltext_search: bool,
    pub supports_geospatial_queries: bool,
    pub supports_time_series: bool,
    pub supports_ttl: bool,
    pub latency_ms: u32,
    pub throughput_rps: u32,
    pub storage_format: StorageFormat,
}

// ============================================================================
// Storage Backend Trait
// ============================================================================

#[allow(clippy::double_must_use)]
#[async_trait]
pub trait StorageBackend: Send + Sync {
    fn backend_id(&self) -> &str;
    fn capabilities(&self) -> BackendCapabilities;

    async fn insert_observation(
        &self,
        observation: &StorageObservation,
    ) -> BackendResult<ObservationId>;

    async fn insert_batch(
        &self,
        observations: Vec<StorageObservation>,
    ) -> BackendResult<Vec<ObservationId>>;

    async fn query_spatial_temporal(
        &self,
        region: &Region,
        time_range: &TimeRange,
        limit: usize,
    ) -> BackendResult<Vec<StorageObservation>>;

    async fn get_by_id(
        &self,
        id: &ObservationId,
    ) -> BackendResult<Option<StorageObservation>>;

    async fn aggregate(
        &self,
        query: &AggregationQuery,
    ) -> BackendResult<AggregationResult>;

    async fn delete_expired(&self) -> BackendResult<usize>;
    async fn maintenance(&self) -> BackendResult<()>;
    async fn health_check(&self) -> BackendResult<HealthStatus>;
}

// ============================================================================
// Backend Registry
// ============================================================================

pub struct BackendRegistry {
    backends: parking_lot::RwLock<std::collections::HashMap<String, Arc<dyn StorageBackend>>>,
}

impl BackendRegistry {
    pub fn new() -> Self {
        BackendRegistry {
            backends: parking_lot::RwLock::new(std::collections::HashMap::new()),
        }
    }

    pub fn register(&self, backend: Arc<dyn StorageBackend>) {
        self.backends.write().insert(backend.backend_id().to_string(), backend);
    }

    pub fn get(&self, id: &str) -> BackendResult<Arc<dyn StorageBackend>> {
        self.backends
            .read()
            .get(id)
            .cloned()
            .ok_or_else(|| BackendError {
                backend: id.to_string(),
                operation: "get".to_string(),
                message: "Backend not registered".to_string(),
            })
    }

    pub fn all_backends(&self) -> Vec<Arc<dyn StorageBackend>> {
        self.backends.read().values().cloned().collect()
    }
}

impl Default for BackendRegistry {
    fn default() -> Self {
        Self::new()
    }
}

// ============================================================================
// Query Optimizer
// ============================================================================

pub struct QueryOptimizer;

impl QueryOptimizer {
    pub fn new() -> Self {
        QueryOptimizer
    }
}

impl Default for QueryOptimizer {
    fn default() -> Self {
        Self::new()
    }
}

// ============================================================================
// Data Placement Policy
// ============================================================================

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DataPlacementPolicy {
    pub hot_retention_days: u32,
    pub warm_retention_days: u32,
    pub cold_retention_days: u32,
}

impl Default for DataPlacementPolicy {
    fn default() -> Self {
        DataPlacementPolicy {
            hot_retention_days: 1,
            warm_retention_days: 90,
            cold_retention_days: 365,
        }
    }
}

// ============================================================================
// Federated Query Executor
// ============================================================================

pub struct FederatedQueryExecutor {
    registry: Arc<BackendRegistry>,
    optimizer: Arc<QueryOptimizer>,
    policy: Arc<DataPlacementPolicy>,
}

impl FederatedQueryExecutor {
    pub fn new(
        registry: Arc<BackendRegistry>,
        optimizer: Arc<QueryOptimizer>,
        policy: Arc<DataPlacementPolicy>,
    ) -> Self {
        FederatedQueryExecutor {
            registry,
            optimizer,
            policy,
        }
    }

    /// Backend registry consulted for federated query routing
    pub fn registry(&self) -> &Arc<BackendRegistry> {
        &self.registry
    }

    /// Query optimizer used to plan federated execution
    pub fn optimizer(&self) -> &Arc<QueryOptimizer> {
        &self.optimizer
    }

    /// Data placement policy applied when routing queries
    pub fn policy(&self) -> &Arc<DataPlacementPolicy> {
        &self.policy
    }
}

// ============================================================================
// In-Memory Backend (Testing)
// ============================================================================

pub struct InMemoryBackend {
    observations: parking_lot::RwLock<Vec<StorageObservation>>,
}

impl InMemoryBackend {
    pub fn new() -> Self {
        InMemoryBackend {
            observations: parking_lot::RwLock::new(Vec::new()),
        }
    }
}

#[async_trait]
impl StorageBackend for InMemoryBackend {
    fn backend_id(&self) -> &str {
        "memory"
    }

    fn capabilities(&self) -> BackendCapabilities {
        BackendCapabilities {
            supports_transactions: true,
            supports_graph_traversal: false,
            supports_aggregations: true,
            supports_fulltext_search: false,
            supports_geospatial_queries: true,
            supports_time_series: true,
            supports_ttl: false,
            latency_ms: 1,
            throughput_rps: 1_000_000,
            storage_format: StorageFormat::KeyValue,
        }
    }

    async fn insert_observation(
        &self,
        observation: &StorageObservation,
    ) -> BackendResult<ObservationId> {
        let mut observation = observation.clone();
        if observation.id.is_empty() {
            observation.id = uuid::Uuid::new_v4().to_string();
        }
        let id = ObservationId(observation.id.clone());
        self.observations.write().push(observation);
        Ok(id)
    }

    async fn insert_batch(
        &self,
        observations: Vec<StorageObservation>,
    ) -> BackendResult<Vec<ObservationId>> {
        let mut ids = Vec::with_capacity(observations.len());
        for observation in &observations {
            ids.push(self.insert_observation(observation).await?);
        }
        Ok(ids)
    }

    async fn query_spatial_temporal(
        &self,
        region: &Region,
        time_range: &TimeRange,
        limit: usize,
    ) -> BackendResult<Vec<StorageObservation>> {
        let results: Vec<_> = self
            .observations
            .read()
            .iter()
            .filter(|o| {
                o.location_lat >= region.south && o.location_lat <= region.north
                    && o.location_lon >= region.west && o.location_lon <= region.east
                    && o.timestamp >= time_range.start_us && o.timestamp <= time_range.end_us
            })
            .take(limit)
            .cloned()
            .collect();

        Ok(results)
    }

    async fn get_by_id(
        &self,
        id: &ObservationId,
    ) -> BackendResult<Option<StorageObservation>> {
        Ok(self.observations.read().iter().find(|o| o.id == id.0).cloned())
    }

    async fn aggregate(
        &self,
        query: &AggregationQuery,
    ) -> BackendResult<AggregationResult> {
        query.only_count("memory")?;
        let observations = self.observations.read();
        let count: usize = observations
            .iter()
            .filter(|o| {
                o.timestamp >= query.time_range.start_us
                    && o.timestamp <= query.time_range.end_us
                    && query.region.as_ref().is_none_or(|r| {
                        (r.south..=r.north).contains(&o.location_lat)
                            && (r.west..=r.east).contains(&o.location_lon)
                    })
            })
            .count();

        Ok(AggregationResult {
            value: count as f64,
            count: count as u64,
            groups: std::collections::HashMap::new(),
        })
    }

    async fn delete_expired(&self) -> BackendResult<usize> {
        Ok(0)
    }

    async fn maintenance(&self) -> BackendResult<()> {
        Ok(())
    }

    async fn health_check(&self) -> BackendResult<HealthStatus> {
        Ok(HealthStatus {
            backend_id: "memory".to_string(),
            is_healthy: true,
            latency_ms: 1,
            error_rate: 0.0,
        })
    }
}

impl Default for InMemoryBackend {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_backend_registry() {
        let registry = BackendRegistry::new();
        let backend = Arc::new(InMemoryBackend::new());
        registry.register(backend);

        assert!(registry.get("memory").is_ok());
        assert!(registry.get("nonexistent").is_err());
    }

    #[tokio::test]
    async fn test_in_memory_backend_capabilities() {
        let backend = InMemoryBackend::new();
        let caps = backend.capabilities();

        assert!(caps.supports_transactions);
        assert!(caps.supports_geospatial_queries);
        assert!(caps.supports_aggregations);
        assert_eq!(caps.latency_ms, 1);
    }

    #[tokio::test]
    async fn test_in_memory_backend_health_check() {
        let backend = InMemoryBackend::new();
        let health = backend.health_check().await;
        assert!(health.is_ok());
        assert!(health.unwrap().is_healthy);
    }

    #[test]
    fn test_data_tier_default_policy() {
        let policy = DataPlacementPolicy::default();
        assert_eq!(policy.hot_retention_days, 1);
        assert_eq!(policy.warm_retention_days, 90);
        assert_eq!(policy.cold_retention_days, 365);
    }

    #[tokio::test]
    async fn test_in_memory_backend_finds_and_counts_what_was_stored() {
        let backend = InMemoryBackend::new();
        let at = |lat| StorageObservation { location_lat: lat, timestamp: 5, ..Default::default() };
        let ids = backend.insert_batch(vec![at(1.0), at(2.0)]).await.unwrap();
        let found = backend.get_by_id(&ids[1]).await.unwrap().unwrap();
        assert_eq!(found.location_lat, 2.0);

        let mut query = AggregationQuery {
            operation: AggregationOp::Count,
            time_range: TimeRange { start_us: 0, end_us: 10 },
            region: Some(Region { north: 1.5, south: 0.0, east: 1.0, west: -1.0 }),
            group_by: vec![],
        };
        assert_eq!(backend.aggregate(&query).await.unwrap().count, 1);
        query.operation = AggregationOp::Sum(0);
        assert!(backend.aggregate(&query).await.is_err());
    }
}
