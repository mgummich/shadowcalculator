# Third-party notices

OpenSun original code is Apache-2.0. This file lists the third-party software currently installed
in this repository and its licence. Policy (what may be added, ported, or referenced) lives in
`docs/LICENSING.md`.

Generated 2026-09-13 from `node_modules` of a hoisted npm-workspaces install on darwin-arm64.
Regeneration command at the bottom of this file. The list is machine-updatable: re-run it after
any dependency change and replace the table.

## Direct dependencies

| Package | Declared in | Range | Installed | Licence |
|---|---|---|---|---|
| typescript | root (dev) | ^5.9.2 | 5.9.3 | Apache-2.0 |
| vitest | root (dev) | ^3.2.4 | 3.2.7 | MIT |
| maplibre-gl | @opensun/web | ^5.6.0 | 5.24.0 | BSD-3-Clause (LICENSE.txt appends attribution blocks for mapbox-gl-js, glfx.js, d3-color — reproduce it in full) |
| react | @opensun/web | ^19.1.0 | 19.3.0 | MIT |
| react-dom | @opensun/web | ^19.1.0 | 19.3.0 | MIT |
| @playwright/test | @opensun/web (dev) | ^1.55.0 | 1.63.0 | Apache-2.0 |
| @types/react | @opensun/web (dev) | ^19.1.0 | 19.3.0 | MIT |
| @types/react-dom | @opensun/web (dev) | ^19.1.0 | 19.3.0 | MIT |
| @types/node | @opensun/web (dev) | ^24.3.0 | 24.13.4 | MIT |
| @vitejs/plugin-react | @opensun/web (dev) | ^5.0.0 | 5.2.0 | MIT |
| vite | @opensun/web (dev) | ^7.1.0 | 7.3.6 | MIT |

## Transitive dependencies

Transitive packages are covered by the same process: every directory in `node_modules` is read and
its `package.json` `license` field recorded. No manual curation, no allowlist. 131 third-party
packages are installed (the 8 local `@opensun/*` workspace packages are this project's own
Apache-2.0 code and are excluded).

Licence distribution: MIT 102, ISC 15, Apache-2.0 6, BSD-3-Clause 4, BSD-2-Clause 2,
`(MIT OR Apache-2.0)` 1, CC-BY-4.0 1. **No copyleft licence is present.** No package reports
`UNKNOWN`.

The single CC-BY-4.0 entry is `caniuse-lite` (browser-support data, build-time only, not shipped);
CC-BY-4.0 requires attribution if that data is redistributed.

Full list:

| Package | Version | Licence |
|---|---|---|
| @babel/code-frame | 7.29.7 | MIT |
| @babel/compat-data | 7.29.7 | MIT |
| @babel/core | 7.29.7 | MIT |
| @babel/generator | 7.29.8 | MIT |
| @babel/helper-compilation-targets | 7.29.7 | MIT |
| @babel/helper-globals | 7.29.7 | MIT |
| @babel/helper-module-imports | 7.29.7 | MIT |
| @babel/helper-module-transforms | 7.29.7 | MIT |
| @babel/helper-plugin-utils | 7.29.7 | MIT |
| @babel/helper-string-parser | 7.29.7 | MIT |
| @babel/helper-validator-identifier | 7.29.7 | MIT |
| @babel/helper-validator-option | 7.29.7 | MIT |
| @babel/helpers | 7.29.7 | MIT |
| @babel/parser | 7.29.8 | MIT |
| @babel/plugin-transform-react-jsx-self | 7.29.7 | MIT |
| @babel/plugin-transform-react-jsx-source | 7.29.7 | MIT |
| @babel/template | 7.29.7 | MIT |
| @babel/traverse | 7.29.8 | MIT |
| @babel/types | 7.29.8 | MIT |
| @esbuild/darwin-arm64 | 0.28.2 | MIT |
| @jridgewell/gen-mapping | 0.3.13 | MIT |
| @jridgewell/remapping | 2.3.5 | MIT |
| @jridgewell/resolve-uri | 3.1.2 | MIT |
| @jridgewell/sourcemap-codec | 1.6.0 | MIT |
| @jridgewell/trace-mapping | 0.3.31 | MIT |
| @mapbox/jsonlint-lines-primitives | 2.0.3 | MIT |
| @mapbox/point-geometry | 1.1.0 | ISC |
| @mapbox/tiny-sdf | 2.2.0 | BSD-2-Clause |
| @mapbox/unitbezier | 0.0.1 | BSD-2-Clause |
| @mapbox/vector-tile | 2.0.5 | BSD-3-Clause |
| @mapbox/whoots-js | 3.1.0 | ISC |
| @maplibre/geojson-vt | 6.1.1 | ISC |
| @maplibre/maplibre-gl-style-spec | 24.10.0 | ISC |
| @maplibre/mlt | 1.3.0 | (MIT OR Apache-2.0) |
| @maplibre/vt-pbf | 4.3.2 | MIT |
| @playwright/test | 1.63.0 | Apache-2.0 |
| @rolldown/pluginutils | 1.0.0-rc.3 | MIT |
| @rollup/rollup-darwin-arm64 | 4.63.2 | MIT |
| @types/babel__core | 7.20.5 | MIT |
| @types/babel__generator | 7.27.0 | MIT |
| @types/babel__template | 7.4.4 | MIT |
| @types/babel__traverse | 7.28.0 | MIT |
| @types/chai | 5.2.3 | MIT |
| @types/deep-eql | 4.0.2 | MIT |
| @types/estree | 1.0.9 | MIT |
| @types/geojson | 7946.0.16 | MIT |
| @types/node | 24.13.4 | MIT |
| @types/react | 19.3.0 | MIT |
| @types/react-dom | 19.3.0 | MIT |
| @vitejs/plugin-react | 5.2.0 | MIT |
| @vitest/expect | 3.2.7 | MIT |
| @vitest/mocker | 3.2.7 | MIT |
| @vitest/pretty-format | 3.2.7 | MIT |
| @vitest/runner | 3.2.7 | MIT |
| @vitest/snapshot | 3.2.7 | MIT |
| @vitest/spy | 3.2.7 | MIT |
| @vitest/utils | 3.2.7 | MIT |
| assertion-error | 2.0.1 | MIT |
| baseline-browser-mapping | 2.11.23 | Apache-2.0 |
| browserslist | 4.28.9 | MIT |
| cac | 6.7.14 | MIT |
| caniuse-lite | 1.0.30001810 | CC-BY-4.0 |
| chai | 5.3.3 | MIT |
| check-error | 2.1.3 | MIT |
| convert-source-map | 2.0.0 | MIT |
| csstype | 3.2.3 | MIT |
| debug | 4.4.3 | MIT |
| deep-eql | 5.0.2 | MIT |
| earcut | 3.2.3 | ISC |
| electron-to-chromium | 1.5.427 | ISC |
| es-module-lexer | 1.7.0 | MIT |
| esbuild | 0.28.2 | MIT |
| escalade | 3.2.0 | MIT |
| estree-walker | 3.0.3 | MIT |
| expect-type | 1.4.0 | Apache-2.0 |
| fdir | 6.5.0 | MIT |
| fsevents | 2.3.3 | MIT |
| gensync | 1.0.0-beta.2 | MIT |
| gl-matrix | 3.4.4 | MIT |
| js-tokens | 9.0.1 | MIT |
| jsesc | 3.1.0 | MIT |
| json-stringify-pretty-compact | 4.0.0 | MIT |
| json5 | 2.2.3 | MIT |
| kdbush | 4.1.0 | ISC |
| loupe | 3.2.1 | MIT |
| lru-cache | 5.1.1 | ISC |
| magic-string | 0.30.21 | MIT |
| maplibre-gl | 5.24.0 | BSD-3-Clause |
| minimist | 1.2.8 | MIT |
| ms | 2.1.3 | MIT |
| murmurhash-js | 1.0.0 | MIT |
| nanoid | 3.3.19 | MIT |
| node-releases | 2.0.55 | MIT |
| pathe | 2.0.3 | MIT |
| pathval | 2.0.1 | MIT |
| pbf | 4.0.2 | BSD-3-Clause |
| picocolors | 1.1.1 | ISC |
| picomatch | 4.0.7 | MIT |
| playwright | 1.63.0 | Apache-2.0 |
| playwright-core | 1.63.0 | Apache-2.0 |
| postcss | 8.5.28 | MIT |
| potpack | 2.1.0 | ISC |
| protocol-buffers-schema | 3.6.1 | MIT |
| quickselect | 3.0.0 | ISC |
| react | 19.3.0 | MIT |
| react-dom | 19.3.0 | MIT |
| react-refresh | 0.18.0 | MIT |
| resolve-protobuf-schema | 2.1.0 | MIT |
| rollup | 4.63.2 | MIT |
| scheduler | 0.28.0 | MIT |
| semver | 6.3.1 | ISC |
| siginfo | 2.0.0 | ISC |
| source-map-js | 1.2.1 | BSD-3-Clause |
| stackback | 0.0.2 | MIT |
| std-env | 3.10.0 | MIT |
| strip-literal | 3.1.0 | MIT |
| tinybench | 2.9.0 | MIT |
| tinyexec | 0.3.2 | MIT |
| tinyglobby | 0.2.17 | MIT |
| tinypool | 1.1.1 | MIT |
| tinyqueue | 3.0.0 | ISC |
| tinyrainbow | 2.0.0 | MIT |
| tinyspy | 4.0.6 | MIT |
| typescript | 5.9.3 | Apache-2.0 |
| undici-types | 7.18.2 | MIT |
| update-browserslist-db | 1.3.3 | MIT |
| vite | 7.3.6 | MIT |
| vite-node | 3.2.4 | MIT |
| vitest | 3.2.7 | MIT |
| why-is-node-running | 2.3.0 | MIT |
| yallist | 3.1.1 | ISC |

Platform-specific optional binaries (`@esbuild/*`, `@rollup/*`, `fsevents`) resolve per host OS;
on another platform the equivalent MIT-licensed variants appear instead.

## Ported / derived source

Code or data in this repository whose provenance is a third-party source tree. This is separate
from the npm dependency tables above: these files ship inside OpenSun, so the upstream notice is
retained here.

### pvlib-python — BSD-3-Clause

- Upstream: https://github.com/pvlib/pvlib-python
- Version used: 0.15.2 (recorded in `validation/pvlib/reference.json` as `pvlib_version`)
- Licence verified 2026-09-13 against https://raw.githubusercontent.com/pvlib/pvlib-python/main/LICENSE

**Derived and shipped:** `packages/solar/src/spa-tables.ts` — the NREL SPA periodic-term
coefficient tables (`L0`-`L5`, `B0`-`B1`, `R0`-`R4`, `NUTATION_YTERMS`, `NUTATION_ABCD`),
extracted mechanically from `pvlib.spa` module attributes by `validation/pvlib/dump_tables.py`.
Only numeric constants and the array names were taken. The values are the published constants of
Reda & Andreas, NREL/TP-560-34302, Tables A4.2/A4.3 (VSOP87 truncated series and the 1980 IAU
nutation series).

**Not derived:** no pvlib functions, algorithm code, control flow, comments, or docstrings were
copied. The SPA implementation in `packages/solar/src/index.ts` was written from the published
NREL step list (3.1-3.14) and is independent of pvlib's.

**Also derived, not shipped in the app bundle:** `validation/pvlib/reference.json` is numeric
output generated by running pvlib (`pvlib.solarposition.spa_python`) via
`validation/pvlib/generate_reference.py`; it is a test fixture consumed by
`validation/pvlib/reference.test.ts`.

pvlib LICENSE, verbatim:

```
BSD 3-Clause License

Copyright (c) 2023 pvlib python Contributors
Copyright (c) 2014 PVLIB python Development Team
Copyright (c) 2013 Sandia National Laboratories

All rights reserved.

Redistribution and use in source and binary forms, with or without modification,
are permitted provided that the following conditions are met:

  Redistributions of source code must retain the above copyright notice, this
  list of conditions and the following disclaimer.

  Redistributions in binary form must reproduce the above copyright notice, this
  list of conditions and the following disclaimer in the documentation and/or
  other materials provided with the distribution.

  Neither the name of the copyright holder nor the names of its
  contributors may be used to endorse or promote products derived from
  this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND
ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR
ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
(INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON
ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

### Everything else

No other file under `packages/`, `apps/`, or `validation/` has third-party provenance. Checked
2026-09-13 by scanning every `.ts`/`.tsx`/`.py`/`.glsl` source for attribution markers
(copyright, "adapted/derived/ported from", upstream URLs, licence identifiers); the only hits are
the pvlib references above and `packages/data-model/src/types.ts:36-37`, where "derived" describes
building-height inference, not code provenance.

## Data attribution

Data sources are not software dependencies. Their terms and the exact attribution strings
(OpenStreetMap ODbL, Overture, SRTM, Copernicus DEM, AWS Terrain Tiles, USGS 3DEP) are in
`docs/LICENSING.md`. Attribution that must be shown at display time belongs in the app's map
attribution control, not only in this file.

## Regenerating this list

```sh
npm ci
node -e '
const fs=require("fs"),p="node_modules",rows=[];
for(const d of fs.readdirSync(p)){
  if(d.startsWith("@")) for(const s of fs.readdirSync(p+"/"+d)) rows.push(d+"/"+s);
  else if(!d.startsWith(".")) rows.push(d);
}
for(const r of rows.sort()){
  try{const j=JSON.parse(fs.readFileSync(p+"/"+r+"/package.json"));
    if(!j.name||j.name.startsWith("@opensun/")) continue;
    console.log(`| ${j.name} | ${j.version} | ${j.license||"UNKNOWN"} |`);}catch{}
}'
```

`npm ls --all --json` gives the same set with dependency edges when the parent/child relation
matters. Any package printing `UNKNOWN`, or any copyleft identifier (GPL/LGPL/AGPL/SSPL), must be
resolved before it ships.
