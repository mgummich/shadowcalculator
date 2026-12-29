# How to Import CityJSON, Overture & Overpass Geodata

OpenSun can conflate local municipal 3D city models and Overture/OSM extracts directly in the browser (`64 MiB` per-file browser cap) or programmatically via `opensun_analysis::import_provider_json`.

## 1. Supported Formats & Coordinate Reference Systems

| Format | Detection Rule | Supported CRS | Key Capabilities |
| --- | --- | --- | --- |
| **CityJSON 1.1 / 2.0** | `"type": "CityJSON"` | `EPSG:4326`, `EPSG:4979`, `OGC:CRS84`, `EPSG:25828..=25838` (ETRS89 UTM 28N–38N), `EPSG:32601..=32660` (WGS84 UTM North), `EPSG:32701..=32760` (WGS84 UTM South) | Surveyed LoD >= 2 `RoofSurface` 3D meshes (`faces_3d`), `BuildingPart` hierarchy, 6th-order Krüger Transverse Mercator reprojection (`< 0.1 mm` round-trip) |
| **Overture Maps** | GeoJSON `FeatureCollection` or JSON array of features | `EPSG:4326` (`CRS84`) | GERS IDs, `height` / `num_floors` / `roof_shape` / `roof_height`, `sources[]` cross-references to OpenStreetMap ways/relations |
| **OpenStreetMap Overpass** | `"elements": [...]` | `EPSG:4326` | Building footprints, `building:levels`, roof tags, multipolygon courtyards, and areal vegetation (`natural=tree_row`/`wood`, `leaf_cycle`) |

## 2. Importing in the Browser UI

1. Launch OpenSun (`just dev` or <https://mgummich.github.io/shadowcalculator/>).
2. Click **Choose File** under **Import CityJSON / Overture JSON** and select your `.city.json` or `.geojson` extract.
3. Sequential imports from different providers (for example, loading live OSM + DEM via **Load data here**, then importing a municipal LoD2 CityJSON file) automatically deduplicate and merge per-field provenance via `conflate_buildings` without overwriting higher-confidence geometry.
4. Click any building button in the HUD to inspect its height method (`authoritative-lod`, `explicit-tag`, `levels`, etc.), 3D LoD2 roof mesh status, CRS reprojection assumptions, and cross-provider conflicts.

## 3. Programmatic Import in Rust

```rust,ignore
use opensun_analysis::{ PerformanceClock, import_provider_json };
use opensun_data_model::SceneOrigin;

let fallback = SceneOrigin { lon: 11.5756, lat: 48.1372 };
let loaded = import_provider_json(&cityjson_str, fallback, None, &clock)?;
println!("Loaded {} buildings", loaded.building_count);
```

## 4. Provenance & Licensing Notes

- **ETRS89 datum assumption**: `EPSG:25828..=25838` inputs record an explicit `footprint_quality.assumptions` disclosure that ETRS89 is treated as coincident with the WGS84 ensemble (`< 1 m` tectonic offset).
- **Unsupported national grids**: Non-UTM national or compound CRSs (such as `EPSG:27700` OSGB36 or `EPSG:7415` Amersfoort/RD New) fail explicitly with `Failure::UnsupportedCapability` rather than silently misplacing geometry.
- **Data attribution**: Imported CityJSON files display their `metadata.datasetTitle` / `legalConstraints` in the map attribution bar; Overture buildings always credit both Overture Maps Foundation and `© OpenStreetMap contributors` (ODbL 1.0). See [Licensing & Geodata Terms](../explanation/licensing.md).
