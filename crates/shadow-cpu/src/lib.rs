//! Deterministic CPU reference engine (`opensun-shadow-cpu`): point visibility, planar & terrain-draped shadows,
//! 3D LoD2 roofs, hemispherical SVF, deciduous phenology, Hay-Davies GTI, PVWatts yield, daily/annual & 2D grid exposure.

pub mod annual;
mod bvh;
pub mod exposure;
pub mod grid;
pub mod scene;
pub mod shadows;
pub mod surface_solar;
pub mod svf;
pub mod visibility;

pub use annual::{
    AnnualExposure, AnnualExposureRequest, AnnualSamplingMode, CardinalDaySummary, CardinalDays,
    MonthlyExposureSummary, annual_exposure, annual_exposure_with_climate,
    annual_exposure_with_prepared,
};
pub use exposure::{
    Exposure, ExposureRequest, Interval, point_exposure, point_exposure_in_window,
    point_visibility_and_exposure_in_window, point_visibility_and_exposure_with_prepared,
};
pub use grid::{
    MAX_SPATIAL_GRID_CELLS, SpatialGridBBox, SpatialGridCell, SpatialGridRequest,
    SpatialGridResult, spatial_exposure_grid,
};
pub use scene::{
    LEAF_OFF_TRANSMISSION, Observer, ObstacleClass, PreparedObstacle, PreparedScene, TerrainInput,
    ground_elevation, is_leaf_on_day, prepare_scene, resolve_obstacle_transmission,
    utc_day_of_year,
};
pub use shadows::{
    ObstacleShadow, ProjectedShadowsOptions, SceneShadows, projected_shadows,
    projected_shadows_from_prepared, projected_shadows_with_options,
};
pub use surface_solar::{
    BuildingSolarSummary, SceneSurfaceSolarResult, SurfaceFacetKind, SurfaceFacetSolar,
    SurfaceSolarRequest, evaluate_surface_solar,
};
pub use svf::{SkyViewOptions, SkyViewResult, sky_view_factor};
pub use visibility::{
    Occlusion, PointVisibility, SUNNY_TRANSMISSION_THRESHOLD, SunAngles, When, observer_position,
    point_sun_visibility, resolve_sun, sun_direction_enu, visibility_at,
};
