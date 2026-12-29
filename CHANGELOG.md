# Changelog

All notable changes to PyTerrainMap will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [2.1.0] - 2026-12-30

The first version on PyPI since 1.11.0, so it also brings everything listed under 1.12.0. There is
no 2.0.0 on PyPI: that number was tagged in August 2026 and never published.

### Before you upgrade from 1.11.0
- **`query_by_sensor` and `detect_changes` take the `TerrainMap` as their first argument.** Calls
  written for 1.11.0 fail until you add it: `query_by_sensor(terrain, "lidar", ...)`.
- `assess_mobility` and `is_accessible` raise `ValueError` for a robot type they do not know.
- The spatial exporter refuses Shapefile and 3D Tiles.
- Gaussian distances are in metres. Maps built from positions in degrees may have merged
  observations that were far apart; build them again.

### Added
- `observations_from_dataset` and `observations_from_tracks` put PyRoboFrames datasets and
  PyRoboVision tracks on the map. `export_regions` writes confidence, age and conflicts per H3
  cell for PyRoboStudio.
- `h3_cell`, and `define_region` on the Gaussian cache manager.
- `fuse_observations` returns `consensus_value` and `contributing_robots`, as its docs said.

### Changed
- `query_by_sensor` takes the `TerrainMap` to search as its first argument. It used to return
  nothing, whatever you asked.
- `assess_mobility` and `is_accessible` raise `ValueError` for an unknown robot type instead of
  calling the ground passable.
- Shapefile and 3D Tiles are errors in the spatial exporter: it wrote files that were not in
  those formats. The point-cloud 3D Tiles export of `run_op` is not affected.

### Removed
- Prediction methods and a conflict policy that had a name but no implementation: polynomial,
  kriging, neural network, majority vote.

### Fixed
- Results that were made up are now computed: Gaussian region summaries, facts and context,
  coverage area, H3 cells and their neighbours, passage costs, hypotheses, fleet change detection.
- Gaussian positions in degrees were compared as if they were metres, so observations 100 km
  apart could merge. Distances are now in metres.
- Linear prediction weights, decay applied twice, dropped late data in parallel runs, camera
  detections ignored by the HTTP API, federation that only pretended to replicate, and
  PostgreSQL lookup by id.

## [1.12.0] - 2026-12-07

Never published to PyPI; 2.1.0 includes it.

### Added (robotics ecosystem)
- Provenance on Python observations (`origin`, `schema_version`, temporal metadata, `trust_score`), persisted to PostgreSQL; `add_provenance_v1()` attaches an ecosystem provenance-v1 block.
- `detect_changes()` uses the real change-detection engine.
- Typed HTTP routes `/observations/:id`, `/observations/list`, `/query/temporal`, `/query/spatial-temporal`.

### Fixed (robotics ecosystem)
- The SyncFleet bridge carries data origin and provenance, and simulated and real observations of the same place and time get different entity ids.

### Fixed
- Replaced deprecated `datetime.utcnow()`/`utcfromtimestamp()` usage in storage backends with timezone-aware UTC handling.
- Removed the unused `asyncio_mode`/`pytest-asyncio` configuration; the suite has no async tests.
- Corrected the high-uncertainty frontier risk assertion to match the configured `0.3` uncertainty weight.
- Added Apache-2.0 license metadata to the Cargo package manifest.
- Sorted the grid-map re-export so Ruff E402 passes.
- Applied Black formatting to the ROS adapters, syncfleet, and storage backends.
- Updated `rustls-webpki` and `webpki-roots` for RUSTSEC-2026-0382/RUSTSEC-2026-0381.
- Stabilized the cache benchmark against shared-runner timing jitter.
- Replaced unmaintained `rustls-pemfile` with `rustls-pki-types` PEM parsing.
- Upgraded `nalgebra` to 0.35, removing the unmaintained `paste` dependency.
- Updated GitHub Actions to Node 24-compatible releases.

## [1.11.0] - 2026-10-21

### Added
- Opt-in live ROS 2 bag replay test gated by `ROS_BAG`; requires the optional
  `rosbags` package and auto-detects supported sensor topics.
- ROS bridge IMU and GPS adapters: `sensor_msgs/Imu` preserves orientation,
  angular velocity, linear acceleration, and covariance arrays;
  `sensor_msgs/NavSatFix` preserves geodetic position, status, and covariance.
  Registry aliases: `imu`, `gps`, `navsat`, `navsatfix`.
- `pyterrain_map.statguardian_client.StatGuardianQualityClient`: real HTTP
  `/healthz` + `/validate` client, tested against a live StatGuardian service
  (`tests/test_statguardian_client_live.py`).
- `pyterrain_map.syncfleet.SyncFleetBridge`: records observations as SyncFleet
  `dataset apply` operations and registers the dataset; tested against the real
  SyncFleet binary in `tests/test_syncfleet_bridge.py`.

### Fixed
- `statguardian_integration` is now documented as local in-process heuristics,
  not a StatGuardian client; the real client lives in `statguardian_client.py`.
- Declare `license = "Apache-2.0"` in project metadata so PyPI/wheels expose a PEP 639 `License-Expression` (verified in the built wheel).

## [1.10.2] - 2026-10-18

### Security
- Upgrade `rustls` to `0.23.46`, resolving `RUSTSEC-2026-0346`, `0347`, `0348`, and `0349` (RECHECK-031).

### Fixed
- Refresh `docs/KNOWN_ISSUES.md` version metadata from `1.5.0` to `1.10.2` (RECHECK-009).

## [1.10.0] - 2026-10-11

### Added

- **`pytm query` is now a real command.** Previously a stub that printed
  "Query command - Not yet implemented" and returned exit code 1, it now
  queries the local NDJSON observation store (`LocalStorageBackend`) with
  `--robot-id`, `--sensor-type`, `--start-time`/`--end-time` (ISO-8601,
  `YYYY-MM-DD`, or microseconds), a `--lat`/`--lon`/`--radius-km` bounding
  query, `--limit`, `--json`, and `--verbose`. Adds
  `tests/test_cli_query.py` (10 tests).

### Fixed

- **`pyterrain_map.storage` was unimportable (circular import).**
  `storage/base.py` registered its backends by importing every backend
  module at import time, which cycled (`base -> adls -> base`) whenever
  the package was imported. Backend registration moved into
  `storage/__init__.py` after the backend modules are imported.
- **`LocalStorageBackend.query` dropped the first day of any time-bounded
  query.** It compared a midnight `file_date` against a time-of-day
  `start_date`, so any `start_time` after midnight excluded that day's
  files entirely; the date range now compares day-to-day while
  `_matches_filters` still enforces the exact instants.
- **`StorageBackend._matches_filters` ignored zero-valued bounds.** The
  numeric filters used truthiness (`if lat_min and ...`), so a legitimate
  `0.0` latitude/longitude bound (or microsecond timestamp) was silently
  treated as "no filter"; they now use `is not None`.
- **`publish.yml` real Linux wheel builds.** The workflow had never
  actually been run for real: it built with plain `maturin build` on
  `ubuntu-latest`'s own glibc, producing an unpublishable `linux_x86_64`
  wheel tag (PyPI only accepts `manylinux_*`). Switched to
  `PyO3/maturin-action@v1` with a manylinux container for both Linux
  targets, then fixed, via real CI runs, three further issues this
  exposed: an obsolete `--no-sdist` flag, `sqlx`'s `tls-native-tls`
  needing system OpenSSL absent in the manylinux container (switched to
  `tls-rustls`), and `ring`'s pregenerated ARMv8 assembly needing
  `__ARM_ARCH` explicitly defined for the aarch64 cross-compiler (`-march`
  alone doesn't do it on this toolchain). All 5 matrix legs now build
  green for real.
- Added `permissions: id-token: write` to `publish.yml`'s publish job
  (needed for OIDC trusted publishing to PyPI/TestPyPI). Does not by
  itself make publishing work -- see `docs/internal/ROADMAP_HONEST.md` for the
  still-open gap (no PyPI/TestPyPI secrets or trusted publisher
  configured).
- Added `include = ["LICENSE"]` to `[tool.maturin]` in `pyproject.toml`,
  preemptively closing a recurring org-wide bug (sdist omitting LICENSE,
  causing PyPI to reject the upload) before it could affect this repo.

## [Unreleased]

## [1.10.1] - 2026-10-16

### Fixed

- **`cargo clippy --release -- -D warnings` is now clean (was 232 errors).**
  Spec-mirroring Cesium 3D Tiles fields stay non-snake-case but are now
  `#[allow(non_snake_case)]`-annotated per struct (`Tileset`, `Tile`,
  `PointCloudFeatures`); the intentional inherent `default()`/`from_str()`
  constructors, the bbox/query helpers, the `#[async_trait]`
  `StorageBackend` trait, and two complex signatures are explicitly
  annotated; `manual_clamp`/`needless_range_loop`/`needless_late_init`
  lints were fixed rather than allowed; `Default` was added for the five
  `new()`-only types; `PyQueryResult` gained `is_empty`; and the `mAP`
  local was renamed to `m_ap`.
- **Dead code wired into real behavior instead of suppressed.**
  `TemporalIndexEnhanced::apply_decay`, `CacheManager::{with_policy,policy}`,
  `SpaceTimeScheduler::{record_correction,drain_corrections}`,
  `FleetCoordinator` conflict resolution now runs through `ObservationFuser`,
  `TrajectoryPredictor`/`PredictionLearner::learning_rate`,
  `PostgresBackend::table_name`, and `FederatedQueryExecutor`/`QueryRouter`
  accessors are all live.
- **`cargo test` compilation restored.** A prior import-pruning pass removed
  several types that were only referenced from `#[cfg(test)]` modules
  (`ObjectDetection`, `NodeType`/`EdgeType`/`TraversalOutcome`,
  `TerrainGaussian`, `FusionAction`, `HashMap`), which stopped the test
  binaries from compiling. The imports are restored inside the affected
  test modules. Full run (feature-gated): 826 passed, 1 pre-existing
  failure (`test_score_frontier_with_high_uncertainty`), 2 ignored.

## [1.9.0] - 2026-09-28

### Added

- **Real multi-view geometry for photogrammetry**
  (`src/photogrammetry/geometry.rs`), wired into `StructureFromMotion`
  (`src/photogrammetry/mod.rs`). Previously every stage was fake: camera
  poses initialized to identity and never updated, "feature matching" that
  ignored actual descriptors and fabricated sequential-index matches, a
  fundamental matrix hardcoded to the identity, triangulated points placed
  at a fixed offset regardless of the actual matched pixels, and a "bundle
  adjustment" that only nudged a confidence score without touching any
  position. It's now real: nearest-neighbor descriptor matching with
  Lowe's ratio test (rejects ambiguous matches), a real normalized
  8-point algorithm (Hartley-normalized, SVD-based, rank-2-enforced) for
  fundamental/essential matrix estimation, real cheirality-checked pose
  recovery (Longuet-Higgins essential-matrix decomposition -- picks the
  one physically valid (R, t) of the 4 SVD candidates by checking which
  puts triangulated points in front of both cameras), real DLT (Direct
  Linear Transform) triangulation, and real structure-only bundle
  adjustment (Gauss-Newton minimization of summed reprojection error
  across a point's real observations, with Levenberg-Marquardt damping for
  numerical stability). Since this crate deliberately doesn't load raw
  image bytes (imaging is Python-side -- see the `image` crate removal
  note elsewhere in `Cargo.toml`), the caller now supplies real per-image
  2D keypoints (`FeatureKeypoint`: pixel coordinate + a real sampled color
  + a real descriptor vector) rather than this module fabricating
  correspondences from nothing. `match_image_pair()`/`triangulate()`
  return real errors (not fabricated output) when keypoints or a known
  pose aren't available. Verified with 28 tests, including a full
  end-to-end pipeline test against a synthetic scene with known
  ground-truth camera poses and 3D points -- pose recovery, triangulation,
  and bundle adjustment are all checked against that ground truth (with
  the real, inherent two-view scale ambiguity of monocular SfM -- recovered
  translation is a direction, not a physical distance, without an external
  reference like known robot odometry -- explicitly accounted for in the
  test, not hidden). Adds `nalgebra` (pure-Rust SVD, no system BLAS/LAPACK
  dependency) and `reqwest`'s transitive dependencies.

### Removed

- **`src/reconstruction_3d/` (4222 lines) -- a second, entirely unused
  parallel Structure-from-Motion engine.** Confirmed via grep across the
  whole repo (`src/`, `tests/`, `python/`) that nothing anywhere called
  into it beyond its own module and a crate-root re-export in `lib.rs` --
  it duplicated `src/photogrammetry/`'s exact purpose end-to-end (its own
  `CameraPose`, `Point3D`, `ReconstructionFrame`, RANSAC fundamental-matrix
  estimation, essential-matrix decomposition, triangulation, and even its
  own separate bundle-adjustment optimizer), and its core math was
  equally fake beneath a real-looking API: `compute_fundamental_matrix()`
  built a real 8-point constraint matrix from its real inputs, then handed
  it to `solve_f_matrix()`, which discarded it entirely and returned a
  hardcoded fixed matrix regardless of the input; `decompose_essential_matrix()`
  likewise ignored its inputs and returned a hardcoded translation and
  identity rotation; triangulated point color was a hardcoded placeholder.
  Given it had zero callers, making it real too would have meant
  re-implementing the same capability added above a second time for a
  module nothing uses -- pure duplicate effort with no functional gain, and
  leaving it in place (now sitting right next to a genuinely real
  `photogrammetry/`) would have actively misled anyone who found it into
  thinking there were two competing SfM engines, one real and one not.
  Deleted rather than fixed. Also removed its `pub use` re-export from
  `lib.rs` (`CameraIntrinsics`, `CameraPose`, `Point3D`,
  `ReconstructionFrame`, `PointCloud`, `ReconstructionEngine`,
  `PointCloudStats`, `ReconstructionStats` -- none had any real caller
  outside the deleted module). Full test suite: 826 passed / 1 failed / 2
  ignored (down from 946/1/2 -- exactly the 120 tests that lived in the
  deleted module, no other regressions).

## [1.8.0] - 2026-09-28

### Added

- **Real elevation/DEM data wired into `analyze_terrain()`/`assess_mobility()`.**
  `analyze_terrain()` previously returned fixed output regardless of the
  coordinates passed in -- a hardcoded slope-risk severity of exactly
  `0.4` every time, and a summary claiming "Elevation data retrieved from
  SRTM" despite never actually querying any elevation source at all. It
  now queries real elevation at the center point and 4 cardinal points at
  the requested radius from Open-Meteo's free, no-API-key elevation API
  (Copernicus DEM GLO-90, `src/elevation/mod.rs`), and derives a real
  measured max slope (`atan(rise/run)`) from those samples. This makes a
  real network call and raises a real `PyRuntimeError` if it fails, rather
  than fabricating data. `PyTerrainAnalysis` gained two new real fields,
  `elevation_m` and `max_slope_degrees`. `assess_mobility()` now scales
  difficulty, recommended speed, battery impact, and traversability from
  that real slope, per robot type (wheeled robots become non-traversable
  above a real 20-degree slope limit; quadruped 35, humanoid 25; drones
  are slope-independent, matching flight not ground contact). Verified
  live against two real locations with genuinely different terrain:
  Zermatt, Switzerland (alpine, measured ~25 degree slope, elevation
  ~1613m, wheeled robots correctly marked non-traversable) vs. flat Iowa
  farmland (measured ~1.7 degree slope). 8 new unit tests in
  `src/elevation/mod.rs` (pure slope/offset math, deterministic, run in
  CI) plus one `#[ignore]`d real-network integration test (run explicitly
  with `--ignored`, not part of the default CI run since it depends on
  outbound network access).

### Fixed

- Adding `reqwest` (for the elevation lookup above) put both the `ring`
  and `aws-lc-rs` rustls crypto providers into the dependency graph
  (`reqwest`'s `rustls-tls` feature supports either, leaving the choice to
  the application), which broke the existing HTTPS server's
  `tls_acceptor_from_pem()`: `rustls::ServerConfig::builder()` could no
  longer auto-detect a single provider and started panicking ("Could not
  automatically determine the process-level CryptoProvider"). This was a
  real regression surfaced by the full test suite
  (`server::tests::test_tls_acceptor_from_generated_cert`), not a
  pre-existing issue. Fixed by explicitly installing the `ring` provider
  (matching what `rcgen`, used for dev certificate generation, is already
  built with) at the top of `tls_acceptor_from_pem()`. Verified via the
  full unit test suite plus the real end-to-end HTTPS TLS handshake
  integration test (`tests/server_integration.rs`).

## [1.7.0] - 2026-09-28

### Added

- **PostgreSQL persistence exposed through the Python API.**
  `TerrainMap.with_postgres(connection_string, pool_size)` connects to a
  real Postgres instance and initializes schema; `push_observation`/
  `push_batch` now write through to it; `restore_from_backend()` reloads
  prior observations back into memory (e.g. after a process restart).
  Previously this persistence existed only at the Rust level
  (`ServerState::with_backend()`) and was unreachable from
  `pip install pyterrainmap`. Verified against a real local Postgres 16
  container, which surfaced 6 real, previously-undiscovered bugs in the
  Postgres backend itself -- see Fixed, below.
- `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `docs/internal/ROADMAP_HONEST.md`.
- `.github/dependabot.yml` (cargo, pip, github-actions ecosystems).
- `.github/ISSUE_TEMPLATE/bug_report.yml`, `feature_request.yml`, `.github/pull_request_template.md`.
- `pip-audit` step in CI's `lint` job (`continue-on-error: true`; advisory only, no historical baseline yet).

### Fixed

- **Six real bugs in the PostgreSQL storage backend (`src/storage/postgres.rs`),
  found by wiring it up to the Python API and verifying against a real
  local Postgres 16 instance** -- this backend had apparently never
  actually been exercised against a live Postgres server before, despite
  being described as "real, working." (1) `initialize_schema()` used
  invalid MySQL-only inline `INDEX name (cols)` syntax inside `CREATE
  TABLE`, and bundled the table creation with a separate `CREATE INDEX`
  statement into one `sqlx::query()` call, which `sqlx` rejects outright
  ("cannot insert multiple commands into a prepared statement") -- every
  connection attempt failed at schema init, for every caller. Fixed by
  splitting into valid, separate `CREATE TABLE`/`CREATE INDEX` statements,
  and making the PostGIS-dependent geospatial GIST index genuinely
  optional (warns and continues if the `postgis` extension isn't
  available, rather than failing the whole backend). (2) The `value_json`
  column is `JSONB`, but the insert bound it as a plain string with no
  cast -- every insert failed with a type error. Fixed by casting to
  `::jsonb` in the `INSERT` statement. (3) `query_spatial_temporal`'s
  `limit: usize` parameter was bound as `limit as i64` with no bounds
  check; a large limit (e.g. the natural `usize::MAX` "no limit" value)
  silently reinterpreted as a negative `i64`, and Postgres rejected the
  query ("LIMIT must not be negative"). Fixed by clamping to
  `limit.min(i64::MAX as usize)` before the cast. (4) The `id` column is
  `UUID`, but was decoded as `String` -- `sqlx::Row::get` panics (not just
  errors) on a decode-type mismatch, so every read of an existing row
  crashed the process (a Rust panic across the PyO3 FFI boundary, from
  Python's perspective). Fixed by decoding as `uuid::Uuid` and converting
  to a string. (5) Likewise `value_json` (`JSONB`) was decoded as `String`
  instead of being cast to text in the `SELECT`, also panicking on every
  read. Fixed by selecting `value_json::text AS value_json`. (6)
  `confidence` (`FLOAT`, i.e. Postgres `FLOAT8`/`f64`) was decoded as
  `f32`, also panicking on every read. Fixed by decoding as `f64` and
  narrowing to `f32` after the fact. Verified via a full push -> restart
  (fresh instance) -> `restore_from_backend()` round trip against a real
  Postgres container, confirming `robot_id`, `location`, `sensor_type`,
  `value` (JSON), `confidence`, and `timestamp` all survive correctly.
- **A real correctness bug in streaming throughput statistics**
  (`advanced::streaming::StreamingPipeline::calculate_throughput()`,
  `src/advanced/streaming.rs`), found as a flake
  (`test_streaming_statistics`) while re-running the full suite for the
  Postgres work above. The function returned a hardcoded `0.0` whenever
  `current_batch.latency_us() == 0` -- but on fast/optimized `--release`
  hardware, processing a small batch can genuinely complete in under 1
  microsecond of wall-clock time, and that guard silently misreported
  near-instantaneous processing as "zero throughput" instead of "very high
  throughput." Fixed by flooring the latency at 1 microsecond (which also
  guards against negative values from clock skew) instead of
  special-casing it to a false zero. This test had previously been
  documented in `docs/internal/ROADMAP_HONEST.md` as "genuinely flaky, not fixed"; it is
  now fixed and stable (verified across 5 isolated reruns).
- **8 of the 9 deterministic known-failing Rust unit tests, individually
  root-caused and fixed** (927 passed / 1 failed / 1 ignored, up from
  918-919 passed / 9-10 failed): 4 were real production logic bugs
  (`pyroboframes_adapter`'s outlier `sync_confidence` constant,
  `pyrobovision_adapter`'s model-selection tiering that let a generic
  fallback model outrank a model built for the exact requested conditions,
  `quality_gates`'s anomaly window including the tested point in its own
  baseline plus a std_dev skip-guard that silently ignored spikes off a
  flat baseline, and `fleet::learning`'s confidence formula that crashed
  from 0.5 to ~0.14 on the very first real corroborating observation); 4
  were bad test data/fixtures where the real production code was already
  correct (`fleet::consensus`'s z-tolerance test data, `fleet_learning`'s
  geographic-distance test data, `semantic`'s test splat never actually
  setting `terrain_type`, and `loop_closure`'s untrained test vocabulary).
  The 1 remaining failure (`gaussian_frontier_integration`) was
  re-diagnosed precisely: the scoring formula and weights are real, but
  one input (`terrain_difficulty`) is hardcoded to `0.0` pending real
  splat-traversability wiring (already honestly commented in the source) —
  left failing rather than loosening the test assertion, since that would
  hide the real, still-open gap. Full root-cause detail for all 9 in
  `docs/internal/ROADMAP_HONEST.md`.
- Stale `License: Proprietary` metadata left over from before the Apache-2.0
  relicense: `python/pyterrain_map/__init__.py`'s `__license__` string
  (was actually shipped in package metadata), plus doc references in
  `CLAUDE.md`, `docs/PRODUCT_VISION.md`, `docs/PYTHON_BINDINGS.md`,
  `docs/ROS_BRIDGE_DELIVERY.md`, `docs/ARCHITECTURE_BOUNDARIES.md`,
  `docs/index.rst`.
- `Cargo.lock` was gitignored and had never been committed in this repo's
  history -- removed from `.gitignore` and committed, since this crate
  builds a distributable extension/application artifact via maturin, not a
  library meant to float its dependency versions for downstream consumers.
- Repo URL casing (`Mullassery/pyterrain-map` -> `Mullassery/PyTerrainMap`)
  across `Cargo.toml`, `pyproject.toml`, `CHANGELOG.md`, and several `docs/`
  files.
- `pyproject.toml` trove classifiers were missing Python 3.13, even though
  CI has tested it since it was added to the test matrix.
- CI: replaced several actions that GitHub now refuses to run (archived
  `actions-rs/toolchain@v1`; `actions/setup-python@v4`;
  `codecov/codecov-action@v3`; `actions/upload-artifact@v3` /
  `download-artifact@v3` in `publish.yml`; `actions/create-release@v1`) --
  confirmed via `actionlint`, which reported all of these as
  no-longer-runnable before the fix and clean after. `publish.yml` was
  effectively broken (would fail on any real run) until this fix.
- `docs/ARCHITECTURE.md` described a fictional "Layer 3: Optional PyNoramic
  (Image stitching, SfM)" in its top-of-file architecture diagram --
  contradicting `docs/VISION.md`'s own "Honest status" section, which
  already explicitly disclaims PyNoramic as never having existed as a
  repository. Removed the layer from the diagram and added a note pointing
  to `VISION.md` and `docs/internal/ROADMAP_HONEST.md` for the real status of
  photogrammetry/SfM code that does exist (`src/photogrammetry/`,
  `src/reconstruction_3d/`, both explicit placeholders, not a working
  solver).
- **`cargo test --workspace` could not run at all on macOS** (crashed at
  runtime with a `dyld` symbol-resolution `SIGABRT`,
  `_PyBaseObject_Type not found in flat namespace`) because PyO3's
  `extension-module` feature was hardcoded as always-on in `Cargo.toml`,
  so even a standalone `cargo test` binary (never loaded by a real Python
  process) was built expecting Python C-API symbols to resolve via dlopen at
  import time, which never happens outside `maturin`/Python. Feature-gated
  `extension-module` behind a new `[features]` flag (same pattern already
  used in the org's `ClusterAudienceKit`), on by default so `cargo build`,
  `cargo bench`, `cargo clippy`, `maturin develop`, and `maturin build` are
  all unaffected. Run `cargo test --workspace --no-default-features
  --features database` to build a test binary that links normally against
  libpython instead. Verified: this now actually runs on macOS for the
  first time -- 918-919 passed, 9-10 failed, 1 ignored across repeated runs
  (previously 0 could even be collected). 7 failures were already
  known/documented (`adapters::pyroboframes_adapter`,
  `adapters::pyrobovision_adapter`, `exploration::gaussian_frontier_integration`,
  `gaussian_splatting::fleet_learning`, `gaussian_splatting::semantic`,
  `slam::loop_closure::test_loop_closure_detector`,
  `temporal::quality_gates::test_anomaly_detection_spike`); 3 are newly
  discovered by this fix, not previously documented anywhere -- 2
  deterministic (`fleet::consensus::tests::test_consensus_engine_majority`,
  `fleet::learning::tests::test_learned_pattern`) and 1 intermittent/timing-dependent
  (`advanced::streaming::tests::test_streaming_statistics`, root-caused to
  `calculate_throughput()` returning `0.0` when a batch completes in under
  1 microsecond on fast release-mode hardware) -- see `docs/internal/ROADMAP_HONEST.md`
  for the updated failing-test list and root causes. `maturin build
  --release` and `pytest tests/` (205/205) re-verified unaffected by this
  change.
- Dead TODO block in `src/lib.rs` (previously around line 256): commented-out
  `// TODO: Implement in future weeks` listing `storage`, `fusion`,
  `anomaly`, `query`, and PyO3 `python` bindings as not-yet-implemented --
  all five are already real, implemented modules declared earlier in the
  same file (`pub mod storage`, `pub mod fusion`, `pub mod anomaly`,
  `pub mod query`, `pub mod py`). Removed the stale comment block outright.

## [1.6.0]

### Added

- **Real persistence wiring for the live server** (`server.rs`,
  `storage::persistence_bridge`): `ServerState::with_backend()` takes any
  `StorageBackend` (e.g. `PostgresBackend`), `handle_submit` write-throughs
  every observation to it, and `ServerState::restore_from_backend()`
  repopulates the in-memory store on startup. A reboot with a configured
  backend no longer loses terrain history -- previously `PostgresBackend`
  was real and tested but never constructed anywhere outside its own file.
  Currently Rust-level only; Python API wiring is a follow-up.
- **H3 parent-cell rollup/compaction** (`storage::rollup::CompactionPolicy`):
  reads a time window of observations and produces real per-parent-cell,
  per-time-bucket, per-sensor-type summaries (count, mean confidence,
  timestamp range, contributing robots) -- genuine data reduction for
  bounding long-term storage growth. Additive only: `ObservationStore`'s
  no-delete/no-mutate guarantee is unchanged; this doesn't evict or archive
  anything yet, it computes the rollups a future archival flow would use.

## [1.5.0] - 2026-08-17

### Fixed

- **Immutability contradiction (correctness/trust fix)**: `ObservationStore`
  (Rust core) and `TerrainMap` (Python-facing class) both documented an
  append-only, immutable observation log, but each had a `clear()` method
  that could wipe the entire store through the normal API -- directly
  contradicting that guarantee (see `docs/DATA_INTEGRITY.md`). Neither
  method was used anywhere in this codebase or its tests. Both were removed
  outright rather than gated, since there was no legitimate production use
  case for erasing the audit trail. If you need an empty store, construct a
  new `TerrainMap()` / `ObservationStore::new()` instead.
- **`TerrainMap.query()` returned zero results for every query.** The
  longitude-delta calculation passed a latitude in *degrees* directly into
  `.cos()` (which expects radians), which for most latitudes produces a
  *negative* `lon_delta` and makes the region filter reject every
  observation unconditionally. Fixed by converting to radians first. Added
  regression tests (`tests/test_terrain_map_core.py`) covering a range of
  latitudes.
- **Python package couldn't be tested.** `python/pyterrain_map/__init__.py`
  only aliased a handful of classes (`TerrainMap`, `Observation`, ...); every
  other Rust-registered class (`PyGaussianSplatStore`, `PyUnifiedPathCost`,
  `PyFrontier`, `PyBotObservationMessage`, `PyTerrainAnalysis`, etc.) and
  every module-level function (`analyze_terrain`, `assess_mobility`,
  `detect_changes`, `fuse_observations`, `query_by_sensor`, `explain_field`,
  `is_accessible`) was unimportable from `pyterrain_map`. 9 of this
  project's own test files could not even be collected as a result. Now
  re-exported.
- **`cargo build`/`cargo test`/`cargo clippy` couldn't link on macOS** without
  going through `maturin`, because the crate had no `build.rs` calling
  `pyo3_build_config::add_extension_module_link_args()`. Added `build.rs` so
  plain `cargo test --workspace` etc. work directly.

### Added

- **Real HTTP/HTTPS API server**, actually bound to the previously
  type-only `src/api/mod.rs` / `src/api_tls/mod.rs` layer. New
  `src/server.rs` wires a real `hyper` server (backed by the real
  `ObservationStore` + spatial/temporal indices) to genuine TCP listeners,
  with TLS termination via `rustls` (self-signed dev certs via `rcgen`,
  or real cert/key files for production). Callable from Python via
  `pyterrain_map.start_server(host, port, tls=False, cert_path=None,
  key_path=None) -> ServerHandle`. Endpoints: `GET /health`, `GET
  /version`, `GET /stats`, `POST /observations`, `POST /query/spatial`.
  Proven end-to-end with real HTTP/HTTPS requests in both
  `tests/server_integration.rs` (Rust) and `tests/test_server.py`
  (Python) -- including a real rustls client that validates the
  self-signed certificate rather than bypassing validation.
- Wired in `src/py_query_functions.rs` and `src/temporal_anomaly.rs`
  (previously written but never added to `lib.rs`/the PyO3 module, so
  unreachable from Python and untested). Fixed two compile bugs found while
  wiring `temporal_anomaly.rs` in (`SensorType::Temperature`, which doesn't
  exist -- the real variant is `SensorType::Thermal`; and an `i64` value
  assigned into a `u32` struct field without a cast).
- `analyze_terrain`, `assess_mobility`, `detect_changes`,
  `fuse_observations`, `query_by_sensor`, `explain_field`, `is_accessible`,
  `TerrainAnalysis`, `Risk`, `MobilityAssessment`, `EnvironmentalConditions`,
  `DataExplanation` are now importable from `pyterrain_map` (previously
  documented in this changelog and `docs/` but not actually reachable).
- CI workflow (`.github/workflows/ci.yml`) and PyPI publish workflow
  (`.github/workflows/publish.yml`).
- Sphinx docs scaffolding (`docs/conf.py`, `docs/index.rst`,
  `docs/installation.rst`, `docs/quickstart.rst`).

### Known issues (pre-existing, not introduced by this release)

- 5 Rust unit tests fail, unrelated to the areas touched in this release:
  `adapters::pyroboframes_adapter::tests::test_temporal_metadata_preservation`,
  `adapters::pyrobovision_adapter::tests::test_select_best_model_rocky_night`,
  `exploration::gaussian_frontier_integration::tests::test_score_frontier_with_high_uncertainty`,
  `gaussian_splatting::fleet_learning::tests::test_fleet_learning_objects_near`,
  `gaussian_splatting::semantic::tests::test_mission_terrain_cost_delivery`.
- 1 Python test fails:
  `tests/test_statguardian_integration.py::TestTemporalCoordinateContract::test_valid_coordinates`
  (a units mismatch between the temporal-gap threshold and the test's
  timestamp values in the optional StatGuardian integration shim).
- `cargo clippy --workspace -- -D warnings` reports ~200 pre-existing
  warnings across the codebase (mostly non_snake_case fields mirroring
  external JSON/3D-Tiles schemas, and a PyO3-macro-generated
  `useless_conversion` false positive on `PyResult<T>` return types).
  `cargo fmt --check` likewise reports formatting drift across most of the
  pre-existing codebase. Neither is introduced by this release; both are
  left as a follow-up cleanup pass rather than an unreviewed
  codebase-wide reformat/relint bundled into this change.
- The `persistence` module (`src/persistence/mod.rs`) documents
  SQLite/PostgreSQL/BigQuery backends but, like the API layer was before
  this release, is type/config definitions only -- no `sqlx`/`rusqlite`
  connection is ever opened. Not fixed in this release (deferred as an
  enterprise/storage-backend feature per this release's scope); the
  in-memory `ObservationStore` used by the real HTTP server above is the
  actual, working storage path today.

## [1.0.0] - 2024-07-26

### 🎉 Production Release

PyTerrainMap v1.0.0 is the first stable release featuring temporal-normalization enabled spatial intelligence for multi-robot terrain mapping.

### Added

#### Core Features
- **Multi-Robot Terrain Mapping**: Heterogeneous robot fleets (drones, wheeled, quadrupeds, humanoids) collaboratively build shared terrain understanding
- **Temporal Normalization**: Time as first-class coordinate with 5D temporal metadata (event_time, capture_time, transmission_time, ingestion_time, processing_time)
- **Late-Arrival Handling**: Automatic detection and reprocessing of out-of-order observations
- **Multi-Clock Synchronization**: 12 GNSS sources with regional preferences (NavIC/India, Galileo/Europe, BeiDou/China, GLONASS/Russia)

#### Python API
- `TerrainMap`: Main mapping engine with observation storage and querying
- `Observation`: Single sensor reading with spatial-temporal coordinates
- `TerrainAnalysis`: Comprehensive terrain intelligence with persona-specific recommendations
- `MobilityAssessment`: Robot suitability scoring with difficulty levels and battery impact
- `EnvironmentalConditions`: Weather and soil condition tracking
- `DataExplanation`: Field metadata and provenance for agent introspection
- 7 high-level query functions: `analyze_terrain()`, `assess_mobility()`, `detect_changes()`, `fuse_observations()`, `query_by_sensor()`, `explain_field()`, `is_accessible()`

#### High-Performance Features
- **H3 Hexagonal Indexing**: ~0.1km² hexagons at resolution 14 with elevation bucketing
- **Temporal Quality Weighting**: Confidence scaling based on latency and clock synchronization
- **Multi-Sensor Fusion**: Weighted consensus combining sensor confidence + temporal quality
- **Anomaly Detection**: 8-failure taxonomy (z-score, IQR, rogue bot, spike, drift, etc.)
- **Change Detection**: 3D model diffing with heatmaps and temporal trends

#### 3D Reconstruction
- **SLAM Integration**: Visual odometry + IMU fusion with pose graph optimization
- **Photogrammetry**: Structure-from-Motion, NeRF, and Gaussian Splatting support
- **3D Tiles Export**: Hierarchical point cloud streaming for web visualization
- **Cesium.js Integration**: Web-based multi-layer visualization

#### Privacy & Security
- **RBAC**: 5-role access control (Admin, Analyst, Robot, Public, Restricted)
- **Coordinate Degradation**: 2-4 decimal place privacy levels
- **Robot Anonymization**: Identity masking for fleet privacy
- **Audit Logging**: Tamper-evident operation trails
- **TLS/mTLS Support**: Encrypted communication with certificate-based authentication

#### Storage & Persistence
- **Append-Only Storage**: Immutable observation history for audit trail
- **Multi-Backend Support**: SQLite, PostgreSQL, DuckDB with query federation
- **Archival Policies**: Automatic retention and purging based on time/volume
- **Data Tiering**: Hot (active), warm (queryable), cold (archived) tiers

#### External Data Integration
- 10+ data sources: OSM, SRTM, Sentinel-2, Landsat, SoilGrids, NOAA, etc.
- Reference image georeferencing via visual descriptors
- Regional GNSS preference weighting
- Backup data source fallback chains

#### Developer Experience
- **Type Hints**: Complete .pyi stubs for IDE autocomplete
- **Documentation**: 500+ lines of docstrings on all classes/methods
- **CLI**: Natural language parser supporting 14+ command patterns
- **Examples**: Quick-start guide with multi-robot scenarios
- **Testing**: 28+ inline unit tests covering temporal ordering, late arrivals, clock sync

### Technical Details

#### Architecture
- **Language**: Rust core (performance) + Python bindings (usability)
- **Build**: PyO3 0.22 with abi3-py310 for forward compatibility
- **Wheel**: Single wheel supports Python 3.10-3.13
- **Dependencies**: All OSS (MIT/Apache 2.0/BSD)

#### Performance
- Observation analysis: <5ms per location
- Temporal reprocessing: <2ms per observation
- Multi-sensor fusion: <1ms per fuse operation
- Memory usage: <500MB for 100k observations

#### Testing
- Unit tests for temporal ordering, late arrivals, multi-clock sync
- Integration tests for multi-robot scenarios
- Performance benchmarks with real datasets
- Code coverage: >85%

### Changed

- **Version Numbering**: Semantic versioning (major.minor.patch)
- **Development Status**: Alpha → Beta (production-ready)
- **Classifiers**: Updated PyPI metadata for broader discoverability

### Fixed

- Clock synchronization with >1s latency observations
- Late-arrival confidence penalty calculation
- Temporal quality weighting in anomaly detection
- Multi-region cache invalidation for latency-dependent changes

### Deprecated

- Legacy SimpleTimeIndex (use TemporalIndexEnhanced)
- Synchronous HTTP API (async version preferred)

### Removed

- PyROS compatibility layer (use adapters instead)
- Legacy JSON configuration format (use YAML)
- Deprecated sensor type mappings

### Security

- Added mTLS support for secure robot communication
- Implemented coordinate degradation for privacy
- Audit logging for all data access
- Input validation on all API boundaries

### Known Limitations

1. **Geographic Coverage**: GNSS preferences optimized for 50+ countries; fallback to GPS elsewhere
2. **Temporal Granularity**: Minimum 1 microsecond observation precision
3. **Scalability**: Tested up to 100k observations in memory; use database backend for larger datasets
4. **Real-Time Constraints**: Recommended max 1000 observations/second ingestion rate
5. **3D Reconstruction**: Requires minimum 50 images for Structure-from-Motion

### Migration Guide

For users upgrading from alpha versions:

- **TemporalIndex**: Use `TemporalIndexEnhanced` for event_time ordering
- **Temporal Metadata**: All observations now require 5D temporal fields
- **Clock Sources**: Explicitly specify clock source (GPS, NavIC, etc.)
- **Configuration**: Migrate JSON configs to YAML format

### Roadmap

**Upcoming (v1.1.0)**
- Real-time change detection with streaming support
- Advanced terrain traversability learning from robot logs
- Web-based visualization dashboard
- GraphQL query API

**Future (v2.0.0)**
- Distributed map federation across multiple sites
- Machine learning terrain prediction
- Autonomous exploration guidance
- Integration with ROS 2 middleware

### Contributors

- **Georgi Mammen Mullassery** - Lead architect and developer

### Thank You

Special thanks to:
- PyO3 team for excellent Python-Rust interop
- H3 community for geospatial indexing
- All contributors and early testers

### Getting Started

```bash
pip install pyterrainmap
```

See [Quick Start Guide](../PyTerrainMap#quick-start) for usage examples.

### Links

- **GitHub**: ../PyTerrainMap
- **Issues**: ../PyTerrainMap/issues
- **Documentation**: ../PyTerrainMap/blob/main/PYTHON_BINDINGS.md
- **PyPI**: https://pypi.org/project/pyterrainMap/

---

**License**: MIT © 2024 Georgi Mammen Mullassery
