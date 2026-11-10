"""Task 4.1: full provenance on Python observations.

Provenance contract (robotics-ecosystem PLAN.md Phase 4):

- Every Python-side observation carries provenance in its metadata map,
  using these reserved string keys:
    origin          -- "simulation" | "real_world"
    schema_version  -- "observation-v1"
    temporal_event_time_us, temporal_capture_time_us,
    temporal_clock_source, temporal_sync_confidence,
    temporal_temporal_confidence, temporal_is_late_arrival
- ROS adapters stamp origin="real_world" automatically; sim-produced
  stamps use origin="simulation" via the simulator side.
- The storage DTO (StorageObservation) carries metadata + trust_score
  so Postgres rows gain the same provenance columns.
"""

import json

import pytest
from pyterrain_map.ros.adapters.base import (
    TemporalProvenance,
    add_provenance,
    real_world_provenance,
    simulation_provenance,
    storage_from_dict,
)
from pyterrain_map.storage.base import StorageObservation as StoredObs


class TestTemporalProvenance:
    def test_to_metadata_flat_keys(self):
        prov = TemporalProvenance(
            event_time_us=1_700_000_000_000_000, clock_source="ros_header"
        )
        md = prov.to_metadata()
        assert md["temporal_event_time_us"] == "1700000000000000"
        assert md["temporal_capture_time_us"] == "1700000000000000"
        assert md["temporal_clock_source"] == "ros_header"
        assert md["temporal_sync_confidence"] == "0.95"
        assert md["temporal_temporal_confidence"] == "0.95"
        assert md["temporal_is_late_arrival"] == "false"

    def test_late_arrival_flagged(self):
        prov = TemporalProvenance(
            event_time_us=100,
            ingestion_time_us=200,
            is_late_arrival=True,
            temporal_confidence=0.8,
        )
        md = prov.to_metadata()
        assert md["temporal_is_late_arrival"] == "true"
        assert md["temporal_temporal_confidence"] == "0.8"

    def test_all_values_string_serialized(self):
        md = real_world_provenance(1).to_metadata()
        assert all(isinstance(v, str) for v in md.values())


class TestDocumentationHelpers:
    def test_real_world_provenance_sets_ros_banner_fields(self):
        prov = real_world_provenance(42)
        md = prov.to_metadata()
        assert md["origin"] == "real_world"
        assert md["schema_version"] == "observation-v1"

    def test_simulation_provenance_sets_sim_fields(self):
        prov = simulation_provenance(42)
        md = prov.to_metadata()
        assert md["origin"] == "simulation"
        assert md["schema_version"] == "observation-v1"

    def test_simulation_provenance_accepts_lat_confidence(self):
        prov = simulation_provenance(7, sync_confidence=0.7, temporal_confidence=0.7)
        md = prov.to_metadata()
        assert md["temporal_sync_confidence"] == "0.7"
        assert md["temporal_temporal_confidence"] == "0.7"


class TestStorageObservationProvenance:
    def _stored(self, metadata=None, trust_score=None):
        return StoredObs(
            id="r-1",
            robot_id="bot-1",
            timestamp=1700,
            location_lat=40.0,
            location_lon=-74.0,
            sensor_type="thermal",
            value_json=json.dumps({"celsius": 22.5}),
            confidence=0.9,
            metadata=metadata or {},
            trust_score=trust_score,
        )

    def test_metadata_defaults_empty(self):
        obs = StoredObs(
            id="r", robot_id="b", timestamp=1, location_lat=0.0,
            location_lon=0.0, sensor_type="thermal", value_json="{}",
            confidence=1.0,
        )
        assert obs.metadata == {}
        assert obs.trust_score is None

    def test_metadata_roundtrips_through_json(self):
        md = {"origin": "real_world", "schema_version": "observation-v1"}
        obs = self._stored(metadata=md, trust_score=0.81)
        clone = StoredObs.from_json(obs.to_json())
        assert clone.metadata == md
        assert clone.trust_score == pytest.approx(0.81)

    def test_legacy_json_without_metadata_still_loads(self):
        legacy = '{"id": "l", "robot_id": "b", "timestamp": 1, "location_lat": 0.0, "location_lon": 0.0, "sensor_type": "thermal", "value_json": "{}", "confidence": 1.0}'
        obs = StoredObs.from_json(legacy)
        assert obs.metadata == {}

    def test_dom_flat_metadata_keys(self):
        obs = self._stored(metadata={"temporal_event_time_us": "1700000000000000"})
        assert obs.to_dict()["metadata"]["temporal_event_time_us"] == "1700000000000000"


class TestAddProvenance:
    def test_adds_origin_and_schema_version(self):
        obs = StoredObs(
            id="r", robot_id="b", timestamp=1, location_lat=0.0,
            location_lon=0.0, sensor_type="thermal", value_json="{}",
            confidence=0.9,
        )
        add_provenance(obs, real_world_provenance(1_700_000_000_000_000))
        assert obs.metadata["origin"] == "real_world"
        assert obs.metadata["schema_version"] == "observation-v1"
        assert obs.metadata["temporal_event_time_us"] == "1700000000000000"

    def test_trust_score_derived_from_confidence(self):
        obs = StoredObs(
            id="r", robot_id="b", timestamp=1, location_lat=0.0,
            location_lon=0.0, sensor_type="thermal", value_json="{}",
            confidence=0.8,
        )
        add_provenance(obs, simulation_provenance(1, temporal_confidence=0.5))
        # trust = device confidence * temporal confidence
        assert obs.trust_score == pytest.approx(0.4)

    def test_add_half_filled_dataclass_named_observation(self):
        # ros/adapters/base.py returns a mirrored dataclass; same helper
        # must work on it (both have .metadata dicts).
        from pyterrain_map.ros.adapters.base import StorageObservation as RosObs

        obs = RosObs(
            id="r", robot_id="b", timestamp=1, location_lat=0.0,
            location_lon=0.0, sensor_type="thermal", value_json="{}",
            confidence=0.9,
        )
        add_provenance(obs, real_world_provenance(1))
        assert obs.metadata["origin"] == "real_world"


class TestStorageFromDict:
    def test_roundtrip_dict_with_provenance(self):
        obs = StoredObs(
            id="r", robot_id="b", timestamp=1, location_lat=0.0,
            location_lon=0.0, sensor_type="thermal", value_json="{}",
            confidence=0.9,
        )
        add_provenance(obs, simulation_provenance(5))
        clone = storage_from_dict(obs.to_dict())
        assert clone.metadata == obs.metadata
        assert clone.trust_score == pytest.approx(obs.trust_score)


@pytest.mark.filterwarnings("ignore")
class TestRustModuleProvenanceKeys:
    """The compiled module accepts provenance metadata (Task 4.1 Rust side)."""

    def test_observation_accepts_metadata_kwarg(self):
        from pyterrain_map import Observation

        obs = Observation(
            robot_id="bot-1",
            timestamp=1700000000,
            lat=40.0,
            lon=-74.0,
            sensor_type="thermal",
            value_json=json.dumps({"celsius": 22.5}),
            confidence=0.9,
        )
        obs.set_metadata(
            {
                "origin": "simulation",
                "schema_version": "observation-v1",
                "temporal_event_time_us": "1700000000000000",
            }
        )
        assert obs.get_metadata()["origin"] == "simulation"
        assert obs.get_metadata()["schema_version"] == "observation-v1"

    def test_terrain_map_still_accepts_plain_observations(self):
        import time

        from pyterrain_map import GeoPoint, Observation, Region, TerrainMap

        tm = TerrainMap()
        now = int(time.time())
        obs = Observation(
            robot_id="bot-1", timestamp=now, lat=40.0, lon=-74.0,
            sensor_type="thermal", value_json="{}", confidence=0.9,
        )
        tm.push_observation(obs)
        res = tm.query(GeoPoint(lat=40.0, lon=-74.0), 10, 1_000_000)
        assert res.count >= 1
        tm.region_stats(Region(north=41, south=39, east=-73, west=-75))
