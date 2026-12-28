//! Single authoritative epsilon definitions for `opensun-geometry`.

/// METRES. Boundary band and 2D ray-vs-segment parallel threshold.
pub const EPS_LENGTH: f64 = 1e-9;

/// DIMENSIONLESS. Threshold for unit direction vector component zero test.
pub const EPS_DIR: f64 = 1e-12;

/// DIMENSIONLESS. Minimum `sin(altitude)` for shadow projection (~0.057 deg).
pub const EPS_SIN: f64 = 1e-3;
