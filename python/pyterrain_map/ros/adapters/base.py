"""Base class for sensor adapters."""

import json
from abc import ABC, abstractmethod
from dataclasses import dataclass, field
from typing import Any, Dict, List, Optional


@dataclass
class TemporalProvenance:
    """Python mirror of the Rust-core `TemporalMetadata` (src/types.rs).

    Time is a first-class coordinate with clock provenance; these flat
    string keys land inside `StorageObservation.metadata` so Postgres
    `metadata` / `trust_score` columns can record them verbatim
    (Task 4.1 provenance contract: `origin`, `schema_version`,
    `temporal_*`).

    All timestamps are microseconds since epoch.
    """

    event_time_us: int
    capture_time_us: Optional[int] = None
    ingestion_time_us: Optional[int] = None
    clock_source: str = "ros_header"
    origin: str = "real_world"  # "simulation" | "real_world"
    schema_version: str = "observation-v1"
    precision_us: int = 1000
    sync_confidence: float = 0.95
    temporal_confidence: float = 0.95
    is_late_arrival: bool = False
    jitter_us: int = 0

    def to_metadata(self) -> Dict[str, str]:
        capture = self.capture_time_us if self.capture_time_us is not None else self.event_time_us
        ingestion = (
            self.ingestion_time_us if self.ingestion_time_us is not None else self.event_time_us
        )
        md = {
            "origin": self.origin,
            "schema_version": self.schema_version,
            "temporal_event_time_us": str(self.event_time_us),
            "temporal_capture_time_us": str(capture),
            "temporal_ingestion_time_us": str(ingestion),
            "temporal_clock_source": str(self.clock_source),
            "temporal_precision_us": str(self.precision_us),
            "temporal_sync_confidence": f"{self.sync_confidence:g}",
            "temporal_temporal_confidence": f"{self.temporal_confidence:g}",
            "temporal_is_late_arrival": "true" if self.is_late_arrival else "false",
            "temporal_jitter_us": str(self.jitter_us),
        }
        if self.schema_version:
            md["schema_version"] = self.schema_version
        return md


def add_provenance(obs, provenance: TemporalProvenance) -> None:
    """Stamp provenance keys + derived trust_score onto an observation.

    Works on both the ROS-bridge mirror dataclass and the storage-layer
    `pyterrain_map.storage.base.StorageObservation`: anything with a
    `.metadata` dict and a `.confidence` float. Sets:

        origin, schema_version, temporal_* keys
        trust_score = confidence * provenance.temporal_confidence

    If the target has no `trust_score` attribute, only metadata keys are
    written.
    """
    obs.metadata.update(provenance.to_metadata())
    trust = obs.confidence * provenance.temporal_confidence
    if hasattr(obs, "trust_score"):
        obs.trust_score = round(trust, 6)


def real_world_provenance(event_time_us: int) -> TemporalProvenance:
    """Provenance for genuine ROS/robot traffic (origin=real_world)."""
    return TemporalProvenance(
        event_time_us=event_time_us, clock_source="ros_header", origin="real_world"
    )


def simulation_provenance(
    event_time_us: int,
    *,
    sync_confidence: float = 0.95,
    temporal_confidence: float = 0.95,
    clock_source: str = "sim_wall_clock",
) -> TemporalProvenance:
    """Provenance for simulator-sourced stamps (origin=simulation)."""
    return TemporalProvenance(
        event_time_us=event_time_us,
        clock_source=clock_source,
        origin="simulation",
        sync_confidence=sync_confidence,
        temporal_confidence=temporal_confidence,
    )


def add_provenance_v1(obs, block: Dict[str, Any]) -> None:
    """Attach an ecosystem ``provenance-v1`` block (PHASE1 §5) to an observation.

    Stored as JSON under ``metadata["provenance"]`` (metadata values are
    strings) with ``origin`` mirrored from ``data_origin``, so the storage
    layer, Postgres ``metadata`` column and the SyncFleet bridge all carry the
    scenario/seed/producer identity of simulated observations.
    Works on dict-metadata objects and the Rust ``Observation``
    (``get_metadata`` / ``set_metadata``).
    """
    if block.get("schema_version") != "provenance-v1":
        raise ValueError("expected a provenance-v1 block")
    extra = {"provenance": json.dumps(block, sort_keys=True, separators=(",", ":"))}
    if block.get("data_origin"):
        extra["origin"] = str(block["data_origin"])
    if hasattr(obs, "metadata") and isinstance(obs.metadata, dict):
        obs.metadata.update(extra)
    elif hasattr(obs, "get_metadata") and hasattr(obs, "set_metadata"):
        md = dict(obs.get_metadata() or {})
        md.update(extra)
        obs.set_metadata(md)
    else:
        raise TypeError("observation has no metadata to attach provenance to")


@dataclass
class StorageObservation:
    """Normalized observation for PyTerrainMap backend.

    Field set mirrors `pyterrain_map.storage.base.StorageObservation` (the
    storage-layer record this eventually becomes) so adapters can hand
    their output straight to a `StorageBackend` without translation.
    """

    id: str
    robot_id: str
    timestamp: int  # microseconds since epoch
    location_lat: float
    location_lon: float
    sensor_type: str
    value_json: str  # JSON serialized sensor value
    confidence: float  # 0.0-1.0
    metadata: Dict[str, str] = field(default_factory=dict)
    trust_score: Optional[float] = None

    def to_dict(self):
        return {
            "id": self.id,
            "robot_id": self.robot_id,
            "timestamp": self.timestamp,
            "location_lat": self.location_lat,
            "location_lon": self.location_lon,
            "sensor_type": self.sensor_type,
            "value_json": self.value_json,
            "confidence": self.confidence,
            "metadata": dict(self.metadata),
            "trust_score": self.trust_score,
        }


def storage_from_dict(data: Dict):
    """Rebuild a `StorageObservation` from `to_dict()` output.

    Tolerant of legacy dicts without metadata/trust_score and of extra
    keys the caller's schema carries but the record does not.
    """
    from pyterrain_map.storage.base import StorageObservation as StoredObs

    try:
        return StoredObs(**data)
    except TypeError:
        pass
    known = set(StorageObservation.__dataclass_fields__)
    filtered = {k: v for k, v in data.items() if k in known}
    return StorageObservation(**filtered)


class SensorAdapter(ABC):
    """Base class for adapters converting ROS messages to observations."""

    def __init__(self, robot_id: str, frame_id: str):
        """
        Args:
            robot_id: Identifier for the robot (e.g., "spot_1", "warthog_1")
            frame_id: TF frame for this sensor (e.g., "lidar_link")
        """
        self.robot_id = robot_id
        self.frame_id = frame_id
        self.message_count = 0
        self.error_count = 0

    @abstractmethod
    def on_message(
        self,
        msg,
        robot_pose: Optional[tuple] = None,
        converter=None,
    ) -> List[StorageObservation]:
        """
        Convert a ROS message to observations.

        Args:
            msg: ROS message (sensor_msgs or similar)
            robot_pose: (x, y, z, qx, qy, qz, qw) from TF at message timestamp
            converter: CoordinateConverter for ENU → geodetic transforms

        Returns:
            List of observations (may be empty if message is invalid)
        """
        pass

    @property
    @abstractmethod
    def sensor_type(self) -> str:
        """Sensor type identifier (e.g., 'lidar', 'thermal', 'rgb')."""
        pass

    def get_stats(self) -> dict:
        """Return adapter statistics."""
        return {
            "sensor_type": self.sensor_type,
            "frame_id": self.frame_id,
            "messages_processed": self.message_count,
            "errors": self.error_count,
        }


class AdapterRegistry:
    """Registry for sensor adapters."""

    def __init__(self):
        self._adapters = {}

    def register(self, topic: str, adapter: SensorAdapter):
        """Register an adapter for a topic."""
        self._adapters[topic] = adapter

    def get(self, topic: str) -> Optional[SensorAdapter]:
        """Get adapter for topic."""
        return self._adapters.get(topic)

    def get_all(self) -> dict:
        """Get all registered adapters."""
        return self._adapters.copy()
