"""Task 4.2: detect_changes() wired to the real change-detection engine.

The Phase-0 audit flagged `pyterrain_map.detect_changes` as a stub that
always returned zeros. It now runs against a live TerrainMap's
observations: region+time filtered, split into baseline / current
sub-windows, per ~100 m grid cell value deltas.
"""

import json
import time

import pytest
from pyterrain_map import GeoPoint, Observation, TerrainMap, detect_changes


def _now() -> int:
    return int(time.time())


def _push(tm, robot, lat, lon, ts, celsius, sensor_type="thermal"):
    tm.push_observation(
        Observation(
            robot_id=robot,
            timestamp=ts,
            lat=lat,
            lon=lon,
            sensor_type=sensor_type,
            value_json=json.dumps({"celsius": celsius}),
            confidence=0.95,
        )
    )


class TestDetectChangesWired:
    def test_identical_windows_show_zero_changes(self):
        tm = TerrainMap()
        now = _now()
        lat, lon = 47.60, -122.33
        _push(tm, "bot-1", lat, lon, now - 60, 20.0)
        _push(tm, "bot-1", lat, lon, now - 10, 20.0)
        result = detect_changes(tm, lat + 0.01, lat - 0.01, lon + 0.01, lon - 0.01,
                                now - 120, now, )
        assert result["changes_detected"] == 0
        assert result["max_change_magnitude"] == 0.0
        assert result["change_rate_per_day"] == 0.0

    def test_value_change_is_detected(self):
        tm = TerrainMap()
        now = _now()
        lat, lon = 37.77, -122.42
        _push(tm, "bot-1", lat, lon, now - 90, 20.0)
        _push(tm, "bot-1", lat, lon, now - 10, 35.0)  # 15 C rise in same cell
        result = detect_changes(tm, lat + 0.01, lat - 0.01, lon + 0.01, lon - 0.01,
                                now - 120, now)
        assert result["changes_detected"] == 1
        assert result["max_change_magnitude"] == pytest.approx(15.0, abs=0.51)
        span_days = 120.0 / 86400.0
        expected_rate = 15.0 / max(span_days, 1e-9)
        assert result["change_rate_per_day"] == pytest.approx(expected_rate, rel=0.35)

    def test_out_of_region_observations_ignored(self):
        tm = TerrainMap()
        now = _now()
        _push(tm, "bot-1", 37.77, -122.42, now - 60, 20.0)
        _push(tm, "bot-1", 47.60, -122.33, now - 10, 35.0)
        result = detect_changes(tm, 37.78, 37.76, -122.41, -122.43, now - 120, now)
        # second observation is outside the queried region
        assert result["changes_detected"] == 0

    def test_empty_region_returns_zero_summary(self):
        tm = TerrainMap()
        now = _now()
        result = detect_changes(tm, 0.01, -0.01, 0.01, -0.01, now - 120, now)
        assert result["changes_detected"] == 0
        assert "time_range_seconds" in result
        assert "region" in result
