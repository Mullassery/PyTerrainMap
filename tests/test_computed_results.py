"""Results that used to be fixed values are computed from the data."""

import json
import time

import pytest

from pyterrain_map import (
    MobilityAssessment,
    Observation,
    PyGaussianCacheManager,
    PyGaussianSplatStore,
    TerrainAnalysis,
    TerrainMap,
    assess_mobility,
    fuse_observations,
    query_by_sensor,
)


def seen(robot, sensor, value, confidence=0.5, lat=52.0, at=1000):
    return Observation(
        robot_id=robot, timestamp=at, lat=lat, lon=13.0, sensor_type=sensor,
        value_json=json.dumps(value), confidence=confidence,
    )


def test_query_by_sensor_filters_by_sensor_place_and_time():
    terrain = TerrainMap()
    wanted = seen("a", "thermal", {"celsius": 20.0})
    terrain.push_batch([
        wanted, seen("a", "lidar", {"range": 1.0}), seen("a", "thermal", {"celsius": 1.0}, lat=60.0),
        seen("a", "thermal", {"celsius": 2.0}, at=5000),
    ])
    area = dict(north=53, south=51, east=14, west=12)
    found = query_by_sensor(terrain, "Thermal", **area, time_start_seconds=0, time_end_seconds=2000)
    assert [o.value for o in found.observations] == [wanted.value]
    assert found.avg_confidence == pytest.approx(0.5)
    with pytest.raises(ValueError):
        query_by_sensor(terrain, "thermal", **area, time_start_seconds=2, time_end_seconds=1)


def test_fusion_weighs_by_confidence_and_averages_headings_as_angles():
    fused = fuse_observations([
        seen("b", "thermal", {"celsius": 20.0}, 0.9), seen("a", "thermal", {"celsius": 30.0}, 0.1),
        seen("a", "movement", {"heading": 350.0}), seen("b", "movement", {"heading": 10.0}),
    ])
    assert fused["consensus_value"]["thermal"]["celsius"] == pytest.approx(21.0, abs=1e-3)
    heading = fused["consensus_value"]["movement"]["heading"]
    assert min(heading, 360 - heading) < 1e-3
    assert fused["contributing_robots"] == ["a", "b"]


def test_unknown_robot_type_is_an_error():
    analysis = TerrainAnalysis(52.0, 13.0)
    assert isinstance(assess_mobility(analysis, "wheeled"), MobilityAssessment)
    with pytest.raises(ValueError, match="rover"):
        assess_mobility(analysis, "rover")


def test_cache_regions_count_only_their_own_area():
    store = PyGaussianSplatStore()
    store.insert_splat(52.0, 13.0, 0.0, "bot_1", 0.9, "Road")
    store.insert_splat(53.0, 13.0, 0.0, "bot_2", 0.9, "Road")
    cache = PyGaussianCacheManager()
    cache.define_region("south", north=52.5, south=51.5, east=14, west=12)
    assert cache.get_summary("south", store)["splat_count"] == "1"
    assert cache.get_facts("south", store)["contributing_bots"] == ["bot_1"]
    assert cache.get_summary("everything", store)["splat_count"] == "2"
    with pytest.raises(ValueError):
        cache.define_region("upside down", north=1, south=2, east=1, west=0)
