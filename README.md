# PyTerrainMap

Spatial intelligence platform for multi-robot terrain mapping — an append-only, H3-indexed observation store with temporal decay, a real HTTP/HTTPS API server, and terrain-intelligence helpers, built on a Rust core with PyO3 bindings.

<!-- badges:start -->
[![PyPI Version](https://img.shields.io/pypi/v/PyTerrainMap?logo=pypi&logoColor=white)](https://pypi.org/project/PyTerrainMap/)
[![PyPI Downloads](https://img.shields.io/pypi/dm/PyTerrainMap?label=downloads%2Fmonth&logo=pypi&logoColor=white)](https://pypistats.org/packages/pyterrainmap)
[![Python Versions](https://img.shields.io/pypi/pyversions/PyTerrainMap?logo=python&logoColor=white)](https://pypi.org/project/PyTerrainMap/)
[![License](https://img.shields.io/github/license/Mullassery/PyTerrainMap)](https://github.com/Mullassery/PyTerrainMap/blob/main/LICENSE)

[![CI](https://github.com/Mullassery/PyTerrainMap/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/Mullassery/PyTerrainMap/actions/workflows/ci.yml)

[![GitHub Stars](https://img.shields.io/github/stars/Mullassery/PyTerrainMap?style=social)](https://github.com/Mullassery/PyTerrainMap/stargazers)
[![GitHub Forks](https://img.shields.io/github/forks/Mullassery/PyTerrainMap?style=social)](https://github.com/Mullassery/PyTerrainMap/forks)
[![Last Commit](https://img.shields.io/github/last-commit/Mullassery/PyTerrainMap)](https://github.com/Mullassery/PyTerrainMap/commits/main)
[![Open Issues](https://img.shields.io/github/issues/Mullassery/PyTerrainMap)](https://github.com/Mullassery/PyTerrainMap/issues)
<!-- badges:end -->

## What it is

PyTerrainMap is an append-only observation store for multi-robot terrain data (`TerrainMap`), indexed spatially on an H3 hexagonal grid and temporally with confidence that decays with age. It exposes spatial + temporal querying, a real HTTP/HTTPS server you can start from Python (`start_server(...)`), and terrain-intelligence helpers (`analyze_terrain()`, `assess_mobility()`, `is_accessible()`, `explain_field()`). The core is Rust; the Python bindings are built with PyO3/maturin. Observations can be added and queried but never deleted or overwritten through the normal API.

## Features

- **Append-only, H3-indexed store** — observations keyed by `(H3Cell, ElevationBucket)` with exponential/linear confidence decay.
- **Real HTTP/HTTPS API server** — `pyterrain_map.start_server(host, port, tls=...)`; tested end-to-end in Rust and Python (including a TLS handshake). Endpoints include `GET /health`, `GET /stats`, `POST /observations`, `POST /query/spatial`, plus the four typed routes `GET /observations/:id`, `GET /observations/list`, `POST /query/temporal`, `POST /query/spatial-temporal` (ECOSYSTEM Phase 4).
- **Terrain intelligence** — `analyze_terrain()` queries real elevation (Open-Meteo / Copernicus DEM GLO-90) at the center and four cardinal points and derives a real measured slope; `assess_mobility()` scales difficulty, speed, and traversability per robot type (drone / wheeled / quadruped / humanoid).
- **Traversability knowledge graph** — implemented and tested.
- **3D reconstruction and elevation lookup** — SLAM keyframe/loop-closure tracking, real multi-view photogrammetry geometry, Cesium 3D Tiles export, and local SRTM tile lookup are reachable from Python through the allowlisted `run_op()` / `ops()` JSON bridge (see [Advanced operations](docs/ADVANCED_OPS.md)).
- **Gaussian-splatting probabilistic mapping** — fusion and storage work; frontier scoring and semantic classification are partial.
- **Persistent storage** — PostgreSQL is real end-to-end from Python (`TerrainMap.with_postgres(...)`, `push_observation`/`push_batch` write-through, `restore_from_backend()`).
- **ROS 2 sensor bridge** — duck-typed LaserScan/PointCloud2, odometry, IMU, NavSatFix, RGB, and thermal adapters without importing `rclpy`/`rospy`.
- **CLI** — `pytm` (`setup`, `configure`, `version`, `query`) and `pytm-setup`.

## Who it's for / Use cases

- **Fusing terrain observations from multiple robots** into one spatially and temporally queryable index with age-decayed confidence.
- **Standing up an HTTP API over the store** for other services to query without building a server layer.
- **Robot-specific mobility assessment** — decide whether a drone/wheeled/quadruped/humanoid platform can traverse an area, from real slope data.
- **3D Tiles export** for SLAM/photogrammetry output.
- **Persistence from Python** — write-through and restore-on-startup against PostgreSQL.

## What it is not

- **Not a full camera-to-map SLAM pipeline.** Photogrammetry requires caller-supplied 2D keypoint detections (imaging is deliberately Python-side); `slam.track` maintains a keyframe pose graph rather than running visual odometry from raw images. Both are exposed through the `run_op()` JSON bridge with those limits documented.
- **Not fully offline.** `analyze_terrain()` makes a real network call to a public elevation API and raises an error (rather than fabricating data) if it cannot reach it.
- **Not all storage backends are live.** SQLite and BigQuery are config/schema types with no live connection; only PostgreSQL is real end-to-end.
- **Gaussian-splatting mapping is partially implemented** — frontier "strategic value" scoring and semantic terrain classification are placeholder, and splat temporal decay is a no-op.
- **Not a hosted service** and not ML-based object classification.

## Project status

Alpha (Development Status 3), version **2.1.0**. The append-only store, H3/temporal indexing, HTTP/HTTPS server, PostgreSQL persistence, and terrain-slope intelligence are implemented and tested. The Rust core is now **`cargo clippy --release -- -D warnings` clean (0 warnings)** and the Rust lib suite passes (**863 passed, 2 ignored**) with `PYO3_PYTHON=<python3.10+> cargo test --release --no-default-features --features database --lib`; the remaining dead-code fields have been wired into real behavior (temporal decay application, cache update policy, scheduler temporal-correction queue, fleet conflict resolution, predictive-caching learning rates, Postgres table name, federated query accessors). From 2.1.0, PyPI has wheels for macOS (Apple Silicon and Intel), Linux (x86_64 and aarch64) and Windows (x86_64); 1.11.0 and earlier have macOS arm64 only. Other platforms build from the source distribution with a Rust toolchain. See [docs/DATA_INTEGRITY.md](docs/DATA_INTEGRITY.md) and `docs/` for details.

## What is tested

**Well**: automated tests run the real code, including failures, against the real database or service it needs. **Partly**: only some paths are tested, or a local stand-in replaces the outside service. **No**: no automated test runs it. Try anything not marked **Well** with your own setup before you rely on it.

| Area | Tested | How | Not tested |
|---|---|---|---|
| Storing observations, search, fading | **Well** | 866 Rust tests, and Python tests | Very large maps |
| PyRoboFrames and PyRoboVision files in, PyRoboStudio file out | **Well** | Python tests, and real files from each package in the stack's hand-off check | A recording from a real robot |
| HTTP and HTTPS server | **Well** | Real requests | Many robots at once |
| ROS 2 sensors | **Partly** | Messages made by the tests | A real robot |
| Terrain height and weather | **Partly** | The calculations only | The live services: that test is always skipped |
| SyncFleet | **Partly** | The hand-off check writes to a real node | Several robots syncing |
| StatGuardian | **Partly** | A small part of the code | Not connected: call it yourself |
| PostgreSQL | **No** | One test, which is always skipped | Saving and reading back |
| S3, Google and Azure storage | **No** | No test | No known gap |

Last checked: 2026-12-30.

## Installation

```bash
pip install pyterrainmap

# or with uv
uv pip install pyterrainmap

python -c "import pyterrain_map; print(pyterrain_map.__version__)"
```

Requires Python 3.10+. From 2.1.0, `pip` installs a prebuilt wheel on macOS (Apple Silicon and Intel), Linux (x86_64 and aarch64) and Windows (x86_64). On other platforms build from source:

```bash
git clone ../PyTerrainMap
cd PyTerrainMap
pip install maturin
maturin develop --release
```

## Quick start

```python
import json, time
from pyterrain_map import TerrainMap, Observation, GeoPoint, analyze_terrain, assess_mobility

terrain = TerrainMap()  # in-memory, append-only

terrain.push_observation(Observation(
    robot_id="robot-1", timestamp=int(time.time()),
    lat=40.7128, lon=-74.0060, sensor_type="thermal",
    value_json=json.dumps({"celsius": 22.5}), confidence=0.95,
))

result = terrain.query(GeoPoint(40.7128, -74.0060), region_radius_km=1.0, time_window_seconds=3600)
print(f"Found {result.count} observations, avg confidence {result.avg_confidence:.1%}")

terrain_info = analyze_terrain(40.7128, -74.0060, radius_km=1.0)
for robot_type in ("drone", "wheeled", "quadruped", "humanoid"):
    mobility = assess_mobility(terrain_info, robot_type)
    print(robot_type, mobility.traversable, mobility.difficulty_label())
```

## Grid-map JSON export

Aggregate observations into a lightweight elevation/confidence grid JSON:

```python
from pyterrain_map.gridmap import write_grid_map

write_grid_map(observations, "terrain-grid.json", cell_size_m=10)
```

Cells carry `x`, `y`, mean `elevation_m`, `confidence` and observation count.
This is a documented JSON interchange for custom viewers; it is not the ROS
`grid_map` binary/message format and does not claim OctoMap compatibility.

## Usage

Start the API server (plain HTTP in-process; `tls=True` uses a self-signed dev certificate):

```python
from pyterrain_map import start_server

handle = start_server(host="127.0.0.1", port=8080)
# GET /health, GET /stats, POST /observations, POST /query/spatial ...
handle.stop()
```

```bash
curl -X POST http://127.0.0.1:8080/observations \
  -H "Content-Type: application/json" \
  -d '{"robot_id":"robot-1","timestamp":1700000000000000,"latitude":40.7128,"longitude":-74.0060,"sensor_type":"thermal","sensor_value":{"celsius":22.5},"confidence":0.9,"metadata":{}}'

curl http://127.0.0.1:8080/stats
```

```bash
pytm setup                       # interactive configuration wizard
pytm query --lat 40.1 --lon -74.5 --radius-km 0.5 --json
```

PostgreSQL persistence from Python:

```python
terrain = TerrainMap.with_postgres("postgres://user:pass@localhost/terrain", pool_size=5)
terrain.restore_from_backend()
```

## Observation provenance + change detection (ECOSYSTEM Phase 4)

Every observation can carry full provenance in its metadata map
(`origin` = `simulation`|`real_world`, `schema_version` = `observation-v1`,
`temporal_*` keys mirroring the Rust-core `TemporalMetadata`). The Python
ROS bridge stamps it automatically (`pyterrain_map.ros.adapters.base`:
`real_world_provenance` / `simulation_provenance` / `add_provenance`), and
Postgres rows gain a `metadata JSONB` column plus a derived
`trust_score` (device confidence x temporal confidence):

```python
from pyterrain_map.ros.adapters.base import add_provenance, simulation_provenance

add_provenance(obs, simulation_provenance(event_time_us))  # stamps origin/schema_version/temporal_*
```

`detect_changes()` now runs against a live `TerrainMap` instead of the
old stub-zero behavior: region+time filtered observations are split into
baseline/current sub-windows and compared per ~111 m grid cell.

```python
result = detect_changes(terrain, north, south, east, west, t_start, t_end)
result["changes_detected"], result["max_change_magnitude"], result["change_rate_per_day"]
```

## Documentation

- [Documentation index](docs/DOCUMENTATION_INDEX.md) — start here
- [StatGuardian integration](docs/STATGUARDIAN_INTEGRATION.md) — real HTTP client vs local heuristics
- [SyncFleet integration](docs/SYNCFLEET_INTEGRATION.md) — operation-capture bridge
- [Advanced operations](docs/ADVANCED_OPS.md) — `run_op()` / `ops()` for photogrammetry, SLAM tracking, Cesium 3D Tiles, and SRTM
- [Installation](docs/INSTALLATION.md) — setup and configuration
- [Project status](docs/STATUS.md) — verified capabilities and gaps
- [Comparison](docs/COMPARISON.md) — H3, grid_map, PostGIS
- [docs/PYTHON_BINDINGS.md](docs/PYTHON_BINDINGS.md) — Python API reference
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — architecture overview
- [docs/DATA_INTEGRITY.md](docs/DATA_INTEGRITY.md) — append-only guarantees
- [docs/TEMPORAL_NORMALIZATION.md](docs/TEMPORAL_NORMALIZATION.md) — temporal decay and clock handling
- [docs/ROS_BRIDGE_ARCHITECTURE.md](docs/ROS_BRIDGE_ARCHITECTURE.md) — ROS integration design
- [Isaac ROS workflow](docs/ISAAC_ROS_WORKFLOW.md) — PointCloud2, odometry, IMU, and GPS ingestion
- [docs/](docs/) — full documentation index
- [python/examples/01_quick_start.py](python/examples/01_quick_start.py) — runnable quick start
- [CHANGELOG.md](CHANGELOG.md) — notable changes

## Known issues and deferred work

**Blocked / failed:**
- Real SQLite/BigQuery backends.

**Rejected / deferred:**
- Full SLAM from scratch.

Full shipped/blocked/rejected detail: [`docs/internal/QUEUE_STATUS.md`](docs/internal/QUEUE_STATUS.md).

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Bug reports: [GitHub Issues](../PyTerrainMap/issues). Support: mullassery@gmail.com.

## Fleet sync with SyncFleet (operation-capture bridge)

PyTerrainMap pairs with [SyncFleet](../SyncFleet), a
secure, local-first, peer-to-peer SQLite synchronization engine. The intended
design gives a multi-robot edge swarm an out-of-the-box decentralized
map-sharing protocol: each robot accumulates terrain observations in its local
PyTerrainMap store, and SyncFleet replicates the selected observation table to
authorized peers over mutual-TLS 1.3 — with no cloud round-trip or broker, so it
keeps working across intermittent or air-gapped links.

**Why they fit together**

- Observations are **append-only**, so cross-robot inserts never conflict — the
  case SyncFleet's single-writer default handles cleanly, without needing CRDTs.
- The observation table maps to a SyncFleet **dataset** (table allowlist), and
  each observation UUID becomes an operation `entity_id`.
- Both are Rust + Tokio + rustls / TLS 1.3 with an edge, local-first focus.
- SyncFleet supplies mutual-TLS transport, peer enrollment, and per-dataset ACLs
  for the replication channel.

**Status: operation capture is implemented and tested.**
`pyterrain_map.syncfleet.SyncFleetBridge` turns observations into SyncFleet
`dataset apply` operations and registers the `terrain` dataset. The cross-repo
test `tests/test_syncfleet_bridge.py` runs the real `syncfleet` binary and
verifies the SQLite `operation_journal` rows. See
[docs/SYNCFLEET_INTEGRATION.md](docs/SYNCFLEET_INTEGRATION.md).

**Remaining work:** automatic capture from `TerrainMap.push_observation`
(callers invoke the bridge), materialization of replicated operations into a
typed table, and a PostgreSQL outbox. Transport, peer enrollment, and ACLs are
SyncFleet's existing commands.

## Part of the robotics & autonomy family

PyTerrainMap is one of six complementary, composable tools in the Mullassery **robotics & autonomy** family. Together they form a single stack: **perceive → map → simulate → learn → debug → coordinate the fleet**.

| Tool | Role | What it does |
|---|---|---|
| [PyRoboVision](../PyRoboVision) | Perception | Multi-object tracker (Kalman filter + Hungarian algorithm) and trajectory predictor for robot perception. |
| [PyTerrainMap](../PyTerrainMap) | Mapping / SLAM | **This project** — fuses multi-robot terrain observations into a spatial-temporal store, with H3 spatial indexing and SLAM. |
| [PyRoboSimulator](../PyRoboSimulator) | Simulation | World simulator for autonomous systems, with a FastAPI backend. |
| [PyRoboFrames](../PyRoboFrames) | Learning data | Rust-backed ML dataloader for robot-learning datasets (native LeRobot format, Apple Silicon hardware video decode). |
| [PyRoboReplay](../PyRoboReplay) | Mission forensics | Forensic-debugging and causal-analysis engine for autonomous robot mission replay. |
| [SyncFleet](../SyncFleet) | Fleet coordination | Rust + SQLite, peer-to-peer state sync for robotics fleets — mutual-TLS 1.3, version-vector replication, mDNS discovery; conflict resolution on the roadmap. |

Each works standalone, but they're complementary by design. The SyncFleet bridge (above) lets terrain observations sync across fleets without relying on a central database.

[Browse all projects →](../Mullassery-profile)

## License

Apache License 2.0 — see [LICENSE](LICENSE).
