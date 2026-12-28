"""Read what PyRoboFrames and PyRoboVision write, and write what PyRoboStudio reads.

The packages share files, not code: nothing here imports another of them.

    dataset folder (PyRoboFrames)  -> observations_from_dataset -> TerrainMap
    tracks.json (PyRoboVision)     -> observations_from_tracks  -> TerrainMap
    TerrainMap -> export_regions   -> regions.json (PyRoboStudio)

Observation timestamps are in seconds, as ``TerrainMap.query`` expects. The exact time is kept
in the ``temporal_event_time_us`` metadata.
"""

import json
import math
import time
from bisect import bisect_left
from pathlib import Path
from typing import Any, Dict, Iterable, List, NamedTuple, Optional, Tuple, Union

from . import pyterrain_map as _core
from .ros.adapters.base import TemporalProvenance, add_provenance_v1

REGIONS_SCHEMA = "terrain-regions-v1"
_M_PER_DEG = math.pi * 6_371_000.0 / 180.0

LatLon = Tuple[float, float]
PathLike = Union[str, Path]


class _Pose(NamedTuple):
    time_ns: int
    lat: float
    lon: float
    elevation_m: Optional[float]
    velocity: Optional[Tuple[float, float]]  # metres per second east, north


class _Dataset(NamedTuple):
    robot_id: str
    provenance: Optional[Dict[str, Any]]
    poses: List[_Pose]


def _finite(values: Any, count: int) -> bool:
    return (
        values is not None
        and len(values) >= count
        and all(v is not None and math.isfinite(v) for v in values[:count])
    )


def _read_dataset(path: PathLike, origin: Optional[LatLon], robot_id: Optional[str]) -> _Dataset:
    try:
        import pyarrow.parquet as pq
    except ImportError as e:
        raise ImportError(
            "reading a PyRoboFrames dataset needs pyarrow: pip install pyarrow"
        ) from e

    root = Path(path)
    info_path = root / "meta" / "info.json"
    if not info_path.exists():
        raise FileNotFoundError(f"{root} is not a LeRobot dataset: it has no meta/info.json")
    info = json.loads(info_path.read_text())
    clock = info.get("recording_clock")
    features = info.get("features", {})
    if clock is None or "observation.timestamp_ns" not in features:
        raise ValueError(
            f"{root} does not say when it was recorded: expected a dataset that PyRoboFrames "
            "converted from a roboreco recording"
        )
    anchor_ns = int(clock["epoch_anchor_ns"])
    gps = next((name for name in sorted(features) if name.startswith("observation.gps.")), None)
    if gps is None and origin is None:
        raise ValueError(
            f"{root} has no GPS, so its positions are metres from the world origin: pass "
            "origin=(latitude, longitude) to say where that is"
        )

    columns = ["observation.timestamp_ns"]
    columns += [c for c in ("observation.state", gps) if c is not None and c in features]
    poses: List[_Pose] = []
    for file in sorted((root / "data").glob("chunk-*/file-*.parquet")):
        for row in pq.read_table(file, columns=columns).to_pylist():
            stamp = row["observation.timestamp_ns"]
            stamp = stamp[0] if isinstance(stamp, list) else stamp
            state = row.get("observation.state")
            velocity = None
            if _finite(state, 9):  # x y z, quaternion x y z w, velocity x y z
                velocity = (float(state[7]), float(state[8]))
            fix = row[gps] if gps else None
            if _finite(fix, 2):
                lat, lon = float(fix[0]), float(fix[1])
                elevation = float(fix[2]) if _finite(fix, 3) else None
            elif origin is not None and _finite(state, 3):
                # The world frame is taken as x east, y north
                lat = origin[0] + state[1] / _M_PER_DEG
                lon = origin[1] + state[0] / (_M_PER_DEG * math.cos(math.radians(origin[0])))
                elevation = float(state[2])
            else:
                continue
            poses.append(_Pose(anchor_ns + int(stamp), lat, lon, elevation, velocity))
    poses.sort(key=lambda pose: pose.time_ns)

    provenance = info.get("dataset_provenance_sync")
    # PyRoboFrames writes "sim:<robot>" for a robot of the simulator
    recorded = str(info.get("robot_type") or root.name).removeprefix("sim:")
    return _Dataset(robot_id or recorded, provenance, poses)


def _observation(
    dataset: _Dataset,
    pose: _Pose,
    time_ns: int,
    sensor_type: str,
    value: Dict[str, Any],
    confidence: float,
    metadata: Dict[str, str],
):
    origin = (dataset.provenance or {}).get("data_origin") or "unknown"
    stamps = TemporalProvenance(
        event_time_us=time_ns // 1000,
        clock_source="recording",
        origin=str(origin),
        # The recording carries one clock for all its data
        sync_confidence=1.0,
        temporal_confidence=1.0,
    ).to_metadata()
    # The time of reading would make the same file look like new observations to SyncFleet
    del stamps["temporal_ingestion_time_us"]
    if pose.elevation_m is not None:
        stamps["elevation_m"] = f"{pose.elevation_m:.3f}"
    obs = _core.PyObservation(
        robot_id=dataset.robot_id,
        timestamp=time_ns // 1_000_000_000,
        lat=pose.lat,
        lon=pose.lon,
        sensor_type=sensor_type,
        value_json=json.dumps(value),
        confidence=confidence,
        metadata={**stamps, **metadata},
    )
    if (dataset.provenance or {}).get("schema_version") == "provenance-v1":
        add_provenance_v1(obs, dataset.provenance)
    return obs


def observations_from_dataset(
    dataset: PathLike,
    *,
    origin: Optional[LatLon] = None,
    robot_id: Optional[str] = None,
    every_s: float = 1.0,
    confidence: float = 1.0,
) -> list:
    """Where the robot of a PyRoboFrames dataset went, as ``movement`` observations.

    Args:
        dataset: folder PyRoboFrames converted from a roboreco recording.
        origin: latitude and longitude of the recording's world origin, used when the dataset
            has no GPS. The world's x is taken to point east and its y north.
        robot_id: name for the robot. Default: the robot named in the dataset, or its folder name.
        every_s: at most one observation per this many seconds.
        confidence: how much you trust the positions, from 0 to 1.
    """
    source = _read_dataset(dataset, origin, robot_id)
    out: list = []
    next_ns: Optional[int] = None
    for pose in source.poses:
        if pose.velocity is None or (next_ns is not None and pose.time_ns < next_ns):
            continue
        next_ns = pose.time_ns + int(every_s * 1e9)
        east, north = pose.velocity
        value = {
            "velocity": math.hypot(east, north),
            "heading": math.degrees(math.atan2(east, north)) % 360.0,
        }
        out.append(_observation(source, pose, pose.time_ns, "movement", value, confidence, {}))
    return out


def observations_from_tracks(
    tracks: PathLike,
    dataset: PathLike,
    *,
    class_names: Optional[Dict[int, str]] = None,
    origin: Optional[LatLon] = None,
    robot_id: Optional[str] = None,
    max_gap_s: float = 0.5,
) -> list:
    """What a PyRoboVision tracks export saw, as ``camera`` observations.

    ``dataset`` is the PyRoboFrames dataset of the same recording: it says where the robot was.
    An observation is placed at the robot, not at the objects, since a box in an image does not
    say how far away they are; its metadata says ``location_of: robot``. Frames without
    confirmed tracks, and frames more than ``max_gap_s`` from a known position, are left out.
    """
    export = json.loads(Path(tracks).read_text())
    if export.get("schema_version") != "1" or "frames" not in export:
        raise ValueError(f"{tracks} is not a PyRoboVision tracks export with schema version 1")
    source = _read_dataset(dataset, origin, robot_id)
    times = [pose.time_ns for pose in source.poses]
    names = class_names or {}
    out: list = []
    for frame in export["frames"]:
        seen = [t for t in frame["tracks"] if t["is_confirmed"] and t["time_since_update"] == 0]
        stamp = frame.get("timestampNs")
        if not seen or stamp is None or not times:
            continue
        at = bisect_left(times, stamp)
        near = min(source.poses[max(at - 1, 0) : at + 1], key=lambda p: abs(p.time_ns - stamp))
        if abs(near.time_ns - stamp) > max_gap_s * 1e9:
            continue
        detections = []
        for track in seen:
            x1, y1, x2, y2 = track["bbox"]
            detections.append(
                {
                    "class_label": names.get(track["class_id"], f"class_{track['class_id']}"),
                    "confidence": track["confidence"],
                    "bbox": [x1, y1, x2 - x1, y2 - y1],
                }
            )
        confidence = sum(d["confidence"] for d in detections) / len(detections)
        metadata = {
            "location_of": "robot",
            "clip_id": str(export.get("clip_id", "")),
            "track_ids": ",".join(str(t["track_id"]) for t in seen),
        }
        value = {"detections": detections}
        out.append(_observation(source, near, stamp, "camera", value, confidence, metadata))
    return out


def _quantities(value: Any, path: str = "") -> Iterable[Tuple[str, float]]:
    if isinstance(value, bool):
        return
    if isinstance(value, (int, float)):
        yield path, float(value)
    elif isinstance(value, dict):
        for key, item in value.items():
            yield from _quantities(item, f"{path}.{key}")


def _time_ns(obs: Any) -> int:
    exact = obs.get_metadata().get("temporal_event_time_us")
    return int(exact) * 1000 if exact else obs.timestamp * 1_000_000_000


def _robots_disagree(observations: list, threshold: float) -> bool:
    by_quantity: Dict[Tuple[str, str], Dict[str, List[float]]] = {}
    for obs in observations:
        # Where robots went and what cameras saw are not properties of the ground
        if obs.sensor_type.lower() in ("movement", "camera"):
            continue
        for path, number in _quantities(json.loads(obs.value)):
            robots = by_quantity.setdefault((obs.sensor_type, path), {})
            robots.setdefault(obs.robot_id, []).append(number)
    for robots in by_quantity.values():
        means = [sum(values) / len(values) for values in robots.values()]
        low, high = min(means), max(means)
        if high - low > threshold * max(abs(low), abs(high)):
            return True
    return False


def export_regions(
    terrain: Any,
    path: PathLike,
    *,
    resolution: int = 12,
    as_of_ns: Optional[int] = None,
    conflict_threshold: float = 0.2,
) -> Dict[str, Any]:
    """Write a TerrainMap's observations per H3 cell, for PyRoboStudio's terrain panel.

    Each region has the mean confidence of its observations, the age of the newest one and the
    robot that made it. ``conflict`` means two robots measured the same quantity there and
    their means differ by more than ``conflict_threshold`` of the larger one.

    Args:
        resolution: H3 resolution, 0 to 15. 12 gives cells about 10 m across.
        as_of_ns: the time ages are counted from. Default: now.
    """
    now_ns = time.time_ns() if as_of_ns is None else as_of_ns
    cells: Dict[str, Tuple[LatLon, list]] = {}
    origins = set()
    for obs in terrain.observations():
        cell, center = _core.h3_cell(obs.location.lat, obs.location.lon, resolution)
        cells.setdefault(cell, (center, []))[1].append(obs)
        origins.add(obs.get_metadata().get("origin", "unknown"))
    regions = []
    for cell, (center, observations) in sorted(cells.items()):
        newest = max(observations, key=_time_ns)
        regions.append(
            {
                "cellId": cell,
                "confidence": round(sum(o.confidence for o in observations) / len(observations), 4),
                "ageNs": max(0, now_ns - _time_ns(newest)),
                "sourceRobot": newest.robot_id,
                "conflict": _robots_disagree(observations, conflict_threshold),
                "centroid": [round(center[1], 7), round(center[0], 7)],
                "observationCount": len(observations),
            }
        )
    export = {
        "schema_version": REGIONS_SCHEMA,
        "resolution": resolution,
        "as_of_ns": now_ns,
        "data_origins": sorted(origins),
        "regions": regions,
    }
    Path(path).write_text(json.dumps(export))
    return export
