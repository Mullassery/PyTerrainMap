"""PyRoboFrames datasets and PyRoboVision tracks in, PyRoboStudio regions out."""

import json

import pytest

from pyterrain_map import (
    Observation,
    TerrainMap,
    export_regions,
    h3_cell,
    observations_from_dataset,
    observations_from_tracks,
)
from pyterrain_map.syncfleet import observation_entity_id

pa = pytest.importorskip("pyarrow")
pq = pytest.importorskip("pyarrow.parquet")

ANCHOR_NS = 1_767_225_600_000_000_000
STEP_NS = 500_000_000
PROVENANCE = {
    "schema_version": "provenance-v1",
    "scenario_id": "yard",
    "seed": 3,
    "data_origin": "simulation",
    "producer": {"repo": "pyrobosimulator", "version": "0.13.0"},
}


def write_dataset(root, gps=None, clock=True):
    """Ten rows, two per second, driving east at 2 m/s from the world origin."""
    rows = {
        "observation.timestamp_ns": [[i * STEP_NS] for i in range(10)],
        "observation.state": [[i * 1.0, 0.0, 0.3, 0, 0, 0, 1, 2.0, 0.0, 0.0] for i in range(10)],
    }
    if gps:
        rows["observation.gps.main"] = gps
    (root / "data" / "chunk-000").mkdir(parents=True)
    (root / "meta").mkdir()
    pq.write_table(pa.table(rows), root / "data" / "chunk-000" / "file-000.parquet")
    info = {
        "robot_type": "sim:robot_1",
        "features": {name: {} for name in rows},
        "dataset_provenance_sync": PROVENANCE,
    }
    if clock:
        info["recording_clock"] = {"epoch_anchor_ns": ANCHOR_NS}
    (root / "meta" / "info.json").write_text(json.dumps(info))
    return root


def test_dataset_becomes_a_path_on_the_map(tmp_path):
    found = observations_from_dataset(write_dataset(tmp_path / "ds"), origin=(52.0, 13.0))
    assert len(found) == 5  # one per second
    assert {o.robot_id for o in found} == {"robot_1"}
    assert [o.timestamp for o in found] == [ANCHOR_NS // 10**9 + i for i in range(5)]
    assert json.loads(found[0].value) == {"velocity": 2.0, "heading": 90.0}
    assert (found[0].location.lat, found[0].location.lon) == (52.0, 13.0)
    assert found[-1].location.distance_m(found[0].location) == pytest.approx(8.0, rel=0.01)
    again = observations_from_dataset(tmp_path / "ds", origin=(52.0, 13.0))
    assert [*map(observation_entity_id, again)] == [*map(observation_entity_id, found)]
    metadata = found[0].get_metadata()
    assert metadata["origin"] == "simulation"
    assert json.loads(metadata["provenance"])["scenario_id"] == "yard"


def test_gps_wins_over_the_origin(tmp_path):
    gps = [[48.0, 11.0 + i / 1e5, 500.0, 1, 5] for i in range(10)]
    gps[0] = [float("nan")] * 5  # no fix yet
    found = observations_from_dataset(write_dataset(tmp_path / "ds", gps), every_s=0)
    assert len(found) == 9
    assert found[0].location.lat == 48.0
    assert found[0].get_metadata()["elevation_m"] == "500.000"


def test_positions_are_never_guessed(tmp_path):
    with pytest.raises(ValueError, match="origin="):
        observations_from_dataset(write_dataset(tmp_path / "a"))
    with pytest.raises(ValueError, match="when it was recorded"):
        observations_from_dataset(write_dataset(tmp_path / "b", clock=False), origin=(0, 0))
    with pytest.raises(FileNotFoundError):
        observations_from_dataset(tmp_path / "nothing", origin=(0, 0))


def track(track_id, confirmed=True, lost=0):
    return {
        "track_id": track_id, "bbox": [10, 20, 30, 60], "class_id": 1, "confidence": 0.8,
        "time_since_update": lost, "hit_streak": 3, "is_confirmed": confirmed,
    }


def test_tracks_are_placed_at_the_robot(tmp_path):
    ds = write_dataset(tmp_path / "ds")
    frames = [
        {"frame": 0, "timestampNs": ANCHOR_NS + 4 * STEP_NS, "tracks": [track(1), track(2, lost=2)]},
        {"frame": 1, "timestampNs": ANCHOR_NS + 5 * STEP_NS, "tracks": [track(3, confirmed=False)]},
        {"frame": 2, "timestampNs": ANCHOR_NS + 60 * 10**9, "tracks": [track(1)]},
    ]
    tracks = tmp_path / "tracks.json"
    tracks.write_text(json.dumps({"schema_version": "1", "clip_id": "c", "frames": frames}))
    (seen,) = observations_from_tracks(tracks, ds, class_names={1: "pallet"}, origin=(52.0, 13.0))
    assert json.loads(seen.value)["detections"] == [
        {"class_label": "pallet", "confidence": 0.8, "bbox": [10, 20, 20, 40]}
    ]
    assert seen.confidence == pytest.approx(0.8)
    path = observations_from_dataset(ds, origin=(52.0, 13.0), every_s=0)
    assert seen.location.lon == path[4].location.lon
    assert seen.get_metadata()["location_of"] == "robot"
    tracks.write_text(json.dumps({"schema_version": "9", "frames": []}))
    with pytest.raises(ValueError):
        observations_from_tracks(tracks, ds, origin=(52.0, 13.0))


def measured(robot, celsius, at=1000, lat=52.0, confidence=0.8):
    return Observation(
        robot_id=robot, timestamp=at, lat=lat, lon=13.0, sensor_type="thermal",
        value_json=json.dumps({"celsius": celsius}), confidence=confidence,
    )


def test_regions(tmp_path):
    terrain = TerrainMap()
    terrain.push_batch([
        measured("a", 20.0, at=1000), measured("b", 40.0, at=1010, confidence=0.6),
        measured("a", 20.0, lat=52.1), measured("b", 21.0, lat=52.1),
        measured("a", 20.0, lat=52.2), measured("a", 40.0, lat=52.2),
    ])
    out = tmp_path / "regions.json"
    export = export_regions(terrain, out, as_of_ns=1_020 * 10**9)
    assert json.loads(out.read_text()) == export
    assert export["schema_version"] == "terrain-regions-v1"
    regions = {r["cellId"]: r for r in export["regions"]}
    assert len(regions) == 3
    first = regions[h3_cell(52.0, 13.0, 12)[0]]
    assert first["conflict"] is True
    assert first["confidence"] == pytest.approx(0.7)
    assert first["ageNs"] == 10 * 10**9
    assert first["sourceRobot"] == "b"
    assert first["centroid"] == pytest.approx([13.0, 52.0], abs=2e-4)
    # close values, and one robot changing its mind, are not conflicts between robots
    assert regions[h3_cell(52.1, 13.0, 12)[0]]["conflict"] is False
    assert regions[h3_cell(52.2, 13.0, 12)[0]]["conflict"] is False


def test_h3_cell_rejects_what_is_not_on_earth():
    with pytest.raises(ValueError):
        h3_cell(float("nan"), 0.0, 12)
    with pytest.raises(ValueError):
        h3_cell(52.0, 13.0, 16)
