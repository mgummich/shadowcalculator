//! Deterministic CPU reference engine (`opensun-shadow-cpu`): point visibility, planar shadows,
//! deciduous phenology, oriented-surface self-shading, clear-sky POA irradiance, daily & annual exposure.

pub mod annual;
pub mod exposure;
pub mod scene;
pub mod shadows;
pub mod visibility;

pub use annual::{
    AnnualExposure, AnnualExposureRequest, AnnualSamplingMode, CardinalDaySummary, CardinalDays,
    MonthlyExposureSummary, annual_exposure,
};
pub use exposure::{Exposure, ExposureRequest, Interval, point_exposure, point_exposure_in_window};
pub use scene::{
    LEAF_OFF_TRANSMISSION, Observer, ObstacleClass, PreparedObstacle, PreparedScene, TerrainInput,
    ground_elevation, is_leaf_on_day, prepare_scene, resolve_obstacle_transmission,
    utc_day_of_year,
};
pub use shadows::{
    ObstacleShadow, ProjectedShadowsOptions, SceneShadows, projected_shadows,
    projected_shadows_with_options,
};
pub use visibility::{
    Occlusion, PointVisibility, SUNNY_TRANSMISSION_THRESHOLD, SunAngles, When, observer_position,
    point_sun_visibility, resolve_sun, sun_direction_enu, visibility_at,
};