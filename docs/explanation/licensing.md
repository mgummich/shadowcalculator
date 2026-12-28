# Licensing

## Project licence

OpenSun original code is licensed **Apache-2.0** (`LICENSE`, `Cargo.toml`, `package.json`).
All workspace crates under `crates/*` inherit `license.workspace = true` (`Apache-2.0`).

## Upstream policy table

Licence identifiers below were checked against the upstream repositories/registries on
2026-09-13. Where a stated assumption could not be confirmed, the row says **unverified**.

| Upstream | Verified licence | Source | May do | May NOT do |
|---|---|---|---|---|
| SunLife | **unverified** — no upstream project of this name identified | GitHub repo/code search for "SunLife" returns only unrelated projects (insurance hackathon apps, none solar); no MIT-licensed solar/shadow library by this name found | nothing until the upstream is identified by URL | port or adapt any code while the source and its licence are unidentified |
| MapLibre GL JS | `BSD-3-Clause` as declared by the package; GitHub reports `NOASSERTION`/"Other" because the LICENSE.txt appends attribution notices for incorporated code (mapbox-gl-js, glfx.js, d3-color) | https://registry.npmjs.org/maplibre-gl/latest (license: BSD-3-Clause), https://api.github.com/repos/maplibre/maplibre-gl-js/license (spdx_id: NOASSERTION) | use as a runtime dependency; ship with its LICENSE.txt reproduced in full, including the appended third-party notices | strip the appended notices; imply endorsement by MapLibre contributors |
| pvlib-python | `BSD-3-Clause` | https://api.github.com/repos/pvlib/pvlib-python/license, LICENSE verified verbatim at https://raw.githubusercontent.com/pvlib/pvlib-python/main/LICENSE | (a) run it as a validation/reference oracle and generate reference data (`crates/validation/fixtures/pvlib/`); (b) extract published numeric constants from its module attributes into shipped code, with the BSD-3-Clause notice retained in `docs/reference/third-party-notices.md` | copy pvlib functions, algorithm code, comments or docstrings into `crates/`; ship anything pvlib-derived without the retained copyright block and licence text |
| perliedman/shadow-mapper | `ISC` | https://api.github.com/repos/perliedman/shadow-mapper/license | compare against it; reference its approach; port code with the ISC notice retained | drop the ISC copyright/permission notice from any ported file |
| SOLWEIG (UMEP / UMEP-processing) | `GPL-3.0` | https://api.github.com/repos/UMEP-dev/UMEP/license, https://api.github.com/repos/UMEP-dev/UMEP-processing/license | read it, study the algorithms, run it as a separate external process for comparison | copy, translate, or derive any SOLWEIG implementation into the Apache-2.0 core — GPL-3.0 is not compatible with distributing this project under Apache-2.0 alone |
| ShadeMap / mapbox-gl-shadow-simulator | **no licence granted** — npm `license: "UNLICENSED"`, GitHub `license: null` | https://registry.npmjs.org/mapbox-gl-shadow-simulator/latest, https://api.github.com/repos/ted-piotrowski/mapbox-gl-shadow-simulator | observe behaviour; document architecture and UX in prose | copy, adapt, or transcribe any of its code; vendor the npm package |
| Shadowmap (shadowmap.org) | proprietary product, no public licence located (https://shadowmap.org/terms returns 404) | https://shadowmap.org/ | product/UX reference only | use its code, assets, tiles, or branding |

### pvlib is used in two distinct ways

1. **Reference-data generation (not shipped in the app).** `crates/validation/fixtures/pvlib/generate_reference.py`
   runs `pvlib.solarposition.spa_python` to produce `crates/validation/fixtures/pvlib/reference.json`, a test
   fixture for `crates/validation/src/pvlib.rs`.
2. **Coefficient-table extraction (shipped).** `crates/validation/fixtures/pvlib/dump_tables.py` reads the SPA
   periodic-term arrays from `pvlib.spa` and emits `crates/solar/src/spa_tables.rs`, which ships
   in the product. Numeric constants and array names only — no pvlib functions, comments, or
   docstrings. The values are the published constants of Reda & Andreas, NREL/TP-560-34302,
   Tables A4.2/A4.3.

Both uses are recorded in `docs/reference/third-party-notices.md` under "Ported / derived source", with pvlib's
copyright block and full BSD-3-Clause text retained. Regenerating `spa_tables.rs` or
`reference.json` against a different pvlib version requires updating the version recorded there.
The SPA algorithm itself (`crates/solar/src/lib.rs`) was implemented from the NREL step list
and is not pvlib-derived.

### Discrepancies vs. the assumptions in `AGENTS.md`

1. **SunLife (MIT)** — unverified. No upstream repository matching "SunLife" as a solar/shadow
   library was found. Nothing may be ported until a concrete URL + LICENSE file is recorded here.
2. **MapLibre GL JS** — the licence is BSD-3-Clause, but GitHub classifies it as `NOASSERTION`
   because LICENSE.txt carries extra attribution blocks. Reproduce the whole file, not just the
   BSD-3-Clause template.
3. **SOLWEIG "GPL"** — specifically **GPL-3.0** (both UMEP and UMEP-processing), not GPL-2.0.
4. **ShadeMap "unlicensed"** — literally `UNLICENSED` on npm, i.e. all rights reserved. This is
   not the public-domain "Unlicense"; treat as fully proprietary.

## Data licences are not software licences

Data terms bind the *output* (tiles, derived geometry, exported results), not just the build.
They are tracked separately from the Apache-2.0 code licence.

| Data source | Verified terms | Attribution required | Notes |
|---|---|---|---|
| OpenStreetMap | **ODbL 1.0** (data); cartography/tiles CC-BY-SA 2.0 | Credit "© OpenStreetMap contributors" and state the data is available under the Open Database License. Exact placement rules per https://osmfoundation.org/wiki/Licence/Attribution_Guidelines | Share-alike: a **Derivative Database** (e.g. a building-footprint set derived from OSM) must be published under ODbL if distributed. A *Produced Work* — rendered images, shadow rasters, computed sun-hour numbers — may be released under any licence, but must carry the attribution. Source: https://www.openstreetmap.org/copyright |
| Overture Maps (see the per-provider section below for the full buildings-theme record) | Per-theme, not uniform: buildings, base, divisions, transportation = **ODbL** (OSM-derived); places = **CDLA-Permissive-2.0** (+ Apache-2.0 Foursquare, CC0 AllThePlaces); addresses = mixed CC BY 4.0 / CC0 / national open licences | "Overture Maps Foundation, overturemaps.org" plus the per-source notices for the themes used (e.g. "© OpenStreetMap contributors", CC BY 4.0 credits for Esri/Google/Microsoft inputs) | Using the buildings theme inherits the OSM ODbL obligations above. Source: https://docs.overturemaps.org/attribution/ |
| SRTM (SRTMGL1 v003, NASA/USGS) | Openly shared without restriction under the EOSDIS Data Use policy; effectively public domain | Not legally required; citation requested: NASA JPL (2013), NASA Shuttle Radar Topography Mission Global 1 arc second, https://doi.org/10.5067/MEASURES/SRTM/SRTMGL1.003 | Source: https://www.earthdata.nasa.gov/data/catalog/lpcloud-srtmgl1-003 |
| Copernicus DEM (GLO-30 / GLO-90) | Free for the general public under the Copernicus DEM licence | Required notice when distributing or showing to the public: "© DLR e.V. 2010-2014 and © Airbus Defence and Space GmbH 2014-2018 provided under COPERNICUS by the European Union and ESA; all rights reserved." | Licence PDF: https://documentation.dataspace.copernicus.eu/APIs/SentinelHub/Data/DEM/resources/license/License-COPDEM-30.pdf. Registry: https://registry.opendata.aws/copernicus-dem/ |
| AWS Terrain Tiles (Mapzen / tilezen joerd) | Mixed per source tile; no single licence | Must credit every source covering the viewed area, e.g. "3DEP data courtesy of the U.S. Geological Survey", "SRTM data courtesy of the U.S. Geological Survey", "© Kartverket" (NO, CC BY 4.0), "© Commonwealth of Australia (Geoscience Australia) 2017" (CC BY 4.0), "Contains information licensed under the Open Government Licence – Canada", "© Environment Agency copyright and/or database right 2015" (OGL v3), "Produced using Copernicus data and information funded by the European Union - EU-DEM layers" | Full table: https://github.com/tilezen/joerd/blob/master/docs/attribution.md. If terrain tiles are used, the app must surface the full attribution list, not a single line. |
| USGS 3DEP / The National Map | Public domain, no usage restrictions | Not required; requested: "Data available from U.S. Geological Survey, National Geospatial Program." | Source: https://www.usgs.gov/faqs/what-are-terms-uselicensing-map-services-and-data-national-map |

## Per-provider data terms

Every provider implemented in `crates/provider-*` records the full set below.
A provider is **not complete** until its row is filled in.

### Overture Maps — buildings theme (`crates/provider-overture`)

| Field | Value |
|---|---|
| Name | Overture Maps buildings theme |
| Owner | Overture Maps Foundation (a Linux Foundation project) |
| Licence / terms | **ODbL 1.0** for the buildings theme, inherited from its OpenStreetMap input. Other themes differ — see the data table above; only the buildings theme is used here |
| Attribution | Both are mandatory whenever buildings-theme data is shown: "Overture Maps Foundation, overturemaps.org" **and** "© OpenStreetMap contributors". The OSM credit is not optional for this theme |
| Redistribution | ODbL share-alike applies. A derived building-footprint **database** that is distributed must be released under ODbL. Rendered images, shadow rasters and computed sun-hour numbers are Produced Works and may carry any licence, but must carry the attribution |
| Cache / storage | Overture is published as versioned GeoParquet releases on S3 and Azure blob storage, not a live API. There is no expiry or cache-lifetime term: a downloaded extract may be kept indefinitely. Redistributing a raw extract is redistributing an ODbL database and carries the share-alike obligation above |
| API limits | **Not applicable** — bulk object storage, no rate-limited API. (Recorded explicitly so a reader can tell "no limit exists" from "not researched".) |
| Source / docs | https://docs.overturemaps.org/attribution/ , https://docs.overturemaps.org/schema/reference/buildings/building/ |

### Mapbox Terrain-RGB (`opensun_terrain::mapbox_terrain_rgb_source`, defined but NOT wired to a live token)

| Field | Value |
|---|---|
| Name | Mapbox Terrain-RGB v1 |
| Owner | Mapbox, Inc. |
| Licence / terms | **Not open data.** Requires a Mapbox account and access token; governed by the Mapbox Terms of Service, https://www.mapbox.com/legal/tos |
| Attribution | "© Mapbox © OpenStreetMap" with a link to https://www.mapbox.com/about/maps/ |
| Redistribution | Prohibited. Tiles may not be redistributed or served from a mirror |
| Cache / storage | Restricted — the ToS forbids storing or caching tiles beyond permitted client-side use; no self-hosted mirror |
| API limits | Rate-limited and billed per request; see https://www.mapbox.com/pricing |
| Source / docs | https://docs.mapbox.com/data/tilesets/reference/mapbox-terrain-rgb-v1/ |

This source descriptor exists so the DEM path is genuinely multi-provider, but
**no token is shipped and no request is ever made to it.** Wiring it to a live
token requires accepting every constraint above; until then it is a descriptor
only.

### No DSM source is shipped

No genuinely free, globally-covering DSM (surface model, includes buildings and
canopy) tile endpoint was identified, and inventing a URL that does not exist
would be worse than admitting the gap. The DSM code path is real and tested —
the terrain tests drive it with a local fixture source, and `?scene=quality`
carries a synthetic DSM — but the data is not yet available.

### CityJSON — the format (`crates/provider-cityjson`)

| Field | Value |
|---|---|
| Name | CityJSON encoding of the OGC CityGML data model |
| Owner | 3D geoinformation group, TU Delft (specification); OGC (the CityGML model it encodes) |
| Licence / terms | The **specification** is a published open standard, freely implementable; implementing a reader creates no obligation. The specification text is CC BY 4.0 |
| Attribution | None required to implement the format |
| Redistribution | Not applicable to the format itself |
| Cache / storage | Not applicable to the format itself |
| API limits | Not applicable — CityJSON files are loaded from a file or URL, there is no service |
| Source / docs | https://www.cityjson.org/specs/ |

**The format carries no data terms; every CityJSON dataset carries its own.** A
CityJSON file loaded into OpenSun inherits the licence of the municipality or
agency that published it (3D BAG, Helsinki, New York, Zürich and so on all
differ, from CC0 to attribution-required national licences). Those terms bind
the output, so **a dataset must have its terms recorded in this table before it
is shipped as a built-in source.** No such dataset is shipped: the CityJSON path
reads a file the user supplies, and the app surfaces whatever provenance the
document itself declares.


## How to add a dependency

1. Record name, version, and SPDX licence in [third-party-notices.md](../reference/third-party-notices.md) (`cargo xtask check-licenses --write`).
2. Copy any notice the licence requires (BSD/MIT/ISC copyright lines, MapLibre's appended blocks,
   Apache NOTICE files) into `docs/reference/third-party-notices.md`.
3. **No copyleft in core.** GPL/AGPL/LGPL and SSPL are rejected mechanically by
   `cargo xtask check-licenses` for anything linked into `crates/*` or `node_modules/`. Copyleft
   tools may be run as separate external processes only.
4. If the dependency ships or fetches data, add its attribution to the data table above **and**
   surface it in the app UI (map attribution control), not only in a docs file.
5. Unidentifiable or `UNLICENSED` upstreams: no code, ever. Behaviour reference only.
6. Code, constants, or generated data taken from a third-party source tree — even mechanically
   extracted values — go in the "Ported / derived source" section of `docs/reference/third-party-notices.md`
   with upstream URL, version, the retained copyright block and full licence text, and an explicit
   statement of what was and was not taken. The npm tables do not cover this case.
