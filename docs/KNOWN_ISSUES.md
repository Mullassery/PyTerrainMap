# PyTerrainMap - Known Issues

**Last Updated:** 2026-12-30  
**Version:** 2.1.0  
**Status:** On PyPI (see Platform Support below)

---

## Build Warnings (Non-Critical)

### PyO3 Linker Warning

**Severity:** 🟡 Warning (non-blocking)  
**Message:** Cannot link Python symbols from Anaconda Python 3.13  
**Status:** Environment-specific (not a code issue)  
**Affected:** Local development with Anaconda Python

#### Details

```
error: failed to build native library through cargo
Caused by: unable to link Python symbols from Anaconda Python 3.13
```

**Root Cause:** Maturin/PyO3 has issues linking system Python from Anaconda distribution on macOS ARM64.

**Workarounds:**

1. **Use System Python** (Recommended)
   ```bash
   # On macOS with Homebrew
   brew install python@3.10
   /opt/homebrew/bin/python3.10 -m pip install pyterrainmap
   ```

2. **Use CI/CD** (GitHub Actions)
   - Builds successfully on standard CI runners
   - Python 3.10+ from ubuntu-latest works fine

3. **Use Pre-built Wheel** (see Platform Support below)
   ```bash
   pip install pyterrainmap
   # Downloads a pre-built wheel; no compilation needed. Platforms without
   # one fall through to a source build, which this workaround doesn't avoid.
   ```

4. **Update Maturin** (May help)
   ```bash
   pip install --upgrade maturin
   ```

---

## Quality Validation

**Embedded Validation Contracts:** 4  
- Sensor Calibration (drift, age, accuracy, confidence)
- Multi-Sensor Consistency (agreement, sync, variance, outliers)
- Temporal Coordinates (bounds, ordering, gaps, quality)
- Terrain Mapping Anomalies (gradients, density, coherence)

**Validation Logging:** Enabled  
- Location: `terrain_validations/` JSONL files
- Audit Trail: Full lineage for every validation
- Compliance Scoring: 0-100% per operation

**Status:** ✅ Working correctly  
**No issues reported** with validation layer

---

## Known Limitations

### 1. Multi-Robot Consensus
- Requires clock synchronization < 100ms
- Handles up to 10 concurrent robots (tested)
- Untested: 100+ robot scenarios

### 2. Terrain Density
- Minimum 100 points/m² recommended
- Lower density may trigger anomaly warnings
- Higher density (>1000 pts/m²) may increase memory usage

### 3. Temporal Gaps
- Detects gaps > 60 seconds as warnings
- Larger gaps may indicate sensor dropout
- Consider sensor recalibration if frequent

### 4. Python Version Support
- Python 3.10+ required (`pyproject.toml`)
- CI (`test` job, ubuntu-latest) runs the full pytest suite on 3.10, 3.11,
  3.12, and 3.13 via a source build. `pyproject.toml`'s trove classifiers
  currently only list 3.10–3.12 — 3.13 is exercised by CI but not yet
  declared as a classifier.
- The published macOS wheel is built `abi3` for cp310+, so it should work
  on 3.13 at runtime too, but that's not independently verified against
  the actual wheel (only against source builds in CI).
- Untested: PyPy, other Python implementations

---

## Performance Notes

| Operation | Latency | Throughput | Notes |
|-----------|---------|-----------|-------|
| Add sensor data | <1ms | 10K readings/sec | Per reading |
| Finalize terrain | 50-500ms | 1 map/sec | Depends on point count |
| Query by region | <100ms | Instant | Spatial indexing |
| Validate consistency | <10ms | Fast | 3 sensor nominal |

---

## Dependency Issues

**Python Dependencies:** All stable  
**Rust Dependencies:** Checked via Cargo.lock  
**External:** None (SQLite optional)

**Status:** ✅ No known dependency conflicts

---

## Platform Support

From 2.1.0. Version 1.11.0 and earlier have a macOS Apple Silicon wheel only.

| Platform | PyPI wheel | Checked by |
|----------|------------|------------|
| macOS, Apple Silicon and Intel | Yes | The release workflow installs and imports it |
| Linux x86_64 and aarch64, glibc 2.28 or newer | Yes | The same; the full Python suite also runs on x86_64 in CI, from source |
| Windows x86_64 | Yes | The release workflow installs and imports it; the full suite does not run there |
| Others | No | `pip` builds from source, which needs a Rust toolchain |

---

## Testing Status

**Unit tests:** 866 Rust (2 more are ignored) and 286 Python (2 skipped), all passing on
2026-12-30. See "What is tested" in the README for what they do not cover.

**Integration Tests:** Full validation layer tested  
**End-to-End:** Multi-robot scenarios tested (up to 10 robots)  

**Status:** Core observation storage, spatial/temporal querying, and the
HTTP/HTTPS server are real and tested. Terrain intelligence
(`analyze_terrain`/`assess_mobility`) measures slope from real ground heights;
its speeds and limits per robot type are built-in assumptions. Gaussian-splatting/3D-reconstruction are partially
implemented — see the README's Features table before calling this
"production ready" for those areas.

---

## Reporting Issues

If you encounter issues:

1. **Check PyPI Installation First**
   ```bash
   pip install pyterrainmap --force-reinstall
   ```

2. **Python Version Check**
   ```bash
   python --version  # Should be 3.10+
   ```

3. **Validation Logs**
   ```bash
   ls -la terrain_validations/  # Check for validation records
   ```

4. **GitHub Issues**
   ../PyTerrainMap/issues

---

## Version History

Synced against `CHANGELOG.md`, which only documents these two releases —
the previously listed 0.2.0/0.1.0 entries don't exist in the changelog
and have been removed.

| Version | Status | Notes |
|---------|--------|-------|
| 1.5.0 | ✅ Current (2026-08-17) | Fixed the immutable-store `clear()` contradiction, a broken `query()` (degrees passed to `.cos()` instead of radians), and most Rust-registered classes/functions being unimportable from `pyterrain_map` |
| 1.0.0 | Previous (2024-07-26) | First stable release; quality validation embedded |

---

**Status:** Operational; linker warning is environment-specific. See
Testing Status above for current, non-aspirational feature-readiness.  
**Last Review:** 2026-08-23
