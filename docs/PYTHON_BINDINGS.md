# PyTerrainMap Python Bindings

Native Python package exposing PyTerrainMap Rust core via PyO3.

## Installation

### From PyPI
```bash
pip install pyterrainmap
```

### From Source (Development)
```bash
# Clone repository
git clone ../pyterrainMap
cd PyTerrainMap

# Build Python wheel
maturin develop

# Or with pip
pip install -e .
```

## Quick start

```python
import json, time
from pyterrain_map import GeoPoint, Observation, TerrainMap, fuse_observations, query_by_sensor

terrain = TerrainMap()
now = int(time.time())
for robot, celsius in (("robot-1", 22.0), ("robot-2", 24.0)):
    terrain.push_observation(Observation(
        robot_id=robot, timestamp=now, lat=40.7128, lon=-74.0060, sensor_type="thermal",
        value_json=json.dumps({"celsius": celsius}), confidence=0.9,
    ))

nearby = terrain.query(GeoPoint(40.7128, -74.0060), region_radius_km=1.0, time_window_seconds=3600)
thermal = query_by_sensor(terrain, "thermal", north=41, south=40, east=-73, west=-75,
                          time_start_seconds=now - 60, time_end_seconds=now + 1)
fused = fuse_observations(thermal.observations)
print(nearby.count, fused["consensus_value"], fused["contributing_robots"])
```

Timestamps are in seconds. `consensus_value` holds the mean of every number the observations
carry, weighted by confidence, per sensor type.

## Terrain and mobility

These look up ground height on the internet (Open-Meteo) and raise an error without it:

```python
from pyterrain_map import analyze_terrain, assess_mobility

analysis = analyze_terrain(40.7128, -74.0060, radius_km=1.0)
print(analysis.summary, analysis.max_slope_degrees)
for risk in analysis.risks:
    print(risk.severity_label(), risk.description)

mobility = assess_mobility(analysis, "wheeled")  # or drone, quadruped, humanoid
print(mobility.traversable, mobility.difficulty_label(), mobility.recommended_speed_ms)
```

Only the slope is measured. The speeds and slope limits per robot type are built-in
assumptions, not measurements of your robot. Weather and soil are not looked up.

## With the other packages of the stack

PyTerrainMap reads the files of PyRoboFrames and PyRoboVision, and writes one for PyRoboStudio.
None of them needs to be installed; reading datasets needs `pip install pyarrow`.

```python
from pyterrain_map import (
    TerrainMap, export_regions, observations_from_dataset, observations_from_tracks,
)

terrain = TerrainMap()
origin = (52.0, 13.0)  # where the recording's world origin is, unless it has GPS
terrain.push_batch(observations_from_dataset("datasets/run-42", origin=origin))
terrain.push_batch(observations_from_tracks("tracks.json", "datasets/run-42", origin=origin))
export_regions(terrain, "regions.json")
```

- `observations_from_dataset` gives `movement` observations: where the robot was, its speed and heading.
- `observations_from_tracks` gives `camera` observations. They are placed at the robot, because a
  box in an image does not say how far away the object is.
- `export_regions` writes confidence, age and conflicts per H3 cell. Open it with
  `pyrobostudio-sidecar --terrain regions.json`.
- `pyterrain_map.syncfleet.SyncFleetBridge` sends observations to a SyncFleet node. Reading the
  same file twice gives the same entries, not new ones.

## Reference

Every class and function has type hints in `py.pyi`, and `help()` shows its description.

## Development

### Building from Source

```bash
# Install Rust
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# Install maturin for building Python wheels
pip install maturin

# Build development wheel
maturin develop

# Run tests
python -m pytest tests/
```

### Running Python Tests
```bash
# Install test dependencies
pip install pytest

# Run all tests
pytest

# Run specific test module
pytest tests/test_terrain_map_core.py

# Run with verbose output
pytest -v
```

## Troubleshooting

### Import Error: "module 'pyterrain_map' not found"
```bash
# Reinstall development mode
pip uninstall PyTerrainMap
maturin develop
```

## License

Apache License 2.0 - See LICENSE file

## Support

- **CLI**: Use `pytm --help` for command reference
- **API Docs**: See docstrings (e.g., `help(TerrainMap.query)`)
- **Examples**: Check `examples/` directory
- **Issues**: Report at ../pyterrainMap/issues
